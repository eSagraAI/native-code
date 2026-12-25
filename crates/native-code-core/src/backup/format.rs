//! `.ncbak` container format: header parsing, AES-256-GCM sealing/opening,
//! zstd+tar packing/unpacking and manifest validation.
use super::{collect::Collected, validate_relative_path, PAYLOAD_FORMAT};
use crate::vault::crypto::{self, KDF_ROUNDS, NONCE_BYTES, SALT_BYTES};
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

pub const MAGIC: [u8; 8] = *b"NCBAK\r\n\x1a";
pub const FORMAT: &str = "native-code-backup";
pub const VERSION: u32 = 1;
pub const EXTENSION: &str = "ncbak";

/// Upper bounds for a single backup (compressed/encrypted file and staged
/// plaintext), a single member and the number of members.
pub const MAX_BACKUP_BYTES: u64 = 512 * 1024 * 1024;
pub const MAX_TOTAL_BYTES: u64 = 512 * 1024 * 1024;
pub const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_MEMBERS: usize = 20_000;

const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_MANIFEST_BYTES: u64 = 4 * 1024 * 1024;
const MAX_DECOMPRESSED_BYTES: u64 = MAX_TOTAL_BYTES + 64 * 1024 * 1024;
const GCM_TAG_BYTES: u64 = 16;
const CIPHER: &str = "aes-256-gcm";
const KDF_ALGORITHM: &str = "pbkdf2-hmac-sha256";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupSummary {
    /// Conversations (sessions) stored in `native-code.db`.
    pub threads: u64,
    /// Message blocks across those conversations.
    pub messages: u64,
    /// Bots in the roster (`mono-roster`).
    pub bots: u64,
    /// Native artifacts stored in the sidecar database.
    pub artifacts: u64,
    /// Files packed in the archive, including SQLite snapshots.
    pub files: u64,
    /// Sum of the uncompressed sizes of those files.
    pub source_bytes: u64,
}

/// Public preview of a backup file: clear header metadata plus the size of
/// the encrypted file on disk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupInfo {
    #[serde(default)]
    pub path: PathBuf,
    pub file_bytes: u64,
    pub version: u32,
    pub created_at_ms: i64,
    pub app_version: String,
    pub summary: BackupSummary,
}

