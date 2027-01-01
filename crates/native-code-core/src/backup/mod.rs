//! Single-file encrypted backups (`.ncbak`) of threads, Bots, memory,
//! artifacts and settings.
//!
//! The file is a binary container: an 8-byte magic, a little-endian header
//! length, a clear JSON header (format, version, KDF salt/iterations, nonce,
//! sizes, checksums and a summary for previews) and the AES-256-GCM ciphertext
//! of a zstd-compressed tar archive. The whole prefix (magic + length + header)
//! is passed as AAD, so changing any header field breaks the GCM tag. The
//! archive itself holds a `manifest.json` (per-file SHA-256 and size) and the
//! data files; nothing sensitive is ever written in clear text.
//!
//! Cryptography is reused from the vault (`crate::vault::crypto`):
//! PBKDF2-HMAC-SHA256 (600 000 rounds, fresh 16-byte salt), AES-256-GCM with a
//! fresh 96-bit nonce, and zeroized key material. Vault secrets and provider
//! credentials live in excluded directories and never enter the archive.
//!
//! Threads/messages, settings, Bots roster, artifacts and To-dos come from
//! consistent SQLite snapshots (`VACUUM INTO`) of `native-code.db` and
//! `native-code.db.gpui.sqlite3`. Bots' `bots/<id>/` files (soul, memory,
//! diary, habits, heartbeat, memory topics/revisions) and `skills-library/`
//! are packed directly, along with the listed preference files. Excluded:
//! `vault/`, `provider-accounts/`, `sandbox/`, `mobile-access.json`,
//! `external-access.json`, `bots/<id>/workspace/`, `checkpoints/`, `browser/`,
//! `computer/`, `runtimes/`, `control/`, `email/` and caches.
//!
//! Restores verify the version, decrypt, unpack into a staging directory and
//! check every file's size and SHA-256 before touching live data. The swap
//! moves the current managed items to a rollback directory, moves the staged
//! items in, and rolls back on any error; a journal recovers an interrupted
//! swap on the next launch. Because the running app holds its SQLite files
//! open (Windows cannot replace them), Settings queues the verified restore
//! in `<data>/.backup-pending/` and the next startup applies it atomically
//! before opening the store. [`restore`] applies the same safe swap
//! immediately for offline tools and tests.
use crate::vault::{EntryInput, EntryKind, Scope, VaultService};
use base64::Engine as _;
use rand::{rngs::OsRng, TryRngCore};
use std::path::Path;
use zeroize::Zeroizing;

mod collect;
mod format;
mod restore;
#[cfg(test)]
mod tests;

pub use format::{
    BackupInfo, BackupSummary, EXTENSION, FORMAT, MAGIC, MAX_BACKUP_BYTES, MAX_FILE_BYTES,
    MAX_MEMBERS, MAX_TOTAL_BYTES, VERSION,
};

pub(crate) const PAYLOAD_FORMAT: &str = "native-code-backup-payload";
pub(crate) const PENDING_FORMAT: &str = "native-code-backup-pending";

/// Files (exact relative paths) that a backup may contain at its root.
pub(crate) const ALLOWED_FILES: &[&str] = &[
    "native-code.db",
    "native-code.db.gpui.sqlite3",
    "native-code.db.gpui.json",
    "engines.json",
    "mcp-servers.json",
    "images.json",
    "web.json",
    "remote-machines.json",
    "connectors/connectors.json",
    "webhooks/webhooks.db",
];

/// Directories whose regular files may be packed (recursively). `monos` is
/// the pre-rename name, accepted so older `.ncbak` files still restore.
pub(crate) const ALLOWED_DIRS: &[&str] = &[
    "bots",
    "monos",
    "skills-library",
    "backgrounds",
    "project-images",
    "generated",
];

/// Top-level items a restore replaces (plus SQLite sidecars that must never
/// survive a database swap). Anything not listed here is left untouched.
pub(crate) const MANAGED_TARGETS: &[&str] = &[
    "native-code.db",
    "native-code.db-wal",
    "native-code.db-shm",
    "native-code.db.gpui.sqlite3",
    "native-code.db.gpui.sqlite3-wal",
    "native-code.db.gpui.sqlite3-shm",
    "native-code.db.gpui.json",
    "bots",
    "monos",
    "skills-library",
    "backgrounds",
    "project-images",
    "generated",
    "engines.json",
    "mcp-servers.json",
    "images.json",
    "web.json",
    "remote-machines.json",
    "connectors/connectors.json",
    "webhooks/webhooks.db",
    "webhooks/webhooks.db-wal",
    "webhooks/webhooks.db-shm",
];

