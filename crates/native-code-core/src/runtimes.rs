//! Managed provider CLIs: pinned, SHA-256 verified downloads installed under
//! `<datos>/runtimes/<kind>/<version>/`, plus daily upstream update checks.
//!
//! The lock file (`runtime-lock.json`) is compiled into the binary and is the
//! only source of install URLs, digests and sizes. Downloads and archive
//! extraction never run on the UI thread; callers invoke [`install_entry`] from
//! a worker. Explicit user paths and the system PATH are never modified.
use crate::{provider::Kind, time::now_ms};
use flate2::Crc;
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    sync::OnceLock,
    time::Duration,
};
use url::Url;

pub const MANIFEST_SCHEMA: u32 = 1;
pub const MANIFEST_JSON: &str = include_str!("../runtime-lock.json");
pub const UPDATE_CACHE_FILE: &str = "runtime-updates.json";
pub const RUNTIMES_DIR: &str = "runtimes";
pub const MARKER_FILE: &str = ".native-code-runtime.json";

/// One day. Startup checks reuse the cache within this window.
pub const UPDATE_TTL_MS: u64 = 24 * 60 * 60 * 1000;
const MAX_PACKAGE: u64 = 1024 * 1024 * 1024;
const MAX_EXTRACTED: u64 = 2 * 1024 * 1024 * 1024;
const MAX_ENTRY_SIZE: u64 = 1024 * 1024 * 1024;
const MAX_ZIP_ENTRIES: usize = 10_000;
const MAX_CENTRAL_DIRECTORY: u64 = 32 * 1024 * 1024;
const MAX_UPDATE_REPLY: u64 = 256 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const READ_TIMEOUT: Duration = Duration::from_secs(60);
const TOTAL_TIMEOUT: Duration = Duration::from_secs(900);
const CHECK_TIMEOUT: Duration = Duration::from_secs(25);

const fn current_platform() -> &'static str {
    if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        "windows-x64"
    } else if cfg!(all(target_os = "windows", target_arch = "aarch64")) {
        "windows-arm64"
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        "linux-x64"
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        "linux-arm64"
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        "darwin-x64"
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "darwin-arm64"
    } else {
        "unsupported"
    }
}

pub fn platform() -> &'static str {
    current_platform()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArchiveFormat {
    #[default]
    Zip,
    #[serde(rename = "tar.gz")]
    TarGz,
    Raw,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    #[serde(default)]
    pub archive: ArchiveFormat,
    #[serde(default)]
    pub entry: Option<String>,
    #[serde(default)]
    pub update_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u32,
    pub platforms: BTreeMap<String, BTreeMap<String, Entry>>,
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Self, String> {
        let manifest: Self =
            serde_json::from_str(text).map_err(|e| format!("Invalid runtime lock file: {e}"))?;
        if manifest.schema != MANIFEST_SCHEMA {
            return Err(format!(
                "Unsupported runtime lock schema: {} (expected {MANIFEST_SCHEMA})",
                manifest.schema
            ));
        }
        for (platform, entries) in &manifest.platforms {
            for (id, entry) in entries {
                let kind = Kind::parse(id)
                    .ok_or_else(|| format!("Unknown provider id in runtime lock: {id}"))?;
                validate_entry(platform, kind, entry)?;
            }
        }
        Ok(manifest)
    }

    pub fn entry_for(&self, platform: &str, kind: Kind) -> Option<&Entry> {
        self.platforms.get(platform)?.get(kind.id())
    }

    pub fn entry(&self, kind: Kind) -> Option<&Entry> {
        self.entry_for(current_platform(), kind)
    }
}

pub fn manifest() -> Result<&'static Manifest, String> {
    static PARSED: OnceLock<Result<Manifest, String>> = OnceLock::new();
    PARSED
        .get_or_init(|| Manifest::parse(MANIFEST_JSON))
        .as_ref()
        .map_err(|error| error.clone())
}

/// The pinned entry for `kind` on this platform, if the provider has a
/// verified downloadable artifact.
pub fn entry(kind: Kind) -> Option<Entry> {
    manifest().ok().and_then(|m| m.entry(kind)).cloned()
}

fn validate_entry(platform: &str, kind: Kind, entry: &Entry) -> Result<(), String> {
    let label = format!("{platform}/{}", kind.id());
    Version::parse(&entry.version)
        .map_err(|e| format!("Runtime lock {label}: invalid version: {e}"))?;
    validate_download_url(&entry.url).map_err(|e| format!("Runtime lock {label}: {e}"))?;
    if let Some(update) = &entry.update_url {
        validate_download_url(update).map_err(|e| format!("Runtime lock {label}: {e}"))?;
    }
    if entry.sha256.len() != 64 || !entry.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("Runtime lock {label}: invalid SHA-256 digest"));
    }
    if entry.size == 0 || entry.size > MAX_PACKAGE {
        return Err(format!(
            "Runtime lock {label}: artifact size is out of range"
        ));
    }
    match entry.archive {
        ArchiveFormat::Raw => {
            if entry.entry.is_some() {
                return Err(format!(
                    "Runtime lock {label}: raw artifacts must not declare an archive entry"
                ));
            }
        }
        ArchiveFormat::Zip | ArchiveFormat::TarGz => {
            let inner = entry
                .entry
                .as_deref()
                .ok_or_else(|| format!("Runtime lock {label}: missing archive entry"))?;
            validate_relative_text(inner)
                .map_err(|e| format!("Runtime lock {label}: invalid archive entry: {e}"))?;
        }
    }
    Ok(())
}

