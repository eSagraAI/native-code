//! SQLite persistence for the email cache. The database lives at
//! `<data>/email/email.db`, separate from the session store: email data has
//! its own lifecycle (wipe on account removal) and its own schema.
//! All functions take `&self`; the service serializes access with a mutex.
use super::types::{
    AccountStatus, AttachmentView, EmailAccount, FolderView, MessageDetail, MessageQuery,
    MessageSummary, RenderDoc, Rule, RuleActions, ServerConfig, SpecialFolder, TlsMode,
    FLAG_FLAGGED, FLAG_SEEN,
};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;
use std::sync::Arc;

pub const DB_FILE: &str = "email.db";

fn now_ms() -> i64 {
    crate::time::now_ms().min(i64::MAX as u64) as i64
}

fn sql<T>(result: rusqlite::Result<T>) -> Result<T, String> {
    result.map_err(|error| error.to_string())
}

/// A message row as inserted by the sync engine.
#[derive(Clone, Debug, Default)]
pub struct NewMessage {
    pub account_id: String,
    pub folder_id: i64,
    pub uid: u32,
    pub message_id: String,
    pub thread_id: String,
    pub subject: String,
    pub subject_key: String,
    pub from_name: String,
    pub from_addr: String,
    pub to_addrs: Vec<String>,
    pub cc_addrs: Vec<String>,
    pub date_ms: i64,
    pub preview: String,
    pub flags: u32,
    pub size: i64,
    pub has_attachments: bool,
    pub labels: Vec<String>,
    pub references: Vec<String>,
    pub in_reply_to: Option<String>,
}

/// An attachment row as inserted after a body fetch.
#[derive(Clone, Debug)]
pub struct NewAttachment {
    pub part_index: usize,
    pub filename: String,
    pub content_type: String,
    pub size: i64,
    pub cid: Option<String>,
}

pub struct EmailStore {
    conn: Connection,
    /// Parsed render models keyed by message id, so repeat reads of the same
    /// message never re-parse `body_doc_json`. Invalidated on body writes.
    /// `RefCell` is safe: the service serializes all store access with a
    /// mutex, so the store is only ever touched from one thread at a time.
    doc_cache: std::cell::RefCell<std::collections::HashMap<i64, Arc<RenderDoc>>>,
}

