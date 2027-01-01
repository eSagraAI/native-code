use super::{
    apply_pending_restore, discard_pending_restore, export, export_with_vault, inspect,
    pending_restore, restore, stage_restore, vault_not_ready_error, BackupInfo, BackupSummary,
    ExportReport, RestoreReport, MAGIC, VERSION,
};
use crate::artifacts::{ArtifactDraft, ArtifactFilter, ArtifactKind};
use crate::store::Store;
use crate::transcript::Row;
use crate::vault::{EntryInput, EntryKind, KeyMode, Scope, VaultService};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

const PASS: &str = "backup-test-passphrase";
const WRONG: &str = "wrong-passphrase-123";

fn write_file(root: &Path, relative: &str, bytes: &[u8]) {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

fn read_text(root: &Path, relative: &str) -> String {
    fs::read_to_string(root.join(relative)).unwrap()
}

fn snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, output: &mut BTreeMap<String, Vec<u8>>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let relative = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if entry.file_type().unwrap().is_dir() {
                if relative == ".backup-pending" {
                    continue;
                }
                walk(root, &path, output);
            } else {
                output.insert(relative, fs::read(&path).unwrap());
            }
        }
    }
    let mut output = BTreeMap::new();
    walk(root, root, &mut output);
    output
}

fn row(role: &str, text: &str, first: bool) -> Row {
    Row {
        role: role.into(),
        text: text.into(),
        first,
        sent_at: None,
    }
}

/// A data folder with a real desktop Store (kept open while exporting so the
/// WAL snapshot path is exercised), Bot files, skills, settings, artifacts and
/// excluded credentials.
fn source_fixture() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut store = Store::open_desktop(&root.join("native-code.db")).unwrap();
    let session = store.create("codex", "/work/atlas").unwrap();
    store.title(session.id, "Backup fixture thread").unwrap();
    store
        .write_rows(
            session.id,
            0,
            &[
                row("user", "Hello from the backup fixture", true),
                row("assistant", "Stored reply from the fixture", true),
            ],
        )
        .unwrap();
    store
        .save_setting(
            "bot-roster",
            r#"{"version":1,"bots":[{"id":"bot-1","name":"Atlas"}],"categories":[],"threadFolders":[],"hiddenSessions":[]}"#,
        )
        .unwrap();
    store
        .save_setting("workspace", "{\"project\":\"/work/atlas\"}")
        .unwrap();
    store
        .publish_artifact(
            ArtifactDraft {
                kind: Some(ArtifactKind::Document),
                title: Some("Restore report".into()),
                summary: Some("Fixture artifact".into()),
                body: Some("# Report\n\nArtifact body from the fixture".into()),
                ..Default::default()
            },
            session.id,
            "/work/atlas",
            "codex",
        )
        .unwrap();

    write_file(root, "bots/bot-1/SOUL.md", b"# Soul\nBe concise and kind.");
    write_file(root, "bots/bot-1/MEMORY.md", b"- remembers the fixture");
    write_file(
        root,
        "bots/bot-1/DIARY.md",
        b"## 2026-12-25\n- 10:00 - backed up",
    );
    write_file(
        root,
        "bots/bot-1/memory/topic.md",
        b"# Topic\nA memory topic",
    );
    write_file(root, "bots/bot-1/habits.json", b"[]");
    write_file(root, "bots/bot-1/heartbeat.json", b"{\"last\":1}");
    write_file(
        root,
        "bots/bot-1/workspace/repo/file.txt",
        b"workspace stays out",
    );
    write_file(root, "bots/index.json", b"{\"agents\":[]}");
    write_file(
        root,
        "skills-library/index.json",
        b"{\"format\":\"native-code-skills-library\"}",
    );
    write_file(
        root,
        "skills-library/skills/review/SKILL.md",
        b"---\nname: review\n---\nReview it",
    );
    write_file(
        root,
        "native-code.db.gpui.json",
        b"{\"workspace\":\"legacy\"}",
    );
    write_file(root, "engines.json", b"{\"version\":1,\"engines\":[]}");
    write_file(root, "mcp-servers.json", b"{\"version\":1,\"servers\":[]}");
    write_file(root, "images.json", b"{\"version\":1}");
    write_file(root, "web.json", b"{\"version\":1}");
    write_file(root, "remote-machines.json", b"[]");
    write_file(
        root,
        "connectors/connectors.json",
        b"{\"version\":1,\"backend\":\"direct\"}",
    );
    write_file(root, "backgrounds/wall.bin", &[1, 2, 3, 4]);
    write_file(root, "project-images/logo.bin", &[5, 6, 7]);
    write_file(root, "generated/image.bin", &[8, 9]);
    // Excluded credential/secret stores and caches.
    write_file(root, "vault/vault.ncv", b"VAULT SECRET SENTINEL");
    write_file(
        root,
        "provider-accounts/claude/default/credentials.json",
        b"PROVIDER CREDENTIAL SENTINEL",
    );
    write_file(
        root,
        "external-access.json",
        b"{\"token\":\"GRANT SECRET SENTINEL\"}",
    );
    write_file(root, "mobile-access.json", b"MOBILE SECRET SENTINEL");
    write_file(root, "sandbox/providers.json", b"SANDBOX SECRET SENTINEL");
    write_file(root, "email/email.db", b"EMAIL CACHE SENTINEL");
    write_file(root, "browser/profile/cookie", b"COOKIE SENTINEL");
    write_file(root, "checkpoints/turn/data.bin", b"CHECKPOINT SENTINEL");
    (dir, store)
}

