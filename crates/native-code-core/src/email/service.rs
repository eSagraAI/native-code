//! The email service facade. Owns the SQLite cache, stores credentials in
//! the encrypted vault (never in the database, never in logs) and exposes
//! every operation the GPUI view and the agent tools need. All methods are
//! blocking: the UI runs them on the background executor.
use super::account::validate_account_input;
use super::imap_client::{self, ImapSession};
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
use zeroize::Zeroizing;

static GLOBAL: OnceLock<Arc<EmailService>> = OnceLock::new();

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

pub struct EmailService {
    store: Mutex<EmailStore>,
    root: PathBuf,
    syncing: Mutex<HashMap<String, bool>>,
}

impl EmailService {
    /// Opens (or creates) `<root>/email.db` and the download directories.
    pub fn start(root: PathBuf) -> Result<Self, String> {
        std::fs::create_dir_all(root.join("attachments")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(root.join("image-cache")).map_err(|e| e.to_string())?;
        let store = EmailStore::open(&root.join(DB_FILE))?;
        Ok(Self {
            store: Mutex::new(store),
            root,
            syncing: Mutex::new(HashMap::new()),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn store(&self) -> Result<std::sync::MutexGuard<'_, EmailStore>, String> {
        self.store
            .lock()
            .map_err(|_| "Email store lock poisoned".to_owned())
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
        let password = input.password.clone().unwrap_or_default();
        let vault = vault()?;
        let entry = vault
            .add_entry(EntryInput {
                name: vault_entry_name(&input.address),
                kind: EntryKind::Password,
                value: Some(password),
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
        store.upsert_account(&account)?;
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
        // The vault entry goes last: local data is already gone.
        if let Ok(vault) = vault() {
            let _ = vault.delete_entry(&account.vault_entry_id);
        }
        let _ = std::fs::remove_dir_all(self.root.join("attachments").join(id));
        Ok(())
    }

    /// Tests the stored credentials of an account (IMAP login + SMTP).
    pub fn test_account(&self, id: &str) -> Result<TestReport, String> {
        let account = self
            .store()?
            .get_account(id)?
            .ok_or_else(|| format!("No email account {id:?}"))?;
        let (username, password) = self.credentials(&account)?;
        Ok(run_connection_test(&account, &username, &password))
    }

    /// Tests a not-yet-saved form input (used by the account form).
    pub fn test_connection_input(&self, input: &AccountInput) -> Result<TestReport, String> {
        let input = validate_account_input(input, false)?;
        let password = input.password.clone().unwrap_or_default();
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
            &Zeroizing::new(password),
        ))
    }

    fn credentials(&self, account: &EmailAccount) -> Result<(String, Zeroizing<String>), String> {
        let password = vault()?
            .reveal(&account.vault_entry_id)
            .map_err(|error| format!("Vault: {error}"))?;
        Ok((account.username.clone(), password))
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
        {
            let mut syncing = self
                .syncing
                .lock()
                .map_err(|_| "Email state lock poisoned".to_owned())?;
            if syncing.get(id).copied().unwrap_or(false) {
                return Err("A sync is already running for this account".into());
            }
            syncing.insert(id.to_owned(), true);
        }
        let result = self.sync_account_inner(id);
        if let Ok(mut syncing) = self.syncing.lock() {
            syncing.insert(id.to_owned(), false);
        }
        result
    }

    fn sync_account_inner(&self, id: &str) -> Result<SyncReport, String> {
        let account = self
            .store()?
            .get_account(id)?
            .ok_or_else(|| format!("No email account {id:?}"))?;
        let (username, password) = self.credentials(&account)?;
        let store = self.store()?;
        Ok(sync::sync_account(&store, &account, &username, &password))
    }

    // ---- body fetch ----

    /// Downloads and stores the full body of a message (headers were already
    /// synced). Sanitizes the HTML and builds the render model. Local-only
    /// rows (offline drafts) already carry their body.
    pub fn fetch_body(&self, message_id: i64) -> Result<MessageDetail, String> {
        let (account, folder_path, uid, pending) = {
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
                EmailStore::is_pending_uid(summary.uid),
            )
        };
        if pending {
            return self
                .message(message_id)?
                .ok_or_else(|| format!("No message {message_id}"));
        }
        let (username, password) = self.credentials(&account)?;
        let mut session = imap_client::login(&account.imap, &username, &password)?;
        let raw = session
            .select(&folder_path)
            .and_then(|_| session.fetch_full(uid));
        let _ = session.logout();
        let raw = raw?;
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
        if EmailStore::is_pending_uid(uid) {
            return Ok(());
        }
        // Best-effort server update; the local change already applied.
        if let Ok((username, password)) = self.credentials(&account) {
            if let Ok(mut session) = imap_client::login(&account.imap, &username, &password) {
                if session.select(&folder_path).is_ok() {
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
                    let _ = session.store_flags(uid, add_atoms.trim(), remove_atoms.trim());
                }
                let _ = session.logout();
            }
        }
        Ok(())
    }

    /// Moves a message to another folder (server copy+delete, then an
    /// immediate target-folder sync so it appears there at once).
    pub fn move_message(&self, message_id: i64, target_folder_id: i64) -> Result<(), String> {
        let (account, source_path, uid, target_path, pending) = {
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
                summary.uid,
                target.path,
                EmailStore::is_pending_uid(summary.uid),
            )
        };
        if pending {
            // Local-only row: just move it.
            let store = self.store()?;
            store.move_message(message_id, target_folder_id, uid)?;
            let _ = store.refresh_folder_counters(target_folder_id);
            return Ok(());
        }
        let (username, password) = self.credentials(&account)?;
        let mut session = imap_client::login(&account.imap, &username, &password)?;
        session.select(&source_path)?;
        session.copy(uid, &target_path)?;
        session.delete(uid)?;
        let store = self.store()?;
        let _ = store.delete_message(message_id);
        let _ = store.refresh_folder_counters(target_folder_id);
        let _ = sync::sync_one_folder(&store, &mut session, &account, &target_path);
        let _ = session.logout();
        Ok(())
    }

    /// Moves a message to a special folder (archive/trash).
    pub fn move_to_special(&self, message_id: i64, special: SpecialFolder) -> Result<(), String> {
        let account_id = self
            .store()?
            .get_summary(message_id)?
            .map(|summary| summary.account_id)
            .ok_or_else(|| format!("No message {message_id}"))?;
        let target = self
            .store()?
            .list_folders(&account_id)?
            .into_iter()
            .find(|folder| folder.special == special)
            .ok_or_else(|| format!("No {:?} folder for this account", special))?;
        self.move_message(message_id, target.id)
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
            let (username, password) = self.credentials(&account)?;
            let mut session = imap_client::login(&account.imap, &username, &password)?;
            session.select(&folder_path)?;
            session.delete(uid)?;
            let _ = session.logout();
        }
        let store = self.store()?;
        store.delete_message(message_id)?;
        let _ = store.refresh_folder_counters(folder_id);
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
        let (username, password) = self.credentials(&account)?;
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
        let (username, password) = self.credentials(&account)?;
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
        Ok(())
    }