fn validate_download_url(value: &str) -> Result<(), String> {
    let url = Url::parse(value).map_err(|e| format!("invalid URL: {e}"))?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("download URLs must use HTTPS without embedded credentials".into());
    }
    Ok(())
}

/// Validate an archive-relative path or path component text before joining.
fn validate_relative_text(raw: &str) -> Result<PathBuf, String> {
    if raw.is_empty() || raw.contains('\\') || raw.contains('\0') || raw.starts_with('/') {
        return Err(format!("unsafe path {raw:?}"));
    }
    if raw.len() >= 2 && raw.as_bytes()[1] == b':' {
        return Err(format!("unsafe path {raw:?}"));
    }
    if raw
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
        || raw.contains(':')
    {
        return Err(format!("unsafe path {raw:?}"));
    }
    let mut path = PathBuf::new();
    for part in raw.split('/') {
        path.push(part);
    }
    if path.components().all(|c| matches!(c, Component::Normal(_))) {
        Ok(path)
    } else {
        Err(format!("unsafe path {raw:?}"))
    }
}

fn executable_name(kind: Kind) -> String {
    #[cfg(windows)]
    {
        format!("{}.exe", kind.binary_name())
    }
    #[cfg(not(windows))]
    {
        kind.binary_name().to_owned()
    }
}

pub fn root_for_data(data_dir: &Path) -> PathBuf {
    data_dir.join(RUNTIMES_DIR)
}

/// Root of the managed runtimes for the active app data directory, if known.
pub fn global_root() -> Option<PathBuf> {
    crate::control::data_dir().map(|data| root_for_data(&data))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledRuntime {
    pub kind: Kind,
    pub version: String,
    pub sha256: String,
    /// Path to the executable inside the version directory.
    pub path: PathBuf,
    /// Version directory created by the installer.
    pub root: PathBuf,
}

#[derive(Serialize, Deserialize)]
struct Marker {
    version: String,
    sha256: String,
    binary: String,
    #[serde(default)]
    format: ArchiveFormat,
}

/// The managed runtime for `kind` under a given runtimes root, preferring the
/// newest valid installed version.
pub fn installed_at(root: &Path, kind: Kind) -> Option<InstalledRuntime> {
    let kind_dir = root.join(kind.id());
    let mut best: Option<(Version, InstalledRuntime)> = None;
    for entry in fs::read_dir(&kind_dir).into_iter().flatten().flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let name = entry.file_name();
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        let Some(marker) = read_marker(&dir) else {
            continue;
        };
        let Ok(version) = Version::parse(&marker.version) else {
            continue;
        };
        let Some(binary) = validate_relative_text(&marker.binary).ok() else {
            continue;
        };
        let path = dir.join(binary);
        if !path.is_file() {
            continue;
        }
        let runtime = InstalledRuntime {
            kind,
            version: marker.version,
            sha256: marker.sha256,
            path,
            root: dir,
        };
        if best.as_ref().is_none_or(|(current, _)| version > *current) {
            best = Some((version, runtime));
        }
    }
    best.map(|(_, runtime)| runtime)
}

pub fn installed(kind: Kind) -> Option<InstalledRuntime> {
    installed_at(&global_root()?, kind)
}

fn read_marker(dir: &Path) -> Option<Marker> {
    let bytes = fs::read(dir.join(MARKER_FILE)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallEvent {
    Downloading { downloaded: u64, total: Option<u64> },
    Verifying,
    Extracting,
}

#[derive(Clone, Debug)]
struct StagingGuard {
    path: PathBuf,
    armed: bool,
}

impl StagingGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }
    fn keep(&mut self) {
        self.armed = false;
    }
}

impl Drop for StagingGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn unique_suffix() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    format!("{}-{nanos}", std::process::id())
}

/// Download, verify and install one pinned artifact.
///
/// `progress` is called from the calling thread with coarse phase/byte updates.
/// On failure the staging directory is removed and no version is published.
pub fn install_entry(
    root: &Path,
    kind: Kind,
    entry: &Entry,
    progress: &mut dyn FnMut(InstallEvent),
) -> Result<InstalledRuntime, String> {
    validate_install_entry(kind, entry)?;
    let kind_dir = root.join(kind.id());
    fs::create_dir_all(&kind_dir).map_err(|e| format!("Could not create runtimes folder: {e}"))?;
    let staging = kind_dir.join(format!(".staging-{}", unique_suffix()));
    fs::create_dir_all(&staging).map_err(|e| format!("Could not create staging folder: {e}"))?;
    let mut guard = StagingGuard::new(staging.clone());

    let package = staging.join("package");
    download_to_file(entry, &package, progress)?;
    progress(InstallEvent::Extracting);
    let runtime_dir = staging.join("runtime");
    fs::create_dir_all(&runtime_dir)
        .map_err(|e| format!("Could not create runtime folder: {e}"))?;
    install_archive(kind, entry, &package, &runtime_dir)?;

    let binary = executable_name(kind);
    let binary_path = runtime_dir.join(&binary);
    if !binary_path.is_file() {
        return Err(format!(
            "The downloaded archive did not contain the expected {} executable",
            kind.label()
        ));
    }
    ensure_executable(&binary_path);
    let marker = Marker {
        version: entry.version.clone(),
        sha256: entry.sha256.to_ascii_lowercase(),
        binary: binary.clone(),
        format: entry.archive,
    };
    let marker_bytes =
        serde_json::to_vec_pretty(&marker).map_err(|e| format!("Could not write marker: {e}"))?;
    fs::write(runtime_dir.join(MARKER_FILE), marker_bytes)
        .map_err(|e| format!("Could not write runtime marker: {e}"))?;

    let final_dir = kind_dir.join(&entry.version);
    let backup = kind_dir.join(format!(".old-{}", unique_suffix()));
    let had_existing = final_dir.exists();
    if had_existing {
        fs::rename(&final_dir, &backup)
            .map_err(|e| format!("Could not replace the existing runtime: {e}"))?;
    }
    if let Err(error) = fs::rename(&runtime_dir, &final_dir) {
        if had_existing {
            let _ = fs::rename(&backup, &final_dir);
        }
        return Err(format!("Could not activate the new runtime: {error}"));
    }
    if had_existing {
        let _ = fs::remove_dir_all(&backup);
    }
    guard.keep();
    let _ = fs::remove_dir_all(&staging);
    cleanup_old_versions(&kind_dir, &entry.version);

    Ok(InstalledRuntime {
        kind,
        version: entry.version.clone(),
        sha256: entry.sha256.to_ascii_lowercase(),
        path: final_dir.join(binary),
        root: final_dir,
    })
}