fn minimal_source() -> (tempfile::TempDir, BuiltBackup) {
    let source = tempfile::tempdir().unwrap();
    write_file(
        source.path(),
        "engines.json",
        b"{\"version\":1,\"engines\":[{\"name\":\"fixture\"}]}",
    );
    write_file(source.path(), "bots/bot-a/SOUL.md", b"# Soul\nMinimal");
    let destination = tempfile::tempdir().unwrap();
    let archive = destination.path().join("minimal.ncbak");
    let report = export(source.path(), &archive, PASS).unwrap();
    (
        source,
        BuiltBackup {
            _dir: destination,
            archive,
            report,
        },
    )
}

/// Keeps the archive's folder alive when needed.
struct BuiltBackup {
    _dir: tempfile::TempDir,
    archive: PathBuf,
    report: ExportReport,
}

fn built_source_backup() -> (tempfile::TempDir, Store, BuiltBackup) {
    let (source, store) = source_fixture();
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("atlas.ncbak");
    let report = export(source.path(), &archive, PASS).unwrap();
    (
        source,
        store,
        BuiltBackup {
            _dir: dir,
            archive,
            report,
        },
    )
}

fn target_with_current_data() -> tempfile::TempDir {
    let target = tempfile::tempdir().unwrap();
    write_file(target.path(), "engines.json", b"{\"stale\":true}");
    write_file(target.path(), "bots/stale-bot/SOUL.md", b"# Stale");
    write_file(target.path(), "native-code.db-wal", b"stale wal bytes");
    write_file(
        target.path(),
        "native-code.db.gpui.sqlite3-wal",
        b"stale sideline wal",
    );
    write_file(target.path(), "vault/vault.ncv", b"KEEP MY VAULT");
    write_file(
        target.path(),
        "provider-accounts/login.json",
        b"KEEP MY LOGIN",
    );
    write_file(target.path(), "unmanaged-note.txt", b"leave me alone");
    target
}