impl EmailStore {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let conn = Connection::open(path).map_err(|error| error.to_string())?;
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(|error| error.to_string())?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")
            .map_err(|error| error.to_string())?;
        let store = Self {
            conn,
            doc_cache: std::cell::RefCell::new(std::collections::HashMap::new()),
        };
        store.ensure_schema()?;
        Ok(store)
    }

    /// In-memory store for tests.
    #[cfg(test)]
    pub fn open_memory() -> Result<Self, String> {
        let conn = Connection::open_in_memory().map_err(|error| error.to_string())?;
        let store = Self {
            conn,
            doc_cache: std::cell::RefCell::new(std::collections::HashMap::new()),
        };
        store.ensure_schema()?;
        Ok(store)
    }

    fn ensure_schema(&self) -> Result<(), String> {
        sql(self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS email_accounts (
               id TEXT PRIMARY KEY,
               name TEXT NOT NULL,
               address TEXT NOT NULL,
               username TEXT NOT NULL,
               imap_host TEXT NOT NULL, imap_port INTEGER NOT NULL, imap_tls TEXT NOT NULL,
               smtp_host TEXT NOT NULL, smtp_port INTEGER NOT NULL, smtp_tls TEXT NOT NULL,
               vault_entry_id TEXT NOT NULL,
               created_ms INTEGER NOT NULL, updated_ms INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS email_folders (
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               account_id TEXT NOT NULL,
               name TEXT NOT NULL,
               path TEXT NOT NULL,
               delimiter TEXT NOT NULL DEFAULT '/',
               special TEXT NOT NULL DEFAULT 'custom',
               subscribed INTEGER NOT NULL DEFAULT 1,
               uid_validity INTEGER NOT NULL DEFAULT 0,
               uid_next INTEGER NOT NULL DEFAULT 0,
               unread INTEGER NOT NULL DEFAULT 0,
               total INTEGER NOT NULL DEFAULT 0,
               last_sync_ms INTEGER,
               UNIQUE(account_id, path)
             );
             CREATE TABLE IF NOT EXISTS email_messages (
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               account_id TEXT NOT NULL,
               folder_id INTEGER NOT NULL,
               uid INTEGER NOT NULL,
               message_id TEXT NOT NULL DEFAULT '',
               thread_id TEXT NOT NULL DEFAULT '',
               subject TEXT NOT NULL DEFAULT '',
               subject_key TEXT NOT NULL DEFAULT '',
               from_name TEXT NOT NULL DEFAULT '',
               from_addr TEXT NOT NULL DEFAULT '',
               to_json TEXT NOT NULL DEFAULT '[]',
               cc_json TEXT NOT NULL DEFAULT '[]',
               date_ms INTEGER NOT NULL DEFAULT 0,
               preview TEXT NOT NULL DEFAULT '',
               flags INTEGER NOT NULL DEFAULT 0,
               size INTEGER NOT NULL DEFAULT 0,
               has_attachments INTEGER NOT NULL DEFAULT 0,
               labels_json TEXT NOT NULL DEFAULT '[]',
               references_json TEXT NOT NULL DEFAULT '[]',
               in_reply_to TEXT,
               body_text TEXT,
               body_html TEXT,
               body_doc_json TEXT,
               body_fetched INTEGER NOT NULL DEFAULT 0,
               has_remote_images INTEGER NOT NULL DEFAULT 0,
               created_ms INTEGER NOT NULL,
               UNIQUE(account_id, folder_id, uid)
             );
             CREATE INDEX IF NOT EXISTS email_messages_folder_idx
               ON email_messages (account_id, folder_id, date_ms DESC, id DESC);
             CREATE INDEX IF NOT EXISTS email_messages_thread_idx
               ON email_messages (account_id, thread_id);
             CREATE INDEX IF NOT EXISTS email_messages_message_id_idx
               ON email_messages (account_id, message_id);
             CREATE INDEX IF NOT EXISTS email_messages_subject_idx
               ON email_messages (account_id, subject_key);
             CREATE TABLE IF NOT EXISTS email_attachments (
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               message_id INTEGER NOT NULL,
               part_index INTEGER NOT NULL DEFAULT 0,
               filename TEXT NOT NULL,
               content_type TEXT NOT NULL DEFAULT '',
               size INTEGER NOT NULL DEFAULT 0,
               cid TEXT,
               path TEXT,
               UNIQUE(message_id, part_index)
             );
             CREATE TABLE IF NOT EXISTS email_rules (
               id TEXT PRIMARY KEY,
               account_id TEXT,
               name TEXT NOT NULL,
               enabled INTEGER NOT NULL DEFAULT 1,
               match_from TEXT NOT NULL DEFAULT '',
               match_subject TEXT NOT NULL DEFAULT '',
               match_folder TEXT NOT NULL DEFAULT '',
               actions_json TEXT NOT NULL DEFAULT '{}',
               created_ms INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS email_meta (
               key TEXT PRIMARY KEY,
               value TEXT NOT NULL
             );",
        ))?;
        // Migrations for databases created by older versions.
        let subject_key_present: i64 = sql(self.conn.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('email_messages') WHERE name = 'subject_key'",
            [],
            |row| row.get(0),
        ))?;
        if subject_key_present == 0 {
            sql(self.conn.execute(
                "ALTER TABLE email_messages ADD COLUMN subject_key TEXT NOT NULL DEFAULT ''",
                [],
            ))?;
        }
        Ok(())
    }

    // ---- accounts ----

    pub fn upsert_account(&self, account: &EmailAccount) -> Result<(), String> {
        sql(self.conn.execute(
            "INSERT INTO email_accounts (id, name, address, username,
               imap_host, imap_port, imap_tls, smtp_host, smtp_port, smtp_tls,
               vault_entry_id, created_ms, updated_ms)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
             ON CONFLICT(id) DO UPDATE SET name=excluded.name, address=excluded.address,
               username=excluded.username, imap_host=excluded.imap_host,
               imap_port=excluded.imap_port, imap_tls=excluded.imap_tls,
               smtp_host=excluded.smtp_host, smtp_port=excluded.smtp_port,
               smtp_tls=excluded.smtp_tls, vault_entry_id=excluded.vault_entry_id,
               updated_ms=excluded.updated_ms",
            params![
                account.id,
                account.name,
                account.address,
                account.username,
                account.imap.host,
                account.imap.port,
                account.imap.tls.id(),
                account.smtp.host,
                account.smtp.port,
                account.smtp.tls.id(),
                account.vault_entry_id,
                account.created_ms,
                account.updated_ms,
            ],
        ))?;
        Ok(())
    }

    fn read_account(row: &rusqlite::Row) -> rusqlite::Result<EmailAccount> {
        Ok(EmailAccount {
            id: row.get(0)?,
            name: row.get(1)?,
            address: row.get(2)?,
            username: row.get(3)?,
            imap: ServerConfig {
                host: row.get(4)?,
                port: row.get(5)?,
                tls: TlsMode::from_id(&row.get::<_, String>(6)?).unwrap_or(TlsMode::Tls),
            },
            smtp: ServerConfig {
                host: row.get(7)?,
                port: row.get(8)?,
                tls: TlsMode::from_id(&row.get::<_, String>(9)?).unwrap_or(TlsMode::Tls),
            },
            vault_entry_id: row.get(10)?,
            created_ms: row.get(11)?,
            updated_ms: row.get(12)?,
        })
    }

    const ACCOUNT_COLS: &'static str =
        "id, name, address, username, imap_host, imap_port, imap_tls, smtp_host, smtp_port, smtp_tls, vault_entry_id, created_ms, updated_ms";

    pub fn list_accounts(&self) -> Result<Vec<EmailAccount>, String> {
        let mut stmt = sql(self.conn.prepare(&format!(
            "SELECT {} FROM email_accounts ORDER BY created_ms",
            Self::ACCOUNT_COLS
        )))?;
        let rows = sql(stmt.query_map([], Self::read_account))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(sql(row)?);
        }
        Ok(out)
    }

    pub fn get_account(&self, id: &str) -> Result<Option<EmailAccount>, String> {
        sql(self
            .conn
            .query_row(
                &format!(
                    "SELECT {} FROM email_accounts WHERE id=?1",
                    Self::ACCOUNT_COLS
                ),
                [id],
                Self::read_account,
            )
            .optional())
    }

    /// Removes the account and every row that belongs to it.
    pub fn delete_account(&self, id: &str) -> Result<(), String> {
        let folder_ids: Vec<i64> = {
            let mut stmt = sql(self
                .conn
                .prepare("SELECT id FROM email_folders WHERE account_id=?1"))?;
            let rows = sql(stmt.query_map([id], |row| row.get(0)))?;
            let mut ids = Vec::new();
            for row in rows {
                ids.push(sql(row)?);
            }
            ids
        };
        for folder_id in folder_ids {
            sql(self.conn.execute(
                "DELETE FROM email_attachments WHERE message_id IN (SELECT id FROM email_messages WHERE folder_id=?1)",
                [folder_id],
            ))?;
        }
        sql(self
            .conn
            .execute("DELETE FROM email_messages WHERE account_id=?1", [id]))?;
        sql(self
            .conn
            .execute("DELETE FROM email_folders WHERE account_id=?1", [id]))?;
        sql(self
            .conn
            .execute("DELETE FROM email_accounts WHERE id=?1", [id]))?;
        sql(self
            .conn
            .execute("DELETE FROM email_rules WHERE account_id=?1", [id]))?;
        sql(self.conn.execute(
            "DELETE FROM email_meta WHERE key LIKE ?1",
            [format!("%:{id}")],
        ))?;
        Ok(())
    }

    // ---- folders ----

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_folder(
        &self,
        account_id: &str,
        name: &str,
        path: &str,
        delimiter: &str,
        special: SpecialFolder,
        subscribed: bool,
    ) -> Result<i64, String> {
        sql(self.conn.execute(
            "INSERT INTO email_folders (account_id, name, path, delimiter, special, subscribed)
             VALUES (?1,?2,?3,?4,?5,?6)
             ON CONFLICT(account_id, path) DO UPDATE SET name=excluded.name,
               delimiter=excluded.delimiter, special=excluded.special,
               subscribed=excluded.subscribed",
            params![account_id, name, path, delimiter, special.id(), subscribed],
        ))?;
        sql(self.conn.query_row(
            "SELECT id FROM email_folders WHERE account_id=?1 AND path=?2",
            params![account_id, path],
            |row| row.get(0),
        ))
    }

    fn read_folder(row: &rusqlite::Row) -> rusqlite::Result<FolderView> {
        Ok(FolderView {
            id: row.get(0)?,
            account_id: row.get(1)?,
            name: row.get(2)?,
            path: row.get(3)?,
            special: SpecialFolder::from_id(&row.get::<_, String>(4)?),
            unread: row.get(5)?,
            total: row.get(6)?,
            subscribed: row.get::<_, i64>(7)? != 0,
        })
    }

    const FOLDER_COLS: &'static str =
        "id, account_id, name, path, special, unread, total, subscribed";

    pub fn list_folders(&self, account_id: &str) -> Result<Vec<FolderView>, String> {
        let mut stmt = sql(self.conn.prepare(&format!(
            "SELECT {} FROM email_folders WHERE account_id=?1
             ORDER BY CASE special
               WHEN 'inbox' THEN 0 WHEN 'sent' THEN 1 WHEN 'drafts' THEN 2
               WHEN 'archive' THEN 3 WHEN 'spam' THEN 4 WHEN 'trash' THEN 5 ELSE 6 END,
               path",
            Self::FOLDER_COLS
        )))?;
        let rows = sql(stmt.query_map([account_id], Self::read_folder))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(sql(row)?);
        }
        Ok(out)
    }

    pub fn get_folder(&self, id: i64) -> Result<Option<FolderView>, String> {
        sql(self
            .conn
            .query_row(
                &format!(
                    "SELECT {} FROM email_folders WHERE id=?1",
                    Self::FOLDER_COLS
                ),
                [id],
                Self::read_folder,
            )
            .optional())
    }

    pub fn folder_by_path(
        &self,
        account_id: &str,
        path: &str,
    ) -> Result<Option<FolderView>, String> {
        sql(self
            .conn
            .query_row(
                &format!(
                    "SELECT {} FROM email_folders WHERE account_id=?1 AND path=?2",
                    Self::FOLDER_COLS
                ),
                params![account_id, path],
                Self::read_folder,
            )
            .optional())
    }

    pub fn folder_sync_state(&self, folder_id: i64) -> Result<Option<(u32, u32)>, String> {
        sql(self
            .conn
            .query_row(
                "SELECT uid_validity, uid_next FROM email_folders WHERE id=?1",
                [folder_id],
                |row| Ok((row.get::<_, i64>(0)? as u32, row.get::<_, i64>(1)? as u32)),
            )
            .optional())
    }

    pub fn update_folder_sync(
        &self,
        folder_id: i64,
        uid_validity: u32,
        uid_next: u32,
    ) -> Result<(), String> {
        sql(self.conn.execute(
            "UPDATE email_folders SET uid_validity=?2, uid_next=?3, last_sync_ms=?4 WHERE id=?1",
            params![folder_id, uid_validity, uid_next, now_ms()],
        ))?;
        Ok(())
    }

    /// Recomputes the unread/total counters from the message rows.
    pub fn refresh_folder_counters(&self, folder_id: i64) -> Result<(), String> {
        sql(self.conn.execute(
            "UPDATE email_folders SET
               total=(SELECT COUNT(*) FROM email_messages WHERE folder_id=?1),
               unread=(SELECT COUNT(*) FROM email_messages WHERE folder_id=?1 AND (flags & 1)=0)
             WHERE id=?1",
            [folder_id],
        ))?;
        Ok(())
    }

    pub fn clear_folder_messages(&self, folder_id: i64) -> Result<(), String> {
        sql(self.conn.execute(
            "DELETE FROM email_attachments WHERE message_id IN (SELECT id FROM email_messages WHERE folder_id=?1)",
            [folder_id],
        ))?;
        sql(self
            .conn
            .execute("DELETE FROM email_messages WHERE folder_id=?1", [folder_id]))?;
        self.refresh_folder_counters(folder_id)
    }

    /// Drops cached rows of a folder whose UID is no longer present on the
    /// server (the message was moved, expunged or deleted elsewhere). Local
    /// drafts/sent copies with pending UIDs are kept: they never exist on the
    /// server yet. Returns how many rows were removed.
    pub fn prune_messages(
        &self,
        folder_id: i64,
        keep_uids: &std::collections::HashSet<u32>,
    ) -> Result<usize, String> {
        let mut stmt = sql(self
            .conn
            .prepare("SELECT id, uid FROM email_messages WHERE folder_id=?1"))?;
        let rows = sql(stmt.query_map([folder_id], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)? as u32))
        }))?;
        let mut stale = Vec::new();
        for row in rows {
            let (id, uid) = sql(row)?;
            if !EmailStore::is_pending_uid(uid) && !keep_uids.contains(&uid) {
                stale.push(id);
            }
        }
        drop(stmt);
        if stale.is_empty() {
            return Ok(0);
        }
        // One transaction and chunked bulk DELETEs instead of one round-trip
        // per message: a Gmail folder can prune hundreds of rows at once.
        let tx = sql(self.conn.unchecked_transaction())?;
        for chunk in stale.chunks(500) {
            let placeholders = vec!["?"; chunk.len()].join(",");
            sql(tx.execute(
                &format!("DELETE FROM email_attachments WHERE message_id IN ({placeholders})"),
                rusqlite::params_from_iter(chunk.iter()),
            ))?;
            sql(tx.execute(
                &format!("DELETE FROM email_messages WHERE id IN ({placeholders})"),
                rusqlite::params_from_iter(chunk.iter()),
            ))?;
        }
        sql(tx.commit())?;
        {
            let mut cache = self.doc_cache.borrow_mut();
            for id in &stale {
                cache.remove(id);
            }
        }
        self.refresh_folder_counters(folder_id)?;
        Ok(stale.len())
    }

    /// Deletes folders that no longer exist on the server.
    pub fn prune_folders(&self, account_id: &str, keep_paths: &[String]) -> Result<(), String> {
        let existing = self.list_folders(account_id)?;
        for folder in existing {
            if !keep_paths.iter().any(|path| path == &folder.path) {
                self.clear_folder_messages(folder.id)?;
                sql(self
                    .conn
                    .execute("DELETE FROM email_folders WHERE id=?1", [folder.id]))?;
            }
        }
        Ok(())
    }

    // ---- messages ----

    /// Inserts or updates a message header row. Body columns are preserved on
    /// conflict so a re-sync never drops a fetched body.
    pub fn upsert_message(&self, message: &NewMessage) -> Result<i64, String> {
        let to_json = serde_json::to_string(&message.to_addrs).unwrap_or_else(|_| "[]".into());
        let cc_json = serde_json::to_string(&message.cc_addrs).unwrap_or_else(|_| "[]".into());
        let labels_json = serde_json::to_string(&message.labels).unwrap_or_else(|_| "[]".into());
        let references_json =
            serde_json::to_string(&message.references).unwrap_or_else(|_| "[]".into());
        sql(self.conn.execute(
            "INSERT INTO email_messages (account_id, folder_id, uid, message_id, thread_id,
               subject, subject_key, from_name, from_addr, to_json, cc_json, date_ms, preview, flags, size,
               has_attachments, labels_json, references_json, in_reply_to, created_ms)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20)
             ON CONFLICT(account_id, folder_id, uid) DO UPDATE SET
               message_id=excluded.message_id, thread_id=excluded.thread_id,
               subject=excluded.subject, subject_key=excluded.subject_key,
               from_name=excluded.from_name,
               from_addr=excluded.from_addr, to_json=excluded.to_json,
               cc_json=excluded.cc_json, date_ms=excluded.date_ms,
               preview=excluded.preview, flags=excluded.flags, size=excluded.size,
               has_attachments=excluded.has_attachments, labels_json=excluded.labels_json,
               references_json=excluded.references_json, in_reply_to=excluded.in_reply_to",
            params![
                message.account_id,
                message.folder_id,
                message.uid,
                message.message_id,
                message.thread_id,
                message.subject,
                message.subject_key,
                message.from_name,
                message.from_addr,
                to_json,
                cc_json,
                message.date_ms,
                message.preview,
                message.flags,
                message.size,
                message.has_attachments,
                labels_json,
                references_json,
                message.in_reply_to,
                now_ms(),
            ],
        ))?;
        sql(self.conn.query_row(
            "SELECT id FROM email_messages WHERE account_id=?1 AND folder_id=?2 AND uid=?3",
            params![message.account_id, message.folder_id, message.uid],
            |row| row.get(0),
        ))
    }

    pub fn message_id_by_uid(
        &self,
        account_id: &str,
        folder_id: i64,
        uid: u32,
    ) -> Result<Option<i64>, String> {
        sql(self
            .conn
            .query_row(
                "SELECT id FROM email_messages WHERE account_id=?1 AND folder_id=?2 AND uid=?3",
                params![account_id, folder_id, uid],
                |row| row.get(0),
            )
            .optional())
    }

    fn read_summary(row: &rusqlite::Row) -> rusqlite::Result<MessageSummary> {
        let to_json: String = row.get(9)?;
        let labels_json: String = row.get(15)?;
        Ok(MessageSummary {
            id: row.get(0)?,
            account_id: row.get(1)?,
            folder_id: row.get(2)?,
            folder_name: row.get(3)?,
            uid: row.get::<_, i64>(4)? as u32,
            thread_id: row.get(5)?,
            subject: row.get(6)?,
            from_name: row.get(7)?,
            from_addr: row.get(8)?,
            to_addrs: serde_json::from_str(&to_json).unwrap_or_default(),
            date_ms: row.get(10)?,
            preview: row.get(11)?,
            flags: row.get::<_, i64>(12)? as u32,
            has_attachments: row.get::<_, i64>(13)? != 0,
            size: row.get(14)?,
            labels: serde_json::from_str(&labels_json).unwrap_or_default(),
        })
    }

    const SUMMARY_COLS: &'static str =
        "m.id, m.account_id, m.folder_id, f.name, m.uid, m.thread_id, m.subject,
         m.from_name, m.from_addr, m.to_json, m.date_ms, m.preview, m.flags,
         m.has_attachments, m.size, m.labels_json";

    fn query_where(query: &MessageQuery) -> (String, Vec<rusqlite::types::Value>) {
        let mut clauses: Vec<String> = Vec::new();
        let mut values: Vec<rusqlite::types::Value> = Vec::new();
        let mut push = |clause: String, value: rusqlite::types::Value| {
            values.push(value);
            clauses.push(clause.replace('?', &format!("?{}", values.len())));
        };
        if let Some(account_id) = &query.account_id {
            push("m.account_id=?".into(), account_id.clone().into());
        }
        if let Some(folder_id) = query.folder_id {
            push("m.folder_id=?".into(), folder_id.into());
        }
        if let Some(special) = query.folder_special {
            push(
                "f.special=?".into(),
                rusqlite::types::Value::Text(special.id().to_owned()),
            );
        }
        if query.unread_only {
            clauses.push(format!("(m.flags & {})=0", FLAG_SEEN));
        }
        if query.flagged_only {
            clauses.push(format!("(m.flags & {})!=0", FLAG_FLAGGED));
        }
        if let Some(text) = &query.query {
            let pattern = format!("%{}%", escape_like(text));
            values.push(pattern.clone().into());
            let a = values.len();
            values.push(pattern.clone().into());
            let b = values.len();
            values.push(pattern.clone().into());
            let c = values.len();
            values.push(pattern.into());
            let d = values.len();
            clauses.push(format!(
                "(m.subject LIKE ?{a} ESCAPE '\\' OR m.from_name LIKE ?{b} ESCAPE '\\' OR m.from_addr LIKE ?{c} ESCAPE '\\' OR m.preview LIKE ?{d} ESCAPE '\\')"
            ));
        }
        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", clauses.join(" AND "))
        };
        (where_sql, values)
    }

    /// Lists message summaries, newest first.
    pub fn list_messages(&self, query: &MessageQuery) -> Result<Vec<MessageSummary>, String> {
        let (where_sql, values) = Self::query_where(query);
        let limit = query.limit.clamp(1, 500);
        let sql_text = format!(
            "SELECT {} FROM email_messages m JOIN email_folders f ON f.id=m.folder_id
             {where_sql} ORDER BY m.date_ms DESC, m.id DESC LIMIT {limit} OFFSET {}",
            Self::SUMMARY_COLS,
            query.offset
        );
        let mut stmt = sql(self.conn.prepare(&sql_text))?;
        let rows = sql(stmt.query_map(
            rusqlite::params_from_iter(values.iter()),
            Self::read_summary,
        ))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(sql(row)?);
        }
        Ok(out)
    }

    pub fn count_messages(&self, query: &MessageQuery) -> Result<i64, String> {
        let (where_sql, values) = Self::query_where(query);
        let sql_text = format!(
            "SELECT COUNT(*) FROM email_messages m JOIN email_folders f ON f.id=m.folder_id {where_sql}"
        );
        sql(self.conn.query_row(
            &sql_text,
            rusqlite::params_from_iter(values.iter()),
            |row| row.get(0),
        ))
    }

    pub fn get_summary(&self, id: i64) -> Result<Option<MessageSummary>, String> {
        sql(self
            .conn
            .query_row(
                &format!(
                    "SELECT {} FROM email_messages m JOIN email_folders f ON f.id=m.folder_id WHERE m.id=?1",
                    Self::SUMMARY_COLS
                ),
                [id],
                Self::read_summary,
            )
            .optional())
    }

    /// The full reading-pane detail in one round trip: summary columns and
    /// body columns come from a single JOINed query, attachments from a
    /// second. The parsed `RenderDoc` is cached per message id so repeat
    /// opens never re-parse the JSON.
    pub fn get_detail(&self, id: i64) -> Result<Option<MessageDetail>, String> {
        let row = sql(self
            .conn
            .query_row(
                &format!(
                    "SELECT {}, m.cc_json, m.message_id, m.in_reply_to, m.references_json,
                            m.body_text, m.body_html, m.body_doc_json, m.body_fetched,
                            m.has_remote_images
                     FROM email_messages m JOIN email_folders f ON f.id=m.folder_id
                     WHERE m.id=?1",
                    Self::SUMMARY_COLS
                ),
                [id],
                |row| {
                    let summary = Self::read_summary(row)?;
                    Ok((
                        summary,
                        row.get::<_, String>(16)?,
                        row.get::<_, String>(17)?,
                        row.get::<_, Option<String>>(18)?,
                        row.get::<_, String>(19)?,
                        row.get::<_, Option<String>>(20)?,
                        row.get::<_, Option<String>>(21)?,
                        row.get::<_, Option<String>>(22)?,
                        row.get::<_, i64>(23)?,
                        row.get::<_, i64>(24)?,
                    ))
                },
            )
            .optional())?;
        let Some((
            summary,
            cc_json,
            message_id,
            in_reply_to,
            references_json,
            body_text,
            body_html,
            body_doc_json,
            body_fetched,
            has_remote_images,
        )) = row
        else {
            return Ok(None);
        };
        let body_doc = body_doc_json.as_deref().and_then(|raw| {
            let mut cache = self.doc_cache.borrow_mut();
            // Bound the cache: evict everything when it grows past 256
            // entries (a reading session rarely revisits that many).
            if cache.len() >= 256 {
                cache.clear();
            }
            if let Some(cached) = cache.get(&id) {
                return Some(cached.clone());
            }
            let parsed = serde_json::from_str::<RenderDoc>(raw).ok().map(Arc::new)?;
            cache.insert(id, parsed.clone());
            Some(parsed)
        });
        // Drop the cache entry when the stored JSON changed under us.
        if body_doc.is_none() {
            self.doc_cache.borrow_mut().remove(&id);
        }
        let attachments = self.list_attachments(id)?;
        Ok(Some(MessageDetail {
            summary,
            cc_addrs: serde_json::from_str(&cc_json).unwrap_or_default(),
            message_id,
            in_reply_to,
            references: serde_json::from_str(&references_json).unwrap_or_default(),
            body_text,
            body_html,
            body_doc: body_doc.map(|doc| (*doc).clone()),
            body_pending: body_fetched == 0,
            has_remote_images: has_remote_images != 0,
            attachments,
        }))
    }

    pub fn update_flags(&self, id: i64, flags: u32) -> Result<(), String> {
        sql(self.conn.execute(
            "UPDATE email_messages SET flags=?2 WHERE id=?1",
            params![id, flags],
        ))?;
        Ok(())
    }

    pub fn flags_of(&self, id: i64) -> Result<Option<u32>, String> {
        sql(self
            .conn
            .query_row(
                "SELECT flags FROM email_messages WHERE id=?1",
                [id],
                |row| row.get::<_, i64>(0).map(|flags| flags as u32),
            )
            .optional())
    }

    /// Stores a fetched body: plain text, sanitized HTML and the render model.
    pub fn set_body(
        &self,
        id: i64,
        body_text: Option<&str>,
        body_html: Option<&str>,
        body_doc: Option<&RenderDoc>,
        has_remote_images: bool,
    ) -> Result<(), String> {
        let doc_json = body_doc
            .map(serde_json::to_string)
            .transpose()
            .map_err(|error| error.to_string())?;
        sql(self.conn.execute(
            "UPDATE email_messages SET body_text=?2, body_html=?3, body_doc_json=?4,
               body_fetched=1, has_remote_images=?5 WHERE id=?1",
            params![id, body_text, body_html, doc_json, has_remote_images],
        ))?;
        self.doc_cache.borrow_mut().remove(&id);
        if let Some(doc) = body_doc {
            self.doc_cache
                .borrow_mut()
                .insert(id, Arc::new(doc.clone()));
        }
        Ok(())
    }

    pub fn set_preview(&self, id: i64, preview: &str) -> Result<(), String> {
        sql(self.conn.execute(
            "UPDATE email_messages SET preview=?2 WHERE id=?1",
            params![id, preview],
        ))?;
        Ok(())
    }

    /// Updates only the stored render model (after remote images resolve).
    pub fn set_body_doc(&self, id: i64, doc: &RenderDoc) -> Result<(), String> {
        let doc_json = serde_json::to_string(doc).map_err(|error| error.to_string())?;
        sql(self.conn.execute(
            "UPDATE email_messages SET body_doc_json=?2 WHERE id=?1",
            params![id, doc_json],
        ))?;
        self.doc_cache
            .borrow_mut()
            .insert(id, Arc::new(doc.clone()));
        Ok(())
    }

    /// Updates the attachment indicator once the body was parsed.
    pub fn set_has_attachments(&self, id: i64, has_attachments: bool) -> Result<(), String> {
        sql(self.conn.execute(
            "UPDATE email_messages SET has_attachments=?2 WHERE id=?1",
            params![id, has_attachments],
        ))?;
        Ok(())
    }

    /// UID base for local-only rows (drafts saved offline, sent copies
    /// pending their first sync). Server UIDs never reach this range in
    /// practice; sync deletes these rows once the real row arrives.
    pub const PENDING_UID_BASE: u32 = 0x7FFF_0000;

    pub fn is_pending_uid(uid: u32) -> bool {
        uid >= Self::PENDING_UID_BASE
    }

    /// Removes local-only rows whose Message-ID now exists on the server.
    pub fn delete_pending_duplicates(
        &self,
        account_id: &str,
        folder_id: i64,
        message_id: &str,
    ) -> Result<(), String> {
        if message_id.is_empty() {
            return Ok(());
        }
        sql(self.conn.execute(
            "DELETE FROM email_messages WHERE account_id=?1 AND folder_id=?2 AND message_id=?3 AND uid>=?4",
            params![account_id, folder_id, message_id, Self::PENDING_UID_BASE],
        ))?;
        Ok(())
    }

    pub fn add_label(&self, id: i64, label: &str) -> Result<(), String> {
        let Some(summary) = self.get_summary(id)? else {
            return Ok(());
        };
        let mut labels = summary.labels;
        if !labels.iter().any(|existing| existing == label) {
            labels.push(label.to_owned());
            let labels_json = serde_json::to_string(&labels).unwrap_or_else(|_| "[]".into());
            sql(self.conn.execute(
                "UPDATE email_messages SET labels_json=?2 WHERE id=?1",
                params![id, labels_json],
            ))?;
        }
        Ok(())
    }

    /// Moves a message to another folder locally (the server move happens in
    /// the sync/client layer).
    pub fn move_message(&self, id: i64, target_folder_id: i64, new_uid: u32) -> Result<(), String> {
        sql(self.conn.execute(
            "UPDATE email_messages SET folder_id=?2, uid=?3 WHERE id=?1",
            params![id, target_folder_id, new_uid],
        ))?;
        Ok(())
    }

    pub fn delete_message(&self, id: i64) -> Result<(), String> {
        sql(self
            .conn
            .execute("DELETE FROM email_attachments WHERE message_id=?1", [id]))?;
        sql(self
            .conn
            .execute("DELETE FROM email_messages WHERE id=?1", [id]))?;
        self.doc_cache.borrow_mut().remove(&id);
        Ok(())
    }

    /// Finds the thread id of an existing message with this Message-ID.
    pub fn find_thread_by_message_id(
        &self,
        account_id: &str,
        message_id: &str,
    ) -> Result<Option<String>, String> {
        if message_id.is_empty() {
            return Ok(None);
        }
        sql(self
            .conn
            .query_row(
                "SELECT thread_id FROM email_messages WHERE account_id=?1 AND message_id=?2
                 ORDER BY id LIMIT 1",
                params![account_id, message_id],
                |row| row.get(0),
            )
            .optional())
    }

    /// Finds an existing thread by normalized subject (subject threading
    /// fallback for messages without references).
    pub fn find_thread_by_subject(
        &self,
        account_id: &str,
        normalized_subject: &str,
    ) -> Result<Option<String>, String> {
        if normalized_subject.is_empty() {
            return Ok(None);
        }
        sql(self
            .conn
            .query_row(
                "SELECT thread_id FROM email_messages WHERE account_id=?1 AND subject_key=?2
                 ORDER BY id LIMIT 1",
                params![account_id, normalized_subject],
                |row| row.get(0),
            )
            .optional())
    }

    pub fn thread_message_count(&self, account_id: &str, thread_id: &str) -> Result<i64, String> {
        sql(self.conn.query_row(
            "SELECT COUNT(*) FROM email_messages WHERE account_id=?1 AND thread_id=?2",
            params![account_id, thread_id],
            |row| row.get(0),
        ))
    }

    // ---- attachments ----

    pub fn replace_attachments(
        &self,
        message_id: i64,
        attachments: &[NewAttachment],
    ) -> Result<(), String> {
        sql(self.conn.execute(
            "DELETE FROM email_attachments WHERE message_id=?1",
            [message_id],
        ))?;
        for attachment in attachments {
            sql(self.conn.execute(
                "INSERT INTO email_attachments (message_id, part_index, filename, content_type, size, cid)
                 VALUES (?1,?2,?3,?4,?5,?6)",
                params![
                    message_id,
                    attachment.part_index as i64,
                    attachment.filename,
                    attachment.content_type,
                    attachment.size,
                    attachment.cid,
                ],
            ))?;
        }
        Ok(())
    }

    fn read_attachment(row: &rusqlite::Row) -> rusqlite::Result<AttachmentView> {
        let path: Option<String> = row.get(6)?;
        Ok(AttachmentView {
            id: row.get(0)?,
            message_id: row.get(1)?,
            filename: row.get(2)?,
            content_type: row.get(3)?,
            size: row.get(4)?,
            cid: row.get(5)?,
            downloaded: path.is_some(),
        })
    }

    pub fn list_attachments(&self, message_id: i64) -> Result<Vec<AttachmentView>, String> {
        let mut stmt = sql(self.conn.prepare(
            "SELECT id, message_id, filename, content_type, size, cid, path
             FROM email_attachments WHERE message_id=?1 ORDER BY part_index",
        ))?;
        let rows = sql(stmt.query_map([message_id], Self::read_attachment))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(sql(row)?);
        }
        Ok(out)
    }

    pub fn get_attachment(&self, id: i64) -> Result<Option<AttachmentView>, String> {
        sql(self
            .conn
            .query_row(
                "SELECT id, message_id, filename, content_type, size, cid, path
                 FROM email_attachments WHERE id=?1",
                [id],
                Self::read_attachment,
            )
            .optional())
    }

    pub fn attachment_path(&self, id: i64) -> Result<Option<String>, String> {
        sql(self
            .conn
            .query_row(
                "SELECT path FROM email_attachments WHERE id=?1",
                [id],
                |row| row.get(0),
            )
            .optional())
        .map(|opt| opt.flatten())
    }

    pub fn set_attachment_path(&self, id: i64, path: &str) -> Result<(), String> {
        sql(self.conn.execute(
            "UPDATE email_attachments SET path=?2 WHERE id=?1",
            params![id, path],
        ))?;
        Ok(())
    }

    /// Attachment bytes are kept in a side table only until downloaded; the
    /// raw part bytes live in the message fetch, so downloads re-fetch.
    pub fn attachment_part_index(&self, id: i64) -> Result<Option<usize>, String> {
        sql(self
            .conn
            .query_row(
                "SELECT part_index FROM email_attachments WHERE id=?1",
                [id],
                |row| row.get::<_, i64>(0).map(|index| index as usize),
            )
            .optional())
    }

    // ---- rules ----

    pub fn upsert_rule(&self, rule: &Rule) -> Result<(), String> {
        let actions_json = serde_json::to_string(&rule.actions).unwrap_or_else(|_| "{}".into());
        sql(self.conn.execute(
            "INSERT INTO email_rules (id, account_id, name, enabled, match_from, match_subject, match_folder, actions_json, created_ms)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)
             ON CONFLICT(id) DO UPDATE SET account_id=excluded.account_id, name=excluded.name,
               enabled=excluded.enabled, match_from=excluded.match_from,
               match_subject=excluded.match_subject, match_folder=excluded.match_folder,
               actions_json=excluded.actions_json",
            params![
                rule.id,
                rule.account_id,
                rule.name,
                rule.enabled,
                rule.match_from,
                rule.match_subject,
                rule.match_folder,
                actions_json,
                rule.created_ms,
            ],
        ))?;
        Ok(())
    }

    fn read_rule(row: &rusqlite::Row) -> rusqlite::Result<Rule> {
        let actions_json: String = row.get(7)?;
        Ok(Rule {
            id: row.get(0)?,
            account_id: row.get(1)?,
            name: row.get(2)?,
            enabled: row.get::<_, i64>(3)? != 0,
            match_from: row.get(4)?,
            match_subject: row.get(5)?,
            match_folder: row.get(6)?,
            actions: serde_json::from_str::<RuleActions>(&actions_json).unwrap_or_default(),
            created_ms: row.get(8)?,
        })
    }

    pub fn list_rules(&self, account_id: Option<&str>) -> Result<Vec<Rule>, String> {
        let mut stmt = sql(self.conn.prepare(
            "SELECT id, account_id, name, enabled, match_from, match_subject, match_folder, actions_json, created_ms
             FROM email_rules ORDER BY created_ms",
        ))?;
        let rows = sql(stmt.query_map([], Self::read_rule))?;
        let mut out = Vec::new();
        for row in rows {
            let rule = sql(row)?;
            if account_id.is_none_or(|id| rule.account_id.as_deref().is_none_or(|own| own == id)) {
                out.push(rule);
            }
        }
        Ok(out)
    }

    pub fn delete_rule(&self, id: &str) -> Result<bool, String> {
        let changed = sql(self
            .conn
            .execute("DELETE FROM email_rules WHERE id=?1", [id]))?;
        Ok(changed > 0)
    }

    // ---- meta ----

    pub fn set_meta(&self, key: &str, value: &str) -> Result<(), String> {
        sql(self.conn.execute(
            "INSERT INTO email_meta (key, value) VALUES (?1,?2)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        ))?;
        Ok(())
    }

    pub fn get_meta(&self, key: &str) -> Result<Option<String>, String> {
        sql(self
            .conn
            .query_row("SELECT value FROM email_meta WHERE key=?1", [key], |row| {
                row.get(0)
            })
            .optional())
        .map(|opt| opt.flatten())
    }

    /// Batch meta read for keys that share a prefix (e.g. all
    /// `show_images:<account>:` entries at once).
    pub fn get_meta_by_prefix(&self, prefix: &str) -> Result<Vec<(String, String)>, String> {
        let pattern = format!("{}%", escape_like(prefix));
        let mut stmt = sql(self
            .conn
            .prepare("SELECT key, value FROM email_meta WHERE key LIKE ?1 ESCAPE '\\'"))?;
        let rows = sql(stmt.query_map([pattern], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        }))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(sql(row)?);
        }
        Ok(out)
    }

    /// Unread total for one account, excluding Trash, Spam and Drafts like
    /// the account status rows do.
    /// Counts one row per distinct message rather than summing folder
    /// counters: Gmail exposes the same message under INBOX, labels and All
    /// Mail, and summing per-folder totals multiplied the badge.
    const DISTINCT_UNREAD_EXPR: &'static str =
        "COUNT(DISTINCT CASE WHEN m.message_id != '' THEN 'm:' || m.account_id || ':' || m.message_id ELSE 'r:' || m.id END)";

    /// Distinct unread messages of one account in folders that count toward
    /// the badge (Trash, Spam and Drafts excluded).
    pub fn unread_total_for(&self, account_id: &str) -> Result<i64, String> {
        let total = sql(self.conn.query_row(
            &format!(
                "SELECT {} FROM email_messages m JOIN email_folders f ON f.id=m.folder_id
                 WHERE m.account_id=?1 AND f.special NOT IN ('trash', 'spam', 'drafts')
                   AND (m.flags & 1)=0",
                Self::DISTINCT_UNREAD_EXPR
            ),
            [account_id],
            |row| row.get(0),
        ))?;
        Ok(total)
    }

    /// Unread total across every account, with the same folder exclusions
    /// and message deduplication as [`EmailStore::unread_total_for`]. Used by
    /// the navigation badge.
    pub fn total_unread(&self) -> Result<i64, String> {
        let total = sql(self.conn.query_row(
            &format!(
                "SELECT {} FROM email_messages m JOIN email_folders f ON f.id=m.folder_id
                 WHERE f.special NOT IN ('trash', 'spam', 'drafts') AND (m.flags & 1)=0",
                Self::DISTINCT_UNREAD_EXPR
            ),
            [],
            |row| row.get(0),
        ))?;
        Ok(total)
    }

    /// Account rows plus runtime status for the UI. Batched: one query for
    /// accounts, one for per-account unread totals, one for all meta rows —
    /// no per-account round trips.
    pub fn account_statuses(
        &self,
        syncing: &std::collections::HashMap<String, bool>,
    ) -> Result<Vec<AccountStatus>, String> {
        let accounts = self.list_accounts()?;
        if accounts.is_empty() {
            return Ok(Vec::new());
        }
        // One grouped query for unread totals across all accounts, excluding
        // trash/spam/drafts folders like the old per-account loop did.
        let mut unread_by_account: std::collections::HashMap<String, i64> =
            std::collections::HashMap::new();
        {
            let mut stmt = sql(self.conn.prepare(&format!(
                "SELECT f.account_id, {}
                 FROM email_messages m JOIN email_folders f ON f.id=m.folder_id
                 WHERE f.special NOT IN ('trash', 'spam', 'drafts') AND (m.flags & 1)=0
                 GROUP BY f.account_id",
                Self::DISTINCT_UNREAD_EXPR
            )))?;
            let rows = sql(stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            }))?;
            for row in rows {
                let (account_id, total) = sql(row)?;
                unread_by_account.insert(account_id, total);
            }
        }
        // One query for every meta row the statuses need.
        let mut meta: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        {
            let mut stmt = sql(self
                .conn
                .prepare("SELECT key, value FROM email_meta WHERE key LIKE 'last!_%' ESCAPE '!'"))?;
            let rows = sql(stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            }))?;
            for row in rows {
                let (key, value) = sql(row)?;
                meta.insert(key, value);
            }
        }
        let out = accounts
            .into_iter()
            .map(|account| {
                let last_sync_ms = meta
                    .get(&format!("last_sync:{}", account.id))
                    .and_then(|value| value.parse::<i64>().ok());
                let last_error = meta
                    .get(&format!("last_error:{}", account.id))
                    .filter(|value| !value.is_empty())
                    .cloned();
                AccountStatus {
                    syncing: syncing.get(&account.id).copied().unwrap_or(false),
                    unread_total: unread_by_account.get(&account.id).copied().unwrap_or(0),
                    account,
                    last_sync_ms,
                    last_error,
                }
            })
            .collect();
        Ok(out)
    }
}

