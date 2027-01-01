//! Collects a consistent snapshot of the app data folder for a backup.
//!
//! SQLite databases are copied with `VACUUM INTO`, which reads committed WAL
//! data and yields a self-contained file without `-wal`/`-shm` sidecars. Other
//! regular files are copied byte for byte; symlinks and Bot `workspace/`
//! trees are skipped.
use super::{
    format::{self, BackupManifest, BackupSummary, ManifestFile},
    is_allowed_path, MAX_FILE_BYTES, MAX_MEMBERS, MAX_TOTAL_BYTES, PAYLOAD_FORMAT, VERSION,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::TempDir;

const ROOT_FILES: &[&str] = &[
    "engines.json",
    "mcp-servers.json",
    "images.json",
    "web.json",
    "remote-machines.json",
    "connectors/connectors.json",
];

const ROOT_DIRS: &[&str] = &[
    "bots",
    "skills-library",
    "backgrounds",
    "project-images",
    "generated",
];

pub(crate) struct Collected {
    /// Temporary folder that owns the staged tree until the backup is sealed.
    pub(crate) workspace: TempDir,
    pub(crate) manifest: BackupManifest,
}

struct Collector {
    data_dir: PathBuf,
    staging: PathBuf,
    files: BTreeMap<String, u64>,
    total_bytes: u64,
}

impl Collector {
    fn new(data_dir: &Path, staging: &Path) -> Self {
        Self {
            data_dir: data_dir.to_path_buf(),
            staging: staging.to_path_buf(),
            files: BTreeMap::new(),
            total_bytes: 0,
        }
    }

    fn check_room(&self, rel: &str, size: u64) -> Result<(), String> {
        if self.files.contains_key(rel) {
            return Err(format!("Cannot back up {rel} more than once."));
        }
        if self.files.len() >= MAX_MEMBERS {
            return Err(format!(
                "The data folder has more than {MAX_MEMBERS} backup files; it is too large to back up."
            ));
        }
        if size > MAX_FILE_BYTES {
            return Err(format!(
                "{rel} is larger than the {} MiB per-file backup limit.",
                MAX_FILE_BYTES / (1024 * 1024)
            ));
        }
        let next = self.total_bytes.saturating_add(size);
        if next > MAX_TOTAL_BYTES {
            return Err(format!(
                "The data folder is larger than the {} MiB backup limit.",
                MAX_TOTAL_BYTES / (1024 * 1024)
            ));
        }
        Ok(())
    }

    fn register_staged(&mut self, rel: &str, staged: &Path) -> Result<(), String> {
        if self.files.contains_key(rel) {
            return Err(format!("Cannot back up {rel} more than once."));
        }
        let metadata = fs::symlink_metadata(staged)
            .map_err(|error| format!("Cannot inspect {}: {error}", staged.display()))?;
        if !metadata.is_file() {
            return Err(format!("{rel} is not a regular file."));
        }
        let size = metadata.len();
        if self.files.len() >= MAX_MEMBERS {
            return Err(format!(
                "The data folder has more than {MAX_MEMBERS} backup files; it is too large to back up."
            ));
        }
        if size > MAX_FILE_BYTES {
            return Err(format!(
                "{rel} is larger than the {} MiB per-file backup limit.",
                MAX_FILE_BYTES / (1024 * 1024)
            ));
        }
        self.total_bytes = self.total_bytes.saturating_add(size);
        if self.total_bytes > MAX_TOTAL_BYTES {
            return Err(format!(
                "The data folder is larger than the {} MiB backup limit.",
                MAX_TOTAL_BYTES / (1024 * 1024)
            ));
        }
        self.files.insert(rel.to_owned(), size);
        Ok(())
    }

    fn staged_path(&self, rel: &str) -> PathBuf {
        self.staging.join(rel)
    }

    fn add_file(&mut self, rel: &str, src: &Path) -> Result<bool, String> {
        let metadata = match fs::symlink_metadata(src) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(format!("Cannot inspect {}: {error}", src.display())),
        };
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Ok(false);
        }
        self.check_room(rel, metadata.len())?;
        let destination = self.staged_path(rel);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("Cannot create {}: {error}", parent.display()))?;
        }
        fs::copy(src, &destination)
            .map_err(|error| format!("Cannot copy {} into the backup: {error}", src.display()))?;
        self.register_staged(rel, &destination)?;
        Ok(true)
    }

    fn add_sqlite(&mut self, rel: &str, src: &Path) -> Result<bool, String> {
        let metadata = match fs::symlink_metadata(src) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(format!("Cannot inspect {}: {error}", src.display())),
        };
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Ok(false);
        }
        self.check_room(rel, metadata.len())?;
        let destination = self.staged_path(rel);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("Cannot create {}: {error}", parent.display()))?;
        }
        snapshot_sqlite(src, &destination)?;
        self.register_staged(rel, &destination)?;
        Ok(true)
    }

    fn walk_dir(&mut self, root_rel: &str, skip_workspace: bool) -> Result<(), String> {
        let source = self.data_dir.join(root_rel);
        let metadata = match fs::symlink_metadata(&source) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(format!("Cannot inspect {}: {error}", source.display())),
        };
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Ok(());
        }
        self.walk(root_rel, &source, skip_workspace)
    }

    fn walk(&mut self, rel: &str, source: &Path, skip_workspace: bool) -> Result<(), String> {
        let mut entries = Vec::new();
        for entry in fs::read_dir(source)
            .map_err(|error| format!("Cannot read {}: {error}", source.display()))?
        {
            entries
                .push(entry.map_err(|error| format!("Cannot read {}: {error}", source.display()))?);
        }
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let name_os = entry.file_name();
            let Some(name) = name_os.to_str() else {
                return Err(format!(
                    "Cannot back up a file with a non-UTF-8 name inside {}.",
                    source.display()
                ));
            };
            let file_type = entry
                .file_type()
                .map_err(|error| format!("Cannot inspect {}: {error}", entry.path().display()))?;
            if file_type.is_symlink() {
                continue;
            }
            let path = entry.path();
            if file_type.is_dir() {
                if skip_workspace
                    && name == "workspace"
                    && rel.starts_with("bots/")
                    && rel.matches('/').count() == 1
                {
                    continue;
                }
                let child_rel = format!("{rel}/{name}");
                self.walk(&child_rel, &path, skip_workspace)?;
                continue;
            }
            if !file_type.is_file() {
                continue;
            }
            let child_rel = format!("{rel}/{name}");
            if !is_allowed_path(&child_rel) {
                continue;
            }
            if is_sqlite_sidecar(name) {
                continue;
            }
            if is_sqlite_name(name) && looks_like_sqlite(&path) {
                self.add_sqlite(&child_rel, &path)?;
            } else {
                self.add_file(&child_rel, &path)?;
            }
        }
        Ok(())
    }
}

