use native_code_core::agent::{Approval, Control, Settings};
use native_code_core::{
    provider::{self, Event, Kind, Request},
    store::{Session, Store},
    transcript::{Row, Transcript},
};
use std::path::PathBuf;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;
#[cfg(test)]
mod attachment_tests;
pub(crate) mod contributions;
#[cfg(test)]
mod fallback_tests;
#[cfg(all(test, unix))]
mod follow_up_tests;
mod handoff;
#[cfg(all(test, unix))]
mod handoff_tests;
#[cfg(test)]
mod note_tests;
mod persistence;
pub(crate) mod remote;
mod row_queue;
pub(crate) use row_queue::{RowWriteQueue, RowWriters};
#[cfg(test)]
mod removed_notes_tests;
mod visual_discovery;
#[cfg(all(test, unix))]
mod visual_tests;
use persistence::PendingSave;
pub(crate) type Database = Arc<Mutex<Store>>;

/// Read-only connection cache by writer identity. `Weak` entries let a dead
/// store's reader be discarded, and the pointer check prevents reuse.
static READ_STORES: std::sync::LazyLock<
    std::sync::RwLock<
        std::collections::HashMap<usize, (std::sync::Weak<Mutex<Store>>, Arc<Mutex<Store>>)>,
    >,
> = std::sync::LazyLock::new(|| std::sync::RwLock::new(std::collections::HashMap::new()));

/// A read connection that never waits behind a save on the writer lock.
/// Falls back to the writer for in-memory stores or if opening fails.
#[derive(Clone)]
pub(crate) struct ReadStore {
    inner: Arc<Mutex<Store>>,
}
impl ReadStore {
    pub(crate) fn lock(&self) -> Result<std::sync::MutexGuard<'_, Store>, String> {
        let started = std::time::Instant::now();
        let guard = self
            .inner
            .lock()
            .map_err(|_| "Native session store unavailable".to_string())?;
        let waited = started.elapsed();
        if waited >= SLOW_STORE {
            log::warn!(
                target: "native_code_gpui::app_log",
                "Waited {} ms for the read session store ({})",
                waited.as_millis(),
                std::thread::current().name().unwrap_or("worker"),
            );
        }
        Ok(guard)
    }
}

pub(crate) fn read_store(store: &Database) -> ReadStore {
    let key = Arc::as_ptr(store) as usize;
    if let Ok(cache) = READ_STORES.read() {
        if let Some((weak, reader)) = cache.get(&key) {
            if weak
                .upgrade()
                .is_some_and(|writer| Arc::ptr_eq(&writer, store))
            {
                return ReadStore {
                    inner: reader.clone(),
                };
            }
        }
    }
    let opened = locked(store)
        .and_then(|db| db.open_reader())
        .ok()
        .map(|reader| Arc::new(Mutex::new(reader)));
    match opened {
        Some(reader) => {
            if let Ok(mut cache) = READ_STORES.write() {
                cache.insert(key, (Arc::downgrade(store), reader.clone()));
            }
            ReadStore { inner: reader }
        }
        None => ReadStore {
            inner: store.clone(),
        },
    }
}

/// A project-less session stores `~` as its cwd so every surface recognizes
/// "Sin proyecto"; provider processes still need a real directory (the user's
/// home) to spawn in.
/// Routes a Bot's desktop tools for one turn. None without the desktops service,
/// which leaves the Bot without a desktop rather than on the user's.
fn bot_desktop_router(
    session: i64,
    bot: &native_code_core::bot::Bot,
    settings: &Settings,
    capabilities: native_code_core::capabilities::EffectiveCapabilities,
) -> Option<Arc<native_code_core::desktops::TurnRouter>> {
    use native_code_core::desktops;
    let service = desktops::global()?;
    service.refresh_soon();
    let connected = native_code_core::sandbox::global().is_some_and(|sandbox| {
        sandbox
            .providers()
            .iter()
            .any(|provider| provider.enabled && provider.has_key)
    });
    let (owner, input) = desktops::turn_policy(
        session,
        bot,
        settings,
        capabilities,
        service.config().default_place,
        connected,
    );
    Some(Arc::new(desktops::TurnRouter::new(
        service,
        native_code_core::computer::global(),
        owner,
        input,
    )))
}

/// Compact operator guidance. It travels in the control layer (system prompt
/// or staged instructions) for normal harnesses and inline only for engines
/// without control; the full action catalog stays one on-demand `app help`
/// call away.
fn operator_app_prompt(cli: &std::path::Path) -> String {
    let cli = shlex_quote(&cli.to_string_lossy());
    format!(
        "You have Native Code app access for this project. Use `{cli} app ACTION --json '{{...}}'` (or the `app` MCP tool) for sessions, worktrees, folders, todos, inbox, artifacts and other app actions. Common: sessions.start {{prompt}}, sessions.list {{}}, sessions.send {{sessionId,prompt}}, todos.list {{}}, todos.create {{title}}, worktrees.list {{}}. Run `{cli} app help` or call the `app` tool with action \"help\" for the full action catalog and input fields. Scope is this thread's project. Use todos.* (not legacy notes.*) for actionable To-dos; retry uncertain mutations with the same requestId and identical input."
    )
}

fn execution_cwd(cwd: &str) -> PathBuf {
    if cwd == "~" {
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(std::env::temp_dir)
    } else {
        PathBuf::from(cwd)
    }
}
struct TurnInput {
    summary: Session,
    prompt: String,
    settings: Settings,
}
pub(crate) struct Update {
    pub(crate) worktree_cwd: Option<String>,
    pub(crate) commands: Option<Vec<provider::NativeCommand>>,
    pub(crate) provider_turn_id: Option<String>,
    pub(crate) turn_ready: bool,
    pub(crate) follow_up_delivered: Vec<String>,
    pub(crate) follow_up_errors: Vec<(String, String)>,
    pub(crate) delivered: Option<String>,
    pub(crate) start: usize,
    pub(crate) rows: Vec<Row>,
    pub(crate) provider_id: Option<String>,
    pub(crate) model: Option<String>,
    /// The provider/model that actually answered this turn when a fallback
    /// replaced the selected target. Never changes the thread's selection.
    pub(crate) turn_identity: Option<(String, String, Option<String>)>,
    pub(crate) config_model: Option<String>,
    pub(crate) config_settings: Option<std::collections::HashMap<String, String>>,
    /// A title the host changed since the last update; never written back.
    pub(crate) title: Option<String>,
    pub(crate) context: Option<native_code_core::context::Usage>,
    pub(crate) metrics: Option<native_code_core::agent::TurnMetrics>,
    pub(crate) usage_limit: Option<native_code_core::usage::Limit>,
    /// The tasks a yielded turn still waits on, when that changed.
    pub(crate) background: Option<Vec<provider::BackgroundTask>>,
    pub(crate) approvals: Vec<Approval>,
    pub(crate) approvals_resolved: Vec<String>,
    pub(crate) questions: Vec<native_code_core::agent::Question>,
    pub(crate) questions_resolved: Vec<String>,
    pub(crate) handoff: Option<Option<native_code_core::agent::Handoff>>,
    pub(crate) status: String,
    pub(crate) finished: bool,
}

/// A streaming update may be folded into the next frame's update when it only
/// carries progress: no boundary (finish, approval, question, delivery,
/// configuration, worktree, background or title) may be crossed while merging.
pub(super) fn can_coalesce(update: &Update) -> bool {
    !update.finished
        && update.worktree_cwd.is_none()
        && update.commands.is_none()
        && !update.turn_ready
        && update.follow_up_delivered.is_empty()
        && update.follow_up_errors.is_empty()
        && update.delivered.is_none()
        && update.config_settings.is_none()
        && update.title.is_none()
        && update.handoff.is_none()
        && update.background.is_none()
        && update.approvals.is_empty()
        && update.approvals_resolved.is_empty()
        && update.questions.is_empty()
        && update.questions_resolved.is_empty()
}

/// Folds `next` into `target` as one row patch. Returns `next` back (leaving
/// `target` untouched) when the two updates cannot be represented as one patch.
pub(super) fn coalesce_into(target: &mut Update, next: Update) -> Result<(), Update> {
    if !can_coalesce(&next) || next.start > target.start + target.rows.len() {
        return Err(next);
    }
    if next.start <= target.start {
        target.start = next.start;
        target.rows = next.rows;
    } else {
        target.rows.truncate(next.start - target.start);
        target.rows.extend(next.rows);
    }
    target.provider_turn_id = next.provider_turn_id.or(target.provider_turn_id.take());
    target.provider_id = next.provider_id.or(target.provider_id.take());
    target.model = next.model.or(target.model.take());
    target.turn_identity = next.turn_identity.or(target.turn_identity.take());
    target.config_model = next.config_model.or(target.config_model.take());
    target.context = next.context.or(target.context.take());
    target.metrics = next.metrics.or(target.metrics.take());
    target.usage_limit = next.usage_limit.or(target.usage_limit.take());
    if !next.status.is_empty() {
        target.status = next.status;
    }
    Ok(())
}

#[cfg(test)]
mod stream_coalesce_tests {
    use super::*;

    fn progress(start: usize, rows: Vec<Row>, status: &str) -> Update {
        Update {
            worktree_cwd: None,
            commands: None,
            provider_turn_id: None,
            turn_ready: false,
            follow_up_delivered: Vec::new(),
            follow_up_errors: Vec::new(),
            delivered: None,
            start,
            rows,
            provider_id: None,
            model: None,
            turn_identity: None,
            config_model: None,
            config_settings: None,
            title: None,
            context: None,
            metrics: None,
            usage_limit: None,
            background: None,
            approvals: Vec::new(),
            approvals_resolved: Vec::new(),
            questions: Vec::new(),
            questions_resolved: Vec::new(),
            handoff: None,
            status: status.into(),
            finished: false,
        }
    }

    fn row(text: &str) -> Row {
        Row {
            role: "assistant".into(),
            text: text.into(),
            first: true,
            sent_at: None,
        }
    }

    #[test]
    fn coalescing_appends_suffixes_and_keeps_the_latest_progress() {
        let mut first = progress(2, vec![row("a"), row("b")], "Working…");
        first.model = Some("m".into());
        let mut next = progress(4, vec![row("c")], "Streaming…");
        next.metrics = Some(Default::default());
        assert!(coalesce_into(&mut first, next).is_ok());
        assert_eq!(first.start, 2);
        let texts: Vec<_> = first.rows.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(texts, ["a", "b", "c"]);
        assert_eq!(first.status, "Streaming…");
        assert_eq!(first.model.as_deref(), Some("m"));
        assert!(first.metrics.is_some());
        // Replacing a row at the same start drops the superseded suffix.
        let replacement = progress(3, vec![row("B2"), row("C2")], "");
        assert!(coalesce_into(&mut first, replacement).is_ok());
        let texts: Vec<_> = first.rows.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(texts, ["a", "B2", "C2"]);
        assert_eq!(first.status, "Streaming…");
    }