fn validate_install_entry(kind: Kind, entry: &Entry) -> Result<(), String> {
    Version::parse(&entry.version).map_err(|e| format!("Invalid runtime version: {e}"))?;
    if entry.sha256.len() != 64 || !entry.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("The runtime lock contains an invalid SHA-256 digest".into());
    }
    if entry.size == 0 || entry.size > MAX_PACKAGE {
        return Err("The runtime artifact size is out of range".into());
    }
    if let Some(inner) = &entry.entry {
        let _ = validate_relative_text(inner)?;
    }
    if entry.archive != ArchiveFormat::Raw && entry.entry.is_none() {
        return Err(format!(
            "The runtime lock for {} does not declare an archive entry",
            kind.label()
        ));
    }
    Ok(())
}

fn cleanup_old_versions(kind_dir: &Path, current: &str) {
    for item in fs::read_dir(kind_dir).into_iter().flatten().flatten() {
        let path = item.path();
        if !path.is_dir() || item.file_name() == current {
            continue;
        }
        let name = item.file_name();
        let name = name.to_string_lossy();
        let managed = name.starts_with('.') || path.join(MARKER_FILE).is_file();
        if managed {
            let _ = fs::remove_dir_all(&path);
        }
    }
}

fn download_to_file(
    entry: &Entry,
    path: &Path,
    progress: &mut dyn FnMut(InstallEvent),
) -> Result<(), String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(CONNECT_TIMEOUT)
        .timeout_read(READ_TIMEOUT)
        .timeout(TOTAL_TIMEOUT)
        .build();
    let response = agent
        .get(&entry.url)
        .set("User-Agent", "NativeCode-Runtimes/1")
        .set("Accept", "application/octet-stream")
        .set("Accept-Encoding", "identity")
        .call()
        .map_err(download_error)?;
    if let Some(length) = response
        .header("Content-Length")
        .and_then(|value| value.parse::<u64>().ok())
    {
        if length > MAX_PACKAGE {
            return Err("Download exceeds the maximum artifact size".into());
        }
        if length != entry.size {
            return Err(format!(
                "Download size does not match the pinned manifest: expected {} bytes, got {length}",
                entry.size
            ));
        }
    }
    let mut file =
        File::create(path).map_err(|e| format!("Could not create download file: {e}"))?;
    let mut reader = response.into_reader();
    let mut hasher = Sha256::new();
    let mut downloaded = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|e| format!("Download interrupted: {e}"))?;
        if read == 0 {
            break;
        }
        downloaded = downloaded.saturating_add(read as u64);
        if downloaded > entry.size || downloaded > MAX_PACKAGE {
            return Err(format!(
                "Download exceeds the pinned size: expected {} bytes",
                entry.size
            ));
        }
        file.write_all(&buffer[..read])
            .map_err(|e| format!("Could not save download: {e}"))?;
        hasher.update(&buffer[..read]);
        progress(InstallEvent::Downloading {
            downloaded,
            total: Some(entry.size),
        });
    }
    file.sync_all()
        .map_err(|e| format!("Could not finish download: {e}"))?;
    if downloaded != entry.size {
        return Err(format!(
            "Download size does not match the pinned manifest: expected {} bytes, got {downloaded}",
            entry.size
        ));
    }
    progress(InstallEvent::Verifying);
    let actual = hex_encode(&hasher.finalize());
    let expected = entry.sha256.to_ascii_lowercase();
    if actual != expected {
        return Err(format!(
            "SHA-256 verification failed: expected {expected}, got {actual}"
        ));
    }
    Ok(())
}

fn download_error(error: ureq::Error) -> String {
    match error {
        ureq::Error::Status(code, _) => format!("Download failed (HTTP {code})"),
        ureq::Error::Transport(error) => format!(
            "Download failed (offline or connection error): {}",
            error.message().unwrap_or("connection failed")
        ),
    }
}

