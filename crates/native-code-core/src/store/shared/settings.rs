//! Native metadata lives separately from the desktop schema. Updating one key
//! must not clone, serialize and fsync every cached app result under the Store
//! mutex. SQLite commits only the changed key and retains durable receipts.
use super::{parse, sql};
use rusqlite::{params, Connection, OpenFlags, Transaction, TransactionBehavior};
use std::{collections::BTreeMap, path::Path};

type Snapshot = BTreeMap<String, String>;

/// Settings written by versions that still named Bots "monos". They are moved
/// once to their current keys so receipts, delivery markers, cached context
/// fingerprints and the roster survive the rename.
pub(crate) fn migrated_key(key: &str) -> Option<String> {
    for (from, to) in [
        ("mono-roster", "bot-roster"),
        ("mono-session-filters", "bot-session-filters"),
    ] {
        if key == from {
            return Some(to.into());
        }
    }
    for (from, to) in [
        ("mono-app-receipt:", "bot-app-receipt:"),
        ("mono-delivered:", "bot-delivered:"),
        ("mono-context:", "bot-context:"),
    ] {
        if let Some(rest) = key.strip_prefix(from) {
            return Some(format!("{to}{rest}"));
        }
    }
    None
}

fn migrate_snapshot(values: Snapshot) -> (Snapshot, Vec<String>, Vec<(String, String)>) {
    let mut next = Snapshot::new();
    let mut removed = Vec::new();
    let mut inserted = Vec::new();
    for (key, value) in values {
        if let Some(new_key) = migrated_key(&key) {
            removed.push(key);
            if !next.contains_key(&new_key) {
                next.insert(new_key.clone(), value.clone());
                inserted.push((new_key, value));
            }
        } else {
            next.insert(key, value);
        }
    }
    (next, removed, inserted)
}

fn legacy(path: &Path) -> Result<Snapshot, String> {
    match std::fs::read_to_string(path) {
        Ok(raw) => parse(&raw),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(error) => Err(error.to_string()),
    }
}