    #[test]
    fn coalescing_stops_at_finish_approvals_questions_delivery_and_gaps() {
        for boundary in [
            {
                let mut update = progress(4, vec![row("x")], "");
                update.finished = true;
                update
            },
            {
                let mut update = progress(4, vec![row("x")], "");
                update.approvals.push(native_code_core::agent::Approval {
                    id: "approval".into(),
                    title: String::new(),
                    detail: String::new(),
                    can_remember: false,
                });
                update
            },
            {
                let mut update = progress(4, vec![row("x")], "");
                update.questions.push(native_code_core::agent::Question {
                    id: "question".into(),
                    title: String::new(),
                    items: Vec::new(),
                    auto_resolve_at: None,
                });
                update
            },
            {
                let mut update = progress(4, vec![row("x")], "");
                update.delivered = Some("message".into());
                update
            },
            {
                let mut update = progress(4, vec![row("x")], "");
                update.config_settings = Some(Default::default());
                update
            },
            progress(9, vec![row("gap")], ""),
        ] {
            let mut first = progress(2, vec![row("a"), row("b")], "Working…");
            let snapshot = format!(
                "{:?}",
                first
                    .rows
                    .iter()
                    .map(|r| r.text.clone())
                    .collect::<Vec<_>>()
            );
            let returned = coalesce_into(&mut first, boundary).expect_err("must not merge");
            assert_eq!(returned.start == 9 || returned.start == 4, true);
            assert_eq!(
                snapshot,
                format!(
                    "{:?}",
                    first
                        .rows
                        .iter()
                        .map(|r| r.text.clone())
                        .collect::<Vec<_>>()
                )
            );
            assert_eq!(first.status, "Working…");
        }
    }
}

/// A progress note is one card row, like the other cards a Bot posts.
fn append_note(transcript: &mut Transcript, note: &serde_json::Value) -> usize {
    let at = transcript.begin("bot-card");
    transcript.rows[at].text = note.to_string();
    at
}
fn publish(
    tx: &async_channel::Sender<Update>,
    cancel: &AtomicBool,
    mut update: Update,
) -> Result<(), String> {
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("Stopped".into());
        }
        match tx.try_send(update) {
            Ok(()) => return Ok(()),
            Err(async_channel::TrySendError::Closed(_)) => return Err("Window closed".into()),
            Err(async_channel::TrySendError::Full(value)) => update = value,
        }
        std::thread::sleep(Duration::from_millis(4));
    }
}
/// Incremented whenever a settled turn records usage, so in-memory budget
/// copies know when to refresh.
static USAGE_EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(crate) fn usage_epoch() -> u64 {
    USAGE_EPOCH.load(std::sync::atomic::Ordering::Relaxed)
}

pub(crate) fn note_usage_recorded() {
    USAGE_EPOCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// In-memory budget snapshots by store identity, so send/launch gates read
/// budgets without waiting on the store lock. The weak owner keeps a freed
/// store's snapshot from matching a different store allocated at the same
/// address, as tests with one store at a time do.
struct BudgetSnapshot {
    store: std::sync::Weak<std::sync::Mutex<Store>>,
    overview: native_code_core::usage_ledger::BudgetOverview,
}
static BUDGET_OVERVIEWS: std::sync::LazyLock<
    std::sync::RwLock<std::collections::HashMap<usize, BudgetSnapshot>>,
> = std::sync::LazyLock::new(|| std::sync::RwLock::new(std::collections::HashMap::new()));

fn budget_store_key(store: &Database) -> usize {
    Arc::as_ptr(store) as usize
}

pub(crate) fn publish_budget_overview(
    store: &Database,
    overview: &native_code_core::usage_ledger::BudgetOverview,
) {
    if let Ok(mut snapshots) = BUDGET_OVERVIEWS.write() {
        snapshots.retain(|_, snapshot| snapshot.store.strong_count() > 0);
        snapshots.insert(
            budget_store_key(store),
            BudgetSnapshot {
                store: Arc::downgrade(store),
                overview: overview.clone(),
            },
        );
    }
}

/// The first active budget block for `bot_id` from the last published
/// overview of this store, or the global cap when no Bot is named.
pub(crate) fn budget_block_for(
    store: &Database,
    bot_id: Option<&str>,
) -> Option<native_code_core::usage_ledger::BudgetBlock> {
    let snapshots = BUDGET_OVERVIEWS.read().ok()?;
    let snapshot = snapshots.get(&budget_store_key(store))?;
    if !snapshot
        .store
        .upgrade()
        .is_some_and(|owner| Arc::ptr_eq(&owner, store))
    {
        return None;
    }
    snapshot.overview.block_for(bot_id)
}

/// Longer than this and whoever held the store was visibly holding others up.
const SLOW_HOLD: Duration = Duration::from_millis(100);

/// Where the store is currently held, for contention reports.
static STORE_HOLDER: std::sync::Mutex<Option<&'static std::panic::Location<'static>>> =
    std::sync::Mutex::new(None);

/// The UI thread, once `main` has marked it. Used only by development builds
/// to report store access from the interface thread.
static UI_THREAD: std::sync::OnceLock<std::thread::ThreadId> = std::sync::OnceLock::new();

pub(crate) fn mark_ui_thread() {
    let _ = UI_THREAD.set(std::thread::current().id());
}

/// Remaining synchronous store accesses allowed on the UI thread. Anything
/// outside this list is a bug; the list may only shrink.
#[cfg(debug_assertions)]
const MAIN_THREAD_DB_EXCEPTIONS: &[(&str, u32)] = &[
    // Startup builds the shell and its services before the first frame.
    ("src/runtime.rs", 85),
    ("src/shell.rs", 1068),
    ("src/bots/mod.rs", 449),
    ("src/bots/mod.rs", 456),
    ("src/bots/mod.rs", 475),
    ("src/bots/mod.rs", 496),
    ("src/bots/mod.rs", 504),
    ("src/shell/external_commands.rs", 67),
    ("src/shell/mobile_host.rs", 216),
    ("src/shell/onboarding.rs", 22),
    ("src/shell/onboarding.rs", 40),
    ("src/shell/onboarding.rs", 43),
    ("src/shell/onboarding.rs", 75),
    // Existing UI paths outside this checklist pass; shrink as they move off
    // the interface thread.
    ("src/shell.rs", 2234),
    ("src/shell.rs", 2263),
    ("src/bots/mod.rs", 869),
    ("src/bots/mod.rs", 1131),
    ("src/bots/proactivity.rs", 62),
    ("src/bots/proactivity.rs", 177),
    ("src/bots/host.rs", 478),
    ("src/conversation/follow_up.rs", 109),
    ("src/conversation.rs", 3237),
    ("src/settings/pages/usage.rs", 59),
    ("src/settings/pages/usage.rs", 86),
    ("src/shell/app_views.rs", 997),
    ("src/shell/ask_screen.rs", 240),
    ("src/shell/automation_runs.rs", 78),
    ("src/shell/automation_runs.rs", 80),
    ("src/shell/automation_runs.rs", 86),
    ("src/shell/automation_runs.rs", 403),
    ("src/shell/automation_runs.rs", 420),
    ("src/shell/session_groups.rs", 572),
];

#[cfg(debug_assertions)]
fn main_thread_db_exception(caller: &'static std::panic::Location<'static>) -> bool {
    let file = caller.file().replace('\\', "/");
    MAIN_THREAD_DB_EXCEPTIONS
        .iter()
        .any(|(allowed, line)| file.ends_with(allowed) && caller.line() == *line)
}

/// Warns once per call site when a development build locks the store from the
/// UI thread and the site is not an explicit exception.
#[cfg(debug_assertions)]
fn warn_if_ui_thread_db(caller: &'static std::panic::Location<'static>) {
    use std::sync::OnceLock;
    if !UI_THREAD
        .get()
        .is_some_and(|id| *id == std::thread::current().id())
        || main_thread_db_exception(caller)
    {
        return;
    }
    static LOGGED: OnceLock<std::sync::Mutex<std::collections::HashSet<(&'static str, u32)>>> =
        OnceLock::new();
    let mut logged = LOGGED
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if logged.insert((caller.file(), caller.line())) {
        log::warn!(
            target: "native_code_gpui::main_thread_db",
            "Session store accessed on the UI thread at {}:{} (move it off the interface thread, or shrink MAIN_THREAD_DB_EXCEPTIONS)",
            caller.file(),
            caller.line(),
        );
    }
}

/// Limits slow-hold reports to one per caller every ten seconds.
fn slow_hold_due(at: &'static std::panic::Location<'static>) -> bool {
    use std::sync::OnceLock;
    static LOGGED: OnceLock<
        std::sync::Mutex<std::collections::HashMap<(&'static str, u32), std::time::Instant>>,
    > = OnceLock::new();
    let now = std::time::Instant::now();
    let mut logged = LOGGED
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    match logged.get(&(at.file(), at.line())) {
        Some(last) if now.duration_since(*last) < Duration::from_secs(10) => false,
        _ => {
            logged.insert((at.file(), at.line()), now);
            true
        }
    }
}

/// A `Store` locked by [`locked`] that names whoever waited or held it too long.
pub(crate) struct StoreGuard<'a> {
    guard: Option<std::sync::MutexGuard<'a, Store>>,
    caller: &'static std::panic::Location<'static>,
    at: std::time::Instant,
}
impl std::ops::Deref for StoreGuard<'_> {
    type Target = Store;
    fn deref(&self) -> &Store {
        self.guard.as_ref().expect("store guard")
    }
}
impl std::ops::DerefMut for StoreGuard<'_> {
    fn deref_mut(&mut self) -> &mut Store {
        self.guard.as_mut().expect("store guard")
    }
}
impl Drop for StoreGuard<'_> {
    fn drop(&mut self) {
        let held = self.at.elapsed();
        // Release the store before logging so the app log never runs inside it.
        drop(self.guard.take());
        if let Ok(mut holder) = STORE_HOLDER.lock() {
            *holder = None;
        }
        if held >= SLOW_HOLD && slow_hold_due(self.caller) {
            log::warn!(
                target: "native_code_gpui::app_log",
                "Held the session store for {} ms at {}:{} ({})",
                held.as_millis(),
                self.caller.file(),
                self.caller.line(),
                std::thread::current().name().unwrap_or("worker"),
            );
        }
    }
}