fn install_archive(
    kind: Kind,
    entry: &Entry,
    package: &Path,
    destination: &Path,
) -> Result<(), String> {
    match entry.archive {
        ArchiveFormat::Raw => {
            let binary = destination.join(executable_name(kind));
            fs::rename(package, &binary)
                .or_else(|_| fs::copy(package, &binary).map(|_| ()))
                .map_err(|e| format!("Could not place the downloaded runtime: {e}"))?;
            Ok(())
        }
        ArchiveFormat::Zip => {
            let inner = entry
                .entry
                .as_deref()
                .ok_or("The runtime manifest is missing its archive entry")?;
            extract_zip(package, destination)?;
            let source = destination.join(validate_relative_text(inner)?);
            let expected = executable_name(kind);
            let target = destination.join(&expected);
            if source != target {
                if !source.is_file() {
                    return Err(format!(
                        "The archive does not contain the declared {} executable",
                        kind.label()
                    ));
                }
                fs::rename(&source, &target)
                    .map_err(|e| format!("Could not place the {} executable: {e}", kind.label()))?;
            }
            Ok(())
        }
        ArchiveFormat::TarGz => {
            extract_tar_gz(package, destination)?;
            let inner = entry
                .entry
                .as_deref()
                .ok_or("The runtime manifest is missing its archive entry")?;
            let source = destination.join(validate_relative_text(inner)?);
            let expected = executable_name(kind);
            let target = destination.join(&expected);
            if source != target {
                if !source.is_file() {
                    return Err(format!(
                        "The archive does not contain the declared {} executable",
                        kind.label()
                    ));
                }
                fs::rename(&source, &target)
                    .map_err(|e| format!("Could not place the {} executable: {e}", kind.label()))?;
            }
            Ok(())
        }
    }
}

fn ensure_executable(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(metadata) = fs::metadata(path) {
            let mut mode = metadata.permissions().mode();
            mode |= 0o111;
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode));
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

struct ZipEntry {
    name: String,
    method: u16,
    crc: u32,
    compressed: u64,
    uncompressed: u64,
    local_offset: u64,
    directory: bool,
}

