//! A view adapter over the desktop schema: no imported sessions, replacement IDs,
//! persistent native_* tables, or history conversion on open.
mod accounts;
pub(super) mod blocks;
mod edit;
pub(crate) mod settings;
#[cfg(test)]
mod tests;
mod window;
pub use window::{HistoryPage, PAGE_TURNS};

use super::{Reminder, Session, Store};
use crate::{
    agent::Settings,
    context::Usage,
    transcript::{Row, Transcript},
};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

struct CachedBlocks {
    blocks: Vec<Value>,
    version: i64,
    row_counts: Option<Vec<usize>>,
    /// Trigger-maintained row revision when cached, so a same-connection
    /// external edit invalidates the cache just like another connection.
    indexed_revision: Option<i64>,
}
pub(super) struct Shared {
    columns: HashSet<String>,
    ids: RefCell<HashMap<i64, String>>,
    extras: RefCell<BTreeMap<String, String>>,
    extras_db: Option<Connection>,
    snapshots: Arc<Mutex<HashMap<i64, HistoryRevision>>>,
    /// Decoded blocks of the last load or write of a session, with the
    /// connection's `PRAGMA data_version` they were read at. Same-connection
    /// saves reuse them; another connection's commit invalidates them.
    /// Whole-history row stores also cache the display-row count of each block
    /// so a tail update does not re-project the unchanged prefix.
    blocks_cache: RefCell<HashMap<i64, CachedBlocks>>,
    /// Process-local write generation per session, so prepared writes notice
    /// same-connection commits made after they were prepared.
    write_generations: RefCell<HashMap<i64, u64>>,
    /// The first block sequence of each indexed Bot's row numbering.
    windows: RefCell<HashMap<i64, i64>>,
    queues: RefCell<HashMap<i64, String>>,
    account_source: RefCell<Option<crate::accounts::Book>>,
    preferences: std::sync::Arc<crate::desktop_preferences::DesktopPreferences>,
    read_only: bool,
    /// Whether [`METADATA_INDEX`] serves the scalar columns of `sessions`.
    metadata_index: bool,
}

/// A revision guard, rather than another owned copy of every rich source block.
/// Keep this small guard even when a view releases its history: pending writes
/// must still refuse a source edit made by another window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HistoryRevision([u8; 32]);
impl HistoryRevision {
    fn of(blocks: &[Value]) -> Self {
        let mut hash = Self::start(blocks.len());
        for block in blocks {
            Self::push(&mut hash, block);
        }
        Self(hash.finalize().into())
    }
    fn start(len: usize) -> Sha256 {
        let mut hash = Sha256::new();
        hash.update((len as u64).to_le_bytes());
        hash
    }
    fn push(hash: &mut Sha256, block: &Value) {
        fn size(hash: &mut Sha256, len: usize) {
            hash.update((len as u64).to_le_bytes());
        }
        fn value(hash: &mut Sha256, item: &Value) {
            match item {
                Value::Null => hash.update([0]),
                Value::Bool(boolean) => hash.update([1, u8::from(*boolean)]),
                Value::Number(number) => {
                    hash.update([2]);
                    // serde_json treats floating negative zero as equal to
                    // positive zero, while retaining its distinction from an integer.
                    let number = if number.is_f64() && number.as_f64() == Some(0.0) {
                        "0.0".into()
                    } else {
                        number.to_string()
                    };
                    size(hash, number.len());
                    hash.update(number.as_bytes());
                }
                Value::String(text) => {
                    hash.update([3]);
                    size(hash, text.len());
                    hash.update(text.as_bytes());
                }
                Value::Array(values) => {
                    hash.update([4]);
                    size(hash, values.len());
                    for item in values {
                        value(hash, item);
                    }
                }
                Value::Object(fields) => {
                    hash.update([5]);
                    size(hash, fields.len());
                    // Be canonical even if another crate enables preserve_order.
                    let mut fields: Vec<_> = fields.iter().collect();
                    fields.sort_unstable_by(|a, b| a.0.cmp(b.0));
                    for (key, item) in fields {
                        size(hash, key.len());
                        hash.update(key.as_bytes());
                        value(hash, item);
                    }
                }
            }
        }
        value(hash, block);
    }
    fn matches(&self, blocks: &[Value]) -> bool {
        *self == Self::of(blocks)
    }
    /// Revision over row metadata for whole-history row stores. Reading the
    /// small ids and content hashes avoids re-hashing a 15 MB transcript on
    /// every save or conflict check.
    fn start_row() -> Sha256 {
        let mut hash = Sha256::new();
        hash.update([0x52]);
        hash
    }
    fn finish_row(hash: Sha256) -> Self {
        Self(hash.finalize().into())
    }
}

/// Every scalar column of `sessions`, without the transcript. SQLite stores
/// `blocks_json` in the middle of the row, so reading any later column walks
/// every overflow page of the conversation; this index answers from its own
/// small pages instead.
const METADATA_INDEX: &str = "sessions_metadata_idx";

/// A blob write merged and encoded away from the writer lock.
#[derive(Debug)]
pub struct PreparedWrite {
    id: i64,
    original: String,
    ticket: (i64, u64),
    blocks_json: String,
    has_user: bool,
    draft: bool,
    updated_at: Option<u64>,
    queued_json: Option<String>,
    revision: HistoryRevision,
    next: Vec<Value>,
}

/// `id` first, so lookups by session can seek; the rest in table order.
fn metadata_columns(conn: &Connection) -> Result<Vec<String>, String> {
    let mut query =
        sql(conn.prepare("SELECT name FROM pragma_table_info('sessions') ORDER BY cid"))?;
    let names = sql(query.query_map([], |row| row.get::<_, String>(0)))?
        .collect::<rusqlite::Result<Vec<_>>>();
    let mut columns = vec!["id".to_string()];
    columns.extend(
        sql(names)?
            .into_iter()
            .filter(|name| name != "id" && name != "blocks_json"),
    );
    Ok(columns)
}

fn indexed_metadata_columns(conn: &Connection) -> Result<Vec<String>, String> {
    let mut query = sql(conn.prepare("SELECT name FROM pragma_index_info(?1) ORDER BY seqno"))?;
    let names = sql(query.query_map([METADATA_INDEX], |row| row.get::<_, String>(0)))?
        .collect::<rusqlite::Result<Vec<_>>>();
    sql(names)
}

/// Adds the index, or rebuilds it when the table gained columns. A database
/// that refuses it still works through the table itself.
fn ensure_metadata_index(conn: &Connection) -> Result<bool, String> {
    let columns = metadata_columns(conn)?;
    if indexed_metadata_columns(conn)? == columns {
        return Ok(true);
    }
    let list = columns
        .iter()
        .map(|name| format!("\"{}\"", name.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(",");
    let created = conn.execute_batch(&format!(
        "SAVEPOINT metadata_index;
         DROP INDEX IF EXISTS {METADATA_INDEX};
         CREATE INDEX {METADATA_INDEX} ON sessions({list});
         RELEASE metadata_index;"
    ));
    if let Err(error) = created {
        let _ = conn.execute_batch("ROLLBACK TO metadata_index; RELEASE metadata_index;");
        eprintln!("Session metadata index unavailable: {error}");
        return Ok(false);
    }
    Ok(true)
}

const BLOCK_KEYS_MIGRATION: &str = "bot-block-keys";

fn migration_applied(conn: &Connection, name: &str) -> Result<bool, String> {
    if !has_main_table(conn, "native_migrations")? {
        return Ok(false);
    }
    sql(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM native_migrations WHERE name=?1)",
        [name],
        |row| row.get(0),
    ))
}

fn record_migration(conn: &Connection, name: &str) -> Result<(), String> {
    sql(conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS native_migrations(name TEXT PRIMARY KEY, applied_at INTEGER NOT NULL);",
    ))?;
    sql(conn.execute(
        "INSERT OR IGNORE INTO native_migrations(name,applied_at) VALUES(?1,?2)",
        params![name, crate::time::now_ms() as i64],
    ))?;
    Ok(())
}

fn sql<T>(result: rusqlite::Result<T>) -> Result<T, String> {
    result.map_err(|e| e.to_string())
}
fn parse<T: serde::de::DeserializeOwned>(raw: &str) -> Result<T, String> {
    serde_json::from_str(raw).map_err(|e| e.to_string())
}
/// Desktop app CLI requests name children `app-<caller>-<request>`.
/// Both parts can contain hyphens, so the longest existing caller wins.
fn started_caller<'a>(id: &'a str, ids: &HashSet<String>) -> Option<&'a str> {
    let rest = id.strip_prefix("app-")?;
    rest.match_indices('-')
        .rev()
        .map(|(index, _)| &rest[..index])
        .find(|candidate| ids.contains(*candidate))
}
pub(super) fn encode<T: serde::Serialize>(value: &T) -> Result<String, String> {
    serde_json::to_string(value).map_err(|e| e.to_string())
}
/// What a block contributes to the row-store full-text search column.
pub(super) fn block_search_text(block: &Value) -> String {
    [
        block["text"].as_str(),
        block["tool"]["title"].as_str(),
        block["tool"]["detail"].as_str(),
        block["image"]["name"].as_str(),
        block["image"]["alt"].as_str(),
        block["tool"]["preview"]["path"].as_str(),
        block["tool"]["preview"]["query"].as_str(),
        block["tool"]["preview"]["output"].as_str(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("\n")
    .to_lowercase()
}
/// Cheap change detector for a stored block row: 64-bit FNV-1a over the
/// encoded JSON. Revision guards only need equality, not cryptographic strength.
pub(super) fn block_content_hash(raw: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in raw.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}
const ROW_BLOCKS_MIGRATION: &str = "row-blocks-v1";
fn ensure_row_tables(conn: &Connection) -> Result<(), String> {
    sql(conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS bot_transcripts (
           session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
           window INTEGER NOT NULL DEFAULT 1,
           revision INTEGER NOT NULL DEFAULT 0
         );
         CREATE TABLE IF NOT EXISTS bot_turns (
           session_id TEXT NOT NULL REFERENCES bot_transcripts(session_id) ON DELETE CASCADE,
           seq INTEGER NOT NULL,
           PRIMARY KEY (session_id, seq)
         );
         CREATE TABLE IF NOT EXISTS bot_blocks (
           session_id TEXT NOT NULL REFERENCES bot_transcripts(session_id) ON DELETE CASCADE,
           seq INTEGER NOT NULL,
           block_id TEXT NOT NULL,
           block_json TEXT NOT NULL,
           search_text TEXT NOT NULL DEFAULT '',
           is_user INTEGER NOT NULL DEFAULT 0,
           is_draft INTEGER NOT NULL DEFAULT 0,
           content_hash TEXT NOT NULL DEFAULT '',
           PRIMARY KEY (session_id, seq),
           UNIQUE (session_id, block_id)
         );
         CREATE INDEX IF NOT EXISTS bot_blocks_user ON bot_blocks(session_id, is_user, is_draft);",
    ))?;
    if !table_has_column(conn, "bot_transcripts", "window")? {
        sql(conn.execute_batch(
            "ALTER TABLE bot_transcripts ADD COLUMN window INTEGER NOT NULL DEFAULT 1;",
        ))?;
    }
    if !table_has_column(conn, "bot_blocks", "content_hash")? {
        sql(conn.execute_batch(
            "ALTER TABLE bot_blocks ADD COLUMN content_hash TEXT NOT NULL DEFAULT '';",
        ))?;
    }
    if !table_has_column(conn, "bot_transcripts", "revision")? {
        sql(conn.execute_batch(
            "ALTER TABLE bot_transcripts ADD COLUMN revision INTEGER NOT NULL DEFAULT 0;",
        ))?;
    }
    sql(conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS bot_blocks_meta ON bot_blocks(session_id, seq, block_id, content_hash);
         CREATE TRIGGER IF NOT EXISTS bot_blocks_rev_insert AFTER INSERT ON bot_blocks
         BEGIN UPDATE bot_transcripts SET revision=revision+1 WHERE session_id=NEW.session_id; END;
         CREATE TRIGGER IF NOT EXISTS bot_blocks_rev_update AFTER UPDATE OF block_json ON bot_blocks
         BEGIN UPDATE bot_transcripts SET revision=revision+1 WHERE session_id=NEW.session_id; END;
         CREATE TRIGGER IF NOT EXISTS bot_blocks_rev_delete AFTER DELETE ON bot_blocks
         BEGIN UPDATE bot_transcripts SET revision=revision+1 WHERE session_id=OLD.session_id; END;",
    ))?;
    Ok(())
}
/// Copies each blob session into row storage once, after a consistent backup.
/// Re-running it skips rows that already have a `bot_transcripts` marker, so an
/// interrupted or repeated open converges to the same state.
fn migrate_sessions_to_row_blocks(conn: &Connection, path: &Path) -> Result<(), String> {
    ensure_row_tables(conn)?;
    let pending: Vec<(String, String)> = {
        let mut query = sql(conn.prepare(
            "SELECT s.id,s.blocks_json FROM sessions s
             WHERE NOT EXISTS (SELECT 1 FROM bot_transcripts t WHERE t.session_id=s.id)",
        ))?;
        let rows = sql(query.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        }))?;
        sql(rows.collect())?
    };
    if pending.is_empty() {
        if !migration_applied(conn, ROW_BLOCKS_MIGRATION)? {
            record_migration(conn, ROW_BLOCKS_MIGRATION)?;
        }
        return Ok(());
    }
    if path != Path::new(":memory:") && path.exists() {
        let mut backup = path.as_os_str().to_owned();
        backup.push(".pre-row-blocks.bak");
        let backup = PathBuf::from(backup);
        if !backup.exists() {
            let target = backup.to_string_lossy().into_owned();
            sql(conn.execute("VACUUM INTO ?1", [&target]))?;
        }
    }
    let tx = sql(conn.unchecked_transaction())?;
    for (session, raw) in pending {
        let mut blocks: Vec<Value> = match parse(&raw) {
            Ok(blocks) => blocks,
            Err(_) => continue,
        };
        let mut seen = HashSet::new();
        for (ix, block) in blocks.iter_mut().enumerate() {
            let mut id = block["id"].as_str().unwrap_or("").to_owned();
            if id.is_empty() || seen.contains(&id) {
                id = format!("migrated-{}-{}", session, ix + 1);
                if let Some(object) = block.as_object_mut() {
                    object.insert("id".into(), Value::String(id.clone()));
                }
            }
            seen.insert(id);
        }
        sql(tx.execute(
            "INSERT OR IGNORE INTO bot_transcripts(session_id,window) VALUES(?1,0)",
            [&session],
        ))?;
        sql(tx.execute("DELETE FROM bot_blocks WHERE session_id=?1", [&session]))?;
        for (ix, block) in blocks.iter().enumerate() {
            let id = block["id"].as_str().unwrap_or("");
            let encoded = encode(block)?;
            sql(tx.execute(
                "INSERT INTO bot_blocks(session_id,seq,block_id,block_json,search_text,is_user,is_draft,content_hash)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                params![
                    session,
                    ix as i64 + 1,
                    id,
                    encoded,
                    block_search_text(block),
                    block["role"] == "user",
                    block["draft"] == true,
                    block_content_hash(&encoded),
                ],
            ))?;
        }
        let stored: i64 = sql(tx.query_row(
            "SELECT count(*) FROM bot_blocks WHERE session_id=?1",
            [&session],
            |row| row.get(0),
        ))?;
        if stored != blocks.len() as i64 {
            return Err(format!(
                "Row-block migration wrote {stored} rows for {session}, expected {}; legacy history preserved",
                blocks.len()
            ));
        }
        sql(tx.execute(
            "UPDATE sessions SET blocks_json='[]' WHERE id=?1",
            [&session],
        ))?;
    }
    sql(tx.commit())?;
    record_migration(conn, ROW_BLOCKS_MIGRATION)?;
    Ok(())
}
pub(crate) fn handle(id: &str) -> i64 {
    let bytes = Sha256::digest(id.as_bytes());
    (i64::from_le_bytes(bytes[..8].try_into().unwrap()) & ((1_i64 << 53) - 1)).max(1)
}
pub(super) fn has_table(conn: &Connection, table: &str) -> Result<bool, String> {
    sql(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type IN ('table','view') AND name=?1)
            OR EXISTS(SELECT 1 FROM sqlite_temp_master WHERE type IN ('table','view') AND name=?1)",
        [table],
        |r| r.get(0),
    ))
}
fn has_main_table(conn: &Connection, table: &str) -> Result<bool, String> {
    sql(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        [table],
        |r| r.get(0),
    ))
}