impl BackupInfo {
    pub(crate) fn from_header(path: &Path, file_bytes: u64, header: &BackupHeader) -> Self {
        Self {
            path: path.to_path_buf(),
            file_bytes,
            version: header.version,
            created_at_ms: header.created_at_ms,
            app_version: header.app_version.clone(),
            summary: header.summary.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct KdfHeader {
    algorithm: String,
    salt: String,
    iterations: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct BackupHeader {
    format: String,
    version: u32,
    cipher: String,
    kdf: KdfHeader,
    nonce: String,
    created_at_ms: i64,
    app_version: String,
    summary: BackupSummary,
    archive_size: u64,
    archive_sha256: String,
    ciphertext_size: u64,
}

#[derive(Deserialize)]
struct FormatProbe {
    format: String,
    version: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct ManifestFile {
    pub(crate) path: String,
    pub(crate) size: u64,
    pub(crate) sha256: String,
}

/// The authenticated payload manifest inside the encrypted tar archive.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct BackupManifest {
    pub(crate) format: String,
    pub(crate) version: u32,
    pub(crate) created_at_ms: i64,
    pub(crate) app_version: String,
    pub(crate) summary: BackupSummary,
    pub(crate) files: Vec<ManifestFile>,
}

pub(crate) fn validate_passphrase(passphrase: &str, creating: bool) -> Result<(), String> {
    if creating && passphrase.len() < 8 {
        return Err("Use a backup passphrase of at least 8 characters.".into());
    }
    if passphrase.is_empty() {
        return Err("Enter the backup passphrase.".into());
    }
    Ok(())
}

pub(crate) fn ensure_data_dir(data_dir: &Path) -> Result<(), String> {
    if !data_dir.is_dir() {
        return Err(format!(
            "The data folder does not exist: {}. Nothing was changed.",
            data_dir.display()
        ));
    }
    Ok(())
}

pub(crate) fn hex_digest(digest: &[u8]) -> String {
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    hex_digest(&Sha256::digest(bytes))
}

pub(crate) fn sha256_file(path: &Path) -> Result<(u64, String), String> {
    let mut file =
        fs::File::open(path).map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut size = 0u64;
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        size += read as u64;
    }
    let digest = hasher.finalize();
    Ok((size, hex_digest(&digest)))
}

/// Writes `bytes` to a unique temporary file beside `path`, syncs it and
/// renames it over `path`. On failure the target is left untouched and the
/// temporary file is removed.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)
        .map_err(|error| format!("Cannot create the folder {}: {error}", parent.display()))?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("Invalid destination path: {}", path.display()))?;
    let temporary = parent.join(format!(".{name}.tmp-{:016x}", rand::random::<u64>()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = (|| -> Result<(), String> {
        let mut file = options
            .open(&temporary)
            .map_err(|error| format!("Cannot write {}: {error}", temporary.display()))?;
        file.write_all(bytes)
            .map_err(|error| format!("Cannot write {}: {error}", temporary.display()))?;
        file.sync_all()
            .map_err(|error| format!("Cannot sync {}: {error}", temporary.display()))?;
        drop(file);
        fs::rename(&temporary, path).map_err(|error| {
            format!(
                "Cannot replace {}: {error}. The existing file was left untouched.",
                path.display()
            )
        })
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

/// Packs `manifest.json` and the staged files into a zstd-compressed tar.
fn pack_archive(manifest: &BackupManifest, staging: &Path) -> Result<Vec<u8>, String> {
    let manifest_bytes =
        serde_json::to_vec(manifest).map_err(|error| format!("Cannot encode manifest: {error}"))?;
    let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), 3)
        .map_err(|error| format!("Cannot start compression: {error}"))?;
    {
        let mut builder = tar::Builder::new(&mut encoder);
        append_bytes(&mut builder, "manifest.json", &manifest_bytes)?;
        for file in &manifest.files {
            let staged = staging.join(&file.path);
            builder
                .append_path_with_name(&staged, Path::new(&file.path))
                .map_err(|error| format!("Cannot pack {}: {error}", file.path))?;
        }
        builder
            .finish()
            .map_err(|error| format!("Cannot finish the backup archive: {error}"))?;
    }
    encoder
        .finish()
        .map_err(|error| format!("Cannot finish compression: {error}"))
}

fn append_bytes<W: Write>(
    builder: &mut tar::Builder<W>,
    name: &str,
    bytes: &[u8],
) -> Result<(), String> {
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::Regular);
    header.set_size(bytes.len() as u64);
    header.set_mode(0o644);
    header.set_mtime(0);
    header.set_cksum();
    builder
        .append_data(&mut header, Path::new(name), bytes)
        .map_err(|error| format!("Cannot pack {name}: {error}"))?;
    Ok(())
}

/// Encrypts a collected staging tree and writes the `.ncbak` file atomically.
pub(crate) fn seal_collected(
    collected: &Collected,
    destination: &Path,
    passphrase: &str,
) -> Result<super::ExportReport, String> {
    let manifest = &collected.manifest;
    let compressed = pack_archive(manifest, collected.workspace.path())?;
    let compressed = Zeroizing::new(compressed);
    if compressed.len() as u64 > MAX_BACKUP_BYTES.saturating_sub(GCM_TAG_BYTES) {
        return Err(format!(
            "The compressed backup is larger than the {} MiB limit.",
            MAX_BACKUP_BYTES / (1024 * 1024)
        ));
    }
    let archive_sha256 = sha256_hex(&compressed);
    let salt = crypto::random_salt();
    let nonce = crypto::random_nonce();
    let iterations = KDF_ROUNDS;
    let ciphertext_size = compressed.len() as u64 + GCM_TAG_BYTES;
    let header = BackupHeader {
        format: FORMAT.into(),
        version: VERSION,
        cipher: CIPHER.into(),
        kdf: KdfHeader {
            algorithm: KDF_ALGORITHM.into(),
            salt: base64::engine::general_purpose::STANDARD.encode(salt),
            iterations,
        },
        nonce: base64::engine::general_purpose::STANDARD.encode(nonce),
        created_at_ms: manifest.created_at_ms,
        app_version: manifest.app_version.clone(),
        summary: manifest.summary.clone(),
        archive_size: compressed.len() as u64,
        archive_sha256,
        ciphertext_size,
    };
    let header_json =
        serde_json::to_vec(&header).map_err(|error| format!("Cannot encode header: {error}"))?;
    if header_json.len() > MAX_HEADER_BYTES {
        return Err("The backup header is too large.".into());
    }
    let header_len = u32::try_from(header_json.len())
        .map_err(|_| "The backup header is too large.".to_owned())?;
    let mut prefix = Vec::with_capacity(12 + header_json.len());
    prefix.extend_from_slice(&MAGIC);
    prefix.extend_from_slice(&header_len.to_le_bytes());
    prefix.extend_from_slice(&header_json);
    let key = crypto::derive_kek(passphrase, &salt, iterations);
    let sealed = crypto::seal(key.expose(), &nonce, &compressed, &prefix)?;
    if sealed.len() as u64 != ciphertext_size {
        return Err("Encryption produced an unexpected payload size.".into());
    }
    let total = prefix.len() as u64 + sealed.len() as u64;
    if total > MAX_BACKUP_BYTES {
        return Err(format!(
            "The backup would be {:.1} MiB, larger than the {} MiB limit.",
            total as f64 / (1024. * 1024.),
            MAX_BACKUP_BYTES / (1024 * 1024)
        ));
    }
    let mut file_bytes = Vec::with_capacity(total as usize);
    file_bytes.extend_from_slice(&prefix);
    file_bytes.extend_from_slice(&sealed);
    write_atomic(destination, &file_bytes)?;
    let bytes = file_bytes.len() as u64;
    let info = BackupInfo::from_header(destination, bytes, &header);
    Ok(super::ExportReport { info, bytes })
}

struct Parsed<'a> {
    header: BackupHeader,
    prefix: &'a [u8],
    ciphertext: &'a [u8],
}

fn decode_salt(encoded: &str) -> Result<[u8; SALT_BYTES], String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|_| "The backup header has an invalid KDF salt.".to_owned())?;
    bytes
        .as_slice()
        .try_into()
        .map_err(|_| "The backup header has an invalid KDF salt length.".to_owned())
}