fn read_u16(bytes: &[u8], offset: usize) -> Result<u16, String> {
    bytes
        .get(offset..offset + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .ok_or_else(|| "Truncated zip header".to_owned())
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, String> {
    bytes
        .get(offset..offset + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| "Truncated zip header".to_owned())
}

fn extract_zip(archive: &Path, destination: &Path) -> Result<(), String> {
    let mut file = File::open(archive).map_err(|e| format!("Could not open archive: {e}"))?;
    let file_len = file
        .metadata()
        .map_err(|e| format!("Could not read archive: {e}"))?
        .len();
    let tail_len = file_len.min(65_536 + 22);
    file.seek(SeekFrom::Start(file_len - tail_len))
        .map_err(|e| format!("Could not read archive: {e}"))?;
    let mut tail = Vec::with_capacity(tail_len as usize);
    file.read_to_end(&mut tail)
        .map_err(|e| format!("Could not read archive: {e}"))?;
    let eocd = (0..tail.len().saturating_sub(21))
        .rev()
        .find(|&i| {
            tail[i..].starts_with(b"PK\x05\x06")
                && tail.len() - i == 22 + read_u16(&tail, i + 20).unwrap_or(0) as usize
        })
        .ok_or("The downloaded file is not a valid zip archive")?;
    if read_u16(&tail, eocd + 4)? != 0 || read_u16(&tail, eocd + 6)? != 0 {
        return Err("Multi-volume zip archives are not supported".into());
    }
    let entries_on_disk = read_u16(&tail, eocd + 8)?;
    let total_entries = read_u16(&tail, eocd + 10)?;
    let dir_size = read_u32(&tail, eocd + 12)?;
    let dir_offset = read_u32(&tail, eocd + 16)?;
    if entries_on_disk == u16::MAX
        || total_entries == u16::MAX
        || dir_size == u32::MAX
        || dir_offset == u32::MAX
    {
        return Err("ZIP64 archives are not supported".into());
    }
    if entries_on_disk != total_entries {
        return Err("Multi-volume zip archives are not supported".into());
    }
    if total_entries as usize > MAX_ZIP_ENTRIES {
        return Err("The zip archive contains too many entries".into());
    }
    if dir_size as u64 > MAX_CENTRAL_DIRECTORY || dir_offset as u64 + dir_size as u64 > file_len {
        return Err("The zip archive has an invalid central directory".into());
    }
    let mut central = vec![0u8; dir_size as usize];
    file.seek(SeekFrom::Start(dir_offset as u64))
        .map_err(|e| format!("Could not read archive: {e}"))?;
    file.read_exact(&mut central)
        .map_err(|e| format!("Could not read archive: {e}"))?;

    let mut entries = Vec::with_capacity(total_entries as usize);
    let mut cursor = 0usize;
    for _ in 0..total_entries {
        if central.get(cursor..cursor + 4) != Some(b"PK\x01\x02") {
            return Err("The zip archive has an invalid central directory entry".into());
        }
        let flags = read_u16(&central, cursor + 8)?;
        let method = read_u16(&central, cursor + 10)?;
        let crc = read_u32(&central, cursor + 16)?;
        let compressed = read_u32(&central, cursor + 20)? as u64;
        let uncompressed = read_u32(&central, cursor + 24)? as u64;
        let name_len = read_u16(&central, cursor + 28)? as usize;
        let extra_len = read_u16(&central, cursor + 30)? as usize;
        let comment_len = read_u16(&central, cursor + 32)? as usize;
        let external_attrs = read_u32(&central, cursor + 38)?;
        let local_offset = read_u32(&central, cursor + 42)? as u64;
        let name_start = cursor + 46;
        let name_bytes = central
            .get(name_start..name_start + name_len)
            .ok_or("Truncated zip central directory")?;
        let name = std::str::from_utf8(name_bytes)
            .map_err(|_| "The zip archive contains a non-UTF-8 entry name".to_owned())?
            .to_owned();
        cursor = name_start + name_len + extra_len + comment_len;
        if flags & 0x0001 != 0 {
            return Err("Encrypted zip entries are not supported".into());
        }
        if compressed == u32::MAX as u64
            || uncompressed == u32::MAX as u64
            || local_offset == u32::MAX as u64
        {
            return Err("ZIP64 archives are not supported".into());
        }
        if !matches!(method, 0 | 8) {
            return Err(format!(
                "Unsupported zip compression method {method} for {name}"
            ));
        }
        if compressed > MAX_PACKAGE || uncompressed > MAX_ENTRY_SIZE {
            return Err(format!("Zip entry {name} exceeds the extraction limit"));
        }
        let directory = name.ends_with('/');
        if !directory {
            validate_relative_text(&name)?;
        } else {
            let trimmed = name.trim_end_matches('/');
            validate_relative_text(trimmed)?;
        }
        let unix_mode = (external_attrs >> 16) & 0xffff;
        let file_type = unix_mode & 0o170000;
        if file_type == 0o120000 {
            return Err(format!("The zip archive contains a symbolic link: {name}"));
        }
        if unix_mode != 0 && file_type != 0o100000 && file_type != 0o040000 {
            return Err(format!(
                "The zip archive contains an unsupported entry type: {name}"
            ));
        }
        entries.push(ZipEntry {
            name,
            method,
            crc,
            compressed,
            uncompressed,
            local_offset,
            directory,
        });
    }

    let mut seen = HashSet::new();
    let mut total_extracted = 0u64;
    for entry in entries {
        let days = entry.name.trim_end_matches('/');
        let relative = validate_relative_text(days)?;
        if entry.directory {
            fs::create_dir_all(destination.join(relative))
                .map_err(|e| format!("Could not create archive folder: {e}"))?;
            continue;
        }
        if !seen.insert(relative.clone()) {
            return Err(format!(
                "The zip archive contains duplicate entry {}",
                entry.name
            ));
        }
        let mut header = [0u8; 30];
        read_exact_at(&mut file, entry.local_offset, &mut header)?;
        if &header[0..4] != b"PK\x03\x04" {
            return Err("The zip archive has an invalid local header".into());
        }
        let local_flags = u16::from_le_bytes([header[6], header[7]]);
        if local_flags & 0x0001 != 0 {
            return Err("Encrypted zip entries are not supported".into());
        }
        let local_name_len = u16::from_le_bytes([header[26], header[27]]) as u64;
        let local_extra_len = u16::from_le_bytes([header[28], header[29]]) as u64;
        if local_name_len > 65_535 {
            return Err("The zip archive has an invalid local header".into());
        }
        let data_offset = entry
            .local_offset
            .saturating_add(30)
            .saturating_add(local_name_len)
            .saturating_add(local_extra_len);
        if data_offset.saturating_add(entry.compressed) > file_len {
            return Err(format!("Zip entry {} is truncated", entry.name));
        }
        if entry.method == 0 && entry.compressed != entry.uncompressed {
            return Err(format!(
                "Stored zip entry {} has inconsistent sizes",
                entry.name
            ));
        }
        let target = destination.join(&relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Could not create archive folder: {e}"))?;
        }
        let mut output =
            File::create(&target).map_err(|e| format!("Could not extract archive: {e}"))?;
        file.seek(SeekFrom::Start(data_offset))
            .map_err(|e| format!("Could not read archive: {e}"))?;
        let limited = (&mut file).take(entry.compressed);
        let result = if entry.method == 0 {
            let mut reader = limited;
            extract_stream(&mut reader, &mut output, &entry, &mut total_extracted)
        } else {
            let mut reader = flate2::read::DeflateDecoder::new(limited);
            extract_stream(&mut reader, &mut output, &entry, &mut total_extracted)
        };
        result.map_err(|error| format!("{error} ({})", entry.name))?;
    }
    Ok(())
}

fn extract_stream(
    reader: &mut dyn Read,
    output: &mut File,
    entry: &ZipEntry,
    total_extracted: &mut u64,
) -> Result<(), String> {
    let mut crc = Crc::new();
    let mut written = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|e| format!("Could not decompress zip entry: {e}"))?;
        if read == 0 {
            break;
        }
        written = written.saturating_add(read as u64);
        if written > entry.uncompressed || written > MAX_ENTRY_SIZE {
            return Err("Zip entry expands beyond its declared size".into());
        }
        *total_extracted = total_extracted.saturating_add(read as u64);
        if *total_extracted > MAX_EXTRACTED {
            return Err("Expanded archive exceeds the extraction limit".into());
        }
        output
            .write_all(&buffer[..read])
            .map_err(|e| format!("Could not extract archive: {e}"))?;
        crc.update(&buffer[..read]);
    }
    if written != entry.uncompressed {
        return Err("Zip entry size does not match its header".into());
    }
    if crc.sum() != entry.crc {
        return Err("Zip entry CRC-32 mismatch".into());
    }
    Ok(())
}

fn read_exact_at(file: &mut File, offset: u64, buffer: &mut [u8]) -> Result<(), String> {
    file.seek(SeekFrom::Start(offset))
        .map_err(|e| format!("Could not read archive: {e}"))?;
    file.read_exact(buffer)
        .map_err(|e| format!("Could not read archive: {e}"))
}

