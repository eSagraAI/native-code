//! The vault service the app owns: lock state, entries, agent handles and the
//! secret-request flow.
//!
//! The service holds the master key and the decrypted entries in memory only
//! while unlocked; locking drops them (zeroized on drop). Every method is
//! blocking: the shell, the Settings page and the bridge workers call it from
//! their own threads. Agent-facing operations never return secret values: a
//! granted handle lets [`VaultService::exec_with_handle`] inject the secret
//! into a command's environment or a temporary file and redacts it from the
//! captured output.
use super::{
    crypto::{self, MasterKey},
    file, system_key,
    types::{self, Entry, EntryKind, EntryView, Envelope, Header, KeyMode, Payload, Scope},
};
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io::Read,
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex, OnceLock, RwLock},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

static GLOBAL: OnceLock<Arc<VaultService>> = OnceLock::new();

/// Initializes the shared service under the app's data directory. Idempotent:
/// the first root wins for the process.
pub fn init_global(root: PathBuf) -> Result<Arc<VaultService>, String> {
    if let Some(service) = GLOBAL.get() {
        return Ok(service.clone());
    }
    let service = Arc::new(VaultService::start(root)?);
    // The normal desktop experience has no manual unlock step: create a fresh
    // vault protected by the user's session when none exists and unlock an
    // existing one in `start`. On Windows, legacy passphrase vaults stay
    // untouched until the one-time migration to DPAPI, never silently
    // rewritten; elsewhere a passphrase vault is unlocked in Settings.
    if let Err(error) = service.ensure_ready() {
        service.set_notice(Some(error));
    }
    if service.notice().as_deref() == Some(system_key::WAITING) {
        let waiting = service.clone();
        std::thread::spawn(move || waiting.wait_for_keyring());
    }
    let _ = GLOBAL.set(service.clone());
    Ok(service)
}

pub fn global() -> Option<Arc<VaultService>> {
    GLOBAL.get().cloned()
}

/// Auto-lock is not part of the normal desktop vault. The value stays zero for
/// status/tool compatibility; locking requires an explicit internal call.
pub const DEFAULT_AUTO_LOCK_MINUTES: u64 = 0;
pub const MIN_TTL_SECONDS: u64 = 60;
pub const MAX_TTL_SECONDS: u64 = 8 * 3600;
pub const DEFAULT_TTL_SECONDS: u64 = 600;
pub const DEFAULT_WAIT_SECONDS: u64 = 300;
pub const MAX_WAIT_SECONDS: u64 = 900;
pub const DEFAULT_EXEC_TIMEOUT_SECONDS: u64 = 60;
pub const MAX_EXEC_TIMEOUT_SECONDS: u64 = 600;
const MAX_STREAM: usize = 64 * 1024;
const SETTINGS_FILE: &str = "settings.json";

fn now_ms() -> i64 {
    crate::time::now_ms() as i64
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
struct ServiceSettings {
    auto_lock_minutes: u64,
}

impl Default for ServiceSettings {
    fn default() -> Self {
        Self {
            auto_lock_minutes: DEFAULT_AUTO_LOCK_MINUTES,
        }
    }
}

/// What the add/edit form sends. An empty `value` on update keeps the stored
/// secret, so metadata can change without retyping it.
#[derive(Clone, Debug, Default)]
pub struct EntryInput {
    pub name: String,
    pub kind: EntryKind,
    pub value: Option<String>,
    pub notes: String,
    pub tags: Vec<String>,
    pub scope: Scope,
}

/// What an agent sends with `vault_request`. The user decides the value,
/// whether to save it and the final TTL in the native form.
#[derive(Clone, Debug)]
pub struct SecretRequestInput {
    pub name: String,
    pub kind: EntryKind,
    pub description: String,
    pub reason: String,
    pub scope: Scope,
    pub ttl_seconds: u64,
    pub env_name: Option<String>,
    /// The other computer that will use the secret, when it is not this one.
    pub machine: Option<String>,
}

/// A pending secret request as the UI shows it.
#[derive(Clone, Debug, Serialize)]
pub struct PendingRequestView {
    pub id: String,
    pub session: i64,
    pub name: String,
    pub kind: EntryKind,
    pub description: String,
    pub reason: String,
    pub scope: Scope,
    pub created_ms: i64,
    pub suggested_ttl_seconds: u64,
    pub suggested_env_name: Option<String>,
    /// The other computer that will use the secret, when it is not this one.
    pub machine: Option<String>,
}

struct PendingRequest {
    view: PendingRequestView,
    wait_deadline: Instant,
}

/// The user's answer in the native form.
pub enum RequestDecision {
    Approve {
        value: String,
        save: bool,
        ttl_seconds: u64,
        env_name: String,
    },
    /// Use an existing vault entry without asking the user to type the value
    /// again. The value still never leaves the process.
    ApproveExisting {
        entry_id: String,
        ttl_seconds: u64,
        env_name: String,
    },
    Deny,
}

/// What travels back to the blocked bridge worker.
enum RequestReply {
    Decision(RequestDecision),
    Failed(String),
}

/// What the agent receives back: a handle and metadata, never the value.
#[derive(Clone, Debug, Serialize)]
pub struct RequestOutcome {
    pub status: &'static str,
    pub handle: String,
    pub expires_ms: i64,
    pub entry_id: Option<String>,
    pub name: String,
    pub kind: EntryKind,
    pub env_name: String,
    pub saved: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExecMode {
    Env,
    File,
}

impl ExecMode {
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "env" => Some(Self::Env),
            "file" => Some(Self::File),
            _ => None,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Env => "env",
            Self::File => "file",
        }
    }
}

/// What `vault_exec` sends.
#[derive(Clone, Debug)]
pub struct ExecInput {
    pub handle: String,
    pub command: String,
    pub mode: ExecMode,
    pub env_name: Option<String>,
    pub cwd: Option<String>,
    pub timeout_seconds: Option<u64>,
}

impl ExecInput {
    pub fn check(&self) -> Result<(), String> {
        let command = self.command.trim();
        if command.is_empty() || command.len() > 65_536 {
            return Err("Provide a command between 1 and 65536 characters.".into());
        }
        Ok(())
    }
}

/// A secret on its way to the one command it was approved for. It has no
/// `Debug` or `Serialize` on purpose.
pub struct ReleasedSecret {
    pub value: Zeroizing<String>,
    pub env_name: String,
}

impl ReleasedSecret {
    pub fn new(value: String, env_name: String) -> Self {
        Self {
            value: Zeroizing::new(value),
            env_name,
        }
    }
}