fn decode_nonce(encoded: &str) -> Result<[u8; NONCE_BYTES], String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|_| "The backup header has an invalid nonce.".to_owned())?;
    bytes
        .as_slice()
        .try_into()
        .map_err(|_| "The backup header has an invalid nonce length.".to_owned())
}

fn parse_header<'a>(bytes: &'a [u8], path: &Path) -> Result<Parsed<'a>, String> {
    if bytes.len() < 8 {
        return Err("The backup file is corrupted or truncated (missing magic).".into());
    }
    if bytes[..8] != MAGIC {
        return Err(format!(
            "{} is not a Native Code backup (.ncbak) file.",
            path.display()
        ));
    }
    if bytes.len() < 12 {
        return Err("The backup file is corrupted or truncated (missing header length).".into());
    }
    let header_len = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    if header_len == 0 || header_len > MAX_HEADER_BYTES || bytes.len() < 12 + header_len {
        return Err("The backup file is corrupted or truncated (invalid header length).".into());
    }
    let header_bytes = &bytes[12..12 + header_len];
    let probe: FormatProbe = serde_json::from_slice(header_bytes)
        .map_err(|_| "The backup file is corrupted (its header is not valid JSON).".to_owned())?;
    if probe.format != FORMAT {
        return Err(format!(
            "This file is not a Native Code backup (format {:?}).",
            probe.format
        ));
    }
    if probe.version > VERSION {
        return Err(format!(
            "This backup uses format version {} but this build supports up to version {}. Update Native Code to restore it.",
            probe.version, VERSION
        ));
    }
    if probe.version == 0 {
        return Err("The backup file is corrupted (invalid format version).".into());
    }
    if probe.version != VERSION {
        return Err(format!(
            "This backup uses an unsupported format version {}.",
            probe.version
        ));
    }
    let header: BackupHeader = serde_json::from_slice(header_bytes).map_err(|error| {
        format!("The backup file is corrupted or uses an unsupported header ({error}).")
    })?;
    if header.format != FORMAT || header.version != VERSION {
        return Err("The backup file is corrupted (inconsistent version).".into());
    }
    if header.cipher != CIPHER {
        return Err(format!(
            "This backup uses an unsupported cipher {:?}. Update Native Code to restore it.",
            header.cipher
        ));
    }
    if header.kdf.algorithm != KDF_ALGORITHM || header.kdf.iterations != KDF_ROUNDS {
        return Err("This backup uses unsupported key-derivation parameters.".into());
    }
    let _ = decode_salt(&header.kdf.salt)?;
    let _ = decode_nonce(&header.nonce)?;
    if header.archive_sha256.len() != 64
        || !header
            .archive_sha256
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
    {
        return Err("The backup file is corrupted (invalid checksum).".into());
    }
    if header.ciphertext_size < GCM_TAG_BYTES
        || header.ciphertext_size != header.archive_size + GCM_TAG_BYTES
        || header.archive_size > MAX_BACKUP_BYTES
        || header.ciphertext_size > MAX_BACKUP_BYTES
    {
        return Err("The backup file is corrupted (invalid payload sizes).".into());
    }
    let prefix = &bytes[..12 + header_len];
    let ciphertext = &bytes[12 + header_len..];
    if ciphertext.len() as u64 != header.ciphertext_size {
        return Err(if (ciphertext.len() as u64) < header.ciphertext_size {
            "The backup file is corrupted or truncated (its payload is incomplete).".into()
        } else {
            "The backup file is corrupted (unexpected data after its payload).".into()
        });
    }
    Ok(Parsed {
        header,
        prefix,
        ciphertext,
    })
}

