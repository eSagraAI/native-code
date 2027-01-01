//! The shared cloud-account service: observable status, background sign-in,
//! token refresh and sign-out over the existing encrypted Vault.
//!
//! All network and Vault work runs off the caller's thread: [`CloudAccounts::begin_sign_in`]
//! spawns the OIDC flow and reports through [`CloudAccounts::status`] and the
//! subscription channel. Startup reads only the Vault; it never touches the
//! network unless a signed-in session is close to expiry (then the refresh runs
//! on its own worker). Tokens never leave the Vault except for the request that
//! needs them, and are never logged.
use super::config::CloudConfig;
use super::oidc::{self, FlowError, GrantError};
use super::session::{self, StoredSession};
use super::types::{CloudProfile, CloudStatus};
use crate::vault::VaultService;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use zeroize::Zeroizing;

/// Message shown after the IdP rejects the refresh token (`invalid_grant`).
pub const SESSION_EXPIRED: &str = "Session expired — sign in again";

/// How the core opens the system browser; tests inject a recorder/simulator.
pub type BrowserOpener = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

static GLOBAL: OnceLock<Arc<CloudAccounts>> = OnceLock::new();

/// Initializes the process-wide service. Idempotent: the first call wins.
pub fn init_global(vault: Arc<VaultService>, config: CloudConfig) -> Arc<CloudAccounts> {
    GLOBAL
        .get_or_init(|| Arc::new(CloudAccounts::new(vault, config)))
        .clone()
}

pub fn global() -> Option<Arc<CloudAccounts>> {
    GLOBAL.get().cloned()
}

struct StatusState {
    status: CloudStatus,
    generation: u64,
    cancel: Option<Arc<AtomicBool>>,
    subscribers: Vec<async_channel::Sender<CloudStatus>>,
}

struct Inner {
    vault: Arc<VaultService>,
    config: CloudConfig,
    opener: BrowserOpener,
    refreshing: AtomicBool,
    state: Mutex<StatusState>,
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, StatusState> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn set_status(&self, status: CloudStatus) {
        let mut state = self.lock();
        publish_locked(&mut state, status);
    }

    /// Updates the status unless a sign-in flow owns the state right now.
    fn set_status_if_idle(&self, status: CloudStatus) -> bool {
        let mut state = self.lock();
        if matches!(state.status, CloudStatus::SigningIn) {
            return false;
        }
        publish_locked(&mut state, status);
        true
    }

    fn finish_sign_in(&self, generation: u64, status: CloudStatus) {
        let mut state = self.lock();
        if state.generation != generation {
            return;
        }
        state.cancel = None;
        publish_locked(&mut state, status);
    }

    /// Status write from a background refresh only if no cancel, sign-in or
    /// sign-out superseded it.
    fn set_status_for_generation(&self, generation: u64, status: CloudStatus) -> bool {
        let mut state = self.lock();
        if state.generation != generation {
            return false;
        }
        publish_locked(&mut state, status);
        true
    }
}

fn publish_locked(state: &mut StatusState, status: CloudStatus) {
    if state.status == status {
        return;
    }
    state.status = status.clone();
    state
        .subscribers
        .retain(|sender| sender.try_send(status.clone()).is_ok());
}

fn default_opener(url: &str) -> Result<(), String> {
    if !url.starts_with("https://") {
        return Err("Refusing to open an unsafe sign-in URL.".into());
    }
    crate::connectors::open_browser_url(url)
}

/// Cheap, cloneable handle to the shared account service.
#[derive(Clone)]
pub struct CloudAccounts {
    inner: Arc<Inner>,
}

impl CloudAccounts {
    pub fn new(vault: Arc<VaultService>, config: CloudConfig) -> Self {
        Self::with_opener(vault, config, Arc::new(default_opener))
    }