#[test]
fn round_trip_restores_threads_bots_memory_settings_and_artifacts() {
    let (source, store, backup) = built_source_backup();
    assert_eq!(backup.report.info.summary.threads, 1);
    assert!(backup.report.info.summary.messages >= 2);
    assert_eq!(backup.report.info.summary.bots, 1);
    assert_eq!(backup.report.info.summary.artifacts, 1);
    assert!(backup.report.info.summary.files >= 10);
    assert!(backup.report.info.summary.source_bytes > 0);
    assert_eq!(backup.report.bytes, backup.report.info.file_bytes);
    assert_eq!(
        backup.report.bytes,
        fs::metadata(&backup.archive).unwrap().len()
    );

    let inspected = inspect(&backup.archive).unwrap();
    assert_eq!(inspected, backup.report.info);
    assert!(inspected.created_at_ms > 0);
    assert_eq!(inspected.version, VERSION);
    assert!(!inspected.app_version.is_empty());

    let bytes = fs::read(&backup.archive).unwrap();
    assert!(bytes.starts_with(&MAGIC));
    let text = String::from_utf8_lossy(&bytes);
    for sentinel in [
        "VAULT SECRET SENTINEL",
        "PROVIDER CREDENTIAL SENTINEL",
        "GRANT SECRET SENTINEL",
        "MOBILE SECRET SENTINEL",
        "SANDBOX SECRET SENTINEL",
        "EMAIL CACHE SENTINEL",
        "COOKIE SENTINEL",
        "CHECKPOINT SENTINEL",
        "workspace stays out",
        "Be concise and kind",
        "Hello from the backup fixture",
        "Backup fixture thread",
        "Artifact body from the fixture",
        "fixture-master-passphrase",
    ] {
        let leaked = text.contains(sentinel)
            || fs::read(&backup.archive)
                .unwrap()
                .windows(sentinel.len())
                .any(|window| window == sentinel.as_bytes());
        assert!(!leaked, "the encrypted backup leaked {sentinel:?}");
    }
    assert!(!text.contains(PASS));
    drop(store);

    let target = target_with_current_data();
    let restored = restore(target.path(), &backup.archive, PASS).unwrap();
    assert!(restored.applied);
    assert!(!restored.requires_restart);
    assert_eq!(restored.info.summary, backup.report.info.summary);
    assert_eq!(
        restored.info.created_at_ms,
        backup.report.info.created_at_ms
    );

    for relative in [
        "bots/bot-1/SOUL.md",
        "bots/bot-1/MEMORY.md",
        "bots/bot-1/DIARY.md",
        "bots/bot-1/memory/topic.md",
        "bots/bot-1/habits.json",
        "bots/bot-1/heartbeat.json",
        "bots/index.json",
        "native-code.db.gpui.json",
        "skills-library/index.json",
        "skills-library/skills/review/SKILL.md",
        "engines.json",
        "mcp-servers.json",
        "images.json",
        "web.json",
        "remote-machines.json",
        "connectors/connectors.json",
        "backgrounds/wall.bin",
        "project-images/logo.bin",
        "generated/image.bin",
    ] {
        assert_eq!(
            fs::read(target.path().join(relative)).unwrap(),
            fs::read(source.path().join(relative)).unwrap(),
            "{relative} should round-trip"
        );
    }
    // Replaced stale managed data.
    assert_eq!(
        read_text(target.path(), "engines.json"),
        read_text(source.path(), "engines.json")
    );
    assert!(!target.path().join("bots/stale-bot").exists());
    assert!(!target.path().join("bots/bot-1/workspace").exists());
    assert!(!target.path().join("native-code.db-wal").exists());
    assert!(!target
        .path()
        .join("native-code.db.gpui.sqlite3-wal")
        .exists());
    assert!(!target.path().join(".backup-pending").exists());
    // Unmanaged and excluded current data stays where it was.
    assert_eq!(read_text(target.path(), "vault/vault.ncv"), "KEEP MY VAULT");
    assert_eq!(
        read_text(target.path(), "provider-accounts/login.json"),
        "KEEP MY LOGIN"
    );
    assert_eq!(
        read_text(target.path(), "unmanaged-note.txt"),
        "leave me alone"
    );

    let restored_store = Store::read_desktop(&target.path().join("native-code.db")).unwrap();
    let sessions = restored_store.sessions().unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].title, "Backup fixture thread");
    assert_eq!(
        restored_store.setting("workspace").unwrap().as_deref(),
        Some("{\"project\":\"/work/atlas\"}")
    );
    assert_eq!(restored_store.artifact_total_count().unwrap(), 1);
    let artifact = restored_store
        .artifact_summaries(&ArtifactFilter {
            session_id: None,
            project: None,
            kind: None,
            query: None,
            limit: 10,
            offset: 0,
        })
        .unwrap();
    assert_eq!(artifact.len(), 1);
    assert_eq!(artifact[0].title, "Restore report");
    let roster = restored_store
        .setting("bot-roster")
        .unwrap()
        .expect("Bot roster restored");
    assert!(roster.contains("Atlas"));
}

