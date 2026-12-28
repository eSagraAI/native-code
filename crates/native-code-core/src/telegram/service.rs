//! Persistence, Vault-backed tokens, update offsets and pairing decisions for
//! per-Bot Telegram connections.
use super::api::{validate_token, TelegramApi, TelegramError};
use super::types::*;
use crate::vault::{EntryInput, EntryKind, Scope, VaultService};
use crate::webhooks::SecretStore;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use zeroize::Zeroizing;

static GLOBAL: OnceLock<Arc<TelegramService>> = OnceLock::new();

const VAULT_TAG: &str = "telegram";

struct VaultSecrets(Arc<VaultService>);

impl SecretStore for VaultSecrets {
    fn add(&self, name: &str, value: &str, notes: &str, tags: &[String]) -> Result<String, String> {
        self.0
            .add_entry(EntryInput {
                name: name.to_owned(),
                kind: EntryKind::Token,
                value: Some(value.to_owned()),
                notes: notes.to_owned(),
                tags: tags.to_vec(),
                scope: Scope::Global,
            })
            .map(|view| view.id)
    }
    fn update(
        &self,
        id: &str,
        name: &str,
        value: &str,
        notes: &str,
        tags: &[String],
    ) -> Result<(), String> {
        self.0
            .update_entry(
                id,
                EntryInput {
                    name: name.to_owned(),
                    kind: EntryKind::Token,
                    value: Some(value.to_owned()),
                    notes: notes.to_owned(),
                    tags: tags.to_vec(),
                    scope: Scope::Global,
                },
            )
            .map(|_| ())
    }
    fn reveal(&self, id: &str) -> Result<String, String> {
        self.0.peek(id).map(|value| value.to_string())
    }
    fn delete(&self, id: &str) -> Result<(), String> {
        self.0.delete_entry(id)
    }
}

fn new_id() -> String {
    format!("{:032x}", rand::random::<u128>())
}

fn random_hex(bytes: usize) -> String {
    let mut output = String::with_capacity(bytes * 2);
    for _ in 0..bytes {
        output.push_str(&format!("{:02x}", rand::random::<u8>()));
    }
    output
}

/// A fresh one-time pairing code (`pair_` + 80 bits of random hex).
pub fn generate_pairing_code() -> String {
    format!("pair_{}", random_hex(10))
}

fn now_seconds() -> i64 {
    crate::time::now_ms().min(i64::MAX as u64) as i64
}

fn validate_bot_id(bot_id: &str) -> Result<String, String> {
    let trimmed = bot_id.trim();
    if trimmed.is_empty() || trimmed.len() > 128 || trimmed.chars().any(char::is_control) {
        return Err("Provide a valid Bot id.".into());
    }
    Ok(trimmed.to_owned())
}

fn vault_name(username: &str, bot_id: &str) -> String {
    let label: String = username
        .trim()
        .trim_start_matches('@')
        .chars()
        .take(40)
        .collect();
    let short: String = bot_id.chars().take(8).collect();
    format!("Telegram @{label} ({short})")
}

fn vault_notes(bot_id: &str) -> String {
    format!(
        "Bot token for the Native Code Bot {bot_id}. Managed in Settings → Telegram; never shown in chats, logs or app actions."
    )
}

fn tags() -> Vec<String> {
    vec![VAULT_TAG.to_owned()]
}

/// Shared service bound to `<data>/telegram/telegram.db` and the process
/// Vault (the token never lands in SQLite).
pub fn init_global(root: std::path::PathBuf) -> Result<Arc<TelegramService>, String> {
    if let Some(service) = GLOBAL.get() {
        return Ok(service.clone());
    }
    let vault = crate::vault::global().ok_or(
        "The vault service is not available in this process; Telegram needs it to protect bot tokens.",
    )?;
    let service = Arc::new(TelegramService::open_with_vault(
        &root.join("telegram.db"),
        vault,
    )?);
    let _ = GLOBAL.set(service.clone());
    Ok(service)
}

pub fn global() -> Option<Arc<TelegramService>> {
    GLOBAL.get().cloned()
}

