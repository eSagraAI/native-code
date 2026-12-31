//! The sync engine. One run per account: LIST folders, then per folder an
//! incremental UID sync (full resync when UIDVALIDITY changes), header
//! fetch with body previews, threading by References/In-Reply-To with a
//! normalized-subject fallback, flag refresh of recent messages, and rule
//! application (local flags/labels immediately, folder moves on the server).
use super::imap_client::{self, ImapSession, RawFolder};
use super::mime::{self, ParsedMessage};
use super::rules;
use super::store::{EmailStore, NewMessage};
use super::types::{EmailAccount, Rule, SpecialFolder, SyncReport};
use sha2::{Digest, Sha256};

/// How many of the newest messages an initial folder sync downloads.
const INITIAL_SYNC_LIMIT: u32 = 200;
/// How many recent messages get a flag refresh on each incremental sync.
const FLAG_REFRESH_WINDOW: u32 = 100;

fn now_ms() -> i64 {
    crate::time::now_ms().min(i64::MAX as u64) as i64
}

fn new_thread_id(seed: &str) -> String {
    let digest = Sha256::digest(seed.as_bytes());
    let hex: String = digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("t_{hex}")
}

/// Runs one full sync of the account. Never panics; errors land in the
/// report and in the `last_error` meta row for the UI.
pub fn sync_account(
    store: &EmailStore,
    account: &EmailAccount,
    username: &str,
    password: &str,
) -> SyncReport {
    let mut report = new_report(account);
    let result = match imap_client::login(&account.imap, username, password) {
        Ok(mut session) => {
            let result = sync_inner(store, account, &mut session, &mut report);
            let _ = session.logout();
            result
        }
        Err(error) => Err(error),
    };
    finish_report(store, account, &mut report, result);
    report
}

/// Syncs using an already-authenticated session (the live worker's IDLE
/// connection) and persists the same per-account status meta as
/// [`sync_account`]. The caller owns the session: it is left selected on the
/// last synced folder, ready to `SELECT INBOX` and re-enter IDLE.
pub fn sync_with_session(
    store: &EmailStore,
    account: &EmailAccount,
    session: &mut ImapSession,
) -> SyncReport {
    let mut report = new_report(account);
    let result = sync_inner(store, account, session, &mut report);
    finish_report(store, account, &mut report, result);
    report
}

fn new_report(account: &EmailAccount) -> SyncReport {
    SyncReport {
        account_id: account.id.clone(),
        folders: 0,
        new_messages: 0,
        updated_flags: 0,
        error: None,
        finished_ms: 0,
    }
}

fn finish_report(
    store: &EmailStore,
    account: &EmailAccount,
    report: &mut SyncReport,
    result: Result<(), String>,
) {
    match result {
        Ok(()) => {
            let _ = store.set_meta(&format!("last_sync:{}", account.id), &now_ms().to_string());
            let _ = store.set_meta(&format!("last_error:{}", account.id), "");
        }
        Err(error) => {
            report.error = Some(error.clone());
            let _ = store.set_meta(&format!("last_error:{}", account.id), &error);
        }
    }
    report.finished_ms = now_ms();
}