/// Longer than this and whoever asked was visibly held up.
const SLOW_STORE: Duration = Duration::from_millis(250);

#[track_caller]
pub(crate) fn locked(store: &Database) -> Result<StoreGuard<'_>, String> {
    let unavailable = || "Native session store unavailable".to_string();
    let caller = std::panic::Location::caller();
    #[cfg(debug_assertions)]
    warn_if_ui_thread_db(caller);
    let guard = match store.try_lock() {
        Ok(guard) => guard,
        Err(std::sync::TryLockError::Poisoned(_)) => return Err(unavailable()),
        Err(std::sync::TryLockError::WouldBlock) => {
            let started = std::time::Instant::now();
            let guard = store.lock().map_err(|_| unavailable())?;
            let waited = started.elapsed();
            if waited >= SLOW_STORE {
                let holder = STORE_HOLDER.lock().ok().and_then(|holder| *holder);
                let holder = holder.map_or_else(
                    || "unknown caller".to_string(),
                    |at| format!("{}:{}", at.file(), at.line()),
                );
                log::warn!(
                    target: "native_code_gpui::app_log",
                    "Waited {} ms for the session store at {}:{} ({}) held by {holder}",
                    waited.as_millis(),
                    caller.file(),
                    caller.line(),
                    std::thread::current().name().unwrap_or("worker"),
                );
            }
            guard
        }
    };
    if let Ok(mut holder) = STORE_HOLDER.lock() {
        *holder = Some(caller);
    }
    Ok(StoreGuard {
        guard: Some(guard),
        caller,
        at: std::time::Instant::now(),
    })
}

fn display_model_name(kind: Kind, model: &str) -> String {
    let name =
        native_code_core::catalog::cached_name(kind, model).unwrap_or_else(|| model.to_owned());
    if kind == Kind::Claude
        && let Some(short) = name.strip_prefix("Claude ")
    {
        short.to_owned()
    } else {
        name
    }
}

fn model_summary(kind: Kind, model: Option<&str>, effort: Option<&str>) -> String {
    let name = model
        .filter(|id| !id.trim().is_empty())
        .map(|id| display_model_name(kind, id))
        .unwrap_or_else(|| kind.label().into());
    let mut summary = format!("{} · {name}", kind.label());
    if let Some(effort) = effort.filter(|effort| !effort.trim().is_empty()) {
        summary.push_str(" · ");
        summary.push_str(effort);
    }
    summary
}

pub(crate) fn run_turn(
    summary: Session,
    prompt: String,
    settings: Settings,
    controls: std::sync::mpsc::Receiver<Control>,
    store: Database,
    cancel: Arc<AtomicBool>,
    tx: async_channel::Sender<Update>,
) {
    if summary.cwd.starts_with("remote://") {
        remote::run(summary, prompt, settings, controls, store, cancel, tx);
        return;
    }
    run_turn_using(
        TurnInput {
            summary,
            prompt,
            settings,
        },
        controls,
        store,
        cancel,
        tx,
        provider::resolve,
    );
}

