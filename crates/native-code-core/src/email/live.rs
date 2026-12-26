//! Background live mail sync.
//!
//! One worker thread per account keeps its cache up to date without the
//! Email view being open: it opens a dedicated IMAP session, syncs, then
//! waits with RFC 2177 IDLE on INBOX (re-issuing IDLE every `keepalive`),
//! or polls on a timer when the server does not advertise IDLE or rejects
//! the command. Connection failures use exponential backoff; while waiting
//! it probes the account's IMAP endpoint so a recovered network retries at
//! once. A manager thread reconciles workers with the account table (adds,
//! edits and removals), detects suspend/resume by comparing wall-clock and
//! monotonic time, and forwards focus/wake requests.
//!
//! Every cache change is published as an [`EmailEvent`] so the Shell badge
//! and the Email view refresh reactively. Workers never hold the store lock
//! while idling or sleeping, and every sync goes through
//! [`EmailService::sync_account_session`], which shares the `syncing` flag
//! with manual syncs so a single account never runs two syncs at once.
use super::imap_client::{self, IdleError};
use super::service::{EmailService, SYNC_BUSY_MESSAGE};
use super::types::{EmailAccount, SyncReport};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

fn now_ms() -> i64 {
    crate::time::now_ms().min(i64::MAX as u64) as i64
}

fn duration_ms(duration: Duration) -> i64 {
    duration.as_millis().min(i64::MAX as u128) as i64
}

/// How the background sync is currently listening for mail.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LiveMode {
    /// No background worker is running for the account.
    Off,
    /// Opening and authenticating the IMAP connection.
    Connecting,
    /// Waiting for server notifications with IMAP IDLE.
    Idle,
    /// Periodic polling fallback (server without IDLE, or IDLE rejected).
    Polling,
    /// A sync is running.
    Syncing,
    /// Waiting before reconnecting after a failure.
    Backoff,
    /// Credentials could not be read (vault locked or missing entry).
    VaultLocked,
}

/// Per-account snapshot of the background worker, safe to read from the UI.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveStatus {
    pub mode: LiveMode,
    pub error: Option<String>,
    /// When the next retry is due (backoff or vault wait); `None` otherwise.
    pub next_retry_ms: Option<i64>,
    pub last_sync_ms: Option<i64>,
}

impl Default for LiveStatus {
    fn default() -> Self {
        Self {
            mode: LiveMode::Off,
            error: None,
            next_retry_ms: None,
            last_sync_ms: None,
        }
    }
}

/// Why the background sync was asked to check mail now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WakeReason {
    /// The app window became active again.
    AppFocus,
    /// The machine resumed after sleeping.
    Resume,
    /// The IMAP endpoint is reachable again after a network failure.
    Network,
    /// The account list changed; the manager re-reads it.
    Accounts,
    /// Explicit request to retry immediately.
    Manual,
}

/// Outcome of polling an [`EmailEvents`] stream.
#[derive(Clone, Debug)]
pub enum EventPoll {
    Event(EmailEvent),
    Empty,
    /// The reader fell behind and missed events; reconcile from the cache.
    Lagged,
    /// The service (or all senders) went away.
    Closed,
}

/// Broadcast stream of [`EmailEvent`]s. A thin wrapper so the GPUI crate
/// consumes events without depending on `tokio` directly.
pub struct EmailEvents {
    rx: tokio::sync::broadcast::Receiver<EmailEvent>,
}

impl EmailEvents {
    pub(crate) fn new(rx: tokio::sync::broadcast::Receiver<EmailEvent>) -> Self {
        Self { rx }
    }

    pub async fn recv(&mut self) -> EventPoll {
        match self.rx.recv().await {
            Ok(event) => EventPoll::Event(event),
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => EventPoll::Lagged,
            Err(tokio::sync::broadcast::error::RecvError::Closed) => EventPoll::Closed,
        }
    }

    pub fn try_recv(&mut self) -> EventPoll {
        match self.rx.try_recv() {
            Ok(event) => EventPoll::Event(event),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty) => EventPoll::Empty,
            Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => EventPoll::Lagged,
            Err(tokio::sync::broadcast::error::TryRecvError::Closed) => EventPoll::Closed,
        }
    }
}

/// Changes in the email cache or background state, broadcast to the UI.
#[derive(Clone, Debug)]
pub enum EmailEvent {
    /// The configured accounts changed (added, edited or removed).
    Accounts,
    /// A sync finished and may have changed the mailbox cache.
    Mailbox {
        account_id: String,
        new_messages: usize,
        updated_flags: usize,
        account_unread: i64,
        total_unread: i64,
    },
    /// A local action changed flags/messages (read state, move, delete,
    /// draft) and the unread total should be reconciled.
    Local {
        account_id: String,
        total_unread: i64,
    },
    /// The background worker state for one account changed.
    Status {
        account_id: String,
        status: LiveStatus,
    },
}

/// Durations used by the live sync. The app uses [`LiveConfig::default`];
/// tests shrink them so reconnect/poll/backoff paths run in milliseconds.
#[derive(Clone, Debug)]
pub struct LiveConfig {
    /// Normal interval between syncs when polling.
    pub poll_interval: Duration,
    /// First reconnect delay after a failure.
    pub backoff_base: Duration,
    /// Upper bound of the exponential reconnect delay.
    pub backoff_max: Duration,
    /// RFC 2177 keepalive: IDLE is re-issued at this interval.
    pub idle_keepalive: Duration,
    /// How often a worker in network backoff probes reachability.
    pub network_probe_interval: Duration,
    /// TCP connect timeout for the reachability probe.
    pub network_probe_timeout: Duration,
    /// Focus wakes only check mail if the last attempt is at least this old.
    pub focus_min_interval: Duration,
    /// Coalesces bursts of IDLE notifications before syncing.
    pub debounce: Duration,
    /// Retry delay while the vault is locked or credentials are missing.
    pub vault_retry: Duration,
    /// How often the manager reconciles accounts and checks for resume.
    pub manager_tick: Duration,
    /// Wall-clock/monotonic gap that counts as a suspend/resume.
    pub resume_skew: Duration,
}

impl Default for LiveConfig {
    fn default() -> Self {
        Self {
            poll_interval: Duration::from_secs(60),
            backoff_base: Duration::from_secs(15),
            backoff_max: Duration::from_secs(15 * 60),
            idle_keepalive: Duration::from_secs(25 * 60),
            network_probe_interval: Duration::from_secs(15),
            network_probe_timeout: Duration::from_secs(3),
            focus_min_interval: Duration::from_secs(15),
            debounce: Duration::from_millis(350),
            vault_retry: Duration::from_secs(30),
            manager_tick: Duration::from_secs(2),
            resume_skew: Duration::from_secs(30),
        }
    }
}