/// Rejects absolute paths, drive prefixes, backslashes, empty/`.`/`..`
/// components and anything outside the explicit backup allowlist. Bots'
/// `workspace/` directories are excluded on purpose.
pub(crate) fn validate_relative_path(path: &str) -> Result<(), String> {
    if path.is_empty() || path.len() > 512 {
        return Err("Backup contains an invalid file path.".into());
    }
    if path.starts_with('/') || path.contains('\\') || path.contains('\0') || path.contains(':') {
        return Err(format!(
            "Backup contains an unsafe file path ({path:?}); it was rejected."
        ));
    }
    let parts: Vec<&str> = path.split('/').collect();
    if parts
        .iter()
        .any(|part| part.is_empty() || *part == "." || *part == "..")
    {
        return Err(format!(
            "Backup contains an unsafe file path ({path:?}); it was rejected."
        ));
    }
    if !is_allowed_path(path) {
        return Err(format!(
            "Backup contains a file outside the supported data set ({path}); it was rejected."
        ));
    }
    Ok(())
}

pub(crate) fn is_allowed_path(path: &str) -> bool {
    if ALLOWED_FILES.contains(&path) {
        return true;
    }
    let parts: Vec<&str> = path.split('/').collect();
    let Some(&root) = parts.first() else {
        return false;
    };
    if !ALLOWED_DIRS.contains(&root) || parts.len() < 2 {
        return false;
    }
    // Bot workspaces are arbitrary project trees, not Bot state.
    if parts.len() >= 3 && matches!(parts[0], "bots" | "monos") && parts[2] == "workspace" {
        return false;
    }
    true
}

/// Result of creating a backup file.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportReport {
    pub info: BackupInfo,
    /// Size of the `.ncbak` file on disk, in bytes.
    pub bytes: u64,
}

/// Result of creating a backup whose passphrase was generated by the app and
/// stored in the Vault. The passphrase itself is never part of this value.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultExportReport {
    /// Archive path on disk.
    pub path: String,
    /// Size of the `.ncbak` file on disk, in bytes.
    pub bytes: u64,
    /// Name of the Vault entry that holds the archive passphrase.
    pub vault_entry: String,
}

/// Actionable error used whenever the Vault cannot hold the generated
/// passphrase. Nothing has been exported when this is returned.
pub const VAULT_UNAVAILABLE_MESSAGE: &str = "The Vault is not ready, so the backup passphrase cannot be saved. Unlock the Vault in Settings → Vault or create the backup in Settings → Backup. Nothing was exported.";

/// The error app surfaces use when the Vault service is unavailable or locked.
pub fn vault_not_ready_error() -> String {
    VAULT_UNAVAILABLE_MESSAGE.to_owned()
}

/// Result of a restore. `applied` is false when the verified restore is
/// staged and will be swapped in on the next launch (`requires_restart`).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreReport {
    pub info: BackupInfo,
    pub applied: bool,
    pub requires_restart: bool,
}

/// Writes an encrypted `.ncbak` backup of `data_dir` to `destination`.
///
/// The passphrase must be at least 8 characters and cannot be recovered.
/// The destination is written atomically through a temporary file in the same
/// folder; an existing file at `destination` is replaced only after the new
/// backup is complete.
pub fn export(
    data_dir: &Path,
    destination: &Path,
    passphrase: &str,
) -> Result<ExportReport, String> {
    format::validate_passphrase(passphrase, true)?;
    format::ensure_data_dir(data_dir)?;
    let collected = collect::collect(data_dir)?;
    format::seal_collected(&collected, destination, passphrase)
}

/// Generates a fresh 256-bit passphrase from the operating system CSPRNG.
fn generate_passphrase() -> Result<Zeroizing<String>, String> {
    let mut bytes = [0u8; 32];
    OsRng
        .try_fill_bytes(&mut bytes)
        .map_err(|error| format!("Cannot generate a backup passphrase: {error}"))?;
    let passphrase = Zeroizing::new(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes));
    format::validate_passphrase(passphrase.as_str(), true)?;
    Ok(passphrase)
}

fn ensure_vault_ready(vault: &VaultService) -> Result<(), String> {
    let status = vault.status();
    if status.initialized && !status.locked && !status.migration_required {
        return Ok(());
    }
    Err(vault_not_ready_error())
}