fn run_turn_using(
    input: TurnInput,
    controls: std::sync::mpsc::Receiver<Control>,
    store: Database,
    cancel: Arc<AtomicBool>,
    tx: async_channel::Sender<Update>,
    resolve_binary: impl Fn(Kind) -> Option<std::path::PathBuf>,
) {
    let TurnInput {
        summary,
        prompt,
        mut settings,
    } = input;
    if settings.account.root.is_none() && settings.account.id != native_code_core::accounts::DEFAULT
    {
        settings.account.root = locked(&store)
            .ok()
            .and_then(|s| s.data_dir().map(std::path::Path::to_path_buf));
    }
    // A handoff whose previous message never reached the provider keeps that
    // message's images with the next accepted turn.
    if let Some(handoff) = &settings.handoff {
        for path in &handoff.attachments {
            if !settings.attachments.contains(path) {
                settings.attachments.push(path.clone());
            }
        }
    }
    let source_account = settings.account.id.clone();
    let user_request = prompt.clone();
    let mut transcript = Transcript::default();
    let mut history_loaded = false;
    let shared = locked(&store)
        .map(|s| s.uses_desktop_schema())
        .unwrap_or(false);
    let mut pending = PendingSave::new(shared, std::time::Instant::now());
    pending.own_context(&summary.provider, &source_account);
    let mut initial_delivery = None;
    let mut accepted_messages = Vec::new();
    let mut provider_id = summary.provider_id.clone();
    let mut turn_start = 0;
    let mut turn_receipt: Option<(usize, native_code_core::agent::TurnInfo)> = None;
    let mut bot_fingerprint = None;
    let mut visual_introduction = None;
    let mut final_turn_identity: Option<(String, String, Option<String>)> = None;
    let mut prepared_handoff = None;
    let mut handoff_accepted = false;
    let mut turn_attachments = Vec::new();
    // SessionReview's recorded turn: its project and id, once the baseline is taken.
    let mut checkpoint: Option<(String, String)> = None;
    let mut created_worktree = None;
    // Captured before `settings` moves into the provider request.
    let turn_bot = settings
        .bot
        .as_ref()
        .map(|context| context.bot.name.trim().to_owned())
        .filter(|name| !name.is_empty());
    let turn_bot_id = settings
        .bot
        .as_ref()
        .map(|context| context.bot.id.clone())
        .filter(|id| !id.is_empty());
    let turn_project = summary.cwd.clone();
    let mut context = locked(&store)
        .ok()
        .and_then(|s| s.context_usage(summary.id).ok().flatten())
        .unwrap_or_default();
    let mut usage_limit = None;
    // Progress notes the app queues for this turn; only this thread writes rows.
    let notes = settings.notes.clone();
    let result = (|| {
        if let Some(reason) = locked(&store)?.edit_recovery_reason(summary.id)? {
            return Err(reason);
        }
        if settings.worktree_removed {
            return Err("Select a branch or worktree to continue this conversation.".into());
        }
        if let Some(kind) = Kind::parse(&summary.provider)
            && settings.account.id != native_code_core::accounts::DEFAULT
            && !locked(&store)?
                .provider_accounts()?
                .exists(kind, &settings.account.id)
        {
            return Err(
                "This provider account was removed. Choose another account to continue.".into(),
            );
        }
        transcript = locked(&store)?.load(summary.id)?;
        history_loaded = true;
        turn_start = transcript.rows.len();
        settings.operator_enabled |= settings.operator;
        let mut persisted = settings.clone();
        persisted.handoff = None;
        // These modes belong to this turn, not the next composer draft.
        persisted.plan = false;
        persisted.operator = false;
        persisted.orchestrator = false;
        let start = transcript.begin(if settings.internal_message {
            "bot-system"
        } else {
            "user"
        });
        if let Some(at) = settings
            .turn_model
            .as_ref()
            .and_then(|turn| turn.started_at)
        {
            transcript.rows[start].sent_at = Some(at);
        }
        if settings.bot.is_some()
            && let Some(at) = settings.bot_sent_at
        {
            transcript.rows[start].sent_at = Some(at);
        }
        let started_at = transcript.rows[start].sent_at;
        transcript.append(&prompt);
        transcript.attach_files(&settings.attachments);
        // Show the working receipt while connecting, before the first token.
        transcript.begin("assistant");
        // Keep the already painted prompt in the failure replay even if saving
        // the turn's configuration fails before its first transcript write.
        locked(&store)?.configure_agent(summary.id, &summary.provider, &persisted)?;
        locked(&store)?.write_rows_with_message(
            summary.id,
            start,
            &transcript.rows[start..],
            settings.bot_message_id.as_deref(),
        )?;
        let mut info =
            settings
                .turn_model
                .clone()
                .unwrap_or_else(|| native_code_core::agent::TurnInfo {
                    provider: summary.provider.clone(),
                    model_id: settings.model.clone(),
                    ..Default::default()
                });
        info.started_at = info.started_at.or(started_at);
        // The receipt's key follows all continuation rows of the prompt.
        let turn = transcript
            .rows
            .iter()
            .rposition(Row::is_prompt)
            .map_or(0, |at| at + 1);
        persistence::save_turn_receipt(&store, summary.id, turn, info.clone())?;
        turn_receipt = Some((turn, info));
        initial_delivery = settings.bot_message_id.clone();
        let creating_worktree = settings.new_worktree && settings.worktree_cwd.is_none();
        publish(
            &tx,
            &cancel,
            Update {
                worktree_cwd: None,
                commands: None,
                provider_turn_id: None,
                turn_ready: false,
                follow_up_delivered: Vec::new(),
                follow_up_errors: Vec::new(),
                delivered: settings.bot_message_id.clone(),
                start,
                rows: transcript.rows[start..].to_vec(),
                provider_id: None,
                model: None,
                turn_identity: None,
                config_model: None,
                config_settings: None,
                title: None,
                context: None,
                metrics: None,
                usage_limit: None,
                background: None,
                approvals: Vec::new(),
                approvals_resolved: Vec::new(),
                questions: Vec::new(),
                questions_resolved: Vec::new(),
                handoff: None,
                status: if creating_worktree {
                    "Creating worktree…"
                } else if settings.pending_provider_switch.is_some() {
                    "Preparing handoff…"
                } else {
                    "Connecting…"
                }
                .into(),
                finished: false,
            },
        )?;
        if creating_worktree {
            let path = native_code_core::git::create_worktree(
                std::path::Path::new(&summary.cwd),
                settings.worktree_base.as_deref().unwrap_or("HEAD"),
                summary.id,
            )?;
            let cwd = path.to_string_lossy().into_owned();
            created_worktree = Some(cwd.clone());
            settings.worktree_cwd = Some(cwd.clone());
            settings.new_worktree = false;
            {
                let store = locked(&store)?;
                let mut persisted = store.agent_settings(summary.id)?.unwrap_or_default();
                persisted.worktree_cwd = Some(cwd.clone());
                persisted.new_worktree = false;
                store.save_agent_settings(summary.id, &persisted)?;
            }
            publish(
                &tx,
                &cancel,
                Update {
                    worktree_cwd: Some(cwd),
                    commands: None,
                    provider_turn_id: None,
                    turn_ready: false,
                    follow_up_delivered: Vec::new(),
                    follow_up_errors: Vec::new(),
                    delivered: None,
                    start: transcript.rows.len(),
                    rows: Vec::new(),
                    provider_id: None,
                    model: None,
                    turn_identity: None,
                    config_model: None,
                    config_settings: None,
                    title: None,
                    context: None,
                    metrics: None,
                    usage_limit: None,
                    background: None,
                    approvals: Vec::new(),
                    approvals_resolved: Vec::new(),
                    questions: Vec::new(),
                    questions_resolved: Vec::new(),
                    handoff: None,
                    status: "Connecting…".into(),
                    finished: false,
                },
            )?;
        }
        if let Some(source) = settings.pending_provider_switch.take() {
            // The turn's first step: the outgoing model's recap can take a while.
            let mut transfer = native_code_core::tool::ToolCall::new(
                "provider-handoff",
                native_code_core::tool::HANDOFF,
            );
            let from: String = if source.model_label.is_empty() {
                native_code_core::engines::harness_label(&source.from)
            } else {
                source.model_label.clone()
            };
            transfer.input = serde_json::json!({ "from": from }).to_string();
            let transfer_row = transcript.begin("tool");
            transcript.rows[transfer_row].text =
                serde_json::to_string(&transfer).map_err(|e| e.to_string())?;
            pending.changed(transfer_row);
            publish(
                &tx,
                &cancel,
                Update {
                    worktree_cwd: None,
                    commands: None,
                    provider_turn_id: None,
                    turn_ready: false,
                    follow_up_delivered: Vec::new(),
                    follow_up_errors: Vec::new(),
                    delivered: None,
                    start: transfer_row,
                    rows: transcript.rows[transfer_row..].to_vec(),
                    provider_id: None,
                    model: None,
                    turn_identity: None,
                    config_model: None,
                    config_settings: None,
                    title: None,
                    context: None,
                    metrics: None,
                    usage_limit: None,
                    background: None,
                    approvals: Vec::new(),
                    approvals_resolved: Vec::new(),
                    questions: Vec::new(),
                    questions_resolved: Vec::new(),
                    handoff: None,
                    status: "Preparing handoff…".into(),
                    finished: false,
                },
            )?;
            let root = locked(&store)?.data_dir().map(std::path::Path::to_path_buf);
            let prepared = handoff::prepare(
                summary.id,
                &source,
                settings.worktree_cwd.as_deref().unwrap_or(&summary.cwd),
                &user_request,
                &transcript.rows[..turn_start],
                root,
                cancel.clone(),
            );
            transfer.state = if cancel.load(Ordering::Relaxed) {
                native_code_core::tool::ToolState::Cancelled
            } else {
                native_code_core::tool::ToolState::Completed
            };
            transcript.rows[transfer_row].text =
                serde_json::to_string(&transfer).map_err(|e| e.to_string())?;
            pending.changed(transfer_row);
            settings.handoff = Some(prepared.clone());
            prepared_handoff = Some(prepared.clone());
            provider_id = None;
            {
                let store = locked(&store)?;
                store.reset_provider_id(summary.id)?;
                let mut persisted = store.agent_settings(summary.id)?.unwrap_or_default();
                persisted.pending_provider_switch = None;
                persisted.handoff = Some(prepared.clone());
                store.save_agent_settings(summary.id, &persisted)?;
            }
            publish(
                &tx,
                &cancel,
                Update {
                    worktree_cwd: None,
                    commands: None,
                    provider_turn_id: None,
                    turn_ready: false,
                    follow_up_delivered: Vec::new(),
                    follow_up_errors: Vec::new(),
                    delivered: None,
                    start: transfer_row,
                    rows: transcript.rows[transfer_row..].to_vec(),
                    provider_id: None,
                    model: None,
                    turn_identity: None,
                    config_model: None,
                    config_settings: None,
                    title: None,
                    context: None,
                    metrics: None,
                    usage_limit: None,
                    background: None,
                    approvals: Vec::new(),
                    approvals_resolved: Vec::new(),
                    questions: Vec::new(),
                    questions_resolved: Vec::new(),
                    handoff: Some(Some(prepared)),
                    status: "Connecting…".into(),
                    finished: false,
                },
            )?;
        }
        let base_settings = settings.clone();
        let base_prompt = prompt.clone();
        let fallback_target = settings
            .fallback
            .clone()
            .or_else(|| {
                settings
                    .bot
                    .as_ref()
                    .and_then(|context| context.bot.fallback.clone())
            })
            .and_then(native_code_core::agent::FallbackTarget::normalized);
        let mut fallback_settings: Option<Settings> = None;
        let mut used_fallback = false;
        let mut result: Result<(), String> = Err("Turn did not run".into());
        let mut pending_controls = Some(controls);
        for attempt in 0..2 {
            let is_fallback = attempt == 1;
            let mut settings = fallback_settings
                .take()
                .unwrap_or_else(|| base_settings.clone());
            let attempt_provider = if is_fallback {
                fallback_target.as_ref().unwrap().harness.clone()
            } else {
                summary.provider.clone()
            };
            let custom_engine = if native_code_core::engines::is_custom_harness(&attempt_provider) {
                Some(native_code_core::engines::find_checked(&attempt_provider)?)
            } else {
                None
            };
            let custom_openai = custom_engine
                .as_ref()
                .is_some_and(|engine| engine.kind == native_code_core::engines::EngineType::OpenAi);
            let kind = custom_engine
                .as_ref()
                .map(native_code_core::engines::Engine::transport_kind)
                .or_else(|| Kind::parse(&attempt_provider))
                .ok_or_else(|| {
                    if is_fallback {
                        "Unknown fallback provider".to_string()
                    } else {
                        format!("Unknown provider: {}", summary.provider)
                    }
                })?;
            let binary = if let Some(engine) = &custom_engine {
                if engine.kind == native_code_core::engines::EngineType::Acp {
                    engine.resolve_binary()?
                } else {
                    PathBuf::new()
                }
            } else {
                resolve_binary(kind).ok_or_else(|| {
                    format!(
                        "{} Set NATIVE_CODE_{}_BINARY to choose a different path.",
                        kind.unavailable_hint(),
                        kind.env_id()
                    )
                })?
            };
            let mut attempt_provider_id = if is_fallback
                && (kind.id() != summary.provider || settings.account.id != source_account)
            {
                None
            } else {
                provider_id.clone()
            };
            // These providers parse slash arguments themselves. App context before
            // the command would turn it into an ordinary message instead.
            let prompt = settings
                .prepared_prompt
                .take()
                .unwrap_or_else(|| base_prompt.clone());
            let raw_native_command = custom_engine.is_none()
                && matches!(kind, Kind::Omp | Kind::Devin | Kind::MistralVibe)
                && provider::native_prompt(kind, &prompt)
                    .trim_start()
                    .starts_with('/');
            let prompt = if raw_native_command {
                prompt
            } else if let Some(bot) = &settings.bot {
                let files = native_code_core::bot::load_files(&bot.root, &bot.bot)?;
                let rotate_at = native_code_core::context::CompactionPolicy::for_kind(kind).enter;
                let rotated = attempt_provider_id.is_some()
                    && context.ratio().is_some_and(|r| r >= rotate_at);
                if rotated {
                    attempt_provider_id = None;
                    if !is_fallback {
                        provider_id = None;
                        locked(&store)?.reset_provider_id(summary.id)?;
                    }
                }
                let receipt = locked(&store)?.setting(&format!("bot-context:{}", summary.id))?;
                let rules = native_code_core::bot::files::content_hash(
                    &native_code_core::bot::instructions(&bot.bot, &bot.root, &bot.executable),
                );
                let held_rules = receipt
                    .as_deref()
                    .and_then(|r| serde_json::from_str::<serde_json::Value>(r).ok())
                    .and_then(|r| r["rules"].as_str().map(str::to_owned));
                let added = native_code_core::bot::context(
                    &bot.bot,
                    &bot.root,
                    &files,
                    &bot.executable,
                    native_code_core::bot::rules_in_system(
                        kind,
                        attempt_provider_id.is_some(),
                        held_rules.as_deref(),
                        &rules,
                    ),
                );
                let fingerprint = native_code_core::bot::files::content_hash(&added);
                bot_fingerprint = Some((fingerprint.clone(), rules.clone()));
                let expected = serde_json::json!({"provider":attempt_provider_id,"hash":fingerprint,"rules":rules})
                    .to_string();
                let intro =
                    if attempt_provider_id.is_none() || receipt.as_deref() != Some(&expected) {
                        added
                    } else {
                        String::new()
                    };
                let brief = if !custom_openai && attempt_provider_id.is_none() && turn_start > 0 {
                    let plan = locked(&store).ok().and_then(|store| {
                        native_code_core::session_plan::load(&store, summary.id)
                            .ok()
                            .flatten()
                    });
                    native_code_core::bot::rotation_brief_with_plan(
                        &transcript.rows[..turn_start],
                        plan.as_ref(),
                    )
                } else {
                    String::new()
                };
                let prompt = if let Some(handoff) = &settings.handoff {
                    native_code_core::response::wrap_handoff_prompt(
                        &handoff.from,
                        &handoff.brief,
                        &prompt,
                    )
                } else {
                    prompt
                };
                // Outside the hashed context, so the clock never resends it.
                // Skip empty sections so steady turns do not pay blank lines.
                let now = chrono::Local::now().format("%A %-d %B %Y, %H:%M");
                let mut prefix = String::new();
                if !intro.is_empty() {
                    prefix.push_str(&intro);
                    prefix.push_str("\n\n");
                }
                if !brief.is_empty() {
                    prefix.push_str(&brief);
                    prefix.push_str("\n\n");
                }
                format!("{prefix}<local_time>{now}</local_time>\n{prompt}")
            } else if let Some(handoff) = &settings.handoff {
                native_code_core::response::wrap_handoff_prompt(
                    &handoff.from,
                    &handoff.brief,
                    &prompt,
                )
            } else if !custom_openai && attempt_provider_id.is_none() && turn_start > 0 {
                let mut history = String::new();
                for row in transcript.rows[..turn_start]
                    .iter()
                    .rev()
                    .filter(|r| matches!(r.role.as_str(), "user" | "assistant"))
                {
                    if history.len() + row.text.len() > 32_000 {
                        break;
                    }
                    history = format!("{}: {}\n\n{history}", row.role, row.text);
                }
                format!(
                    "Continue this conversation, using the prior messages as context.\n\n{history}\nCurrent user message:\n{prompt}"
                )
            } else {
                prompt
            };
            let cwd = settings.worktree_cwd.as_deref().unwrap_or(&summary.cwd);
            if attempt == 0
                && settings.bot.is_none()
                && cwd != "~"
                && let Some(store) = native_code_core::checkpoint::store()
            {
                let id = native_code_core::checkpoint::new_turn_id();
                let session = summary.id.to_string();
                // Capture errors are persisted and shown in the review.
                let _ = store.exclusive(|store| {
                    // An interrupted turn continues with this session's edit evidence.
                    store.capture(&session, cwd, &edited_paths(&transcript.rows[..turn_start]))?;
                    store.begin_turn(&session, cwd, &id)
                });
                checkpoint = Some((cwd.to_owned(), id));
            }
            let disabled_skills = settings
                .bot
                .as_ref()
                .map(|context| context.bot.disabled_skills.as_slice())
                .unwrap_or(&[]);
            // Native Code's control layer (MCP registry, unified skills and
            // instructions) is prepared per turn for every harness, normal threads
            // and Bot chats alike. It is transport-only: never saved.
            let control_ready = !raw_native_command && !custom_openai;
            let operator_prompt =
                if !raw_native_command && !settings.text_only && settings.operator_enabled {
                    let cli = std::env::current_exe().map_err(|e| e.to_string())?;
                    Some(operator_app_prompt(&cli))
                } else {
                    None
                };
            let mut prompt = if custom_engine.is_some() {
                native_code_core::composer::prepare_prompt_for(
                    &prompt,
                    cwd,
                    &settings.attachments,
                    disabled_skills,
                )?
            } else {
                provider::prepare_prompt_for(
                    kind,
                    &prompt,
                    cwd,
                    &settings.attachments,
                    disabled_skills,
                )?
            };
            if !raw_native_command && prompt.contains("@note:") {
                let notes = locked(&store)?.notes()?;
                for note in notes {
                    let token = format!("@note:{}", note.id);
                    if prompt
                        .lines()
                        .filter(|line| !line.trim_start().starts_with('>'))
                        .flat_map(str::split_whitespace)
                        .any(|word| word.trim_end_matches([',', '.', ';']) == token)
                    {
                        prompt = format!(
                            "Referenced note: {}\n<note>\n{}\n</note>\n\n{prompt}",
                            note.title,
                            native_code_core::response::limit(&note.body, 64_000)
                        );
                    }
                }
            }
            if !raw_native_command && settings.orchestrator {
                prompt = format!(
                    "{}\n\nUser request:\n{prompt}",
                    native_code_core::orchestration::INSTRUCTIONS
                );
            }
            // Normal harnesses receive the operator guidance through the
            // control layer (system prompt / staged instructions) so it is
            // cached once instead of repeated in every user message. Only
            // transport-without-control engines keep it inline.
            if let Some(operator) = operator_prompt.as_ref().filter(|_| !control_ready) {
                prompt = format!("{operator}\n\n{prompt}");
            }
            // Every foreground session receives an independent visual capability.
            // This happens after configuration was persisted, and Settings' env is
            // transport-only, so credentials never enter saved conversation settings.
            let visual_bridge = if !settings.text_only && !raw_native_command {
                Some(native_code_core::visual_bridge::Server::start(summary.id)?)
            } else {
                None
            };
            if let Some(visual_bridge) = &visual_bridge {
                let executable = std::env::current_exe().map_err(|e| e.to_string())?;
                settings
                    .environment
                    .extend(visual_bridge.environment(&executable));
                visual_introduction = visual_discovery::Discovery::prepare(
                    &*locked(&store)?,
                    summary.id,
                    kind,
                    &settings.account.id,
                    provider_id.as_deref(),
                    &executable,
                )?;
                if let Some(discovery) = &visual_introduction {
                    prompt = discovery.prepend(prompt);
                }
            }
            // Unified per-thread/Bot capabilities govern provider injection: thread
            // override -> Bot override -> global preference. Read the thread
            // override fresh from the store so Settings edits apply on the next turn.
            let (bot, mut capabilities) = {
                let locked = locked(&store).ok();
                let roster = locked
                    .as_deref()
                    .and_then(|store| native_code_core::bot::Roster::load(store).ok());
                let bot =
                    native_code_core::desktops::turn_owner(summary.id, &settings, roster.as_ref());
                let capabilities = match &locked {
                    Some(store) => store.resolve_session_capabilities(summary.id, bot.as_ref()),
                    None => native_code_core::capabilities::resolve(
                        native_code_core::capabilities::global(),
                        Default::default(),
                        bot.as_ref().map(|bot| bot.capabilities),
                    ),
                };
                (bot, capabilities)
            };
            // Where the Bot works narrows its tools and routes the desktop ones.
            // Threads without a Bot keep Computer Use on this PC, as configured.
            let desktop_router = bot.as_ref().and_then(|bot| {
                let router = bot_desktop_router(summary.id, bot, &settings, capabilities);
                let plan = router.as_ref().map(|router| router.plan());
                capabilities.computer = plan.as_ref().is_some_and(|plan| !plan.desktop.is_empty());
                if let Some(plan) = plan {
                    capabilities.browser = plan.browser;
                    capabilities.sandbox = plan.sandbox;
                }
                router.filter(|_| capabilities.computer)
            });
            // Native Code's control layer (MCP registry plus connected-app
            // direct servers, unified skills and instructions) is prepared after
            // the effective capabilities are known, so a session without the
            // connectors capability never receives direct connector servers.
            // Transport-only: never saved.
            if control_ready {
                settings.control = Some(native_code_core::control::prepare_turn_for_runtime(
                    kind,
                    cwd,
                    disabled_skills,
                    settings.text_only,
                    capabilities.connectors,
                ));
                if let (Some(operator), Some(control)) =
                    (&operator_prompt, settings.control.as_mut())
                {
                    if !control.instructions.trim().is_empty() {
                        control.instructions.push_str("\n\n");
                    }
                    control.instructions.push_str(operator);
                }
            }
            let fallback_hint = matches!(kind, Kind::Pi | Kind::Omp | Kind::OpenCode)
                || (provider_id.is_some() && matches!(kind, Kind::Grok | Kind::Fx));
            // Native questions and the per-thread plan are core agent<->human
            // interaction, available to every foreground thread and Bot chat. The
            // bridge is ephemeral and transport-only, like the visual capability.
            let interact_bridge = if !settings.text_only && !raw_native_command {
                let interact_cwd = settings.worktree_cwd.as_deref().unwrap_or(&summary.cwd);
                let interact_cwd = (interact_cwd != "~").then(|| execution_cwd(interact_cwd));
                match native_code_core::interact::Server::start(
                    store.clone(),
                    summary.id,
                    Some(summary.provider.clone()),
                    interact_cwd,
                ) {
                    Ok(mut bridge) => {
                        let executable = std::env::current_exe().map_err(|e| e.to_string())?;
                        settings.environment.extend(bridge.environment(&executable));
                        if fallback_hint {
                            prompt = format!(
                                "{}\n\n{prompt}",
                                native_code_core::interact::cli_hint(&executable)
                            );
                        }
                        Some(bridge)
                    }
                    Err(error) => {
                        log::warn!(
                            "Native interaction tools are unavailable for this turn: {error}"
                        );
                        None
                    }
                }
            } else {
                None
            };
            let _interact_bridge = &interact_bridge;
            // Integrated browser capability: MCP for Claude/Codex/ACP and a CLI
            // hint for transports that cannot refresh MCP servers per turn (OMP is
            // the primary one). The listener lives for this turn only.
            let browser_bridge =
                if !settings.text_only && !raw_native_command && capabilities.browser {
                    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
                    let bridge = native_code_core::browser_bridge::Server::start(summary.id)?;
                    settings.environment.extend(bridge.environment(&executable));
                    if fallback_hint {
                        prompt = format!(
                            "{}\n\n{prompt}",
                            native_code_core::browser_bridge::cli_hint(&executable)
                        );
                    }
                    Some(bridge)
                } else {
                    None
                };
            let _browser_bridge = &browser_bridge;
            // Computer Use capability: same ephemeral capability pattern, with
            // screenshots/observations attached as MCP image content.
            let computer_bridge =
                if !settings.text_only && !raw_native_command && capabilities.computer {
                    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
                    let own_desktop = desktop_router
                        .as_ref()
                        .is_some_and(|router| !router.host_only());
                    let bridge = match desktop_router {
                        Some(router) => native_code_core::computer_bridge::Server::start_routed(
                            summary.id, router,
                        )?,
                        None => native_code_core::computer_bridge::Server::start(summary.id)?,
                    };
                    settings.environment.extend(bridge.environment(&executable));
                    if fallback_hint {
                        prompt = format!(
                            "{}\n\n{prompt}",
                            if own_desktop {
                                native_code_core::computer_bridge::bot_desktop_cli_hint(&executable)
                            } else {
                                native_code_core::computer_bridge::cli_hint(&executable)
                            }
                        );
                    }
                    Some(bridge)
                } else {
                    None
                };
            let _computer_bridge = &computer_bridge;
            // Cloud sandboxes: providers are connected in Settings, so the bridge
            // only needs the shared service and this turn's capability.
            let sandbox_bridge =
                if !settings.text_only && !raw_native_command && capabilities.sandbox {
                    match native_code_core::sandbox_bridge::Server::start_with_default(
                        summary.id,
                        settings.sandbox.clone(),
                    ) {
                        Ok(bridge) => {
                            let executable = std::env::current_exe().map_err(|e| e.to_string())?;
                            settings.environment.extend(bridge.environment(&executable));
                            if fallback_hint {
                                prompt = format!(
                                    "{}\n\n{prompt}",
                                    native_code_core::sandbox_bridge::cli_hint(&executable)
                                );
                            }
                            Some(bridge)
                        }
                        Err(error) => {
                            log::warn!("Cloud sandboxes are unavailable for this turn: {error}");
                            None
                        }
                    }
                } else {
                    None
                };
            let _sandbox_bridge = &sandbox_bridge;
            // Encrypted vault: the bridge only needs the shared service and this
            // turn's capability. Agents never receive secret values; handles die
            // with the turn when the bridge drops.
            let vault_bridge = if !settings.text_only && !raw_native_command && capabilities.vault {
                let vault_cwd =
                    execution_cwd(settings.worktree_cwd.as_deref().unwrap_or(&summary.cwd));
                match native_code_core::vault_bridge::Server::start_with_cwd(
                    summary.id,
                    Some(vault_cwd),
                ) {
                    Ok(bridge) => {
                        let executable = std::env::current_exe().map_err(|e| e.to_string())?;
                        settings.environment.extend(bridge.environment(&executable));
                        if fallback_hint {
                            prompt = format!(
                                "{}\n\n{prompt}",
                                native_code_core::vault_bridge::cli_hint(&executable)
                            );
                        }
                        Some(bridge)
                    }
                    Err(error) => {
                        log::warn!("The vault is unavailable for this turn: {error}");
                        None
                    }
                }
            } else {
                None
            };
            let _vault_bridge = &vault_bridge;
            // Native email: the bridge only needs the shared service and this
            // turn's capability. No tool sends mail; drafts wait for the user's
            // confirmation in the Email view.
            let email_bridge = if !settings.text_only && !raw_native_command && capabilities.email {
                match native_code_core::email_bridge::Server::start(summary.id) {
                    Ok(bridge) => {
                        let executable = std::env::current_exe().map_err(|e| e.to_string())?;
                        settings.environment.extend(bridge.environment(&executable));
                        if fallback_hint {
                            prompt = format!(
                                "{}\n\n{prompt}",
                                native_code_core::email_bridge::cli_hint(&executable)
                            );
                        }
                        Some(bridge)
                    }
                    Err(error) => {
                        log::warn!("Email is unavailable for this turn: {error}");
                        None
                    }
                }
            } else {
                None
            };
            let _email_bridge = &email_bridge;
            // Native image generation: optional, only while enabled with a
            // configured Vault reference. The turn owns the budget and the
            // shared service resolves the key and stores outputs.
            let image_bridge = if !settings.text_only
                && !raw_native_command
                && native_code_core::image::available()
            {
                let image_cwd =
                    execution_cwd(settings.worktree_cwd.as_deref().unwrap_or(&summary.cwd));
                match native_code_core::image_bridge::Server::start(
                    store.clone(),
                    summary.id,
                    image_cwd,
                ) {
                    Ok(bridge) => {
                        let executable = std::env::current_exe().map_err(|e| e.to_string())?;
                        settings.environment.extend(bridge.environment(&executable));
                        if fallback_hint {
                            prompt = format!(
                                "{}\n\n{prompt}",
                                native_code_core::image_bridge::cli_hint(&executable)
                            );
                        }
                        Some(bridge)
                    }
                    Err(error) => {
                        log::warn!("Image generation is unavailable for this turn: {error}");
                        None
                    }
                }
            } else {
                None
            };
            let _image_bridge = &image_bridge;
            // Built-in web search and page reading: on by default (DuckDuckGo
            // + built-in HTTP reader need no key); providers and Vault key
            // references live in Settings -> Web.
            let web_bridge =
                if !settings.text_only && !raw_native_command && native_code_core::web::available()
                {
                    match native_code_core::web_bridge::Server::start(summary.id) {
                        Ok(bridge) => {
                            let executable = std::env::current_exe().map_err(|e| e.to_string())?;
                            settings.environment.extend(bridge.environment(&executable));
                            if fallback_hint {
                                prompt = format!(
                                    "{}\n\n{prompt}",
                                    native_code_core::web_bridge::cli_hint(&executable)
                                );
                            }
                            Some(bridge)
                        }
                        Err(error) => {
                            log::warn!("Web tools are unavailable for this turn: {error}");
                            None
                        }
                    }
                } else {
                    None
                };
            let _web_bridge = &web_bridge;
            // Connected apps: the bridge exposes bounded Composio search/execute
            // and the turn environment also carries direct MCP servers (GitHub,
            // Google Workspace) when the user has them configured.
            let connectors_bridge =
                if !settings.text_only && !raw_native_command && capabilities.connectors {
                    match native_code_core::connectors_bridge::Server::start(summary.id) {
                        Ok(bridge) => {
                            let executable = std::env::current_exe().map_err(|e| e.to_string())?;
                            settings.environment.extend(bridge.environment(&executable));
                            if fallback_hint {
                                prompt = format!(
                                    "{}\n\n{prompt}",
                                    native_code_core::connectors_bridge::cli_hint(&executable)
                                );
                            }
                            Some(bridge)
                        }
                        Err(error) => {
                            log::warn!("Connectors are unavailable for this turn: {error}");
                            None
                        }
                    }
                } else {
                    None
                };
            let _connectors_bridge = &connectors_bridge;
            turn_attachments = settings.attachments.clone();
            settings.engine = custom_engine.map(Arc::new);
            settings.history = if custom_openai {
                transcript.chat_history(turn_start)
            } else {
                Vec::new()
            };
            let request = Request {
                kind,
                binary,
                cwd: execution_cwd(settings.worktree_cwd.as_deref().unwrap_or(&summary.cwd)),
                prompt,
                provider_id: attempt_provider_id.clone(),
                model: settings.model.clone(),
                settings,
            };
            let mut tool_rows = std::collections::HashMap::new();
            // The running-work list attributes the provider and its tools to this session.
            let attempt_result = native_code_core::process::owned_by(summary.id, || {
                provider::run_with_controls(
                    request,
                    cancel.clone(),
                    pending_controls.take(),
                    |events| {
                        // Cancellation freezes the transcript, even while the native
                        // provider drains its interrupt acknowledgement.
                        if cancel.load(Ordering::Relaxed) {
                            return Err("Stopped".into());
                        }
                        let publications = visual_bridge
                            .as_ref()
                            .map(|bridge| bridge.drain())
                            .unwrap_or_default();
                        if events.is_empty()
                            && publications.is_empty()
                            && notes.as_ref().is_none_or(|notes| notes.is_empty())
                        {
                            return Ok(());
                        }
                        let mut start = transcript.rows.len();
                        let mut status = "Streaming…".to_string();
                        let mut changed_id = None;
                        let mut model = None;
                        let mut config_model = None;
                        let mut config_settings = None;
                        let mut context_changed = false;
                        let mut metrics = None;
                        let mut background = None;
                        let mut approvals = Vec::new();
                        let mut approvals_resolved = Vec::new();
                        let mut questions = Vec::new();
                        let mut questions_resolved = Vec::new();
                        let mut handoff = None;
                        let mut turn_ready = false;
                        let mut follow_up_delivered = Vec::new();
                        let mut follow_up_errors = Vec::new();
                        let mut boundary = false;
                        let mut commands = None;
                        let mut provider_turn_id = None;
                        // Ahead of this batch, so a note never splits the reply
                        // that follows the call which posted it.
                        for note in notes.iter().flat_map(|notes| notes.drain()) {
                            let at = append_note(&mut transcript, &note);
                            start = start.min(at);
                            pending.changed(at);
                            boundary = true;
                        }
                        for event in events {
                            match event {
                                Event::Commands(discovered) => commands = Some(discovered),
                                Event::TurnId(id) => {
                                    if let Some((_, info)) = &mut turn_receipt {
                                        info.provider_turn_id = Some(id.clone());
                                    }
                                    provider_turn_id = Some(id);
                                }
                                Event::Ready => {
                                    turn_ready = true;
                                    boundary = true;
                                    if prepared_handoff.is_some() && !handoff_accepted {
                                        handoff_accepted = true;
                                        handoff = Some(None);
                                        let store = locked(&store)?;
                                        let mut persisted =
                                            store.agent_settings(summary.id)?.unwrap_or_default();
                                        persisted.handoff = None;
                                        store.save_agent_settings(summary.id, &persisted)?;
                                    }
                                }
                                Event::FollowUp(message) => {
                                    let at = transcript.begin("user");
                                    transcript.rows[at].sent_at =
                                        message.sent_at.or(transcript.rows[at].sent_at);
                                    start = start.min(at);
                                    transcript.append(&message.text);
                                    transcript.attach_files(&message.attachments);
                                    // Paint the working receipt with the accepted steer,
                                    // even when the provider has no new output yet.
                                    transcript.begin("assistant");
                                    let turn = transcript
                                        .rows
                                        .iter()
                                        .rposition(Row::is_prompt)
                                        .map_or(0, |at| at + 1);
                                    pending.accept(
                                        &store,
                                        summary.id,
                                        at,
                                        &transcript,
                                        &message.id,
                                        std::time::Instant::now(),
                                    )?;
                                    if let Some((root_turn, root)) = &turn_receipt {
                                        // A steer keeps its send time and model identity,
                                        // while timing/metrics belong to the original run.
                                        let steer = native_code_core::agent::TurnInfo {
                                            joined_turn: Some(*root_turn),
                                            provider: root.provider.clone(),
                                            model: root.model.clone(),
                                            model_id: root.model_id.clone(),
                                            provider_turn_id: root.provider_turn_id.clone(),
                                            ..Default::default()
                                        };
                                        persistence::save_turn_receipt(
                                            &store, summary.id, turn, steer,
                                        )?;
                                    }
                                    accepted_messages.push(message.id.clone());
                                    follow_up_delivered.push(message.id);
                                }
                                Event::FollowUpFailed { id, error } => {
                                    follow_up_errors.push((id, error))
                                }
                                Event::BeginAssistant => {
                                    if transcript
                                        .rows
                                        .last()
                                        .is_none_or(|r| r.role != "assistant" || !r.text.is_empty())
                                    {
                                        let at = transcript.begin("assistant");
                                        start = start.min(at);
                                        pending.changed(at);
                                    }
                                }
                                Event::Text(text) => {
                                    if transcript.rows.last().is_none_or(|r| r.role != "assistant")
                                    {
                                        start = start.min(transcript.begin("assistant"));
                                    }
                                    let at = transcript.append(&text);
                                    start = start.min(at);
                                    pending.changed(at);
                                }
                                Event::Reasoning(text) => {
                                    if text.is_empty() {
                                        continue;
                                    }
                                    if transcript.rows.last().is_none_or(|r| r.role != "reasoning")
                                    {
                                        start = start.min(transcript.begin("reasoning"));
                                    }
                                    let at = transcript.append(&text);
                                    start = start.min(at);
                                    pending.changed(at);
                                }
                                Event::Tool(tool) => {
                                    if tool.is_compaction() {
                                        status = if tool.state
                                            == native_code_core::tool::ToolState::Running
                                        {
                                            "Compacting context…"
                                        } else {
                                            "Working…"
                                        }
                                        .into();
                                    }
                                    let ix = *tool_rows
                                        .entry(tool.id.clone())
                                        .or_insert_with(|| transcript.begin("tool"));
                                    transcript.rows[ix].text =
                                        serde_json::to_string(&tool).map_err(|e| e.to_string())?;
                                    start = start.min(ix);
                                    pending.changed(ix);
                                    contributions::record(&store, summary.id, &summary.cwd, &tool);
                                }
                                Event::SessionId(id) => {
                                    if !is_fallback && provider_id.as_ref() != Some(&id) {
                                        let store = locked(&store)?;
                                        let mut settings =
                                            store.agent_settings(summary.id)?.unwrap_or_default();
                                        if let Some(pending) =
                                            settings.pending_provider_switch.as_mut()
                                            && pending.from == summary.provider
                                            && pending.account.id == source_account
                                        {
                                            pending.provider_id = Some(id.clone());
                                            store.save_agent_settings(summary.id, &settings)?;
                                        } else if settings.account.id == source_account
                                            && store.session_provider_matches(
                                                summary.id,
                                                &summary.provider,
                                            )?
                                        {
                                            store.provider_id(summary.id, &id)?;
                                        }
                                        provider_id = Some(id.clone());
                                        changed_id = Some(id);
                                    }
                                }
                                Event::Model(id) => {
                                    if let Some((_, info)) = &mut turn_receipt {
                                        info.model_id = Some(id.clone());
                                    }
                                    if !is_fallback {
                                        model = Some(id);
                                    }
                                }
                                Event::ConfigChanged {
                                    model: changed_model,
                                    model_settings,
                                } => {
                                    if is_fallback {
                                        // Fallback runs never rewrite the thread's saved
                                        // model or settings; only the actual responder is
                                        // recorded for accounting.
                                        if let Some(id) = &changed_model
                                            && let Some((_, info)) = &mut turn_receipt
                                        {
                                            info.model_id = Some(id.clone());
                                        }
                                    } else {
                                        let store = locked(&store)?;
                                        let mut settings =
                                            store.agent_settings(summary.id)?.unwrap_or_default();
                                        if let Some(pending) =
                                            settings.pending_provider_switch.as_mut()
                                            && pending.from == summary.provider
                                            && pending.account.id == source_account
                                        {
                                            if let Some(id) = &changed_model {
                                                pending.model = Some(id.clone());
                                            }
                                            pending.model_settings.extend(model_settings.clone());
                                        } else if settings.account.id == source_account
                                            && store.session_provider_matches(
                                                summary.id,
                                                &summary.provider,
                                            )?
                                        {
                                            if let Some(id) = &changed_model {
                                                settings.model = Some(id.clone());
                                            }
                                            settings.model_settings.extend(model_settings.clone());
                                        }
                                        store.save_agent_settings(summary.id, &settings)?;
                                        if changed_model.is_some() {
                                            model = changed_model.clone();
                                            config_model = changed_model;
                                        }
                                        config_settings
                                            .get_or_insert_with(std::collections::HashMap::new)
                                            .extend(model_settings);
                                    }
                                }
                                Event::Interjection {
                                    text,
                                    custom_type,
                                    severity,
                                } => {
                                    if !native_code_core::transcript::hidden_marker(&custom_type) {
                                        let note = native_code_core::transcript::Interjection {
                                            text,
                                            custom_type,
                                            severity,
                                        };
                                        let at = transcript.begin("interjection");
                                        transcript.append(
                                            &serde_json::to_string(&note)
                                                .map_err(|e| e.to_string())?,
                                        );
                                        start = start.min(at);
                                        pending.changed(at);
                                        boundary = true;
                                    }
                                }
                                Event::Metrics(reading) => {
                                    if let Some((_, info)) = &mut turn_receipt {
                                        info.metrics = Some(reading);
                                    }
                                    metrics = Some(reading);
                                }
                                Event::Context { used, window } => {
                                    context.merge(used, window);
                                    context_changed = true;
                                    pending.context_changed();
                                }
                                Event::Approval(approval) => {
                                    status = "Waiting for approval".into();
                                    approvals.push(approval);
                                    boundary = true;
                                }
                                Event::ApprovalResolved(id) => {
                                    approvals_resolved.push(id);
                                    boundary = true;
                                }
                                Event::Question(question) => {
                                    status = "Waiting for your answer".into();
                                    questions.push(question);
                                    boundary = true;
                                }
                                Event::QuestionResolved(id) => {
                                    questions_resolved.push(id);
                                    boundary = true;
                                }
                                Event::Status(text) => status = text,
                                Event::Background(tasks) => background = Some(tasks),
                                Event::UsageLimited(limit) => usage_limit = Some(limit),
                                Event::Done => {
                                    status = "Ready".into();
                                    boundary = true;
                                }
                            }
                        }
                        let mut publication_replies: Vec<Result<serde_json::Value, String>> =
                            Vec::with_capacity(publications.len());
                        for publication in &publications {
                            if let Some(document) = &publication.document {
                                let text = match serde_json::to_string(document) {
                                    Ok(text) => text,
                                    Err(error) => {
                                        publication_replies.push(Err(error.to_string()));
                                        continue;
                                    }
                                };
                                let at = transcript.begin("visual");
                                transcript.append(&text);
                                start = start.min(at);
                                pending.changed(at);
                                boundary = true;
                                publication_replies.push(Ok(serde_json::json!({
                                    "id": document.id,
                                    "title": document.title,
                                    "saved": true
                                })));
                            } else if let Some(artifact) = &publication.artifact {
                                let saved = locked(&store).and_then(|store| {
                                    store.publish_artifact(
                                        artifact.clone(),
                                        summary.id,
                                        &summary.cwd,
                                        &summary.provider,
                                    )
                                });
                                match saved {
                                    Ok(saved) => {
                                        let reference =
                                            native_code_core::artifacts::ArtifactCardRef::of(
                                                &saved,
                                            );
                                        match serde_json::to_string(&reference) {
                                            Ok(text) => {
                                                let at = transcript
                                                    .begin(native_code_core::artifacts::ROLE);
                                                transcript.append(&text);
                                                start = start.min(at);
                                                pending.changed(at);
                                                boundary = true;
                                                publication_replies.push(Ok(serde_json::json!({
                                                    "id": saved.id,
                                                    "version": saved.version,
                                                    "kind": saved.kind,
                                                    "title": saved.title,
                                                    "streaming": saved.streaming,
                                                    "saved": true
                                                })));
                                            }
                                            Err(error) => {
                                                publication_replies.push(Err(error.to_string()))
                                            }
                                        }
                                    }
                                    Err(error) => publication_replies.push(Err(error)),
                                }
                            } else {
                                publication_replies.push(Err("Invalid publication payload".into()));
                            }
                        }
                        let now = std::time::Instant::now();
                        let publication_result = (|| {
                            if pending.due(boundary, now) {
                                pending.flush(&store, summary.id, &transcript, &context, now)?;
                            }
                            publish(
                                &tx,
                                &cancel,
                                Update {
                                    worktree_cwd: None,
                                    commands,
                                    provider_turn_id,
                                    turn_ready,
                                    follow_up_delivered,
                                    follow_up_errors,
                                    delivered: None,
                                    start,
                                    rows: transcript.rows[start..].to_vec(),
                                    provider_id: changed_id,
                                    model,
                                    turn_identity: None,
                                    config_model,
                                    config_settings,
                                    title: None,
                                    context: context_changed.then_some(context),
                                    metrics,
                                    usage_limit: None,
                                    background,
                                    approvals,
                                    approvals_resolved,
                                    questions,
                                    questions_resolved,
                                    handoff,
                                    status,
                                    finished: false,
                                },
                            )
                        })();
                        // A tool succeeds only after both durable storage and the live
                        // transcript update have accepted its visual or artifact.
                        for (publication, result) in
                            publications.into_iter().zip(publication_replies)
                        {
                            let result = publication_result
                                .as_ref()
                                .map_err(Clone::clone)
                                .and(result);
                            let _ = publication.reply.send(result);
                        }
                        publication_result
                    },
                )
            });
            let exhausted = usage_limit.clone().or_else(|| {
                attempt_result
                    .as_ref()
                    .err()
                    .and_then(|error| native_code_core::usage::Limit::from_error(error))
            });
            if attempt_result.is_err()
                && !is_fallback
                && !cancel.load(Ordering::Relaxed)
                && exhausted.is_some()
                && let Some(target) = &fallback_target
                && let Some(target_kind) = Kind::parse(&target.harness)
                && !(target_kind.id() == summary.provider
                    && base_settings.model.as_deref() == Some(target.model.as_str()))
            {
                log::warn!(
                    target: "native_code_gpui::runtime",
                    "Usage limit reached for session {} ({}); switching to fallback {} for this turn",
                    summary.id,
                    summary.provider,
                    target.harness,
                );
                let from_kind = Kind::from_id(&summary.provider);
                let notice = format!(
                    "Usage limit reached on {}; using {} as fallback for this turn.",
                    model_summary(
                        from_kind,
                        base_settings.model.as_deref(),
                        base_settings.effort.as_deref(),
                    ),
                    model_summary(target_kind, Some(&target.model), target.effort.as_deref()),
                );
                let at = transcript.begin("interjection");
                let note = native_code_core::transcript::Interjection {
                    text: notice,
                    custom_type: "custom".into(),
                    severity: None,
                };
                transcript.append(&serde_json::to_string(&note).map_err(|e| e.to_string())?);
                pending.changed(at);
                let responder = (
                    target.harness.clone(),
                    display_model_name(target_kind, &target.model),
                    Some(target.model.clone()),
                );
                final_turn_identity = Some(responder.clone());
                publish(
                    &tx,
                    &cancel,
                    Update {
                        worktree_cwd: None,
                        commands: None,
                        provider_turn_id: None,
                        turn_ready: false,
                        follow_up_delivered: Vec::new(),
                        follow_up_errors: Vec::new(),
                        delivered: None,
                        start: at,
                        rows: transcript.rows[at..].to_vec(),
                        provider_id: None,
                        model: None,
                        turn_identity: Some(responder),
                        config_model: None,
                        config_settings: None,
                        title: None,
                        context: None,
                        metrics: None,
                        usage_limit: None,
                        background: None,
                        approvals: Vec::new(),
                        approvals_resolved: Vec::new(),
                        questions: Vec::new(),
                        questions_resolved: Vec::new(),
                        handoff: None,
                        status: "Switching to fallback…".into(),
                        finished: false,
                    },
                )?;
                let mut next = base_settings.clone();
                next.model = Some(target.model.clone());
                next.model_settings = target.model_settings.clone();
                next.effort = target.effort.clone();
                next.fast = target
                    .model_settings
                    .get("fast")
                    .is_some_and(|value| value == "true");
                next.service_tier = target
                    .model_settings
                    .get("serviceTier")
                    .or_else(|| target.model_settings.get("service_tier"))
                    .cloned();
                next.thinking = target
                    .model_settings
                    .get("thinking")
                    .and_then(|value| value.parse().ok());
                if target_kind.id() != summary.provider {
                    next.account = Default::default();
                    next.pending_provider_switch = None;
                }
                if handoff_accepted {
                    next.handoff = None;
                }
                next.control = None;
                if let Some((_, info)) = &mut turn_receipt {
                    info.provider = target.harness.clone();
                    info.model = display_model_name(target_kind, &target.model);
                    info.model_id = Some(target.model.clone());
                    info.provider_turn_id = None;
                    info.metrics = None;
                    info.responder_changed = true;
                }
                used_fallback = true;
                fallback_settings = Some(next);
                usage_limit = None;
                continue;
            }
            result = attempt_result;
            break;
        }
        if result.is_ok()
            && !used_fallback
            && let Some((fingerprint, rules)) = &bot_fingerprint
        {
            locked(&store)?.save_setting(
                &format!("bot-context:{}", summary.id),
                &serde_json::json!({"provider":provider_id,"hash":fingerprint,"rules":rules})
                    .to_string(),
            )?;
        }
        if result.is_ok()
            && !used_fallback
            && !cancel.load(Ordering::Relaxed)
            && let Some(discovery) = &visual_introduction
        {
            discovery.remember(&*locked(&store)?, provider_id.as_deref())?;
        }
        result
    })();
    let cancelled =
        cancel.load(Ordering::Relaxed) || result.as_ref().is_err_and(|error| error == "Stopped");
    if let Err(error) = &result
        && !cancelled
    {
        log::error!(
            target: "native_code_gpui::runtime",
            "Turn failed for session {} ({}): {error}",
            summary.id,
            summary.provider,
        );
    }
    // A stream left open by a publisher is finalized with the turn.
    let _ = locked(&store).and_then(|store| store.finish_streaming_artifacts(summary.id));
    let handoff = prepared_handoff.map(|mut ready| {
        if handoff_accepted {
            None
        } else {
            // This accepted user message never reached the incoming provider.
            // Carry it with the ready packet when the user continues later.
            let mut carried = user_request.trim().to_owned();
            let missing: Vec<_> = turn_attachments
                .iter()
                .filter(|path| !ready.attachments.contains(path))
                .cloned()
                .collect();
            ready.attachments.extend(missing.iter().cloned());
            if !carried.is_empty() || !missing.is_empty() {
                if carried.is_empty() {
                    carried = "The user attached files.".into();
                }
                for path in &missing {
                    let marker = format!("Attached file: {}", path.display());
                    if !carried.contains(&marker) {
                        carried.push_str("\n\n");
                        carried.push_str(&marker);
                    }
                }
                ready
                    .brief
                    .push_str("\n\nAfter the switch, before this message, the user also sent:\n\n");
                ready.brief.push_str(&carried);
            }
            Some(ready)
        }
    });
    // Notes still queued when the provider finished belong to this turn; later
    // ones are refused. A stopped turn drops them with the rest of its output.
    let late_notes = notes.map(|notes| notes.close()).unwrap_or_default();
    let mut first_late_note = None;
    if history_loaded && !cancelled {
        for note in late_notes {
            let at = append_note(&mut transcript, &note);
            pending.changed(at);
            first_late_note.get_or_insert(at);
        }
    }
    let handoff_save = if let Some(ready) = &handoff {
        locked(&store).and_then(|store| {
            let mut persisted = store.agent_settings(summary.id)?.unwrap_or_default();
            persisted.pending_provider_switch = None;
            persisted.handoff = ready.clone();
            store.save_agent_settings(summary.id, &persisted)
        })
    } else {
        Ok(())
    };
    // A storage error or cancelled publish can leave this turn's latest rows
    // unseen by the UI. Replay the turn on failure before sending an error or
    // settled tools; starting after those missing rows would abort in patch().
    let mut final_start = if result.is_err() {
        turn_start
    } else {
        first_late_note.unwrap_or(transcript.rows.len())
    };
    for (ix, row) in transcript.rows.iter_mut().enumerate().skip(turn_start) {
        if row.role != "tool" {
            continue;
        }
        if let Ok(mut tool) = serde_json::from_str::<native_code_core::tool::ToolCall>(&row.text)
            && tool.state == native_code_core::tool::ToolState::Running
        {
            tool.state = if cancelled {
                native_code_core::tool::ToolState::Cancelled
            } else {
                native_code_core::tool::ToolState::Failed
            };
            if tool.output.is_empty() {
                tool.output = if cancelled {
                    "Cancelled".into()
                } else {
                    result.as_ref().err().cloned().unwrap_or_else(|| {
                        "No completion result was received before the turn ended.".into()
                    })
                };
            }
            row.text = serde_json::to_string(&tool).unwrap();
            final_start = final_start.min(ix);
        }
    }
    if let Some((cwd, id)) = &checkpoint
        && let Some(store) = native_code_core::checkpoint::store()
    {
        // The provider has exited, so this snapshot is the turn's settled result.
        let session = summary.id.to_string();
        let _ = store.exclusive(|store| {
            store.capture(&session, cwd, &edited_paths(&transcript.rows[turn_start..]))?;
            store.finish_turn(&session, cwd, id)
        });
    }
    let (start, rows, mut status) = if !history_loaded {
        // A rejected preflight has no row baseline. Writing an error at row 0
        // would replace a real conversation's first saved message.
        (
            0,
            Vec::new(),
            if cancelled {
                "Ready".into()
            } else {
                result
                    .err()
                    .unwrap_or_else(|| "Conversation was not loaded".into())
            },
        )
    } else if let Err(error) = result
        && !cancelled
    {
        let start = final_start.min(transcript.begin("error"));
        transcript.append(&error);
        pending.changed(start);
        let error = match pending.flush(
            &store,
            summary.id,
            &transcript,
            &context,
            std::time::Instant::now(),
        ) {
            Ok(()) => error,
            Err(storage) => format!("{error} · Saving failed: {storage}"),
        };
        (start, transcript.rows[start..].to_vec(), error)
    } else {
        if final_start < transcript.rows.len() {
            pending.changed(final_start);
        }
        let status = pending
            .flush(
                &store,
                summary.id,
                &transcript,
                &context,
                std::time::Instant::now(),
            )
            .map(|_| "Ready".into())
            .unwrap_or_else(|error| format!("Saving failed: {error}"));
        (final_start, transcript.rows[final_start..].to_vec(), status)
    };
    // Settle provenance in storage before notifying the view, including when
    // its window has closed or the provider was cancelled.
    if let Some((turn, mut info)) = turn_receipt {
        let completed = native_code_core::time::now_ms();
        info.duration_ms = info.started_at.map_or(0, |at| completed.saturating_sub(at));
        info.duration_known = true;
        info.completed_at = info.started_at.map(|_| completed);
        info.stopped = cancelled;
        let usage = persistence::record_turn_usage(
            &store,
            summary.id,
            &turn_project,
            turn_bot.as_deref(),
            turn_bot_id.as_deref(),
            turn,
            &info,
            &transcript,
            turn_start,
        );
        if let Err(error) = persistence::save_turn_receipt(&store, summary.id, turn, info) {
            status = format!("{status} · Saving turn metadata failed: {error}");
        }
        if let Some(snippet) = crate::preview_text::last_assistant_text(&transcript.rows, 140)
            && let Err(error) = persistence::save_turn_snippet(&store, summary.id, &snippet)
        {
            log::warn!(
                target: "native_code_gpui::app_log",
                "Could not cache the turn snippet for Projects: {error}"
            );
        }
        if let Err(error) = usage {
            status = format!("{status} · Saving usage failed: {error}");
        }
    }
    if let Err(error) = handoff_save {
        status = format!("{status} · Saving handoff failed: {error}");
    }
    // Final status must still arrive after cancellation. Dropping a window closes
    // the receiver, so the worker never keeps a closed viewport alive.
    let _ = tx.send_blocking(Update {
        // A stop can make the UI skip intermediate updates. Keep the created
        // checkout in the final receipt so the next Send cannot create it twice.
        worktree_cwd: created_worktree,
        commands: None,
        provider_turn_id: None,
        turn_ready: false,
        follow_up_delivered: accepted_messages,
        follow_up_errors: Vec::new(),
        delivered: initial_delivery,
        start,
        rows,
        provider_id,
        model: None,
        turn_identity: final_turn_identity,
        config_model: None,
        config_settings: None,
        title: None,
        context: None,
        metrics: None,
        usage_limit: if cancelled { None } else { usage_limit },
        background: None,
        approvals: Vec::new(),
        approvals_resolved: Vec::new(),
        questions: Vec::new(),
        questions_resolved: Vec::new(),
        handoff,
        status,
        finished: true,
    });
}