/// Exponential retry delay capped at `max`.
#[derive(Clone, Debug)]
pub struct Backoff {
    base: Duration,
    max: Duration,
    attempt: u32,
}

impl Backoff {
    pub fn new(base: Duration, max: Duration) -> Self {
        Self {
            base,
            max: max.max(base),
            attempt: 0,
        }
    }

    pub fn reset(&mut self) {
        self.attempt = 0;
    }

    pub fn next_delay(&mut self) -> Duration {
        let factor = 1u32.checked_shl(self.attempt.min(16)).unwrap_or(u32::MAX);
        let delay = self.base.saturating_mul(factor).min(self.max);
        self.attempt = self.attempt.saturating_add(1);
        delay
    }
}

/// True when the timer loop woke much later than expected or the wall clock
/// moved further than monotonic time, which means the machine suspended.
pub fn resume_gap(
    wall_delta: Duration,
    mono_delta: Duration,
    expected_tick: Duration,
    skew: Duration,
) -> bool {
    wall_delta > mono_delta.saturating_add(skew) || mono_delta > expected_tick.saturating_add(skew)
}

fn truncate_error(error: &str) -> String {
    const LIMIT: usize = 240;
    let trimmed = error.trim();
    if trimmed.chars().count() <= LIMIT {
        return trimmed.to_owned();
    }
    let mut out: String = trimmed.chars().take(LIMIT).collect();
    out.push('…');
    out
}

/// True for errors where only a network reachability probe can tell whether
/// the endpoint is back. Authentication and vault errors are excluded.
pub fn is_network_error(message: &str) -> bool {
    let message = message.to_ascii_lowercase();
    if message.contains("login failed")
        || message.contains("authenticationfailed")
        || message.starts_with("vault:")
        || message.contains("vault is not initialized")
    {
        return false;
    }
    const NEEDLES: &[&str] = &[
        "cannot connect",
        "cannot resolve",
        "cannot duplicate the imap socket",
        "connection closed",
        "connection lost",
        "connection reset",
        "tls handshake",
        "timed out",
        "io error",
        "read:",
        "write:",
        "unexpected eof",
        "starttls",
        "imap greeting",
        "broken pipe",
        "network",
    ];
    NEEDLES.iter().any(|needle| message.contains(needle))
}

fn network_reachable(account: &EmailAccount, timeout: Duration) -> bool {
    let Ok(addrs) = (account.imap.host.as_str(), account.imap.port).to_socket_addrs() else {
        return false;
    };
    addrs
        .into_iter()
        .any(|addr| TcpStream::connect_timeout(&addr, timeout).is_ok())
}

#[derive(Default)]
struct WorkerInner {
    /// Duplicate socket of the IDLE session while a wait is active, so the
    /// manager can interrupt it by shutting the socket down.
    idle_socket: Option<TcpStream>,
    pending: Option<WakeReason>,
    stop: bool,
}

enum WaitOutcome {
    TimedOut,
    Woke(WakeReason),
    Stop,
}

enum IdleStart {
    Idle,
    Wake(WakeReason),
    Stop,
}

enum RetryDecision {
    Stop,
    Retry { fresh: bool },
}

struct WorkerShared {
    inner: Mutex<WorkerInner>,
    wake: Condvar,
    status: Mutex<LiveStatus>,
    last_attempt_ms: AtomicI64,
    last_success_ms: AtomicI64,
}

impl WorkerShared {
    fn new() -> Self {
        Self {
            inner: Mutex::new(WorkerInner::default()),
            wake: Condvar::new(),
            status: Mutex::new(LiveStatus::default()),
            last_attempt_ms: AtomicI64::new(0),
            last_success_ms: AtomicI64::new(0),
        }
    }

    fn lock_inner(&self) -> std::sync::MutexGuard<'_, WorkerInner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn stopping(&self) -> bool {
        self.lock_inner().stop
    }

    fn request_stop(&self) {
        let socket = {
            let mut inner = self.lock_inner();
            inner.stop = true;
            inner.pending = None;
            inner.idle_socket.take()
        };
        if let Some(socket) = socket {
            let _ = socket.shutdown(Shutdown::Both);
        }
        self.wake.notify_all();
    }

    fn request_wake(&self, reason: WakeReason) {
        let socket = {
            let mut inner = self.lock_inner();
            if inner.stop {
                return;
            }
            inner.pending = Some(reason);
            inner.idle_socket.take()
        };
        if let Some(socket) = socket {
            let _ = socket.shutdown(Shutdown::Both);
        }
        self.wake.notify_all();
    }

    fn wait_for_wake(&self, timeout: Duration) -> WaitOutcome {
        let mut inner = self.lock_inner();
        if inner.stop {
            return WaitOutcome::Stop;
        }
        if let Some(reason) = inner.pending.take() {
            return WaitOutcome::Woke(reason);
        }
        if timeout.is_zero() {
            return WaitOutcome::TimedOut;
        }
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return WaitOutcome::TimedOut;
            }
            let (guard, _) = self
                .wake
                .wait_timeout(inner, remaining)
                .unwrap_or_else(|e| e.into_inner());
            inner = guard;
            if inner.stop {
                return WaitOutcome::Stop;
            }
            if let Some(reason) = inner.pending.take() {
                return WaitOutcome::Woke(reason);
            }
        }
    }

    fn prepare_idle(&self, socket: TcpStream) -> IdleStart {
        let mut inner = self.lock_inner();
        if inner.stop {
            return IdleStart::Stop;
        }
        if let Some(reason) = inner.pending.take() {
            return IdleStart::Wake(reason);
        }
        inner.idle_socket = Some(socket);
        IdleStart::Idle
    }

    fn clear_idle(&self) -> Option<WakeReason> {
        let mut inner = self.lock_inner();
        inner.idle_socket = None;
        inner.pending.take()
    }

    fn mark_attempt(&self) {
        self.last_attempt_ms.store(now_ms(), Ordering::SeqCst);
    }

    fn mark_success(&self) {
        let now = now_ms();
        self.last_attempt_ms.store(now, Ordering::SeqCst);
        self.last_success_ms.store(now, Ordering::SeqCst);
    }

    fn focus_due(&self, min_interval: Duration) -> bool {
        let last = self.last_attempt_ms.load(Ordering::SeqCst);
        last == 0 || now_ms().saturating_sub(last) >= duration_ms(min_interval)
    }

    fn set_status(
        &self,
        service: &EmailService,
        account_id: &str,
        mode: LiveMode,
        error: Option<String>,
        next_retry_ms: Option<i64>,
    ) {
        let mut guard = self.status.lock().unwrap_or_else(|e| e.into_inner());
        let last_success = self.last_success_ms.load(Ordering::SeqCst);
        let next = LiveStatus {
            mode,
            error: error.map(|error| truncate_error(&error)),
            next_retry_ms,
            last_sync_ms: (last_success > 0).then_some(last_success),
        };
        if *guard == next {
            return;
        }
        *guard = next.clone();
        drop(guard);
        service.publish(EmailEvent::Status {
            account_id: account_id.to_owned(),
            status: next,
        });
    }
}