#[test]
fn wrong_passphrase_fails_without_touching_current_data() {
    let (_source, _store, backup) = built_source_backup();
    let target = target_with_current_data();
    let before = snapshot(target.path());

    let error = restore(target.path(), &backup.archive, WRONG).unwrap_err();
    assert!(error.contains("Incorrect passphrase"), "{error}");
    assert!(!target.path().join(".backup-pending").exists());
    assert_eq!(snapshot(target.path()), before);

    let error = stage_restore(target.path(), &backup.archive, WRONG).unwrap_err();
    assert!(error.contains("Incorrect passphrase"), "{error}");
    assert!(!target.path().join(".backup-pending").exists());
    assert!(pending_restore(target.path()).unwrap().is_none());
    assert_eq!(snapshot(target.path()), before);

    // The right passphrase still works afterwards.
    let staged = stage_restore(target.path(), &backup.archive, PASS).unwrap();
    assert!(!staged.applied);
    assert!(staged.requires_restart);
    assert_eq!(snapshot(target.path()), before);
    let applied = apply_pending_restore(target.path()).unwrap().unwrap();
    assert!(applied.applied);
    assert_eq!(
        read_text(target.path(), "engines.json"),
        read_text(_source.path(), "engines.json")
    );
}

#[test]
fn corrupt_truncated_and_foreign_files_are_rejected_cleanly() {
    let (_source, backup) = minimal_source();
    let valid = fs::read(&backup.archive).unwrap();
    let target = target_with_current_data();
    let before = snapshot(target.path());
    let temp = tempfile::tempdir().unwrap();

    // Truncated file.
    let truncated = temp.path().join("truncated.ncbak");
    fs::write(&truncated, &valid[..valid.len() - 5]).unwrap();
    let error = inspect(&truncated).unwrap_err();
    assert!(
        error.contains("truncated") || error.contains("corrupted"),
        "{error}"
    );
    let error = restore(target.path(), &truncated, PASS).unwrap_err();
    assert!(
        error.contains("truncated") || error.contains("corrupted"),
        "{error}"
    );
    assert!(!target.path().join(".backup-pending").exists());
    assert_eq!(snapshot(target.path()), before);

    // Foreign file.
    let foreign = temp.path().join("foreign.ncbak");
    fs::write(&foreign, b"this is not a backup file at all").unwrap();
    let error = inspect(&foreign).unwrap_err();
    assert!(error.contains("not a Native Code backup"), "{error}");
    let error = restore(target.path(), &foreign, PASS).unwrap_err();
    assert!(error.contains("not a Native Code backup"), "{error}");
    assert_eq!(snapshot(target.path()), before);

    // Trailing bytes.
    let mut trailing = valid.clone();
    trailing.extend_from_slice(b"trailing");
    let trailing_path = temp.path().join("trailing.ncbak");
    fs::write(&trailing_path, &trailing).unwrap();
    let error = inspect(&trailing_path).unwrap_err();
    assert!(
        error.contains("corrupted") || error.contains("unexpected"),
        "{error}"
    );
    let error = restore(target.path(), &trailing_path, PASS).unwrap_err();
    assert!(error.contains("corrupted"), "{error}");
    assert_eq!(snapshot(target.path()), before);

    // One flipped ciphertext byte still has a valid header/length, so only
    // AES-GCM can catch it.
    let mut flipped = valid.clone();
    let last = flipped.len() - 1;
    flipped[last] ^= 0xff;
    let flipped_path = temp.path().join("flipped.ncbak");
    fs::write(&flipped_path, &flipped).unwrap();
    let inspected = inspect(&flipped_path).unwrap();
    assert_eq!(inspected.summary.threads, 0);
    let error = restore(target.path(), &flipped_path, PASS).unwrap_err();
    assert!(
        error.contains("Incorrect passphrase") || error.contains("corrupted"),
        "{error}"
    );
    assert!(!target.path().join(".backup-pending").exists());
    assert_eq!(snapshot(target.path()), before);

    // Tampered header (unsupported cipher) is rejected before decryption.
    let header_len = u32::from_le_bytes(valid[8..12].try_into().unwrap()) as usize;
    let header_text = String::from_utf8(valid[12..12 + header_len].to_vec()).unwrap();
    let tampered_header = header_text.replace("aes-256-gcm", "aes-256-gcx");
    assert_ne!(tampered_header, header_text);
    let mut tampered = valid[..12].to_vec();
    let new_header = tampered_header.as_bytes();
    let new_len = (new_header.len() as u32).to_le_bytes();
    tampered[8..12].copy_from_slice(&new_len);
    tampered.extend_from_slice(new_header);
    tampered.extend_from_slice(&valid[12 + header_len..]);
    let tampered_path = temp.path().join("tampered.ncbak");
    fs::write(&tampered_path, &tampered).unwrap();
    let error = inspect(&tampered_path).unwrap_err();
    assert!(error.contains("unsupported cipher"), "{error}");
    let error = restore(target.path(), &tampered_path, PASS).unwrap_err();
    assert!(error.contains("unsupported cipher"), "{error}");
    assert_eq!(snapshot(target.path()), before);
}