fn read_file_bounded(path: &Path) -> Result<Vec<u8>, String> {
    let metadata = fs::metadata(path)
        .map_err(|error| format!("Cannot read backup {}: {error}", path.display()))?;
    if !metadata.is_file() {
        return Err(format!("{} is not a file.", path.display()));
    }
    if metadata.len() > MAX_BACKUP_BYTES {
        return Err(format!(
            "{} is larger than the {} MiB backup limit.",
            path.display(),
            MAX_BACKUP_BYTES / (1024 * 1024)
        ));
    }
    fs::read(path).map_err(|error| format!("Cannot read backup {}: {error}", path.display()))
}

/// Reads the clear header and returns the preview info.
pub(crate) fn inspect(path: &Path) -> Result<BackupInfo, String> {
    let bytes = read_file_bounded(path)?;
    let parsed = parse_header(&bytes, path)?;
    Ok(BackupInfo::from_header(
        path,
        bytes.len() as u64,
        &parsed.header,
    ))
}

fn corrupt(error: impl std::fmt::Display) -> String {
    format!("The backup file is corrupted or truncated ({error}). Nothing was changed.")
}

/// Validates a manifest against the authenticated header and the allowlist.
fn validate_manifest(manifest: &BackupManifest, header: &BackupHeader) -> Result<(), String> {
    if manifest.format != PAYLOAD_FORMAT {
        return Err(format!(
            "The backup payload has an unexpected format ({:?}). Nothing was changed.",
            manifest.format
        ));
    }
    if manifest.version > VERSION {
        return Err(format!(
            "This backup payload is version {} but this build supports up to version {}. Update Native Code to restore it.",
            manifest.version, VERSION
        ));
    }
    if manifest.version != header.version {
        return Err(
            "The backup header version does not match its contents. Nothing was changed.".into(),
        );
    }
    if manifest.created_at_ms != header.created_at_ms
        || manifest.app_version != header.app_version
        || manifest.summary != header.summary
    {
        return Err(
            "The backup header does not match its authenticated contents (date or summary mismatch). Nothing was changed."
                .into(),
        );
    }
    if manifest.files.is_empty() {
        return Err("The backup contains no data. Nothing was changed.".into());
    }
    if manifest.files.len() > MAX_MEMBERS {
        return Err(format!(
            "The backup declares more than {MAX_MEMBERS} files; it was rejected."
        ));
    }
    let mut seen = HashSet::new();
    let mut total = 0u64;
    for file in &manifest.files {
        validate_relative_path(&file.path)?;
        if !seen.insert(file.path.as_str()) {
            return Err(format!(
                "The backup lists {} more than once; it was rejected.",
                file.path
            ));
        }
        if file.size > MAX_FILE_BYTES {
            return Err(format!(
                "The backup file {} is larger than the per-file limit; it was rejected.",
                file.path
            ));
        }
        total = total.saturating_add(file.size);
        if total > MAX_TOTAL_BYTES {
            return Err(format!(
                "The backup expands beyond the {} MiB limit; it was rejected.",
                MAX_TOTAL_BYTES / (1024 * 1024)
            ));
        }
        if file.sha256.len() != 64 || !file.sha256.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(format!(
                "The backup has an invalid checksum for {}; it was rejected.",
                file.path
            ));
        }
    }
    if manifest.summary.files != manifest.files.len() as u64
        || manifest.summary.source_bytes != total
    {
        return Err(
            "The backup summary does not match its file list; the file is corrupted or was modified."
                .into(),
        );
    }
    Ok(())
}