/// checkpointEdits.ts's sessionEditPaths: files named by successful edit tools.
pub(crate) fn edited_paths(rows: &[Row]) -> Vec<String> {
    let mut paths = Vec::new();
    for row in rows.iter().filter(|r| r.role == "tool") {
        let Ok(tool) = serde_json::from_str::<native_code_core::tool::ToolCall>(&row.text) else {
            continue;
        };
        if tool.state != native_code_core::tool::ToolState::Completed {
            continue;
        }
        let shown = tool.presentation();
        if matches!(
            shown.action.as_str(),
            "Edit" | "Write" | "MultiEdit" | "NotebookEdit"
        ) {
            let input = serde_json::from_str::<serde_json::Value>(&tool.input).unwrap_or_default();
            let many = input["paths"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|path| path.as_str());
            let desktop = tool.display.as_ref().unwrap_or(&input["__desktop"]);
            let desktop_paths = desktop["paths"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|path| path.as_str());
            for path in shown
                .file_path
                .as_deref()
                .into_iter()
                .chain(many)
                .chain(desktop_paths)
            {
                if !path.is_empty() && !paths.iter().any(|p| p == path) {
                    paths.push(path.to_owned());
                }
            }
        }
    }
    paths
}

fn shlex_quote(text: &str) -> String {
    format!(
        "\"{}\"",
        text.replace('\\', "\\\\")
            .replace('\"', "\\\"")
            .replace('$', "\\$")
            .replace('`', "\\`")
    )
}