#[test]
fn future_versions_are_rejected_before_decryption() {
    let (_source, backup) = minimal_source();
    let valid = fs::read(&backup.archive).unwrap();
    let header_len = u32::from_le_bytes(valid[8..12].try_into().unwrap()) as usize;
    let mut header: serde_json::Value =
        serde_json::from_slice(&valid[12..12 + header_len]).unwrap();
    header["version"] = serde_json::json!(VERSION + 1);
    let header_bytes = serde_json::to_vec(&header).unwrap();
    let mut future = Vec::new();
    future.extend_from_slice(&MAGIC);
    future.extend_from_slice(&(header_bytes.len() as u32).to_le_bytes());
    future.extend_from_slice(&header_bytes);
    future.extend_from_slice(&valid[12 + header_len..]);
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("future.ncbak");
    fs::write(&path, &future).unwrap();

    let target = target_with_current_data();
    let before = snapshot(target.path());
    let error = inspect(&path).unwrap_err();
    assert!(
        error.contains("format version") && error.contains("Update Native Code"),
        "{error}"
    );
    let error = restore(target.path(), &path, PASS).unwrap_err();
    assert!(
        error.contains("format version") && error.contains("Update Native Code"),
        "{error}"
    );
    let error = stage_restore(target.path(), &path, PASS).unwrap_err();
    assert!(error.contains("Update Native Code"), "{error}");
    assert!(!target.path().join(".backup-pending").exists());
    assert_eq!(snapshot(target.path()), before);
}

#[test]
fn staging_applies_on_demand_and_can_be_discarded() {
    let (source, _store, backup) = built_source_backup();
    let target = target_with_current_data();
    let before = snapshot(target.path());

    let staged = stage_restore(target.path(), &backup.archive, PASS).unwrap();
    assert!(!staged.applied);
    assert!(staged.requires_restart);
    assert_eq!(staged.info.summary, backup.report.info.summary);
    // Live data is untouched while the restore waits for the restart.
    assert_eq!(snapshot(target.path()), before);
    assert!(target.path().join(".backup-pending/pending.json").is_file());
    let pending = pending_restore(target.path()).unwrap().unwrap();
    assert_eq!(pending.summary, backup.report.info.summary);

    // A failed retry (wrong passphrase) never discards the verified pending
    // restore left by the previous staging.
    let error = stage_restore(target.path(), &backup.archive, WRONG).unwrap_err();
    assert!(error.contains("Incorrect passphrase"), "{error}");
    assert_eq!(
        pending_restore(target.path()).unwrap().unwrap().summary,
        backup.report.info.summary
    );
    assert_eq!(snapshot(target.path()), before);

    assert!(discard_pending_restore(target.path()).unwrap());
    assert!(!discard_pending_restore(target.path()).unwrap());
    assert!(!target.path().join(".backup-pending").exists());
    assert!(pending_restore(target.path()).unwrap().is_none());
    assert_eq!(snapshot(target.path()), before);

    stage_restore(target.path(), &backup.archive, PASS).unwrap();
    let applied = apply_pending_restore(target.path()).unwrap().unwrap();
    assert!(applied.applied);
    assert!(!applied.requires_restart);
    assert_eq!(
        read_text(target.path(), "bots/bot-1/MEMORY.md"),
        read_text(source.path(), "bots/bot-1/MEMORY.md")
    );
    assert!(!target.path().join(".backup-pending").exists());
    assert!(pending_restore(target.path()).unwrap().is_none());
    assert!(apply_pending_restore(target.path()).unwrap().is_none());
}