/// What `vault_exec` returns. Output is bounded and redacted.
#[derive(Clone, Debug, Serialize)]
pub struct ExecOutcome {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    pub truncated: bool,
    pub mode: ExecMode,
    pub env_name: String,
}

/// Password generator options.
#[derive(Clone, Debug)]
pub struct GeneratorOptions {
    pub length: usize,
    pub upper: bool,
    pub lower: bool,
    pub digits: bool,
    pub symbols: bool,
    pub avoid_ambiguous: bool,
}

impl Default for GeneratorOptions {
    fn default() -> Self {
        Self {
            length: 20,
            upper: true,
            lower: true,
            digits: true,
            symbols: true,
            avoid_ambiguous: true,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ExportReport {
    pub path: String,
    pub entries: usize,
    pub key_mode: KeyMode,
}

#[derive(Clone, Debug, Serialize)]
pub struct ImportReport {
    pub added: usize,
    pub skipped: usize,
    pub total: usize,
}

/// The security state the Settings page and `vault_status` report.
#[derive(Clone, Debug, Serialize)]
pub struct VaultStatusView {
    pub initialized: bool,
    pub locked: bool,
    pub key_mode: Option<KeyMode>,
    pub entries: usize,
    pub handles: usize,
    pub pending_requests: usize,
    pub auto_lock_minutes: u64,
    pub file: String,
    pub notice: Option<String>,
    /// True for a legacy passphrase vault that must be migrated once to DPAPI.
    /// Only on Windows: elsewhere a passphrase vault is a supported mode.
    pub migration_required: bool,
}

impl VaultStatusView {
    /// Whether the vault only needs its master passphrase to open.
    pub fn needs_passphrase(&self) -> bool {
        self.locked && !self.migration_required && self.key_mode == Some(KeyMode::Passphrase)
    }

    /// What to tell a feature that found the vault locked.
    pub fn locked_message(&self) -> &'static str {
        if KeyMode::SYSTEM == KeyMode::Dpapi {
            "The Vault is not available. Restart Native Code to unlock it with Windows DPAPI."
        } else {
            "The Vault is not available. Unlock it in Settings → Vault."
        }
    }
}

struct Handle {
    session: i64,
    entry_id: Option<String>,
    ephemeral: Option<Zeroizing<String>>,
    env_name: String,
    expires_ms: i64,
}

struct Unlocked {
    master: MasterKey,
    header: Header,
    payload: Payload,
    handles: HashMap<String, Handle>,
    last_activity: Instant,
}

enum State {
    Locked,
    Unlocked(Box<Unlocked>),
}

pub struct VaultService {
    root: PathBuf,
    state: Mutex<State>,
    initialized: Mutex<bool>,
    key_mode: RwLock<Option<KeyMode>>,
    pending: Mutex<Vec<PendingRequest>>,
    responders: Mutex<HashMap<String, mpsc::Sender<RequestReply>>>,
    settings: RwLock<ServiceSettings>,
    notice: RwLock<Option<String>>,
    default_cwd: RwLock<Option<PathBuf>>,
}

/// Opens a vault that needs no passphrase, without letting a keyring that is
/// asking for its own password hold the app's start.
fn open_automatically(envelope: &Envelope) -> Result<(MasterKey, Payload), String> {
    let open = |envelope: &Envelope| {
        let master = types::unwrap_master(envelope, None)?;
        let payload = types::open_payload(envelope, &master)?;
        Ok((master, payload))
    };
    if envelope.header.key_mode != KeyMode::Keyring {
        return open(envelope);
    }
    let envelope = envelope.clone();
    system_key::within(system_key::STARTUP_WAIT, move || open(&envelope))
}

impl VaultService {
    pub fn start(root: PathBuf) -> Result<Self, String> {
        std::fs::create_dir_all(&root)
            .map_err(|error| format!("Cannot create {}: {error}", root.display()))?;
        let settings = load_settings(&root);
        // A vault protected by the user's session (DPAPI or the keyring) unlocks
        // immediately at startup; there is no manual lock screen. Passphrase
        // vaults remain locked: Windows migrates them once to DPAPI, other
        // systems ask for the passphrase in Settings.
        let (state, initialized, key_mode, notice) = match file::load(&root) {
            Ok(Some(envelope)) => match envelope.header.key_mode {
                mode @ (KeyMode::Dpapi | KeyMode::Keyring) => match open_automatically(&envelope) {
                    Ok((master, payload)) => (
                        State::Unlocked(Box::new(Unlocked {
                            master,
                            header: envelope.header.clone(),
                            payload,
                            handles: HashMap::new(),
                            last_activity: Instant::now(),
                        })),
                        true,
                        Some(mode),
                        None,
                    ),
                    Err(error) => (State::Locked, true, Some(mode), Some(error)),
                },
                KeyMode::Passphrase => (State::Locked, true, Some(KeyMode::Passphrase), None),
            },
            Ok(None) => (State::Locked, false, None, None),
            Err(error) => (State::Locked, true, None, Some(error)),
        };
        Ok(Self {
            root,
            state: Mutex::new(state),
            initialized: Mutex::new(initialized),
            key_mode: RwLock::new(key_mode),
            pending: Mutex::new(Vec::new()),
            responders: Mutex::new(HashMap::new()),
            settings: RwLock::new(settings),
            notice: RwLock::new(notice),
            default_cwd: RwLock::new(None),
        })
    }

    /// Makes the vault ready for a normal desktop launch. Creates a fresh empty
    /// vault protected by DPAPI on Windows, or by the desktop's keyring
    /// elsewhere, when none exists; existing ones were already unlocked in
    /// [`Self::start`]. Legacy passphrase vaults are reported through
    /// `status().migration_required` instead of being rewritten implicitly.
    /// Without a keyring this fails and Settings offers a master passphrase.
    pub fn ensure_ready(&self) -> Result<(), String> {
        if self.is_initialized() {
            return Ok(());
        }
        self.initialize(KeyMode::SYSTEM, None)
    }

    /// Finishes opening or creating the vault once the keyring answers, however
    /// long its own password dialog stays open.
    fn wait_for_keyring(&self) {
        let outcome = if self.is_initialized() {
            self.unlock(None)
        } else {
            self.create(KeyMode::Keyring, None, None)
        };
        if let Err(error) = outcome {
            self.set_notice(Some(error));
        }
    }

    /// Whether the file on disk is a legacy passphrase vault that needs the
    /// one-time migration to DPAPI.
    pub fn migration_required(&self) -> bool {
        self.status().migration_required
    }

    /// One-time, non-destructive migration of a legacy passphrase vault to
    /// Windows DPAPI. Verifies the passphrase and payload first, writes an
    /// encrypted backup of the original envelope, then atomically replaces the
    /// vault with the same master key/data re-wrapped with DPAPI. A wrong
    /// passphrase or failed write leaves the original file untouched.
    pub fn migrate_passphrase_to_dpapi(&self, passphrase: &str) -> Result<(), String> {
        let envelope = file::load(&self.root)?.ok_or("No vault exists yet.")?;
        if envelope.header.key_mode != KeyMode::Passphrase {
            return Err("This vault does not use a passphrase.".into());
        }
        let master = types::unwrap_master(&envelope, Some(passphrase))?;
        let payload = types::open_payload(&envelope, &master)?;
        // Build and re-open the replacement envelope before touching disk.
        let header = types::new_header(KeyMode::Dpapi, &master, None)?;
        let migrated = types::seal_payload(&header, &master, &payload)?;
        let verified = types::unwrap_master(&migrated, None)
            .and_then(|key| types::open_payload(&migrated, &key))?;
        drop(verified);
        // Keep the original ciphertext as an encrypted backup; no plaintext
        // secrets are copied, and the old file is replaced only after the
        // backup and the verified new envelope are safely written.
        file::save_backup(&self.root)?;
        file::save(&self.root, &migrated)?;
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Vault state is unavailable")?;
        *state = State::Unlocked(Box::new(Unlocked {
            master,
            header,
            payload,
            handles: HashMap::new(),
            last_activity: Instant::now(),
        }));
        drop(state);
        self.set_initialized(KeyMode::Dpapi);
        self.set_notice(None);
        Ok(())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn notice(&self) -> Option<String> {
        self.notice.read().ok().and_then(|notice| notice.clone())
    }

    fn set_notice(&self, notice: Option<String>) {
        if let Ok(mut slot) = self.notice.write() {
            *slot = notice;
        }
    }

    pub fn set_default_cwd(&self, cwd: Option<PathBuf>) {
        if let Ok(mut slot) = self.default_cwd.write() {
            *slot = cwd;
        }
    }

    /// The thread's project directory as a display string, when set.
    pub fn default_cwd_display(&self) -> Option<String> {
        self.default_cwd
            .read()
            .ok()
            .and_then(|cwd| cwd.clone())
            .map(|cwd| cwd.to_string_lossy().into_owned())
    }

    fn is_initialized(&self) -> bool {
        self.initialized.lock().map(|flag| *flag).unwrap_or(false)
    }

    fn set_initialized(&self, mode: KeyMode) {
        if let Ok(mut flag) = self.initialized.lock() {
            *flag = true;
        }
        if let Ok(mut slot) = self.key_mode.write() {
            *slot = Some(mode);
        }
    }

    pub fn auto_lock_minutes(&self) -> u64 {
        // Normal desktop vaults never auto-lock; see DEFAULT_AUTO_LOCK_MINUTES.
        let _ = &self.settings;
        0
    }

    pub fn set_auto_lock_minutes(&self, _minutes: u64) -> Result<(), String> {
        // Kept as a compatibility no-op: auto-lock is no longer part of the
        // normal vault experience. Legacy settings.json files are ignored.
        Ok(())
    }

    pub fn status(&self) -> VaultStatusView {
        let (locked, entries, handles, key_mode) = {
            let state = self
                .state
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            match &*state {
                State::Locked => (true, 0, 0, self.key_mode.read().ok().and_then(|mode| *mode)),
                State::Unlocked(unlocked) => (
                    false,
                    unlocked.payload.entries.len(),
                    unlocked.handles.len(),
                    Some(unlocked.header.key_mode),
                ),
            }
        };
        let pending = self
            .pending
            .lock()
            .map(|pending| pending.len())
            .unwrap_or(0);
        let key_mode = key_mode.or_else(|| self.key_mode.read().ok().and_then(|mode| *mode));
        VaultStatusView {
            initialized: self.is_initialized(),
            locked,
            key_mode,
            migration_required: KeyMode::SYSTEM == KeyMode::Dpapi
                && self.is_initialized()
                && key_mode == Some(KeyMode::Passphrase),
            entries,
            handles,
            pending_requests: pending,
            auto_lock_minutes: 0,
            file: file::vault_path(&self.root).to_string_lossy().into_owned(),
            notice: self.notice(),
        }
    }

    /// Auto-lock is disabled in the normal desktop vault. Kept for
    /// compatibility with callers/tests; always returns false.
    pub fn tick(&self) -> bool {
        false
    }

    fn touch(unlocked: &mut Unlocked) {
        unlocked.last_activity = Instant::now();
    }

    /// Creates a new vault. `passphrase` is required for [`KeyMode::Passphrase`]
    /// and ignored for the others. The vault is left unlocked.
    pub fn initialize(&self, mode: KeyMode, passphrase: Option<&str>) -> Result<(), String> {
        self.create(mode, passphrase, Some(system_key::STARTUP_WAIT))
    }

    /// `wait` bounds how long a keyring may take to answer.
    fn create(
        &self,
        mode: KeyMode,
        passphrase: Option<&str>,
        wait: Option<Duration>,
    ) -> Result<(), String> {
        if file::load(&self.root).ok().flatten().is_some() {
            return Err(
                "A vault already exists in this data directory. Unlock it or remove its file to start over."
                    .into(),
            );
        }
        if mode == KeyMode::Passphrase && passphrase.is_none_or(str::is_empty) {
            return Err("Choose a master passphrase to protect this vault.".into());
        }
        let master = MasterKey::generate();
        let (master, header) = match wait {
            Some(wait) if mode == KeyMode::Keyring => system_key::within(wait, move || {
                types::new_header(mode, &master, None).map(|header| (master, header))
            })?,
            _ => {
                let header = types::new_header(mode, &master, passphrase)?;
                (master, header)
            }
        };
        let payload = Payload::new(now_ms());
        let envelope = types::seal_payload(&header, &master, &payload)?;
        file::save(&self.root, &envelope)?;
        self.set_initialized(mode);
        self.set_notice(None);
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Vault state is unavailable")?;
        *state = State::Unlocked(Box::new(Unlocked {
            master,
            header,
            payload,
            handles: HashMap::new(),
            last_activity: Instant::now(),
        }));
        Ok(())
    }

    /// Unlocks the vault. DPAPI and keyring modes need no passphrase;
    /// passphrase mode requires the master passphrase.
    pub fn unlock(&self, passphrase: Option<&str>) -> Result<(), String> {
        let envelope = file::load(&self.root)?.ok_or("No vault exists yet.")?;
        let master = types::unwrap_master(&envelope, passphrase)?;
        let payload = types::open_payload(&envelope, &master)?;
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Vault state is unavailable")?;
        *state = State::Unlocked(Box::new(Unlocked {
            master,
            header: envelope.header.clone(),
            payload,
            handles: HashMap::new(),
            last_activity: Instant::now(),
        }));
        drop(state);
        self.set_initialized(envelope.header.key_mode);
        self.set_notice(None);
        Ok(())
    }

    /// Locks the vault, dropping the master key, the decrypted entries and
    /// every handle (all zeroized on drop).
    pub fn lock(&self) {
        {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            *state = State::Locked;
        }
        // Deny any pending request so its waiter does not hang.
        self.fail_all_pending("The vault was locked before the request was answered.");
    }

    /// Changes the master passphrase. Requires an unlocked passphrase-mode
    /// vault and the current passphrase.
    pub fn change_passphrase(&self, current: &str, next: &str) -> Result<(), String> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Vault state is unavailable")?;
        let State::Unlocked(unlocked) = &mut *state else {
            return Err("Unlock the vault before changing its passphrase.".into());
        };
        if unlocked.header.key_mode != KeyMode::Passphrase {
            return Err(format!(
                "This vault is protected with {}, not a passphrase.",
                unlocked.header.key_mode.label()
            ));
        }
        // Verify the current passphrase against the stored wrap.
        let probe = Envelope {
            header: unlocked.header.clone(),
            payload: types::PayloadSerde {
                nonce: String::new(),
                data: String::new(),
            },
        };
        types::unwrap_master(&probe, Some(current))?;
        let header = types::rewrap_passphrase(&unlocked.header, &unlocked.master, next)?;
        let envelope = types::seal_payload(&header, &unlocked.master, &unlocked.payload)?;
        file::save(&self.root, &envelope)?;
        unlocked.header = header;
        Self::touch(unlocked);
        Ok(())
    }

    /// Runs `operation` with the unlocked state, applying the auto-lock check
    /// first.
    fn with_unlocked<T>(
        &self,
        operation: impl FnOnce(&mut Unlocked) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Vault state is unavailable")?;
        match &mut *state {
            State::Unlocked(unlocked) => {
                let result = operation(unlocked);
                if result.is_ok() {
                    Self::touch(unlocked);
                }
                result
            }
            State::Locked => Err(
                "The vault is not available. Restart Native Code; if this is a legacy passphrase vault, finish its one-time migration in Settings -> Vault."
                    .into(),
            ),
        }
    }

    /// Persists the current payload while unlocked.
    fn persist(&self, unlocked: &Unlocked) -> Result<(), String> {
        let envelope = types::seal_payload(&unlocked.header, &unlocked.master, &unlocked.payload)?;
        file::save(&self.root, &envelope)
    }

    /// Metadata-only persistence failure sets a notice instead of failing the
    /// caller's operation.
    fn persist_notice(&self, unlocked: &Unlocked) {
        if let Err(error) = self.persist(unlocked) {
            self.set_notice(Some(error));
        }
    }

    /// Lists entry metadata (never values), filtered by a case-insensitive
    /// query over name, notes and tags.
    pub fn list(
        &self,
        query: Option<&str>,
        kind: Option<EntryKind>,
        project: Option<&str>,
    ) -> Result<Vec<EntryView>, String> {
        self.with_unlocked(|unlocked| {
            let query = query
                .map(|q| q.trim().to_lowercase())
                .filter(|q| !q.is_empty());
            let mut views: Vec<EntryView> = unlocked
                .payload
                .entries
                .iter()
                .filter(|entry| kind.is_none_or(|wanted| wanted == entry.kind))
                .filter(|entry| match project {
                    None => true,
                    Some(project) => match &entry.scope {
                        Scope::Global => true,
                        Scope::Project(path) => path == project,
                    },
                })
                .filter(|entry| match &query {
                    None => true,
                    Some(query) => {
                        entry.name.to_lowercase().contains(query)
                            || entry.notes.to_lowercase().contains(query)
                            || entry
                                .tags
                                .iter()
                                .any(|tag| tag.to_lowercase().contains(query))
                    }
                })
                .map(Entry::view)
                .collect();
            views.sort_by_key(|view| view.name.to_lowercase());
            Ok(views)
        })
    }

    fn validate_entry(input: &EntryInput, updating: bool) -> Result<(), String> {
        let name = input.name.trim();
        if name.is_empty() || name.len() > 120 {
            return Err("Provide a name between 1 and 120 characters.".into());
        }
        if input.notes.len() > 4000 {
            return Err("Notes are limited to 4000 characters.".into());
        }
        if input.tags.len() > 20 || input.tags.iter().any(|tag| tag.len() > 40) {
            return Err("Use at most 20 tags of 40 characters each.".into());
        }
        if !updating && input.value.as_deref().is_none_or(str::is_empty) {
            return Err("Provide the secret value.".into());
        }
        if let Some(value) = &input.value {
            if value.len() > 64 * 1024 {
                return Err("Secret values are limited to 64 KiB.".into());
            }
        }
        Ok(())
    }

    pub fn add_entry(&self, input: EntryInput) -> Result<EntryView, String> {
        Self::validate_entry(&input, false)?;
        self.with_unlocked(|unlocked| {
            let name = input.name.trim().to_owned();
            if unlocked
                .payload
                .entries
                .iter()
                .any(|entry| entry.name == name)
            {
                return Err(format!("An entry named {name:?} already exists."));
            }
            let now = now_ms();
            let entry = Entry {
                id: format!("ent_{:016x}", rand::random::<u64>()),
                name,
                kind: input.kind,
                value: Zeroizing::new(input.value.unwrap_or_default()),
                notes: input.notes.trim().to_owned(),
                tags: input
                    .tags
                    .iter()
                    .map(|tag| tag.trim().to_owned())
                    .filter(|tag| !tag.is_empty())
                    .collect(),
                scope: input.scope.clone(),
                created_ms: now,
                updated_ms: now,
                last_used_ms: None,
            };
            let view = entry.view();
            unlocked.payload.entries.push(entry);
            unlocked.payload.updated_ms = now;
            self.persist_notice(unlocked);
            Ok(view)
        })
    }

    pub fn update_entry(&self, id: &str, input: EntryInput) -> Result<EntryView, String> {
        Self::validate_entry(&input, true)?;
        self.with_unlocked(|unlocked| {
            let name = input.name.trim().to_owned();
            if unlocked
                .payload
                .entries
                .iter()
                .any(|other| other.id != id && other.name == name)
            {
                return Err(format!("An entry named {name:?} already exists."));
            }
            let now = now_ms();
            let entry = unlocked
                .payload
                .entries
                .iter_mut()
                .find(|entry| entry.id == id)
                .ok_or_else(|| format!("No vault entry with id {id:?}."))?;
            entry.name = name;
            entry.kind = input.kind;
            if let Some(value) = input.value.filter(|value| !value.is_empty()) {
                entry.value = Zeroizing::new(value);
            }
            entry.notes = input.notes.trim().to_owned();
            entry.tags = input
                .tags
                .iter()
                .map(|tag| tag.trim().to_owned())
                .filter(|tag| !tag.is_empty())
                .collect();
            entry.scope = input.scope.clone();
            entry.updated_ms = now;
            let view = entry.view();
            unlocked.payload.updated_ms = now;
            self.persist_notice(unlocked);
            Ok(view)
        })
    }

    pub fn delete_entry(&self, id: &str) -> Result<(), String> {
        self.with_unlocked(|unlocked| {
            let before = unlocked.payload.entries.len();
            unlocked.payload.entries.retain(|entry| entry.id != id);
            if unlocked.payload.entries.len() == before {
                return Err(format!("No vault entry with id {id:?}."));
            }
            // Handles bound to the deleted entry lose their value source.
            unlocked
                .handles
                .retain(|_, handle| handle.entry_id.as_deref() != Some(id));
            unlocked.payload.updated_ms = now_ms();
            self.persist_notice(unlocked);
            Ok(())
        })
    }

    /// Reads a secret value for internal app integrations (incoming webhooks)
    /// without marking it used or rewriting the vault file.
    pub fn peek(&self, id: &str) -> Result<Zeroizing<String>, String> {
        self.with_unlocked(|unlocked| {
            unlocked
                .payload
                .entries
                .iter()
                .find(|entry| entry.id == id)
                .map(|entry| entry.value.clone())
                .ok_or_else(|| format!("No vault entry with id {id:?}."))
        })
    }

    /// Reveals a value to the user (UI only). Marks the entry as used.
    pub fn reveal(&self, id: &str) -> Result<Zeroizing<String>, String> {
        self.with_unlocked(|unlocked| {
            let now = now_ms();
            let entry = unlocked
                .payload
                .entries
                .iter_mut()
                .find(|entry| entry.id == id)
                .ok_or_else(|| format!("No vault entry with id {id:?}."))?;
            entry.last_used_ms = Some(now);
            let value = entry.value.clone();
            self.persist_notice(unlocked);
            Ok(value)
        })
    }

    /// Generates a password with at least one character from each selected
    /// class.
    pub fn generate_password(&self, options: &GeneratorOptions) -> Result<String, String> {
        use rand::Rng;
        let length = options.length.clamp(8, 128);
        let ambiguous = "il1Lo0O`~";
        let mut classes: Vec<Vec<char>> = Vec::new();
        let push = |chars: &str, on: bool, classes: &mut Vec<Vec<char>>| {
            if on {
                let filtered: Vec<char> = chars
                    .chars()
                    .filter(|c| !options.avoid_ambiguous || !ambiguous.contains(*c))
                    .collect();
                if !filtered.is_empty() {
                    classes.push(filtered);
                }
            }
        };
        push("ABCDEFGHJKLMNPQRSTUVWXYZ", options.upper, &mut classes);
        push("abcdefghjkmnpqrstuvwxyz", options.lower, &mut classes);
        push("23456789", options.digits, &mut classes);
        push("!#$%&*+-=?@^", options.symbols, &mut classes);
        if classes.is_empty() {
            return Err("Select at least one character class.".into());
        }
        let mut rng = rand::rng();
        let mut password: Vec<char> = classes
            .iter()
            .map(|class| class[rng.random_range(0..class.len())])
            .collect();
        let all: Vec<char> = classes.iter().flatten().copied().collect();
        while password.len() < length {
            password.push(all[rng.random_range(0..all.len())]);
        }
        // Shuffle so the guaranteed class characters are not always first.
        for index in (1..password.len()).rev() {
            let other = rng.random_range(0..=index);
            password.swap(index, other);
        }
        Ok(password.into_iter().collect())
    }

    /// Exports every entry to an encrypted file. With `passphrase`, the export
    /// is portable (PBKDF2 + AES-256-GCM); without it, the export key is
    /// wrapped with DPAPI or the keyring for this user.
    pub fn export_to(&self, path: &Path, passphrase: Option<&str>) -> Result<ExportReport, String> {
        self.with_unlocked(|unlocked| {
            let mode = if passphrase.is_some() {
                KeyMode::Passphrase
            } else {
                KeyMode::SYSTEM
            };
            let export_master = MasterKey::generate();
            let mut header = Header {
                format: types::EXPORT_FORMAT.into(),
                version: types::VERSION,
                key_mode: mode,
                kdf: None,
                wrapped_key: types::WrappedKeySerde {
                    nonce: String::new(),
                    data: String::new(),
                },
            };
            let wrapped = match mode {
                KeyMode::Dpapi => crypto::wrap_with_dpapi(&export_master)?,
                KeyMode::Keyring => {
                    crypto::wrap_with_keyring(&export_master, &types::wrap_aad(&header)?)?
                }
                KeyMode::Passphrase => {
                    let salt = crypto::random_salt();
                    header.kdf = Some(types::KdfParams {
                        salt: base64::engine::general_purpose::STANDARD.encode(salt),
                        iterations: crypto::KDF_ROUNDS,
                    });
                    let aad = types::wrap_aad(&header)?;
                    crypto::wrap_with_passphrase(
                        &export_master,
                        passphrase.unwrap_or_default(),
                        &salt,
                        crypto::KDF_ROUNDS,
                        &aad,
                    )?
                }
            };
            header.wrapped_key = types::WrappedKeySerde::from_wrapped(&wrapped);
            let envelope = types::seal_payload(&header, &export_master, &unlocked.payload)?;
            file::save_export(path, &envelope)?;
            Ok(ExportReport {
                path: path.to_string_lossy().into_owned(),
                entries: unlocked.payload.entries.len(),
                key_mode: mode,
            })
        })
    }

    /// Imports entries from an encrypted export, skipping ids that already
    /// exist. Requires the export passphrase when the export has one.
    pub fn import_from(
        &self,
        path: &Path,
        passphrase: Option<&str>,
    ) -> Result<ImportReport, String> {
        let envelope = file::load_export(path)?;
        if envelope.header.format != types::EXPORT_FORMAT && envelope.header.format != types::FORMAT
        {
            return Err(format!(
                "{} is not a Native Code vault export.",
                path.display()
            ));
        }
        let master = types::unwrap_master(&envelope, passphrase)?;
        let payload = types::open_payload(&envelope, &master)?;
        self.with_unlocked(|unlocked| {
            let mut added = 0;
            let mut skipped = 0;
            for entry in payload.entries {
                if unlocked
                    .payload
                    .entries
                    .iter()
                    .any(|existing| existing.id == entry.id)
                {
                    skipped += 1;
                    continue;
                }
                unlocked.payload.entries.push(entry);
                added += 1;
            }
            unlocked.payload.updated_ms = now_ms();
            self.persist_notice(unlocked);
            Ok(ImportReport {
                added,
                skipped,
                total: added + skipped,
            })
        })
    }

    /// The pending requests the native form should show.
    pub fn pending_requests(&self) -> Vec<PendingRequestView> {
        self.expire_pending();
        self.pending
            .lock()
            .map(|pending| pending.iter().map(|request| request.view.clone()).collect())
            .unwrap_or_default()
    }

    fn expire_pending(&self) {
        let now = Instant::now();
        let expired: Vec<String> = self
            .pending
            .lock()
            .map(|pending| {
                pending
                    .iter()
                    .filter(|request| request.wait_deadline <= now)
                    .map(|request| request.view.id.clone())
                    .collect()
            })
            .unwrap_or_default();
        for id in expired {
            self.fail_pending(&id, "The secret request expired before it was answered.");
        }
    }

    fn fail_pending(&self, id: &str, message: &str) {
        if let Ok(mut pending) = self.pending.lock() {
            pending.retain(|request| request.view.id != id);
        }
        crate::interact::pending_changed();
        if let Ok(mut responders) = self.responders.lock() {
            if let Some(sender) = responders.remove(id) {
                let _ = sender.send(RequestReply::Failed(message.to_owned()));
            }
        }
    }

    fn fail_all_pending(&self, message: &str) {
        let ids: Vec<String> = self
            .pending
            .lock()
            .map(|pending| {
                pending
                    .iter()
                    .map(|request| request.view.id.clone())
                    .collect()
            })
            .unwrap_or_default();
        for id in ids {
            self.fail_pending(&id, message);
        }
    }

    /// Creates a pending secret request and blocks the calling (bridge worker)
    /// thread until the user answers in the native form, the wait elapses, or
    /// the vault locks. Returns the handle outcome, never the value.
    pub fn request_secret(
        &self,
        session: i64,
        input: SecretRequestInput,
        wait: Duration,
    ) -> Result<RequestOutcome, String> {
        // Fail fast when locked: the form cannot collect a secret for a locked
        // vault, and the agent gets an actionable error instead of hanging.
        self.with_unlocked(|_| Ok(()))?;
        let name = input.name.trim();
        if name.is_empty() || name.len() > 120 {
            return Err(
                "Provide a name between 1 and 120 characters for the secret request.".into(),
            );
        }
        if input.reason.trim().is_empty() {
            return Err("Explain why the secret is needed (reason) so the user can decide.".into());
        }
        if input.description.len() > 2000 || input.reason.len() > 2000 {
            return Err("Description and reason are limited to 2000 characters.".into());
        }
        let id = format!("req_{:016x}", rand::random::<u64>());
        let (sender, receiver) = mpsc::channel();
        let view = PendingRequestView {
            id: id.clone(),
            session,
            name: name.to_owned(),
            kind: input.kind,
            description: input.description.trim().to_owned(),
            reason: input.reason.trim().to_owned(),
            scope: input.scope.clone(),
            created_ms: now_ms(),
            suggested_ttl_seconds: input.ttl_seconds.clamp(MIN_TTL_SECONDS, MAX_TTL_SECONDS),
            suggested_env_name: input.env_name.clone(),
            machine: input.machine.clone(),
        };
        {
            let mut pending = self
                .pending
                .lock()
                .map_err(|_| "Vault state is unavailable")?;
            pending.push(PendingRequest {
                view,
                wait_deadline: Instant::now() + wait,
            });
        }
        crate::interact::pending_changed();
        {
            let mut responders = self
                .responders
                .lock()
                .map_err(|_| "Vault state is unavailable")?;
            responders.insert(id.clone(), sender);
        }
        let reply = receiver.recv_timeout(wait);
        // Always clean up the pending entry and responder.
        if let Ok(mut pending) = self.pending.lock() {
            pending.retain(|request| request.view.id != id);
        }
        if let Ok(mut responders) = self.responders.lock() {
            responders.remove(&id);
        }
        crate::interact::pending_changed();
        match reply {
            Ok(RequestReply::Decision(RequestDecision::Deny)) => {
                Err("The user denied the secret request in Native Code.".into())
            }
            Ok(RequestReply::Failed(message)) => Err(message),
            Err(mpsc::RecvTimeoutError::Timeout) => Err("The secret request timed out waiting for the user. Ask the user to approve it in Native Code and retry.".into()),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err("The secret request was cancelled.".into())
            }
            Ok(RequestReply::Decision(RequestDecision::Approve {
                value,
                save,
                ttl_seconds,
                env_name,
            })) => self.grant_handle(session, &id, name, input.kind, value, save, ttl_seconds, env_name),
            Ok(RequestReply::Decision(RequestDecision::ApproveExisting {
                entry_id,
                ttl_seconds,
                env_name,
            })) => self.grant_existing_handle(session, &entry_id, ttl_seconds, env_name),
        }
    }

    /// Grants a handle backed by an existing entry, selected by the user in
    /// the native request card. No secret value is returned or duplicated.
    fn grant_existing_handle(
        &self,
        session: i64,
        entry_id: &str,
        ttl_seconds: u64,
        env_name: String,
    ) -> Result<RequestOutcome, String> {
        let ttl = ttl_seconds.clamp(MIN_TTL_SECONDS, MAX_TTL_SECONDS);
        let env_name = sanitize_env_name(&env_name).ok_or_else(|| {
            "Provide a valid environment variable name (letters, digits and underscore).".to_owned()
        })?;
        self.with_unlocked(|unlocked| {
            let entry = unlocked
                .payload
                .entries
                .iter()
                .find(|entry| entry.id == entry_id)
                .ok_or_else(|| "The selected vault entry no longer exists.".to_owned())?;
            let name = entry.name.clone();
            let kind = entry.kind;
            let handle_id = format!("vh_{:032x}", rand::random::<u128>());
            let expires_ms = now_ms() + (ttl * 1000) as i64;
            unlocked.handles.insert(
                handle_id.clone(),
                Handle {
                    session,
                    entry_id: Some(entry_id.to_owned()),
                    ephemeral: None,
                    env_name: env_name.clone(),
                    expires_ms,
                },
            );
            Ok(RequestOutcome {
                status: "approved",
                handle: handle_id,
                expires_ms,
                entry_id: Some(entry_id.to_owned()),
                name,
                kind,
                env_name,
                saved: true,
            })
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn grant_handle(
        &self,
        session: i64,
        request_id: &str,
        name: &str,
        kind: EntryKind,
        value: String,
        save: bool,
        ttl_seconds: u64,
        env_name: String,
    ) -> Result<RequestOutcome, String> {
        let value = Zeroizing::new(value);
        if value.trim().is_empty() {
            return Err("The approved secret is empty.".into());
        }
        let ttl = ttl_seconds.clamp(MIN_TTL_SECONDS, MAX_TTL_SECONDS);
        let env_name = sanitize_env_name(&env_name).ok_or_else(|| {
            "Provide a valid environment variable name (letters, digits and underscore).".to_owned()
        })?;
        self.with_unlocked(|unlocked| {
            let now = now_ms();
            let entry_id = if save {
                let entry_name = unique_entry_name(unlocked, name);
                let entry = Entry {
                    id: format!("ent_{:016x}", rand::random::<u64>()),
                    name: entry_name,
                    kind,
                    value: value.clone(),
                    notes: format!("Saved from an agent secret request ({request_id})."),
                    tags: vec!["agent-request".into()],
                    scope: Scope::Global,
                    created_ms: now,
                    updated_ms: now,
                    last_used_ms: None,
                };
                let id = entry.id.clone();
                unlocked.payload.entries.push(entry);
                unlocked.payload.updated_ms = now;
                Some(id)
            } else {
                None
            };
            let handle_id = format!("vh_{:032x}", rand::random::<u128>());
            let expires_ms = now + (ttl * 1000) as i64;
            let handle = Handle {
                session,
                entry_id: entry_id.clone(),
                ephemeral: if entry_id.is_none() {
                    Some(value.clone())
                } else {
                    None
                },
                env_name: env_name.clone(),
                expires_ms,
            };
            unlocked.handles.insert(handle_id.clone(), handle);
            if save {
                self.persist_notice(unlocked);
            }
            Ok(RequestOutcome {
                status: "approved",
                handle: handle_id,
                expires_ms,
                entry_id,
                name: name.to_owned(),
                kind,
                env_name,
                saved: save,
            })
        })
    }

    /// The user's answer from the native form.
    pub fn resolve_request(&self, id: &str, decision: RequestDecision) -> Result<(), String> {
        let exists = self
            .pending
            .lock()
            .map(|pending| pending.iter().any(|request| request.view.id == id))
            .unwrap_or(false);
        if !exists {
            return Err(
                "This secret request is no longer pending (it may have expired or been answered)."
                    .into(),
            );
        }
        let sender = self
            .responders
            .lock()
            .map_err(|_| "Vault state is unavailable")?
            .remove(id)
            .ok_or_else(|| "This secret request is no longer pending.".to_owned())?;
        if let Ok(mut pending) = self.pending.lock() {
            pending.retain(|request| request.view.id != id);
        }
        crate::interact::pending_changed();
        sender
            .send(RequestReply::Decision(decision))
            .map_err(|_| "The requesting agent is no longer waiting.".to_owned())
    }

    /// Runs a command with the handle's secret injected as an environment
    /// variable or a temporary file. The value never appears in the result:
    /// captured output is redacted before it is returned.
    pub fn exec_with_handle(&self, session: i64, input: ExecInput) -> Result<ExecOutcome, String> {
        input.check()?;
        let secret = self.release(session, &input.handle, input.env_name.as_deref())?;
        let cwd = input
            .cwd
            .as_deref()
            .map(PathBuf::from)
            .or_else(|| self.default_cwd.read().ok().and_then(|cwd| cwd.clone()))
            .unwrap_or_else(|| self.root.clone());
        run_with_secret(&input, &cwd, &secret)
    }

    /// The value behind a handle the user approved for this session, for the
    /// code that runs its command. Never hand it to an agent.
    pub fn release(
        &self,
        session: i64,
        handle: &str,
        env_name: Option<&str>,
    ) -> Result<ReleasedSecret, String> {
        self.with_unlocked(|unlocked| {
            let now = now_ms();
            let handle = unlocked
                .handles
                .get(handle.trim())
                .ok_or_else(|| {
                    "Unknown or revoked vault handle. Ask the user to approve the secret again with vault_request.".to_owned()
                })?;
            if handle.session != session {
                return Err("This vault handle belongs to a different session.".into());
            }
            if now >= handle.expires_ms {
                return Err("This vault handle has expired. Ask the user to approve the secret again with vault_request.".into());
            }
            let value = match (&handle.entry_id, &handle.ephemeral) {
                (Some(entry_id), _) => unlocked
                    .payload
                    .entries
                    .iter_mut()
                    .find(|entry| &entry.id == entry_id)
                    .map(|entry| {
                        entry.last_used_ms = Some(now);
                        entry.value.clone()
                    })
                    .ok_or_else(|| "The vault entry behind this handle was deleted.".to_owned())?,
                (None, Some(ephemeral)) => ephemeral.clone(),
                (None, None) => {
                    return Err("This vault handle has no secret behind it.".into());
                }
            };
            let env_name = env_name
                .and_then(sanitize_env_name)
                .unwrap_or_else(|| handle.env_name.clone());
            Ok(ReleasedSecret { value, env_name })
        })
    }

    /// Revokes a handle, zeroizing any ephemeral value it held.
    pub fn forget_handle(&self, session: i64, handle_id: &str) -> Result<bool, String> {
        self.with_unlocked(|unlocked| {
            let removed = unlocked.handles.remove(handle_id.trim());
            match removed {
                Some(handle) if handle.session == session => Ok(true),
                Some(handle) => {
                    // Put it back: another session's handle is not ours to revoke.
                    unlocked.handles.insert(handle_id.trim().to_owned(), handle);
                    Err("This vault handle belongs to a different session.".into())
                }
                None => Ok(false),
            }
        })
    }

    /// Ends a session's use of the vault: its handles and unanswered requests.
    pub fn end_session(&self, session: i64) {
        self.revoke_session_handles(session);
        for request in self.pending_requests() {
            if request.session == session {
                self.fail_pending(
                    &request.id,
                    "The turn ended before the user answered this secret request.",
                );
            }
        }
    }

    /// Revokes every handle granted to a session (turn end).
    pub fn revoke_session_handles(&self, session: i64) {
        if let Ok(mut state) = self.state.lock() {
            if let State::Unlocked(unlocked) = &mut *state {
                unlocked
                    .handles
                    .retain(|_, handle| handle.session != session);
            }
        }
    }

    #[cfg(test)]
    pub fn force_idle_for_test(&self, idle: Duration) {
        if let Ok(mut state) = self.state.lock() {
            if let State::Unlocked(unlocked) = &mut *state {
                unlocked.last_activity = Instant::now() - idle;
            }
        }
    }

    #[cfg(test)]
    pub fn force_expire_handles_for_test(&self) {
        if let Ok(mut state) = self.state.lock() {
            if let State::Unlocked(unlocked) = &mut *state {
                for handle in unlocked.handles.values_mut() {
                    handle.expires_ms = 0;
                }
            }
        }
    }
}

fn unique_entry_name(unlocked: &Unlocked, name: &str) -> String {
    if !unlocked
        .payload
        .entries
        .iter()
        .any(|entry| entry.name == name)
    {
        return name.to_owned();
    }
    for index in 2..100 {
        let candidate = format!("{name} ({index})");
        if !unlocked
            .payload
            .entries
            .iter()
            .any(|entry| entry.name == candidate)
        {
            return candidate;
        }
    }
    format!("{name} ({})", now_ms())
}

fn sanitize_env_name(name: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty() || name.len() > 64 {
        return None;
    }
    let mut chars = name.chars();
    let first = chars.next()?;
    if !(first.is_ascii_alphabetic() || first == '_') {
        return None;
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    Some(name.to_owned())
}

/// Replaces every occurrence of the secret with a redaction marker.
pub fn redact_secret(text: &str, secret: &str) -> String {
    let secret = secret.trim();
    if secret.is_empty() {
        return text.to_owned();
    }
    text.replace(secret, "[redacted]")
}

/// Runs a command with a released secret in its environment or in a temporary
/// file, and takes the value out of everything it prints.
pub fn run_with_secret(
    input: &ExecInput,
    cwd: &Path,
    secret: &ReleasedSecret,
) -> Result<ExecOutcome, String> {
    input.check()?;
    let timeout = Duration::from_secs(
        input
            .timeout_seconds
            .unwrap_or(DEFAULT_EXEC_TIMEOUT_SECONDS)
            .clamp(1, MAX_EXEC_TIMEOUT_SECONDS),
    );
    if !cwd.is_dir() {
        return Err(format!(
            "The working directory {} does not exist.",
            cwd.display()
        ));
    }
    // `envs` holds zeroizing copies; the temporary file deletes itself on
    // drop at the end of this function.
    let (envs, _temp): (
        Vec<(String, Zeroizing<String>)>,
        Option<tempfile::NamedTempFile>,
    ) = match input.mode {
        ExecMode::Env => (vec![(secret.env_name.clone(), secret.value.clone())], None),
        ExecMode::File => {
            let mut temp = tempfile::NamedTempFile::new()
                .map_err(|error| format!("Cannot create a temporary secret file: {error}"))?;
            {
                use std::io::Write;
                temp.write_all(secret.value.as_bytes())
                    .map_err(|error| format!("Cannot write the temporary secret file: {error}"))?;
                temp.flush()
                    .map_err(|error| format!("Cannot write the temporary secret file: {error}"))?;
            }
            let path = temp.path().to_string_lossy().into_owned();
            let name = if input.env_name.is_some() {
                secret.env_name.clone()
            } else {
                "VAULT_SECRET_FILE".to_owned()
            };
            (vec![(name, Zeroizing::new(path))], Some(temp))
        }
    };
    let raw = run_command(input.command.trim(), cwd, &envs, timeout)?;
    Ok(ExecOutcome {
        exit_code: raw.exit_code,
        stdout: redact_secret(&raw.stdout, &secret.value),
        stderr: redact_secret(&raw.stderr, &secret.value),
        timed_out: raw.timed_out,
        truncated: raw.truncated,
        mode: input.mode,
        env_name: envs
            .first()
            .map(|(name, _)| name.clone())
            .unwrap_or_else(|| secret.env_name.clone()),
    })
}

struct RawOutput {
    exit_code: Option<i32>,
    stdout: String,
    stderr: String,
    timed_out: bool,
    truncated: bool,
}

/// Runs a command through the platform shell with the given environment,
/// capturing bounded stdout/stderr. The child is isolated like any other app
/// child process and killed on timeout.
fn run_command(
    command: &str,
    cwd: &Path,
    envs: &[(String, Zeroizing<String>)],
    timeout: Duration,
) -> Result<RawOutput, String> {
    let mut process = if cfg!(windows) {
        let mut process = std::process::Command::new("cmd");
        process.args(["/C", command]);
        process
    } else {
        let mut process = std::process::Command::new("sh");
        process.args(["-c", command]);
        process
    };
    process
        .current_dir(cwd)
        .envs(
            envs.iter()
                .map(|(key, value)| (key.as_str(), value.as_str())),
        )
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    crate::process::isolate(&mut process);
    let mut child = process
        .spawn()
        .map_err(|error| format!("Cannot run the command: {error}"))?;
    let _registration = crate::process::register(child.id());
    let read = |mut pipe: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut result = Vec::new();
            let mut chunk = [0u8; 4096];
            let mut truncated = false;
            while let Ok(count) = pipe.read(&mut chunk) {
                if count == 0 {
                    break;
                }
                if result.len() + count > MAX_STREAM {
                    let keep = MAX_STREAM.saturating_sub(result.len());
                    result.extend_from_slice(&chunk[..keep]);
                    truncated = true;
                    break;
                }
                result.extend_from_slice(&chunk[..count]);
            }
            (String::from_utf8_lossy(&result).into_owned(), truncated)
        })
    };
    let stdout = read(Box::new(
        child.stdout.take().ok_or("Cannot capture stdout")?,
    ));
    let stderr = read(Box::new(
        child.stderr.take().ok_or("Cannot capture stderr")?,
    ));
    let deadline = Instant::now() + timeout;
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Err(_) => break None,
            Ok(None) if Instant::now() >= deadline => {
                timed_out = true;
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
        }
    };
    if timed_out || status.is_none() {
        crate::process::terminate(&mut child);
    }
    let (stdout, out_truncated) = stdout.join().unwrap_or_default();
    let (stderr, err_truncated) = stderr.join().unwrap_or_default();
    Ok(RawOutput {
        exit_code: status.and_then(|status| status.code()),
        stdout,
        stderr,
        timed_out,
        truncated: out_truncated || err_truncated,
    })
}

fn load_settings(root: &Path) -> ServiceSettings {
    // Older builds persisted an auto-lock TTL here. The normal vault no longer
    // auto-locks, so the legacy value is intentionally ignored.
    let _ = root;
    ServiceSettings {
        auto_lock_minutes: 0,
    }
}

#[allow(dead_code)]
fn save_settings(root: &Path, settings: &ServiceSettings) -> Result<(), String> {
    let text = serde_json::to_string_pretty(settings).map_err(|error| error.to_string())?;
    std::fs::write(root.join(SETTINGS_FILE), text)
        .map_err(|error| format!("Cannot save vault settings: {error}"))
}