struct ActiveWorker {
    updated_ms: i64,
    shared: Arc<WorkerShared>,
    handle: JoinHandle<()>,
}

#[derive(Default)]
struct WorkerRegistry {
    active: HashMap<String, ActiveWorker>,
    retired: Vec<JoinHandle<()>>,
}

/// Owns the manager thread and the live workers. Stored by [`EmailService`].
pub(crate) struct LiveSync {
    wake_tx: Sender<WakeReason>,
    stop: Arc<AtomicBool>,
    workers: Arc<Mutex<WorkerRegistry>>,
    #[cfg_attr(not(test), allow(dead_code))]
    manager: Mutex<Option<JoinHandle<()>>>,
}

impl LiveSync {
    pub(crate) fn start(service: Arc<EmailService>, config: LiveConfig) -> Self {
        let (wake_tx, wake_rx) = mpsc::channel::<WakeReason>();
        let stop = Arc::new(AtomicBool::new(false));
        let workers = Arc::new(Mutex::new(WorkerRegistry::default()));
        let manager_service = service;
        let manager_stop = stop.clone();
        let manager_workers = workers.clone();
        let manager_config = config;
        let handle = thread::Builder::new()
            .name("email-live-manager".into())
            .spawn(move || {
                manager_main(
                    manager_service,
                    manager_config,
                    manager_stop,
                    manager_workers,
                    wake_rx,
                )
            })
            .ok();
        Self {
            wake_tx,
            stop,
            workers,
            manager: Mutex::new(handle),
        }
    }

    pub(crate) fn wake(&self, reason: WakeReason) {
        let _ = self.wake_tx.send(reason);
    }

    pub(crate) fn status(&self, account_id: &str) -> Option<LiveStatus> {
        let workers = self.workers.lock().unwrap_or_else(|e| e.into_inner());
        workers.active.get(account_id).map(|worker| {
            worker
                .shared
                .status
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
        })
    }

    /// Signals the manager and all workers to stop. Non-blocking: safe from
    /// the app-quit hook where the process is about to exit.
    pub(crate) fn shutdown(&self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.wake_tx.send(WakeReason::Accounts);
        let workers = self.workers.lock().unwrap_or_else(|e| e.into_inner());
        for worker in workers.active.values() {
            worker.shared.request_stop();
        }
    }

