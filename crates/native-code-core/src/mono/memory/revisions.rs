//! Immutable journal of memory writes.
//!
//! Every memory mutation stores the full file snapshot before and after it,
//! so history, a simple line diff and snapshots can be read back without
//! touching the live Markdown. The journal is a small SQLite database beside
//! the memory files (`memory/revisions.sqlite3`) bounded to the newest
//! [`MAX_REVISIONS`] entries; rotation never touches the current files.

use super::super::files;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Mutex,
};

pub const REVISIONS_FILE: &str = "revisions.sqlite3";
/// How many revisions are kept per Bot. Older ones rotate out; the live
/// memory files remain the source of truth and are never rewritten by rotation.
pub const MAX_REVISIONS: usize = 200;

static REVISION_LOCK: Mutex<()> = Mutex::new(());

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS revisions (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    timestamp INTEGER NOT NULL,
    action TEXT NOT NULL,
    origin TEXT NOT NULL,
    topic TEXT NOT NULL,
    entry TEXT NOT NULL,
    before TEXT NOT NULL,
    after TEXT NOT NULL,
    before_hash TEXT NOT NULL,
    after_hash TEXT NOT NULL,
    reverted_from TEXT
);
CREATE INDEX IF NOT EXISTS revisions_topic ON revisions(topic, seq DESC);
";

/// Who initiated the memory write. Shown in the history list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    Agent,
    User,
    Api,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::User => "user",
            Self::Api => "api",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "agent" => Self::Agent,
            "user" => Self::User,
            "api" => Self::Api,
            _ => return None,
        })
    }
}

/// The mutation a revision records.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Add,
    Replace,
    Remove,
    Pin,
    Revert,
    Fit,
    Edit,
}

impl Action {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Replace => "replace",
            Self::Remove => "remove",
            Self::Pin => "pin",
            Self::Revert => "revert",
            Self::Fit => "fit",
            Self::Edit => "edit",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "add" => Self::Add,
            "replace" => Self::Replace,
            "remove" => Self::Remove,
            "pin" => Self::Pin,
            "revert" => Self::Revert,
            "fit" => Self::Fit,
            "edit" => Self::Edit,
            _ => return None,
        })
    }
}

/// Input to [`append`] from the memory write pipeline.
pub(super) struct NewRevision {
    pub timestamp: u64,
    pub action: Action,
    pub origin: Origin,
    /// Empty for `MEMORY.md`, else the topic name without `.md`.
    pub topic: String,
    pub entry: String,
    pub before: String,
    pub after: String,
    pub reverted_from: Option<String>,
}

/// One journal entry. `before`/`after` (and their hashes) are present for
/// `show_revision` and omitted from the lighter history/diff listing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Revision {
    pub id: String,
    pub timestamp: u64,
    pub action: Action,
    pub origin: Origin,
    pub topic: Option<String>,
    pub file: String,
    pub entry: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverted_from: Option<String>,
    /// Lines added by this revision, in order.
    pub added: Vec<String>,
    /// Lines removed by this revision, in order.
    pub removed: Vec<String>,
}

/// Result of `memory.history`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct History {
    /// Total revisions matching the filter (rotation keeps it <= MAX_REVISIONS).
    pub total: usize,
    pub revisions: Vec<Revision>,
}

fn file_for_topic(topic: &str) -> String {
    if topic.is_empty() {
        "MEMORY.md".into()
    } else {
        format!("memory/{topic}.md")
    }
}

fn db_path(root: &Path, id: &str) -> PathBuf {
    root.join(id).join("memory").join(REVISIONS_FILE)
}