#[test]
fn failed_swap_rolls_back_and_keeps_previous_data() {
    let (_source, _store, backup) = built_source_backup();
    let target = tempfile::tempdir().unwrap();
    // `connectors` as a regular file blocks creating `connectors/connectors.json`
    // late in the swap, after earlier targets were already moved in.
    write_file(target.path(), "connectors", b"not a directory");
    write_file(target.path(), "engines.json", b"{\"current\":true}");
    write_file(target.path(), "bots/current-bot/SOUL.md", b"# Current");
    write_file(target.path(), "native-code.db", b"current db bytes");
    let before = snapshot(target.path());

    stage_restore(target.path(), &backup.archive, PASS).unwrap();
    let error = apply_pending_restore(target.path()).unwrap_err();
    assert!(
        error.contains("previous data was restored") || error.contains("Cannot restore"),
        "{error}"
    );
    assert_eq!(snapshot(target.path()), before);
    assert!(!target.path().join(".backup-pending").exists());
    assert!(!target.path().join("bots/bot-1").exists());
    assert!(target.path().join("bots/current-bot/SOUL.md").is_file());
}

#[test]
fn interrupted_swap_is_recovered_from_the_journal() {
    let (_source, _store, backup) = built_source_backup();
    let target = tempfile::tempdir().unwrap();
    write_file(target.path(), "engines.json", b"{\"old\":true}");
    write_file(target.path(), "bots/old-bot/SOUL.md", b"# Old");
    let before = snapshot(target.path());
    stage_restore(target.path(), &backup.archive, PASS).unwrap();

    // Emulate a crash halfway through swapping: originals moved to rollback,
    // some staged files already moved in, journal present and pending marker
    // still there.
    let work = target.path().join(".backup-pending");
    let rollback = work.join("rollback");
    let staging = work.join("staged");
    fs::create_dir_all(&rollback).unwrap();
    for rel in ["engines.json", "bots"] {
        fs::rename(target.path().join(rel), rollback.join(rel)).unwrap();
        fs::rename(staging.join(rel), target.path().join(rel)).unwrap();
    }
    fs::rename(
        staging.join("native-code.db"),
        target.path().join("native-code.db"),
    )
    .unwrap();
    let journal = serde_json::json!({
        "format": "native-code-backup-restore-journal",
        "version": 1,
        "targets": [
            {"path": "engines.json", "had_original": true},
            {"path": "bots", "had_original": true},
            {"path": "native-code.db", "had_original": false}
        ]
    });
    fs::write(
        work.join("journal.json"),
        serde_json::to_vec(&journal).unwrap(),
    )
    .unwrap();

    let error = apply_pending_restore(target.path()).unwrap_err();
    assert!(error.contains("rolled back"), "{error}");
    assert_eq!(snapshot(target.path()), before);
    assert!(!target.path().join(".backup-pending").exists());
    assert!(!target.path().join("native-code.db").exists());
}

#[test]
fn malicious_manifest_paths_are_rejected_without_writing_outside() {
    use super::collect::Collected;
    use super::format::{self, BackupManifest, BackupSummary, ManifestFile};
    for unsafe_path in [
        "../escape.txt",
        "/absolute/escape.txt",
        "C:/Windows/escape.txt",
        "bots/bot/workspace/file.txt",
        "bots/../escape.txt",
        "vault/vault.ncv",
        "not-allowed/escape.txt",
    ] {
        assert!(
            super::validate_relative_path(unsafe_path).is_err(),
            "{unsafe_path} must be rejected"
        );
    }
    // Build a real encrypted backup whose manifest contains a file outside
    // the supported data set (an archive entry is still crafted and sealed).
    let workspace = tempfile::Builder::new()
        .prefix("ncbak-evil-")
        .tempdir()
        .unwrap();
    let payload = b"escape payload";
    let relative = "outside/escape.txt";
    write_file(workspace.path(), relative, payload);
    let manifest = BackupManifest {
        format: super::PAYLOAD_FORMAT.into(),
        version: VERSION,
        created_at_ms: 1_000,
        app_version: "test".into(),
        summary: BackupSummary {
            threads: 0,
            messages: 0,
            bots: 0,
            artifacts: 0,
            files: 1,
            source_bytes: payload.len() as u64,
        },
        files: vec![ManifestFile {
            path: relative.into(),
            size: payload.len() as u64,
            sha256: format::sha256_hex(payload),
        }],
    };
    let collected = Collected {
        workspace,
        manifest,
    };
    let destination = tempfile::tempdir().unwrap();
    let archive = destination.path().join("evil.ncbak");
    format::seal_collected(&collected, &archive, PASS).unwrap();
    let target = target_with_current_data();
    let before = snapshot(target.path());
    let error = restore(target.path(), &archive, PASS).unwrap_err();
    assert!(error.contains("outside the supported data set"), "{error}");
    assert!(!target.path().join("outside").exists());
    assert_eq!(snapshot(target.path()), before);
    assert!(!target.path().join(".backup-pending").exists());
}