pub struct TelegramService {
    conn: Mutex<Connection>,
    secrets: Arc<dyn SecretStore>,
    api: TelegramApi,
}

impl std::fmt::Debug for TelegramService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TelegramService")
            .field("api", &self.api.base_url())
            .finish_non_exhaustive()
    }
}

fn ensure_tables(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS telegram_connections (
           bot_id TEXT PRIMARY KEY,
           definition_json TEXT NOT NULL,
           updated_at INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS telegram_chats (
           bot_id TEXT NOT NULL,
           chat_id INTEGER NOT NULL,
           definition_json TEXT NOT NULL,
           paired_at INTEGER NOT NULL,
           PRIMARY KEY (bot_id, chat_id)
         );
         CREATE TABLE IF NOT EXISTS telegram_updates (
           bot_id TEXT NOT NULL,
           update_id INTEGER NOT NULL,
           received_at INTEGER NOT NULL,
           PRIMARY KEY (bot_id, update_id)
         );",
    )
}

impl TelegramService {
    pub fn open_with_vault(path: &Path, vault: Arc<VaultService>) -> Result<Self, String> {
        Self::open(path, Arc::new(VaultSecrets(vault)))
    }

    pub fn open(path: &Path, secrets: Arc<dyn SecretStore>) -> Result<Self, String> {
        Self::open_with_api(path, secrets, TelegramApi::from_env())
    }

    pub fn open_with_base(
        path: &Path,
        secrets: Arc<dyn SecretStore>,
        base_url: &str,
    ) -> Result<Self, String> {
        Self::open_with_api(path, secrets, TelegramApi::new(base_url))
    }