#[cfg(unix)]
fn private_file(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if std::fs::metadata(path).is_ok() {
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
}

/// Opens the journal, creating it when `create` is true. Read paths do not
/// create a database for a Bot that never recorded a revision.
fn connect(root: &Path, id: &str, create: bool) -> Result<Option<Connection>, String> {
    let path = db_path(root, id);
    if !create && !path.exists() {
        return Ok(None);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let conn = Connection::open(&path).map_err(|e| format!("memory revisions: {e}"))?;
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .map_err(|e| format!("memory revisions: {e}"))?;
    conn.execute_batch(SCHEMA)
        .map_err(|e| format!("memory revisions schema: {e}"))?;
    #[cfg(unix)]
    private_file(&path);
    Ok(Some(conn))
}

/// Simple line diff: lines present only before are removed, lines present only
/// after are added; unchanged lines are ignored. Duplicates are multiset-aware.
pub fn diff_lines(before: &str, after: &str) -> (Vec<String>, Vec<String>) {
    let before_lines: Vec<&str> = before.lines().collect();
    let after_lines: Vec<&str> = after.lines().collect();
    let mut after_counts: HashMap<&str, usize> = HashMap::new();
    for line in &after_lines {
        *after_counts.entry(line).or_default() += 1;
    }
    let mut removed = Vec::new();
    for line in &before_lines {
        let count = after_counts.entry(line).or_default();
        if *count > 0 {
            *count -= 1;
        } else {
            removed.push((*line).to_string());
        }
    }
    let mut before_counts: HashMap<&str, usize> = HashMap::new();
    for line in &before_lines {
        *before_counts.entry(line).or_default() += 1;
    }
    let mut added = Vec::new();
    for line in &after_lines {
        let count = before_counts.entry(line).or_default();
        if *count > 0 {
            *count -= 1;
        } else {
            added.push((*line).to_string());
        }
    }
    (added, removed)
}

/// Appends one revision and rotates out the oldest beyond [`MAX_REVISIONS`].
pub(super) fn append(root: &Path, id: &str, revision: NewRevision) -> Result<String, String> {
    let _guard = REVISION_LOCK.lock().map_err(|e| e.to_string())?;
    let mut conn = connect(root, id, true)?.expect("created journal");
    let revision_id = format!("rev-{}", crate::mono::new_id());
    let before_hash = files::content_hash(&revision.before);
    let after_hash = files::content_hash(&revision.after);
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO revisions(id,timestamp,action,origin,topic,entry,before,after,before_hash,after_hash,reverted_from)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
        params![
            revision_id,
            revision.timestamp.min(i64::MAX as u64) as i64,
            revision.action.as_str(),
            revision.origin.as_str(),
            revision.topic,
            revision.entry,
            revision.before,
            revision.after,
            before_hash,
            after_hash,
            revision.reverted_from,
        ],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "DELETE FROM revisions WHERE seq NOT IN (SELECT seq FROM revisions ORDER BY seq DESC LIMIT ?1)",
        params![MAX_REVISIONS as i64],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(revision_id)
}

fn row_to_revision(
    row: &rusqlite::Row<'_>,
    include_content: bool,
) -> rusqlite::Result<(Revision, String, String)> {
    let action: String = row.get(2)?;
    let origin: String = row.get(3)?;
    let topic: String = row.get(4)?;
    let before: String = row.get(6)?;
    let after: String = row.get(7)?;
    let (added, removed) = diff_lines(&before, &after);
    Ok((
        Revision {
            id: row.get(0)?,
            timestamp: row.get::<_, i64>(1)?.max(0) as u64,
            action: Action::parse(&action).unwrap_or(Action::Edit),
            origin: Origin::parse(&origin).unwrap_or(Origin::Api),
            topic: (!topic.is_empty()).then_some(topic.clone()),
            file: file_for_topic(&topic),
            entry: row.get(5)?,
            before: include_content.then(|| before.clone()),
            after: include_content.then(|| after.clone()),
            before_hash: include_content
                .then(|| row.get::<_, String>(8))
                .transpose()?,
            after_hash: include_content
                .then(|| row.get::<_, String>(9))
                .transpose()?,
            reverted_from: row.get(10)?,
            added,
            removed,
        },
        before,
        after,
    ))
}

/// Newest-first revisions, optionally filtered by topic ("": MEMORY.md).
pub fn list(root: &Path, id: &str, topic: Option<&str>, limit: usize) -> Result<History, String> {
    let _guard = REVISION_LOCK.lock().map_err(|e| e.to_string())?;
    let Some(conn) = connect(root, id, false)? else {
        return Ok(History {
            total: 0,
            revisions: Vec::new(),
        });
    };
    let total: i64 = conn
        .query_row(
            "SELECT count(*) FROM revisions WHERE (?1 IS NULL OR topic=?1)",
            params![topic],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    let mut statement = conn
        .prepare(
            "SELECT id,timestamp,action,origin,topic,entry,before,after,before_hash,after_hash,reverted_from
             FROM revisions WHERE (?1 IS NULL OR topic=?1) ORDER BY seq DESC LIMIT ?2",
        )
        .map_err(|e| e.to_string())?;
    let rows = statement
        .query_map(params![topic, limit.max(1) as i64], |row| {
            row_to_revision(row, false).map(|(revision, _, _)| revision)
        })
        .map_err(|e| e.to_string())?;
    let revisions = rows
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok(History {
        total: total.max(0) as usize,
        revisions,
    })
}

/// One revision with its full before/after snapshots.
pub fn get(root: &Path, id: &str, revision_id: &str) -> Result<Revision, String> {
    let _guard = REVISION_LOCK.lock().map_err(|e| e.to_string())?;
    let Some(conn) = connect(root, id, false)? else {
        return Err("Memory revision not found".into());
    };
    let mut statement = conn
        .prepare(
            "SELECT id,timestamp,action,origin,topic,entry,before,after,before_hash,after_hash,reverted_from
             FROM revisions WHERE id=?1",
        )
        .map_err(|e| e.to_string())?;
    let mut rows = statement
        .query_map(params![revision_id], |row| {
            row_to_revision(row, true).map(|(revision, _, _)| revision)
        })
        .map_err(|e| e.to_string())?;
    match rows.next() {
        Some(row) => row.map_err(|e| e.to_string()),
        None => Err("Memory revision not found".into()),
    }
}

/// Simple diff for one revision (`added`/`removed` lines, no snapshots).
pub fn diff(root: &Path, id: &str, revision_id: &str) -> Result<Revision, String> {
    let mut revision = get(root, id, revision_id)?;
    revision.before = None;
    revision.after = None;
    revision.before_hash = None;
    revision.after_hash = None;
    Ok(revision)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_lines_are_multiset_aware_and_keep_order() {
        let (added, removed) = diff_lines("- a\n- b\n- b\n", "- a\n- c\n- b\n- c\n");
        assert_eq!(removed, vec!["- b".to_string()]);
        assert_eq!(added, vec!["- c".to_string(), "- c".to_string()]);
        let (added, removed) = diff_lines("", "- a\n- b\n");
        assert!(removed.is_empty());
        assert_eq!(added, vec!["- a".to_string(), "- b".to_string()]);
        let (added, removed) = diff_lines("same\n", "same\n");
        assert!(added.is_empty() && removed.is_empty());
    }

    #[test]
    fn append_rotates_to_the_bounded_window_and_reads_back() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let mut ids = Vec::new();
        for n in 0..(MAX_REVISIONS + 5) {
            let id = append(
                root,
                "m",
                NewRevision {
                    timestamp: n as u64,
                    action: Action::Add,
                    origin: Origin::User,
                    topic: String::new(),
                    entry: format!("fact {n}"),
                    before: String::new(),
                    after: format!("- fact {n}\n"),
                    reverted_from: None,
                },
            )
            .unwrap();
            ids.push(id);
        }
        let history = list(root, "m", None, 500).unwrap();
        assert_eq!(history.total, MAX_REVISIONS);
        assert_eq!(history.revisions.len(), MAX_REVISIONS);
        assert_eq!(
            history.revisions[0].entry,
            format!("fact {}", MAX_REVISIONS + 4)
        );
        assert!(get(root, "m", &ids[0]).is_err(), "oldest rotated out");
        assert!(get(root, "m", ids.last().unwrap())
            .unwrap()
            .before
            .is_some());
        assert!(list(root, "never-written", None, 10)
            .unwrap()
            .revisions
            .is_empty());
    }
}