fn extract_tar_gz(archive: &Path, destination: &Path) -> Result<(), String> {
    let file = File::open(archive).map_err(|e| format!("Could not open archive: {e}"))?;
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(file));
    let mut total = 0u64;
    let mut count = 0usize;
    for entry in archive
        .entries()
        .map_err(|e| format!("The downloaded file is not a valid tar archive: {e}"))?
    {
        let mut entry = entry.map_err(|e| format!("Could not read tar archive: {e}"))?;
        count += 1;
        if count > MAX_ZIP_ENTRIES {
            return Err("The tar archive contains too many entries".into());
        }
        let path = entry
            .path()
            .map_err(|e| format!("The tar archive has an invalid path: {e}"))?
            .into_owned();
        let text = path.to_string_lossy();
        validate_relative_text(text.trim_end_matches('/'))?;
        let kind = entry.header().entry_type();
        if !kind.is_file() && !kind.is_dir() {
            return Err("The tar archive contains an unsupported entry (only files and folders are allowed)".into());
        }
        let size = entry.size();
        if size > MAX_ENTRY_SIZE {
            return Err("Tar entry exceeds the extraction limit".into());
        }
        total = total.saturating_add(size);
        if total > MAX_EXTRACTED {
            return Err("Expanded archive exceeds the extraction limit".into());
        }
        if !entry
            .unpack_in(destination)
            .map_err(|e| format!("Could not extract tar archive: {e}"))?
        {
            return Err("The tar archive contains an unsafe path".into());
        }
    }
    Ok(())
}

fn hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    out
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex_encode(&Sha256::digest(bytes))
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateCache {
    /// Unix milliseconds of the last finished check.
    pub checked_at: u64,
    /// Last successful upstream version per provider id.
    pub latest: BTreeMap<String, String>,
    /// Last readable error per provider id, kept when offline.
    pub errors: BTreeMap<String, String>,
}

impl UpdateCache {
    pub fn is_fresh(&self, now: u64) -> bool {
        self.checked_at > 0 && now >= self.checked_at && now - self.checked_at < UPDATE_TTL_MS
    }
    pub fn latest(&self, kind: Kind) -> Option<&str> {
        self.latest.get(kind.id()).map(String::as_str)
    }
    pub fn error(&self, kind: Kind) -> Option<&str> {
        self.errors.get(kind.id()).map(String::as_str)
    }
    pub fn offline(&self) -> bool {
        !self.errors.is_empty()
    }
}

pub fn cache_path(data_dir: &Path) -> PathBuf {
    data_dir.join(UPDATE_CACHE_FILE)
}

pub fn read_update_cache(data_dir: &Path) -> Option<UpdateCache> {
    let bytes = fs::read(cache_path(data_dir)).ok()?;
    let cache: UpdateCache = serde_json::from_slice(&bytes).ok()?;
    for version in cache.latest.values() {
        if Version::parse(version).is_err() {
            return None;
        }
    }
    Some(cache)
}

fn write_update_cache(data_dir: &Path, cache: &UpdateCache) -> Result<(), String> {
    fs::create_dir_all(data_dir).map_err(|e| format!("Could not create data folder: {e}"))?;
    let bytes = serde_json::to_vec_pretty(cache).map_err(|e| e.to_string())?;
    fs::write(cache_path(data_dir), bytes).map_err(|e| format!("Could not save update cache: {e}"))
}

/// Daily cached upstream check. When `force` is false a fresh cache (under 24 h)
/// returns without network; offline failures keep previous results and are
/// written back so startup does not hammer the network.
pub fn check_updates(data_dir: &Path, force: bool) -> UpdateCache {
    check_updates_with(data_dir, force, &mut |_kind, entry| {
        let url = entry
            .update_url
            .as_deref()
            .ok_or("No upstream release feed is pinned for this runtime")?;
        fetch_latest(url)
    })
}

pub fn check_updates_with(
    data_dir: &Path,
    force: bool,
    fetcher: &mut dyn FnMut(Kind, &Entry) -> Result<String, String>,
) -> UpdateCache {
    let mut cache = read_update_cache(data_dir).unwrap_or_default();
    let now = now_ms();
    if !force && cache.is_fresh(now) {
        return cache;
    }
    let manifest = match manifest() {
        Ok(manifest) => manifest,
        Err(error) => {
            cache.checked_at = now;
            cache.errors.insert("runtime-lock".into(), error);
            let _ = write_update_cache(data_dir, &cache);
            return cache;
        }
    };
    for kind in Kind::ALL {
        let Some(entry) = manifest.entry(kind) else {
            continue;
        };
        if entry.update_url.is_none() {
            continue;
        }
        match fetcher(kind, entry) {
            Ok(version) => {
                if Version::parse(&version).is_err() {
                    cache.errors.insert(
                        kind.id().into(),
                        "Update feed returned an invalid version".into(),
                    );
                } else {
                    cache.latest.insert(kind.id().into(), version);
                    cache.errors.remove(kind.id());
                }
            }
            Err(error) => {
                cache.errors.insert(kind.id().into(), error);
            }
        }
    }
    cache.checked_at = now;
    let _ = write_update_cache(data_dir, &cache);
    cache
}

