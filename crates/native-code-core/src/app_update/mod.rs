//! Native app updates for Native Code. The feed is a versioned JSON document
//! signed with Native Code's own Ed25519 key (prehashed Minisign format); each
//! installer is independently signed and matched against the SHA-256 and size
//! declared by the signed feed. No Tauri feed or key is accepted.
mod install;
#[cfg(test)]
mod tests;

use base64::{engine::general_purpose::STANDARD, Engine};
use minisign_verify::{PublicKey, Signature};
pub use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

pub const APP_ID: &str = "ai.esagra.nativecode";
pub const CHANNEL: &str = "stable";
const RELEASES_URL: &str = "https://github.com/eSagraAI/native-code/releases/latest";
pub const FEED_SCHEMA: u32 = 1;
const MAX_FEED: u64 = 2 * 1024 * 1024;
const MAX_PACKAGE: u64 = 1024 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PackageKind {
    App,
    Appimage,
    Deb,
    Rpm,
    Nsis,
    /// Unpacked by hand on Linux, or a Mac app without a Developer ID: it hears
    /// about new versions, but nothing replaces it.
    Tarball,
}

impl PackageKind {
    pub fn suffix(self) -> &'static str {
        match self {
            Self::App => "app",
            Self::Appimage => "appimage",
            Self::Deb => "deb",
            Self::Rpm => "rpm",
            Self::Nsis => "nsis",
            Self::Tarball => "tarball",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Installation {
    pub kind: PackageKind,
    pub path: PathBuf,
}

impl Installation {
    pub fn detect() -> Result<Self, String> {
        let executable = std::env::current_exe().map_err(|e| e.to_string())?;
        #[cfg(target_os = "macos")]
        {
            let app = executable
                .ancestors()
                .nth(3)
                .ok_or("Cannot locate the app bundle")?;
            let plist = std::fs::read_to_string(app.join("Contents/Info.plist"))
                .map_err(|_| "Updates require an installed Native Code app bundle")?;
            if !plist.contains(&format!("<string>{APP_ID}</string>")) {
                return Err("This is not a Native Code bundle".into());
            }
            if translocated(app) {
                return Err("Move Native Code to the Applications folder and open it from there to get updates".into());
            }
            Ok(Self {
                kind: if install::has_developer_id(app) {
                    PackageKind::App
                } else {
                    PackageKind::Tarball
                },
                path: app.to_path_buf(),
            })
        }
        #[cfg(not(target_os = "macos"))]
        {
            #[cfg(target_os = "linux")]
            if let Some(image) = std::env::var_os("APPIMAGE") {
                let path = PathBuf::from(image);
                if path.is_absolute() && path.is_file() {
                    return Ok(Self {
                        kind: PackageKind::Appimage,
                        path,
                    });
                }
            }
            let marker = executable
                .parent()
                .ok_or("Cannot locate the installation")?
                .join("native-install.json");
            #[derive(Deserialize)]
            struct Marker {
                app_id: String,
                kind: PackageKind,
            }
            let marker: Marker = serde_json::from_slice(
                &std::fs::read(marker)
                    .map_err(|_| "Updates require an installed Native Code package")?,
            )
            .map_err(|e| e.to_string())?;
            let supported = if cfg!(windows) {
                marker.kind == PackageKind::Nsis
            } else {
                matches!(
                    marker.kind,
                    PackageKind::Deb | PackageKind::Rpm | PackageKind::Tarball
                )
            };
            if marker.app_id != APP_ID || !supported {
                return Err("Unsupported native installation".into());
            }
            Ok(Self {
                kind: marker.kind,
                path: executable,
            })
        }
    }

    pub fn target(&self) -> Result<String, String> {
        let os = match std::env::consts::OS {
            "macos" => "darwin",
            "linux" => "linux",
            "windows" => "windows",
            _ => return Err("Updates are unavailable on this platform".into()),
        };
        Ok(format!(
            "{os}-{}-{}",
            std::env::consts::ARCH,
            self.kind.suffix()
        ))
    }
}

/// macOS runs a downloaded app from a read-only copy until the user moves it.
#[cfg(any(target_os = "macos", test))]
fn translocated(app: &Path) -> bool {
    app.components()
        .any(|part| part.as_os_str() == "AppTranslocation")
}

#[derive(Clone, Debug)]
pub struct Config {
    pub endpoint: String,
    pub public_key: String,
    pub current: Version,
}

impl Config {
    pub fn new(endpoint: &str, public_key: &str, current: &str) -> Result<Self, String> {
        let endpoint = endpoint.trim();
        https_url(endpoint)?;
        decode_public_key(public_key)?;
        Ok(Self {
            endpoint: endpoint.into(),
            public_key: public_key.trim().into(),
            current: Version::parse(current).map_err(|e| e.to_string())?,
        })
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Artifact {
    filename: String,
    url: String,
    sha256: String,
    size: u64,
    signature: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u32,
    app_id: String,
    channel: String,
    version: Version,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    notes: String,
    targets: BTreeMap<String, Artifact>,
}

#[derive(Clone, Debug)]
pub struct Update {
    pub version: Version,
    pub notes: String,
    pub published_at: Option<String>,
    pub filename: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub signature: String,
    pub public_key: String,
}

pub struct Download {
    _directory: tempfile::TempDir,
    path: PathBuf,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Installed {
    Relaunch(PathBuf),
    InstallerStarted,
}

/// Launch after the old process has completed its normal persistence/shutdown
/// hooks. Values are positional arguments, never interpolated into shell code.
pub fn schedule_relaunch(executable: &Path) -> Result<(), String> {
    if !executable.is_file() {
        return Err("The updated executable could not be found".into());
    }
    #[cfg(unix)]
    {
        use std::{
            os::unix::process::CommandExt,
            process::{Command, Stdio},
        };
        #[cfg(target_os = "macos")]
        let (script, path) = (
            "pid=$1; app=$2; shift 2; while kill -0 \"$pid\" 2>/dev/null; do sleep 0.1; done; exec /usr/bin/open -n \"$app\" --args \"$@\"",
            executable
                .ancestors()
                .nth(3)
                .ok_or("Cannot locate the updated app bundle")?,
        );
        #[cfg(not(target_os = "macos"))]
        let (script, path) = (
            "pid=$1; executable=$2; shift 2; while kill -0 \"$pid\" 2>/dev/null; do sleep 0.1; done; exec \"$executable\" \"$@\"",
            executable,
        );
        let mut command = Command::new("/bin/sh");
        command
            .arg("-c")
            .arg(script)
            .arg("native-code-relaunch")
            .arg(std::process::id().to_string())
            .arg(path)
            .args(std::env::args_os().skip(1))
            .env_remove("APPIMAGE")
            .env_remove("APPDIR")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        command.spawn().map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = executable;
        Err("The native installer is responsible for relaunching this app".into())
    }
}

fn https_url(value: &str) -> Result<(), String> {
    let url = url::Url::parse(value).map_err(|e| e.to_string())?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("Update URLs must use HTTPS without embedded credentials".into());
    }
    Ok(())
}

fn decoded(value: &str) -> Result<String, String> {
    String::from_utf8(STANDARD.decode(value.trim()).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())
}

fn decode_public_key(value: &str) -> Result<PublicKey, String> {
    PublicKey::from_base64(value.trim()).map_err(|e| format!("Invalid update public key: {e}"))
}

fn decode_signature(value: &str) -> Result<Signature, String> {
    let text = decoded(value).map_err(|e| format!("Invalid update signature: {e}"))?;
    Signature::decode(&text).map_err(|e| format!("Invalid update signature: {e}"))
}

fn verify_signature(bytes: &[u8], signature: &str, key: &str) -> Result<(), String> {
    let signature = decode_signature(signature)?;
    // Native Code releases are always prehashed; legacy unhashed signatures
    // are rejected.
    decode_public_key(key)?
        .verify(bytes, &signature, false)
        .map_err(|e| format!("Update signature verification failed: {e}"))
}

fn canonical_json(value: &Value, out: &mut String) -> Result<(), String> {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
        Value::Number(number) => out.push_str(&number.to_string()),
        Value::String(text) => {
            out.push_str(&serde_json::to_string(text).map_err(|e| e.to_string())?)
        }
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                canonical_json(item, out)?;
            }
            out.push(']');
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (index, key) in keys.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(key).map_err(|e| e.to_string())?);
                out.push(':');
                canonical_json(&map[key], out)?;
            }
            out.push('}');
        }
    }
    Ok(())
}