fn sync_inner(
    store: &EmailStore,
    account: &EmailAccount,
    session: &mut ImapSession,
    report: &mut SyncReport,
) -> Result<(), String> {
    let raw_folders = session.list_folders()?;
    let mut folders: Vec<(i64, RawFolder)> = Vec::new();
    for raw in &raw_folders {
        if raw.no_select() {
            continue;
        }
        let id = store.upsert_folder(
            &account.id,
            &raw.display_name(),
            &raw.name,
            raw.delimiter.as_deref().unwrap_or("/"),
            raw.special(),
            true,
        )?;
        folders.push((id, raw.clone()));
    }
    let keep: Vec<String> = raw_folders
        .iter()
        .map(|folder| folder.name.clone())
        .collect();
    store.prune_folders(&account.id, &keep)?;
    let rules = store.list_rules(Some(&account.id))?;
    // Special folder paths for rule moves (archive/trash).
    let all_folders = store.list_folders(&account.id)?;
    let special_path = |special: SpecialFolder| -> Option<String> {
        all_folders
            .iter()
            .find(|folder| folder.special == special)
            .map(|folder| folder.path.clone())
    };

    let mut first_error: Option<String> = None;
    for (folder_id, raw) in &folders {
        if let Err(error) = sync_folder(
            store,
            session,
            account,
            *folder_id,
            raw,
            &rules,
            &special_path,
            report,
        ) {
            if first_error.is_none() {
                first_error = Some(format!("{}: {error}", raw.name));
            }
        }
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

#[allow(clippy::too_many_arguments)]
fn sync_folder(
    store: &EmailStore,
    session: &mut ImapSession,
    account: &EmailAccount,
    folder_id: i64,
    raw: &RawFolder,
    rules: &[Rule],
    special_path: &dyn Fn(SpecialFolder) -> Option<String>,
    report: &mut SyncReport,
) -> Result<(), String> {
    let info = session.select(&raw.name)?;
    report.folders += 1;
    let (stored_validity, stored_next) = store.folder_sync_state(folder_id)?.unwrap_or((0, 0));
    // UIDVALIDITY changed: every stored UID is invalid, resync from scratch.
    let mut effective_next = stored_next;
    if info.uid_validity != 0 && stored_validity != 0 && stored_validity != info.uid_validity {
        store.clear_folder_messages(folder_id)?;
        effective_next = 0;
    }
    let range = if effective_next == 0 {
        let from = info.uid_next.saturating_sub(INITIAL_SYNC_LIMIT).max(1);
        format!("{from}:*")
    } else {
        format!("{effective_next}:*")
    };
    let fetches = if info.exists == 0 {
        Vec::new()
    } else {
        session.fetch_headers(&range)?
    };
    // Authoritative UID list of the folder right after the header fetch, so
    // cached rows whose message vanished (moved, expunged or deleted on
    // another client, or Gmail labels removed) are dropped instead of
    // lingering as unreadable ghosts. A failed SEARCH only skips the prune.
    let server_uids = session.search_all_uids().ok();
    let mut max_uid = effective_next.saturating_sub(1);
    for fetch in &fetches {
        max_uid = max_uid.max(fetch.uid);
        let Ok(headers) = mime::parse_header_block(&fetch.headers) else {
            continue;
        };
        let mut flags = fetch.flags;
        let mut labels: Vec<String> = Vec::new();
        let mut move_to: Option<String> = None;
        for rule in rules {
            if rules::rule_matches(
                rule,
                &headers.sender_addr(),
                &headers.sender_name(),
                &headers.subject,
                &raw.name,
                &raw.display_name(),
            ) {
                let planned = rules::plan(&rule.actions);
                if planned.is_noop() {
                    continue;
                }
                flags |= planned.flags_add;
                labels.extend(planned.labels);
                if move_to.is_none() {
                    move_to = planned
                        .move_to_path
                        .or_else(|| planned.move_to_special.and_then(special_path));
                }
            }
        }
        let subject_key = mime::normalize_subject(&headers.subject);
        let thread_id = compute_thread_id(store, &account.id, &headers, &subject_key);
        // A local-only row (offline draft) is replaced by the server row.
        let _ = store.delete_pending_duplicates(&account.id, folder_id, &headers.message_id);
        let message = NewMessage {
            account_id: account.id.clone(),
            folder_id,
            uid: fetch.uid,
            message_id: headers.message_id.clone(),
            thread_id,
            subject: headers.subject.clone(),
            subject_key: subject_key.clone(),
            from_name: headers.sender_name(),
            from_addr: headers.sender_addr(),
            to_addrs: headers.to.iter().map(|m| m.address.clone()).collect(),
            cc_addrs: headers.cc.iter().map(|m| m.address.clone()).collect(),
            date_ms: headers.date_ms,
            preview: mime::preview_from_partial(&fetch.text_preview),
            flags,
            size: fetch.size,
            has_attachments: false,
            labels,
            references: headers.references.clone(),
            in_reply_to: headers.in_reply_to.clone(),
        };
        let id = store.upsert_message(&message)?;
        // Rule flag changes are reflected on the server too.
        let added = flags & !fetch.flags;
        if added != 0 {
            let atoms = imap_client::bitmask_atoms(added);
            if !atoms.is_empty() {
                let _ = session.store_flags(fetch.uid, &atoms, "");
            }
        }
        for label in &message.labels {
            let _ = store.add_label(id, label);
        }
        if let Some(target) = move_to {
            // Server-side move: copy, mark deleted, expunge. The local row
            // is removed; the target folder sync re-downloads it.
            if session.copy(fetch.uid, &target).is_ok() && session.delete(fetch.uid).is_ok() {
                let _ = store.delete_message(id);
                continue;
            }
        }
        report.new_messages += 1;
    }
    // Reconcile removals. Fetched UIDs are always kept (a message can arrive
    // between the fetch and the SEARCH); pending local rows are kept by the
    // store. Rule moves already deleted their local row above.
    if let Some(server_uids) = server_uids {
        let mut keep = server_uids;
        for fetch in &fetches {
            keep.insert(fetch.uid);
        }
        let _ = store.prune_messages(folder_id, &keep);
    }
    // Cheap flag refresh over the recent window on incremental syncs.
    if effective_next > 1 {
        let from = effective_next.saturating_sub(FLAG_REFRESH_WINDOW).max(1);
        let to = effective_next - 1;
        if from <= to {
            if let Ok(rows) = session.fetch_flags(&format!("{from}:{to}")) {
                for (uid, flags) in rows {
                    if let Ok(Some(id)) = store.message_id_by_uid(&account.id, folder_id, uid) {
                        if let Ok(Some(current)) = store.flags_of(id) {
                            if current != flags {
                                let _ = store.update_flags(id, flags);
                                report.updated_flags += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    let new_uid_next = info.uid_next.max(max_uid.saturating_add(1));
    store.update_folder_sync(folder_id, info.uid_validity, new_uid_next)?;
    store.refresh_folder_counters(folder_id)?;
    Ok(())
}

/// Syncs a single folder by path with an already-authenticated session.
/// Used after moves and APPENDs so the target folder shows the message
/// immediately instead of waiting for the next full sync.
pub fn sync_one_folder(
    store: &EmailStore,
    session: &mut ImapSession,
    account: &EmailAccount,
    folder_path: &str,
) -> Result<usize, String> {
    let folder = store
        .folder_by_path(&account.id, folder_path)?
        .ok_or_else(|| format!("Unknown folder {folder_path:?}"))?;
    let raw = RawFolder {
        name: folder.path.clone(),
        delimiter: Some("/".into()),
        attributes: Vec::new(),
    };
    let rules = store.list_rules(Some(&account.id))?;
    let all = store.list_folders(&account.id)?;
    let special_path = |special: SpecialFolder| -> Option<String> {
        all.iter()
            .find(|folder| folder.special == special)
            .map(|folder| folder.path.clone())
    };
    let mut report = SyncReport {
        account_id: account.id.clone(),
        folders: 0,
        new_messages: 0,
        updated_flags: 0,
        error: None,
        finished_ms: 0,
    };
    sync_folder(
        store,
        session,
        account,
        folder.id,
        &raw,
        &rules,
        &special_path,
        &mut report,
    )?;
    Ok(report.new_messages)
}

/// Threading: adopt the thread of the oldest known ancestor (References,
/// then In-Reply-To), else of an existing message with the same normalized
/// subject, else mint a new thread id.
fn compute_thread_id(
    store: &EmailStore,
    account_id: &str,
    headers: &ParsedMessage,
    subject_key: &str,
) -> String {
    for reference in headers.references.iter().chain(headers.in_reply_to.iter()) {
        if let Ok(Some(thread)) = store.find_thread_by_message_id(account_id, reference) {
            return thread;
        }
    }
    if let Ok(Some(thread)) = store.find_thread_by_subject(account_id, subject_key) {
        return thread;
    }
    let seed = if !headers.message_id.is_empty() {
        format!("m:{}", headers.message_id)
    } else {
        format!("s:{subject_key}:{}", headers.date_ms)
    };
    new_thread_id(&seed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::email::store::EmailStore;
    use crate::email::types::{ServerConfig, TlsMode};

    fn account() -> EmailAccount {
        EmailAccount {
            id: "a1".into(),
            name: "Work".into(),
            address: "user@example.com".into(),
            username: "user@example.com".into(),
            imap: ServerConfig::new("127.0.0.1", 1, TlsMode::None),
            smtp: ServerConfig::new("127.0.0.1", 1, TlsMode::None),
            vault_entry_id: "ent_1".into(),
            created_ms: 1,
            updated_ms: 1,
        }
    }

    fn headers(
        message_id: &str,
        subject: &str,
        references: &[&str],
        in_reply_to: Option<&str>,
    ) -> ParsedMessage {
        ParsedMessage {
            subject: subject.into(),
            message_id: message_id.into(),
            references: references.iter().map(|r| r.to_string()).collect(),
            in_reply_to: in_reply_to.map(str::to_owned),
            date_ms: 1000,
            ..Default::default()
        }
    }

    #[test]
    fn threading_adopts_ancestors_and_subjects() {
        let store = EmailStore::open_memory().expect("store");
        store.upsert_account(&account()).expect("account");
        let folder = store
            .upsert_folder("a1", "INBOX", "INBOX", "/", SpecialFolder::Inbox, true)
            .expect("folder");
        // Root message mints its own thread.
        let root = headers("m1@x", "Hello", &[], None);
        let root_thread = compute_thread_id(&store, "a1", &root, "hello");
        store
            .upsert_message(&NewMessage {
                account_id: "a1".into(),
                folder_id: folder,
                uid: 1,
                message_id: "m1@x".into(),
                thread_id: root_thread.clone(),
                subject: "Hello".into(),
                subject_key: "hello".into(),
                ..Default::default()
            })
            .expect("message");
        // A reply with References adopts the root's thread.
        let reply = headers("m2@x", "Re: Hello", &["m1@x"], Some("m1@x"));
        assert_eq!(
            compute_thread_id(&store, "a1", &reply, "hello"),
            root_thread
        );
        // A message with no references but the same subject joins by subject.
        let cousin = headers("m3@x", "Re: Hello", &[], None);
        assert_eq!(
            compute_thread_id(&store, "a1", &cousin, "hello"),
            root_thread
        );
        // A different subject mints a new thread.
        let other = headers("m4@x", "Other", &[], None);
        assert_ne!(
            compute_thread_id(&store, "a1", &other, "other"),
            root_thread
        );
    }

    #[test]
    fn thread_ids_are_stable() {
        assert_eq!(new_thread_id("m:a@x"), new_thread_id("m:a@x"));
        assert_ne!(new_thread_id("m:a@x"), new_thread_id("m:b@x"));
        assert!(new_thread_id("m:a@x").starts_with("t_"));
    }
}
