//! Atomic, permission-restricted persistence for the vault envelope.
//!
//! Writes go to a temporary file in the same directory, are synced, and then
//! renamed over the target, so a crash mid-write never leaves a torn vault.
//! On Unix the file is created `0600`; on Windows it inherits the user
//! profile's ACLs (the same posture as the rest of the app's data directory).
use super::types::Envelope;
use std::path::{Path, PathBuf};

pub const MAX_VAULT_BYTES: u64 = 16 * 1024 * 1024;

pub fn vault_path(root: &Path) -> PathBuf {
    root.join(super::types::FILE_NAME)
}

/// Encrypted copy kept before a legacy passphrase vault is migrated to DPAPI.
/// It contains the original AES-256-GCM envelope only, never plaintext.
pub fn backup_path(root: &Path) -> PathBuf {
    root.join("vault.ncv.passphrase.bak")
}

/// Atomically writes the original encrypted envelope as a migration backup.
pub fn save_backup(root: &Path) -> Result<(), String> {
    let path = backup_path(root);
    let bytes = std::fs::read(vault_path(root)).map_err(|error| {
        format!(
            "Cannot read {} for backup: {error}",
            vault_path(root).display()
        )
    })?;
    let temporary = path.with_extension("bak.tmp");
    {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&temporary)
            .map_err(|error| format!("Cannot write {}: {error}", temporary.display()))?;
        use std::io::Write;
        file.write_all(&bytes)
            .map_err(|error| format!("Cannot write {}: {error}", temporary.display()))?;
        file.sync_all()
            .map_err(|error| format!("Cannot sync {}: {error}", temporary.display()))?;
    }
    std::fs::rename(&temporary, &path)
        .map_err(|error| format!("Cannot replace {}: {error}", path.display()))?;
    Ok(())
}

/// Reads and parses the envelope. A missing file means "no vault yet"; any
/// other problem is reported without touching the file.
pub fn load(root: &Path) -> Result<Option<Envelope>, String> {
    let path = vault_path(root);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!(
                "Cannot read {}: {error}. Check the file permissions.",
                path.display()
            ))
        }
    };
    if bytes.len() as u64 > MAX_VAULT_BYTES {
        return Err(format!(
            "{} is larger than {} MiB; refusing to load it. Restore a valid backup.",
            path.display(),
            MAX_VAULT_BYTES / (1024 * 1024)
        ));
    }
    let envelope: Envelope = serde_json::from_slice(&bytes).map_err(|error| {
        format!(
            "{} is not a valid vault file: {error}. It was left untouched; restore it from a backup or an encrypted export.",
            path.display()
        )
    })?;
    envelope.check_supported()?;
    Ok(Some(envelope))
}

/// Atomically replaces the vault file with `envelope`.
pub fn save(root: &Path, envelope: &Envelope) -> Result<(), String> {
    std::fs::create_dir_all(root)
        .map_err(|error| format!("Cannot create {}: {error}", root.display()))?;
    let path = vault_path(root);
    let text = serde_json::to_vec_pretty(envelope).map_err(|error| error.to_string())?;
    let temporary = path.with_extension("ncv.tmp");
    {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&temporary)
            .map_err(|error| format!("Cannot write {}: {error}", temporary.display()))?;
        use std::io::Write;
        file.write_all(&text)
            .map_err(|error| format!("Cannot write {}: {error}", temporary.display()))?;
        file.sync_all()
            .map_err(|error| format!("Cannot sync {}: {error}", temporary.display()))?;
    }
    // Restrict permissions on the final file too (the rename preserves the
    // temporary file's mode on Unix; on Windows the profile ACLs apply).
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&temporary, &path)
        .map_err(|error| format!("Cannot replace {}: {error}", path.display()))?;
    Ok(())
}

/// Reads an encrypted export file from an arbitrary path.
pub fn load_export(path: &Path) -> Result<Envelope, String> {
    let bytes =
        std::fs::read(path).map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
    if bytes.len() as u64 > MAX_VAULT_BYTES {
        return Err(format!(
            "{} is larger than {} MiB; refusing to load it.",
            path.display(),
            MAX_VAULT_BYTES / (1024 * 1024)
        ));
    }
    let envelope: Envelope = serde_json::from_slice(&bytes)
        .map_err(|error| format!("{} is not a valid vault export: {error}", path.display()))?;
    Ok(envelope)
}

/// Writes an encrypted export file atomically at an arbitrary path.
pub fn save_export(path: &Path, envelope: &Envelope) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("Cannot create {}: {error}", parent.display()))?;
    }
    let text = serde_json::to_vec_pretty(envelope).map_err(|error| error.to_string())?;
    let temporary = path.with_extension("ncv.tmp");
    {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&temporary)
            .map_err(|error| format!("Cannot write {}: {error}", temporary.display()))?;
        use std::io::Write;
        file.write_all(&text)
            .map_err(|error| format!("Cannot write {}: {error}", temporary.display()))?;
        file.sync_all()
            .map_err(|error| format!("Cannot sync {}: {error}", temporary.display()))?;
    }
    std::fs::rename(&temporary, path)
        .map_err(|error| format!("Cannot replace {}: {error}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::crypto::MasterKey;
    use crate::vault::types::{self, KeyMode, Payload};

    fn envelope() -> Envelope {
        let master = MasterKey::generate();
        let header =
            types::new_header(KeyMode::Passphrase, &master, Some("master pass 123")).unwrap();
        types::seal_payload(&header, &master, &Payload::new(1_000)).unwrap()
    }

    #[test]
    fn missing_file_is_none_and_round_trip_works() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load(dir.path()).unwrap().is_none());
        let envelope = envelope();
        save(dir.path(), &envelope).unwrap();
        let loaded = load(dir.path()).unwrap().unwrap();
        assert_eq!(loaded.header.format, types::FORMAT);
        // No temporary file is left behind.
        assert!(!dir.path().join("vault.ncv.tmp").exists());
    }

    #[test]
    fn corrupt_files_are_reported_and_left_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = vault_path(dir.path());
        std::fs::write(&path, "{not json").unwrap();
        let error = load(dir.path()).unwrap_err();
        assert!(error.contains("left untouched"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{not json");
    }

    #[cfg(unix)]
    #[test]
    fn the_vault_file_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        save(dir.path(), &envelope()).unwrap();
        let mode = std::fs::metadata(vault_path(dir.path()))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
}