    /// Same as [`Self::new`] with a custom browser opener (tests simulate the
    /// browser callback without launching anything).
    pub fn with_opener(
        vault: Arc<VaultService>,
        config: CloudConfig,
        opener: BrowserOpener,
    ) -> Self {
        // Local read only: startup never does network work when signed out.
        let initial = match session::load_session(&vault) {
            Ok(Some(stored)) => CloudStatus::SignedIn(stored.profile, stored.expires_at_ms),
            Ok(None) => CloudStatus::SignedOut,
            Err(error) => CloudStatus::Error(error),
        };
        let inner = Arc::new(Inner {
            vault,
            config,
            opener,
            refreshing: AtomicBool::new(false),
            state: Mutex::new(StatusState {
                status: initial,
                generation: 0,
                cancel: None,
                subscribers: Vec::new(),
            }),
        });
        Self { inner }
    }

    pub fn config(&self) -> &CloudConfig {
        &self.inner.config
    }

    /// Relay API base URL from the account configuration.
    pub fn api_base(&self) -> &str {
        &self.inner.config.api_base
    }

    pub fn account_url(&self) -> String {
        self.inner.config.account_url()
    }

    pub fn status(&self) -> CloudStatus {
        self.inner.lock().status.clone()
    }

    /// Registers a subscriber and delivers the current status immediately, so
    /// no transition between reading `status()` and subscribing is lost.
    pub fn subscribe(&self) -> async_channel::Receiver<CloudStatus> {
        let (sender, receiver) = async_channel::unbounded();
        let mut state = self.inner.lock();
        let _ = sender.try_send(state.status.clone());
        state.subscribers.push(sender);
        receiver
    }

    fn precheck(&self) -> Result<(), String> {
        if self.inner.config.client_id.trim().is_empty() {
            return Err(
                "Sign-in isn't configured in this build yet (missing OIDC client ID). Continue in local or set NATIVE_CODE_AUTH_CLIENT_ID."
                    .into(),
            );
        }
        let vault = self.inner.vault.status();
        if vault.locked || !vault.initialized {
            return Err(if vault.locked {
                "The Vault is locked. Unlock it in Settings → Vault, then sign in again.".into()
            } else {
                "The Vault is not ready. Restart Native Code, then sign in again.".into()
            });
        }
        Ok(())
    }

