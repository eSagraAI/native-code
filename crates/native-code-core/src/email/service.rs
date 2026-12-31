//! The email service facade. Owns the SQLite cache, stores credentials in
//! the encrypted vault (never in the database, never in logs) and exposes
//! every operation the GPUI view and the agent tools need. All methods are
//! blocking: the UI runs them on the background executor.
use super::account::validate_account_input;
use super::imap_client::{self, ImapSession};
use super::live::{EmailEvent, LiveConfig, LiveSync, WakeReason};
use super::mime::{self, ParsedMessage};
use super::sanitize::sanitize_html;
use super::smtp_client::{self, OutgoingAttachment, OutgoingMessage};
use super::store::{EmailStore, NewAttachment, NewMessage, DB_FILE};
use super::sync;
use super::types::*;
use crate::vault::{EntryInput, EntryKind, Scope};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

static GLOBAL: OnceLock<Arc<EmailService>> = OnceLock::new();

/// Returned when a sync for the same account is already in flight.
pub(crate) const SYNC_BUSY_MESSAGE: &str = "A sync is already running for this account";

/// Returned by `fetch_body` when the UID no longer exists on the server (the
/// message was moved, expunged or deleted elsewhere). The stale cache row is
/// removed before returning it.
pub const NO_SUCH_MESSAGE_ERROR: &str =
    "This message is no longer on the server. It was removed from your local cache.";

type CredentialResolver =
    dyn Fn(&EmailAccount) -> Result<(String, Zeroizing<String>), String> + Send + Sync;

/// Installs the process-wide service (first root wins), like the vault.
pub fn init_global(root: PathBuf) -> Result<Arc<EmailService>, String> {
    if let Some(existing) = GLOBAL.get() {
        return Ok(existing.clone());
    }
    let service = Arc::new(EmailService::start(root)?);
    let _ = GLOBAL.set(service.clone());
    Ok(service)
}

pub fn global() -> Option<Arc<EmailService>> {
    GLOBAL.get().cloned()
}

fn now_ms() -> i64 {
    crate::time::now_ms().min(i64::MAX as u64) as i64
}

fn vault() -> Result<Arc<crate::vault::VaultService>, String> {
    crate::vault::global().ok_or_else(|| "The vault is not initialized".to_owned())
}

fn vault_entry_name(address: &str) -> String {
    format!("Email: {address}")
}

/// The max bytes read for one attachment or remote image.
const MAX_DOWNLOAD_BYTES: u64 = 25 * 1024 * 1024;

/// How long a pooled IMAP session may sit idle before it is closed.
const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(300);

/// One cached IMAP session with its last-use instant.
struct PooledSession {
    session: ImapSession,
    last_used: Instant,
}

pub struct EmailService {
    store: Mutex<EmailStore>,
    root: PathBuf,
    syncing: Mutex<HashMap<String, bool>>,
    /// Live IMAP sessions keyed by account id, reused across operations so
    /// fetch_body / set_flags / move / delete skip the TCP+TLS+LOGIN
    /// handshake after the first call.
    pool: Mutex<HashMap<String, PooledSession>>,
    /// Cached `\All` (Gmail All Mail) answers per `<account>\0<path>`, so
    /// archiving does not LIST folders over IMAP on every action.
    all_mail: Mutex<HashMap<String, bool>>,
    credentials: Arc<CredentialResolver>,
    events: tokio::sync::broadcast::Sender<EmailEvent>,
    live: Mutex<Option<Arc<LiveSync>>>,
}

impl EmailService {
    /// Opens (or creates) `<root>/email.db` and the download directories.
    pub fn start(root: PathBuf) -> Result<Self, String> {
        Self::start_with_credentials(root, |account| {
            let secret = vault()?
                .reveal(&account.vault_entry_id)
                .map_err(|error| format!("Vault: {error}"))?;
            Ok((account.username.clone(), secret))
        })
    }