#[test]
fn export_requires_a_real_folder_and_an_eight_character_passphrase() {
    let dir = tempfile::tempdir().unwrap();
    let destination = dir.path().join("empty.ncbak");
    let missing = dir.path().join("does-not-exist");
    let error = export(&missing, &destination, PASS).unwrap_err();
    assert!(error.contains("does not exist"), "{error}");
    let empty = tempfile::tempdir().unwrap();
    let error = export(empty.path(), &destination, PASS).unwrap_err();
    assert!(error.contains("Nothing to back up"), "{error}");
    write_file(empty.path(), "engines.json", b"{}");
    let error = export(empty.path(), &destination, "short").unwrap_err();
    assert!(error.contains("at least 8 characters"), "{error}");
    assert!(!destination.exists());
    // Exporting over an existing backup replaces it atomically.
    export(empty.path(), &destination, PASS).unwrap();
    write_file(empty.path(), "engines.json", b"{\"updated\":true}");
    let report = export(empty.path(), &destination, PASS).unwrap();
    assert_eq!(report.bytes, fs::metadata(&destination).unwrap().len());
    let info = inspect(&destination).unwrap();
    assert_eq!(info.file_bytes, report.bytes);
}

#[test]
fn summaries_are_plain_data_and_reports_round_trip_through_json() {
    let summary = BackupSummary {
        threads: 3,
        messages: 42,
        bots: 2,
        artifacts: 1,
        files: 9,
        source_bytes: 1024,
    };
    let info = BackupInfo {
        path: PathBuf::from("fixture.ncbak"),
        file_bytes: 512,
        version: VERSION,
        created_at_ms: 1_700_000_000_000,
        app_version: "0.7.0".into(),
        summary,
    };
    let export = ExportReport {
        info: info.clone(),
        bytes: 512,
    };
    let restore = RestoreReport {
        info,
        applied: false,
        requires_restart: true,
    };
    let json = serde_json::to_string(&export).unwrap();
    assert!(json.contains("\"threads\":3"));
    assert!(json.contains("\"bots\":2"));
    let decoded: ExportReport = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, export);
    let decoded: RestoreReport =
        serde_json::from_str(&serde_json::to_string(&restore).unwrap()).unwrap();
    assert_eq!(decoded, restore);
}

fn unlocked_vault() -> (tempfile::TempDir, VaultService) {
    let dir = tempfile::tempdir().unwrap();
    let vault = VaultService::start(dir.path().join("vault")).unwrap();
    let master = "vault-master-passphrase";
    vault.initialize(KeyMode::Passphrase, Some(master)).unwrap();
    // On Windows a passphrase vault is the legacy mode and Settings only
    // treats it as ready after the one-time migration to DPAPI.
    #[cfg(windows)]
    if vault.status().migration_required {
        vault.migrate_passphrase_to_dpapi(master).unwrap();
    }
    (dir, vault)
}