fn is_sqlite_name(name: &str) -> bool {
    name.ends_with(".sqlite3") || name.ends_with(".sqlite") || name.ends_with(".db")
}

fn is_sqlite_sidecar(name: &str) -> bool {
    let base = name
        .strip_suffix("-wal")
        .or_else(|| name.strip_suffix("-shm"))
        .or_else(|| name.strip_suffix("-journal"));
    base.is_some_and(is_sqlite_name)
}

fn looks_like_sqlite(path: &Path) -> bool {
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let mut header = [0u8; 16];
    file.read_exact(&mut header).is_ok() && &header == b"SQLite format 3\0"
}

/// Copies `source` into a self-contained SQLite database at `destination`
/// through `VACUUM INTO`, which includes committed WAL frames.
fn snapshot_sqlite(source: &Path, destination: &Path) -> Result<(), String> {
    if destination.exists() {
        fs::remove_file(destination)
            .map_err(|error| format!("Cannot replace {}: {error}", destination.display()))?;
    }
    let connection = Connection::open_with_flags(
        source,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .or_else(|_| Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY))
    .map_err(|error| format!("Cannot open {} for backup: {error}", source.display()))?;
    connection
        .busy_timeout(Duration::from_secs(10))
        .map_err(|error| format!("Cannot read {} for backup: {error}", source.display()))?;
    let target = destination.to_string_lossy().replace('\'', "''");
    connection
        .execute_batch(&format!("VACUUM INTO '{target}'"))
        .map_err(|error| {
            format!(
                "Cannot snapshot {} for backup: {error}. Close Native Code or try again.",
                source.display()
            )
        })?;
    Ok(())
}

fn open_read_only(path: &Path) -> Option<Connection> {
    if !path.is_file() {
        return None;
    }
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()
}