const LEGACY_BLOCK_KEYS: [(&str, &str); 4] = [
    ("monoCard", "botCard"),
    ("monoSpawnedSessions", "botSpawnedSessions"),
    ("monoHabit", "botHabit"),
    ("monoSessionCompletion", "botSessionCompletion"),
];

fn rename_block_keys(value: &mut Value) -> bool {
    match value {
        Value::Object(fields) => {
            let mut changed = false;
            for (old, new) in LEGACY_BLOCK_KEYS {
                if let Some(old_value) = fields.remove(old) {
                    fields.entry(new.to_owned()).or_insert(old_value);
                    changed = true;
                }
            }
            for field in fields.values_mut() {
                changed |= rename_block_keys(field);
            }
            changed
        }
        Value::Array(items) => {
            let mut changed = false;
            for item in items {
                changed |= rename_block_keys(item);
            }
            changed
        }
        _ => false,
    }
}

/// Renames the legacy SQLite transcript tables (and the JSON keys inside their
/// blocks) to their current names. The keys are looked for once per database:
/// the search reads every saved conversation in full.
fn migrate_transcript_tables(conn: &Connection) -> Result<(), String> {
    let mut renamed = false;
    for (old, new) in [
        ("mono_transcripts", "bot_transcripts"),
        ("mono_turns", "bot_turns"),
        ("mono_blocks", "bot_blocks"),
    ] {
        if has_main_table(conn, old)? && !has_main_table(conn, new)? {
            sql(conn.execute_batch(&format!("ALTER TABLE {old} RENAME TO {new};")))?;
            renamed = true;
        }
    }
    let old_index = sql(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='index' AND name='mono_blocks_user')",
        [],
        |r| r.get::<_, bool>(0),
    ))?;
    if old_index && has_main_table(conn, "bot_blocks")? {
        sql(conn.execute_batch(
            "DROP INDEX IF EXISTS mono_blocks_user;
             CREATE INDEX IF NOT EXISTS bot_blocks_user ON bot_blocks(session_id, is_user, is_draft);",
        ))?;
    }
    if !renamed && migration_applied(conn, BLOCK_KEYS_MIGRATION)? {
        return Ok(());
    }
    if has_main_table(conn, "bot_blocks")? {
        let rows: Vec<(i64, String)> = {
            let mut query = sql(conn.prepare(
                "SELECT rowid,block_json FROM bot_blocks
                 WHERE instr(block_json,'\"monoCard\"')>0 OR instr(block_json,'\"monoSpawnedSessions\"')>0
                 OR instr(block_json,'\"monoHabit\"')>0 OR instr(block_json,'\"monoSessionCompletion\"')>0",
            ))?;
            let rows = sql(query.query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            }))?;
            sql(rows.collect())?
        };
        for (rowid, raw) in rows {
            let Ok(mut value) = serde_json::from_str::<Value>(&raw) else {
                continue;
            };
            if rename_block_keys(&mut value) {
                sql(conn.execute(
                    "UPDATE bot_blocks SET block_json=?2 WHERE rowid=?1",
                    params![rowid, encode(&value)?],
                ))?;
            }
        }
    }
    let rows: Vec<(String, String)> = {
        let mut query = sql(conn.prepare(
            "SELECT id,blocks_json FROM sessions
             WHERE instr(blocks_json,'\"monoCard\"')>0 OR instr(blocks_json,'\"monoSpawnedSessions\"')>0
             OR instr(blocks_json,'\"monoHabit\"')>0 OR instr(blocks_json,'\"monoSessionCompletion\"')>0",
        ))?;
        let rows = sql(query.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        }))?;
        sql(rows.collect())?
    };
    for (id, raw) in rows {
        let Ok(mut value) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        if rename_block_keys(&mut value) {
            sql(conn.execute(
                "UPDATE sessions SET blocks_json=?2 WHERE id=?1",
                params![id, encode(&value)?],
            ))?;
        }
    }
    record_migration(conn, BLOCK_KEYS_MIGRATION)
}

/// Read-only connections cannot rename tables. Expose legacy transcript tables
/// through temporary views so reads and `--check-data` keep working.
fn alias_legacy_tables(conn: &Connection) -> Result<(), String> {
    for (old, new) in [
        ("mono_transcripts", "bot_transcripts"),
        ("mono_turns", "bot_turns"),
        ("mono_blocks", "bot_blocks"),
    ] {
        if has_main_table(conn, old)? && !has_main_table(conn, new)? {
            sql(conn.execute_batch(&format!(
                "CREATE TEMP VIEW IF NOT EXISTS {new} AS SELECT * FROM main.{old}"
            )))?;
        }
    }
    Ok(())
}

fn table_has_column(conn: &Connection, table: &str, column: &str) -> Result<bool, String> {
    sql(conn.query_row(
        &format!("SELECT EXISTS(SELECT 1 FROM pragma_table_info('{table}') WHERE name=?1)"),
        [column],
        |row| row.get(0),
    ))
}

fn migrate_automation_json(value: &mut Value, data_dir: &Path) -> bool {
    let mut changed = false;
    match value {
        Value::Object(fields) => {
            if let Some(id) = fields.remove("monoId") {
                fields.entry("botId".to_owned()).or_insert(id);
                changed = true;
            }
            for key in ["cwd", "worktreeCwd", "project"] {
                if let Some(Value::String(path)) = fields.get_mut(key) {
                    if let Some(migrated) = crate::bot::migrate_bot_path(path, data_dir) {
                        *path = migrated;
                        changed = true;
                    }
                }
            }
            for field in fields.values_mut() {
                changed |= migrate_automation_json(field, data_dir);
            }
        }
        Value::Array(items) => {
            for item in items {
                changed |= migrate_automation_json(item, data_dir);
            }
        }
        _ => {}
    }
    changed
}

/// Rewrites persisted references to Bot workspaces from the old
/// `<data>/monos/<id>/workspace` path to `<data>/bots/<id>/workspace`.
fn migrate_bot_paths(conn: &Connection, has_worktree: bool, data_dir: &Path) -> Result<(), String> {
    let map = |value: &str| crate::bot::migrate_bot_path(value, data_dir);

    let session_rows: Vec<(i64, String, Option<String>)> = {
        let mut query = sql(conn.prepare(if has_worktree {
            "SELECT rowid,cwd,worktree_cwd FROM sessions"
        } else {
            "SELECT rowid,cwd,NULL FROM sessions"
        }))?;
        let rows = sql(query.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))))?;
        sql(rows.collect())?
    };
    for (rowid, cwd, worktree) in session_rows {
        if let Some(cwd) = map(&cwd) {
            sql(conn.execute(
                "UPDATE sessions SET cwd=?2 WHERE rowid=?1",
                params![rowid, cwd],
            ))?;
        }
        if has_worktree {
            if let Some(worktree) = worktree.as_deref().and_then(map) {
                sql(conn.execute(
                    "UPDATE sessions SET worktree_cwd=?2 WHERE rowid=?1",
                    params![rowid, worktree],
                ))?;
            }
        }
    }

    for (table, column, nullable) in [
        ("in_flight_sessions", "cwd", false),
        ("notes", "source_cwd", true),
        ("artifacts", "project", false),
        ("todos", "project", false),
    ] {
        if !has_main_table(conn, table)? || !table_has_column(conn, table, column)? {
            continue;
        }
        let rows: Vec<(i64, String)> = {
            let filter = if nullable {
                " WHERE source_cwd IS NOT NULL"
            } else {
                ""
            };
            let mut query =
                sql(conn.prepare(&format!("SELECT rowid,{column} FROM {table}{filter}")))?;
            let rows = sql(query.query_map([], |row| Ok((row.get(0)?, row.get(1)?))))?;
            sql(rows.collect())?
        };
        for (rowid, value) in rows {
            if let Some(value) = map(&value) {
                sql(conn.execute(
                    &format!("UPDATE {table} SET {column}=?2 WHERE rowid=?1"),
                    params![rowid, value],
                ))?;
            }
        }
    }

    for table in ["automations", "automation_undo"] {
        if !has_main_table(conn, table)? || !table_has_column(conn, table, "definition_json")? {
            continue;
        }
        let rows: Vec<(i64, String)> = {
            let mut query =
                sql(conn.prepare(&format!("SELECT rowid,definition_json FROM {table}")))?;
            let rows = sql(query.query_map([], |row| Ok((row.get(0)?, row.get(1)?))))?;
            sql(rows.collect())?
        };
        for (rowid, raw) in rows {
            let Ok(mut value) = serde_json::from_str::<Value>(&raw) else {
                continue;
            };
            if migrate_automation_json(&mut value, data_dir) {
                sql(conn.execute(
                    &format!("UPDATE {table} SET definition_json=?2 WHERE rowid=?1"),
                    params![rowid, encode(&value)?],
                ))?;
            }
        }
    }
    Ok(())
}

fn rename_workspace_field(fields: &mut serde_json::Map<String, Value>, old: &str, new: &str) {
    if let Some(value) = fields.remove(old) {
        fields.entry(new.to_owned()).or_insert(value);
    }
}

fn rename_title_tab(value: &mut Value) {
    if let Some(fields) = value.as_object_mut() {
        if let Some(tab) = fields.remove("Mono") {
            fields.entry("Bot".to_owned()).or_insert(tab);
        }
    }
}