    /// Starts the Authorization Code + PKCE flow on a worker thread. Returns
    /// immediately; progress and the outcome arrive through `status()` and the
    /// subscription channel. Never blocks the caller on network or browser I/O.
    pub fn begin_sign_in(&self) {
        // A second request while a flow is already running is a no-op: the
        // first worker owns the loopback listener and the state generation.
        // Restarting from the UI goes through Cancel (or Close/Retry after an
        // error) first, which resets the state to SignedOut/Error.
        if matches!(self.status(), CloudStatus::SigningIn) {
            return;
        }
        if let Err(message) = self.precheck() {
            // Another thread may have started signing in after the check
            // above; never clobber its SigningIn state with this error.
            self.inner.set_status_if_idle(CloudStatus::Error(message));
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let generation = {
            let mut state = self.inner.lock();
            // Atomic re-check under the same lock that publishes SigningIn:
            // two concurrent callers cannot both start a flow.
            if matches!(state.status, CloudStatus::SigningIn) {
                return;
            }
            if let Some(previous) = state.cancel.take() {
                previous.store(true, Ordering::SeqCst);
            }
            state.generation = state.generation.wrapping_add(1);
            let generation = state.generation;
            state.cancel = Some(cancel.clone());
            publish_locked(&mut state, CloudStatus::SigningIn);
            generation
        };
        let inner = self.inner.clone();
        let worker_cancel = cancel.clone();
        let spawned = std::thread::Builder::new()
            .name("nc-cloud-sign-in".into())
            .spawn(move || {
                let opener: &(dyn Fn(&str) -> Result<(), String> + Send + Sync) =
                    inner.opener.as_ref();
                let outcome = oidc::run_authorization_code_flow(
                    &inner.config,
                    opener,
                    &worker_cancel,
                    inner.config.sign_in_timeout,
                );
                match outcome {
                    Ok(authorized) => {
                        let stored = StoredSession::from_tokens(
                            &inner.config.issuer,
                            &inner.config.client_id,
                            authorized.access,
                            authorized.refresh_token,
                            authorized.expires_at_ms,
                            authorized.profile,
                        );
                        // Hold the state lock while checking the generation and
                        // persisting: a cancel or sign-out that bumped the
                        // generation must never be resurrected by a late save.
                        let mut state = inner.lock();
                        if state.generation != generation {
                            return;
                        }
                        match session::save_session(&inner.vault, &stored) {
                            Ok(()) => {
                                state.cancel = None;
                                publish_locked(
                                    &mut state,
                                    CloudStatus::SignedIn(
                                        stored.profile.clone(),
                                        stored.expires_at_ms,
                                    ),
                                );
                            }
                            Err(error) => {
                                state.cancel = None;
                                publish_locked(
                                    &mut state,
                                    CloudStatus::Error(format!(
                                        "Signed in, but the session could not be saved in the Vault: {error}"
                                    )),
                                );
                            }
                        }
                    }
                    Err(FlowError::Cancelled) => {
                        inner.finish_sign_in(generation, CloudStatus::SignedOut)
                    }
                    Err(FlowError::Message(message)) => {
                        inner.finish_sign_in(generation, CloudStatus::Error(message))
                    }
                }
            });
        if spawned.is_err() {
            cancel.store(true, Ordering::SeqCst);
            self.inner.finish_sign_in(
                generation,
                CloudStatus::Error("Could not start the sign-in worker. Try again.".into()),
            );
        }
    }

    /// Cancels a pending sign-in without opening the browser again.
    pub fn cancel_sign_in(&self) {
        let mut state = self.inner.lock();
        let signing_in = matches!(state.status, CloudStatus::SigningIn);
        if let Some(cancel) = state.cancel.take() {
            cancel.store(true, Ordering::SeqCst);
        }
        if signing_in {
            state.generation = state.generation.wrapping_add(1);
            publish_locked(&mut state, CloudStatus::SignedOut);
        }
    }

    /// Removes the session from the Vault and returns to signed out. Local
    /// features are unaffected and the call never waits on the network: the
    /// stored refresh token is revoked best-effort at the issuer on a
    /// background thread (network/5xx failures and timeouts are ignored), so
    /// the caller (including the UI thread) is never blocked. Tokens are never
    /// logged.
    pub fn sign_out(&self) -> Result<(), String> {
        {
            let mut state = self.inner.lock();
            if let Some(cancel) = state.cancel.take() {
                cancel.store(true, Ordering::SeqCst);
            }
            state.generation = state.generation.wrapping_add(1);
        }
        let stored = match session::load_session(&self.inner.vault) {
            Ok(stored) => stored,
            Err(_) => None,
        };
        match session::delete_session(&self.inner.vault) {
            Ok(_) => {
                self.inner.set_status(CloudStatus::SignedOut);
                if let Some(refresh_token) = stored.and_then(|stored| stored.refresh_token) {
                    let config = self.inner.config.clone();
                    let _ = std::thread::Builder::new()
                        .name("nc-cloud-revoke".into())
                        .spawn(move || {
                            let _ = oidc::revoke_refresh_token(&config, &refresh_token);
                        });
                }
                Ok(())
            }
            Err(error) => {
                let message = format!(
                    "Cannot sign out: the Vault could not remove the stored session ({error})."
                );
                self.inner.set_status(CloudStatus::Error(message.clone()));
                Err(message)
            }
        }
    }

    /// Re-reads the Vault (local only). Call when the Vault may have unlocked
    /// or Settings → Account opens. If the stored session is close to expiry,
    /// schedules the refresh on a worker thread.
    pub fn reload(&self) {
        if matches!(self.status(), CloudStatus::SigningIn) {
            return;
        }
        let now = crate::time::now_ms() as i64;
        match session::load_session(&self.inner.vault) {
            Ok(Some(stored)) => {
                if stored.expires_at_ms <= now && stored.refresh_token.is_none() {
                    let _ = session::delete_session(&self.inner.vault);
                    self.inner
                        .set_status_if_idle(CloudStatus::Error(SESSION_EXPIRED.into()));
                    return;
                }
                let near_expiry = stored.needs_refresh(now);
                self.inner.set_status_if_idle(CloudStatus::SignedIn(
                    stored.profile,
                    stored.expires_at_ms,
                ));
                if near_expiry {
                    self.spawn_refresh();
                }
            }
            Ok(None) => {
                self.inner.set_status_if_idle(CloudStatus::SignedOut);
            }
            Err(error) => {
                self.inner.set_status_if_idle(CloudStatus::Error(error));
            }
        }
    }

    fn spawn_refresh(&self) {
        if matches!(self.status(), CloudStatus::SigningIn) {
            return;
        }
        let accounts = self.clone();
        let _ = std::thread::Builder::new()
            .name("nc-cloud-refresh".into())
            .spawn(move || {
                let _ = accounts.refresh_if_needed();
            });
    }

    /// Whether the stored session is signed in and close to expiry. Local read;
    /// no network.
    pub fn needs_refresh(&self) -> bool {
        let now = crate::time::now_ms() as i64;
        matches!(
            session::load_session(&self.inner.vault),
            Ok(Some(stored)) if stored.needs_refresh(now)
        )
    }

    /// Refreshes the access token when the stored session is near expiry.
    ///
    /// Synchronous: call from a worker thread (or let [`Self::reload`] schedule
    /// it). No network happens when signed out or when the token is still
    /// fresh. `invalid_grant` removes the session and reports
    /// [`SESSION_EXPIRED`]; transient failures keep the session signed in and
    /// return the error.
    pub fn refresh_if_needed(&self) -> Result<bool, String> {
        if matches!(self.status(), CloudStatus::SigningIn) {
            return Ok(false);
        }
        struct Reset<'a>(&'a AtomicBool);
        impl Drop for Reset<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::SeqCst);
            }
        }
        if self.inner.refreshing.swap(true, Ordering::SeqCst) {
            return Ok(false);
        }
        let _reset = Reset(&self.inner.refreshing);
        self.refresh_session()
    }

    fn refresh_session(&self) -> Result<bool, String> {
        let generation = {
            let state = self.inner.lock();
            if matches!(state.status, CloudStatus::SigningIn) {
                return Ok(false);
            }
            state.generation
        };
        let now = crate::time::now_ms() as i64;
        let stored = match session::load_session(&self.inner.vault) {
            Ok(Some(stored)) => stored,
            Ok(None) => {
                self.inner.set_status_if_idle(CloudStatus::SignedOut);
                return Ok(false);
            }
            Err(error) => return Err(error),
        };
        if stored.expires_at_ms <= now && stored.refresh_token.is_none() {
            let mut state = self.inner.lock();
            if state.generation != generation {
                return Ok(false);
            }
            let _ = session::delete_session(&self.inner.vault);
            publish_locked(&mut state, CloudStatus::Error(SESSION_EXPIRED.into()));
            return Err(SESSION_EXPIRED.to_owned());
        }
        if !stored.needs_refresh(now) {
            self.inner.set_status_for_generation(
                generation,
                CloudStatus::SignedIn(stored.profile.clone(), stored.expires_at_ms),
            );
            return Ok(false);
        }
        let Some(refresh_token) = stored.refresh_token.clone() else {
            return Ok(false);
        };
        let discovery = match oidc::discover(&self.inner.config) {
            Ok(discovery) => discovery,
            Err(error) => {
                self.inner.set_status_for_generation(
                    generation,
                    CloudStatus::SignedIn(stored.profile.clone(), stored.expires_at_ms),
                );
                return Err(error);
            }
        };
        match oidc::refresh_tokens(&self.inner.config, &discovery, refresh_token.as_str()) {
            Ok(tokens) => {
                let expires_in = tokens.expires_in.unwrap_or(3600).max(1);
                let expires_at_ms = now.saturating_add((expires_in as i64).saturating_mul(1000));
                let profile = match tokens.id_token.as_deref() {
                    Some(id_token) => oidc::profile_from_refreshed_id_token(
                        id_token,
                        &self.inner.config,
                        &discovery,
                        &stored.profile,
                    ),
                    None => stored.profile.clone(),
                };
                let refresh_token = tokens
                    .refresh_token
                    .map(Zeroizing::new)
                    .or_else(|| stored.refresh_token.clone());
                let next = StoredSession::from_tokens(
                    &self.inner.config.issuer,
                    &self.inner.config.client_id,
                    Zeroizing::new(tokens.access_token),
                    refresh_token,
                    expires_at_ms,
                    profile.clone(),
                );
                // Hold the state lock across the generation check and the
                // Vault write so a concurrent sign-out or new sign-in can never
                // be overwritten by this late refresh.
                let mut state = self.inner.lock();
                if state.generation != generation {
                    return Ok(false);
                }
                if let Err(error) = session::save_session(&self.inner.vault, &next) {
                    publish_locked(
                        &mut state,
                        CloudStatus::SignedIn(stored.profile.clone(), stored.expires_at_ms),
                    );
                    return Err(format!(
                        "Could not save the refreshed account session: {error}"
                    ));
                }
                publish_locked(&mut state, CloudStatus::SignedIn(profile, expires_at_ms));
                Ok(true)
            }
            Err(GrantError::InvalidGrant(_)) => {
                let mut state = self.inner.lock();
                if state.generation != generation {
                    return Ok(false);
                }
                let _ = session::delete_session(&self.inner.vault);
                publish_locked(&mut state, CloudStatus::Error(SESSION_EXPIRED.into()));
                Err(SESSION_EXPIRED.to_owned())
            }
            Err(GrantError::Other(error)) => {
                // Offline or server hiccup: keep the session, report the error.
                self.inner.set_status_for_generation(
                    generation,
                    CloudStatus::SignedIn(stored.profile, stored.expires_at_ms),
                );
                Err(error)
            }
        }
    }

    /// The current access token from the Vault, refreshing it first when it is
    /// close to expiry. `Ok(None)` means signed out; errors are user-facing.
    /// Call from a worker thread: a refresh may touch the network.
    pub fn access_token(&self) -> Result<Option<Zeroizing<String>>, String> {
        let stored = match session::load_session(&self.inner.vault)? {
            Some(stored) => stored,
            None => return Ok(None),
        };
        let now = crate::time::now_ms() as i64;
        if stored.needs_refresh(now) {
            // A transient refresh failure keeps the existing token usable
            // until the relay rejects it.
            let _ = self.refresh_if_needed();
            if let Some(refreshed) = session::load_session(&self.inner.vault)? {
                return Ok(Some(refreshed.access));
            }
        }
        Ok(Some(stored.access))
    }

    /// Optional validation call against the relay `/v1/me` endpoint. Needs a
    /// signed-in session; gives a clear error when signed out or offline.
    pub fn me(&self) -> Result<CloudProfile, String> {
        let stored = session::load_session(&self.inner.vault)?
            .ok_or_else(|| "Not signed in.".to_string())?;
        let fetched = oidc::fetch_me(&self.inner.config, stored.access.as_str())?;
        let mut profile = stored.profile.clone();
        if !fetched.sub.is_empty() {
            if !profile.sub.is_empty() && fetched.sub != profile.sub {
                return Err("The account service returned a different account.".into());
            }
            profile.sub = fetched.sub;
        }
        if !fetched.email.is_empty() {
            profile.email = fetched.email;
        }
        if !fetched.name.is_empty() {
            profile.name = fetched.name;
        }
        if fetched.picture.is_some() {
            profile.picture = fetched.picture;
        }
        if profile.sub.is_empty() {
            return Err("The account service returned a profile without a subject.".into());
        }
        if profile != stored.profile {
            let next = StoredSession::from_tokens(
                &stored.issuer,
                &stored.client_id,
                stored.access.clone(),
                stored.refresh_token.clone(),
                stored.expires_at_ms,
                profile.clone(),
            );
            let _ = session::save_session(&self.inner.vault, &next);
            self.inner
                .set_status_if_idle(CloudStatus::SignedIn(profile.clone(), stored.expires_at_ms));
        }
        Ok(profile)
    }
}