fn fetch_latest(url: &str) -> Result<String, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(8))
        .timeout_read(Duration::from_secs(15))
        .timeout(CHECK_TIMEOUT)
        .build();
    let response = agent
        .get(url)
        .set("User-Agent", "NativeCode-Runtimes/1")
        .set("Accept", "application/vnd.github+json")
        .set("Accept-Encoding", "identity")
        .call()
        .map_err(|error| match error {
            ureq::Error::Status(code, _) => format!("Update check failed (HTTP {code})"),
            ureq::Error::Transport(error) => format!(
                "Offline or network unavailable: {}",
                error.message().unwrap_or("connection failed")
            ),
        })?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(MAX_UPDATE_REPLY + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Update check interrupted: {e}"))?;
    if bytes.len() as u64 > MAX_UPDATE_REPLY {
        return Err("Update feed response is too large".into());
    }
    let value: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("Invalid update feed: {e}"))?;
    let tag = value["tag_name"]
        .as_str()
        .ok_or("Update feed returned no release tag")?;
    parse_version(tag).ok_or_else(|| format!("Update feed returned an invalid version tag: {tag}"))
}

pub fn parse_version(text: &str) -> Option<String> {
    regex::Regex::new(r"\d+\.\d+\.\d+")
        .ok()?
        .find(text)
        .map(|m| m.as_str().to_owned())
}

/// True when the installed managed version is older than the pinned manifest.
pub fn update_available(installed: &InstalledRuntime, entry: &Entry) -> bool {
    match (
        Version::parse(&installed.version),
        Version::parse(&entry.version),
    ) {
        (Ok(current), Ok(pinned)) => pinned > current,
        _ => false,
    }
}