/// Migrates the persisted workspace JSON written before Bots replaced the old
/// naming: preference keys, split-pane map and serialized `TitleTab::Mono`.
fn migrate_workspace_json(workspace: &mut Value) {
    let Some(object) = workspace.as_object_mut() else {
        return;
    };
    rename_workspace_field(object, "mono_panes", "bot_panes");
    rename_workspace_field(
        object,
        "project_rail_monos_pinned",
        "project_rail_bots_pinned",
    );
    for parent in ["preferences", "desktop_project_preferences"] {
        if let Some(fields) = object.get_mut(parent).and_then(Value::as_object_mut) {
            for (old, new) in [
                ("monos", "bots"),
                ("rail_monos_pinned", "rail_bots_pinned"),
                ("mono_menu_bar_icon", "bot_menu_bar_icon"),
            ] {
                rename_workspace_field(fields, old, new);
            }
        }
    }
    for field in ["title_order", "pinned_tabs"] {
        if let Some(items) = object.get_mut(field).and_then(Value::as_array_mut) {
            for item in items {
                rename_title_tab(item);
            }
        }
    }
    for field in ["scope_focus", "bot_panes"] {
        if let Some(map) = object.get_mut(field).and_then(Value::as_object_mut) {
            for value in map.values_mut() {
                rename_title_tab(value);
            }
        }
    }
}
/// Clock slack between a prompt's send time and its run's start.
const START_SLACK_MS: u64 = 1_000;
/// A prompt's run start. No run starts before its prompt was sent: an earlier
/// start was copied from another turn and marks a steer, not a new turn.
fn turn_start(block: &Value) -> Option<u64> {
    block["startedAt"].as_u64().filter(|at| {
        block["sentAt"]
            .as_u64()
            .is_none_or(|sent| at.saturating_add(START_SLACK_MS) >= sent)
    })
}
/// The shared schema spells a turn's model id as `provider:id`, except when
/// it is the session's current model, where the desktop spelling is kept.
fn projected_model_id(
    id: &str,
    provider: &str,
    session_provider: &str,
    session_model: &str,
) -> String {
    if provider == session_provider
        && super::legacy_import::native_model(session_model, session_provider).as_deref()
            == Some(id)
    {
        session_model.to_owned()
    } else if id.starts_with(&format!("{provider}:")) {
        id.to_owned()
    } else {
        format!("{provider}:{id}")
    }
}
/// Turn keys are row offsets, including invisible document/card metadata rows.
/// Never substitute the session's current model for missing historical provenance.
pub(super) fn project_turns(
    blocks: &[Value],
) -> Result<HashMap<usize, crate::agent::TurnInfo>, String> {
    let mut turns = HashMap::new();
    let mut offset = 0;
    let mut root_turn = None;
    for block in blocks {
        let rows = blocks::project(std::slice::from_ref(block))?;
        if let Some(prompt) = rows.iter().rposition(Row::is_prompt) {
            let model = &block["turnModel"];
            let duration = block["durationMs"].as_u64();
            let started_at = turn_start(block);
            let turn = offset + prompt + 1;
            if started_at.is_some() {
                root_turn = Some(turn);
            }
            let joined_turn =
                (block["role"] == "user" && block["sentAt"].is_number() && started_at.is_none())
                    .then_some(root_turn)
                    .flatten();
            let metrics = block
                .get("turnMetrics")
                .filter(|value| value.is_object())
                .and_then(|value| serde_json::from_value(value.clone()).ok());
            if model.is_object()
                || duration.is_some()
                || started_at.is_some()
                || metrics.is_some()
                || block["providerTurnId"].is_string()
                || joined_turn.is_some()
            {
                turns.insert(
                    offset + prompt + 1,
                    crate::agent::TurnInfo {
                        joined_turn,
                        provider_turn_id: block["providerTurnId"].as_str().map(str::to_owned),
                        provider: model["harness"].as_str().unwrap_or("").into(),
                        model: model["name"].as_str().unwrap_or("").into(),
                        model_id: model["id"].as_str().map(str::to_owned),
                        duration_ms: duration.unwrap_or(0),
                        duration_known: duration.is_some(),
                        started_at,
                        completed_at: started_at
                            .and_then(|at| at.checked_add(duration.unwrap_or(0))),
                        metrics,
                        stopped: block["nativeStopped"] == true,
                        responder_changed: block["responderChanged"] == true,
                    },
                );
            }
        }
        offset += rows.len();
    }
    Ok(turns)
}

impl Shared {
    pub(super) fn is_read_only(&self) -> bool {
        self.read_only
    }
}