fn count_threads_and_messages(database: &Path) -> (u64, u64) {
    let Some(connection) = open_read_only(database) else {
        return (0, 0);
    };
    let threads = connection
        .query_row("SELECT COUNT(*) FROM sessions", [], |row| {
            row.get::<_, i64>(0)
        })
        .unwrap_or(0);
    let has_row_blocks = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='bot_blocks')
                AND EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='bot_transcripts')",
            [],
            |row| row.get::<_, bool>(0),
        )
        .unwrap_or(false);
    // New sessions keep their blocks in bot_blocks and leave blocks_json empty;
    // sessions without a bot_transcripts marker still use the legacy blob.
    let legacy = "SELECT COALESCE(SUM(CASE WHEN json_valid(s.blocks_json) AND json_type(s.blocks_json)='array' THEN json_array_length(s.blocks_json) ELSE 0 END),0)
        FROM sessions s WHERE NOT EXISTS (SELECT 1 FROM bot_transcripts t WHERE t.session_id=s.id)";
    let messages = if has_row_blocks {
        connection
            .query_row(
                &format!(
                    "SELECT COALESCE(({legacy}),0)
                        + COALESCE((SELECT COUNT(*) FROM bot_blocks b
                            WHERE EXISTS (SELECT 1 FROM sessions s WHERE s.id=b.session_id)),0)"
                ),
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap_or(0)
    } else {
        connection
            .query_row(
                "SELECT COALESCE(SUM(CASE WHEN json_valid(blocks_json) AND json_type(blocks_json)='array' THEN json_array_length(blocks_json) ELSE 0 END),0) FROM sessions",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap_or(0)
    };
    (threads.max(0) as u64, messages.max(0) as u64)
}

fn roster_count(raw: &str) -> Option<u64> {
    let value: serde_json::Value = serde_json::from_str(raw).ok()?;
    value
        .get("bots")
        .or_else(|| value.get("monos"))
        .and_then(|value| value.as_array())
        .map(|bots| bots.len() as u64)
}

fn count_bots(sidecar: &Path, legacy: &Path, data_dir: &Path) -> u64 {
    if let Some(connection) = open_read_only(sidecar) {
        for key in ["bot-roster", "mono-roster"] {
            if let Ok(Some(raw)) = connection
                .query_row("SELECT value FROM settings WHERE key=?1", [key], |row| {
                    row.get::<_, String>(0)
                })
                .optional()
            {
                if let Some(count) = roster_count(&raw) {
                    return count;
                }
            }
        }
    }
    if let Ok(raw) = fs::read_to_string(legacy) {
        if let Ok(values) = serde_json::from_str::<BTreeMap<String, String>>(&raw) {
            for key in ["bot-roster", "mono-roster"] {
                if let Some(count) = values.get(key).and_then(|raw| roster_count(raw)) {
                    return count;
                }
            }
        }
    }
    let mut ids = BTreeSet::new();
    for folder in ["bots", "monos"] {
        if let Ok(entries) = fs::read_dir(data_dir.join(folder)) {
            for entry in entries.flatten() {
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    if let Some(name) = entry.file_name().to_str() {
                        if !name.starts_with('.') && name != "workspace" {
                            ids.insert(name.to_owned());
                        }
                    }
                }
            }
        }
    }
    ids.len() as u64
}

fn count_artifacts(sidecar: &Path) -> u64 {
    let Some(connection) = open_read_only(sidecar) else {
        return 0;
    };
    let has_table = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='artifacts')",
            [],
            |row| row.get::<_, bool>(0),
        )
        .unwrap_or(false);
    if !has_table {
        return 0;
    }
    connection
        .query_row("SELECT COUNT(*) FROM artifacts", [], |row| {
            row.get::<_, i64>(0)
        })
        .unwrap_or(0)
        .max(0) as u64
}

pub(crate) fn collect(data_dir: &Path) -> Result<Collected, String> {
    // Move pre-rename `monos/` data before snapshotting so the backup always
    // contains the current `bots/` tree.
    crate::bot::migrate_data_dir(data_dir)
        .map_err(|error| format!("Cannot migrate Bot data before backup: {error}"))?;
    let workspace = tempfile::Builder::new()
        .prefix("ncbak-")
        .tempdir()
        .map_err(|error| format!("Cannot create a temporary backup folder: {error}"))?;
    let staging = workspace.path().to_path_buf();
    let mut collector = Collector::new(data_dir, &staging);

    let has_main = collector.add_sqlite("native-code.db", &data_dir.join("native-code.db"))?;
    let main_snapshot = staging.join("native-code.db");
    let (threads, messages) = if has_main {
        count_threads_and_messages(&main_snapshot)
    } else {
        (0, 0)
    };
    let artifacts = if has_main {
        count_artifacts(&main_snapshot)
    } else {
        0
    };
    collector.add_sqlite(
        "native-code.db.gpui.sqlite3",
        &data_dir.join("native-code.db.gpui.sqlite3"),
    )?;
    collector.add_file(
        "native-code.db.gpui.json",
        &data_dir.join("native-code.db.gpui.json"),
    )?;
    let bots = count_bots(
        &staging.join("native-code.db.gpui.sqlite3"),
        &staging.join("native-code.db.gpui.json"),
        data_dir,
    );

    for dir in ROOT_DIRS {
        collector.walk_dir(dir, *dir == "bots")?;
    }
    for file in ROOT_FILES {
        collector.add_file(file, &data_dir.join(file))?;
    }
    if data_dir.join("webhooks/webhooks.db").is_file() {
        collector.add_sqlite(
            "webhooks/webhooks.db",
            &data_dir.join("webhooks/webhooks.db"),
        )?;
    }

    if collector.files.is_empty() {
        return Err(format!(
            "Nothing to back up in {}: no app database, Bots, skills or settings were found.",
            data_dir.display()
        ));
    }

    let mut files = Vec::with_capacity(collector.files.len());
    let mut total = 0u64;
    for path in collector.files.keys() {
        let (size, sha256) = format::sha256_file(&staging.join(Path::new(path)))?;
        total = total.saturating_add(size);
        files.push(ManifestFile {
            path: path.clone(),
            size,
            sha256,
        });
    }
    let summary = BackupSummary {
        threads,
        messages,
        bots,
        artifacts,
        files: files.len() as u64,
        source_bytes: total,
    };
    let manifest = BackupManifest {
        format: PAYLOAD_FORMAT.into(),
        version: VERSION,
        created_at_ms: crate::time::now_ms().min(i64::MAX as u64) as i64,
        app_version: env!("CARGO_PKG_VERSION").into(),
        summary,
        files,
    };
    Ok(Collected {
        workspace,
        manifest,
    })
}