/// True when the daily upstream check saw a newer release than the verified pin.
pub fn upstream_newer(latest: Option<&str>, entry: &Entry) -> bool {
    match (latest, Version::parse(&entry.version)) {
        (Some(latest), Ok(pinned)) => Version::parse(latest).is_ok_and(|v| v > pinned),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::Write,
        net::TcpListener,
        thread::{self, JoinHandle},
    };

    fn serve(body: Vec<u8>) -> (String, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut chunk = [0u8; 512];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                let read = stream.read(&mut chunk).unwrap_or(0);
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&chunk[..read]);
            }
            let headers = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(headers.as_bytes());
            let _ = stream.write_all(&body);
        });
        (format!("http://{address}/artifact"), handle)
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = Crc::new();
        crc.update(data);
        crc.sum()
    }

    fn make_zip(entries: &[(&str, &[u8], Option<u32>)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data, mode) in entries {
            let compressed = {
                let mut encoder =
                    flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                encoder.write_all(data).unwrap();
                encoder.finish().unwrap()
            };
            let crc = crc32(data);
            let offset = out.len() as u32;
            let name_bytes = name.as_bytes();
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&8u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(&compressed);

            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&((3u16 << 8) | 20).to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&8u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&(mode.unwrap_or(0o100755) << 16).to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name_bytes);
        }
        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    fn entry_for(url: &str, version: &str, bytes: &[u8], entry: Option<&str>) -> Entry {
        Entry {
            version: version.into(),
            url: url.into(),
            sha256: sha256_hex(bytes),
            size: bytes.len() as u64,
            archive: ArchiveFormat::Zip,
            entry: entry.map(str::to_owned),
            update_url: None,
        }
    }

    #[test]
    fn embedded_lock_is_valid_and_hashes_are_well_formed() {
        let manifest = manifest().unwrap();
        assert!(manifest.entry_for("windows-x64", Kind::Claude).is_some());
        let platforms = manifest.platforms.get("windows-x64").unwrap();
        for id in ["claude", "codex", "opencode", "pi", "omp"] {
            assert!(platforms.contains_key(id), "missing {id}");
        }
        let entry = manifest.entry_for("windows-x64", Kind::Codex).unwrap();
        assert_eq!(entry.version, "0.180.0");
        assert!(entry.url.starts_with("https://github.com/"));
        assert_eq!(entry.sha256.len(), 64);
        assert!(manifest.entry_for("linux-x64", Kind::Claude).is_none());
    }

    #[test]
    fn downloads_verifies_and_extracts_a_zip_with_progress() {
        let dir = tempfile::tempdir().unwrap();
        let body = make_zip(&[
            ("fake.exe", b"hello-runtime", None),
            ("assets/data.txt", b"data", None),
        ]);
        let (url, server) = serve(body.clone());
        let entry = entry_for(&url, "1.2.3", &body, Some("fake.exe"));
        let mut events = Vec::new();
        let installed = install_entry(dir.path(), Kind::Pi, &entry, &mut |event| {
            events.push(event)
        })
        .unwrap();
        server.join().unwrap();
        assert_eq!(installed.version, "1.2.3");
        assert_eq!(
            installed.path.file_name().unwrap().to_string_lossy(),
            executable_name(Kind::Pi)
        );
        assert_eq!(fs::read(&installed.path).unwrap(), b"hello-runtime");
        assert!(installed.root.join("assets/data.txt").is_file());
        assert!(events.iter().any(|e| matches!(e, InstallEvent::Verifying)));
        assert!(events.iter().any(|e| matches!(e, InstallEvent::Extracting)));
        assert!(events.iter().any(|e| matches!(
            e,
            InstallEvent::Downloading { total: Some(total), .. } if *total == body.len() as u64
        )));
        let scanned = installed_at(dir.path(), Kind::Pi).unwrap();
        assert_eq!(scanned.version, "1.2.3");
        assert_eq!(scanned.path, installed.path);
    }

    #[test]
    fn rejects_a_download_with_the_wrong_sha256_and_leaves_no_version() {
        let dir = tempfile::tempdir().unwrap();
        let body = make_zip(&[("fake.exe", b"tampered", None)]);
        let (url, server) = serve(body.clone());
        let mut entry = entry_for(&url, "1.2.3", &body, Some("fake.exe"));
        entry.sha256 = "0".repeat(64);
        let error = install_entry(dir.path(), Kind::Pi, &entry, &mut |_| {}).unwrap_err();
        server.join().unwrap();
        assert!(error.contains("SHA-256"), "{error}");
        assert!(installed_at(dir.path(), Kind::Pi).is_none());
        let leftovers: Vec<_> = fs::read_dir(dir.path().join("pi"))
            .unwrap()
            .flatten()
            .collect();
        assert!(
            leftovers.is_empty(),
            "staging must be cleaned up: {leftovers:?}"
        );
    }

    #[test]
    fn rejects_path_traversal_and_symlinks_in_a_zip() {
        let dir = tempfile::tempdir().unwrap();
        let body = make_zip(&[("../escape.txt", b"owned", None), ("fake.exe", b"ok", None)]);
        let (url, server) = serve(body.clone());
        let entry = entry_for(&url, "1.2.3", &body, Some("fake.exe"));
        let error = install_entry(dir.path(), Kind::Pi, &entry, &mut |_| {}).unwrap_err();
        server.join().unwrap();
        assert!(error.contains("unsafe path"), "{error}");
        assert!(!dir.path().join("escape.txt").exists());
        assert!(!dir.path().join("pi/escape.txt").exists());

        let body = make_zip(&[("link.exe", b"target", Some(0o120777))]);
        let (url, server) = serve(body.clone());
        let entry = entry_for(&url, "1.2.4", &body, Some("link.exe"));
        let error = install_entry(dir.path(), Kind::Pi, &entry, &mut |_| {}).unwrap_err();
        server.join().unwrap();
        assert!(error.contains("symbolic link"), "{error}");
        assert!(installed_at(dir.path(), Kind::Pi).is_none());
    }

    #[test]
    fn installs_a_raw_executable() {
        let dir = tempfile::tempdir().unwrap();
        let body = b"raw-omp-binary".to_vec();
        let (url, server) = serve(body.clone());
        let mut entry = entry_for(&url, "19.8.11", &body, None);
        entry.archive = ArchiveFormat::Raw;
        let installed = install_entry(dir.path(), Kind::Omp, &entry, &mut |_| {}).unwrap();
        server.join().unwrap();
        assert_eq!(
            installed.path.file_name().unwrap().to_string_lossy(),
            executable_name(Kind::Omp)
        );
        assert_eq!(fs::read(&installed.path).unwrap(), body);
    }

    #[test]
    fn update_replaces_the_previous_version_and_reports_availability() {
        let dir = tempfile::tempdir().unwrap();
        let first = make_zip(&[("fake.exe", b"version-one", None)]);
        let (url, server) = serve(first.clone());
        let v1 = entry_for(&url, "1.0.0", &first, Some("fake.exe"));
        let installed_v1 = install_entry(dir.path(), Kind::Pi, &v1, &mut |_| {}).unwrap();
        server.join().unwrap();
        let second = make_zip(&[("fake.exe", b"version-two", None)]);
        let (url, server) = serve(second.clone());
        let v2 = entry_for(&url, "2.0.0", &second, Some("fake.exe"));
        assert!(update_available(&installed_v1, &v2));
        let installed_v2 = install_entry(dir.path(), Kind::Pi, &v2, &mut |_| {}).unwrap();
        server.join().unwrap();
        assert!(!update_available(&installed_v2, &v2));
        assert_eq!(installed_v2.version, "2.0.0");
        assert_eq!(fs::read(&installed_v2.path).unwrap(), b"version-two");
        let names: Vec<_> = fs::read_dir(dir.path().join("pi"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["2.0.0".to_string()]);
        assert_eq!(installed_at(dir.path(), Kind::Pi).unwrap().version, "2.0.0");
    }

    #[test]
    fn daily_cache_avoids_network_and_keeps_results_when_offline() {
        if platform() != "windows-x64" {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let mut calls = 0;
        let mut fetcher = |_kind: Kind, _entry: &Entry| {
            calls += 1;
            Ok("99.0.0".to_string())
        };
        let cache = check_updates_with(dir.path(), false, &mut fetcher);
        assert_eq!(calls, 5);
        assert_eq!(
            cache.latest.get("claude").map(String::as_str),
            Some("99.0.0")
        );
        // Fresh cache: no network even with a failing fetcher.
        let offline_calls = std::cell::Cell::new(0);
        let mut offline = |_kind: Kind, _entry: &Entry| {
            offline_calls.set(offline_calls.get() + 1);
            Err("Offline or network unavailable".to_string())
        };
        let cached = check_updates_with(dir.path(), false, &mut offline);
        assert_eq!(offline_calls.get(), 0);
        assert!(!cached.offline());
        // Forced check while offline preserves the previous latest versions.
        let forced = check_updates_with(dir.path(), true, &mut offline);
        assert_eq!(offline_calls.get(), 5);
        assert!(forced.offline());
        assert_eq!(
            forced.latest.get("claude").map(String::as_str),
            Some("99.0.0")
        );
        assert!(read_update_cache(dir.path()).unwrap().offline());
    }
}