impl Store {
    /// Open the same sessions, notes and reminders as the desktop app. Only a
    /// brand-new file gets a schema; existing schema/data is not migrated.
    pub fn open_desktop(path: &Path) -> Result<Self, String> {
        Self::open_shared(path, false, None, None)
    }
    pub fn read_desktop(path: &Path) -> Result<Self, String> {
        Self::open_shared(path, true, None, None)
    }
    #[cfg(test)]
    pub(crate) fn read_desktop_with_preferences_for_test(
        path: &Path,
        preferences: std::sync::Arc<crate::desktop_preferences::DesktopPreferences>,
    ) -> Result<Self, String> {
        Self::open_shared(path, true, Some(preferences), None)
    }
    #[cfg(test)]
    pub(crate) fn open_desktop_with_preferences_for_test(
        path: &Path,
        preferences: std::sync::Arc<crate::desktop_preferences::DesktopPreferences>,
    ) -> Result<Self, String> {
        Self::open_shared(path, false, Some(preferences), None)
    }
    fn open_shared(
        path: &Path,
        read_only: bool,
        preferences: Option<std::sync::Arc<crate::desktop_preferences::DesktopPreferences>>,
        snapshots: Option<Arc<Mutex<HashMap<i64, HistoryRevision>>>>,
    ) -> Result<Self, String> {
        let memory = path == Path::new(":memory:");
        let exists = !memory && path.exists();
        if !read_only && !exists {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        let flags = if read_only {
            OpenFlags::SQLITE_OPEN_READ_ONLY
        } else {
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE
        };
        let conn = sql(Connection::open_with_flags(path, flags))?;
        sql(conn.busy_timeout(std::time::Duration::from_secs(5)))?;
        sql(conn.execute_batch("PRAGMA foreign_keys=ON;"))?;
        if !read_only {
            // WAL plus NORMAL is durable across app crashes (a power cut can
            // lose only the newest commit); a larger page cache keeps the
            // shared conversation column warm between saves.
            let _ = conn.execute_batch(
                "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA cache_size=-65536;",
            );
        }
        if !exists && !read_only {
            sql(conn.execute_batch("PRAGMA journal_mode=WAL;"))?;
            let tx = sql(conn.unchecked_transaction())?;
            sql(tx.execute_batch(include_str!("shared_schema.sql")))?;
            sql(tx.commit())?;
        }
        let columns = sql(sql(conn.prepare("PRAGMA table_info(sessions)"))?
            .query_map([], |r| r.get::<_, String>(1)))?
        .collect::<rusqlite::Result<HashSet<_>>>()
        .map_err(|e| e.to_string())?;
        for required in [
            "id",
            "cwd",
            "harness",
            "model",
            "model_settings",
            "runtime_mode",
            "title",
            "provider_session_id",
            "blocks_json",
            "created_at",
            "updated_at",
        ] {
            if !columns.contains(required) {
                return Err(format!(
                    "Unsupported Native Code database: missing sessions.{required}. No schema changes were made."
                ));
            }
        }
        let metadata_index = if read_only {
            indexed_metadata_columns(&conn)? == metadata_columns(&conn)?
        } else {
            ensure_metadata_index(&conn)?
        };
        if !read_only {
            migrate_transcript_tables(&conn)?;
            migrate_sessions_to_row_blocks(&conn, path)?;
            if !memory {
                if let Some(data_dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
                    migrate_bot_paths(&conn, columns.contains("worktree_cwd"), data_dir)?;
                }
            }
            super::artifacts::ensure(&conn)?;
            super::todos::ensure(&conn)?;
        } else {
            alias_legacy_tables(&conn)?;
        }
        let (extras, extras_db) = settings::open(path, read_only)?;
        let store = Self {
            conn,
            path: path.into(),
            shared: Some(Shared {
                columns,
                ids: RefCell::new(HashMap::new()),
                extras: RefCell::new(extras),
                extras_db,
                snapshots: snapshots.unwrap_or_else(|| Arc::new(Mutex::new(HashMap::new()))),
                blocks_cache: RefCell::new(HashMap::new()),
                write_generations: RefCell::new(HashMap::new()),
                windows: RefCell::new(HashMap::new()),
                queues: RefCell::new(HashMap::new()),
                account_source: RefCell::new(None),
                preferences: preferences.unwrap_or_else(|| {
                    std::sync::Arc::new(
                        path.parent()
                            .filter(|_| !memory)
                            .map(crate::desktop_preferences::DesktopPreferences::load)
                            .unwrap_or_default(),
                    )
                }),
                read_only,
                metadata_index,
            }),
            todo_listeners: std::sync::Mutex::new(Vec::new()),
        };
        // Register only identities here. No blocks_json is read at startup.
        let mut query = sql(store
            .conn
            .prepare(&format!("SELECT id FROM {}", store.shared_metadata())))?;
        for id in sql(query.query_map([], |r| r.get::<_, String>(0)))? {
            store.shared_register(&sql(id)?)?;
        }
        drop(query);
        if !read_only {
            store.migrate_notes_to_todos()?;
            if let Some(conn) = store.native_db() {
                super::usage_ledger::ensure(conn)?;
            }
        }
        Ok(store)
    }
    pub fn uses_desktop_schema(&self) -> bool {
        self.shared.is_some()
    }
    /// Where native-only tables live: the sidecar beside a desktop database,
    /// which the desktop schema never sees, or a prototype database itself.
    pub(super) fn native_db(&self) -> Option<&Connection> {
        match &self.shared {
            Some(shared) => shared.extras_db.as_ref(),
            None => Some(&self.conn),
        }
    }
    /// A read-only snapshot of desktop preferences, shared by this store's
    /// consumers. Reopening the store refreshes it without per-message WebKit I/O.
    pub fn desktop_preferences(&self) -> Option<&crate::desktop_preferences::DesktopPreferences> {
        self.shared
            .as_ref()
            .map(|shared| shared.preferences.as_ref())
    }

    pub(super) fn shared_search_reader(&self) -> Result<Self, String> {
        Self::open_shared(
            &self.path,
            true,
            self.shared
                .as_ref()
                .map(|shared| shared.preferences.clone()),
            self.shared.as_ref().map(|shared| shared.snapshots.clone()),
        )
    }
    /// Resolve only a persisted identity; unlike CLI handle parsing this never
    /// treats a stale numeric-looking desktop ID as an existing session.
    pub fn resolve_existing_session_id(&self, id: &str) -> Option<i64> {
        if self.shared.is_some() {
            let exists = self
                .conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1)",
                    [id],
                    |r| r.get::<_, bool>(0),
                )
                .ok()?;
            return exists.then(|| self.shared_register(id).ok()).flatten();
        }
        let id = id.parse::<i64>().ok()?;
        self.sessions()
            .ok()?
            .iter()
            .any(|s| s.id == id)
            .then_some(id)
    }
    /// UI handles are stable hashes; the database always retains its original IDs.
    pub fn persisted_session_id(&self, id: i64) -> Result<String, String> {
        if id < 0 {
            if let Some(remote) = self.remote_session(id)? {
                return Ok(format!(
                    "remote:{}:{}",
                    remote.project.environment_id,
                    remote.session_id.unwrap_or_else(|| id.to_string())
                ));
            }
        }
        if let Some(shared) = &self.shared {
            if let Some(original) = shared.ids.borrow().get(&id).cloned() {
                return Ok(original);
            }
            return self.shared_resolve_persisted_id(id);
        }
        Ok(id.to_string())
    }
    /// A cached read connection registers only the identities that existed
    /// when it opened; sessions created later are known only to the writer.
    /// Resolve a missing handle from the database and remember it, so a
    /// reader never reports a live session as gone.
    fn shared_resolve_persisted_id(&self, id: i64) -> Result<String, String> {
        let mut query = sql(self
            .conn
            .prepare(&format!("SELECT id FROM {}", self.shared_metadata())))?;
        let ids = sql(query.query_map([], |row| row.get::<_, String>(0)))?;
        for original in ids {
            let original = sql(original)?;
            if handle(&original) == id {
                self.shared_register(&original)?;
                return Ok(original);
            }
        }
        Err("Session no longer exists".into())
    }
    pub fn resolve_session_id(&self, id: &str) -> Result<i64, String> {
        if let Some(shared) = &self.shared {
            if let Some((key, _)) = shared
                .ids
                .borrow()
                .iter()
                .find(|(_, value)| value.as_str() == id)
            {
                return Ok(*key);
            }
            if sql(self.conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1)",
                [id],
                |r| r.get::<_, bool>(0),
            ))? {
                return self.shared_register(id);
            }
        }
        id.parse::<i64>().map_err(|_| "Unknown session ID".into())
    }
    pub(super) fn shared_register(&self, id: &str) -> Result<i64, String> {
        let key = handle(id);
        let mut ids = self.shared.as_ref().unwrap().ids.borrow_mut();
        if ids.get(&key).is_some_and(|existing| existing != id) {
            return Err("Session identity collision; the database has not been modified".into());
        }
        ids.insert(key, id.into());
        Ok(key)
    }
    pub(super) fn shared_writable(&self) -> Result<(), String> {
        if self.shared.as_ref().unwrap().read_only {
            Err("This Native Code store is read-only".into())
        } else {
            Ok(())
        }
    }
    pub(super) fn shared_field(&self, name: &str, fallback: &str) -> String {
        if self.shared.as_ref().unwrap().columns.contains(name) {
            name.into()
        } else {
            fallback.into()
        }
    }
    /// The `FROM` source for queries that need no transcript. The planner
    /// prefers the primary key for lookups by id, so the index is named.
    pub(super) fn shared_metadata(&self) -> &'static str {
        if self.shared.as_ref().unwrap().metadata_index {
            "sessions INDEXED BY sessions_metadata_idx"
        } else {
            "sessions"
        }
    }
    pub(super) fn shared_patch(&self, id: i64, fields: &[(&str, Value)]) -> Result<(), String> {
        self.shared_writable()?;
        let id = self.persisted_session_id(id)?;
        let fields: Vec<_> = fields
            .iter()
            .filter(|(name, _)| self.shared.as_ref().unwrap().columns.contains(*name))
            .collect();
        if fields.is_empty() {
            return Ok(());
        }
        let updates = fields
            .iter()
            .enumerate()
            .map(|(ix, (name, _))| format!("{name}=?{}", ix + 2))
            .collect::<Vec<_>>()
            .join(",");
        use rusqlite::types::{ToSqlOutput, Value as Owned, ValueRef};
        let mut values = vec![ToSqlOutput::Owned(Owned::Text(id))];
        values.extend(fields.iter().map(|(_, v)| match v {
            Value::Null => ToSqlOutput::Owned(Owned::Null),
            Value::Bool(v) => ToSqlOutput::Owned(Owned::Integer(i64::from(*v))),
            Value::Number(v) => ToSqlOutput::Owned(Owned::Integer(v.as_i64().unwrap_or(i64::MAX))),
            Value::String(v) => ToSqlOutput::Borrowed(ValueRef::Text(v.as_bytes())),
            v => ToSqlOutput::Owned(Owned::Text(v.to_string())),
        }));
        sql(self.conn.execute(
            &format!("UPDATE sessions SET {updates} WHERE id=?1"),
            rusqlite::params_from_iter(values),
        ))?;
        Ok(())
    }
    pub(super) fn shared_setting(&self, key: &str) -> Result<Option<String>, String> {
        if let Some((id, message)) = key
            .strip_prefix("bot-delivered:")
            .and_then(|v| v.split_once(':'))
        {
            if let Ok(id) = id.parse::<i64>() {
                if self.shared_delivered(id, message)? {
                    return Ok(Some("1".into()));
                }
            }
        }
        Ok(self
            .shared
            .as_ref()
            .unwrap()
            .extras
            .borrow()
            .get(key)
            .cloned())
    }
    pub(super) fn shared_save_setting(&self, key: &str, value: &str) -> Result<(), String> {
        self.shared_save_settings(&[(key, value)])
    }
    pub(super) fn shared_save_settings(&self, entries: &[(&str, &str)]) -> Result<(), String> {
        self.shared_writable()?;
        let shared = self.shared.as_ref().unwrap();
        let mut changed = Vec::new();
        {
            let extras = shared.extras.borrow();
            for (key, value) in entries.iter().copied() {
                if extras.get(key).is_none_or(|old| old.as_str() != value) {
                    changed.push((key, value));
                }
            }
        }
        if changed.is_empty() {
            return Ok(());
        }
        if let Some(conn) = &shared.extras_db {
            let tx = sql(conn.unchecked_transaction())?;
            for &(key, value) in &changed {
                sql(tx.execute(
                    "INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                    params![key, value],
                ))?;
            }
            sql(tx.commit())?;
        }
        // Publish only committed values. A failed save must remain retryable.
        let mut extras = shared.extras.borrow_mut();
        for (key, value) in changed {
            extras.insert(key.into(), value.into());
        }
        Ok(())
    }
    pub(super) fn shared_sessions(&self) -> Result<Vec<Session>, String> {
        let columns = [
            "id",
            "title",
            "harness",
            "cwd",
            "provider_session_id",
            "updated_at",
        ]
        .into_iter()
        .map(str::to_string)
        .chain(
            [
                (
                    "has_user_message",
                    "CASE WHEN blocks_json!='[]' THEN 1 ELSE 0 END",
                ),
                ("archived", "0"),
                ("pinned", "0"),
                ("linked_work_item_json", "NULL"),
                ("sidebar_hidden", "0"),
            ]
            .into_iter()
            .map(|(name, default)| self.shared_field(name, default)),
        )
        .collect::<Vec<_>>()
        .join(",");
        let source = self.shared_metadata();
        let mut filters = vec!["1=1".to_string()];
        if self.shared.as_ref().unwrap().columns.contains("inbox_ask") {
            filters.push("inbox_ask IS NULL".into());
        }
        if has_table(&self.conn, "orchestration_workers")? {
            filters.push("id NOT IN (SELECT session_id FROM orchestration_workers)".into());
        }
        let mut query = sql(self.conn.prepare(&format!(
            "SELECT {columns} FROM {source} WHERE {} ORDER BY updated_at DESC,id",
            filters.join(" AND ")
        )))?;
        let mut rows = sql(query.query([]))?;
        let mut result = Vec::new();
        let mut hidden = HashSet::new();
        let mut originals = HashMap::new();
        while let Some(row) = sql(rows.next())? {
            let original: String = sql(row.get(0))?;
            let id = self.shared_register(&original)?;
            if sql(row.get::<_, bool>(10))? {
                hidden.insert(id);
            }
            originals.insert(id, original);
            result.push(Session {
                id,
                title: sql(row.get(1))?,
                provider: sql(row.get(2))?,
                cwd: sql(row.get(3))?,
                provider_id: sql(row.get(4))?,
                updated_at: sql(row.get::<_, i64>(5))?.max(0) as u64,
                has_messages: sql(row.get(6))?,
                archived: sql(row.get(7))?,
                pinned: sql(row.get(8))?,
                work_item: sql(row.get::<_, Option<String>>(9))?.and_then(|raw| parse(&raw).ok()),
            });
        }
        // Keep the source sidebar's compatibility exception for hidden
        // /operator launches. A Bot's own hidden conversation cannot be a
        // listed caller. The UI also checks project/worktree and Bot scope.
        let shown: HashMap<_, _> = result
            .iter()
            .filter(|s| !hidden.contains(&s.id) && s.has_messages)
            .map(|s| (originals[&s.id].clone(), s.cwd.clone()))
            .collect();
        let shown_ids = shown.keys().cloned().collect();
        result.retain(|s| {
            !hidden.contains(&s.id)
                || started_caller(&originals[&s.id], &shown_ids)
                    .is_some_and(|caller| shown[caller] == s.cwd)
        });
        Ok(result)
    }
    pub(super) fn shared_create(&self, provider: &str, cwd: &str) -> Result<Session, String> {
        self.shared_create_named(provider, cwd, &crate::accounts::request_id())
            .map(|(session, _)| session)
    }
    pub(super) fn shared_create_named(
        &self,
        provider: &str,
        cwd: &str,
        original: &str,
    ) -> Result<(Session, bool), String> {
        self.shared_writable()?;
        let label = crate::provider::Kind::parse(provider)
            .ok_or_else(|| format!("Unknown provider: {provider}"))?
            .label();
        let id = self.shared_register(original)?;
        let exists: bool = sql(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1)",
            [original],
            |row| row.get(0),
        ))?;
        if exists {
            let existing = self
                .shared_sessions()?
                .into_iter()
                .find(|s| s.id == id)
                .ok_or("The session created by this request was removed")?;
            if existing.provider != provider
                || crate::files::path_key(&existing.cwd) != crate::files::path_key(cwd)
            {
                return Err("Request ID was already used for another session".into());
            }
            return Ok((existing, false));
        }
        let now = crate::time::now_ms().min(i64::MAX as u64) as i64;
        let title = format!("New {label} session");
        sql(self.conn.execute("INSERT INTO sessions(id,cwd,harness,model,model_settings,runtime_mode,title,blocks_json,created_at,updated_at)
            VALUES(?1,?2,?3,?4,'{}','supervised',?5,'[]',?6,?6)",
            params![original,cwd,provider,format!("{provider}:default"),title,now]))?;
        if has_main_table(&self.conn, "bot_transcripts")? {
            sql(self.conn.execute(
                "INSERT OR IGNORE INTO bot_transcripts(session_id,window) VALUES(?1,0)",
                [&original],
            ))?;
        }
        Ok((
            Session {
                id,
                title,
                provider: provider.into(),
                cwd: cwd.into(),
                provider_id: None,
                has_messages: false,
                updated_at: now as u64,
                archived: false,
                pinned: false,
                work_item: None,
            },
            true,
        ))
    }
    pub(super) fn shared_session_snippets(
        &self,
        wanted: &[(i64, u64)],
    ) -> Result<HashMap<i64, String>, String> {
        let mut found = HashMap::new();
        let shared = self.shared.as_ref().unwrap();
        let extras = shared.extras.borrow();
        for &(id, updated_at) in wanted {
            let key = format!("session-snippet:{id}");
            let Some(raw) = extras.get(&key) else {
                continue;
            };
            if let Ok(value) = serde_json::from_str::<Value>(raw) {
                if value["updated_at"].as_u64() == Some(updated_at) {
                    if let Some(text) = value["text"].as_str() {
                        found.insert(id, text.to_owned());
                    }
                }
            }
        }
        Ok(found)
    }
    pub(super) fn shared_session_account_id(&self, id: i64) -> Result<Option<String>, String> {
        let field = self.shared_field("provider_account_id", "NULL");
        let account: Option<Option<String>> = sql(self
            .conn
            .query_row(
                &format!("SELECT {field} FROM {} WHERE id=?1", self.shared_metadata()),
                [self.persisted_session_id(id)?],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional())?;
        Ok(account.map(|account| account.unwrap_or_else(|| crate::accounts::DEFAULT.into())))
    }
    /// Updates one turn receipt in the sidecar settings without decoding or
    /// rewriting the conversation blocks.
    pub(super) fn shared_save_turn_info(
        &self,
        id: i64,
        turn: usize,
        info: &crate::agent::TurnInfo,
    ) -> Result<(), String> {
        self.shared_writable()?;
        let key = format!("agent:{id}");
        let mut settings: Settings = self
            .shared_setting(&key)?
            .map(|raw| parse(&raw))
            .transpose()?
            .unwrap_or_default();
        settings.turns.insert(turn, info.clone());
        self.shared_save_setting(&key, &encode(&settings)?)
    }
    pub(super) fn shared_agent(&self, id: i64) -> Result<Option<Settings>, String> {
        let fields = ["harness", "model", "model_settings", "runtime_mode"]
            .into_iter()
            .map(str::to_owned)
            .chain(
                ["worktree_cwd", "worktree_removed", "provider_account_id"]
                    .into_iter()
                    .map(|name| self.shared_field(name, "NULL")),
            )
            .chain([
                "cwd".to_owned(),
                "provider_session_id".to_owned(),
                self.shared_field(
                    "has_user_message",
                    "CASE WHEN blocks_json!='[]' THEN 1 ELSE 0 END",
                ),
            ])
            .collect::<Vec<_>>()
            .join(",");
        let raw = sql(self
            .conn
            .query_row(
                &format!(
                    "SELECT {fields} FROM {} WHERE id=?1",
                    self.shared_metadata()
                ),
                [self.persisted_session_id(id)?],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, Option<String>>(4)?,
                        r.get::<_, Option<bool>>(5)?,
                        r.get::<_, Option<String>>(6)?,
                        r.get::<_, String>(7)?,
                        r.get::<_, Option<String>>(8)?,
                        r.get::<_, bool>(9)?,
                    ))
                },
            )
            .optional())?;
        let Some((
            provider,
            model,
            controls,
            access,
            cwd,
            removed,
            account,
            project,
            provider_id,
            has_messages,
        )) = raw
        else {
            return Ok(None);
        };
        let mut controls: HashMap<String, String> = parse(&controls)?;
        let mut settings: Settings = self
            .shared_setting(&format!("agent:{id}"))?
            .map(|raw| parse(&raw))
            .transpose()?
            .unwrap_or_default();
        settings.model = super::legacy_import::native_model(&model, &provider);
        // A prior native launch may have created an untouched default blank.
        // Seed only that blank, never a saved or resumed conversation's model.
        let default_controls = controls.iter().all(|(key, value)| {
            (key == "fast" && value == "false") || (key == "serviceTier" && value == "default")
        });
        if settings.model.is_none()
            && default_controls
            && settings.revision == 0
            && !has_messages
            && provider_id.is_none()
        {
            if let Some(defaults) = self
                .desktop_preferences()
                .and_then(|preferences| preferences.session_defaults(&provider, &project))
            {
                settings.model = defaults.model;
                controls = defaults.model_settings;
            }
        }
        settings.access = crate::agent::AccessMode::from_id(&access);
        settings.effort = [
            "effort",
            "reasoning",
            "reasoningEffort",
            "reasoning_effort",
            "variant",
        ]
        .into_iter()
        .find_map(|key| controls.get(key).cloned());
        settings.fast = controls.get("fast").is_some_and(|v| v == "true");
        settings.service_tier = controls.get("serviceTier").cloned();
        settings.thinking = controls.get("thinking").and_then(|s| s.parse().ok());
        settings.model_settings = controls;
        settings.worktree_cwd = cwd;
        settings.worktree_removed = removed.unwrap_or(false);
        settings.account.id = account.unwrap_or_else(|| crate::accounts::DEFAULT.into());
        // Desktop blocks are authoritative. Native-only legacy metadata remains
        // available, but cannot override a saved desktop turn's identity/time.
        let blocks = self.shared_blocks(id)?;
        for info in settings.turns.values_mut() {
            if info.provider.is_empty() {
                continue;
            }
            if let Some(id) = info.model_id.as_deref() {
                info.model_id = Some(projected_model_id(id, &info.provider, &provider, &model));
            }
        }
        settings.operator_enabled |= blocks.iter().any(|block| {
            block["role"] == "user"
                && block["draft"] != true
                && block["internal"] != true
                && (block["monocode"] == true
                    || ["mono", "monocode"].into_iter().any(|command| {
                        crate::composer::consume_command(
                            block["text"].as_str().unwrap_or_default(),
                            command,
                        )
                        .is_some()
                    }))
        });
        for (turn, source) in project_turns(&blocks)? {
            let info = settings.turns.entry(turn).or_default();
            if !source.provider.is_empty() {
                info.provider = source.provider;
            }
            if !source.model.is_empty() {
                info.model = source.model;
            }
            if source.model_id.is_some() {
                info.model_id = source.model_id;
            }
            if source.provider_turn_id.is_some() {
                info.provider_turn_id = source.provider_turn_id;
            }
            if source.joined_turn.is_some() {
                info.joined_turn = source.joined_turn;
            }
            if source.duration_known {
                info.duration_ms = source.duration_ms;
                info.duration_known = true;
            }
            if source.started_at.is_some() {
                info.started_at = source.started_at;
                info.completed_at = source.completed_at;
            }
            if source.metrics.is_some() {
                info.metrics = source.metrics;
            }
        }
        Ok(Some(settings))
    }
    pub(super) fn shared_save_agent(&self, id: i64, settings: &Settings) -> Result<(), String> {
        self.shared_save_turns(id, &settings.turns)?;
        self.shared_save_agent_preferences(id, settings)
    }
    /// Preference-only updates for validated operations which already preserve
    /// their source transcript inside a surrounding transaction (rewind and
    /// worktree cleanup). These must not re-save or re-index turn receipts.
    fn shared_save_agent_preferences(&self, id: i64, settings: &Settings) -> Result<(), String> {
        let current = self.shared_agent(id)?.unwrap_or_default();
        let mut controls = current.model_settings;
        controls.extend(settings.model_settings.clone());
        let effort_key = [
            "effort",
            "reasoning",
            "reasoningEffort",
            "reasoning_effort",
            "variant",
        ]
        .into_iter()
        .find(|key| controls.contains_key(*key))
        .unwrap_or("effort");
        if let Some(effort) = &settings.effort {
            controls.insert(effort_key.into(), effort.clone());
        } else {
            controls.remove(effort_key);
        }
        controls.insert("fast".into(), settings.fast.to_string());
        if let Some(tier) = &settings.service_tier {
            controls.insert("serviceTier".into(), tier.clone());
        }
        if let Some(thinking) = settings.thinking {
            controls.insert("thinking".into(), thinking.to_string());
        }
        let mut fields = vec![
            ("model_settings", json!(encode(&controls)?)),
            ("runtime_mode", json!(settings.access.id())),
            ("worktree_cwd", json!(settings.worktree_cwd)),
            ("worktree_removed", json!(settings.worktree_removed)),
            ("provider_account_id", json!(settings.account.id)),
        ];
        let (provider, saved_model): (String, String) = sql(self.conn.query_row(
            "SELECT harness,model FROM sessions WHERE id=?1",
            [self.persisted_session_id(id)?],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ))?;
        if settings.model != super::legacy_import::native_model(&saved_model, &provider) {
            let model = settings.model.as_deref().unwrap_or("default");
            let model = if provider == "claude" {
                model.strip_prefix("claude-").unwrap_or(model)
            } else {
                model
            };
            fields.push(("model", json!(format!("{provider}:{model}"))));
        }
        self.shared_patch(id, &fields)?;
        self.shared_save_setting(&format!("agent:{id}"), &encode(settings)?)
    }
    /// Add native turn receipts to their original desktop prompt objects.
    /// Unknown rich fields and existing provenance are retained verbatim.
    fn shared_save_turns(
        &self,
        id: i64,
        turns: &HashMap<usize, crate::agent::TurnInfo>,
    ) -> Result<(), String> {
        if turns.is_empty() {
            return Ok(());
        }
        self.shared_writable()?;
        let tx = sql(self.conn.unchecked_transaction())?;
        let mut blocks = self.shared_blocks(id)?;
        if self
            .shared
            .as_ref()
            .unwrap()
            .snapshots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&id)
            .is_some_and(|revision| *revision != self.shared_revision(id, &blocks))
        {
            return Err("This conversation changed in another window. Reopen it before saving; its data was preserved.".into());
        }
        let (session_provider, session_model): (String, String) = sql(self.conn.query_row(
            "SELECT harness,model FROM sessions WHERE id=?1",
            [self.persisted_session_id(id)?],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ))?;
        let mut offset = 0;
        let mut changed = false;
        for block in &mut blocks {
            let rows = blocks::project(std::slice::from_ref(block))?;
            let turn = rows
                .iter()
                .rposition(Row::is_prompt)
                .map(|prompt| offset + prompt + 1);
            offset += rows.len();
            let Some(info) = turn.and_then(|turn| turns.get(&turn)) else {
                continue;
            };
            let mut fields = Vec::new();
            if !info.provider.is_empty() && (!info.model.is_empty() || info.model_id.is_some()) {
                let mut model = json!({"harness":info.provider});
                if !info.model.is_empty() {
                    model["name"] = json!(info.model);
                }
                if let Some(id) = &info.model_id {
                    model["id"] = json!(projected_model_id(
                        id,
                        &info.provider,
                        &session_provider,
                        &session_model
                    ));
                }
                fields.push(("turnModel", model));
            }
            if info.has_duration() {
                fields.push(("durationMs", json!(info.duration_ms)));
            }
            if let Some(id) = &info.provider_turn_id {
                fields.push(("providerTurnId", json!(id)));
            }
            // Native stops leave no transcript block, unlike Tauri's "Stopped"
            // notice, so the receipt carries them for completion reports.
            if info.stopped {
                fields.push(("nativeStopped", json!(true)));
            }
            if info.responder_changed {
                fields.push(("responderChanged", json!(true)));
            }
            if let Some(at) = info.started_at {
                // A native root prompt is written with its send time before
                // its turn receipt arrives; the desktop schema calls it startedAt.
                // A message sent after that start is a steer, never its root.
                if block["id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with("gpui-"))
                    && block["startedAt"].is_null()
                    && block["sentAt"]
                        .as_u64()
                        .is_none_or(|sent| at.saturating_add(START_SLACK_MS) >= sent)
                {
                    block["startedAt"] = json!(at);
                    if block["sentAt"].as_u64() == Some(at) {
                        block.as_object_mut().unwrap().remove("sentAt");
                    }
                    changed = true;
                }
            }
            if let Some(metrics) = info.metrics.filter(|metrics| metrics.reported()) {
                fields.push(("turnMetrics", json!({"inputTokens":metrics.input_tokens,
                    "outputTokens":metrics.output_tokens,"cacheReadTokens":metrics.cache_read_tokens,
                    "cacheWriteTokens":metrics.cache_write_tokens,"cacheHitPercent":metrics.cache_hit_percent})));
            }
            for (key, value) in fields {
                if block[key].is_null() {
                    block[key] = value;
                    changed = true;
                } else if key == "turnModel" {
                    if info.responder_changed {
                        block[key] = value;
                        changed = true;
                    } else if let (Some(saved), Some(incoming)) =
                        (block[key].as_object_mut(), value.as_object())
                    {
                        for (name, value) in incoming {
                            if !saved.contains_key(name) {
                                saved.insert(name.clone(), value.clone());
                                changed = true;
                            }
                        }
                    }
                }
            }
        }
        if changed {
            self.shared_store_blocks(id, &blocks, &[])?;
        }
        sql(tx.commit())?;
        if changed {
            self.shared
                .as_ref()
                .unwrap()
                .snapshots
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id, self.shared_revision(id, &blocks));
        }
        Ok(())
    }
    pub(super) fn shared_context(&self, id: i64) -> Result<Option<Usage>, String> {
        let fields = format!(
            "{},{}",
            self.shared_field("context_used", "NULL"),
            self.shared_field("context_window", "NULL")
        );
        let (used, window) = sql(self.conn.query_row(
            &format!(
                "SELECT {fields} FROM {} WHERE id=?1",
                self.shared_metadata()
            ),
            [self.persisted_session_id(id)?],
            |r| Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, Option<i64>>(1)?)),
        ))?;
        Ok(used.filter(|u| *u >= 0).map(|used| Usage {
            used: used as u64,
            window: window.filter(|w| *w > 0).map(|w| w as u64),
        }))
    }
    /// The blocks whose rows this store numbers: an indexed Bot's window, or
    /// the whole history of one stored as a blob.
    pub(super) fn shared_data_version(&self) -> Result<i64, String> {
        sql(self
            .conn
            .query_row("PRAGMA data_version", [], |row| row.get(0)))
    }
    fn shared_indexed_revision_number(&self, original: &str) -> Result<i64, String> {
        sql(self.conn.query_row(
            "SELECT coalesce((SELECT revision FROM bot_transcripts WHERE session_id=?1),0)",
            [original],
            |row| row.get(0),
        ))
    }
    fn shared_indexed_revision(&self, original: &str) -> Result<HistoryRevision, String> {
        let revision = self.shared_indexed_revision_number(original)?;
        let mut digest = HistoryRevision::start_row();
        digest.update(revision.to_le_bytes());
        Ok(HistoryRevision::finish_row(digest))
    }
    /// Revision used for guards and snapshots: the trigger-maintained row-store
    /// revision for indexed sessions, the full block digest for blobs.
    fn shared_revision(&self, id: i64, blocks: &[Value]) -> HistoryRevision {
        if let Ok(original) = self.persisted_session_id(id) {
            if self.shared_window(id, &original).ok().flatten().is_some() {
                if let Ok(revision) = self.shared_indexed_revision(&original) {
                    return revision;
                }
            }
        }
        HistoryRevision::of(blocks)
    }
    pub(super) fn shared_blocks(&self, id: i64) -> Result<Vec<Value>, String> {
        let original = self.persisted_session_id(id)?;
        if let Some(from) = self.shared_window(id, &original)? {
            self.shared_indexed_blocks(&original, from, i64::MAX)
        } else {
            let raw: String = sql(self.conn.query_row(
                "SELECT blocks_json FROM sessions WHERE id=?1",
                [original],
                |r| r.get(0),
            ))?;
            parse(&raw)
        }
    }
    pub(super) fn shared_load(&self, id: i64) -> Result<Transcript, String> {
        let original = self.persisted_session_id(id)?;
        if let Some(from) = self.shared_window(id, &original)? {
            let whole = self.shared_row_indexed(&original)?;
            let version = if whole {
                self.shared_data_version().unwrap_or(-1)
            } else {
                -1
            };
            // Project one source block at a time. A long Bot must not retain
            // a second complete JSON history alongside its display rows.
            // The scalar count and the rows share one SQLite read snapshot.
            let mut query = sql(self.conn.prepare(
                "SELECT block_json FROM bot_blocks WHERE session_id=?1 AND seq>=?2 ORDER BY seq",
            ))?;
            let mut records = sql(query.query(params![original, from]))?;
            let mut rows = Vec::new();
            let mut cached = whole.then(Vec::new);
            let mut counts = whole.then(Vec::new);
            let mut digest = if table_has_column(&self.conn, "bot_transcripts", "revision")? {
                None
            } else {
                let count: i64 = sql(self.conn.query_row(
                    "SELECT count(*) FROM bot_blocks WHERE session_id=?1 AND seq>=?2",
                    params![original, from],
                    |row| row.get(0),
                ))?;
                Some(HistoryRevision::start(count as usize))
            };
            while let Some(record) = sql(records.next())? {
                let raw: String = sql(record.get(0))?;
                let block: Value = parse(&raw)?;
                if let Some(digest) = digest.as_mut() {
                    HistoryRevision::push(digest, &block);
                }
                let projected = blocks::project(std::slice::from_ref(&block))?;
                if let Some(counts) = counts.as_mut() {
                    counts.push(projected.len());
                }
                rows.extend(projected);
                if let Some(cached) = cached.as_mut() {
                    cached.push(block);
                }
            }
            if let Some(blocks) = cached {
                self.shared
                    .as_ref()
                    .unwrap()
                    .blocks_cache
                    .borrow_mut()
                    .insert(
                        id,
                        CachedBlocks {
                            blocks,
                            version,
                            row_counts: counts,
                            indexed_revision: self.shared_indexed_revision_number(&original).ok(),
                        },
                    );
            }
            let revision = match digest {
                Some(digest) => HistoryRevision(digest.finalize().into()),
                None => self.shared_indexed_revision(&original)?,
            };
            self.shared
                .as_ref()
                .unwrap()
                .snapshots
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id, revision);
            return Ok(Transcript { rows });
        }
        // Read `data_version` before the blocks: if another connection commits
        // in between, the blocks are newer than the tag, so the next write
        // misses the cache instead of trusting stale blocks.
        let version = self.shared_data_version().unwrap_or(-1);
        let blocks = self.shared_blocks(id)?;
        let rows = blocks::project(&blocks)?;
        let shared = self.shared.as_ref().unwrap();
        shared
            .snapshots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, self.shared_revision(id, &blocks));
        if self
            .shared_window(id, &self.persisted_session_id(id)?)?
            .is_none_or(|from| from == 0)
        {
            shared.blocks_cache.borrow_mut().insert(
                id,
                CachedBlocks {
                    blocks,
                    version,
                    row_counts: None,
                    indexed_revision: None,
                },
            );
        } else {
            shared.blocks_cache.borrow_mut().remove(&id);
        }
        Ok(Transcript { rows })
    }
    /// A cheap ticket for a blob session's next prepared write: the writer
    /// connection's `PRAGMA data_version` plus this process's write generation
    /// for the session. `None` for non-shared and indexed sessions.
    pub fn write_ticket(&self, id: i64) -> Option<(i64, u64)> {
        let shared = self.shared.as_ref()?;
        let original = self.persisted_session_id(id).ok()?;
        if self.shared_window(id, &original).ok()?.is_some() {
            return None;
        }
        let version = self.shared_data_version().ok()?;
        let generation = shared
            .write_generations
            .borrow()
            .get(&id)
            .copied()
            .unwrap_or(0);
        Some((version, generation))
    }
    /// Merges and encodes a blob session write away from the writer lock. The
    /// caller commits the plan with [`Self::commit_prepared_write`]; `None`
    /// means the session is indexed and must use the regular path.
    pub fn prepare_shared_write(
        &self,
        id: i64,
        start: usize,
        rows: &[Row],
        message_id: Option<&str>,
        ticket: (i64, u64),
    ) -> Result<Option<PreparedWrite>, String> {
        let Some(shared) = &self.shared else {
            return Ok(None);
        };
        let original = self.persisted_session_id(id)?;
        if self.shared_window(id, &original)?.is_some() {
            return Ok(None);
        }
        let current = self.shared_blocks(id)?;
        if shared
            .snapshots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&id)
            .is_some_and(|revision| *revision != self.shared_revision(id, &current))
        {
            return Err("This conversation changed in another window. Reopen it before saving; its data was preserved.".into());
        }
        let had_user = current.iter().any(|block| block["role"] == "user");
        let had_draft = current
            .iter()
            .any(|block| block["role"] == "user" && block["draft"] == true);
        let mut next = blocks::merge(current, start, rows)?;
        if let Some(message) = message_id {
            if let Some(prompt) = next
                .iter_mut()
                .rev()
                .find(|block| block["role"] == "user" && block["draft"] != true)
            {
                prompt["appRequestId"] = json!(message);
            }
            next.retain(|block| !(block["draft"] == true && block["id"].as_str() == Some(message)));
        }
        let has_user = had_user || next.iter().any(|block| block["role"] == "user");
        let draft = had_draft
            || next
                .iter()
                .any(|block| block["role"] == "user" && block["draft"] == true);
        let mut queued_json = None;
        if let Some(message) = message_id {
            let field = self.shared_field("queued_messages_json", "'[]'");
            let raw: String = sql(self.conn.query_row(
                &format!("SELECT {field} FROM {} WHERE id=?1", self.shared_metadata()),
                [&original],
                |row| row.get(0),
            ))?;
            let mut queued: Vec<Value> = parse(&raw)?;
            queued.retain(|item| item["id"].as_str() != Some(message));
            queued_json = Some(encode(&queued)?);
        }
        let blocks_json = encode(&next)?;
        let revision = HistoryRevision::of(&next);
        let updated_at = (!rows.is_empty()).then(|| crate::time::now_ms());
        Ok(Some(PreparedWrite {
            id,
            original,
            ticket,
            blocks_json,
            has_user,
            draft,
            updated_at,
            queued_json,
            revision,
            next,
        }))
    }
    /// Commits a plan from [`Self::prepare_shared_write`]. Returns `Ok(false)`
    /// when another commit changed the session since preparation; the caller
    /// must prepare again instead of overwriting it.
    pub fn commit_prepared_write(&mut self, plan: PreparedWrite) -> Result<bool, String> {
        self.shared_writable()?;
        let tx = sql(rusqlite::Transaction::new_unchecked(
            &self.conn,
            rusqlite::TransactionBehavior::Immediate,
        ))?;
        let shared = self.shared.as_ref().unwrap();
        let current_generation = shared
            .write_generations
            .borrow()
            .get(&plan.id)
            .copied()
            .unwrap_or(0);
        if self.shared_data_version()? != plan.ticket.0 || current_generation != plan.ticket.1 {
            return Ok(false);
        }
        let mut fields = Vec::with_capacity(5);
        fields.push(("blocks_json", Value::String(plan.blocks_json)));
        fields.push(("has_user_message", json!(plan.has_user)));
        fields.push(("is_draft", json!(plan.draft)));
        if let Some(at) = plan.updated_at {
            fields.push(("updated_at", json!(at)));
        }
        if let Some(queued) = plan.queued_json.clone() {
            fields.push(("queued_messages_json", Value::String(queued)));
        }
        let plan_id = plan.id;
        let original = plan.original.clone();
        let revision = plan.revision;
        let next = plan.next;
        let queue = plan.queued_json;
        self.shared_patch(plan_id, &fields)?;
        sql(tx.commit())?;
        let shared = self.shared.as_ref().unwrap();
        shared
            .snapshots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(plan_id, revision);
        let version = self.shared_data_version().unwrap_or(-1);
        if self.shared_window(plan_id, &original)?.is_none() {
            shared.blocks_cache.borrow_mut().insert(
                plan_id,
                CachedBlocks {
                    blocks: next,
                    version,
                    row_counts: None,
                    indexed_revision: None,
                },
            );
        }
        if let Some(queue) = queue {
            shared.queues.borrow_mut().insert(plan_id, queue);
        }
        let generation = shared
            .write_generations
            .borrow()
            .get(&plan_id)
            .copied()
            .unwrap_or(0)
            .wrapping_add(1);
        shared
            .write_generations
            .borrow_mut()
            .insert(plan_id, generation);
        Ok(true)
    }
    /// Saves the blocks, the flags derived from them and `also` in one
    /// statement: each separate update rewrites the whole conversation.
    pub(super) fn shared_store_blocks(
        &self,
        id: i64,
        blocks: &[Value],
        also: &[(&str, Value)],
    ) -> Result<(), String> {
        self.shared_store_blocks_changed(id, blocks, also, None)
    }
    /// `changed_from` lets row storage skip encoding/compacting unchanged
    /// prefix blocks; blob sessions still rewrite their single JSON value.
    fn shared_store_blocks_changed(
        &self,
        id: i64,
        blocks: &[Value],
        also: &[(&str, Value)],
        changed_from: Option<usize>,
    ) -> Result<(), String> {
        let original = self.persisted_session_id(id)?;
        if let Some(shared) = &self.shared {
            shared.blocks_cache.borrow_mut().remove(&id);
        }
        let mut fields = Vec::with_capacity(also.len() + 3);
        let (has_user, draft) = if let Some(from) = self.shared_window(id, &original)? {
            self.shared_store_indexed_blocks(&original, from, blocks, changed_from)?;
            // Blocks before the window count too, and were never read.
            sql(self.conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM bot_blocks WHERE session_id=?1 AND is_user=1),
                 EXISTS(SELECT 1 FROM bot_blocks WHERE session_id=?1 AND is_user=1 AND is_draft=1)",
                [&original],
                |row| Ok((row.get::<_, bool>(0)?, row.get::<_, bool>(1)?)),
            ))?
        } else {
            fields.push(("blocks_json", Value::String(encode(&blocks)?)));
            (
                blocks.iter().any(|b| b["role"] == "user"),
                blocks
                    .iter()
                    .any(|b| b["role"] == "user" && b["draft"] == true),
            )
        };
        fields.push(("has_user_message", json!(has_user)));
        fields.push(("is_draft", json!(draft)));
        fields.extend(also.iter().cloned());
        let result = self.shared_patch(id, &fields);
        if result.is_ok() {
            if let Some(shared) = &self.shared {
                let next = shared
                    .write_generations
                    .borrow()
                    .get(&id)
                    .copied()
                    .unwrap_or(0)
                    .wrapping_add(1);
                shared.write_generations.borrow_mut().insert(id, next);
            }
        }
        result
    }
    /// Replace the window's blocks, from sequence `from` on. Earlier blocks are
    /// outside every row index this store handed out, so they stay untouched.
    /// Unchanged rows are skipped: only block ids and content hashes are read,
    /// and changed blocks are encoded individually.
    fn shared_store_indexed_blocks(
        &self,
        original: &str,
        from: i64,
        blocks: &[Value],
        changed_from: Option<usize>,
    ) -> Result<(), String> {
        let whole = self.shared_row_indexed(original)?;
        // Whole-history updates that start in the tail leave the prefix rows
        // untouched: only the suffix block ids/hashes are queried and checked.
        let tail_from = if whole {
            changed_from.filter(|index| *index > 0 && *index <= blocks.len())
        } else {
            None
        };
        let process_from = tail_from.unwrap_or(0);
        let first = from.max(1);
        let (old_from, mut previous) = match tail_from {
            Some(index) => {
                let prefix_id = blocks[index - 1]["id"].as_str().unwrap_or("");
                let prefix_seq: i64 = sql(self.conn.query_row(
                    "SELECT seq FROM bot_blocks WHERE session_id=?1 AND block_id=?2",
                    params![original, prefix_id],
                    |row| row.get(0),
                ))?;
                (prefix_seq + 1, prefix_seq)
            }
            None => (from, 0),
        };
        let mut query = sql(self.conn.prepare(
            "SELECT seq,block_id,content_hash FROM bot_blocks WHERE session_id=?1 AND seq>=?2 ORDER BY seq",
        ))?;
        let mut old: HashMap<String, (i64, String)> = HashMap::new();
        // New blocks always land inside the window, after everything stored.
        let mut max_seq = sql(self.conn.query_row(
            "SELECT coalesce(max(seq),0) FROM bot_blocks WHERE session_id=?1",
            [original],
            |row| row.get::<_, i64>(0),
        ))?
        .max(first - 1);
        for row in sql(query.query_map(params![original, old_from], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        }))? {
            let (seq, id, hash) = sql(row)?;
            old.insert(id, (seq, hash));
        }
        let suffix = &blocks[process_from..];
        let retained: HashSet<_> = suffix.iter().filter_map(|b| b["id"].as_str()).collect();
        if retained.len() != suffix.len() {
            return Err("Indexed conversation contains missing or duplicate block IDs".into());
        }
        let mut appended = false;
        let mut resequence = false;
        for block in suffix {
            if let Some((seq, _)) = old.get(block["id"].as_str().unwrap()) {
                if appended || *seq <= previous {
                    resequence = true;
                }
                previous = *seq;
            } else {
                appended = true;
            }
        }
        if resequence {
            // An explicit insertion/reorder changes turn positions. Payloads
            // and block identities survive, in one enclosing transaction.
            if !whole {
                sql(self.conn.execute(
                    "DELETE FROM bot_turns WHERE session_id=?1 AND seq>=?2",
                    params![original, old_from],
                ))?;
            }
            sql(self.conn.execute(
                "DELETE FROM bot_blocks WHERE session_id=?1 AND seq>=?2",
                params![original, old_from],
            ))?;
            old.clear();
            max_seq = old_from - 1;
        } else {
            for (id, (seq, _)) in &old {
                if !retained.contains(id.as_str()) {
                    if !whole {
                        sql(self.conn.execute(
                            "DELETE FROM bot_turns WHERE session_id=?1 AND seq=?2",
                            params![original, seq],
                        ))?;
                    }
                    sql(self.conn.execute(
                        "DELETE FROM bot_blocks WHERE session_id=?1 AND block_id=?2",
                        params![original, id],
                    ))?;
                }
            }
        }
        let mut after_handoff = false;
        for (ix, block) in blocks.iter().enumerate().skip(process_from) {
            let id = block["id"].as_str().unwrap();
            let existing = old.get(id);
            let candidate = changed_from.is_none_or(|index| ix >= index) || resequence;
            let mut seq = existing.map_or_else(
                || {
                    max_seq += 1;
                    max_seq
                },
                |(seq, _)| *seq,
            );
            let mut encoded = None;
            let mut changed = false;
            let mut hash_only = None;
            if existing.is_none() {
                changed = true;
            } else if candidate {
                let old_hash = &existing.unwrap().1;
                let raw = encode(block)?;
                let hash = block_content_hash(&raw);
                if old_hash.is_empty() {
                    // Rows written before hashes existed: compare once.
                    let previous: String = sql(self.conn.query_row(
                        "SELECT block_json FROM bot_blocks WHERE session_id=?1 AND block_id=?2",
                        params![original, id],
                        |row| row.get(0),
                    ))?;
                    if previous != raw {
                        changed = true;
                    } else {
                        hash_only = Some(hash.clone());
                    }
                } else if *old_hash != hash {
                    changed = true;
                }
                encoded = Some(raw);
            }
            if let Some(hash) = hash_only {
                sql(self.conn.execute(
                    "UPDATE bot_blocks SET content_hash=?3 WHERE session_id=?1 AND block_id=?2",
                    params![original, id, hash],
                ))?;
            }
            if changed {
                let raw = match encoded {
                    Some(raw) => raw,
                    None => encode(block)?,
                };
                let hash = block_content_hash(&raw);
                sql(self.conn.execute("INSERT INTO bot_blocks(session_id,seq,block_id,block_json,search_text,is_user,is_draft,content_hash)
                    VALUES(?1,?2,?3,?4,?5,?6,?7,?8) ON CONFLICT(session_id,seq) DO UPDATE SET block_json=excluded.block_json,
                    search_text=excluded.search_text,is_user=excluded.is_user,is_draft=excluded.is_draft,content_hash=excluded.content_hash",
                    params![original,seq,id,raw,block_search_text(block),block["role"]=="user",block["draft"]==true,hash]))?;
            }
            if !whole
                && (ix == 0
                    || after_handoff
                    || (block["role"] == "user" && block["internal"] != true)
                    || block.get("botHabit").is_some()
                    || block.get("monoHabit").is_some())
            {
                sql(self.conn.execute(
                    "INSERT OR IGNORE INTO bot_turns(session_id,seq) VALUES(?1,?2)",
                    params![original, seq],
                ))?;
            }
            after_handoff = block["role"] == "handoff";
            let _ = &mut seq;
        }
        Ok(())
    }
    pub(super) fn shared_write_rows(
        &self,
        id: i64,
        start: usize,
        rows: &[Row],
        message_id: Option<&str>,
    ) -> Result<(), String> {
        self.shared_writable()?;
        // Immediate transaction: the write lock is held from the start, so no
        // other connection can commit between the version check and the write.
        let tx = sql(rusqlite::Transaction::new_unchecked(
            &self.conn,
            rusqlite::TransactionBehavior::Immediate,
        ))?;
        let original = self.persisted_session_id(id)?;
        let window = self.shared_window(id, &original)?;
        let version = self.shared_data_version()?;
        let cached = self
            .shared
            .as_ref()
            .unwrap()
            .blocks_cache
            .borrow_mut()
            .remove(&id)
            .filter(|cached| {
                cached.version == version
                    && cached.indexed_revision.is_none_or(|revision| {
                        self.shared_indexed_revision_number(&original).ok() == Some(revision)
                    })
            });
        let (mut next, from_cache, mut next_counts) = match cached {
            Some(cached) if window.is_none_or(|from| from == 0) => {
                (cached.blocks, true, cached.row_counts)
            }
            _ => (self.shared_blocks(id)?, false, None),
        };
        if !from_cache
            && self
                .shared
                .as_ref()
                .unwrap()
                .snapshots
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&id)
                .is_some_and(|old| *old != self.shared_revision(id, &next))
        {
            return Err("This conversation changed in another window. Reopen it before saving; its data was preserved.".into());
        }
        let mut changed_from;
        if let Some(counts) = next_counts.as_mut() {
            let mut prefix_rows = 0usize;
            let mut tail_ix = counts.len();
            for (ix, count) in counts.iter().enumerate() {
                if prefix_rows + *count > start {
                    tail_ix = ix;
                    break;
                }
                prefix_rows += *count;
            }
            let tail = next.split_off(tail_ix);
            let tail_start = start.saturating_sub(prefix_rows);
            let (merged_tail, tail_changed) = blocks::merge_tracked(tail, tail_start, rows)?;
            counts.truncate(tail_ix);
            for block in &merged_tail {
                counts.push(blocks::project(std::slice::from_ref(block))?.len());
            }
            next.extend(merged_tail);
            changed_from = tail_ix + tail_changed;
        } else {
            let (merged, changed) = blocks::merge_tracked(next, start, rows)?;
            next = merged;
            changed_from = changed;
        }
        if let Some(message) = message_id {
            if let Some(ix) = next
                .iter()
                .rposition(|b| b["role"] == "user" && b["draft"] != true)
            {
                next[ix]["appRequestId"] = json!(message);
                changed_from = changed_from.min(ix);
            }
            if next
                .iter()
                .any(|b| b["draft"] == true && b["id"].as_str() == Some(message))
            {
                let before = next.len();
                let mut first_removed = changed_from;
                let mut index = 0;
                let mut removed = Vec::new();
                next.retain(|b| {
                    let drop = b["draft"] == true && b["id"].as_str() == Some(message);
                    if drop {
                        first_removed = first_removed.min(index);
                        removed.push(index);
                    }
                    index += 1;
                    !drop
                });
                assert!(next.len() < before);
                if let Some(counts) = next_counts.as_mut() {
                    for index in removed.into_iter().rev() {
                        if index < counts.len() {
                            counts.remove(index);
                        }
                    }
                }
                changed_from = first_removed;
            }
        }
        let mut also = Vec::new();
        if !rows.is_empty() {
            also.push(("updated_at", json!(crate::time::now_ms())));
        }
        let mut next_queue = None;
        if let Some(message) = message_id {
            let field = self.shared_field("queued_messages_json", "'[]'");
            let raw: String = sql(self.conn.query_row(
                &format!("SELECT {field} FROM {} WHERE id=?1", self.shared_metadata()),
                [self.persisted_session_id(id)?],
                |r| r.get(0),
            ))?;
            let mut queued: Vec<Value> = parse(&raw)?;
            queued.retain(|m| m["id"].as_str() != Some(message));
            let encoded = encode(&queued)?;
            also.push(("queued_messages_json", json!(encoded)));
            next_queue = Some(encoded);
        }
        self.shared_store_blocks_changed(id, &next, &also, Some(changed_from))?;
        sql(tx.commit())?;
        if let Some(queue) = next_queue {
            self.shared
                .as_ref()
                .unwrap()
                .queues
                .borrow_mut()
                .insert(id, queue);
        }
        let shared = self.shared.as_ref().unwrap();
        shared
            .snapshots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, self.shared_revision(id, &next));
        if window.is_none_or(|from| from == 0) {
            // The version read at the start of the transaction still tags the
            // cache: another connection's later commit bumps data_version and
            // the next write misses the cache.
            let indexed_revision = if window.is_some() {
                self.shared_indexed_revision_number(&original).ok()
            } else {
                None
            };
            shared.blocks_cache.borrow_mut().insert(
                id,
                CachedBlocks {
                    blocks: next,
                    version,
                    row_counts: next_counts,
                    indexed_revision,
                },
            );
        }
        // The source appRequestId is the durable, transactional receipt.
        Ok(())
    }
    pub(super) fn shared_reset_provider_id_if(
        &self,
        id: i64,
        expected: Option<&str>,
    ) -> Result<(), String> {
        self.shared_writable()?;
        sql(self.conn.execute("UPDATE sessions SET provider_session_id=NULL WHERE id=?1 AND provider_session_id IS ?2",
            params![self.persisted_session_id(id)?,expected]))?;
        Ok(())
    }
    pub(super) fn shared_change_provider(&self, id: i64, provider: &str) -> Result<(), String> {
        self.shared_writable()?;
        sql(self.conn.execute(
            "UPDATE sessions SET harness=?2,provider_session_id=NULL WHERE id=?1 AND harness<>?2",
            params![self.persisted_session_id(id)?, provider],
        ))?;
        Ok(())
    }
    pub(super) fn shared_replace_title(
        &self,
        id: i64,
        expected: &str,
        title: &str,
    ) -> Result<bool, String> {
        self.shared_writable()?;
        sql(self.conn.execute(
            "UPDATE sessions SET title=?3 WHERE id=?1 AND title=?2",
            params![self.persisted_session_id(id)?, expected, title],
        ))
        .map(|n| n == 1)
    }
    pub(super) fn shared_worktrees(&self) -> Result<HashMap<i64, Option<String>>, String> {
        let mut query = sql(self.conn.prepare(&format!(
            "SELECT id,{} FROM {}",
            self.shared_field("worktree_cwd", "NULL"),
            self.shared_metadata()
        )))?;
        let mut out = HashMap::new();
        for row in sql(query.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
        }))? {
            let (id, path) = sql(row)?;
            out.insert(self.shared_register(&id)?, path);
        }
        Ok(out)
    }
    pub(super) fn shared_sidebar_hidden(&self) -> Result<HashSet<i64>, String> {
        let mut query = sql(self.conn.prepare(&format!(
            "SELECT id FROM {} WHERE {}!=0",
            self.shared_metadata(),
            self.shared_field("sidebar_hidden", "0")
        )))?;
        let mut out = HashSet::new();
        for id in sql(query.query_map([], |r| r.get::<_, String>(0)))? {
            out.insert(self.shared_register(&sql(id)?)?);
        }
        Ok(out)
    }
    pub(super) fn shared_started_links(&self) -> Result<HashMap<i64, i64>, String> {
        let mut query = sql(self.conn.prepare(&format!(
            "SELECT id,{} FROM {}",
            self.shared_field("sidebar_hidden", "0"),
            self.shared_metadata()
        )))?;
        let rows: Vec<(String, bool)> = sql(query.query_map([], |r| Ok((r.get(0)?, r.get(1)?))))?
            .collect::<rusqlite::Result<_>>()
            .map_err(|e| e.to_string())?;
        let ids = rows.iter().map(|(id, _)| id.clone()).collect();
        let shown = rows
            .iter()
            .filter(|(_, hidden)| !hidden)
            .map(|(id, _)| id.clone())
            .collect();
        rows.iter()
            .filter_map(|(id, hidden)| {
                started_caller(id, if *hidden { &shown } else { &ids }).map(|caller| (id, caller))
            })
            .map(|(id, caller)| Ok((self.shared_register(id)?, self.shared_register(caller)?)))
            .collect()
    }
    pub(super) fn shared_pins(&self, ids: &[i64], pinned: bool) -> Result<(), String> {
        let tx = sql(self.conn.unchecked_transaction())?;
        for id in ids {
            self.shared_patch(*id, &[("pinned", json!(pinned))])?;
        }
        sql(tx.commit())
    }
    pub(super) fn shared_settings_with_prefix(
        &self,
        prefix: &str,
    ) -> Result<Vec<(i64, String)>, String> {
        Ok(self
            .shared
            .as_ref()
            .unwrap()
            .extras
            .borrow()
            .iter()
            .filter_map(|(key, value)| {
                Some((key.strip_prefix(prefix)?.parse().ok()?, value.clone()))
            })
            .collect())
    }
    pub(super) fn shared_drafts(&self) -> Result<HashSet<i64>, String> {
        let mut query = sql(self.conn.prepare(&format!(
            "SELECT id FROM {} WHERE {}!=0",
            self.shared_metadata(),
            self.shared_field("is_draft", "0")
        )))?;
        let mut out = HashSet::new();
        for id in sql(query.query_map([], |r| r.get::<_, String>(0)))? {
            out.insert(self.shared_register(&sql(id)?)?);
        }
        Ok(out)
    }
    pub(super) fn shared_groups(&self, cwd: &str) -> Result<crate::session_groups::Groups, String> {
        if let Some(raw) = self.shared_setting(&format!("groups:{cwd}"))? {
            return parse(&raw);
        }
        Ok(self
            .desktop_preferences()
            .and_then(|preferences| {
                preferences.groups(cwd, |id| self.resolve_existing_session_id(id))
            })
            .unwrap_or_default())
    }
    pub(super) fn shared_ui_state(&self) -> Result<Option<String>, String> {
        let saved = self.shared_setting("workspace")?;
        let mut workspace = saved.as_deref().map(parse::<Value>).transpose()?;
        if has_table(&self.conn, "workspace_snapshot")? {
            let raw: Option<String> = sql(self
                .conn
                .query_row(
                    "SELECT snapshot_json FROM workspace_snapshot WHERE id=1",
                    [],
                    |r| r.get(0),
                )
                .optional())?;
            if let Some(raw) = raw {
                let snapshot: Value = parse(&raw)?;
                if workspace.is_none() {
                    workspace = Some(
                        crate::desktop_preferences::DesktopPreferences::workspace_snapshot(
                            &snapshot,
                            |id| self.resolve_existing_session_id(id),
                        ),
                    );
                } else if let Some(saved) = workspace.as_mut().and_then(Value::as_object_mut) {
                    // Preserve the source snapshot alongside native layouts;
                    // unsupported panes can be recovered without rewriting it.
                    saved
                        .entry("desktop_workspace_snapshot")
                        .or_insert(snapshot);
                }
            }
        }
        let mut merged = workspace.clone().unwrap_or_else(|| json!({}));
        migrate_workspace_json(&mut merged);
        if let Some(preferences) = self.desktop_preferences() {
            preferences.apply_workspace(&mut merged);
        }
        if merged.as_object().is_some_and(|object| !object.is_empty()) {
            Ok(Some(merged.to_string()))
        } else {
            Ok(workspace.map(|value| value.to_string()))
        }
    }
    pub(super) fn shared_reminders(&self) -> Result<Vec<Reminder>, String> {
        if !has_table(&self.conn, "session_reminders")? {
            return Ok(Vec::new());
        }
        let mut query = sql(self.conn.prepare(
            "SELECT session_id,due_at,fired_at FROM session_reminders ORDER BY due_at,session_id",
        ))?;
        let mut out = Vec::new();
        for row in sql(query.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, Option<i64>>(2)?,
            ))
        }))? {
            let (id, due, fired) = sql(row)?;
            out.push(Reminder {
                session_id: self.shared_register(&id)?,
                due_at: due.max(0) as u64,
                fired_at: fired.map(|at| at.max(0) as u64),
            });
        }
        Ok(out)
    }
    pub(super) fn shared_set_reminders(&self, ids: &[i64], due: u64) -> Result<(), String> {
        self.shared_writable()?;
        let tx = sql(self.conn.unchecked_transaction())?;
        for id in ids {
            sql(self.conn.execute(
                "INSERT INTO session_reminders(session_id,due_at,fired_at) VALUES(?1,?2,NULL)
                ON CONFLICT(session_id) DO UPDATE SET due_at=excluded.due_at,fired_at=NULL",
                params![
                    self.persisted_session_id(*id)?,
                    due.min(i64::MAX as u64) as i64
                ],
            ))?;
        }
        sql(tx.commit())
    }
    pub(super) fn shared_snooze_reminder_if(
        &self,
        id: i64,
        expected_due: u64,
        new_due: u64,
    ) -> Result<bool, String> {
        self.shared_writable()?;
        sql(self.conn.execute("UPDATE session_reminders SET due_at=?3,fired_at=NULL WHERE session_id=?1 AND due_at=?2",
            params![self.persisted_session_id(id)?, expected_due.min(i64::MAX as u64) as i64, new_due.min(i64::MAX as u64) as i64])).map(|changed|changed==1)
    }
    pub(super) fn shared_clear_reminders(
        &self,
        ids: &[i64],
        expected: Option<u64>,
    ) -> Result<(), String> {
        self.shared_writable()?;
        for id in ids {
            sql(self.conn.execute(
                "DELETE FROM session_reminders WHERE session_id=?1 AND (?2 IS NULL OR due_at=?2)",
                params![
                    self.persisted_session_id(*id)?,
                    expected.map(|at| at.min(i64::MAX as u64) as i64)
                ],
            ))?;
        }
        Ok(())
    }
    pub(super) fn shared_fire_reminders(
        &self,
        due: &[Reminder],
        now: u64,
    ) -> Result<Vec<Reminder>, String> {
        self.shared_writable()?;
        let tx = sql(self.conn.unchecked_transaction())?;
        let mut fired = Vec::new();
        for reminder in due {
            let changed=sql(self.conn.execute("UPDATE session_reminders SET fired_at=?2 WHERE session_id=?1 AND fired_at IS NULL AND due_at=?3",
                params![self.persisted_session_id(reminder.session_id)?, now.min(i64::MAX as u64) as i64, reminder.due_at.min(i64::MAX as u64) as i64]))?;
            if changed == 1 {
                fired.push(reminder.clone());
            }
        }
        sql(tx.commit())?;
        Ok(fired)
    }
    pub(super) fn shared_delete(&self, id: i64) -> Result<(), String> {
        self.shared_writable()?;
        let original = self.persisted_session_id(id)?;
        let tx = sql(self.conn.unchecked_transaction())?;
        for (table, column) in [
            ("session_reminders", "session_id"),
            ("bot_blocks", "session_id"),
            ("bot_turns", "session_id"),
            ("bot_transcripts", "session_id"),
            ("in_flight_sessions", "session_id"),
            ("orchestration_workers", "session_id"),
            ("orchestration_sidebar", "lead_id"),
            ("orchestration_runs", "lead_id"),
        ] {
            if has_table(&self.conn, table)? {
                sql(self.conn.execute(
                    &format!("DELETE FROM {table} WHERE {column}=?1"),
                    [&original],
                ))?;
            }
        }
        sql(self
            .conn
            .execute("DELETE FROM sessions WHERE id=?1", [original]))?;
        sql(tx.commit())?;
        self.shared
            .as_ref()
            .unwrap()
            .snapshots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&id);
        Ok(())
    }
    pub(super) fn shared_detach_worktree(
        &self,
        path: &str,
        main: &str,
    ) -> Result<Vec<(Session, Settings)>, String> {
        let tx = sql(self.conn.unchecked_transaction())?;
        let mut out = Vec::new();
        for mut session in self.shared_sessions()? {
            let mut settings = self.shared_agent(session.id)?.unwrap_or_default();
            let execution = settings.worktree_cwd.as_deref().unwrap_or(&session.cwd);
            if !crate::files::is_equal_or_inside(execution, path) {
                continue;
            }
            settings.worktree_cwd = Some(execution.into());
            settings.worktree_removed = true;
            settings.revision += 1;
            settings.new_worktree = false;
            settings.worktree_base = None;
            if crate::files::is_equal_or_inside(&session.cwd, path) {
                session.cwd = main.into();
            }
            session.provider_id = None;
            self.shared_patch(
                session.id,
                &[
                    ("cwd", json!(session.cwd)),
                    ("provider_session_id", Value::Null),
                ],
            )?;
            self.shared_save_agent_preferences(session.id, &settings)?;
            out.push((session, settings));
        }
        sql(tx.commit())?;
        let sessions: Vec<i64> = out.iter().map(|(session, _)| session.id).collect();
        crate::session_plan::complete_open_plan_todos(self, &sessions)?;
        Ok(out)
    }
    pub(super) fn shared_search(
        &self,
        query: &str,
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<(Vec<crate::search::Hit>, bool), String> {
        use std::sync::atomic::Ordering;
        if query.trim().is_empty() || cancel.load(Ordering::Acquire) {
            return Ok((Vec::new(), false));
        }
        let flag = cancel.clone();
        sql(self
            .conn
            .progress_handler(2000, Some(move || flag.load(Ordering::Acquire))))?;
        let result = (|| {
            let summaries = self.shared_sessions()?;
            let mut hits = Vec::new();
            let mut truncated = false;
            'sessions: for summary in summaries.iter().filter(|s| !s.archived && s.has_messages) {
                if cancel.load(Ordering::Acquire) {
                    return Ok((Vec::new(), false));
                }
                let rows = blocks::project(&self.shared_all_blocks(summary.id)?)?;
                let mut ix = 0;
                while ix < rows.len() {
                    if cancel.load(Ordering::Acquire) {
                        return Ok((Vec::new(), false));
                    }
                    let from = ix;
                    let mut text = String::new();
                    loop {
                        let body = &rows[ix].text;
                        let mut end = body
                            .len()
                            .min((2 * 1024 * 1024usize).saturating_sub(text.len()));
                        while !body.is_char_boundary(end) {
                            end -= 1;
                        }
                        text.push_str(&body[..end]);
                        truncated |= end < body.len();
                        ix += 1;
                        if ix == rows.len() || rows[ix].first {
                            break;
                        }
                        if cancel.load(Ordering::Acquire) {
                            return Ok((Vec::new(), false));
                        }
                    }
                    if let Some(hit) = crate::search::message_hit(
                        summary,
                        from,
                        &rows[from].role,
                        &text,
                        query,
                        false,
                    ) {
                        hits.push(hit);
                    }
                    if hits.len() >= 400 {
                        truncated = true;
                        break 'sessions;
                    }
                }
            }
            hits.extend(crate::search::titles(&summaries, query));
            Ok((hits, truncated))
        })();
        sql(self.conn.progress_handler(0, None::<fn() -> bool>))?;
        if cancel.load(Ordering::Acquire) {
            Ok((Vec::new(), false))
        } else {
            result
        }
    }
    pub(crate) fn shared_follow_ups(&self, id: i64) -> Result<crate::follow_up::State, String> {
        let fields = format!(
            "{},{}",
            self.shared_field("queued_messages_json", "'[]'"),
            self.shared_field("queue_status", "NULL")
        );
        let (raw, status) = sql(self.conn.query_row(
            &format!(
                "SELECT {fields} FROM {} WHERE id=?1",
                self.shared_metadata()
            ),
            [self.persisted_session_id(id)?],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
        ))?;
        let mut state: crate::follow_up::State = self
            .shared_setting(&format!("follow-up:{id}"))?
            .map(|raw| parse(&raw))
            .transpose()?
            .unwrap_or_default();
        self.shared
            .as_ref()
            .unwrap()
            .queues
            .borrow_mut()
            .insert(id, raw.clone());
        state.messages = parse::<Vec<Value>>(&raw)?.iter().map(follow_up).collect();
        let blocks = self.shared_blocks(id)?;
        state.draft = None;
        if let Some((at, block)) = blocks.iter().enumerate().find(|(_, b)| b["draft"] == true) {
            let mut draft = follow_up(block);
            draft.at = blocks::project(&blocks[..at])?.len();
            state.draft = Some(draft);
        }
        state.paused = status.as_deref() == Some("paused") || !state.messages.is_empty();
        Ok(state)
    }
    pub(crate) fn shared_save_follow_ups(
        &self,
        id: i64,
        state: &crate::follow_up::State,
    ) -> Result<(), String> {
        self.shared_writable()?;
        let previous: crate::follow_up::State = self
            .shared_setting(&format!("follow-up:{id}"))?
            .map(|raw| parse(&raw))
            .transpose()?
            .unwrap_or_default();
        if previous.revision > state.revision {
            return Ok(());
        }
        let tx = sql(self.conn.unchecked_transaction())?;
        let fields = self.shared_field("queued_messages_json", "'[]'");
        let raw: String = sql(self.conn.query_row(
            &format!(
                "SELECT {fields} FROM {} WHERE id=?1",
                self.shared_metadata()
            ),
            [self.persisted_session_id(id)?],
            |r| r.get(0),
        ))?;
        if self
            .shared
            .as_ref()
            .unwrap()
            .queues
            .borrow()
            .get(&id)
            .is_some_and(|expected| expected != &raw)
        {
            return Err("The message queue changed in another window. Reopen it before saving; its data was preserved.".into());
        }
        let old: Vec<Value> = parse(&raw)?;
        let messages = state
            .messages
            .iter()
            .map(|m| {
                let mut value = old
                    .iter()
                    .find(|v| v["id"].as_str() == Some(&m.id))
                    .cloned()
                    .unwrap_or(json!({}));
                update_follow_up(&mut value, m);
                value
            })
            .collect::<Vec<_>>();
        self.shared_patch(
            id,
            &[
                ("queued_messages_json", json!(encode(&messages)?)),
                (
                    "queue_status",
                    json!(if state.paused { "paused" } else { "active" }),
                ),
            ],
        )?;
        let mut blocks = self.shared_blocks(id)?;
        if self
            .shared
            .as_ref()
            .unwrap()
            .snapshots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&id)
            .is_some_and(|old| *old != self.shared_revision(id, &blocks))
        {
            return Err("This conversation changed in another window. Reopen it before saving; its data was preserved.".into());
        }

        let old_draft = blocks.iter().find(|b| b["draft"] == true).cloned();
        blocks.retain(|b| b["draft"] != true);
        if let Some(draft) = &state.draft {
            let mut value = old_draft
                .filter(|v| v["id"].as_str() == Some(&draft.id))
                .unwrap_or(json!({"id":draft.id,"role":"user","draft":true}));
            update_follow_up(&mut value, draft);
            let mut at = blocks.len();
            let mut row = 0;
            for (ix, block) in blocks.iter().enumerate() {
                if row >= draft.at {
                    at = ix;
                    break;
                }
                row += blocks::project(std::slice::from_ref(block))?.len();
            }
            blocks.insert(at, value);
        }
        self.shared_store_blocks(id, &blocks, &[])?;
        sql(tx.commit())?;
        self.shared
            .as_ref()
            .unwrap()
            .snapshots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, self.shared_revision(id, &blocks));
        self.shared
            .as_ref()
            .unwrap()
            .queues
            .borrow_mut()
            .insert(id, encode(&messages)?);
        self.shared_save_setting(&format!("follow-up:{id}"), &encode(state)?)
    }
}