    /// Test seam: same service with a credential resolver that bypasses the
    /// process-wide vault (so background-sync tests run against local mock
    /// servers without touching global state).
    pub(crate) fn start_with_credentials<F>(root: PathBuf, resolve: F) -> Result<Self, String>
    where
        F: Fn(&EmailAccount) -> Result<(String, Zeroizing<String>), String> + Send + Sync + 'static,
    {
        std::fs::create_dir_all(root.join("attachments")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(root.join("image-cache")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(root.join("avatar-cache")).map_err(|e| e.to_string())?;
        let store = EmailStore::open(&root.join(DB_FILE))?;
        let (events, _) = tokio::sync::broadcast::channel(128);
        Ok(Self {
            store: Mutex::new(store),
            root,
            syncing: Mutex::new(HashMap::new()),
            pool: Mutex::new(HashMap::new()),
            all_mail: Mutex::new(HashMap::new()),
            credentials: Arc::new(resolve),
            events,
            live: Mutex::new(None),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn store(&self) -> Result<std::sync::MutexGuard<'_, EmailStore>, String> {
        self.store
            .lock()
            .map_err(|_| "Email store lock poisoned".to_owned())
    }

    // ---- events & live sync ----

    /// A stream of cache and background-status changes. Multiple views (the
    /// Shell badge and the Email view) may subscribe independently.
    pub fn subscribe_events(&self) -> super::live::EmailEvents {
        super::live::EmailEvents::new(self.events.subscribe())
    }

    pub(crate) fn publish(&self, event: EmailEvent) {
        let _ = self.events.send(event);
    }

    /// Unread total across every account, excluding Trash, Spam and Drafts.
    pub fn total_unread(&self) -> Result<i64, String> {
        self.store()?.total_unread()
    }

    /// Starts the background workers (IMAP IDLE with polling fallback) once.
    /// Idempotent; the Shell calls this at startup so mail arrives without
    /// opening the Email view.
    pub fn start_live_sync(self: &Arc<Self>) -> Result<(), String> {
        self.start_live_sync_with(LiveConfig::default())
    }

    pub(crate) fn start_live_sync_with(self: &Arc<Self>, config: LiveConfig) -> Result<(), String> {
        let mut live = self
            .live
            .lock()
            .map_err(|_| "Email live lock poisoned".to_owned())?;
        if live.is_some() {
            return Ok(());
        }
        *live = Some(Arc::new(LiveSync::start(self.clone(), config)));
        Ok(())
    }

    /// Signals every worker to stop. Non-blocking; called from app quit.
    pub fn stop_live_sync(&self) {
        let live = self.live.lock().ok().and_then(|mut slot| slot.take());
        if let Some(live) = live {
            live.shutdown();
        }
    }

    #[cfg(test)]
    pub(crate) fn stop_live_sync_and_wait(&self, timeout: Duration) -> bool {
        let live = self.live.lock().ok().and_then(|mut slot| slot.take());
        match live {
            Some(live) => live.shutdown_and_wait(timeout),
            None => true,
        }
    }

    /// Asks the background workers to check mail now (focus, resume or
    /// account changes). No-op when live sync is not running.
    pub fn wake(&self, reason: WakeReason) {
        let live = self.live.lock().ok().and_then(|slot| slot.clone());
        if let Some(live) = live {
            live.wake(reason);
        }
    }

    /// The background status of one account, if a worker is running.
    pub fn live_status(&self, account_id: &str) -> Option<super::live::LiveStatus> {
        let live = self.live.lock().ok().and_then(|slot| slot.clone())?;
        live.status(account_id)
    }

    fn accounts_changed(&self) {
        self.publish(EmailEvent::Accounts);
        self.wake(WakeReason::Accounts);
    }

    fn publish_mailbox(&self, report: &SyncReport) {
        let (account_unread, total_unread) = match self.store() {
            Ok(store) => (
                store.unread_total_for(&report.account_id).unwrap_or(0),
                store.total_unread().unwrap_or(0),
            ),
            Err(_) => (0, 0),
        };
        self.publish(EmailEvent::Mailbox {
            account_id: report.account_id.clone(),
            new_messages: report.new_messages,
            updated_flags: report.updated_flags,
            account_unread,
            total_unread,
        });
    }

    fn publish_local(&self, account_id: &str) {
        let total_unread = self
            .store()
            .ok()
            .and_then(|store| store.total_unread().ok())
            .unwrap_or(0);
        self.publish(EmailEvent::Local {
            account_id: account_id.to_owned(),
            total_unread,
        });
    }

    // ---- accounts ----

    pub fn list_accounts(&self) -> Result<Vec<AccountStatus>, String> {
        let syncing = self
            .syncing
            .lock()
            .map_err(|_| "Email state lock poisoned".to_owned())?;
        self.store()?.account_statuses(&syncing)
    }

    pub fn get_account(&self, id: &str) -> Result<Option<EmailAccount>, String> {
        self.store()?.get_account(id)
    }

    /// Creates the account and stores the password in the vault. Fails
    /// cleanly when the vault is locked.
    pub fn add_account(&self, input: AccountInput) -> Result<EmailAccount, String> {
        let input = validate_account_input(&input, true)?;
        let secret = input.password.clone().unwrap_or_default();
        let vault = vault()?;
        let entry = vault
            .add_entry(EntryInput {
                name: vault_entry_name(&input.address),
                kind: EntryKind::Password,
                value: Some(secret),
                notes: "Native Code email account credentials".into(),
                tags: vec!["email".into()],
                scope: Scope::Global,
            })
            .map_err(|error| format!("Vault: {error}"))?;
        let now = now_ms();
        let account = EmailAccount {
            id: format!("acc_{:016x}", rand::random::<u64>()),
            name: input.name,
            address: input.address,
            username: input.username,
            imap: input.imap,
            smtp: input.smtp,
            vault_entry_id: entry.id,
            created_ms: now,
            updated_ms: now,
        };
        self.store()?.upsert_account(&account)?;
        self.accounts_changed();
        Ok(account)
    }

    /// Updates account metadata; a non-empty password replaces the vault
    /// secret.
    pub fn update_account(&self, input: AccountInput) -> Result<EmailAccount, String> {
        let id = input
            .id
            .clone()
            .ok_or_else(|| "Provide the account id".to_owned())?;
        let input = validate_account_input(&input, false)?;
        let store = self.store()?;
        let mut account = store
            .get_account(&id)?
            .ok_or_else(|| format!("No email account {id:?}"))?;
        if let Some(password) = input.password.filter(|p| !p.is_empty()) {
            vault()?
                .update_entry(
                    &account.vault_entry_id,
                    EntryInput {
                        name: vault_entry_name(&input.address),
                        kind: EntryKind::Password,
                        value: Some(password),
                        notes: "Native Code email account credentials".into(),
                        tags: vec!["email".into()],
                        scope: Scope::Global,
                    },
                )
                .map_err(|error| format!("Vault: {error}"))?;
        }
        account.name = input.name;
        account.address = input.address;
        account.username = input.username;
        account.imap = input.imap;
        account.smtp = input.smtp;
        account.updated_ms = now_ms();
        if let Ok(mut cache) = self.all_mail.lock() {
            cache.retain(|key, _| !key.starts_with(&format!("{id}\0")));
        }
        store.upsert_account(&account)?;
        drop(store);
        self.accounts_changed();
        Ok(account)
    }

    /// Removes the account, its local data and its vault entry.
    pub fn remove_account(&self, id: &str) -> Result<(), String> {
        let store = self.store()?;
        let account = store
            .get_account(id)?
            .ok_or_else(|| format!("No email account {id:?}"))?;
        store.delete_account(id)?;
        drop(store);
        if let Ok(mut cache) = self.all_mail.lock() {
            cache.retain(|key, _| !key.starts_with(&format!("{id}\0")));
        }
        self.publish_local(id);
        // The vault entry goes last: local data is already gone.
        if let Ok(vault) = vault() {
            let _ = vault.delete_entry(&account.vault_entry_id);
        }
        let _ = std::fs::remove_dir_all(self.root.join("attachments").join(id));
        self.accounts_changed();
        Ok(())
    }

    /// Tests the stored credentials of an account (IMAP login + SMTP).
    pub fn test_account(&self, id: &str) -> Result<TestReport, String> {
        let account = self
            .store()?
            .get_account(id)?
            .ok_or_else(|| format!("No email account {id:?}"))?;
        let (username, password) = self.credentials_for(&account)?;
        Ok(run_connection_test(&account, &username, &password))
    }

    /// Tests a not-yet-saved form input (used by the account form).
    pub fn test_connection_input(&self, input: &AccountInput) -> Result<TestReport, String> {
        let input = validate_account_input(input, false)?;
        let secret = input.password.clone().unwrap_or_default();
        let account = EmailAccount {
            id: String::new(),
            name: input.name,
            address: input.address,
            username: input.username.clone(),
            imap: input.imap,
            smtp: input.smtp,
            vault_entry_id: String::new(),
            created_ms: 0,
            updated_ms: 0,
        };
        Ok(run_connection_test(
            &account,
            &input.username,
            &Zeroizing::new(secret),
        ))
    }

    pub(crate) fn credentials_for(
        &self,
        account: &EmailAccount,
    ) -> Result<(String, Zeroizing<String>), String> {
        (self.credentials)(account)
    }

    /// Runs `f` against a pooled IMAP session for `account`. The first call
    /// pays the TCP+TLS+LOGIN handshake; subsequent calls reuse the live
    /// session (verified with NOOP). Sessions idle past `POOL_IDLE_TIMEOUT`
    /// are reaped, and a failed operation drops the session rather than
    /// risking a half-finished command state.
    fn with_session<T>(
        &self,
        account: &EmailAccount,
        f: impl FnOnce(&mut ImapSession) -> Result<T, String>,
    ) -> Result<T, String> {
        let (username, password) = self.credentials_for(account)?;
        let pooled = {
            let mut pool = self
                .pool
                .lock()
                .map_err(|_| "Email pool lock poisoned".to_owned())?;
            pool.retain(|_, p| p.last_used.elapsed() < POOL_IDLE_TIMEOUT);
            pool.remove(&account.id)
        };
        let mut session = match pooled {
            Some(p) => {
                let mut session = p.session;
                if session.noop().is_ok() {
                    session
                } else {
                    imap_client::login(&account.imap, &username, &password)?
                }
            }
            None => imap_client::login(&account.imap, &username, &password)?,
        };
        let result = f(&mut session);
        if result.is_ok() {
            if let Ok(mut pool) = self.pool.lock() {
                pool.insert(
                    account.id.clone(),
                    PooledSession {
                        session,
                        last_used: Instant::now(),
                    },
                );
            }
        }
        result
    }

    // ---- queries ----

    pub fn folders(&self, account_id: &str) -> Result<Vec<FolderView>, String> {
        self.store()?.list_folders(account_id)
    }

    pub fn messages(&self, query: &MessageQuery) -> Result<Vec<MessageSummary>, String> {
        self.store()?.list_messages(query)
    }

    pub fn count_messages(&self, query: &MessageQuery) -> Result<i64, String> {
        self.store()?.count_messages(query)
    }

    pub fn message(&self, id: i64) -> Result<Option<MessageDetail>, String> {
        self.store()?.get_detail(id)
    }

    // ---- sync ----

    /// Runs a full account sync. Blocking; the UI spawns it.
    pub fn sync_account(&self, id: &str) -> Result<SyncReport, String> {
        self.begin_sync(id)?;
        let result = self.sync_account_inner(id);
        self.end_sync(id);
        let report = result?;
        if report.error.is_none() || report.new_messages > 0 || report.updated_flags > 0 {
            self.publish_mailbox(&report);
        }
        Ok(report)
    }

    pub(crate) fn begin_sync(&self, id: &str) -> Result<(), String> {
        let mut syncing = self
            .syncing
            .lock()
            .map_err(|_| "Email state lock poisoned".to_owned())?;
        if syncing.get(id).copied().unwrap_or(false) {
            return Err(SYNC_BUSY_MESSAGE.to_owned());
        }
        syncing.insert(id.to_owned(), true);
        Ok(())
    }

    pub(crate) fn end_sync(&self, id: &str) {
        if let Ok(mut syncing) = self.syncing.lock() {
            syncing.insert(id.to_owned(), false);
        }
    }

    fn sync_account_inner(&self, id: &str) -> Result<SyncReport, String> {
        let account = self
            .store()?
            .get_account(id)?
            .ok_or_else(|| format!("No email account {id:?}"))?;
        let (username, password) = self.credentials_for(&account)?;
        let store = self.store()?;
        Ok(sync::sync_account(&store, &account, &username, &password))
    }

    /// Syncs using an already-authenticated session (the live worker's IDLE
    /// connection) and shares the per-account `syncing` flag with manual
    /// syncs so two syncs never overlap for one account.
    pub(crate) fn sync_account_session(
        &self,
        account: &EmailAccount,
        session: &mut ImapSession,
    ) -> Result<SyncReport, String> {
        self.begin_sync(&account.id)?;
        let result = self
            .store()
            .map(|store| sync::sync_with_session(&store, account, session));
        self.end_sync(&account.id);
        let report = result?;
        if report.error.is_none() || report.new_messages > 0 || report.updated_flags > 0 {
            self.publish_mailbox(&report);
        }
        Ok(report)
    }

    // ---- body fetch ----

    /// Downloads and stores the full body of a message (headers were already
    /// synced). Sanitizes the HTML and builds the render model. Local-only
    /// rows (offline drafts) already carry their body. Uses the connection
    /// pool so repeat fetches skip the IMAP handshake.
    pub fn fetch_body(&self, message_id: i64) -> Result<MessageDetail, String> {
        let (account, folder_path, folder_id, uid, pending) = {
            let store = self.store()?;
            let summary = store
                .get_summary(message_id)?
                .ok_or_else(|| format!("No message {message_id}"))?;
            let folder = store
                .get_folder(summary.folder_id)?
                .ok_or_else(|| "Message folder is gone".to_owned())?;
            let account = store
                .get_account(&summary.account_id)?
                .ok_or_else(|| "Message account is gone".to_owned())?;
            (
                account,
                folder.path,
                summary.folder_id,
                summary.uid,
                EmailStore::is_pending_uid(summary.uid),
            )
        };
        if pending {
            return self
                .message(message_id)?
                .ok_or_else(|| format!("No message {message_id}"));
        }
        let raw = self.with_session(&account, |session| {
            session.select(&folder_path)?;
            session.fetch_full(uid)
        })?;
        let Some(raw) = raw else {
            // The message was moved, expunged or deleted elsewhere after the
            // header sync cached this row. Drop the stale row so the list
            // stays trustworthy and return a clear error for the reading pane.
            let store = self.store()?;
            let _ = store.delete_message(message_id);
            let _ = store.refresh_folder_counters(folder_id);
            drop(store);
            self.publish_local(&account.id);
            return Err(NO_SUCH_MESSAGE_ERROR.to_owned());
        };
        let parsed = mime::parse_message(&raw)?;
        self.store_parsed_body(message_id, &parsed)?;
        self.message(message_id)?
            .ok_or_else(|| format!("No message {message_id}"))
    }

    /// Parses a raw message into the stored body columns: plain text,
    /// sanitized HTML, render model and attachment metadata.
    fn store_parsed_body(&self, message_id: i64, parsed: &ParsedMessage) -> Result<(), String> {
        let store = self.store()?;
        let sanitized = parsed.html.as_deref().map(sanitize_html);
        let body_text = parsed
            .text
            .clone()
            .filter(|text| !text.trim().is_empty())
            .or_else(|| sanitized.as_ref().map(|s| s.text.clone()));
        let body_html = sanitized.as_ref().map(|s| s.html.clone());
        let body_doc = sanitized.as_ref().map(|s| s.doc.clone());
        let has_remote_images = sanitized
            .as_ref()
            .is_some_and(|s| !s.remote_images.is_empty());
        store.set_body(
            message_id,
            body_text.as_deref(),
            body_html.as_deref(),
            body_doc.as_ref(),
            has_remote_images,
        )?;
        let attachments: Vec<NewAttachment> = parsed
            .attachments
            .iter()
            .enumerate()
            .map(|(index, attachment)| NewAttachment {
                part_index: index,
                filename: attachment.filename.clone(),
                content_type: attachment.content_type.clone(),
                size: attachment.data.len() as i64,
                cid: attachment.cid.clone(),
            })
            .collect();
        store.replace_attachments(message_id, &attachments)?;
        store.set_has_attachments(message_id, parsed.has_attachments())?;
        let preview = parsed.preview();
        if !preview.is_empty() {
            let _ = store.set_preview(message_id, &preview);
        }
        Ok(())
    }

    // ---- message actions ----

    /// Sets seen/flagged locally and on the server.
    pub fn set_flags(
        &self,
        message_id: i64,
        seen: Option<bool>,
        flagged: Option<bool>,
    ) -> Result<(), String> {
        let (account, folder_path, uid, mut flags) = {
            let store = self.store()?;
            let summary = store
                .get_summary(message_id)?
                .ok_or_else(|| format!("No message {message_id}"))?;
            let folder = store
                .get_folder(summary.folder_id)?
                .ok_or_else(|| "Message folder is gone".to_owned())?;
            let account = store
                .get_account(&summary.account_id)?
                .ok_or_else(|| "Message account is gone".to_owned())?;
            (account, folder.path, summary.uid, summary.flags)
        };
        if let Some(seen) = seen {
            flags = if seen {
                flags | FLAG_SEEN
            } else {
                flags & !FLAG_SEEN
            };
        }
        if let Some(flagged) = flagged {
            flags = if flagged {
                flags | FLAG_FLAGGED
            } else {
                flags & !FLAG_FLAGGED
            };
        }
        self.store()?.update_flags(message_id, flags)?;
        let folder_id = self.store()?.get_summary(message_id)?.map(|s| s.folder_id);
        if let Some(folder_id) = folder_id {
            let _ = self.store()?.refresh_folder_counters(folder_id);
        }
        // Publish the local state before the best-effort server update so the
        // navigation badge reacts immediately even when the server is slow.
        self.publish_local(&account.id);
        if EmailStore::is_pending_uid(uid) {
            return Ok(());
        }
        // Best-effort server update over the pooled session; the local
        // change already applied.
        let _ = self.with_session(&account, |session| {
            session.select(&folder_path)?;
            let mut add_atoms = String::new();
            let mut remove_atoms = String::new();
            if let Some(seen) = seen {
                if seen {
                    add_atoms.push_str("\\Seen");
                } else {
                    remove_atoms.push_str("\\Seen");
                }
            }
            if let Some(flagged) = flagged {
                if flagged {
                    if !add_atoms.is_empty() {
                        add_atoms.push(' ');
                    }
                    add_atoms.push_str("\\Flagged");
                } else {
                    if !remove_atoms.is_empty() {
                        remove_atoms.push(' ');
                    }
                    remove_atoms.push_str("\\Flagged");
                }
            }
            session.store_flags(uid, add_atoms.trim(), remove_atoms.trim())
        });
        Ok(())
    }

    /// Moves a message to another folder (server MOVE/COPY+delete, then an
    /// immediate target-folder sync so it appears there at once).
    pub fn move_message(&self, message_id: i64, target_folder_id: i64) -> Result<(), String> {
        let (account, source_path, source_folder_id, uid, target_path, pending) = {
            let store = self.store()?;
            let summary = store
                .get_summary(message_id)?
                .ok_or_else(|| format!("No message {message_id}"))?;
            let source = store
                .get_folder(summary.folder_id)?
                .ok_or_else(|| "Message folder is gone".to_owned())?;
            let target = store
                .get_folder(target_folder_id)?
                .ok_or_else(|| "Target folder is gone".to_owned())?;
            let account = store
                .get_account(&summary.account_id)?
                .ok_or_else(|| "Message account is gone".to_owned())?;
            (
                account,
                source.path,
                summary.folder_id,
                summary.uid,
                target.path,
                EmailStore::is_pending_uid(summary.uid),
            )
        };
        if source_folder_id == target_folder_id {
            return Ok(());
        }
        if pending {
            // Local-only row: just move it.
            let store = self.store()?;
            store.move_message(message_id, target_folder_id, uid)?;
            let _ = store.refresh_folder_counters(source_folder_id);
            let _ = store.refresh_folder_counters(target_folder_id);
            drop(store);
            self.publish_local(&account.id);
            return Ok(());
        }
        let result = self.with_session(&account, |session| {
            session.select(&source_path)?;
            session.move_to(uid, &target_path)?;
            let store = self.store()?;
            let _ = store.delete_message(message_id);
            let _ = store.refresh_folder_counters(source_folder_id);
            let _ = store.refresh_folder_counters(target_folder_id);
            let _ = sync::sync_one_folder(&store, session, &account, &target_path);
            Ok(())
        });
        if result.is_ok() {
            self.publish_local(&account.id);
        }
        result
    }

    /// Moves a message to a special folder (archive/trash/inbox).
    pub fn move_to_special(&self, message_id: i64, special: SpecialFolder) -> Result<(), String> {
        let (account, source_special) = {
            let store = self.store()?;
            let summary = store
                .get_summary(message_id)?
                .ok_or_else(|| format!("No message {message_id}"))?;
            let source = store
                .get_folder(summary.folder_id)?
                .ok_or_else(|| "Message folder is gone".to_owned())?;
            let account = store
                .get_account(&summary.account_id)?
                .ok_or_else(|| "Message account is gone".to_owned())?;
            (account, source.special)
        };
        let target = self
            .store()?
            .list_folders(&account.id)?
            .into_iter()
            .find(|folder| folder.special == special)
            .ok_or_else(|| format!("No {:?} folder for this account", special))?;
        // Gmail/Workspace style All Mail (`\All`): the message already lives
        // there; archiving only removes it from the folder it is shown in.
        // Never do that from Trash, Spam or Drafts, where expunging would
        // delete the message instead of archiving it.
        if special == SpecialFolder::Archive
            && !matches!(
                source_special,
                SpecialFolder::Archive
                    | SpecialFolder::Trash
                    | SpecialFolder::Spam
                    | SpecialFolder::Drafts
            )
            && self.folder_has_all_attribute(&account, &target.path)
        {
            self.delete_message(message_id)?;
            // The message already lives in All Mail server-side; sync that
            // folder right away so its cache and counters reflect the
            // archive without waiting for the next periodic sync.
            let _ = self.with_session(&account, |session| {
                let store = self.store()?;
                sync::sync_one_folder(&store, session, &account, &target.path)
            });
            self.publish_local(&account.id);
            return Ok(());
        }
        self.move_message(message_id, target.id)
    }

    /// True when the folder carries the RFC 6154 `\All` attribute (Gmail's
    /// All Mail / Todos), so moving into it is meaningless and archiving is a
    /// remove-from-current-folder operation.
    fn folder_has_all_attribute(&self, account: &EmailAccount, path: &str) -> bool {
        let key = format!("{}\0{path}", account.id);
        if let Ok(cache) = self.all_mail.lock() {
            if let Some(answer) = cache.get(&key) {
                return *answer;
            }
        }
        let answer = self
            .with_session(account, |session| {
                Ok(session.list_folders()?.into_iter().any(|folder| {
                    folder.name == path
                        && folder
                            .attributes
                            .iter()
                            .any(|attribute| attribute.eq_ignore_ascii_case("\\all"))
                }))
            })
            .unwrap_or(false);
        if let Ok(mut cache) = self.all_mail.lock() {
            cache.insert(key, answer);
        }
        answer
    }

    /// Deletes a message (server \Deleted + expunge, local row removed).
    pub fn delete_message(&self, message_id: i64) -> Result<(), String> {
        let (account, folder_path, uid, folder_id, pending) = {
            let store = self.store()?;
            let summary = store
                .get_summary(message_id)?
                .ok_or_else(|| format!("No message {message_id}"))?;
            let folder = store
                .get_folder(summary.folder_id)?
                .ok_or_else(|| "Message folder is gone".to_owned())?;
            let account = store
                .get_account(&summary.account_id)?
                .ok_or_else(|| "Message account is gone".to_owned())?;
            (
                account,
                folder.path,
                summary.uid,
                summary.folder_id,
                EmailStore::is_pending_uid(summary.uid),
            )
        };
        if !pending {
            self.with_session(&account, |session| {
                session.select(&folder_path)?;
                session.delete(uid)
            })?;
        }
        let store = self.store()?;
        store.delete_message(message_id)?;
        let _ = store.refresh_folder_counters(folder_id);
        drop(store);
        self.publish_local(&account.id);
        Ok(())
    }

    // ---- compose ----

    fn load_attachments(input: &ComposeInput) -> Result<Vec<OutgoingAttachment>, String> {
        let mut out = Vec::new();
        for attachment in &input.attachments {
            let data = std::fs::read(&attachment.path)
                .map_err(|error| format!("Cannot read {}: {error}", attachment.filename))?;
            if data.len() as u64 > MAX_DOWNLOAD_BYTES {
                return Err(format!("{} is too large (max 25 MB)", attachment.filename));
            }
            out.push(OutgoingAttachment {
                filename: attachment.filename.clone(),
                content_type: String::new(),
                data,
            });
        }
        Ok(out)
    }

    fn outgoing(
        &self,
        account: &EmailAccount,
        input: &ComposeInput,
    ) -> Result<OutgoingMessage, String> {
        let to = smtp_client::parse_address_list(&input.to)?;
        let cc = smtp_client::parse_address_list(&input.cc)?;
        let bcc = smtp_client::parse_address_list(&input.bcc)?;
        if to.is_empty() && cc.is_empty() && bcc.is_empty() {
            return Err("Provide at least one recipient".into());
        }
        Ok(OutgoingMessage {
            from: Mailbox {
                name: account.name.clone(),
                address: account.address.clone(),
            },
            to,
            cc,
            bcc,
            subject: input.subject.clone(),
            body_text: input.body.clone(),
            body_html: input.body_html.clone(),
            in_reply_to: input.in_reply_to_message_id.clone(),
            references: input.references.clone(),
            attachments: Self::load_attachments(input)?,
        })
    }

    fn special_folder_path(&self, account_id: &str, special: SpecialFolder) -> Option<String> {
        self.store()
            .ok()?
            .list_folders(account_id)
            .ok()?
            .into_iter()
            .find(|folder| folder.special == special)
            .map(|folder| folder.path)
    }

    /// Saves a draft: APPEND to the Drafts folder when online, plus a local
    /// row (pending UID when offline). Never sends anything.
    pub fn save_draft(&self, input: &ComposeInput) -> Result<i64, String> {
        let account = self
            .store()?
            .get_account(&input.account_id)?
            .ok_or_else(|| "No such account".to_owned())?;
        let outgoing = self.outgoing(&account, input)?;
        let raw = smtp_client::build_raw(&outgoing)?;
        let (username, password) = self.credentials_for(&account)?;
        let drafts_path = self.special_folder_path(&account.id, SpecialFolder::Drafts);
        let mut message_id = None;
        if let Some(path) = drafts_path.clone() {
            if let Ok(mut session) = imap_client::login(&account.imap, &username, &password) {
                if session.append(&path, &raw, true, true).is_ok() {
                    let store = self.store()?;
                    let _ = sync::sync_one_folder(&store, &mut session, &account, &path);
                    let _ = session.logout();
                    // Find the row we just synced (newest draft with this subject).
                    message_id = store
                        .list_messages(&MessageQuery {
                            account_id: Some(account.id.clone()),
                            folder_special: Some(SpecialFolder::Drafts),
                            limit: 5,
                            ..Default::default()
                        })
                        .ok()
                        .and_then(|messages| {
                            messages
                                .into_iter()
                                .find(|m| m.subject == input.subject)
                                .map(|m| m.id)
                        });
                }
            }
        }
        if let Some(id) = message_id {
            if let Some(draft_id) = input.draft_id {
                if draft_id != id {
                    let _ = self.store()?.delete_message(draft_id);
                }
            }
            self.publish_local(&account.id);
            return Ok(id);
        }
        // Offline fallback: local-only row with a pending UID.
        let store = self.store()?;
        let drafts = store.list_folders(&account.id)?;
        let folder = drafts
            .iter()
            .find(|folder| folder.special == SpecialFolder::Drafts)
            .ok_or_else(|| "No Drafts folder; sync the account first".to_owned())?;
        let pending_uid = EmailStore::PENDING_UID_BASE + (rand::random::<u32>() % 0xFFFF);
        let id = store.upsert_message(&NewMessage {
            account_id: account.id.clone(),
            folder_id: folder.id,
            uid: pending_uid,
            message_id: String::new(),
            thread_id: format!("draft_{pending_uid}"),
            subject: input.subject.clone(),
            subject_key: mime::normalize_subject(&input.subject),
            from_name: account.name.clone(),
            from_addr: account.address.clone(),
            to_addrs: smtp_client::parse_address_list(&input.to)
                .unwrap_or_default()
                .iter()
                .map(|m| m.address.clone())
                .collect(),
            date_ms: now_ms(),
            preview: mime::preview_text(&input.body, 160),
            flags: FLAG_DRAFT | FLAG_SEEN,
            labels: Vec::new(),
            ..Default::default()
        })?;
        let sanitized = input.body_html.as_deref().map(sanitize_html);
        store.set_body(
            id,
            Some(&input.body),
            sanitized.as_ref().map(|s| s.html.as_str()),
            sanitized.as_ref().map(|s| &s.doc),
            false,
        )?;
        if let Some(draft_id) = input.draft_id {
            if draft_id != id {
                let _ = store.delete_message(draft_id);
            }
        }
        let _ = store.refresh_folder_counters(folder.id);
        drop(store);
        self.publish_local(&account.id);
        Ok(id)
    }

    /// Sends a message over SMTP, then saves a copy to Sent (best effort).
    /// The caller must have explicit user confirmation.
    pub fn send(&self, input: &ComposeInput) -> Result<(), String> {
        let account = self
            .store()?
            .get_account(&input.account_id)?
            .ok_or_else(|| "No such account".to_owned())?;
        let outgoing = self.outgoing(&account, input)?;
        let (username, password) = self.credentials_for(&account)?;
        smtp_client::send(&account.smtp, &username, &password, &outgoing)?;
        // Sent copy: APPEND + immediate folder sync; failure here never
        // fails the send itself.
        if let Some(path) = self.special_folder_path(&account.id, SpecialFolder::Sent) {
            if let Ok(raw) = smtp_client::build_raw(&outgoing) {
                if let Ok(mut session) = imap_client::login(&account.imap, &username, &password) {
                    if session.append(&path, &raw, true, false).is_ok() {
                        let store = self.store()?;
                        let _ = sync::sync_one_folder(&store, &mut session, &account, &path);
                    }
                    let _ = session.logout();
                }
            }
        }
        if let Some(draft_id) = input.draft_id {
            let _ = self.delete_message(draft_id);
        }
        self.publish_local(&account.id);
        Ok(())
    }

    /// Prefills a reply compose. `all` includes every original recipient
    /// except the account itself.
    pub fn build_reply(&self, message_id: i64, all: bool) -> Result<ComposeInput, String> {
        let mut detail = self
            .message(message_id)?
            .ok_or_else(|| format!("No message {message_id}"))?;
        // Replies quote the original: make sure the body is cached first
        // (headers-only rows arrive with `body_pending`).
        if detail.body_pending {
            if let Ok(fetched) = self.fetch_body(message_id) {
                detail = fetched;
            }
        }
        let summary = &detail.summary;
        let own = summary.account_id.clone();
        let account = self
            .store()?
            .get_account(&own)?
            .ok_or_else(|| "Message account is gone".to_owned())?;
        let mut to = vec![Mailbox {
            name: summary.from_name.clone(),
            address: summary.from_addr.clone(),
        }];
        let mut cc: Vec<Mailbox> = Vec::new();
        if all {
            for address in summary.to_addrs.iter().chain(detail.cc_addrs.iter()) {
                if !address.eq_ignore_ascii_case(&account.address)
                    && !address.eq_ignore_ascii_case(&summary.from_addr)
                {
                    cc.push(Mailbox {
                        name: String::new(),
                        address: address.clone(),
                    });
                }
            }
        }
        let subject = if summary.subject.to_ascii_lowercase().starts_with("re:") {
            summary.subject.clone()
        } else {
            format!("Re: {}", summary.subject)
        };
        let mut references = detail.references.clone();
        if !detail.message_id.is_empty() {
            references.push(detail.message_id.clone());
        }
        let quoted = detail
            .body_text
            .as_deref()
            .unwrap_or("")
            .lines()
            .map(|line| format!("> {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        let date = format_date(summary.date_ms);
        let quoted_name = if summary.from_name.trim().is_empty() {
            summary.from_addr.as_str()
        } else {
            summary.from_name.as_str()
        };
        let body = format!("\n\n---\nOn {date}, {quoted_name} wrote:\n{quoted}");
        to.retain(|mailbox| !mailbox.address.is_empty());
        Ok(ComposeInput {
            account_id: own,
            to: to
                .iter()
                .map(Mailbox::format)
                .collect::<Vec<_>>()
                .join(", "),
            cc: cc
                .iter()
                .map(Mailbox::format)
                .collect::<Vec<_>>()
                .join(", "),
            subject,
            body,
            in_reply_to_message_id: Some(detail.message_id.clone()),
            references,
            ..Default::default()
        })
    }

    /// Prefills a forward compose.
    pub fn build_forward(&self, message_id: i64) -> Result<ComposeInput, String> {
        let mut detail = self
            .message(message_id)?
            .ok_or_else(|| format!("No message {message_id}"))?;
        if detail.body_pending {
            if let Ok(fetched) = self.fetch_body(message_id) {
                detail = fetched;
            }
        }
        let summary = &detail.summary;
        let subject = if summary.subject.to_ascii_lowercase().starts_with("fwd:") {
            summary.subject.clone()
        } else {
            format!("Fwd: {}", summary.subject)
        };
        let quoted = detail
            .body_text
            .as_deref()
            .unwrap_or("")
            .lines()
            .map(|line| format!("> {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        let body = format!(
            "\n\n---\nForwarded message ---\nFrom: {}\nDate: {}\nSubject: {}\n\n{quoted}",
            summary.from_addr,
            format_date(summary.date_ms),
            summary.subject
        );
        Ok(ComposeInput {
            account_id: summary.account_id.clone(),
            subject,
            body,
            references: detail.references.clone(),
            ..Default::default()
        })
    }

    // ---- attachments & remote images ----

    /// Downloads one attachment to `<root>/attachments/<account>/<message>/`
    /// and returns the path. Re-fetches the raw message from the server.
    pub fn download_attachment(&self, attachment_id: i64) -> Result<PathBuf, String> {
        let (attachment, account, folder_path, uid, message_id) = {
            let store = self.store()?;
            let attachment = store
                .get_attachment(attachment_id)?
                .ok_or_else(|| format!("No attachment {attachment_id}"))?;
            if let Some(path) = store.attachment_path(attachment_id)? {
                return Ok(PathBuf::from(path));
            }
            let summary = store
                .get_summary(attachment.message_id)?
                .ok_or_else(|| "Message is gone".to_owned())?;
            let folder = store
                .get_folder(summary.folder_id)?
                .ok_or_else(|| "Message folder is gone".to_owned())?;
            let account = store
                .get_account(&summary.account_id)?
                .ok_or_else(|| "Message account is gone".to_owned())?;
            let message_id = attachment.message_id;
            (attachment, account, folder.path, summary.uid, message_id)
        };
        if EmailStore::is_pending_uid(uid) {
            return Err("This draft is local-only; its attachments are not on the server".into());
        }
        let part_index = self
            .store()?
            .attachment_part_index(attachment_id)?
            .unwrap_or(0);
        let raw = self.with_session(&account, |session| {
            session.select(&folder_path)?;
            session.fetch_full(uid)
        })?;
        let raw = raw.ok_or_else(|| NO_SUCH_MESSAGE_ERROR.to_owned())?;
        let parsed = mime::parse_message(&raw)?;
        let part = parsed
            .attachments
            .get(part_index)
            .ok_or_else(|| "The attachment is no longer in the message".to_owned())?;
        let dir = self
            .root
            .join("attachments")
            .join(&account.id)
            .join(message_id.to_string());
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let filename = sanitize_filename(&part.filename);
        let path = dir.join(&filename);
        std::fs::write(&path, &part.data).map_err(|e| e.to_string())?;
        self.store()?
            .set_attachment_path(attachment_id, &path.to_string_lossy())?;
        let _ = attachment;
        Ok(path)
    }

    /// Downloads the remote images of a message into the image cache and
    /// updates the stored render model with the local paths. Handles three
    /// image sources: http(s) URLs (network fetch), `cid:` references
    /// (resolved from the message's inline attachments) and safe `data:`
    /// URIs (decoded from the URL itself). Returns the url → path mapping.
    pub fn fetch_remote_images(&self, message_id: i64) -> Result<Vec<(String, PathBuf)>, String> {
        let detail = self
            .message(message_id)?
            .ok_or_else(|| format!("No message {message_id}"))?;
        let Some(doc) = detail.body_doc.clone() else {
            return Ok(Vec::new());
        };
        let urls = doc.remote_images();
        // Inline attachments keyed by Content-ID for cid: resolution. Owned
        // (cid → (bytes, content_type)) so nothing borrows the parsed message.
        // Snapshot what the IMAP fetch needs and release the store guard
        // first: keeping it across the network call blocks the UI thread,
        // which reads the store on select/prefetch.
        let fetch_target = {
            let store = self.store()?;
            let summary = store
                .get_summary(message_id)
                .ok()
                .flatten()
                .ok_or_else(|| format!("No message {message_id}"))?;
            if EmailStore::is_pending_uid(summary.uid) {
                None
            } else {
                let folder = store
                    .get_folder(summary.folder_id)
                    .ok()
                    .flatten()
                    .ok_or_else(|| "Message folder is gone".to_owned())?;
                let account = store
                    .get_account(&summary.account_id)
                    .ok()
                    .flatten()
                    .ok_or_else(|| "Message account is gone".to_owned())?;
                Some((account, folder.path, summary.uid))
            }
        };
        let cid_attachments: HashMap<String, (Vec<u8>, String)> = match fetch_target {
            None => HashMap::new(),
            Some((account, folder_path, uid)) => {
                match self.with_session(&account, |session| {
                    session.select(&folder_path)?;
                    session.fetch_full(uid)
                }) {
                    Ok(Some(raw)) => match mime::parse_message(&raw) {
                        Ok(parsed) => parsed
                            .attachments
                            .into_iter()
                            .filter_map(|a| {
                                a.cid
                                    .clone()
                                    .map(|cid| (cid, (a.data.clone(), a.content_type.clone())))
                            })
                            .collect(),
                        Err(_) => HashMap::new(),
                    },
                    Ok(None) | Err(_) => HashMap::new(),
                }
            }
        };
        let mut mapping: Vec<(String, PathBuf)> = Vec::new();
        for url in urls {
            let result = if let Some(cid) = url.strip_prefix("cid:") {
                cid_attachments
                    .get(cid)
                    .map(|(data, content_type)| {
                        write_cached_image(&self.root, &url, data, content_type)
                    })
                    .unwrap_or_else(|| Err("cid not found".into()))
            } else if url.starts_with("data:") {
                decode_data_image(&self.root, &url)
            } else {
                download_image(&self.root, &url)
            };
            match result {
                Ok(path) => mapping.push((url, path)),
                Err(_) => continue, // one broken image never blocks the rest
            }
        }
        if mapping.is_empty() {
            return Ok(mapping);
        }
        let mut doc = doc;
        resolve_image_paths(&mut doc, &mapping);
        self.store()?.set_body_doc(message_id, &doc)?;
        Ok(mapping)
    }

    // ---- rules ----

    pub fn list_rules(&self, account_id: Option<&str>) -> Result<Vec<Rule>, String> {
        self.store()?.list_rules(account_id)
    }

    pub fn save_rule(&self, input: RuleInput) -> Result<Rule, String> {
        let name = input.name.trim();
        if name.is_empty() || name.chars().count() > 80 {
            return Err("Provide a rule name between 1 and 80 characters.".into());
        }
        if input.actions.is_empty() {
            return Err("The rule needs at least one action.".into());
        }
        let store = self.store()?;
        let id = input
            .id
            .clone()
            .unwrap_or_else(|| format!("rule_{:016x}", rand::random::<u64>()));
        let rule = Rule {
            id,
            account_id: input.account_id.clone(),
            name: name.to_owned(),
            enabled: input.enabled,
            match_from: input.match_from.trim().to_owned(),
            match_subject: input.match_subject.trim().to_owned(),
            match_folder: input.match_folder.trim().to_owned(),
            actions: input.actions.clone(),
            created_ms: now_ms(),
        };
        store.upsert_rule(&rule)?;
        Ok(rule)
    }

    pub fn delete_rule(&self, id: &str) -> Result<bool, String> {
        self.store()?.delete_rule(id)
    }

    // ---- image preferences (persisted) ----

    /// Whether remote images load automatically for `account_id`. The
    /// per-account opt-out lives in Settings → Email; the default is false
    /// (blocked) so trackers never fire without consent.
    pub fn images_allowed_for_account(&self, account_id: &str) -> bool {
        self.store()
            .ok()
            .and_then(|store| {
                store
                    .get_meta(&format!("images_allowed:{account_id}"))
                    .ok()
                    .flatten()
            })
            .is_some_and(|value| value == "1")
    }

    /// Sets the per-account auto-load-images preference.
    pub fn set_images_allowed_for_account(
        &self,
        account_id: &str,
        allowed: bool,
    ) -> Result<(), String> {
        self.store()?.set_meta(
            &format!("images_allowed:{account_id}"),
            if allowed { "1" } else { "0" },
        )
    }

    /// Whether the user asked to see images for one specific message.
    pub fn images_allowed_for_message(&self, message_id: i64) -> bool {
        self.store()
            .ok()
            .and_then(|store| {
                store
                    .get_meta(&format!("show_images:msg:{message_id}"))
                    .ok()
                    .flatten()
            })
            .is_some_and(|value| value == "1")
    }

    /// Persists the per-message "show images" choice so it survives restarts.
    pub fn set_images_allowed_for_message(
        &self,
        message_id: i64,
        allowed: bool,
    ) -> Result<(), String> {
        self.store()?.set_meta(
            &format!("show_images:msg:{message_id}"),
            if allowed { "1" } else { "0" },
        )
    }

    /// Whether images from `sender_addr` are always shown (trusted sender).
    pub fn images_allowed_for_sender(&self, account_id: &str, sender_addr: &str) -> bool {
        let key = format!(
            "show_images:sender:{account_id}:{}",
            sender_addr.to_ascii_lowercase()
        );
        self.store()
            .ok()
            .and_then(|store| store.get_meta(&key).ok().flatten())
            .is_some_and(|value| value == "1")
    }

    /// Adds or removes a trusted sender for automatic image loading.
    pub fn set_images_allowed_for_sender(
        &self,
        account_id: &str,
        sender_addr: &str,
        allowed: bool,
    ) -> Result<(), String> {
        let key = format!(
            "show_images:sender:{account_id}:{}",
            sender_addr.to_ascii_lowercase()
        );
        self.store()?
            .set_meta(&key, if allowed { "1" } else { "0" })
    }

    /// Resolves whether images should load for a message without asking:
    /// account-level opt-in, trusted sender, or a per-message yes.
    ///
    /// Reads the summary and every preference under the same store guard.
    /// Calling the public helpers here would re-lock the non-reentrant
    /// `store` mutex while this guard is alive and deadlock the caller
    /// (observed as the Email view freezing the whole app on select).
    pub fn should_auto_show_images(&self, message_id: i64) -> bool {
        let Ok(store) = self.store() else {
            return false;
        };
        let Ok(Some(summary)) = store.get_summary(message_id) else {
            return false;
        };
        let allowed = |key: String| {
            store
                .get_meta(&key)
                .ok()
                .flatten()
                .is_some_and(|value| value == "1")
        };
        if allowed(format!("show_images:msg:{message_id}")) {
            return true;
        }
        if allowed(format!("images_allowed:{}", summary.account_id)) {
            return true;
        }
        allowed(format!(
            "show_images:sender:{}:{}",
            summary.account_id,
            summary.from_addr.to_ascii_lowercase()
        ))
    }

    // ---- avatars ----

    /// The avatar cache directory (`<root>/avatar-cache/`).
    pub fn avatar_cache_dir(&self) -> PathBuf {
        self.root.join("avatar-cache")
    }

    /// Resolves the avatar for a sender: cached photo, else the generated
    /// initials plus the gravatar/favicon URL to fetch. Avatar photos are not
    /// gated on the remote-images switch: the switch governs tracking pixels
    /// and remote content inside message bodies, while avatars are a sender
    /// identity fetched once (hash → gravatar, domain → favicon) and cached
    /// on disk. The generated initials remain the offline fallback.
    pub fn resolve_avatar(
        &self,
        _account_id: &str,
        name: &str,
        address: &str,
    ) -> super::avatar::Avatar {
        super::avatar::resolve(&self.avatar_cache_dir(), name, address, true)
    }

    /// Downloads and caches the remote avatar photo for a sender. Called by
    /// the UI when it sees `Avatar::photo_url` and remote images are allowed.
    pub fn fetch_avatar(&self, address: &str, url: &str) -> Result<PathBuf, String> {
        super::avatar::download_avatar(&self.avatar_cache_dir(), address, url)
    }
}

/// IMAP login + SMTP test for one account.
fn run_connection_test(
    account: &EmailAccount,
    username: &str,
    password: &Zeroizing<String>,
) -> TestReport {
    let mut report = TestReport::default();
    match imap_client::test_login(&account.imap, username, password) {
        Ok(()) => report.imap_ok = true,
        Err(error) => report.imap_error = Some(error),
    }
    match smtp_client::test_connection(&account.smtp, username, password) {
        Ok(()) => report.smtp_ok = true,
        Err(error) => report.smtp_error = Some(error),
    }
    report
}

fn format_date(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|date| date.format("%a, %e %b %Y %H:%M").to_string())
        .unwrap_or_default()
}

fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|ch| {
            if ch.is_alphanumeric() || matches!(ch, '.' | '-' | '_' | ' ') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let cleaned = cleaned.trim().trim_matches('.');
    if cleaned.is_empty() {
        "attachment.bin".into()
    } else {
        cleaned.chars().take(120).collect()
    }
}

fn download_image(root: &Path, url: &str) -> Result<PathBuf, String> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err("Unsupported image URL".into());
    }
    let response = ureq::get(url)
        .timeout(std::time::Duration::from_secs(20))
        .call()
        .map_err(|error| format!("Image fetch: {error}"))?;
    let content_type = response.content_type().to_owned();
    if !content_type.starts_with("image/") {
        return Err(format!("Not an image: {content_type}"));
    }
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(MAX_DOWNLOAD_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Image read: {error}"))?;
    write_cached_image(root, url, &bytes, &content_type)
}

/// Writes image bytes into the cache under a content-hash name derived from
/// the source URL, returning the path. No-op when already cached.
fn write_cached_image(
    root: &Path,
    url: &str,
    bytes: &[u8],
    content_type: &str,
) -> Result<PathBuf, String> {
    if bytes.len() as u64 > MAX_DOWNLOAD_BYTES {
        return Err("Image too large".into());
    }
    let extension = match content_type {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/svg+xml" => "svg",
        _ => "img",
    };
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(url.as_bytes());
    let hex: String = digest[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let path = root.join("image-cache").join(format!("{hex}.{extension}"));
    if path.exists() {
        return Ok(path);
    }
    std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Decodes a safe `data:image/*;base64,` URI into the image cache.
fn decode_data_image(root: &Path, url: &str) -> Result<PathBuf, String> {
    use base64::Engine;
    let Some(comma) = url.find(',') else {
        return Err("Malformed data URI".into());
    };
    let meta = &url[..comma];
    let data = &url[comma + 1..];
    let content_type = meta
        .trim_start_matches("data:")
        .split(';')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(
        content_type.as_str(),
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    ) {
        return Err(format!("Unsafe data image type: {content_type}"));
    }
    let is_base64 = meta.to_ascii_lowercase().contains(";base64");
    let bytes = if is_base64 {
        base64::engine::general_purpose::STANDARD
            .decode(data)
            .map_err(|e| format!("data URI base64: {e}"))?
    } else {
        // Percent-decoded raw bytes.
        percent_decode(data)?
    };
    write_cached_image(root, url, &bytes, &content_type)
}

/// Minimal percent-decoder for non-base64 data URIs.
fn percent_decode(input: &str) -> Result<Vec<u8>, String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3])
                .map_err(|_| "Bad percent escape".to_owned())?;
            let byte = u8::from_str_radix(hex, 16).map_err(|_| "Bad percent escape".to_owned())?;
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Ok(out)
}

/// Sets `local_path` on every image inline whose url was downloaded.
fn resolve_image_paths(doc: &mut RenderDoc, mapping: &[(String, PathBuf)]) {
    fn fix(inlines: &mut [RenderInline], mapping: &[(String, PathBuf)]) {
        for inline in inlines.iter_mut() {
            match inline {
                RenderInline::Image {
                    url, local_path, ..
                } => {
                    if let Some((_, path)) = mapping.iter().find(|(found, _)| found == url) {
                        *local_path = Some(path.to_string_lossy().into_owned());
                    }
                }
                RenderInline::Bold { inlines }
                | RenderInline::Italic { inlines }
                | RenderInline::Underline { inlines }
                | RenderInline::Strike { inlines }
                | RenderInline::Link { inlines, .. } => fix(inlines, mapping),
                _ => {}
            }
        }
    }
    for block in doc.blocks.iter_mut() {
        match block {
            RenderBlock::Paragraph { inlines }
            | RenderBlock::Heading { inlines, .. }
            | RenderBlock::Quote { inlines } => fix(inlines, mapping),
            RenderBlock::List { items, .. } => {
                for item in items.iter_mut() {
                    fix(item, mapping);
                }
            }
            _ => {}
        }
    }
}

/// Opens an authenticated session for one account (helper for tools).
pub fn open_session(account: &EmailAccount) -> Result<ImapSession, String> {
    let secret = vault()?
        .reveal(&account.vault_entry_id)
        .map_err(|error| format!("Vault: {error}"))?;
    imap_client::login(&account.imap, &account.username, &secret)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filenames_are_sanitized() {
        assert_eq!(sanitize_filename("doc.pdf"), "doc.pdf");
        assert_eq!(sanitize_filename("../../etc/passwd"), "_.._etc_passwd");
        assert_eq!(sanitize_filename(""), "attachment.bin");
        assert_eq!(sanitize_filename("a<b>:c\"d"), "a_b__c_d");
    }

    #[test]
    fn auto_show_images_reads_preferences_without_deadlocking() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = EmailService::start(dir.path().join("email")).expect("service");
        let account = EmailAccount {
            id: "acc_test".into(),
            name: "Test".into(),
            address: "me@example.com".into(),
            username: "me@example.com".into(),
            imap: ServerConfig::new("127.0.0.1", 1, TlsMode::None),
            smtp: ServerConfig::new("127.0.0.1", 1, TlsMode::None),
            vault_entry_id: "ent_test".into(),
            created_ms: 1,
            updated_ms: 1,
        };
        let folder_id = {
            let store = service.store().expect("store");
            store.upsert_account(&account).expect("account");
            store
                .upsert_folder(
                    &account.id,
                    "INBOX",
                    "INBOX",
                    "/",
                    SpecialFolder::Inbox,
                    true,
                )
                .expect("folder")
        };
        let message = |uid: u32, from: &str| NewMessage {
            account_id: account.id.clone(),
            folder_id,
            uid,
            message_id: format!("<{uid}@example.com>"),
            thread_id: format!("t{uid}"),
            subject: "Hi".into(),
            subject_key: "hi".into(),
            from_name: "Sender".into(),
            from_addr: from.into(),
            to_addrs: vec![account.address.clone()],
            cc_addrs: vec![],
            date_ms: 1_000,
            preview: "Hello".into(),
            flags: 0,
            size: 10,
            has_attachments: false,
            labels: vec![],
            references: vec![],
            in_reply_to: None,
        };
        let (first, second, third) = {
            let store = service.store().expect("store");
            (
                store
                    .upsert_message(&message(1, "alice@example.com"))
                    .expect("m1"),
                store
                    .upsert_message(&message(2, "bob@example.com"))
                    .expect("m2"),
                store
                    .upsert_message(&message(3, "carol@example.com"))
                    .expect("m3"),
            )
        };
        // Default: nothing loads images without consent. Before the fix this
        // call re-locked the store mutex inside itself and hung the caller.
        assert!(!service.should_auto_show_images(first));
        service
            .set_images_allowed_for_message(first, true)
            .expect("pref");
        assert!(service.should_auto_show_images(first));
        assert!(!service.should_auto_show_images(second));
        service
            .set_images_allowed_for_sender(&account.id, "Bob@Example.com", true)
            .expect("sender");
        assert!(service.should_auto_show_images(second));
        assert!(!service.should_auto_show_images(third));
        service
            .set_images_allowed_for_account(&account.id, true)
            .expect("account");
        assert!(service.should_auto_show_images(third));
        assert!(!service.should_auto_show_images(99_999));
    }

    #[test]
    fn image_paths_resolve_in_doc() {
        let mut doc = RenderDoc {
            blocks: vec![RenderBlock::Paragraph {
                inlines: vec![
                    RenderInline::text("a"),
                    RenderInline::Image {
                        url: "https://x.example/a.png".into(),
                        alt: String::new(),
                        cid: None,
                        local_path: None,
                    },
                ],
            }],
        };
        let mapping = vec![(
            "https://x.example/a.png".to_owned(),
            PathBuf::from("/tmp/a.png"),
        )];
        resolve_image_paths(&mut doc, &mapping);
        match &doc.blocks[0] {
            RenderBlock::Paragraph { inlines } => match &inlines[1] {
                RenderInline::Image { local_path, .. } => {
                    assert_eq!(local_path.as_deref(), Some("/tmp/a.png"))
                }
                _ => panic!("image expected"),
            },
            _ => panic!("paragraph expected"),
        }
    }
}