fn canonical_bytes(value: &Value) -> Result<Vec<u8>, String> {
    let mut out = String::new();
    canonical_json(value, &mut out)?;
    Ok(out.into_bytes())
}

fn validate_artifact(artifact: &Artifact) -> Result<(), String> {
    if artifact.filename.is_empty()
        || artifact.filename == "."
        || artifact.filename == ".."
        || Path::new(&artifact.filename)
            .file_name()
            .and_then(|name| name.to_str())
            != Some(artifact.filename.as_str())
    {
        return Err("The update feed contains an invalid package filename".into());
    }
    https_url(&artifact.url)?;
    let url = url::Url::parse(&artifact.url).map_err(|e| e.to_string())?;
    if url.path().rsplit('/').next() != Some(artifact.filename.as_str()) {
        return Err("The update package URL does not match its filename".into());
    }
    if artifact.sha256.len() != 64 || !artifact.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("The update feed contains an invalid SHA-256 digest".into());
    }
    if artifact.size == 0 || artifact.size > MAX_PACKAGE {
        return Err("The update package size is out of range".into());
    }
    decode_signature(&artifact.signature)?;
    Ok(())
}

fn select(manifest: Manifest, config: &Config, target: &str) -> Result<Option<Update>, String> {
    if manifest.schema != FEED_SCHEMA {
        return Err(format!(
            "Unsupported native update feed schema: {}",
            manifest.schema
        ));
    }
    if manifest.app_id != APP_ID || manifest.channel != CHANNEL {
        return Err("The update feed belongs to a different application or release channel".into());
    }
    if manifest.version <= config.current {
        return Ok(None);
    }
    let artifact = manifest
        .targets
        .get(target)
        .cloned()
        .ok_or_else(|| {
            format!(
                "Native Code {} is out, but this installation ({target}) cannot update itself. Download it from {RELEASES_URL}",
                manifest.version
            )
        })?;
    validate_artifact(&artifact)?;
    Ok(Some(Update {
        version: manifest.version,
        notes: manifest.notes,
        published_at: manifest.published_at,
        filename: artifact.filename,
        url: artifact.url,
        sha256: artifact.sha256.to_ascii_lowercase(),
        size: artifact.size,
        signature: artifact.signature,
        public_key: config.public_key.clone(),
    }))
}