fn follow_up(value: &Value) -> crate::follow_up::Message {
    crate::follow_up::Message {
        id: value["id"].as_str().unwrap_or("").into(),
        text: value["text"].as_str().unwrap_or("").into(),
        prepared_prompt: value["preparedPrompt"].as_str().map(str::to_owned),
        attachments: value["attachments"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| a["path"].as_str())
            .map(PathBuf::from)
            .collect(),
        mode: value["intent"].as_str().map(str::to_owned),
        error: value["error"].as_str().map(str::to_owned),
        ..Default::default()
    }
}
fn update_follow_up(value: &mut Value, message: &crate::follow_up::Message) {
    value["id"] = json!(message.id);
    value["text"] = json!(message.text);
    value["preparedPrompt"] = json!(message.prepared_prompt);
    if let Some(mode) = &message.mode {
        value["intent"] = json!(mode);
    }
    if let Some(error) = &message.error {
        value["error"] = json!(error);
    }
    if value["attachments"].is_null() {
        value["attachments"]=json!(message.attachments.iter().map(|p|json!({"id":p.to_string_lossy(),"path":p,"name":p.file_name().unwrap_or_default().to_string_lossy(),
            "mimeType":"application/octet-stream","kind":"file","size":std::fs::metadata(p).map(|m|m.len()).unwrap_or(0)})).collect::<Vec<_>>());
    }
}
