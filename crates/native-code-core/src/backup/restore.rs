//! Verified staging, journaled swap/rollback and pending-restore lifecycle.
use super::{
    format::{self, PendingManifest},
    validate_relative_path, BackupInfo, RestoreReport, MANAGED_TARGETS, PENDING_FORMAT,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

const WORK_DIR: &str = ".backup-pending";
const PENDING_FILE: &str = "pending.json";
const JOURNAL_FILE: &str = "journal.json";
const STAGED_DIR: &str = "staged";
const ROLLBACK_DIR: &str = "rollback";
const JOURNAL_FORMAT: &str = "native-code-backup-restore-journal";

#[derive(Clone, Debug, Serialize, Deserialize)]
struct JournalTarget {
    path: String,
    had_original: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Journal {
    format: String,
    version: u32,
    targets: Vec<JournalTarget>,
}

struct SwapFailure {
    message: String,
    /// The rollback itself failed; the journal and rollback folder are kept
    /// so the next launch can finish recovering the previous data.
    rollback_failed: bool,
}

fn work_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(WORK_DIR)
}

fn cleanup_work(work: &Path) {
    let _ = fs::remove_dir_all(work);
}

fn ensure_restore_root(data_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(data_dir).map_err(|error| {
        format!(
            "Cannot create the data folder {}: {error}",
            data_dir.display()
        )
    })?;
    if !data_dir.is_dir() {
        return Err(format!(
            "The data folder is not a directory: {}.",
            data_dir.display()
        ));
    }
    Ok(())
}

fn create_private_dir(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path)
        .map_err(|error| format!("Cannot create {}: {error}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn remove_path(path: &Path) -> Result<(), String> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("Cannot inspect {}: {error}", path.display())),
    };
    if metadata.is_dir() && !metadata.file_type().is_symlink() {
        fs::remove_dir_all(path)
            .map_err(|error| format!("Cannot remove {}: {error}", path.display()))
    } else {
        fs::remove_file(path).map_err(|error| format!("Cannot remove {}: {error}", path.display()))
    }
}

fn parse_pending(bytes: &[u8]) -> Result<PendingManifest, String> {
    let pending: PendingManifest = serde_json::from_slice(bytes).map_err(|error| {
        format!("The pending restore metadata is corrupted ({error}). Current data was kept.")
    })?;
    if pending.format != PENDING_FORMAT {
        return Err(
            "The pending restore metadata has an unexpected format. Current data was kept.".into(),
        );
    }
    if pending.version > 1 {
        return Err(format!(
            "The pending restore is version {} but this build supports up to version 1. Update Native Code.",
            pending.version
        ));
    }
    if pending.version != 1 {
        return Err(
            "The pending restore metadata has an invalid version. Current data was kept.".into(),
        );
    }
    Ok(pending)
}

/// Writes the verified staging into `data_dir/.backup-pending/`. Live data is
/// not touched until [`apply_pending`]. A new restore is fully verified in a
/// sibling temporary folder first, so a wrong passphrase or corrupt file never
/// discards an existing pending restore.
pub(crate) fn stage(
    data_dir: &Path,
    archive: &Path,
    passphrase: &str,
) -> Result<RestoreReport, String> {
    ensure_restore_root(data_dir)?;
    format::validate_passphrase(passphrase, false)?;
    let work = work_dir(data_dir);
    if work.exists() && work.join(JOURNAL_FILE).is_file() {
        // Resolve an interrupted swap before staging anything new; this
        // restores the previous data from rollback if needed.
        recover_if_journal(&work)?;
    }
    let temporary = data_dir.join(format!(
        ".backup-pending-new-{:016x}",
        rand::random::<u64>()
    ));
    if temporary.exists() {
        cleanup_work(&temporary);
    }
    create_private_dir(&temporary)?;
    let staging_root = temporary.join(STAGED_DIR);
    let staged = (|| -> Result<RestoreReport, String> {
        let (header, manifest) = format::open_and_extract(archive, passphrase, &staging_root)?;
        let file_bytes = fs::metadata(archive).map(|meta| meta.len()).unwrap_or(0);
        let info = BackupInfo::from_header(archive, file_bytes, &header);
        let pending = PendingManifest::new(info.clone(), &manifest);
        let bytes = serde_json::to_vec(&pending)
            .map_err(|error| format!("Cannot encode the pending restore: {error}"))?;
        format::write_atomic(&temporary.join(PENDING_FILE), &bytes)?;
        Ok(RestoreReport {
            info,
            applied: false,
            requires_restart: true,
        })
    })();
    let report = match staged {
        Ok(report) => report,
        Err(error) => {
            cleanup_work(&temporary);
            return Err(error);
        }
    };
    if work.exists() {
        if let Err(error) = fs::remove_dir_all(&work) {
            cleanup_work(&temporary);
            return Err(format!(
                "Cannot replace the previous pending restore in {}: {error}. Current data was kept.",
                work.display()
            ));
        }
    }
    if let Err(error) = fs::rename(&temporary, &work) {
        cleanup_work(&temporary);
        return Err(format!(
            "Cannot install the pending restore in {}: {error}. Current data was kept.",
            work.display()
        ));
    }
    Ok(report)
}

/// Immediate restore with the same journaled swap used by the pending flow.
pub(crate) fn restore_now(
    data_dir: &Path,
    archive: &Path,
    passphrase: &str,
) -> Result<RestoreReport, String> {
    stage(data_dir, archive, passphrase)?;
    let applied = apply_pending(data_dir)?;
    match applied {
        Some(mut report) => {
            report.applied = true;
            report.requires_restart = false;
            Ok(report)
        }
        None => Err("The staged restore disappeared before it could be applied.".into()),
    }
}

/// Rollback using the journal: restore the previous originals from `rollback`
/// (removing any newly moved-in files first) and delete newly created items
/// that had no previous version.
fn rollback_swap(
    data_dir: &Path,
    targets: &[JournalTarget],
    rollback: &Path,
) -> Result<(), String> {
    let mut first_error: Option<String> = None;
    let mut record = |error: String| {
        if first_error.is_none() {
            first_error = Some(error);
        }
    };
    for target in targets {
        let current = data_dir.join(&target.path);
        let saved = rollback.join(&target.path);
        if exists(&saved) {
            if exists(&current) {
                if let Err(error) = remove_path(&current) {
                    record(error);
                    continue;
                }
            }
            if let Some(parent) = current.parent() {
                if let Err(error) = fs::create_dir_all(parent) {
                    record(format!("Cannot restore {}: {error}", current.display()));
                    continue;
                }
            }
            if let Err(error) = fs::rename(&saved, &current) {
                record(format!("Cannot restore {}: {error}", current.display()));
            }
        } else if !target.had_original && exists(&current) {
            if let Err(error) = remove_path(&current) {
                record(error);
            }
        }
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

fn recover_if_journal(work: &Path) -> Result<bool, String> {
    let journal_path = work.join(JOURNAL_FILE);
    let bytes = match fs::read(&journal_path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(format!("Cannot read {}: {error}", journal_path.display())),
    };
    let journal: Journal = serde_json::from_slice(&bytes).map_err(|error| {
        format!(
            "The interrupted restore journal is unreadable ({error}); current data was not changed further."
        )
    })?;
    if journal.format != JOURNAL_FORMAT || journal.version != 1 {
        return Err("The interrupted restore journal uses an unsupported version.".into());
    }
    let data_dir = work
        .parent()
        .ok_or_else(|| "The restore work folder has no parent data folder.".to_owned())?;
    rollback_swap(data_dir, &journal.targets, &work.join(ROLLBACK_DIR))?;
    Ok(true)
}

fn write_journal(work: &Path, journal: &Journal) -> Result<(), String> {
    let bytes = serde_json::to_vec(journal)
        .map_err(|error| format!("Cannot encode the restore journal: {error}"))?;
    format::write_atomic(&work.join(JOURNAL_FILE), &bytes)
}

/// Moves current managed items aside and staged items in. On error it rolls
/// back; `rollback_failed` tells the caller to keep the work folder/journal.
fn swap(data_dir: &Path, staging: &Path, rollback: &Path, work: &Path) -> Result<(), SwapFailure> {
    let failure = |message: String, rollback_failed: bool| SwapFailure {
        message,
        rollback_failed,
    };
    if let Err(error) = fs::create_dir_all(rollback) {
        return Err(failure(
            format!(
                "Cannot create {}: {error}. Current data was kept.",
                rollback.display()
            ),
            false,
        ));
    }
    let mut targets = Vec::with_capacity(MANAGED_TARGETS.len());
    for path in MANAGED_TARGETS {
        let current = data_dir.join(path);
        targets.push(JournalTarget {
            path: (*path).into(),
            had_original: exists(&current),
        });
    }
    let journal = Journal {
        format: JOURNAL_FORMAT.into(),
        version: 1,
        targets: targets.clone(),
    };
    if let Err(error) = write_journal(work, &journal) {
        return Err(failure(error, false));
    }
    let moved = (|| -> Result<(), String> {
        for target in &targets {
            if !target.had_original {
                continue;
            }
            let current = data_dir.join(&target.path);
            let saved = rollback.join(&target.path);
            if let Some(parent) = saved.parent() {
                fs::create_dir_all(parent)
                    .map_err(|error| format!("Cannot create {}: {error}", parent.display()))?;
            }
            fs::rename(&current, &saved).map_err(|error| {
                format!(
                    "Cannot replace {}: {error}. Close Native Code if it is using this folder and try again.",
                    current.display()
                )
            })?;
        }
        for target in &targets {
            let staged = staging.join(&target.path);
            if !exists(&staged) {
                continue;
            }
            let current = data_dir.join(&target.path);
            if let Some(parent) = current.parent() {
                fs::create_dir_all(parent)
                    .map_err(|error| format!("Cannot create {}: {error}", parent.display()))?;
            }
            fs::rename(&staged, &current)
                .map_err(|error| format!("Cannot restore {}: {error}", current.display()))?;
        }
        Ok(())
    })();
    if let Err(error) = moved {
        return match rollback_swap(data_dir, &targets, rollback) {
            Ok(()) => Err(failure(
                format!("{error} The previous data was restored; nothing was left half-applied."),
                false,
            )),
            Err(rollback_error) => Err(failure(
                format!(
                    "{error} The rollback could not finish ({rollback_error}); the journal at {} will retry recovery on the next launch.",
                    work.join(JOURNAL_FILE).display()
                ),
                true,
            )),
        };
    }
    Ok(())
}

/// Applies the staged restore, if any. See [`super::apply_pending_restore`].
pub(crate) fn apply_pending(data_dir: &Path) -> Result<Option<RestoreReport>, String> {
    let work = work_dir(data_dir);
    if !work.exists() {
        return Ok(None);
    }
    let journal_path = work.join(JOURNAL_FILE);
    if journal_path.is_file() {
        match recover_if_journal(&work) {
            Ok(_) => {
                let _ = fs::remove_dir_all(&work);
                return Err(
                    "An interrupted backup restore was rolled back; the previous data is intact. Nothing else was changed."
                        .into(),
                );
            }
            Err(error) => {
                return Err(format!(
                    "An interrupted backup restore could not be recovered yet: {error}"
                ))
            }
        }
    }
    let pending_path = work.join(PENDING_FILE);
    if !pending_path.is_file() {
        let _ = fs::remove_dir_all(&work);
        return Ok(None);
    }
    let bytes = match fs::read(&pending_path) {
        Ok(bytes) => bytes,
        Err(error) => {
            cleanup_work(&work);
            return Err(format!(
                "Cannot read the pending restore metadata: {error}. Current data was kept."
            ));
        }
    };
    let pending = match parse_pending(&bytes) {
        Ok(pending) => pending,
        Err(error) => {
            cleanup_work(&work);
            return Err(error);
        }
    };
    let manifest = pending.backup_manifest();
    let staging_root = work.join(STAGED_DIR);
    let verified = (|| -> Result<(), String> {
        for file in &manifest.files {
            validate_relative_path(&file.path)?;
        }
        format::verify_staging(&staging_root, &manifest)
    })();
    if let Err(error) = verified {
        cleanup_work(&work);
        return Err(error);
    }
    let rollback = work.join(ROLLBACK_DIR);
    if let Err(failure) = swap(data_dir, &staging_root, &rollback, &work) {
        if !failure.rollback_failed {
            cleanup_work(&work);
        }
        return Err(failure.message);
    }
    // Commit: removing the marker first makes a crash after this point leave
    // only a disposable work folder, never a second restore attempt.
    let _ = fs::remove_file(&pending_path);
    let _ = fs::remove_file(&journal_path);
    let _ = fs::remove_dir_all(&work);
    // Backups created before the terminology rename carry `monos/`; move it
    // into `bots/` now. A failure here is retried by `bot::root` on open, so
    // it must not turn an applied restore into an error.
    let _ = crate::bot::migrate_data_dir(data_dir);
    Ok(Some(RestoreReport {
        info: pending.info,
        applied: true,
        requires_restart: false,
    }))
}

pub(crate) fn pending_info(data_dir: &Path) -> Result<Option<BackupInfo>, String> {
    let path = work_dir(data_dir).join(PENDING_FILE);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Cannot read {}: {error}", path.display())),
    };
    let pending = parse_pending(&bytes)?;
    Ok(Some(pending.info))
}

pub(crate) fn discard_pending(data_dir: &Path) -> Result<bool, String> {
    let work = work_dir(data_dir);
    if !work.exists() {
        return Ok(false);
    }
    if work.join(JOURNAL_FILE).is_file() {
        recover_if_journal(&work)?;
    }
    fs::remove_dir_all(&work).map_err(|error| {
        format!(
            "Cannot discard the pending restore in {}: {error}",
            work.display()
        )
    })?;
    Ok(true)
}