fn unpack_archive(
    compressed: &[u8],
    header: &BackupHeader,
    destination: &Path,
) -> Result<BackupManifest, String> {
    fs::create_dir_all(destination).map_err(|error| {
        format!(
            "Cannot create the restore staging folder {}: {error}",
            destination.display()
        )
    })?;
    let decoder = zstd::stream::read::Decoder::new(compressed).map_err(corrupt)?;
    let mut archive = tar::Archive::new(decoder.take(MAX_DECOMPRESSED_BYTES));
    let entries = archive.entries().map_err(corrupt)?;
    let mut manifest: Option<BackupManifest> = None;
    let mut seen: HashSet<String> = HashSet::new();
    let mut entries_seen = 0usize;
    for entry in entries {
        let mut entry = entry.map_err(corrupt)?;
        entries_seen += 1;
        if entries_seen > MAX_MEMBERS + 1 {
            return Err(format!(
                "The backup archive contains more than {MAX_MEMBERS} files; it was rejected."
            ));
        }
        if !matches!(entry.header().entry_type(), tar::EntryType::Regular) {
            return Err(
                "The backup archive contains an unsupported entry type; it was rejected.".into(),
            );
        }
        let raw_path = entry.path().map_err(corrupt)?;
        let path = raw_path
            .to_str()
            .ok_or_else(|| {
                "The backup archive contains a non-UTF-8 path; it was rejected.".to_owned()
            })?
            .to_owned();
        if manifest.is_none() {
            if path != "manifest.json" {
                return Err("The backup archive is missing its manifest; it was rejected.".into());
            }
            if entry.size() > MAX_MANIFEST_BYTES {
                return Err("The backup manifest is too large; it was rejected.".into());
            }
            let mut bytes = Vec::with_capacity(entry.size() as usize);
            entry.read_to_end(&mut bytes).map_err(corrupt)?;
            if bytes.len() as u64 != entry.size() {
                return Err("The backup manifest is truncated. Nothing was changed.".into());
            }
            let parsed: BackupManifest = serde_json::from_slice(&bytes).map_err(|error| {
                format!("The backup manifest is not valid JSON ({error}). Nothing was changed.")
            })?;
            validate_manifest(&parsed, header)?;
            manifest = Some(parsed);
            continue;
        }
        let Some(parsed) = &manifest else {
            unreachable!();
        };
        if path == "manifest.json" {
            return Err(
                "The backup archive contains more than one manifest; it was rejected.".into(),
            );
        }
        validate_relative_path(&path)?;
        let Some(expected) = parsed.files.iter().find(|file| file.path == path) else {
            return Err(format!(
                "The backup archive contains an unexpected file ({path}); it was rejected."
            ));
        };
        if !seen.insert(path.clone()) {
            return Err(format!(
                "The backup archive lists {path} more than once; it was rejected."
            ));
        }
        if entry.size() != expected.size {
            return Err(format!(
                "The size of {path} does not match the backup manifest. Nothing was changed."
            ));
        }
        let target = destination.join(Path::new(&path));
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                format!(
                    "Cannot create the restore folder {}: {error}",
                    parent.display()
                )
            })?;
        }
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .map_err(|error| {
                format!(
                    "Cannot write the restored file {}: {error}",
                    target.display()
                )
            })?;
        let mut hasher = Sha256::new();
        let mut remaining = expected.size;
        let mut buffer = [0u8; 64 * 1024];
        let result = (|| -> Result<(), String> {
            while remaining > 0 {
                let take = remaining.min(buffer.len() as u64) as usize;
                let read = entry.read(&mut buffer[..take]).map_err(corrupt)?;
                if read == 0 {
                    return Err(format!(
                        "The backup archive is truncated while reading {path}. Nothing was changed."
                    ));
                }
                file.write_all(&buffer[..read]).map_err(|error| {
                    format!(
                        "Cannot write the restored file {}: {error}",
                        target.display()
                    )
                })?;
                hasher.update(&buffer[..read]);
                remaining -= read as u64;
            }
            Ok(())
        })();
        if let Err(error) = result {
            drop(file);
            let _ = fs::remove_file(&target);
            return Err(error);
        }
        file.flush().map_err(|error| {
            format!(
                "Cannot write the restored file {}: {error}",
                target.display()
            )
        })?;
        drop(file);
        let actual = hex_digest(&hasher.finalize());
        if !actual.eq_ignore_ascii_case(&expected.sha256) {
            let _ = fs::remove_file(&target);
            return Err(format!(
                "The restored file {path} failed its SHA-256 checksum. Nothing was changed."
            ));
        }
    }
    let Some(manifest) = manifest else {
        return Err("The backup archive is empty and has no manifest. Nothing was changed.".into());
    };
    if seen.len() != manifest.files.len() {
        return Err(format!(
            "The backup is incomplete: {} of {} files are missing. Nothing was changed.",
            manifest.files.len() - seen.len(),
            manifest.files.len()
        ));
    }
    Ok(manifest)
}

