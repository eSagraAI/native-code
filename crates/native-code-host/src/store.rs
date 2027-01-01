//! The host's durable state. Every change to a session stamps the blocks it
//! touched with the session's next revision, so a desktop that was away asks
//! for exactly what it missed.
use native_code_core::time::now_ms;
use rand::Rng;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path};

const PAIRING_TTL_MS: u64 = 10 * 60 * 1000;
const AUDIT_ROWS: i64 = 5_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Project {
    pub id: String,
    pub cwd: String,
    pub name: String,
    /// The Bot whose workspace this is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bot: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    #[default]
    Idle,
    Running,
    Interrupted,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Conversation {
    pub id: String,
    pub cwd: String,
    pub harness: String,
    pub model: String,
    pub runtime_mode: String,
    pub model_settings: BTreeMap<String, String>,
    pub title: String,
    pub busy: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree_cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_question: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linked_work_item: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<Value>,
}

/// What only the host needs to know about a session.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Private {
    /// Approvals nobody has decided yet.
    pub approvals: Vec<i64>,
    pub draft: bool,
    /// The Bot context the provider conversation already holds.
    pub bot_context: Option<String>,
    pub bot_rules: Option<String>,
    /// The title still comes from the first prompt.
    pub placeholder_title: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Session {
    pub project_id: String,
    pub revision: u64,
    pub status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    pub created_at: u64,
    pub updated_at: u64,
    pub archived: bool,
    pub pinned: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bot: Option<String>,
    /// Steered messages the provider refused, by command ID.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub refused_steers: Vec<Value>,
    pub session: Conversation,
    pub private: Private,
}

impl Session {
    fn wire(&self) -> Value {
        let mut value = json!(self);
        value.as_object_mut().unwrap().remove("private");
        value
    }

    pub fn needs_input(&self) -> bool {
        !self.private.approvals.is_empty() || self.session.pending_question.is_some()
    }

    pub fn summary(&self) -> Value {
        let chat = &self.session;
        json!({
            "projectId": self.project_id,
            "revision": self.revision,
            "runId": self.run_id,
            "status": self.status,
            "createdAt": self.created_at,
            "updatedAt": self.updated_at,
            "archived": self.archived,
            "pinned": self.pinned,
            "bot": self.bot,
            "id": chat.id,
            "cwd": chat.cwd,
            "title": chat.title,
            "harness": chat.harness,
            "model": chat.model,
            "runtimeMode": chat.runtime_mode,
            "providerSessionId": chat.provider_session_id,
            "linkedWorkItem": chat.linked_work_item,
            "needsInput": self.needs_input(),
            "draft": self.private.draft,
        })
    }
}

#[derive(Default)]
pub struct Changes<'a> {
    pub put: Vec<(&'a str, String)>,
    pub remove: Vec<String>,
}

impl<'a> Changes<'a> {
    pub fn put(block: &'a Value) -> Self {
        Self {
            put: vec![(block["id"].as_str().unwrap_or_default(), block.to_string())],
            remove: Vec::new(),
        }
    }

    pub fn all(blocks: &'a [Value]) -> Self {
        Self {
            put: blocks
                .iter()
                .map(|block| (block["id"].as_str().unwrap_or_default(), block.to_string()))
                .collect(),
            remove: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Receipt {
    pub command_id: String,
    pub session_id: String,
    pub revision: u64,
}

pub struct Store {
    conn: Connection,
    pub environment_id: String,
}

pub(crate) fn sql<T>(result: rusqlite::Result<T>) -> Result<T, String> {
    result.map_err(|error| format!("Host storage failed: {error}"))
}

fn digest(value: &str) -> String {
    Sha256::digest(value.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// 256 random bits as 43 URL-safe characters.
pub fn random_token() -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}

/// Easy to read aloud: no 0/O, 1/I/L or U.
fn pairing_code() -> String {
    const ALPHABET: &[u8] = b"23456789ABCDEFGHJKMNPQRSTVWXYZ";
    let mut random = rand::rng();
    let mut group = || -> String {
        (0..5)
            .map(|_| ALPHABET[random.random_range(0..ALPHABET.len())] as char)
            .collect()
    };
    format!("{}-{}-{}", group(), group(), group())
}

fn normalized_code(code: &str) -> String {
    code.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

impl Store {
    pub fn open(path: &Path) -> Result<Self, String> {
        let conn = sql(Connection::open(path))?;
        sql(conn.busy_timeout(std::time::Duration::from_secs(5)))?;
        sql(conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON;
             CREATE TABLE IF NOT EXISTS metadata (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS projects (id TEXT PRIMARY KEY, cwd TEXT NOT NULL UNIQUE, name TEXT NOT NULL, bot TEXT UNIQUE);
             CREATE TABLE IF NOT EXISTS threads (id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id), updated_at INTEGER NOT NULL, meta TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS blocks (session_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE, id TEXT NOT NULL, position INTEGER NOT NULL, revision INTEGER NOT NULL, block TEXT NOT NULL, PRIMARY KEY (session_id, id));
             CREATE INDEX IF NOT EXISTS blocks_order ON blocks (session_id, position);
             CREATE INDEX IF NOT EXISTS blocks_changed ON blocks (session_id, revision);
             CREATE TABLE IF NOT EXISTS receipts (id TEXT PRIMARY KEY, signature TEXT NOT NULL, session_id TEXT NOT NULL, revision INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS devices (id TEXT PRIMARY KEY, name TEXT NOT NULL, hash TEXT NOT NULL UNIQUE, paired_at INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS pairings (hash TEXT PRIMARY KEY, name TEXT NOT NULL, expires_at INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS audit (id INTEGER PRIMARY KEY AUTOINCREMENT, at INTEGER NOT NULL, event TEXT NOT NULL, detail TEXT NOT NULL);",
        ))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
                .map_err(|error| error.to_string())?;
        }
        sql(conn.execute(
            "INSERT OR IGNORE INTO metadata VALUES ('environmentId', ?)",
            [uuid::Uuid::new_v4().to_string()],
        ))?;
        let environment_id = sql(conn.query_row(
            "SELECT value FROM metadata WHERE key='environmentId'",
            [],
            |row| row.get(0),
        ))?;
        Ok(Self {
            conn,
            environment_id,
        })
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>, String> {
        sql(self
            .conn
            .query_row("SELECT value FROM metadata WHERE key=?", [key], |row| {
                row.get(0)
            })
            .optional())
    }

    pub fn save_setting(&self, key: &str, value: &str) -> Result<(), String> {
        sql(self.conn.execute(
            "INSERT INTO metadata VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value=?2",
            [key, value],
        ))
        .map(|_| ())
    }

    pub fn transaction<T>(
        &self,
        run: impl FnOnce(&Transaction) -> Result<T, String>,
    ) -> Result<T, String> {
        let tx = sql(self.conn.unchecked_transaction())?;
        let value = run(&tx)?;
        sql(tx.commit())?;
        Ok(value)
    }

    pub fn projects(&self) -> Result<Vec<Project>, String> {
        let mut query = sql(self
            .conn
            .prepare("SELECT id, cwd, name, bot FROM projects ORDER BY name"))?;
        let rows = sql(query.query_map([], project_row))?;
        sql(rows.collect())
    }

    pub fn project(&self, id: &str) -> Result<Project, String> {
        sql(self
            .conn
            .query_row(
                "SELECT id, cwd, name, bot FROM projects WHERE id=?",
                [id],
                project_row,
            )
            .optional())?
        .ok_or_else(|| "Project is not registered on this machine".into())
    }

    pub fn add_project(&self, cwd: &str, name: &str, bot: Option<&str>) -> Result<Project, String> {
        sql(self.conn.execute(
            "INSERT INTO projects VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(cwd) DO UPDATE SET bot=COALESCE(excluded.bot, bot)
             ON CONFLICT(bot) DO UPDATE SET cwd=excluded.cwd, name=excluded.name",
            params![uuid::Uuid::new_v4().to_string(), cwd, name, bot],
        ))?;
        sql(self.conn.query_row(
            "SELECT id, cwd, name, bot FROM projects WHERE cwd=?",
            [cwd],
            project_row,
        ))
    }

    pub fn sessions(&self, project: Option<&str>) -> Result<Vec<Session>, String> {
        let mut query = sql(self.conn.prepare(
            "SELECT meta FROM threads WHERE ?1 IS NULL OR project_id=?1 ORDER BY updated_at DESC",
        ))?;
        let rows = sql(query.query_map([project], |row| row.get::<_, String>(0)))?;
        rows.map(|row| decode(&sql(row)?)).collect()
    }

    pub fn session(&self, id: &str) -> Result<Session, String> {
        let meta: Option<String> = sql(self
            .conn
            .query_row("SELECT meta FROM threads WHERE id=?", [id], |row| {
                row.get(0)
            })
            .optional())?;
        decode(&meta.ok_or("Session not found on this machine")?)
    }

    pub fn blocks(&self, id: &str) -> Result<Vec<Value>, String> {
        self.changed_blocks(id, None)
    }

    fn changed_blocks(&self, id: &str, after: Option<u64>) -> Result<Vec<Value>, String> {
        let mut query = sql(self.conn.prepare(
            "SELECT block FROM blocks WHERE session_id=?1 AND revision > ?2 ORDER BY position",
        ))?;
        let after = after.map_or(-1, |revision| revision as i64);
        let rows = sql(query.query_map(params![id, after], |row| row.get::<_, String>(0)))?;
        rows.map(|row| {
            serde_json::from_str(&sql(row)?)
                .map_err(|error| format!("A saved message cannot be read: {error}"))
        })
        .collect()
    }

    pub fn block(&self, session: &str, id: &str) -> Result<Option<Value>, String> {
        let text: Option<String> = sql(self
            .conn
            .query_row(
                "SELECT block FROM blocks WHERE session_id=? AND id=?",
                [session, id],
                |row| row.get(0),
            )
            .optional())?;
        Ok(text.and_then(|text| serde_json::from_str(&text).ok()))
    }

    /// Commits a session's next revision together with the blocks it changed.
    pub fn save(&self, session: &mut Session, changes: Changes) -> Result<(), String> {
        session.revision += 1;
        session.updated_at = now_ms().max(session.updated_at);
        let id = session.session.id.as_str();
        sql(self.conn.execute(
            "INSERT INTO threads VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET updated_at=?3, meta=?4",
            params![
                id,
                session.project_id,
                session.updated_at as i64,
                json!(session).to_string()
            ],
        ))?;
        for block in changes.remove {
            sql(self.conn.execute(
                "DELETE FROM blocks WHERE session_id=? AND id=?",
                [id, &block],
            ))?;
        }
        for (block_id, block) in changes.put {
            sql(self.conn.execute(
                "INSERT INTO blocks VALUES (?1, ?2,
                   (SELECT COALESCE(MAX(position), 0) + 1 FROM blocks WHERE session_id=?1), ?3, ?4)
                 ON CONFLICT(session_id, id) DO UPDATE SET revision=?3, block=?4",
                params![id, block_id, session.revision as i64, block],
            ))?;
        }
        Ok(())
    }

    pub fn delete_session(&self, id: &str) -> Result<(), String> {
        if self.session(id)?.status == Status::Running {
            return Err("Stop this session before deleting it".into());
        }
        sql(self.conn.execute("DELETE FROM threads WHERE id=?", [id])).map(|_| ())
    }

    pub fn sync(&self, id: &str, known: Option<u64>) -> Result<Value, String> {
        self.transaction(|_| {
            let session = self.session(id)?;
            let base = known.filter(|revision| *revision <= session.revision);
            if base == Some(session.revision) {
                return Ok(json!({"kind":"unchanged","revision":session.revision}));
            }
            let mut value = session.wire();
            let Some(base) = base else {
                value["session"]["blocks"] = self.blocks(id)?.into();
                return Ok(json!({"kind":"snapshot","value":value}));
            };
            let mut query = sql(self
                .conn
                .prepare("SELECT id FROM blocks WHERE session_id=? ORDER BY position"))?;
            let ids: Vec<String> = sql(sql(query.query_map([id], |row| row.get(0)))?.collect())?;
            Ok(json!({
                "kind": "delta",
                "base": base,
                "value": value,
                "blockIds": ids,
                "blocks": self.changed_blocks(id, Some(base))?,
            }))
        })
    }

    pub fn receipt(&self, command: &str, signature: &str) -> Result<Option<Receipt>, String> {
        let saved: Option<(String, String, i64)> = sql(self
            .conn
            .query_row(
                "SELECT signature, session_id, revision FROM receipts WHERE id=?",
                [command],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional())?;
        match saved {
            Some((saved, ..)) if saved != signature => {
                Err("Command ID was already used with a different payload".into())
            }
            Some((_, session_id, revision)) => Ok(Some(Receipt {
                command_id: command.into(),
                session_id,
                revision: revision as u64,
            })),
            None => Ok(None),
        }
    }

    pub fn record_receipt(&self, signature: &str, receipt: &Receipt) -> Result<(), String> {
        sql(self.conn.execute(
            "INSERT INTO receipts VALUES (?, ?, ?, ?)",
            params![
                receipt.command_id,
                signature,
                receipt.session_id,
                receipt.revision as i64
            ],
        ))
        .map(|_| ())
    }

    /// A code that turns into one device token, once, within ten minutes.
    pub fn issue_pairing(&self, name: &str) -> Result<(String, u64), String> {
        let name = device_name(name)?;
        let code = pairing_code();
        let expires = now_ms() + PAIRING_TTL_MS;
        sql(self.conn.execute(
            "INSERT INTO pairings VALUES (?, ?, ?)",
            params![digest(&normalized_code(&code)), name, expires as i64],
        ))?;
        Ok((code, expires))
    }

    pub fn redeem_pairing(&self, code: &str) -> Result<(String, String), String> {
        self.transaction(|tx| {
            let now = now_ms() as i64;
            sql(tx.execute("DELETE FROM pairings WHERE expires_at <= ?", [now]))?;
            let hash = digest(&normalized_code(code));
            let name: String = sql(tx
                .query_row("SELECT name FROM pairings WHERE hash=?", [&hash], |row| {
                    row.get(0)
                })
                .optional())?
            .ok_or(
                "This pairing code is not valid. Codes work once and expire after 10 minutes.",
            )?;
            sql(tx.execute("DELETE FROM pairings WHERE hash=?", [&hash]))?;
            let id = uuid::Uuid::new_v4().to_string();
            let token = random_token();
            sql(tx.execute(
                "INSERT INTO devices VALUES (?, ?, ?, ?)",
                params![id, name, digest(&token), now],
            ))?;
            Ok((id, token))
        })
    }

    pub fn devices(&self) -> Result<Vec<Value>, String> {
        let mut query = sql(self
            .conn
            .prepare("SELECT id, name, paired_at FROM devices ORDER BY paired_at"))?;
        let rows = sql(query.query_map([], |row| {
            Ok(json!({
                "id": row.get::<_, String>(0)?,
                "name": row.get::<_, String>(1)?,
                "pairedAt": row.get::<_, i64>(2)?,
            }))
        }))?;
        sql(rows.collect())
    }

    /// The device identity used by requests arriving through the relay
    /// tunnel. Created once and remembered in metadata; a revocation removes
    /// the row and the next relay request is refused until the host restarts.
    pub fn relay_device(&self, name: &str) -> Result<String, String> {
        if let Some(id) = self.setting("relayDevice")? {
            return if self.device_exists(&id)? {
                Ok(id)
            } else {
                Err(
                    "This desktop's relay access was revoked on the host. Enroll the machine again."
                        .into(),
                )
            };
        }
        let id = uuid::Uuid::new_v4().to_string();
        let token = random_token();
        sql(self.conn.execute(
            "INSERT INTO devices VALUES (?, ?, ?, ?)",
            params![id, name, digest(&token), now_ms() as i64],
        ))?;
        self.save_setting("relayDevice", &id)?;
        Ok(id)
    }

    pub fn device_exists(&self, id: &str) -> Result<bool, String> {
        Ok(sql(self
            .conn
            .query_row("SELECT 1 FROM devices WHERE id=?", [id], |_| Ok(()))
            .optional())?
        .is_some())
    }

    /// The device a token belongs to.
    pub fn device(&self, token: &str) -> Result<Option<String>, String> {
        sql(self
            .conn
            .query_row(
                "SELECT id FROM devices WHERE hash=?",
                [digest(token)],
                |row| row.get(0),
            )
            .optional())
    }

    pub fn revoke_device(&self, id: &str) -> Result<bool, String> {
        Ok(sql(self.conn.execute("DELETE FROM devices WHERE id=?", [id]))? > 0)
    }

    pub fn audit(&self, event: &str, detail: &Value) -> Result<(), String> {
        sql(self.conn.execute(
            "INSERT INTO audit (at, event, detail) VALUES (?, ?, ?)",
            params![now_ms() as i64, event, detail.to_string()],
        ))?;
        sql(self.conn.execute(
            "DELETE FROM audit WHERE id <= (SELECT MAX(id) FROM audit) - ?",
            [AUDIT_ROWS],
        ))
        .map(|_| ())
    }

    pub fn audited(&self, limit: u32) -> Result<Vec<Value>, String> {
        let mut query = sql(self
            .conn
            .prepare("SELECT at, event, detail FROM audit ORDER BY id DESC LIMIT ?"))?;
        let rows = sql(query.query_map([limit.min(1_000)], |row| {
            let detail: String = row.get(2)?;
            Ok(json!({
                "at": row.get::<_, i64>(0)?,
                "event": row.get::<_, String>(1)?,
                "detail": serde_json::from_str::<Value>(&detail).unwrap_or_default(),
            }))
        }))?;
        sql(rows.collect())
    }

    /// Brings over the projects and identity of a host installed under the
    /// project's former name. Its conversations stay in their own files.
    pub fn adopt_legacy(&self, path: &Path) -> Result<usize, String> {
        if self.setting("legacyImported")?.is_some() {
            return Ok(0);
        }
        let legacy = sql(Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        ))?;
        let mut query = sql(legacy.prepare("SELECT cwd, name FROM projects"))?;
        let found: Vec<(String, String)> =
            sql(sql(query.query_map([], |row| Ok((row.get(0)?, row.get(1)?))))?.collect())?;
        for (cwd, name) in &found {
            self.add_project(cwd, name, None)?;
        }
        self.save_setting("legacyImported", "true")?;
        Ok(found.len())
    }
}

fn device_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 120 || name.chars().any(char::is_control) {
        return Err("Invalid device name".into());
    }
    Ok(name)
}

fn decode(meta: &str) -> Result<Session, String> {
    serde_json::from_str(meta).map_err(|error| format!("A saved session cannot be read: {error}"))
}

fn project_row(row: &rusqlite::Row) -> rusqlite::Result<Project> {
    Ok(Project {
        id: row.get(0)?,
        cwd: row.get(1)?,
        name: row.get(2)?,
        bot: row.get(3)?,
    })
}