    #[cfg(test)]
    pub(crate) fn shutdown_and_wait(&self, timeout: Duration) -> bool {
        self.shutdown();
        let deadline = Instant::now() + timeout;
        loop {
            let manager_done = self
                .manager
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .is_none_or(JoinHandle::is_finished);
            let workers_done = {
                let mut workers = self.workers.lock().unwrap_or_else(|e| e.into_inner());
                workers.active.retain(|_, w| !w.handle.is_finished());
                workers.retired.retain(|handle| !handle.is_finished());
                workers.active.is_empty() && workers.retired.is_empty()
            };
            if manager_done && workers_done {
                if let Some(handle) = self
                    .manager
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take()
                {
                    let _ = handle.join();
                }
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

fn wake_rank(reason: WakeReason) -> u8 {
    match reason {
        WakeReason::Manual => 0,
        WakeReason::Accounts => 1,
        WakeReason::AppFocus => 2,
        WakeReason::Resume | WakeReason::Network => 3,
    }
}

fn manager_main(
    service: Arc<EmailService>,
    config: LiveConfig,
    stop: Arc<AtomicBool>,
    workers: Arc<Mutex<WorkerRegistry>>,
    wake_rx: mpsc::Receiver<WakeReason>,
) {
    let mut last_wall = SystemTime::now();
    let mut last_mono = Instant::now();
    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        reconcile_workers(&service, &config, &stop, &workers);

        let mut reason: Option<WakeReason> = None;
        let remaining =
            (Instant::now() + config.manager_tick).saturating_duration_since(Instant::now());
        if !remaining.is_zero() && !stop.load(Ordering::SeqCst) {
            match wake_rx.recv_timeout(remaining) {
                Ok(wake) => {
                    reason = Some(wake);
                    while let Ok(next) = wake_rx.try_recv() {
                        if reason.is_none_or(|current| wake_rank(next) > wake_rank(current)) {
                            reason = Some(next);
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    stop.store(true, Ordering::SeqCst);
                }
            }
        }
        if stop.load(Ordering::SeqCst) {
            break;
        }

        let wall = SystemTime::now();
        let mono = Instant::now();
        let wall_delta = wall.duration_since(last_wall).unwrap_or_default();
        let mono_delta = mono.duration_since(last_mono);
        let resumed = resume_gap(
            wall_delta,
            mono_delta,
            config.manager_tick,
            config.resume_skew,
        );
        last_wall = wall;
        last_mono = mono;

        if resumed {
            request_wake_all(&workers, WakeReason::Resume, &config, true);
        }
        if let Some(reason) = reason {
            match reason {
                WakeReason::Accounts | WakeReason::Manual => {
                    if !resumed && reason == WakeReason::Manual {
                        request_wake_all(&workers, WakeReason::Manual, &config, true);
                    }
                }
                WakeReason::AppFocus if !resumed => {
                    request_wake_all(&workers, WakeReason::AppFocus, &config, false);
                }
                WakeReason::Resume | WakeReason::Network => {
                    request_wake_all(&workers, reason, &config, true);
                }
                WakeReason::AppFocus => {}
            }
        }
    }

    let targets: Vec<Arc<WorkerShared>> = {
        let workers = workers.lock().unwrap_or_else(|e| e.into_inner());
        workers
            .active
            .values()
            .map(|worker| worker.shared.clone())
            .collect()
    };
    for shared in targets {
        shared.request_stop();
    }
}

fn reconcile_workers(
    service: &Arc<EmailService>,
    config: &LiveConfig,
    stop: &AtomicBool,
    workers: &Mutex<WorkerRegistry>,
) {
    if stop.load(Ordering::SeqCst) {
        return;
    }
    let accounts = match service.store().and_then(|store| store.list_accounts()) {
        Ok(accounts) => accounts,
        Err(_) => return,
    };
    let current_ids: HashSet<&str> = accounts.iter().map(|account| account.id.as_str()).collect();

    let mut to_stop: Vec<Arc<WorkerShared>> = Vec::new();
    {
        let mut registry = workers.lock().unwrap_or_else(|e| e.into_inner());
        let stale: Vec<String> = registry
            .active
            .iter()
            .filter(|(id, worker)| {
                !current_ids.contains(id.as_str())
                    || accounts
                        .iter()
                        .find(|account| account.id == **id)
                        .is_none_or(|account| account.updated_ms != worker.updated_ms)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in stale {
            if let Some(worker) = registry.active.remove(&id) {
                to_stop.push(worker.shared);
                registry.retired.push(worker.handle);
            }
        }
    }
    for shared in to_stop {
        shared.request_stop();
    }

    let additions: Vec<EmailAccount> = {
        let registry = workers.lock().unwrap_or_else(|e| e.into_inner());
        accounts
            .into_iter()
            .filter(|account| !registry.active.contains_key(&account.id))
            .collect()
    };
    for account in additions {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let shared = Arc::new(WorkerShared::new());
        let worker_service = service.clone();
        let worker_shared = shared.clone();
        let worker_config = config.clone();
        let account_id = account.id.clone();
        let updated_ms = account.updated_ms;
        let handle = match thread::Builder::new()
            .name(format!("email-live-{account_id}"))
            .spawn(move || worker_main(worker_service, account_id, worker_shared, worker_config))
        {
            Ok(handle) => handle,
            Err(_) => continue,
        };
        let mut registry = workers.lock().unwrap_or_else(|e| e.into_inner());
        registry.active.insert(
            account.id,
            ActiveWorker {
                updated_ms,
                shared,
                handle,
            },
        );
    }
}

fn request_wake_all(
    workers: &Mutex<WorkerRegistry>,
    reason: WakeReason,
    config: &LiveConfig,
    force: bool,
) {
    let targets: Vec<Arc<WorkerShared>> = {
        let workers = workers.lock().unwrap_or_else(|e| e.into_inner());
        workers
            .active
            .values()
            .map(|worker| worker.shared.clone())
            .collect()
    };
    for shared in targets {
        if !force && reason == WakeReason::AppFocus && !shared.focus_due(config.focus_min_interval)
        {
            continue;
        }
        shared.request_wake(reason);
    }
}

fn wait_retry(
    shared: &WorkerShared,
    delay: Duration,
    probe: Option<&EmailAccount>,
    config: &LiveConfig,
) -> RetryDecision {
    let mut remaining = delay;
    let probe_every = if probe.is_some() {
        config.network_probe_interval.max(Duration::from_millis(10))
    } else {
        delay.max(Duration::from_millis(1))
    };
    while !remaining.is_zero() {
        let chunk = remaining.min(probe_every);
        let started = Instant::now();
        match shared.wait_for_wake(chunk) {
            WaitOutcome::Stop => return RetryDecision::Stop,
            WaitOutcome::Woke(reason) => match reason {
                WakeReason::AppFocus if !shared.focus_due(config.focus_min_interval) => {
                    remaining = remaining.saturating_sub(started.elapsed());
                }
                WakeReason::AppFocus | WakeReason::Accounts => {
                    return RetryDecision::Retry { fresh: false };
                }
                WakeReason::Resume | WakeReason::Network | WakeReason::Manual => {
                    return RetryDecision::Retry { fresh: true };
                }
            },
            WaitOutcome::TimedOut => {
                remaining = remaining.saturating_sub(started.elapsed());
                if let Some(account) = probe {
                    if network_reachable(account, config.network_probe_timeout) {
                        return RetryDecision::Retry { fresh: true };
                    }
                }
            }
        }
    }
    RetryDecision::Retry { fresh: false }
}

fn backoff_wait(
    service: &EmailService,
    account_id: &str,
    shared: &WorkerShared,
    config: &LiveConfig,
    backoff: &mut Backoff,
    error: &str,
    account: &EmailAccount,
) -> RetryDecision {
    let delay = backoff.next_delay();
    let retry_at = now_ms().saturating_add(duration_ms(delay));
    shared.set_status(
        service,
        account_id,
        LiveMode::Backoff,
        Some(error.to_owned()),
        Some(retry_at),
    );
    let probe = is_network_error(error).then_some(account);
    wait_retry(shared, delay, probe, config)
}

enum SyncStep {
    Stop,
    Done(SyncReport),
}

fn run_sync(
    service: &EmailService,
    account: &EmailAccount,
    session: &mut imap_client::ImapSession,
    shared: &WorkerShared,
    config: &LiveConfig,
) -> SyncStep {
    loop {
        match service.sync_account_session(account, session) {
            Ok(report) => return SyncStep::Done(report),
            Err(error) if error == SYNC_BUSY_MESSAGE => {
                // A manual sync is in flight on another connection. Wait a
                // moment and retry instead of opening a second sync.
                match shared.wait_for_wake(config.debounce) {
                    WaitOutcome::Stop => return SyncStep::Stop,
                    _ => continue,
                }
            }
            Err(error) => {
                return SyncStep::Done(SyncReport {
                    account_id: account.id.clone(),
                    folders: 0,
                    new_messages: 0,
                    updated_flags: 0,
                    error: Some(error),
                    finished_ms: now_ms(),
                });
            }
        }
    }
}

fn worker_main(
    service: Arc<EmailService>,
    account_id: String,
    shared: Arc<WorkerShared>,
    config: LiveConfig,
) {
    let mut idle_supported: Option<bool> = None;
    let mut idle_allowed = true;
    let mut backoff = Backoff::new(config.backoff_base, config.backoff_max);
    let mut vault_backoff = Backoff::new(config.vault_retry, config.vault_retry);

    'worker: loop {
        if shared.stopping() {
            break;
        }
        let account = match service
            .store()
            .and_then(|store| store.get_account(&account_id))
        {
            Ok(Some(account)) => account,
            Ok(None) => break,
            Err(error) => {
                let retry_at = now_ms().saturating_add(duration_ms(config.vault_retry));
                shared.set_status(
                    &service,
                    &account_id,
                    LiveMode::Backoff,
                    Some(error),
                    Some(retry_at),
                );
                match wait_retry(&shared, config.vault_retry, None, &config) {
                    RetryDecision::Stop => break,
                    RetryDecision::Retry { fresh } => {
                        if fresh {
                            backoff.reset();
                        }
                        continue 'worker;
                    }
                }
            }
        };

        let (username, password) = match service.credentials_for(&account) {
            Ok(credentials) => credentials,
            Err(error) => {
                let delay = vault_backoff.next_delay();
                let retry_at = now_ms().saturating_add(duration_ms(delay));
                shared.set_status(
                    &service,
                    &account_id,
                    LiveMode::VaultLocked,
                    Some(error),
                    Some(retry_at),
                );
                match wait_retry(&shared, delay, None, &config) {
                    RetryDecision::Stop => break,
                    RetryDecision::Retry { fresh } => {
                        if fresh {
                            vault_backoff.reset();
                        }
                        continue 'worker;
                    }
                }
            }
        };

        shared.mark_attempt();
        shared.set_status(&service, &account_id, LiveMode::Connecting, None, None);
        let mut session = match imap_client::login(&account.imap, &username, &password) {
            Ok(session) => session,
            Err(error) => {
                match backoff_wait(
                    &service,
                    &account_id,
                    &shared,
                    &config,
                    &mut backoff,
                    &error,
                    &account,
                ) {
                    RetryDecision::Stop => break,
                    RetryDecision::Retry { fresh } => {
                        if fresh {
                            backoff.reset();
                        }
                        continue 'worker;
                    }
                }
            }
        };

        if idle_allowed && idle_supported.is_none() {
            match session.supports_idle() {
                Ok(supported) => idle_supported = Some(supported),
                Err(error) => {
                    let _ = session.logout();
                    match backoff_wait(
                        &service,
                        &account_id,
                        &shared,
                        &config,
                        &mut backoff,
                        &error,
                        &account,
                    ) {
                        RetryDecision::Stop => break,
                        RetryDecision::Retry { fresh } => {
                            if fresh {
                                backoff.reset();
                            }
                            continue 'worker;
                        }
                    }
                }
            }
        }

        shared.set_status(&service, &account_id, LiveMode::Syncing, None, None);
        let report = match run_sync(&service, &account, &mut session, &shared, &config) {
            SyncStep::Stop => {
                let _ = session.logout();
                break 'worker;
            }
            SyncStep::Done(report) => report,
        };
        if let Some(error) = report.error.clone() {
            let _ = session.logout();
            match backoff_wait(
                &service,
                &account_id,
                &shared,
                &config,
                &mut backoff,
                &error,
                &account,
            ) {
                RetryDecision::Stop => break,
                RetryDecision::Retry { fresh } => {
                    if fresh {
                        backoff.reset();
                    }
                    continue 'worker;
                }
            }
        } else {
            backoff.reset();
            shared.mark_success();
        }

        if idle_allowed && idle_supported == Some(true) {
            'idle: loop {
                if shared.stopping() {
                    let _ = session.logout();
                    break 'worker;
                }
                if let Err(error) = session.select("INBOX") {
                    let _ = session.logout();
                    match backoff_wait(
                        &service,
                        &account_id,
                        &shared,
                        &config,
                        &mut backoff,
                        &error,
                        &account,
                    ) {
                        RetryDecision::Stop => break 'worker,
                        RetryDecision::Retry { fresh } => {
                            if fresh {
                                backoff.reset();
                            }
                            break 'idle;
                        }
                    }
                }
                let socket = match session.control_handle() {
                    Ok(socket) => socket,
                    Err(error) => {
                        let _ = session.logout();
                        match backoff_wait(
                            &service,
                            &account_id,
                            &shared,
                            &config,
                            &mut backoff,
                            &error,
                            &account,
                        ) {
                            RetryDecision::Stop => break 'worker,
                            RetryDecision::Retry { fresh } => {
                                if fresh {
                                    backoff.reset();
                                }
                                break 'idle;
                            }
                        }
                    }
                };
                match shared.prepare_idle(socket) {
                    IdleStart::Stop => {
                        let _ = session.logout();
                        break 'worker;
                    }
                    IdleStart::Wake(reason) => {
                        let _ = session.logout();
                        if matches!(
                            reason,
                            WakeReason::Resume | WakeReason::Network | WakeReason::Manual
                        ) {
                            backoff.reset();
                        }
                        break 'idle;
                    }
                    IdleStart::Idle => {}
                }

                shared.set_status(&service, &account_id, LiveMode::Idle, None, None);
                let outcome = session.wait_idle(config.idle_keepalive);
                let pending = shared.clear_idle();
                if shared.stopping() {
                    let _ = session.logout();
                    break 'worker;
                }
                match outcome {
                    Ok(()) => {
                        // Coalesce a burst of server notifications.
                        if matches!(shared.wait_for_wake(config.debounce), WaitOutcome::Stop) {
                            let _ = session.logout();
                            break 'worker;
                        }
                        shared.mark_attempt();
                        shared.set_status(&service, &account_id, LiveMode::Syncing, None, None);
                        let report =
                            match run_sync(&service, &account, &mut session, &shared, &config) {
                                SyncStep::Stop => {
                                    let _ = session.logout();
                                    break 'worker;
                                }
                                SyncStep::Done(report) => report,
                            };
                        if let Some(error) = report.error.clone() {
                            let _ = session.logout();
                            match backoff_wait(
                                &service,
                                &account_id,
                                &shared,
                                &config,
                                &mut backoff,
                                &error,
                                &account,
                            ) {
                                RetryDecision::Stop => break 'worker,
                                RetryDecision::Retry { fresh } => {
                                    if fresh {
                                        backoff.reset();
                                    }
                                    break 'idle;
                                }
                            }
                        }
                        backoff.reset();
                        shared.mark_success();
                        continue 'idle;
                    }
                    Err(error) => {
                        if let Some(reason) = pending {
                            let _ = session.logout();
                            if matches!(
                                reason,
                                WakeReason::Resume | WakeReason::Network | WakeReason::Manual
                            ) {
                                backoff.reset();
                            }
                            break 'idle;
                        }
                        match error {
                            IdleError::Connection(message) => {
                                let _ = session.logout();
                                match backoff_wait(
                                    &service,
                                    &account_id,
                                    &shared,
                                    &config,
                                    &mut backoff,
                                    &message,
                                    &account,
                                ) {
                                    RetryDecision::Stop => break 'worker,
                                    RetryDecision::Retry { fresh } => {
                                        if fresh {
                                            backoff.reset();
                                        }
                                        break 'idle;
                                    }
                                }
                            }
                            IdleError::Rejected(_message) => {
                                // The server advertised IDLE but rejected or
                                // broke the command. Drop the session and poll
                                // from the next cycle; polling is the safe
                                // fallback, never a dead worker.
                                idle_allowed = false;
                                let _ = session.logout();
                                break 'idle;
                            }
                        }
                    }
                }
            }
            continue 'worker;
        }

        // Polling fallback (server without IDLE, or IDLE rejected).
        let _ = session.logout();
        let next_poll = Instant::now() + config.poll_interval;
        loop {
            if shared.stopping() {
                break 'worker;
            }
            let wait = next_poll.saturating_duration_since(Instant::now());
            shared.set_status(&service, &account_id, LiveMode::Polling, None, None);
            match shared.wait_for_wake(wait) {
                WaitOutcome::Stop => break 'worker,
                WaitOutcome::TimedOut => break,
                WaitOutcome::Woke(reason) => {
                    if reason == WakeReason::AppFocus
                        && !shared.focus_due(config.focus_min_interval)
                    {
                        continue;
                    }
                    break;
                }
            }
        }
        continue 'worker;
    }

    shared.set_status(&service, &account_id, LiveMode::Off, None, None);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::email::mock::{fixture_message, IdleMode, MockFolder, MockImapServer};
    use crate::email::types::{EmailAccount, MessageQuery, ServerConfig, SpecialFolder, TlsMode};
    use crate::email::EmailService;
    use zeroize::Zeroizing;

    const USER: &str = "user@example.com";
    const PASS: &str = "secret-password";

    fn test_account(port: u16) -> EmailAccount {
        EmailAccount {
            id: "acc_live".into(),
            name: "Test".into(),
            address: USER.into(),
            username: USER.into(),
            imap: ServerConfig::new("127.0.0.1", port, TlsMode::None),
            smtp: ServerConfig::new("127.0.0.1", 1, TlsMode::None),
            vault_entry_id: "ent_live".into(),
            created_ms: 1,
            updated_ms: 100,
        }
    }

    fn fixture_server(mode: IdleMode) -> MockImapServer {
        let inbox = MockFolder::new("INBOX", &[], 7).with_message(fixture_message(
            1,
            "Alice <alice@example.com>",
            "Hello",
            "Hi there",
            &[],
        ));
        MockImapServer::start_with_mode(
            vec![
                inbox,
                MockFolder::new("Sent", &["\\Sent"], 7),
                MockFolder::new("Drafts", &["\\Drafts"], 7),
                MockFolder::new("Archive", &["\\Archive"], 7),
                MockFolder::new("Trash", &["\\Trash"], 7),
            ],
            USER,
            PASS,
            mode,
        )
    }

    fn live_config() -> LiveConfig {
        LiveConfig {
            poll_interval: Duration::from_millis(150),
            backoff_base: Duration::from_millis(60),
            backoff_max: Duration::from_millis(300),
            idle_keepalive: Duration::from_secs(2),
            network_probe_interval: Duration::from_millis(40),
            network_probe_timeout: Duration::from_millis(150),
            focus_min_interval: Duration::from_millis(20),
            debounce: Duration::from_millis(20),
            vault_retry: Duration::from_millis(80),
            manager_tick: Duration::from_millis(30),
            resume_skew: Duration::from_millis(20),
        }
    }

    fn live_service(dir: &std::path::Path) -> Arc<EmailService> {
        Arc::new(
            EmailService::start_with_credentials(dir.join("email"), |account| {
                Ok((account.username.clone(), Zeroizing::new(PASS.to_owned())))
            })
            .expect("service"),
        )
    }

    fn seed_account(service: &EmailService, account: &EmailAccount) {
        let store = service.store().expect("store");
        store.upsert_account(account).expect("account");
    }

    fn wait_event<F>(
        events: &mut EmailEvents,
        timeout: Duration,
        mut predicate: F,
    ) -> Option<EmailEvent>
    where
        F: FnMut(&EmailEvent) -> bool,
    {
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return None;
            }
            match events.try_recv() {
                EventPoll::Event(event) if predicate(&event) => return Some(event),
                EventPoll::Event(_) | EventPoll::Lagged => continue,
                EventPoll::Empty => thread::sleep(Duration::from_millis(5)),
                EventPoll::Closed => return None,
            }
        }
    }

    fn wait_status<F>(
        service: &EmailService,
        timeout: Duration,
        mut predicate: F,
    ) -> Option<LiveStatus>
    where
        F: FnMut(&LiveStatus) -> bool,
    {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = service.live_status("acc_live") {
                if predicate(&status) {
                    return Some(status);
                }
            }
            if Instant::now() >= deadline {
                return None;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn wait_inbox_count(service: &EmailService, expected: usize, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if let Ok(messages) = service.messages(&MessageQuery {
                account_id: Some("acc_live".into()),
                folder_special: Some(SpecialFolder::Inbox),
                limit: 50,
                ..Default::default()
            }) {
                if messages.len() == expected {
                    return true;
                }
            }
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn backoff_doubles_to_its_cap_and_resets() {
        let mut backoff = Backoff::new(Duration::from_secs(15), Duration::from_secs(60));
        assert_eq!(backoff.next_delay(), Duration::from_secs(15));
        assert_eq!(backoff.next_delay(), Duration::from_secs(30));
        assert_eq!(backoff.next_delay(), Duration::from_secs(60));
        assert_eq!(backoff.next_delay(), Duration::from_secs(60));
        backoff.reset();
        assert_eq!(backoff.next_delay(), Duration::from_secs(15));
    }

    #[test]
    fn suspend_resume_is_detected_from_either_clock() {
        let tick = Duration::from_secs(2);
        let skew = Duration::from_secs(30);
        // Normal tick.
        assert!(!resume_gap(
            Duration::from_secs(2),
            Duration::from_secs(2),
            tick,
            skew
        ));
        // The wall clock jumped far beyond monotonic time (monotonic paused).
        assert!(resume_gap(
            Duration::from_secs(600),
            Duration::from_secs(2),
            tick,
            skew
        ));
        // The monotonic loop woke minutes late (both clocks advanced).
        assert!(resume_gap(
            Duration::from_secs(600),
            Duration::from_secs(600),
            tick,
            skew
        ));
    }

    #[test]
    fn network_error_classification_keeps_auth_and_vault_apart() {
        assert!(is_network_error(
            "Cannot connect to imap.example.com:993: refused"
        ));
        assert!(is_network_error("INBOX: UID FETCH: IO error: timed out"));
        assert!(!is_network_error(
            "IMAP login failed: No Response: [AUTHENTICATIONFAILED]"
        ));
        assert!(!is_network_error("Vault: locked"));
        assert!(!is_network_error("The vault is not initialized"));
    }

    #[test]
    fn reachability_probe_tells_open_and_closed_ports_apart() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listener");
        let port = listener.local_addr().expect("addr").port();
        let account = test_account(port);
        assert!(network_reachable(&account, Duration::from_millis(200)));
        drop(listener);
        let closed = test_account(1);
        assert!(!network_reachable(&closed, Duration::from_millis(200)));
    }

    #[test]
    fn idle_worker_syncs_and_delivers_new_mail_without_manual_refresh() {
        let server = fixture_server(IdleMode::Supported);
        let dir = tempfile::tempdir().expect("tempdir");
        let service = live_service(dir.path());
        let account = test_account(server.port());
        seed_account(&service, &account);
        let mut events = service.subscribe_events();
        service
            .start_live_sync_with(live_config())
            .expect("live sync");

        let initial = wait_event(
            &mut events,
            Duration::from_secs(3),
            |event| matches!(event, EmailEvent::Mailbox { new_messages, .. } if *new_messages >= 1),
        )
        .expect("initial sync event");
        let EmailEvent::Mailbox {
            account_unread,
            total_unread,
            ..
        } = initial
        else {
            unreachable!()
        };
        assert_eq!(account_unread, 1);
        assert_eq!(total_unread, 1);

        // The worker reuses its session and parks on INBOX with IDLE.
        assert!(server.wait_for_idle(Duration::from_secs(3)));
        assert!(wait_status(&service, Duration::from_secs(2), |status| {
            status.mode == LiveMode::Idle
        })
        .is_some());

        // New mail arrives on the server; the IDLE notification must refresh
        // the SQLite cache and broadcast the new unread totals with no manual
        // sync call from the UI.
        server.add_message(
            "INBOX",
            fixture_message(2, "Bob <bob@example.com>", "Live push", "Body", &[]),
        );
        let pushed = wait_event(&mut events, Duration::from_secs(3), |event| {
            matches!(event, EmailEvent::Mailbox { new_messages, account_unread, .. } if *new_messages >= 1 && *account_unread >= 2)
        })
        .expect("pushed mail event");
        let EmailEvent::Mailbox {
            new_messages,
            account_unread,
            total_unread,
            ..
        } = pushed
        else {
            unreachable!()
        };
        assert_eq!(new_messages, 1);
        assert_eq!(account_unread, 2);
        assert_eq!(total_unread, 2);
        assert!(wait_inbox_count(&service, 2, Duration::from_secs(2)));

        // One live session, no duplicate full syncs racing it: the mock saw a
        // single IDLE handshake for the push, and the session re-entered IDLE.
        assert!(server.wait_for_idle(Duration::from_secs(3)));
        assert!(service.stop_live_sync_and_wait(Duration::from_secs(3)));
    }

    #[test]
    fn server_without_idle_falls_back_to_polling() {
        let server = fixture_server(IdleMode::Unsupported);
        let dir = tempfile::tempdir().expect("tempdir");
        let service = live_service(dir.path());
        let account = test_account(server.port());
        seed_account(&service, &account);
        let mut events = service.subscribe_events();
        let mut config = live_config();
        config.poll_interval = Duration::from_millis(120);
        service.start_live_sync_with(config).expect("live sync");

        assert!(wait_event(&mut events, Duration::from_secs(3), |event| {
            matches!(event, EmailEvent::Mailbox { new_messages, .. } if *new_messages >= 1)
        })
        .is_some());
        assert!(wait_status(&service, Duration::from_secs(2), |status| {
            status.mode == LiveMode::Polling
        })
        .is_some());
        server.add_message(
            "INBOX",
            fixture_message(2, "Carol <carol@example.com>", "Polled", "Body", &[]),
        );
        let polled = wait_event(
            &mut events,
            Duration::from_secs(3),
            |event| matches!(event, EmailEvent::Mailbox { new_messages, account_unread, .. } if *new_messages >= 1 && *account_unread >= 2),
        );
        assert!(polled.is_some(), "polling should deliver new mail");
        assert!(
            !server
                .commands()
                .iter()
                .any(|command| command.contains("IDLE")),
            "IDLE must not be issued when the server does not advertise it: {:?}",
            server.commands()
        );
        assert!(service.stop_live_sync_and_wait(Duration::from_secs(3)));
    }

    #[test]
    fn rejected_idle_falls_back_to_polling_instead_of_dropping_mail() {
        let server = fixture_server(IdleMode::Rejected);
        let dir = tempfile::tempdir().expect("tempdir");
        let service = live_service(dir.path());
        let account = test_account(server.port());
        seed_account(&service, &account);
        let mut events = service.subscribe_events();
        let mut config = live_config();
        config.poll_interval = Duration::from_millis(120);
        service.start_live_sync_with(config).expect("live sync");

        assert!(wait_event(&mut events, Duration::from_secs(3), |event| {
            matches!(event, EmailEvent::Mailbox { new_messages, .. } if *new_messages >= 1)
        })
        .is_some());
        // The server advertised IDLE but rejected the command: the worker
        // must recover and poll instead of dying or spinning on the failure.
        assert!(wait_status(&service, Duration::from_secs(3), |status| {
            status.mode == LiveMode::Polling
        })
        .is_some());
        server.add_message(
            "INBOX",
            fixture_message(2, "Dan <dan@example.com>", "After fallback", "Body", &[]),
        );
        assert!(wait_event(&mut events, Duration::from_secs(3), |event| {
            matches!(event, EmailEvent::Mailbox { new_messages, account_unread, .. } if *new_messages >= 1 && *account_unread >= 2)
        })
        .is_some());
        assert!(service.stop_live_sync_and_wait(Duration::from_secs(3)));
    }

    #[test]
    fn connection_failure_backs_off_and_recovers_without_manual_action() {
        let server = fixture_server(IdleMode::Supported);
        let dir = tempfile::tempdir().expect("tempdir");
        let service = live_service(dir.path());
        let account = test_account(server.port());
        seed_account(&service, &account);
        let mut events = service.subscribe_events();
        service
            .start_live_sync_with(live_config())
            .expect("live sync");
        assert!(wait_event(&mut events, Duration::from_secs(3), |event| {
            matches!(event, EmailEvent::Mailbox { new_messages, .. } if *new_messages >= 1)
        })
        .is_some());
        assert!(wait_status(&service, Duration::from_secs(2), |status| {
            status.mode == LiveMode::Idle
        })
        .is_some());

        // The server goes away: the IDLE connection breaks and the worker
        // enters backoff instead of busy-looping.
        server.set_outage(true);
        assert!(wait_status(&service, Duration::from_secs(3), |status| {
            status.mode == LiveMode::Backoff
        })
        .is_some());

        // The server returns; the capped backoff retries and delivery resumes.
        server.set_outage(false);
        assert!(wait_status(&service, Duration::from_secs(3), |status| {
            status.mode == LiveMode::Idle
        })
        .is_some());
        assert!(server.wait_for_idle(Duration::from_secs(3)));
        server.add_message(
            "INBOX",
            fixture_message(2, "Eve <eve@example.com>", "Recovered", "Body", &[]),
        );
        assert!(wait_event(&mut events, Duration::from_secs(3), |event| {
            matches!(event, EmailEvent::Mailbox { new_messages, account_unread, .. } if *new_messages >= 1 && *account_unread >= 2)
        })
        .is_some());
        assert!(service.stop_live_sync_and_wait(Duration::from_secs(3)));
    }

    #[test]
    fn focus_wake_triggers_a_poll_without_waiting_for_the_interval() {
        let server = fixture_server(IdleMode::Unsupported);
        let dir = tempfile::tempdir().expect("tempdir");
        let service = live_service(dir.path());
        let account = test_account(server.port());
        seed_account(&service, &account);
        let mut events = service.subscribe_events();
        let mut config = live_config();
        config.poll_interval = Duration::from_secs(60);
        config.focus_min_interval = Duration::from_millis(0);
        service.start_live_sync_with(config).expect("live sync");
        assert!(wait_event(&mut events, Duration::from_secs(3), |event| {
            matches!(event, EmailEvent::Mailbox { new_messages, .. } if *new_messages >= 1)
        })
        .is_some());
        assert!(wait_status(&service, Duration::from_secs(2), |status| {
            status.mode == LiveMode::Polling
        })
        .is_some());
        server.add_message(
            "INBOX",
            fixture_message(2, "Fay <fay@example.com>", "On focus", "Body", &[]),
        );
        // Without the wake the next poll is 60s away; the focus trigger must
        // sync now.
        service.wake(WakeReason::AppFocus);
        assert!(wait_event(&mut events, Duration::from_secs(2), |event| {
            matches!(event, EmailEvent::Mailbox { new_messages, .. } if *new_messages >= 1)
        })
        .is_some());
        assert!(service.stop_live_sync_and_wait(Duration::from_secs(3)));
    }

    #[test]
    fn vault_failure_is_reported_quietly_and_start_is_idempotent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = Arc::new(
            EmailService::start_with_credentials(dir.path().join("email"), |_| {
                Err("Vault: locked".into())
            })
            .expect("service"),
        );
        let account = test_account(1);
        seed_account(&service, &account);
        let mut events = service.subscribe_events();
        service
            .start_live_sync_with(live_config())
            .expect("live sync");
        service
            .start_live_sync_with(live_config())
            .expect("idempotent start");
        let status = wait_status(&service, Duration::from_secs(2), |status| {
            status.mode == LiveMode::VaultLocked
        })
        .expect("vault locked status");
        assert!(status.error.as_deref().unwrap_or("").contains("Vault"));
        assert!(status.next_retry_ms.is_some());
        // A second start must not spawn a duplicate worker: after the first
        // status settles, no second worker starts its own Connecting cycle.
        let _ = wait_event(&mut events, Duration::from_millis(120), |_| true);
        let before = wait_status(&service, Duration::from_secs(1), |status| {
            status.mode == LiveMode::VaultLocked
        });
        service
            .start_live_sync_with(live_config())
            .expect("idempotent start");
        let after = wait_status(&service, Duration::from_millis(50), |status| {
            status.mode == LiveMode::VaultLocked
        });
        assert_eq!(before, after);
        assert!(service.stop_live_sync_and_wait(Duration::from_secs(3)));
    }

    #[test]
    fn local_read_state_changes_publish_the_reconciled_unread_total() {
        let server = fixture_server(IdleMode::Supported);
        let dir = tempfile::tempdir().expect("tempdir");
        let service = live_service(dir.path());
        let account = test_account(server.port());
        seed_account(&service, &account);
        let mut events = service.subscribe_events();
        service
            .start_live_sync_with(live_config())
            .expect("live sync");
        assert!(wait_event(&mut events, Duration::from_secs(3), |event| {
            matches!(event, EmailEvent::Mailbox { account_unread, .. } if *account_unread == 1)
        })
        .is_some());
        let message = service
            .messages(&MessageQuery {
                account_id: Some("acc_live".into()),
                folder_special: Some(SpecialFolder::Inbox),
                limit: 10,
                ..Default::default()
            })
            .expect("messages")
            .into_iter()
            .next()
            .expect("seeded message");

        // Marking read from the UI must broadcast Local with the new total so
        // the Shell badge and any listener reconcile immediately.
        service
            .set_flags(message.id, Some(true), None)
            .expect("mark read");
        assert!(wait_event(&mut events, Duration::from_secs(2), |event| {
            matches!(event, EmailEvent::Local { account_id, total_unread } if account_id == "acc_live" && *total_unread == 0)
        })
        .is_some());

        // Marking unread again raises the same total back to 1.
        service
            .set_flags(message.id, Some(false), None)
            .expect("mark unread");
        assert!(wait_event(&mut events, Duration::from_secs(2), |event| {
            matches!(event, EmailEvent::Local { account_id, total_unread } if account_id == "acc_live" && *total_unread == 1)
        })
        .is_some());
        assert_eq!(service.total_unread().expect("total"), 1);
        assert!(service.stop_live_sync_and_wait(Duration::from_secs(3)));
    }

    #[test]
    fn account_added_while_running_is_picked_up_by_the_manager() {
        let server = fixture_server(IdleMode::Supported);
        let dir = tempfile::tempdir().expect("tempdir");
        let service = live_service(dir.path());
        let mut events = service.subscribe_events();
        service
            .start_live_sync_with(live_config())
            .expect("live sync");
        let account = test_account(server.port());
        // The Shell/Settings path calls accounts_changed after inserting.
        seed_account(&service, &account);
        service.wake(WakeReason::Accounts);
        assert!(wait_event(&mut events, Duration::from_secs(3), |event| {
            matches!(event, EmailEvent::Mailbox { new_messages, .. } if *new_messages >= 1)
        })
        .is_some());
        assert!(wait_status(&service, Duration::from_secs(2), |status| {
            status.mode == LiveMode::Idle
        })
        .is_some());
        assert!(service.stop_live_sync_and_wait(Duration::from_secs(3)));
    }
}