/// Verifies the passphrase, decrypts, unpacks into an empty `destination`
/// folder and checks every file against the authenticated manifest.
/// `destination` may contain partial files if an error is returned; callers
/// stage inside a disposable work folder.
pub(crate) fn open_and_extract(
    archive: &Path,
    passphrase: &str,
    destination: &Path,
) -> Result<(BackupHeader, BackupManifest), String> {
    validate_passphrase(passphrase, false)?;
    let bytes = read_file_bounded(archive)?;
    let parsed = parse_header(&bytes, archive)?;
    let salt = decode_salt(&parsed.header.kdf.salt)?;
    let nonce = decode_nonce(&parsed.header.nonce)?;
    let key = crypto::derive_kek(passphrase, &salt, parsed.header.kdf.iterations);
    let plaintext = crypto::open(key.expose(), &nonce, parsed.ciphertext, parsed.prefix)
        .map_err(|_| {
            "Incorrect passphrase, or the backup file is corrupted or was modified. Nothing was changed."
                .to_owned()
        })?;
    if plaintext.len() as u64 != parsed.header.archive_size {
        return Err(
            "The backup file is corrupted (payload size mismatch). Nothing was changed.".into(),
        );
    }
    if sha256_hex(&plaintext) != parsed.header.archive_sha256 {
        return Err(
            "The backup file failed its archive checksum. It is corrupted or was modified; nothing was changed."
                .into(),
        );
    }
    let manifest = unpack_archive(&plaintext, &parsed.header, destination)?;
    Ok((parsed.header, manifest))
}

/// Checks that every file listed in `manifest` exists in `staging` with the
/// recorded size and SHA-256 (used before applying a pending restore).
pub(crate) fn verify_staging(staging: &Path, manifest: &BackupManifest) -> Result<(), String> {
    for file in &manifest.files {
        let path = staging.join(Path::new(&file.path));
        let metadata = fs::metadata(&path).map_err(|_| {
            format!(
                "The staged restore is incomplete ({} is missing). Current data was kept.",
                file.path
            )
        })?;
        if !metadata.is_file() || metadata.len() != file.size {
            return Err(format!(
                "The staged restore changed after it was verified ({}). Current data was kept.",
                file.path
            ));
        }
        let (_, digest) = sha256_file(&path)?;
        if !digest.eq_ignore_ascii_case(&file.sha256) {
            return Err(format!(
                "The staged restore changed after it was verified ({} checksum mismatch). Current data was kept.",
                file.path
            ));
        }
    }
    Ok(())
}

/// The pending-restore marker written after staging is fully verified.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct PendingManifest {
    pub(crate) format: String,
    pub(crate) version: u32,
    pub(crate) info: BackupInfo,
    pub(crate) created_at_ms: i64,
    pub(crate) app_version: String,
    pub(crate) summary: BackupSummary,
    pub(crate) files: Vec<ManifestFile>,
}

impl PendingManifest {
    pub(crate) fn new(info: BackupInfo, manifest: &BackupManifest) -> Self {
        Self {
            format: super::PENDING_FORMAT.into(),
            version: 1,
            info,
            created_at_ms: manifest.created_at_ms,
            app_version: manifest.app_version.clone(),
            summary: manifest.summary.clone(),
            files: manifest.files.clone(),
        }
    }

    pub(crate) fn backup_manifest(&self) -> BackupManifest {
        BackupManifest {
            format: PAYLOAD_FORMAT.into(),
            version: VERSION,
            created_at_ms: self.created_at_ms,
            app_version: self.app_version.clone(),
            summary: self.summary.clone(),
            files: self.files.clone(),
        }
    }
}