#[test]
fn export_with_vault_generates_stores_and_never_returns_the_passphrase() {
    let (source, _store) = source_fixture();
    let destination = tempfile::tempdir().unwrap();
    let archive = destination.path().join("vaulted.ncbak");
    let (_vault_dir, vault) = unlocked_vault();

    let report = export_with_vault(source.path(), &archive, &vault).unwrap();
    assert_eq!(report.path, archive.display().to_string());
    assert_eq!(report.bytes, fs::metadata(&archive).unwrap().len());
    assert!(
        report.vault_entry.starts_with("Native Code backup "),
        "entry name: {}",
        report.vault_entry
    );

    // The passphrase is stored in the Vault as a Password entry whose notes
    // point at the archive, and it is valid for the created backup.
    let entries = vault.list(None, Some(EntryKind::Password), None).unwrap();
    let entry = entries
        .into_iter()
        .find(|entry| entry.name == report.vault_entry)
        .expect("export passphrase entry should exist");
    assert!(entry.notes.contains(&archive.display().to_string()));
    assert_eq!(entry.tags, vec!["backup"]);
    let passphrase = vault.reveal(&entry.id).unwrap();
    assert!(passphrase.chars().count() >= 16);
    // The returned report, its JSON and the archive never contain it.
    let json = serde_json::to_string(&report).unwrap();
    assert!(!json.contains(passphrase.as_str()));
    let bytes = fs::read(&archive).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains(passphrase.as_str()));
    assert!(!String::from_utf8_lossy(&bytes).contains(entry.id.as_str()));

    // The generated passphrase really decrypts the archive: inspect works and
    // a restore with the stored value succeeds while a wrong one fails.
    let info = inspect(&archive).unwrap();
    assert_eq!(info.summary.bots, 1);
    assert_eq!(info.summary.threads, 1);
    let error = restore(destination.path(), &archive, "wrong-passphrase").unwrap_err();
    assert!(error.contains("Incorrect passphrase"), "{error}");
    let target = tempfile::tempdir().unwrap();
    let restored = restore(target.path(), &archive, passphrase.as_str());
    assert!(
        restored.is_ok(),
        "stored passphrase should decrypt the archive: {restored:?}"
    );

    // A second export in the same minute gets a distinct entry name so both
    // archives keep their own passphrase.
    let second = destination.path().join("vaulted-2.ncbak");
    let again = export_with_vault(source.path(), &second, &vault).unwrap();
    assert_ne!(again.vault_entry, report.vault_entry);
    assert!(
        again.vault_entry.starts_with("Native Code backup "),
        "entry name: {}",
        again.vault_entry
    );
    let first_value = vault.reveal(&entry.id).unwrap();
    let second_entry = vault
        .list(None, Some(EntryKind::Password), None)
        .unwrap()
        .into_iter()
        .find(|candidate| candidate.name == again.vault_entry)
        .unwrap();
    let second_value = vault.reveal(&second_entry.id).unwrap();
    assert_ne!(first_value.as_str(), second_value.as_str());
}

#[test]
fn export_with_vault_fails_closed_before_vault_is_ready() {
    let (source, _store) = source_fixture();
    let destination = tempfile::tempdir().unwrap();
    let archive = destination.path().join("not-ready.ncbak");

    // Fresh vault file that was never initialized/started: locked.
    let vault_dir = tempfile::tempdir().unwrap();
    let locked = VaultService::start(vault_dir.path().join("vault")).unwrap();
    let error = export_with_vault(source.path(), &archive, &locked).unwrap_err();
    assert_eq!(error, vault_not_ready_error());
    assert!(error.contains("Settings → Backup"), "{error}");
    assert!(error.contains("Settings → Vault"), "{error}");
    assert!(!archive.exists());
    assert!(locked.list(None, None, None).is_err());

    // An initialized vault that is locked (passphrase mode before unlock).
    let (initialized_dir, initialized) = unlocked_vault();
    initialized.lock();
    let error = export_with_vault(source.path(), &archive, &initialized).unwrap_err();
    assert_eq!(error, vault_not_ready_error());
    assert!(!archive.exists());
    drop(initialized_dir);

    // A source folder with nothing to back up fails after the entry is stored:
    // the Vault entry is rolled back and no archive is written.
    let (_ready_dir, ready) = unlocked_vault();
    ready
        .add_entry(EntryInput {
            name: "Existing".into(),
            kind: EntryKind::ApiKey,
            value: Some("fixture-value".into()),
            notes: String::new(),
            tags: Vec::new(),
            scope: Scope::Global,
        })
        .unwrap();
    let empty = tempfile::tempdir().unwrap();
    let error = export_with_vault(empty.path(), &archive, &ready).unwrap_err();
    assert!(error.contains("Nothing to back up"), "{error}");
    assert!(!archive.exists());
    let entries = ready.list(None, None, None).unwrap();
    assert!(
        entries.iter().all(|entry| entry.name == "Existing"),
        "failed export must remove its new Vault entry: {entries:?}"
    );

    // A passphrase never appears in validation errors for other bad paths.
    let error =
        export_with_vault(&destination.path().join("absent"), &archive, &ready).unwrap_err();
    assert!(!error.contains("vault-master-passphrase"), "{error}");
    assert!(!archive.exists());
}