fn escape_like(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::email::types::{FLAG_FLAGGED, FLAG_SEEN};

    fn account(id: &str) -> EmailAccount {
        EmailAccount {
            id: id.into(),
            name: "Work".into(),
            address: "user@example.com".into(),
            username: "user@example.com".into(),
            imap: ServerConfig::new("imap.example.com", 993, TlsMode::Tls),
            smtp: ServerConfig::new("smtp.example.com", 465, TlsMode::Tls),
            vault_entry_id: "ent_1".into(),
            created_ms: 1,
            updated_ms: 1,
        }
    }

    fn message(
        account_id: &str,
        folder_id: i64,
        uid: u32,
        subject: &str,
        flags: u32,
    ) -> NewMessage {
        NewMessage {
            account_id: account_id.into(),
            folder_id,
            uid,
            message_id: format!("m{uid}@example.com"),
            thread_id: format!("t{uid}"),
            subject: subject.into(),
            from_name: "Alice".into(),
            from_addr: "alice@example.com".into(),
            to_addrs: vec!["user@example.com".into()],
            date_ms: 1_000 + i64::from(uid),
            preview: format!("preview {uid}"),
            flags,
            ..Default::default()
        }
    }

    #[test]
    fn account_crud() {
        let store = EmailStore::open_memory().expect("store");
        store.upsert_account(&account("a1")).expect("upsert");
        store.upsert_account(&account("a2")).expect("upsert");
        assert_eq!(store.list_accounts().expect("list").len(), 2);
        let found = store.get_account("a1").expect("get").expect("present");
        assert_eq!(found.imap.host, "imap.example.com");
        store.delete_account("a1").expect("delete");
        assert_eq!(store.list_accounts().expect("list").len(), 1);
        assert!(store.get_account("a1").expect("get").is_none());
    }

    #[test]
    fn folders_and_counters() {
        let store = EmailStore::open_memory().expect("store");
        store.upsert_account(&account("a1")).expect("upsert");
        let inbox = store
            .upsert_folder("a1", "INBOX", "INBOX", "/", SpecialFolder::Inbox, true)
            .expect("folder");
        let archive = store
            .upsert_folder(
                "a1",
                "Archive",
                "Archive",
                "/",
                SpecialFolder::Archive,
                true,
            )
            .expect("folder");
        // Upsert is idempotent on (account, path).
        let again = store
            .upsert_folder("a1", "INBOX", "INBOX", "/", SpecialFolder::Inbox, true)
            .expect("folder");
        assert_eq!(inbox, again);
        store
            .upsert_message(&message("a1", inbox, 1, "one", 0))
            .expect("msg");
        store
            .upsert_message(&message("a1", inbox, 2, "two", FLAG_SEEN))
            .expect("msg");
        store
            .upsert_message(&message("a1", archive, 1, "three", 0))
            .expect("msg");
        store.refresh_folder_counters(inbox).expect("counters");
        store.refresh_folder_counters(archive).expect("counters");
        let folders = store.list_folders("a1").expect("folders");
        assert_eq!(folders.len(), 2);
        // INBOX sorts first.
        assert_eq!(folders[0].special, SpecialFolder::Inbox);
        assert_eq!(folders[0].total, 2);
        assert_eq!(folders[0].unread, 1);
        assert_eq!(folders[1].unread, 1);
    }

    #[test]
    fn unread_total_counts_each_message_once_across_gmail_folders() {
        let store = EmailStore::open_memory().expect("store");
        store.upsert_account(&account("a1")).expect("upsert");
        let inbox = store
            .upsert_folder("a1", "INBOX", "INBOX", "/", SpecialFolder::Inbox, true)
            .expect("folder");
        let all = store
            .upsert_folder(
                "a1",
                "Todos",
                "[Gmail]/Todos",
                "/",
                SpecialFolder::Archive,
                true,
            )
            .expect("folder");
        let github = store
            .upsert_folder("a1", "GitHub", "GitHub", "/", SpecialFolder::Custom, true)
            .expect("folder");
        let trash = store
            .upsert_folder(
                "a1",
                "Papelera",
                "[Gmail]/Papelera",
                "/",
                SpecialFolder::Trash,
                true,
            )
            .expect("folder");
        // The same message (same Message-ID) in INBOX, All Mail and a label.
        for (uid, folder) in [(10, all), (20, github), (30, inbox)] {
            let mut duplicated = message("a1", folder, uid, "same", 0);
            duplicated.message_id = "same@example.com".into();
            store.upsert_message(&duplicated).expect("msg");
        }
        // A second unread message only in All Mail, a read one, and a trashed
        // unread one (Trash never counts toward the badge).
        let mut other = message("a1", all, 5, "other", 0);
        other.message_id = "other@example.com".into();
        store.upsert_message(&other).expect("msg");
        let mut seen = message("a1", inbox, 6, "seen", FLAG_SEEN);
        seen.message_id = "seen@example.com".into();
        store.upsert_message(&seen).expect("msg");
        let mut trashed = message("a1", trash, 7, "trashed", 0);
        trashed.message_id = "trash@example.com".into();
        store.upsert_message(&trashed).expect("msg");
        for folder in [inbox, all, github, trash] {
            store.refresh_folder_counters(folder).expect("counters");
        }
        assert_eq!(store.unread_total_for("a1").expect("account total"), 2);
        assert_eq!(store.total_unread().expect("total"), 2);
        let statuses = store
            .account_statuses(&Default::default())
            .expect("statuses");
        assert_eq!(statuses[0].unread_total, 2);
        // A second account sharing the same Message-ID still counts as its
        // own message: the global badge sums accounts without conflating
        // them, and the per-account total stays scoped.
        store.upsert_account(&account("a2")).expect("upsert");
        let a2_inbox = store
            .upsert_folder("a2", "INBOX", "INBOX", "/", SpecialFolder::Inbox, true)
            .expect("folder");
        let mut shared = message("a2", a2_inbox, 1, "same", 0);
        shared.message_id = "same@example.com".into();
        store.upsert_message(&shared).expect("msg");
        store.refresh_folder_counters(a2_inbox).expect("counters");
        assert_eq!(store.unread_total_for("a1").expect("a1 total"), 2);
        assert_eq!(store.unread_total_for("a2").expect("a2 total"), 1);
        assert_eq!(store.total_unread().expect("global total"), 3);
        // Folder badges stay per-folder: INBOX has "same" + "seen" only.
        let inbox_row = store
            .list_folders("a1")
            .expect("folders")
            .into_iter()
            .find(|folder| folder.id == inbox)
            .expect("inbox");
        assert_eq!(inbox_row.unread, 1);
    }

    #[test]
    fn message_queries_and_search() {
        let store = EmailStore::open_memory().expect("store");
        store.upsert_account(&account("a1")).expect("upsert");
        let inbox = store
            .upsert_folder("a1", "INBOX", "INBOX", "/", SpecialFolder::Inbox, true)
            .expect("folder");
        store
            .upsert_message(&message("a1", inbox, 1, "Hello world", 0))
            .expect("msg");
        store
            .upsert_message(&message("a1", inbox, 2, "Other", FLAG_SEEN | FLAG_FLAGGED))
            .expect("msg");
        store
            .upsert_message(&message("a1", inbox, 3, "hello again", FLAG_SEEN))
            .expect("msg");

        let all = store
            .list_messages(&MessageQuery {
                account_id: Some("a1".into()),
                folder_id: Some(inbox),
                limit: 50,
                ..Default::default()
            })
            .expect("list");
        assert_eq!(all.len(), 3);
        // Newest first.
        assert_eq!(all[0].uid, 3);

        let unread = store
            .list_messages(&MessageQuery {
                account_id: Some("a1".into()),
                unread_only: true,
                limit: 50,
                ..Default::default()
            })
            .expect("list");
        assert_eq!(unread.len(), 1);
        assert_eq!(unread[0].subject, "Hello world");

        let flagged = store
            .list_messages(&MessageQuery {
                account_id: Some("a1".into()),
                flagged_only: true,
                limit: 50,
                ..Default::default()
            })
            .expect("list");
        assert_eq!(flagged.len(), 1);

        let search = store
            .list_messages(&MessageQuery {
                account_id: Some("a1".into()),
                query: Some("hello".into()),
                limit: 50,
                ..Default::default()
            })
            .expect("list");
        assert_eq!(search.len(), 2);

        // LIKE wildcards in the query are escaped.
        let wild = store
            .list_messages(&MessageQuery {
                account_id: Some("a1".into()),
                query: Some("100%".into()),
                limit: 50,
                ..Default::default()
            })
            .expect("list");
        assert!(wild.is_empty());

        assert_eq!(
            store
                .count_messages(&MessageQuery {
                    account_id: Some("a1".into()),
                    ..Default::default()
                })
                .expect("count"),
            3
        );
    }

    #[test]
    fn upsert_preserves_body_and_detail_roundtrip() {
        let store = EmailStore::open_memory().expect("store");
        store.upsert_account(&account("a1")).expect("upsert");
        let inbox = store
            .upsert_folder("a1", "INBOX", "INBOX", "/", SpecialFolder::Inbox, true)
            .expect("folder");
        let id = store
            .upsert_message(&message("a1", inbox, 1, "Hi", 0))
            .expect("msg");
        let doc = RenderDoc {
            blocks: vec![crate::email::types::RenderBlock::Paragraph {
                inlines: vec![crate::email::types::RenderInline::text("body")],
            }],
        };
        store
            .set_body(id, Some("body"), Some("<p>body</p>"), Some(&doc), true)
            .expect("body");
        store
            .replace_attachments(
                id,
                &[NewAttachment {
                    part_index: 2,
                    filename: "doc.pdf".into(),
                    content_type: "application/pdf".into(),
                    size: 120,
                    cid: None,
                }],
            )
            .expect("attachments");
        // Re-sync upsert must not drop the body.
        store
            .upsert_message(&message("a1", inbox, 1, "Hi", FLAG_SEEN))
            .expect("msg");
        let detail = store.get_detail(id).expect("detail").expect("present");
        assert!(!detail.body_pending);
        assert_eq!(detail.body_text.as_deref(), Some("body"));
        assert!(detail.body_doc.is_some());
        assert!(detail.has_remote_images);
        assert_eq!(detail.attachments.len(), 1);
        assert_eq!(detail.attachments[0].filename, "doc.pdf");
        assert!(!detail.attachments[0].downloaded);
        assert_eq!(store.flags_of(id).expect("flags"), Some(FLAG_SEEN));
    }

    #[test]
    fn thread_lookup_by_message_id() {
        let store = EmailStore::open_memory().expect("store");
        store.upsert_account(&account("a1")).expect("upsert");
        let inbox = store
            .upsert_folder("a1", "INBOX", "INBOX", "/", SpecialFolder::Inbox, true)
            .expect("folder");
        let mut first = message("a1", inbox, 1, "Hi", 0);
        first.thread_id = "thread-1".into();
        store.upsert_message(&first).expect("msg");
        assert_eq!(
            store
                .find_thread_by_message_id("a1", "m1@example.com")
                .expect("lookup"),
            Some("thread-1".into())
        );
        assert_eq!(
            store
                .find_thread_by_message_id("a1", "nope@example.com")
                .expect("lookup"),
            None
        );
    }

    #[test]
    fn rules_crud() {
        let store = EmailStore::open_memory().expect("store");
        let rule = Rule {
            id: "r1".into(),
            account_id: None,
            name: "News".into(),
            enabled: true,
            match_from: "news@".into(),
            match_subject: String::new(),
            match_folder: String::new(),
            actions: RuleActions {
                mark_read: true,
                add_label: Some("news".into()),
                ..Default::default()
            },
            created_ms: 1,
        };
        store.upsert_rule(&rule).expect("rule");
        let rules = store.list_rules(Some("a1")).expect("rules");
        assert_eq!(rules.len(), 1);
        assert!(rules[0].actions.mark_read);
        assert_eq!(rules[0].actions.add_label.as_deref(), Some("news"));
        // Account-scoped listing includes global rules but not other accounts'.
        let mut other = rule.clone();
        other.id = "r2".into();
        other.account_id = Some("a2".into());
        store.upsert_rule(&other).expect("rule");
        assert_eq!(store.list_rules(Some("a1")).expect("rules").len(), 1);
        assert_eq!(store.list_rules(None).expect("rules").len(), 2);
        assert!(store.delete_rule("r1").expect("delete"));
        assert!(!store.delete_rule("r1").expect("delete"));
    }

    #[test]
    fn delete_account_cascades() {
        let store = EmailStore::open_memory().expect("store");
        store.upsert_account(&account("a1")).expect("upsert");
        let inbox = store
            .upsert_folder("a1", "INBOX", "INBOX", "/", SpecialFolder::Inbox, true)
            .expect("folder");
        let id = store
            .upsert_message(&message("a1", inbox, 1, "Hi", 0))
            .expect("msg");
        store
            .replace_attachments(
                id,
                &[NewAttachment {
                    part_index: 0,
                    filename: "a.png".into(),
                    content_type: "image/png".into(),
                    size: 10,
                    cid: None,
                }],
            )
            .expect("attachments");
        store.delete_account("a1").expect("delete");
        assert!(store.list_folders("a1").expect("folders").is_empty());
        assert_eq!(
            store
                .count_messages(&MessageQuery::default())
                .expect("count"),
            0
        );
        assert!(store.list_attachments(id).expect("attachments").is_empty());
    }

    /// Performance probe: seeds a realistic mailbox and times the hot paths
    /// the UI hits on every open. Run with `-- --nocapture` to see numbers.
    /// The assertions are generous ceilings that catch order-of-magnitude
    /// regressions (N+1 queries, per-call JSON re-parsing) without being
    /// flaky on slow CI machines.
    #[test]
    fn perf_probe_hot_paths() {
        use std::time::Instant;

        let store = EmailStore::open_memory().expect("store");
        // 5 accounts × 8 folders × 200 messages = 8000 rows.
        for a in 0..5 {
            let account_id = format!("a{a}");
            store
                .upsert_account(&account(&account_id))
                .expect("account");
            for f in 0..8 {
                let folder_id = store
                    .upsert_folder(
                        &account_id,
                        &format!("Folder{f}"),
                        &format!("Folder{f}"),
                        "/",
                        if f == 0 {
                            SpecialFolder::Inbox
                        } else {
                            SpecialFolder::Custom
                        },
                        true,
                    )
                    .expect("folder");
                for m in 0..200u32 {
                    let mut msg =
                        message(&account_id, folder_id, m + 1, &format!("Subject {m}"), 0);
                    msg.date_ms = 1_000 + i64::from(m);
                    store.upsert_message(&msg).expect("msg");
                }
                store.refresh_folder_counters(folder_id).expect("counters");
            }
            let _ = store.set_meta(&format!("last_sync:{account_id}"), "1700000000000");
            let _ = store.set_meta(&format!("last_error:{account_id}"), "");
        }

        // account_statuses: batched into 3 queries regardless of account count.
        let syncing = std::collections::HashMap::new();
        let start = Instant::now();
        for _ in 0..20 {
            let statuses = store.account_statuses(&syncing).expect("statuses");
            assert_eq!(statuses.len(), 5);
        }
        let per_call = start.elapsed() / 20;
        println!("account_statuses (5 accounts): {:?} per call", per_call);
        assert!(
            per_call.as_millis() < 50,
            "account_statuses too slow: {per_call:?}"
        );

        // get_detail: one JOINed query + cached RenderDoc on repeat reads.
        let folders = store.list_folders("a0").expect("folders");
        let messages = store
            .list_messages(&MessageQuery {
                account_id: Some("a0".into()),
                folder_id: Some(folders[0].id),
                limit: 1,
                ..Default::default()
            })
            .expect("messages");
        let message_id = messages[0].id;
        // Store a body with a render doc so the cache path is exercised.
        let doc = RenderDoc {
            blocks: (0..50)
                .map(|i| crate::email::types::RenderBlock::Paragraph {
                    inlines: vec![crate::email::types::RenderInline::text(format!(
                        "Paragraph {i} with some body text"
                    ))],
                })
                .collect(),
        };
        store
            .set_body(
                message_id,
                Some("body"),
                Some("<p>body</p>"),
                Some(&doc),
                false,
            )
            .expect("body");

        // First read parses the JSON; repeat reads hit the cache.
        let start = Instant::now();
        let _ = store.get_detail(message_id).expect("detail");
        let first_read = start.elapsed();
        let start = Instant::now();
        for _ in 0..50 {
            let detail = store
                .get_detail(message_id)
                .expect("detail")
                .expect("present");
            assert!(detail.body_doc.is_some());
        }
        let cached_read = start.elapsed() / 50;
        println!("get_detail first read: {first_read:?}, cached read: {cached_read:?}");
        assert!(
            cached_read.as_micros() < 5_000,
            "cached get_detail too slow: {cached_read:?}"
        );

        // list_messages page: indexed query over 8000 rows (1600 for a0).
        let start = Instant::now();
        let mut pages = 0;
        for offset in (0..1600).step_by(50) {
            let page = store
                .list_messages(&MessageQuery {
                    account_id: Some("a0".into()),
                    limit: 50,
                    offset,
                    ..Default::default()
                })
                .expect("page");
            assert_eq!(page.len(), 50);
            pages += 1;
        }
        let per_page = start.elapsed() / pages;
        println!("list_messages page (50 rows): {per_page:?}");
        assert!(
            per_page.as_millis() < 20,
            "list_messages page too slow: {per_page:?}"
        );
    }
}