pub(super) fn open(
    database: &Path,
    read_only: bool,
) -> Result<(Snapshot, Option<Connection>), String> {
    if database == Path::new(":memory:") {
        return Ok((BTreeMap::new(), None));
    }
    let name = database.file_name().unwrap_or_default().to_string_lossy();
    let path = database.with_file_name(format!("{name}.gpui.sqlite3"));
    let old_path = database.with_file_name(format!("{name}.gpui.json"));
    if read_only && !path.exists() {
        let (values, _, _) = migrate_snapshot(legacy(&old_path)?);
        return Ok((values, None));
    }
    if !read_only {
        // Match the old metadata file's permissions before storing any values.
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(_) => (),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(error) => return Err(error.to_string()),
        }
    }
    let flags = if read_only {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    } else {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    };
    let conn = sql(Connection::open_with_flags(&path, flags))?;
    sql(conn.busy_timeout(std::time::Duration::from_secs(5)))?;
    let version: i64 = sql(conn.query_row("PRAGMA user_version", [], |row| row.get(0)))?;
    if version > 1 {
        return Err(format!("Unsupported native settings version: {version}"));
    }
    if read_only && version == 0 {
        // An interrupted initial import has not replaced the legacy snapshot.
        let (values, _, _) = migrate_snapshot(legacy(&old_path)?);
        return Ok((values, None));
    }
    if !read_only {
        sql(conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;"))?;
        if version == 0 {
            // Another native window may have finished the import while this
            // connection waited. Acquire the writer before checking its marker.
            let tx = sql(Transaction::new_unchecked(
                &conn,
                TransactionBehavior::Immediate,
            ))?;
            let version: i64 = sql(tx.query_row("PRAGMA user_version", [], |row| row.get(0)))?;
            if version == 0 {
                let (values, _, _) = migrate_snapshot(legacy(&old_path)?);
                sql(tx.execute_batch(
                    "CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);",
                ))?;
                {
                    let mut insert =
                        sql(tx.prepare("INSERT INTO settings(key,value) VALUES(?1,?2)"))?;
                    for (key, value) in &values {
                        sql(insert.execute(params![key, value]))?;
                    }
                }
                // The marker and all imported keys commit together. Keep the old
                // file untouched as a backup, but never re-import stale values.
                sql(tx.execute_batch("PRAGMA user_version=1;"))?;
                sql(tx.commit())?;
                return Ok((values, Some(conn)));
            }
        }
    }
    let values = {
        let mut query = sql(conn.prepare("SELECT key,value FROM settings"))?;
        let values = sql(query.query_map([], |row| Ok((row.get(0)?, row.get(1)?))))?;
        sql(values.collect())?
    };
    let (values, removed, inserted) = migrate_snapshot(values);
    if !read_only && (!removed.is_empty() || !inserted.is_empty()) {
        let tx = sql(Transaction::new_unchecked(
            &conn,
            TransactionBehavior::Immediate,
        ))?;
        for old in &removed {
            sql(tx.execute("DELETE FROM settings WHERE key=?1", params![old]))?;
        }
        for (key, value) in &inserted {
            sql(tx.execute(
                "INSERT OR IGNORE INTO settings(key,value) VALUES(?1,?2)",
                params![key, value],
            ))?;
        }
        sql(tx.commit())?;
    }
    Ok((values, Some(conn)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    #[test]
    fn legacy_settings_and_large_receipts_import_once_without_changing_desktop_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("native-code.db");
        drop(Store::open_desktop(&path).unwrap());
        // Exercise a legacy installation, before the sidecar existed.
        std::fs::remove_file(dir.path().join("native-code.db.gpui.sqlite3")).unwrap();
        let old = dir.path().join("native-code.db.gpui.json");
        let receipt = "large result".repeat(100_000);
        let values = BTreeMap::from([
            ("workspace", "saved tabs"),
            ("bot-app-receipt:1:request", receipt.as_str()),
        ]);
        let original = serde_json::to_vec(&values).unwrap();
        std::fs::write(&old, &original).unwrap();
        let desktop = std::fs::read(&path).unwrap();
        let store = Store::open_desktop(&path).unwrap();
        assert_eq!(
            store.setting("workspace").unwrap().as_deref(),
            Some("saved tabs")
        );
        assert_eq!(
            store.setting("bot-app-receipt:1:request").unwrap(),
            Some(receipt.clone())
        );
        store.save_setting("workspace", "new tabs").unwrap();
        drop(store);
        assert_eq!(std::fs::read(&old).unwrap(), original);
        assert_eq!(std::fs::read(&path).unwrap(), desktop);
        let reopened = Store::open_desktop(&path).unwrap();
        assert_eq!(
            reopened.setting("workspace").unwrap().as_deref(),
            Some("new tabs")
        );
        assert_eq!(
            reopened.setting("bot-app-receipt:1:request").unwrap(),
            Some(receipt)
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(dir.path().join("native-code.db.gpui.sqlite3"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn small_updates_do_not_rewrite_large_cached_results_and_unchanged_saves_do_not_write() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_desktop(&dir.path().join("native-code.db")).unwrap();
        store
            .save_setting("bot-app-receipt:1:large", &"x".repeat(10_000_000))
            .unwrap();
        let conn = store.shared.as_ref().unwrap().extras_db.as_ref().unwrap();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
            .unwrap();
        let wal = dir.path().join("native-code.db.gpui.sqlite3-wal");
        for i in 0..10 {
            store.save_setting("workspace", &i.to_string()).unwrap();
        }
        let bytes = std::fs::metadata(&wal).unwrap().len();
        assert!(bytes < 100_000, "ten tiny updates wrote {bytes} bytes");
        let changes = conn.total_changes();
        store.save_setting("workspace", "9").unwrap();
        assert_eq!(conn.total_changes(), changes);
        assert_eq!(std::fs::metadata(&wal).unwrap().len(), bytes);
    }

    #[test]
    fn failed_save_preserves_the_committed_cache_and_can_be_retried() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_desktop(&dir.path().join("native-code.db")).unwrap();
        store.save_setting("workspace", "old").unwrap();
        let conn = store.shared.as_ref().unwrap().extras_db.as_ref().unwrap();
        conn.execute_batch("PRAGMA query_only=ON").unwrap();
        assert!(store.save_setting("workspace", "new").is_err());
        assert_eq!(store.setting("workspace").unwrap().as_deref(), Some("old"));
        conn.execute_batch("PRAGMA query_only=OFF").unwrap();
        store.save_setting("workspace", "new").unwrap();
        assert_eq!(store.setting("workspace").unwrap().as_deref(), Some("new"));
    }

    #[test]
    fn read_only_legacy_access_does_not_create_or_import_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("native-code.db");
        let old = dir.path().join("native-code.db.gpui.json");
        std::fs::write(&old, r#"{"workspace":"saved"}"#).unwrap();
        let (values, conn) = open(&path, true).unwrap();
        assert_eq!(values["workspace"], "saved");
        assert!(conn.is_none());
        assert!(!dir.path().join("native-code.db.gpui.sqlite3").exists());
        assert_eq!(
            std::fs::read_to_string(&old).unwrap(),
            r#"{"workspace":"saved"}"#
        );
    }

    #[test]
    fn read_only_reopen_sees_current_settings_and_refuses_writes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("native-code.db");
        let store = Store::open_desktop(&path).unwrap();
        store.save_setting("workspace", "current").unwrap();
        let reader = Store::read_desktop(&path).unwrap();
        assert_eq!(
            reader.setting("workspace").unwrap().as_deref(),
            Some("current")
        );
        assert!(reader.save_setting("workspace", "wrong").is_err());
    }

    #[test]
    fn legacy_mono_settings_keys_are_renamed_without_overwriting_current_values() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("native-code.db");
        let old = dir.path().join("native-code.db.gpui.json");
        let values = BTreeMap::from([
            ("mono-roster", r#"{"monos":[]}"#),
            ("mono-session-filters", "filters"),
            ("mono-app-receipt:1:request", "old receipt"),
            ("mono-delivered:1", "old delivered"),
            ("mono-context:abc", "old context"),
            ("bot-context:abc", "current context"),
        ]);
        std::fs::write(&old, serde_json::to_vec(&values).unwrap()).unwrap();
        let store = Store::open_desktop(&path).unwrap();
        assert_eq!(
            store.setting("bot-roster").unwrap().as_deref(),
            Some(r#"{"monos":[]}"#)
        );
        assert_eq!(
            store.setting("bot-session-filters").unwrap().as_deref(),
            Some("filters")
        );
        assert_eq!(
            store
                .setting("bot-app-receipt:1:request")
                .unwrap()
                .as_deref(),
            Some("old receipt")
        );
        assert_eq!(
            store.setting("bot-delivered:1").unwrap().as_deref(),
            Some("old delivered")
        );
        assert_eq!(
            store.setting("bot-context:abc").unwrap().as_deref(),
            Some("current context")
        );
        for legacy_key in [
            "mono-roster",
            "mono-session-filters",
            "mono-app-receipt:1:request",
            "mono-delivered:1",
            "mono-context:abc",
        ] {
            assert_eq!(store.setting(legacy_key).unwrap(), None, "{legacy_key}");
        }
        drop(store);
        let (stored, conn) = open(&path, true).unwrap();
        assert!(conn.is_some());
        assert!(!stored.contains_key("mono-roster"));
        assert_eq!(stored["bot-context:abc"], "current context");
        // A read-only legacy backup without a sidecar is migrated in memory.
        let backup = tempfile::tempdir().unwrap();
        let backup_path = backup.path().join("native-code.db");
        std::fs::write(
            backup.path().join("native-code.db.gpui.json"),
            r#"{"mono-context:abc":"legacy","mono-roster":"{}"}"#,
        )
        .unwrap();
        let (snapshot, conn) = open(&backup_path, true).unwrap();
        assert!(conn.is_none());
        assert_eq!(snapshot["bot-context:abc"], "legacy");
        assert_eq!(snapshot["bot-roster"], "{}");
        assert!(!snapshot.contains_key("mono-context:abc"));
        assert!(!backup.path().join("native-code.db.gpui.sqlite3").exists());
    }

    #[test]
    fn failed_import_is_retryable_without_losing_legacy_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("native-code.db");
        let old = dir.path().join("native-code.db.gpui.json");
        std::fs::write(&old, "invalid JSON").unwrap();
        assert!(open(&path, false).is_err());
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "invalid JSON");
        std::fs::write(&old, r#"{"workspace":"recovered"}"#).unwrap();
        assert_eq!(open(&path, false).unwrap().0["workspace"], "recovered");
    }
}