#[cfg(test)]
mod edited_paths_tests {
    use super::*;
    use native_code_core::tool::{ToolCall, ToolState};
    use serde_json::json;

    #[test]
    fn successful_edits_keep_real_paths_across_the_whole_session() {
        let row = |name: &str, state, input: serde_json::Value| {
            let mut tool = ToolCall::new("tool", name);
            tool.state = state;
            tool.input = input.to_string();
            Row {
                role: "tool".into(),
                text: serde_json::to_string(&tool).unwrap(),
                first: true,
                sent_at: None,
            }
        };
        let rows = vec![
            row(
                "Edit",
                ToolState::Completed,
                json!({"file_path":"/repo/a.rs", "cwd":"/repo"}),
            ),
            row(
                "Read",
                ToolState::Completed,
                json!({"file_path":"/repo/read.rs"}),
            ),
            row(
                "Write",
                ToolState::Failed,
                json!({"file_path":"/repo/failed.rs"}),
            ),
            row(
                "Edit",
                ToolState::Running,
                json!({"file_path":"/repo/running.rs"}),
            ),
            Row {
                role: "user".into(),
                text: "A plain question".into(),
                first: true,
                sent_at: None,
            },
            row(
                "fileChange",
                ToolState::Completed,
                json!({"path":"/repo/a.rs", "paths":["/repo/a.rs", "relative.rs"]}),
            ),
        ];
        assert_eq!(edited_paths(&rows), ["/repo/a.rs", "relative.rs"]);
    }
}