pub fn verify_feed(bytes: &[u8], config: &Config, target: &str) -> Result<Option<Update>, String> {
    let mut value: Value =
        serde_json::from_slice(bytes).map_err(|e| format!("Invalid native update feed: {e}"))?;
    let signature = {
        let object = value
            .as_object_mut()
            .ok_or("Invalid native update feed: expected a JSON object")?;
        object
            .remove("signature")
            .and_then(|value| value.as_str().map(str::to_owned))
            .ok_or("Invalid native update feed: missing signature")?
    };
    let canonical = canonical_bytes(&value)?;
    verify_signature(&canonical, &signature, &config.public_key)?;
    let manifest: Manifest =
        serde_json::from_value(value).map_err(|e| format!("Invalid native update feed: {e}"))?;
    select(manifest, config, target)
}

fn request(url: &str) -> Result<ureq::Response, String> {
    https_url(url)?;
    let response = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(60))
        .build()
        .get(url)
        .set("User-Agent", "NativeCode-Updater")
        .set("Accept-Encoding", "identity")
        .call()
        .map_err(|e| e.to_string())?;
    https_url(response.get_url())?;
    Ok(response)
}

pub fn check(config: &Config, installation: &Installation) -> Result<Option<Update>, String> {
    let response = request(&config.endpoint)?;
    if response.status() == 204 {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(MAX_FEED + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_FEED {
        return Err("Native update feed exceeds its size limit".into());
    }
    verify_feed(&bytes, config, &installation.target()?)
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    out
}

impl Update {
    pub fn download(&self, mut progress: impl FnMut(u64, Option<u64>)) -> Result<Download, String> {
        let response = request(&self.url)?;
        if let Some(total) = response
            .header("Content-Length")
            .and_then(|n| n.parse::<u64>().ok())
        {
            if total > MAX_PACKAGE {
                return Err("Update package exceeds its size limit".into());
            }
            if total != self.size {
                return Err(format!(
                    "Update download size does not match the signed feed: expected {} bytes, got {total}",
                    self.size
                ));
            }
        }
        let directory = tempfile::Builder::new()
            .prefix("native-code-update-")
            .tempdir()
            .map_err(|e| e.to_string())?;
        let path = directory.path().join("package");
        let mut file = File::create(&path).map_err(|e| e.to_string())?;
        let mut reader = response.into_reader();
        let mut downloaded = 0u64;
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let n = reader.read(&mut buffer).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            downloaded += n as u64;
            if downloaded > MAX_PACKAGE {
                return Err("Update package exceeds its size limit".into());
            }
            file.write_all(&buffer[..n]).map_err(|e| e.to_string())?;
            progress(downloaded, Some(self.size));
        }
        if downloaded != self.size {
            return Err(format!(
                "Update download size does not match the signed feed: expected {} bytes, got {downloaded}",
                self.size
            ));
        }
        file.sync_all().map_err(|e| e.to_string())?;
        let download = Download {
            _directory: directory,
            path,
        };
        self.verify_file(&download.path)?;
        Ok(download)
    }

    pub fn verify_file(&self, path: &Path) -> Result<(), String> {
        let signature = decode_signature(&self.signature)?;
        let key = decode_public_key(&self.public_key)?;
        let mut verifier = key
            .verify_stream(&signature)
            .map_err(|e| format!("Update signature verification failed: {e}"))?;
        let mut file = File::open(path).map_err(|e| e.to_string())?;
        let mut hasher = Sha256::new();
        let mut total = 0u64;
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            total += n as u64;
            if total > MAX_PACKAGE {
                return Err("Update package exceeds its size limit".into());
            }
            hasher.update(&buffer[..n]);
            verifier.update(&buffer[..n]);
        }
        if total != self.size {
            return Err(format!(
                "Update package size mismatch: expected {} bytes, got {total}",
                self.size
            ));
        }
        let digest = hex(&hasher.finalize());
        if digest != self.sha256 {
            return Err(format!(
                "Update package SHA-256 mismatch: expected {}, got {digest}",
                self.sha256
            ));
        }
        verifier
            .finalize()
            .map_err(|e| format!("Update signature verification failed: {e}"))
    }

    pub fn install(
        &self,
        download: Download,
        installation: &Installation,
    ) -> Result<Installed, String> {
        // Reverify immediately before installation, including cached downloads.
        self.verify_file(&download.path)?;
        install::install(self, download, installation)
    }
}