/// Creates an encrypted `.ncbak` backup using a passphrase generated by the
/// app from the OS CSPRNG. The passphrase is stored in the unlocked Vault as a
/// Password entry named `Native Code backup <yyyy-mm-dd HH:MM>` whose notes
/// carry the archive path, and it is never returned, logged or written in
/// clear text. The caller only receives the archive path, its size and the
/// Vault entry name.
///
/// Fails closed when the Vault is not ready (not initialized, locked, or
/// waiting for its legacy migration) before creating any file or entry. If
/// the export fails after the entry is stored, the entry is removed again.
pub fn export_with_vault(
    data_dir: &Path,
    destination: &Path,
    vault: &VaultService,
) -> Result<VaultExportReport, String> {
    ensure_vault_ready(vault)?;
    let passphrase = generate_passphrase()?;
    let existing =
        vault
            .list(None, None, None)
            .map_err(|error| match ensure_vault_ready(vault) {
                Err(ready) => ready,
                Ok(()) => error,
            })?;
    let base = format!(
        "Native Code backup {}",
        chrono::Local::now().format("%Y-%m-%d %H:%M")
    );
    let mut name = base.clone();
    let mut suffix = 2;
    while existing.iter().any(|entry| entry.name == name) {
        name = format!("{base} ({suffix})");
        suffix += 1;
    }
    let notes = format!(
        "Passphrase for encrypted backup archive {}. Restore it in Settings → Backup or with backup.restore.",
        destination.display()
    );
    let entry = vault
        .add_entry(EntryInput {
            name: name.clone(),
            kind: EntryKind::Password,
            value: Some(passphrase.as_str().to_owned()),
            notes,
            tags: vec!["backup".into()],
            scope: Scope::Global,
        })
        .map_err(|error| match ensure_vault_ready(vault) {
            Err(ready) => ready,
            Ok(()) => error,
        })?;
    let report = match export(data_dir, destination, passphrase.as_str()) {
        Ok(report) => report,
        Err(error) => {
            return Err(match vault.delete_entry(&entry.id) {
                Ok(()) => error,
                Err(cleanup) => format!(
                    "{error} The Vault entry {:?} could not be removed: {cleanup}",
                    entry.name
                ),
            });
        }
    };
    Ok(VaultExportReport {
        path: report.info.path.to_string_lossy().into_owned(),
        bytes: report.bytes,
        vault_entry: entry.name,
    })
}

/// Reads and validates the clear header of a `.ncbak` file and returns its
/// preview summary (creation date, threads, messages, Bots, artifacts, size).
///
/// This does not need the passphrase and therefore cannot authenticate the
/// summary; [`restore`] and [`stage_restore`] verify the header against the
/// authenticated manifest before changing anything.
pub fn inspect(path: &Path) -> Result<BackupInfo, String> {
    format::inspect(path)
}

/// Restores a backup into `data_dir` immediately (offline/CLI/tests), using a
/// staged, journaled swap with rollback. On failure the previous data is kept
/// intact and the error explains the cause. Returns an error if the target
/// files are locked (for example by a running app); the running app uses
/// [`stage_restore`] plus [`apply_pending_restore`] on the next launch.
pub fn restore(data_dir: &Path, archive: &Path, passphrase: &str) -> Result<RestoreReport, String> {
    restore::restore_now(data_dir, archive, passphrase)
}

/// Verifies the passphrase, decrypts, extracts and validates `archive`, then
/// stages it under `data_dir/.backup-pending/` without touching live data.
/// Call [`apply_pending_restore`] (the desktop does this on startup) to swap
/// it in. Any previous pending restore is discarded.
pub fn stage_restore(
    data_dir: &Path,
    archive: &Path,
    passphrase: &str,
) -> Result<RestoreReport, String> {
    restore::stage(data_dir, archive, passphrase)
}

/// Applies a pending staged restore. Returns `Ok(None)` when nothing is
/// pending. On success the previous managed data is replaced atomically and
/// the pending work directory is removed. An interrupted swap found in the
/// journal is rolled back and reported as an error, never left half-applied.
pub fn apply_pending_restore(data_dir: &Path) -> Result<Option<RestoreReport>, String> {
    restore::apply_pending(data_dir)
}

/// Summarises the pending restore without applying it, if one exists.
pub fn pending_restore(data_dir: &Path) -> Result<Option<BackupInfo>, String> {
    restore::pending_info(data_dir)
}

/// Discards a pending restore (its staging directory is deleted). Returns
/// whether anything was pending. Live data is never modified.
pub fn discard_pending_restore(data_dir: &Path) -> Result<bool, String> {
    restore::discard_pending(data_dir)
}
