//! The derived search index: a per-Bot SQLite database with an FTS5 table over
//! memory entries, kept beside the Markdown files it indexes.
//!
//! The Markdown files remain the source of truth. The index is a rebuildable
//! cache: every row carries the hash of the file it came from, and
//! [`reconcile`] re-parses only the files whose hash changed. Deleting
//! `memory/index.sqlite3` loses nothing but search speed; the next search
//! rebuilds it. `last_used` lives only here, never in the Markdown, so
//! searching never changes the prompt fingerprint.

use super::meta::{self, Parsed};
use crate::mono::files;
use rusqlite::{params, Connection};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const INDEX_FILE: &str = "index.sqlite3";

/// Serializes index work inside the process; SQLite serializes it across
/// processes. Searches are rare and local, so a plain mutex is enough.
static INDEX_LOCK: Mutex<()> = Mutex::new(());

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS files (
    path TEXT PRIMARY KEY,
    hash TEXT NOT NULL,
    mtime INTEGER NOT NULL DEFAULT 0,
    len INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS entries (
    rowid INTEGER PRIMARY KEY,
    id TEXT NOT NULL UNIQUE,
    topic TEXT NOT NULL,
    kind TEXT NOT NULL,
    scope TEXT NOT NULL,
    tags TEXT NOT NULL,
    created TEXT NOT NULL,
    updated TEXT NOT NULL,
    last_used TEXT,
    source TEXT NOT NULL,
    importance INTEGER NOT NULL,
    pinned INTEGER NOT NULL,
    expires TEXT,
    struck INTEGER NOT NULL,
    text TEXT NOT NULL,
    line TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS entries_topic ON entries(topic);
CREATE VIRTUAL TABLE IF NOT EXISTS entries_fts USING fts5(
    text, tags,
    content='entries', content_rowid='rowid'
);
";

/// One indexed entry, mirroring a parsed line plus its derived id.
#[derive(Clone, Debug)]
pub struct Row {
    pub id: String,
    /// "" for MEMORY.md, "archive" for the archive, else the topic name.
    pub topic: String,
    pub kind: meta::Kind,
    pub scope: meta::Scope,
    pub tags: Vec<String>,
    pub created: String,
    pub updated: String,
    pub last_used: Option<String>,
    pub source: meta::Source,
    pub importance: u8,
    pub pinned: bool,
    pub expires: Option<String>,
    pub struck: bool,
    pub text: String,
    pub line: String,
}

impl Row {
    pub(super) fn from_parsed(topic: &str, parsed: &Parsed) -> Option<Self> {
        if parsed.text.is_empty() {
            return None;
        }
        let created = parsed
            .created()
            .or(parsed.date.as_deref())
            .unwrap_or_default()
            .to_string();
        Some(Self {
            id: parsed.id(topic),
            topic: topic.to_string(),
            kind: parsed.meta.kind,
            scope: parsed.meta.scope,
            tags: parsed.meta.tags.clone(),
            created,
            updated: parsed.date.clone().unwrap_or_default(),
            last_used: None,
            source: parsed.meta.source,
            importance: parsed.meta.importance,
            pinned: parsed.meta.pinned,
            expires: parsed.until.clone(),
            struck: parsed.struck,
            text: parsed.text.clone(),
            line: parsed.raw.clone(),
        })
    }
}

/// A search candidate with its FTS5 rank (lower is better).
#[derive(Clone, Debug)]
pub struct Candidate {
    pub row: Row,
    pub rank: f64,
}

pub struct Index {
    conn: Connection,
}

fn index_path(root: &Path, id: &str) -> PathBuf {
    root.join(id).join("memory").join(INDEX_FILE)
}

#[cfg(unix)]
fn private_file(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if std::fs::metadata(path).is_ok() {
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
}

impl Index {
    /// Opens (creating if needed) the Bot's index. The caller holds
    /// [`INDEX_LOCK`].
    fn open(root: &Path, id: &str) -> Result<Self, String> {
        let path = index_path(root, id);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let conn = Connection::open(&path).map_err(|e| format!("memory index: {e}"))?;
        // DDL only on first creation: running it on every open would take the
        // write lock on each warm search.
        let fresh: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type IN ('table','view') AND name = 'entries'",
                [],
                |row| row.get(0),
            )
            .map_err(|e| format!("memory index: {e}"))?;
        if fresh == 0 {
            conn.execute_batch(SCHEMA)
                .map_err(|e| format!("memory index schema: {e}"))?;
        }
        #[cfg(unix)]
        private_file(&path);
        Ok(Self { conn })
    }

    /// Known file states: path → (hash, mtime nanos, len). The mtime and len
    /// let reconcile skip re-reading unchanged files on warm searches.
    fn file_states(&self) -> Result<std::collections::HashMap<String, (String, i64, i64)>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT path, hash, mtime, len FROM files")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        let mut map = std::collections::HashMap::new();
        for row in rows {
            let (path, hash, mtime, len) = row.map_err(|e| e.to_string())?;
            map.insert(path, (hash, mtime, len));
        }
        Ok(map)
    }

    /// Replaces every entry of one topic and refreshes the FTS table.
    /// `last_used` survives re-parses: it is volatile index state, not
    /// Markdown content.
    fn replace_topic(&self, topic: &str, rows: &[Row]) -> Result<(), String> {
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        let mut last_used = std::collections::HashMap::new();
        {
            let mut stmt = tx
                .prepare("SELECT id, last_used FROM entries WHERE topic = ?1")
                .map_err(|e| e.to_string())?;
            let existing = stmt
                .query_map(params![topic], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
                })
                .map_err(|e| e.to_string())?;
            for entry in existing {
                let (id, used) = entry.map_err(|e| e.to_string())?;
                if let Some(used) = used {
                    last_used.insert(id, used);
                }
            }
        }
        tx.execute("DELETE FROM entries WHERE topic = ?1", params![topic])
            .map_err(|e| e.to_string())?;
        for row in rows {
            tx.execute(
                "INSERT INTO entries
                 (id, topic, kind, scope, tags, created, updated, last_used, source,
                  importance, pinned, expires, struck, text, line)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
                params![
                    row.id,
                    row.topic,
                    row.kind.as_str(),
                    row.scope.as_str(),
                    row.tags.join(" "),
                    row.created,
                    row.updated,
                    last_used.get(&row.id),
                    row.source.as_str(),
                    row.importance,
                    row.pinned,
                    row.expires,
                    row.struck,
                    row.text,
                    row.line,
                ],
            )
            .map_err(|e| e.to_string())?;
        }
        // External-content FTS tables do not follow content changes on their
        // own; rebuild so deletes and edits are reflected.
        tx.execute("INSERT INTO entries_fts(entries_fts) VALUES('rebuild')", [])
            .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())
    }

    fn set_file_state(&self, path: &str, hash: &str, mtime: i64, len: i64) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT OR REPLACE INTO files (path, hash, mtime, len) VALUES (?1, ?2, ?3, ?4)",
                params![path, hash, mtime, len],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn drop_file(&self, path: &str, topic: &str) -> Result<(), String> {
        self.conn
            .execute("DELETE FROM files WHERE path = ?1", params![path])
            .map_err(|e| e.to_string())?;
        self.replace_topic(topic, &[])
    }

    /// FTS5 candidates for the query terms, best rank first. Terms are
    /// matched as prefixes so "dark" finds "darkness"; the legacy substring
    /// scan remains the fallback for mid-word matches. Only text and tags are
    /// indexed: topic overlap is scored explicitly in the hybrid formula,
    /// which keeps bm25 predictable.
    pub fn search(&self, terms: &[String], limit: usize) -> Result<Vec<Candidate>, String> {
        let query = terms
            .iter()
            .map(|t| format!("\"{}\"*", t.replace('"', " ")))
            .collect::<Vec<_>>()
            .join(" ");
        let mut stmt = self
            .conn
            .prepare(
                "SELECT e.id, e.topic, e.kind, e.scope, e.tags, e.created, e.updated,
                        e.last_used, e.source, e.importance, e.pinned, e.expires,
                        e.struck, e.text, e.line,
                        bm25(entries_fts, 10.0, 5.0) AS rank
                 FROM entries_fts f JOIN entries e ON e.rowid = f.rowid
                 WHERE entries_fts MATCH ?1
                 ORDER BY rank
                 LIMIT ?2",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![query, limit as i64], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, Option<String>>(7)?,
                    row.get::<_, String>(8)?,
                    row.get::<_, i64>(9)?,
                    row.get::<_, bool>(10)?,
                    row.get::<_, Option<String>>(11)?,
                    row.get::<_, bool>(12)?,
                    row.get::<_, String>(13)?,
                    row.get::<_, String>(14)?,
                    row.get::<_, f64>(15)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        let mut candidates = Vec::new();
        for row in rows {
            let (
                id,
                topic,
                kind,
                scope,
                tags,
                created,
                updated,
                last_used,
                source,
                importance,
                pinned,
                expires,
                struck,
                text,
                line,
                rank,
            ) = row.map_err(|e| e.to_string())?;
            candidates.push(Candidate {
                row: Row {
                    id,
                    topic,
                    kind: meta::Kind::parse(&kind).unwrap_or_default(),
                    scope: meta::Scope::parse(&scope).unwrap_or_default(),
                    tags: tags
                        .split_whitespace()
                        .map(str::to_owned)
                        .collect::<Vec<_>>(),
                    created,
                    updated,
                    last_used,
                    source: meta::Source::parse(&source).unwrap_or_default(),
                    importance: importance.clamp(0, 10) as u8,
                    pinned,
                    expires,
                    struck,
                    text,
                    line,
                },
                rank,
            });
        }
        Ok(candidates)
    }

    /// Stamps `last_used` on the entries a search returned, in one
    /// transaction. Index-only: the Markdown files, and with them the prompt
    /// fingerprint, do not move.
    pub fn touch(&self, ids: &[String], day: &str) -> Result<(), String> {
        if ids.is_empty() {
            return Ok(());
        }
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        for id in ids {
            tx.execute(
                "UPDATE entries SET last_used = ?1 WHERE id = ?2",
                params![day, id],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())
    }
}

/// The files that make up a Bot's memory, as (relative path, topic key)
/// pairs. The topic key is "" for MEMORY.md and "archive" for the archive.
fn memory_files(root: &Path, id: &str) -> Result<Vec<(String, String)>, String> {
    let loaded = files::load(root, id, None)?;
    let mut files = vec![
        ("MEMORY.md".to_string(), String::new()),
        ("memory/archive.md".to_string(), "archive".to_string()),
    ];
    files.extend(
        loaded
            .topics
            .iter()
            .map(|t| (format!("memory/{t}.md"), t.clone())),
    );
    Ok(files)
}

/// The mtime (nanos since epoch) and length of a file, or None when it cannot
/// be stated. Used to skip re-reading unchanged files on warm reconciles; the
/// content hash is still recorded for correctness checks.
fn file_stamp(root: &Path, id: &str, path: &str) -> Option<(i64, i64)> {
    let meta = std::fs::metadata(root.join(id).join(path)).ok()?;
    let mtime = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos() as i64;
    Some((mtime, meta.len() as i64))
}

/// Brings the index up to date with the Markdown files: re-parses only the
/// files whose mtime, length or content hash changed, drops entries of deleted
/// files, and rebuilds the FTS table when anything moved. Returns the open
/// index.
pub fn reconcile(root: &Path, id: &str) -> Result<Index, String> {
    let _guard = INDEX_LOCK.lock().map_err(|e| e.to_string())?;
    let index = Index::open(root, id)?;
    let known = index.file_states()?;
    let mut seen = std::collections::HashSet::new();
    for (path, topic) in memory_files(root, id)? {
        seen.insert(path.clone());
        let stamp = file_stamp(root, id, &path);
        if let (Some((mtime, len)), Some((_, known_mtime, known_len))) = (stamp, known.get(&path)) {
            if mtime == *known_mtime && len == *known_len {
                continue;
            }
        }
        let file = files::read(root, id, None, &path)?;
        let hash = file.hash.clone();
        if let Some((known_hash, _, _)) = known.get(&path) {
            if known_hash == &hash {
                // Same content despite a new stamp (a rewrite with identical
                // bytes): refresh the stamp and skip the re-parse.
                let (mtime, len) = stamp.unwrap_or((0, 0));
                index.set_file_state(&path, &hash, mtime, len)?;
                continue;
            }
        }
        let text = file.text.unwrap_or_default();
        let rows: Vec<Row> = text
            .lines()
            .filter(|line| line.trim_start().starts_with("- "))
            .map(meta::parse_line)
            .filter_map(|parsed| Row::from_parsed(&topic, &parsed))
            .collect();
        index.replace_topic(&topic, &rows)?;
        let (mtime, len) = stamp.unwrap_or((0, 0));
        index.set_file_state(&path, &hash, mtime, len)?;
    }
    for path in known.keys() {
        if !seen.contains(path) {
            let topic = path
                .strip_prefix("memory/")
                .and_then(|rest| rest.strip_suffix(".md"))
                .unwrap_or("")
                .to_string();
            index.drop_file(path, &topic)?;
        }
    }
    Ok(index)
}

/// Searches the index. The caller must have reconciled first. Returns
/// candidates with their FTS5 rank; scoring against recency, importance and
/// tag overlap happens in [`super::search_with_limit`].
pub fn search_index(
    root: &Path,
    id: &str,
    terms: &[String],
    limit: usize,
) -> Result<Vec<Candidate>, String> {
    let _guard = INDEX_LOCK.lock().map_err(|e| e.to_string())?;
    let index = Index::open(root, id)?;
    index.search(terms, limit)
}

/// Stamps `last_used` on entries a search returned. Best-effort and
/// index-only.
pub fn touch(root: &Path, id: &str, ids: &[String], day: &str) {
    let Ok(_guard) = INDEX_LOCK.lock() else {
        return;
    };
    let Ok(index) = Index::open(root, id) else {
        return;
    };
    let _ = index.touch(ids, day);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root() -> PathBuf {
        let root = std::env::temp_dir().join(format!("mono-index-{}", crate::mono::new_id()));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn write_memory(root: &Path, id: &str, text: &str) {
        let dir = root.join(id);
        std::fs::create_dir_all(dir.join("memory")).unwrap();
        std::fs::write(dir.join("MEMORY.md"), text).unwrap();
    }

    #[test]
    fn reconcile_indexes_files_and_rebuilds_after_changes() {
        let root = temp_root();
        let id = "idx";
        write_memory(
            &root,
            id,
            "- 2026-12-01 · User prefers dark mode · @pin @kind:preference @tag:ui\n- 2026-12-02 · The build uses cargo\n",
        );
        let index = reconcile(&root, id).unwrap();
        let known = index.file_states().unwrap();
        assert!(known.contains_key("MEMORY.md"));
        let terms = vec!["dark".to_string()];
        let hits = search_index(&root, id, &terms, 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].row.text, "User prefers dark mode");
        assert!(hits[0].row.pinned);
        assert_eq!(hits[0].row.kind, meta::Kind::Preference);
        assert_eq!(hits[0].row.tags, vec!["ui".to_string()]);

        // Editing the file and reconciling again reflects the change.
        write_memory(
            &root,
            id,
            "- 2026-12-01 · User prefers light mode · @pin @kind:preference @tag:ui\n",
        );
        reconcile(&root, id).unwrap();
        let hits = search_index(&root, id, &["dark".to_string()], 10).unwrap();
        assert!(hits.is_empty());
        let hits = search_index(&root, id, &["light".to_string()], 10).unwrap();
        assert_eq!(hits.len(), 1);
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn deleting_the_index_loses_nothing_but_speed() {
        let root = temp_root();
        let id = "idx-del";
        write_memory(&root, id, "- 2026-12-01 · The build uses cargo\n");
        reconcile(&root, id).unwrap();
        let path = index_path(&root, id);
        assert!(path.exists());
        std::fs::remove_file(&path).unwrap();
        let hits = search_index(&root, id, &["cargo".to_string()], 10);
        // search_index alone does not reconcile; reconcile rebuilds.
        assert!(hits.is_err() || hits.unwrap().is_empty());
        reconcile(&root, id).unwrap();
        let hits = search_index(&root, id, &["cargo".to_string()], 10).unwrap();
        assert_eq!(hits.len(), 1);
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn last_used_is_index_only() {
        let root = temp_root();
        let id = "idx-touch";
        let text = "- 2026-12-01 · The build uses cargo\n";
        write_memory(&root, id, text);
        reconcile(&root, id).unwrap();
        let hits = search_index(&root, id, &["cargo".to_string()], 10).unwrap();
        let ids: Vec<String> = hits.iter().map(|h| h.row.id.clone()).collect();
        touch(&root, id, &ids, "2026-12-17");
        // The Markdown file is untouched.
        assert_eq!(
            std::fs::read_to_string(root.join(id).join("MEMORY.md")).unwrap(),
            text
        );
        let index = reconcile(&root, id).unwrap();
        let mut stmt = index
            .conn
            .prepare("SELECT last_used FROM entries WHERE id = ?1")
            .unwrap();
        let last_used: Option<String> = stmt.query_row(params![&ids[0]], |row| row.get(0)).unwrap();
        assert_eq!(last_used.as_deref(), Some("2026-12-17"));
        std::fs::remove_dir_all(root).ok();
    }
}