    pub fn open_with_api(
        path: &Path,
        secrets: Arc<dyn SecretStore>,
        api: TelegramApi,
    ) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
        }
        let conn = Connection::open(path).map_err(|error| error.to_string())?;
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(|error| error.to_string())?;
        conn.execute_batch("PRAGMA foreign_keys=ON;")
            .map_err(|error| error.to_string())?;
        ensure_tables(&conn).map_err(|error| error.to_string())?;
        Ok(Self {
            conn: Mutex::new(conn),
            secrets,
            api,
        })
    }

    pub fn api(&self) -> &TelegramApi {
        &self.api
    }

    fn lock_conn(&self) -> Result<std::sync::MutexGuard<'_, Connection>, String> {
        self.conn
            .lock()
            .map_err(|_| "Telegram storage is unavailable.".to_string())
    }

    fn parse_connection(raw: &str) -> Result<TelegramConnection, String> {
        serde_json::from_str(raw).map_err(|error| error.to_string())
    }

    fn parse_chat(raw: &str) -> Result<TelegramChat, String> {
        serde_json::from_str(raw).map_err(|error| error.to_string())
    }

    fn write_connection(conn: &Connection, value: &TelegramConnection) -> Result<(), String> {
        let raw = serde_json::to_string(value).map_err(|error| error.to_string())?;
        conn.execute(
            "INSERT INTO telegram_connections (bot_id, definition_json, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(bot_id) DO UPDATE SET
               definition_json = excluded.definition_json,
               updated_at = excluded.updated_at",
            params![value.bot_id, raw, value.updated_at],
        )
        .map_err(|error| error.to_string())?;
        Ok(())
    }

    fn get_connection_row(
        conn: &Connection,
        bot_id: &str,
    ) -> Result<Option<TelegramConnection>, String> {
        let raw = conn
            .query_row(
                "SELECT definition_json FROM telegram_connections WHERE bot_id = ?1",
                [bot_id],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(|error| error.to_string())?;
        raw.map(|value| Self::parse_connection(&value)).transpose()
    }

    pub fn connection(&self, bot_id: &str) -> Result<Option<TelegramConnection>, String> {
        let bot_id = validate_bot_id(bot_id)?;
        let conn = self.lock_conn()?;
        Self::get_connection_row(&conn, &bot_id)
    }

    pub fn connections(&self) -> Result<Vec<TelegramConnection>, String> {
        let conn = self.lock_conn()?;
        let mut statement = conn
            .prepare(
                "SELECT definition_json FROM telegram_connections ORDER BY updated_at DESC, bot_id",
            )
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|error| error.to_string())?;
        let mut values = Vec::new();
        for row in rows {
            values.push(Self::parse_connection(
                &row.map_err(|error| error.to_string())?,
            )?);
        }
        Ok(values)
    }

    pub fn chat_count(&self, bot_id: &str) -> Result<usize, String> {
        let conn = self.lock_conn()?;
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM telegram_chats WHERE bot_id = ?1",
                [bot_id],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?;
        Ok(usize::try_from(count).unwrap_or(0))
    }

    pub fn view(&self, bot_id: &str) -> Result<Option<ConnectionView>, String> {
        let Some(connection) = self.connection(bot_id)? else {
            return Ok(None);
        };
        let count = self.chat_count(&connection.bot_id)?;
        Ok(Some(connection.view(count)))
    }

    pub fn views(&self) -> Result<Vec<ConnectionView>, String> {
        let connections = self.connections()?;
        let mut views = Vec::with_capacity(connections.len());
        for connection in connections {
            let count = self.chat_count(&connection.bot_id)?;
            views.push(connection.view(count));
        }
        Ok(views)
    }

    pub fn chats(&self, bot_id: &str) -> Result<Vec<ChatView>, String> {
        let bot_id = validate_bot_id(bot_id)?;
        let conn = self.lock_conn()?;
        let mut statement = conn
            .prepare(
                "SELECT definition_json FROM telegram_chats WHERE bot_id = ?1 ORDER BY paired_at DESC, chat_id",
            )
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([&bot_id], |row| row.get::<_, String>(0))
            .map_err(|error| error.to_string())?;
        let mut chats = Vec::new();
        for row in rows {
            chats.push(Self::parse_chat(&row.map_err(|error| error.to_string())?)?.view());
        }
        Ok(chats)
    }

    pub fn chat(&self, bot_id: &str, chat_id: i64) -> Result<Option<TelegramChat>, String> {
        let conn = self.lock_conn()?;
        let raw = conn
            .query_row(
                "SELECT definition_json FROM telegram_chats WHERE bot_id = ?1 AND chat_id = ?2",
                params![bot_id, chat_id],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(|error| error.to_string())?;
        raw.map(|value| Self::parse_chat(&value)).transpose()
    }

    pub fn is_chat_paired(&self, bot_id: &str, chat_id: i64) -> Result<bool, String> {
        Ok(self.chat(bot_id, chat_id)?.is_some())
    }

    /// Validates the token with `getMe`, stores it in the Vault and persists
    /// the connection with a fresh one-time pairing code. When a webhook is
    /// already set for the bot, only an explicit `delete_webhook` clears it.
    pub fn connect(
        &self,
        bot_id: &str,
        token: &str,
        delete_webhook: bool,
        now: i64,
    ) -> Result<ConnectionView, String> {
        let bot_id = validate_bot_id(bot_id)?;
        let token = validate_token(token)?;
        let user = self.api.get_me(&token).map_err(|error| error.message())?;
        let webhook = self
            .api
            .get_webhook_info(&token)
            .map_err(|error| error.message())?;
        if !webhook.is_empty() {
            if delete_webhook {
                self.api
                    .delete_webhook(&token)
                    .map_err(|error| error.message())?;
            } else {
                let error = TelegramError::Conflict(format!(
                    "a webhook is already configured for @{} ({webhook})",
                    user.username
                ));
                return Err(format!(
                    "{} Use “Remove webhook and connect” (or pass deleteWebhook:true) to clear it and connect with long polling.",
                    error.message()
                ));
            }
        }
        let existing = self.connection(&bot_id)?;
        let name = vault_name(&user.username, &bot_id);
        let notes = vault_notes(&bot_id);
        let entry_tags = tags();
        let secret_entry_id = match existing.as_ref() {
            Some(previous) => match self.secrets.update(
                &previous.secret_entry_id,
                &name,
                &token,
                &notes,
                &entry_tags,
            ) {
                Ok(()) => previous.secret_entry_id.clone(),
                Err(error) if error.to_ascii_lowercase().contains("no secret entry") => {
                    self.secrets.add(&name, &token, &notes, &entry_tags)?
                }
                Err(error) => return Err(error),
            },
            None => self.secrets.add(&name, &token, &notes, &entry_tags)?,
        };
        let switched_bot = existing
            .as_ref()
            .is_some_and(|previous| previous.username != user.username);
        let connection = TelegramConnection {
            bot_id: bot_id.clone(),
            secret_entry_id,
            username: user.username.clone(),
            bot_name: user.first_name.trim().to_owned(),
            bot_id_number: user.id,
            enabled: true,
            state: "connecting".into(),
            last_error: None,
            pairing_code: Some(generate_pairing_code()),
            last_update_id: if switched_bot {
                0
            } else {
                existing
                    .as_ref()
                    .map(|value| value.last_update_id)
                    .unwrap_or(0)
            },
            created_at: existing
                .as_ref()
                .map(|value| value.created_at)
                .unwrap_or(now),
            updated_at: now,
        };
        let conn = self.lock_conn()?;
        if switched_bot {
            conn.execute("DELETE FROM telegram_chats WHERE bot_id = ?1", [&bot_id])
                .map_err(|error| error.to_string())?;
            conn.execute("DELETE FROM telegram_updates WHERE bot_id = ?1", [&bot_id])
                .map_err(|error| error.to_string())?;
        }
        Self::write_connection(&conn, &connection)?;
        drop(conn);
        let count = self.chat_count(&bot_id)?;
        Ok(connection.view(count))
    }

    /// Stops and removes the connection and its chats, and deletes the Vault
    /// entry. The shell restarts the runner when it sees the change.
    pub fn disconnect(&self, bot_id: &str, _now: i64) -> Result<bool, String> {
        let bot_id = validate_bot_id(bot_id)?;
        let Some(existing) = self.connection(&bot_id)? else {
            return Ok(false);
        };
        {
            let conn = self.lock_conn()?;
            let tx = conn
                .unchecked_transaction()
                .map_err(|error| error.to_string())?;
            tx.execute("DELETE FROM telegram_chats WHERE bot_id = ?1", [&bot_id])
                .map_err(|error| error.to_string())?;
            tx.execute("DELETE FROM telegram_updates WHERE bot_id = ?1", [&bot_id])
                .map_err(|error| error.to_string())?;
            tx.execute(
                "DELETE FROM telegram_connections WHERE bot_id = ?1",
                [&bot_id],
            )
            .map_err(|error| error.to_string())?;
            tx.commit().map_err(|error| error.to_string())?;
        }
        match self.secrets.delete(&existing.secret_entry_id) {
            Ok(()) => Ok(true),
            Err(error) if error.to_ascii_lowercase().contains("no secret entry") => Ok(true),
            Err(_) => Err(
                "Telegram was disconnected, but its Vault entry could not be deleted. Remove it in Settings → Vault."
                    .into(),
            ),
        }
    }

    pub fn regenerate_code(&self, bot_id: &str, now: i64) -> Result<ConnectionView, String> {
        let bot_id = validate_bot_id(bot_id)?;
        let Some(mut connection) = self.connection(&bot_id)? else {
            return Err("Connect a Telegram bot first.".into());
        };
        connection.pairing_code = Some(generate_pairing_code());
        connection.updated_at = now;
        {
            let conn = self.lock_conn()?;
            Self::write_connection(&conn, &connection)?;
        }
        Ok(connection.view(self.chat_count(&bot_id)?))
    }

    pub fn set_state(&self, bot_id: &str, state: &str, error: Option<&str>) -> Result<(), String> {
        let Some(mut connection) = self.connection(bot_id)? else {
            return Ok(());
        };
        let changed = connection.state != state || connection.last_error.as_deref() != error;
        if !changed {
            return Ok(());
        }
        connection.state = state.to_owned();
        connection.last_error = error.map(|value| truncate_chars(value.trim(), 400));
        connection.updated_at = now_seconds();
        let conn = self.lock_conn()?;
        Self::write_connection(&conn, &connection)
    }

    pub fn set_enabled(&self, bot_id: &str, enabled: bool, now: i64) -> Result<(), String> {
        let bot_id = validate_bot_id(bot_id)?;
        let Some(mut connection) = self.connection(&bot_id)? else {
            return Err("Connect a Telegram bot first.".into());
        };
        connection.enabled = enabled;
        connection.state = if enabled {
            "connecting".into()
        } else {
            "stopped".into()
        };
        connection.last_error = None;
        connection.updated_at = now;
        let conn = self.lock_conn()?;
        Self::write_connection(&conn, &connection)
    }

    pub fn set_chat_thread(
        &self,
        bot_id: &str,
        chat_id: i64,
        thread_id: &str,
    ) -> Result<ChatView, String> {
        let thread_id = thread_id.trim();
        if thread_id.is_empty() || thread_id.len() > 128 {
            return Err("Provide a valid thread id.".into());
        }
        let conn = self.lock_conn()?;
        let raw = conn
            .query_row(
                "SELECT definition_json FROM telegram_chats WHERE bot_id = ?1 AND chat_id = ?2",
                params![bot_id, chat_id],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(|error| error.to_string())?
            .ok_or("That Telegram chat is not paired with this Bot.")?;
        let mut chat = Self::parse_chat(&raw)?;
        chat.thread_id = thread_id.to_owned();
        let encoded = serde_json::to_string(&chat).map_err(|error| error.to_string())?;
        conn.execute(
            "UPDATE telegram_chats SET definition_json = ?1 WHERE bot_id = ?2 AND chat_id = ?3",
            params![encoded, bot_id, chat_id],
        )
        .map_err(|error| error.to_string())?;
        Ok(chat.view())
    }

    pub fn unlink_chat(&self, bot_id: &str, chat_id: i64) -> Result<bool, String> {
        let bot_id = validate_bot_id(bot_id)?;
        let conn = self.lock_conn()?;
        let changed = conn
            .execute(
                "DELETE FROM telegram_chats WHERE bot_id = ?1 AND chat_id = ?2",
                params![bot_id, chat_id],
            )
            .map_err(|error| error.to_string())?;
        Ok(changed > 0)
    }

    /// Records an update id for `bot_id`. Returns `false` for duplicates and
    /// updates older than the persisted offset (survives restarts).
    pub fn record_update(&self, bot_id: &str, update_id: i64) -> Result<bool, String> {
        if update_id < 0 {
            return Ok(false);
        }
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction().map_err(|error| error.to_string())?;
        let Some(mut connection) = Self::get_connection_row(&tx, bot_id)? else {
            return Ok(false);
        };
        let seen: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM telegram_updates WHERE bot_id = ?1 AND update_id = ?2",
                params![bot_id, update_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| error.to_string())?;
        if seen.is_some() || update_id <= connection.last_update_id {
            return Ok(false);
        }
        tx.execute(
            "INSERT OR IGNORE INTO telegram_updates (bot_id, update_id, received_at)
             VALUES (?1, ?2, ?3)",
            params![bot_id, update_id, now_seconds()],
        )
        .map_err(|error| error.to_string())?;
        connection.last_update_id = update_id;
        connection.updated_at = now_seconds();
        Self::write_connection(&tx, &connection)?;
        tx.execute(
            "DELETE FROM telegram_updates WHERE bot_id = ?1 AND update_id NOT IN (
               SELECT update_id FROM telegram_updates WHERE bot_id = ?1
               ORDER BY update_id DESC LIMIT ?2
             )",
            params![bot_id, MAX_SEEN_UPDATES as i64],
        )
        .map_err(|error| error.to_string())?;
        tx.commit().map_err(|error| error.to_string())?;
        Ok(true)
    }

    fn touch_chat(
        &self,
        bot_id: &str,
        chat_id: i64,
        display_name: &str,
        username: Option<&str>,
        chat_title: Option<&str>,
        now: i64,
    ) -> Result<TelegramChat, String> {
        let conn = self.lock_conn()?;
        let raw = conn
            .query_row(
                "SELECT definition_json FROM telegram_chats WHERE bot_id = ?1 AND chat_id = ?2",
                params![bot_id, chat_id],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(|error| error.to_string())?
            .ok_or("That Telegram chat is not paired with this Bot.")?;
        let mut chat = Self::parse_chat(&raw)?;
        if !display_name.trim().is_empty() {
            chat.display_name = display_name.trim().chars().take(120).collect();
        }
        if let Some(username) = username.map(str::trim).filter(|value| !value.is_empty()) {
            chat.username = Some(username.chars().take(64).collect());
        }
        if let Some(title) = chat_title.map(str::trim).filter(|value| !value.is_empty()) {
            chat.chat_title = Some(title.chars().take(160).collect());
        }
        chat.last_seen_at = now;
        let encoded = serde_json::to_string(&chat).map_err(|error| error.to_string())?;
        conn.execute(
            "UPDATE telegram_chats SET definition_json = ?1 WHERE bot_id = ?2 AND chat_id = ?3",
            params![encoded, bot_id, chat_id],
        )
        .map_err(|error| error.to_string())?;
        Ok(chat)
    }

    /// Decides what to do with one raw Telegram update: ignore it, answer
    /// neutrally, pair a chat with a valid one-time code, or hand an
    /// authorized message to the app. Unknown chats never produce a Bot turn.
    pub fn route_update(
        &self,
        bot_id: &str,
        update: &serde_json::Value,
        now: i64,
    ) -> Result<UpdateRoute, String> {
        let Some(connection) = self.connection(bot_id)? else {
            return Ok(UpdateRoute::Ignore);
        };
        let Some(message) = update.get("message") else {
            return Ok(UpdateRoute::Ignore);
        };
        let Some(text) = message.get("text").and_then(serde_json::Value::as_str) else {
            return Ok(UpdateRoute::Ignore);
        };
        let Some(chat_id) = message
            .get("chat")
            .and_then(|chat| chat.get("id"))
            .and_then(serde_json::Value::as_i64)
        else {
            return Ok(UpdateRoute::Ignore);
        };
        let Some(from) = message.get("from") else {
            return Ok(UpdateRoute::Ignore);
        };
        if from.get("is_bot").and_then(serde_json::Value::as_bool) == Some(true) {
            return Ok(UpdateRoute::Ignore);
        }
        let Some(user_id) = from.get("id").and_then(serde_json::Value::as_i64) else {
            return Ok(UpdateRoute::Ignore);
        };
        let text = truncate_chars(text.trim(), MAX_INCOMING_CHARS);
        if text.is_empty() {
            return Ok(UpdateRoute::Ignore);
        }
        let username = from
            .get("username")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| value.chars().take(64).collect::<String>());
        let first_name = from
            .get("first_name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        let last_name = from
            .get("last_name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        let display_name = format!("{first_name} {last_name}").trim().to_owned();
        let chat_title = message
            .get("chat")
            .and_then(|chat| chat.get("title"))
            .and_then(serde_json::Value::as_str)
            .map(|value| value.chars().take(160).collect::<String>());
        let update_id = update
            .get("update_id")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0);
        let message_id = message
            .get("message_id")
            .and_then(serde_json::Value::as_i64);

        if self.chat(bot_id, chat_id)?.is_some() {
            let chat = self.touch_chat(
                bot_id,
                chat_id,
                &display_name,
                username.as_deref(),
                chat_title.as_deref(),
                now,
            )?;
            return Ok(UpdateRoute::Message(TelegramIncoming {
                bot_id: connection.bot_id,
                chat_id,
                user_id,
                username,
                display_name,
                chat_title,
                thread_id: chat.thread_id,
                text,
                update_id,
                message_id,
            }));
        }

        if let Some(code) = pairing_code_from(&text) {
            let matches = connection
                .pairing_code
                .as_deref()
                .is_some_and(|expected| !expected.is_empty() && expected == code);
            if matches {
                if self.chat_count(bot_id)? >= MAX_CHATS_PER_BOT {
                    return Ok(UpdateRoute::Reply {
                        chat_id,
                        text: "This bot already has the maximum number of paired chats. Remove one in Native Code → Settings → Telegram first.".into(),
                    });
                }
                let chat = TelegramChat {
                    bot_id: bot_id.to_owned(),
                    chat_id,
                    user_id,
                    username,
                    display_name,
                    chat_title,
                    thread_id: crate::bot::threads::MAIN_THREAD.to_owned(),
                    paired_at: now,
                    last_seen_at: now,
                };
                let encoded = serde_json::to_string(&chat).map_err(|error| error.to_string())?;
                let conn = self.lock_conn()?;
                let tx = conn
                    .unchecked_transaction()
                    .map_err(|error| error.to_string())?;
                tx.execute(
                    "INSERT OR REPLACE INTO telegram_chats (bot_id, chat_id, definition_json, paired_at)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![bot_id, chat_id, encoded, now],
                )
                .map_err(|error| error.to_string())?;
                let mut updated = connection;
                updated.pairing_code = None;
                updated.updated_at = now;
                Self::write_connection(&tx, &updated)?;
                tx.commit().map_err(|error| error.to_string())?;
                let name = if updated.bot_name.trim().is_empty() {
                    format!("@{}", updated.username)
                } else {
                    format!("{} (@{})", updated.bot_name, updated.username)
                };
                return Ok(UpdateRoute::Reply {
                    chat_id,
                    text: format!(
                        "✅ This chat is now paired with {name}.\nSend a message to talk to the Bot. Commands: /help, /new, /status, /stop."
                    ),
                });
            }
        }
        Ok(UpdateRoute::Reply {
            chat_id,
            text: "This chat is not paired with this Native Code Bot. Open Settings → Telegram, generate a pairing link and send /start <code> here.".into(),
        })
    }

    pub(crate) fn reveal_token(&self, bot_id: &str) -> Result<Option<Zeroizing<String>>, String> {
        let Some(connection) = self.connection(bot_id)? else {
            return Ok(None);
        };
        self.secrets
            .reveal(&connection.secret_entry_id)
            .map(|value| Some(Zeroizing::new(value)))
    }

    /// Sends text to a Telegram chat in Telegram-sized chunks. Errors never
    /// contain the token.
    pub fn send_message(&self, bot_id: &str, chat_id: i64, text: &str) -> Result<usize, String> {
        if self.connection(bot_id)?.is_none() {
            return Err("This Bot has no Telegram connection.".into());
        }
        let token = self.reveal_token(bot_id)?.ok_or_else(|| {
            "The Telegram token is unavailable in the Vault. Reconnect the bot.".to_string()
        })?;
        let chunks = split_message(text, MAX_MESSAGE_CHARS);
        let mut sent = 0;
        for chunk in chunks {
            if chunk.trim().is_empty() {
                continue;
            }
            if let Err(error) = self.api.send_message(&token, chat_id, &chunk) {
                if matches!(error, TelegramError::Unauthorized(_)) {
                    let _ = self.set_state(bot_id, "error", Some(&error.message()));
                }
                return Err(error.message());
            }
            sent += 1;
        }
        Ok(sent)
    }
}

fn pairing_code_from(text: &str) -> Option<&str> {
    let mut parts = text.split_whitespace();
    let command = parts.next()?.split('@').next()?;
    if command != "/start" && command != "/pair" {
        return None;
    }
    let code = parts.next()?.trim();
    if code.is_empty() || code.len() > MAX_PAIRING_CODE_CHARS {
        return None;
    }
    Some(code)
}

/// Short helper used by tests and tools to create an isolated service with
/// in-memory secrets and a loopback Bot API.
pub fn random_connection_id() -> String {
    new_id()
}