    /// Prefills a reply compose. `all` includes every original recipient
    /// except the account itself.
    pub fn build_reply(&self, message_id: i64, all: bool) -> Result<ComposeInput, String> {
        let detail = self
            .message(message_id)?
            .ok_or_else(|| format!("No message {message_id}"))?;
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
        let body = format!("\n\n---\nOn {date}, {} wrote:\n{quoted}", summary.from_name);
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
        let detail = self
            .message(message_id)?
            .ok_or_else(|| format!("No message {message_id}"))?;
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
        let (username, password) = self.credentials(&account)?;
        let mut session = imap_client::login(&account.imap, &username, &password)?;
        let raw = session
            .select(&folder_path)
            .and_then(|_| session.fetch_full(uid));
        let _ = session.logout();
        let parsed = mime::parse_message(&raw?)?;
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
    /// updates the stored render model with the local paths. Returns the
    /// url → path mapping.
    pub fn fetch_remote_images(&self, message_id: i64) -> Result<Vec<(String, PathBuf)>, String> {
        let detail = self
            .message(message_id)?
            .ok_or_else(|| format!("No message {message_id}"))?;
        let Some(doc) = detail.body_doc.clone() else {
            return Ok(Vec::new());
        };
        let urls = doc.remote_images();
        let mut mapping: Vec<(String, PathBuf)> = Vec::new();
        for url in urls {
            match download_image(&self.root, &url) {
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
    let extension = match content_type.as_str() {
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
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(MAX_DOWNLOAD_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Image read: {error}"))?;
    std::fs::write(&path, &bytes).map_err(|e| e.to_string())?;
    Ok(path)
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
    let password = vault()?
        .reveal(&account.vault_entry_id)
        .map_err(|error| format!("Vault: {error}"))?;
    imap_client::login(&account.imap, &account.username, &password)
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
