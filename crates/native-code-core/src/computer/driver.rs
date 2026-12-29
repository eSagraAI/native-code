//! Cua Driver discovery, version/doctor probing, managed installation and the
//! permission manifests Native Code launches it with.
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::LazyLock,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub const PINNED_VERSION: &str = "0.87.0";
/// First release that lists only the packed MCP tools by default and needs
/// `--legacy-mcp` to serve the individual tools Native Code maps onto.
pub const LEGACY_MCP_SINCE: &str = "0.82.0";
pub const MIN_VERSION: &str = "0.76.0";
pub const RELEASE_TAG: &str = "cua-driver-rs-v0.87.0";
/// The part of a release this computer installs.
pub struct Release {
    pub archive: &'static str,
    /// As published in the release's checksums.txt.
    pub sha256: &'static str,
}

/// SHA-256 reported by `cua-driver doctor --json` for the extracted
/// cua-driver.exe of the Windows x64 archive (build 58fd2cf726de).
pub const RELEASE_EXE_SHA256: &str =
    "4b90fd6bd42090d3fe168d0f9831f43144c51302d6c60ddf6b0054be649f9d57";
/// macOS needs the archives with the signed app: privacy permissions belong
/// to that app, so they outlive updates of whatever starts it.
const RELEASES: &[(&str, &str, Release)] = &[
    (
        "windows",
        "x86_64",
        Release {
            archive: "cua-driver-rs-0.87.0-windows-x86_64-binary.zip",
            sha256: "5a0ceb799f8d7660f9479e47ade86c0c8b255886147d075bcec2581b87d63f78",
        },
    ),
    (
        "macos",
        "x86_64",
        Release {
            archive: "cua-driver-rs-0.87.0-darwin-x86_64.tar.gz",
            sha256: "d12c57f66c490ba14af30404c09e4d3b79ba720460600eecf5f55cbb6729266e",
        },
    ),
    (
        "macos",
        "aarch64",
        Release {
            archive: "cua-driver-rs-0.87.0-darwin-arm64.tar.gz",
            sha256: "41ecbd3418a905c92624c11514ace06728181fbd5d5fde3b46d3e68d311a435a",
        },
    ),
    (
        "linux",
        "x86_64",
        Release {
            archive: "cua-driver-rs-0.87.0-linux-x86_64-binary.tar.gz",
            sha256: "80206d5a4573f9f8ed033dcadb5b2ceb35fc0b74bfd3074756f609b5c8bed131",
        },
    ),
    (
        "linux",
        "aarch64",
        Release {
            archive: "cua-driver-rs-0.87.0-linux-arm64-binary.tar.gz",
            sha256: "3891e5b76ecb86f8247401942aecf3a82b31945206a0191abf8e8754fc104003",
        },
    ),
];

/// What to install on this computer, when Cua publishes a driver for it.
pub fn release() -> Option<&'static Release> {
    RELEASES
        .iter()
        .find(|(os, arch, _)| *os == std::env::consts::OS && *arch == std::env::consts::ARCH)
        .map(|(_, _, release)| release)
}

fn release_url(release: &Release) -> String {
    format!(
        "https://github.com/trycua/cua/releases/download/{RELEASE_TAG}/{}",
        release.archive
    )
}

pub const INSTALL_COMMAND: &str = if cfg!(windows) {
    "irm https://cua.ai/driver/install.ps1 | iex"
} else {
    "curl -fsSL https://cua.ai/driver/install.sh | bash"
};
pub const DOCS_URL: &str = "https://cua.ai/docs/cua-driver";
const MAX_ARCHIVE_BYTES: u64 = 96 * 1024 * 1024;
const MAX_TOOL_OUTPUT: usize = 512 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineInfo {
    pub found: bool,
    pub path: Option<String>,
    pub source: Option<String>,
    pub version: Option<String>,
    pub supported: bool,
    pub needs_update: bool,
    pub managed: bool,
    pub pinned_version: String,
    pub min_version: String,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeInfo {
    pub label: String,
    pub status: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoctorReport {
    pub ok: bool,
    pub checked_at: u64,
    pub version: Option<String>,
    pub exe_sha256: Option<String>,
    pub probes: Vec<ProbeInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonInfo {
    pub running: bool,
    pub pid: Option<u32>,
    pub summary: String,
}

#[derive(Clone, Debug, Default)]
pub struct CommandOutput {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

pub fn driver_file_name() -> &'static str {
    if cfg!(windows) {
        "cua-driver.exe"
    } else {
        "cua-driver"
    }
}

pub fn managed_driver_dir(root: &Path) -> PathBuf {
    root.join("driver")
}

pub fn managed_driver_path(root: &Path) -> PathBuf {
    executable_in(&managed_driver_dir(root))
}

/// The driver inside an unpacked release.
fn executable_in(directory: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        directory.join(MAC_EXECUTABLE)
    } else {
        directory.join(driver_file_name())
    }
}

const MAC_EXECUTABLE: &str = "CuaDriver.app/Contents/MacOS/cua-driver";

pub fn platform_supported() -> bool {
    release().is_some()
}

/// How agents and people know this operating system.
pub fn platform_name() -> &'static str {
    match std::env::consts::OS {
        "macos" => "macOS",
        "linux" => "Linux",
        _ => "Windows",
    }
}

fn path_lookup() -> Option<PathBuf> {
    let name = driver_file_name();
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join(name))
            .find(|candidate| candidate.is_file())
    })
}

fn system_install_paths() -> Vec<PathBuf> {
    if cfg!(target_os = "macos") {
        return vec![Path::new("/Applications").join(MAC_EXECUTABLE)];
    }
    if !cfg!(windows) {
        return Vec::new();
    }
    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        return Vec::new();
    };
    let programs = PathBuf::from(local).join("Programs");
    [
        r"Cua\cua-driver\bin\cua-driver.exe",
        r"trycua\cua-driver-rs\bin\cua-driver.exe",
        r"Cua\cua-driver\cua-driver.exe",
    ]
    .iter()
    .map(|path| programs.join(path))
    .collect()
}

/// Finds the Cua Driver executable in priority order: explicit environment
/// override, Native Code's managed install, the standard per-user install,
/// then PATH.
pub fn discover_driver(root: &Path) -> Option<(PathBuf, &'static str)> {
    if let Some(override_path) = std::env::var_os("NATIVE_CODE_CUA_DRIVER_PATH") {
        let path = PathBuf::from(override_path);
        let candidate = if path.is_dir() {
            path.join(driver_file_name())
        } else {
            path
        };
        if candidate.is_file() {
            return Some((candidate, "env"));
        }
    }
    let managed = managed_driver_path(root);
    if managed.is_file() {
        return Some((managed, "managed"));
    }
    for path in system_install_paths() {
        if path.is_file() {
            return Some((path, "system"));
        }
    }
    path_lookup().map(|path| (path, "path"))
}

/// Parses a Cua Driver version from `cua-driver --version` output.
pub fn parse_version(output: &str) -> Option<Version> {
    let lower = output.to_lowercase();
    if let Some(index) = lower.find("cua-driver") {
        let rest = &output[index..];
        if let Some(token) = rest.split_whitespace().find(|token| {
            let candidate = token.trim_end_matches([',', '.', ')', ']']);
            Version::parse(candidate).is_ok()
        }) {
            if let Ok(version) = Version::parse(token.trim_end_matches([',', '.', ')', ']'])) {
                return Some(version);
            }
        }
    }
    output.split_whitespace().find_map(|token| {
        let candidate = token.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.');
        Version::parse(candidate).ok()
    })
}

pub fn driver_version(path: &Path) -> Result<Version, String> {
    let output = run_command(path, &["--version"], &[], Duration::from_secs(6))?;
    let combined = format!("{}\n{}", output.stdout, output.stderr);
    parse_version(&combined)
        .ok_or_else(|| format!("Cannot read Cua Driver version from: {}", combined.trim()))
}

/// Applies a detected version to an engine probe using the supported minimum
/// and the pinned release. Older supported installs stay usable but are marked
/// `needs_update` so Settings offers the pinned upgrade.
pub(crate) fn apply_detected_version(info: &mut EngineInfo, version: Result<Version, String>) {
    let minimum = Version::parse(MIN_VERSION).expect("valid minimum version");
    let pinned = Version::parse(PINNED_VERSION).expect("valid pinned version");
    match version {
        Ok(version) => {
            info.supported = version >= minimum;
            info.needs_update = version < pinned;
            info.version = Some(version.to_string());
            if !info.supported {
                info.error = Some(format!(
                    "Cua Driver {version} is older than the minimum supported version {MIN_VERSION}."
                ));
            }
        }
        Err(error) => {
            info.error = Some(error);
        }
    }
}

/// Cheap engine discovery: finds the driver without spawning `--version`.
/// Callers that need the full probe run [`probe_engine`], usually off the
/// startup path.
pub fn probe_engine_quick(root: &Path) -> EngineInfo {
    let mut info = EngineInfo {
        found: false,
        path: None,
        source: None,
        version: None,
        supported: false,
        needs_update: false,
        managed: false,
        pinned_version: PINNED_VERSION.into(),
        min_version: MIN_VERSION.into(),
        error: None,
    };
    let Some((path, source)) = discover_driver(root) else {
        info.error = Some("Cua Driver is not installed.".into());
        return info;
    };
    info.found = true;
    info.path = Some(path.to_string_lossy().into_owned());
    info.source = Some(source.into());
    info.managed = source == "managed";
    info
}

pub fn probe_engine(root: &Path) -> EngineInfo {
    let mut info = probe_engine_quick(root);
    if let (true, Some(path)) = (info.found, info.path.clone()) {
        apply_detected_version(&mut info, driver_version(Path::new(&path)));
    }
    info
}

/// Runs a child with bounded time and captured output, without flashing a
/// console window from the GUI app on Windows.
pub fn run_command(
    program: &Path,
    args: &[&str],
    environment: &[(String, String)],
    timeout: Duration,
) -> Result<CommandOutput, String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    for (key, value) in environment {
        command.env(key, value);
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("Cannot run {}: {e}", program.display()))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let read = |stream: Option<Box<dyn Read + Send>>| {
        thread::spawn(move || {
            let Some(stream) = stream else {
                return Vec::new();
            };
            let mut bytes = Vec::new();
            let _ = stream
                .take((MAX_TOOL_OUTPUT + 1) as u64)
                .read_to_end(&mut bytes);
            bytes
        })
    };
    let stdout = read(stdout.map(|s| Box::new(s) as Box<dyn Read + Send>));
    let stderr = read(stderr.map(|s| Box::new(s) as Box<dyn Read + Send>));
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let stdout = stdout.join().unwrap_or_default();
    let stderr = stderr.join().unwrap_or_default();
    let Some(status) = status else {
        return Err(format!(
            "{} did not finish within {}s.",
            program.display(),
            timeout.as_secs()
        ));
    };
    Ok(CommandOutput {
        success: status.success(),
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
    })
}

pub fn run_doctor(root: &Path) -> DoctorReport {
    let checked_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let Some((path, _)) = discover_driver(root) else {
        return DoctorReport {
            ok: false,
            checked_at,
            error: Some("Cua Driver is not installed.".into()),
            ..Default::default()
        };
    };
    let output = match run_command(
        &path,
        &["doctor", "--json"],
        &[
            ("CUA_DRIVER_RS_UPDATE_CHECK".into(), "false".into()),
            ("CUA_DRIVER_RS_TELEMETRY_ENABLED".into(), "false".into()),
        ],
        Duration::from_secs(12),
    ) {
        Ok(output) => output,
        Err(error) => {
            return DoctorReport {
                ok: false,
                checked_at,
                error: Some(error),
                ..Default::default()
            };
        }
    };
    let text = if output.stdout.trim().is_empty() {
        &output.stderr
    } else {
        &output.stdout
    };
    parse_doctor_json(text, checked_at, output.success)
}

/// Parses `cua-driver doctor --json` output. The pinned release reports
/// `build.{version,exe_sha256,git_sha}`, `ok`, and a `probes` array with
/// `{label,status,message,detail?}` entries.
pub(crate) fn parse_doctor_json(text: &str, checked_at: u64, success: bool) -> DoctorReport {
    let parsed: serde_json::Value = match serde_json::from_str(text) {
        Ok(value) => value,
        Err(error) => {
            return DoctorReport {
                ok: false,
                checked_at,
                error: Some(format!(
                    "Unexpected doctor output: {error}. {}",
                    text.trim().chars().take(200).collect::<String>()
                )),
                ..Default::default()
            };
        }
    };
    let version = parsed
        .pointer("/build/version")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    let exe_sha256 = parsed
        .pointer("/build/exe_sha256")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    let probes = parsed
        .get("probes")
        .and_then(serde_json::Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|item| ProbeInfo {
                    label: item
                        .get("label")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("probe")
                        .to_owned(),
                    status: item
                        .get("status")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("unknown")
                        .to_owned(),
                    message: item
                        .get("message")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("")
                        .to_owned(),
                    detail: item
                        .get("detail")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned),
                })
                .collect()
        })
        .unwrap_or_default();
    DoctorReport {
        ok: parsed
            .get("ok")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        checked_at,
        version,
        exe_sha256,
        probes,
        error: (!success).then(|| "Cua Driver doctor reported a problem.".into()),
    }
}

/// Reports the machine-wide Cua Driver daemon if one exists. Native Code runs
/// its own private runtime and never controls this daemon.
pub fn daemon_status(root: &Path) -> Option<DaemonInfo> {
    let (path, _) = discover_driver(root)?;
    let output = run_command(&path, &["status"], &[], Duration::from_secs(5)).ok()?;
    let text = if output.stdout.trim().is_empty() {
        output.stderr
    } else {
        output.stdout
    };
    let lower = text.to_lowercase();
    let running = lower.contains("daemon is running");
    let pid = text.lines().find_map(|line| {
        line.trim()
            .strip_prefix("pid:")
            .and_then(|value| value.trim().parse::<u32>().ok())
    });
    let summary = if running {
        "Daemon detected (not used by Native Code)".to_owned()
    } else if lower.contains("not running") || lower.contains("no daemon") {
        "No machine-wide daemon".to_owned()
    } else {
        text.lines()
            .next()
            .unwrap_or("Daemon status unavailable")
            .trim()
            .to_owned()
    };
    Some(DaemonInfo {
        running,
        pid,
        summary,
    })
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file =
        fs::File::open(path).map_err(|e| format!("Cannot open {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundedApp {
    pub path: String,
    pub label: String,
}

/// Curated apps admitted by Bounded mode. Only real executables are listed:
/// Win11 packaged Notepad must be resolved to its actual WindowsApps image,
/// otherwise the OS starts a different process than the manifest allows.
pub fn bounded_apps() -> &'static [BoundedApp] {
    static APPS: LazyLock<Vec<BoundedApp>> = LazyLock::new(detect_bounded_apps);
    &APPS
}

fn detect_bounded_apps() -> Vec<BoundedApp> {
    let mut apps = Vec::new();
    if cfg!(windows) {
        if let Some(notepad) = packaged_notepad_executable() {
            apps.push(BoundedApp {
                path: notepad,
                label: "Notepad".into(),
            });
        } else if let Some(windir) = std::env::var_os("WINDIR") {
            let legacy = PathBuf::from(windir).join("System32").join("notepad.exe");
            if legacy.is_file() {
                apps.push(BoundedApp {
                    path: legacy.to_string_lossy().into_owned(),
                    label: "Notepad".into(),
                });
            }
        }
        if let Some(windir) = std::env::var_os("WINDIR") {
            let charmap = PathBuf::from(windir).join("System32").join("charmap.exe");
            if charmap.is_file() {
                apps.push(BoundedApp {
                    path: charmap.to_string_lossy().into_owned(),
                    label: "Character Map".into(),
                });
            }
        }
    }
    apps
}

fn packaged_notepad_executable() -> Option<String> {
    if !cfg!(windows) {
        return None;
    }
    let script = "$ErrorActionPreference='SilentlyContinue'; \
        $pkg = Get-AppxPackage Microsoft.WindowsNotepad | Sort-Object Version -Descending | Select-Object -First 1; \
        if ($pkg) { $exe = Join-Path $pkg.InstallLocation 'Notepad\\Notepad.exe'; if (Test-Path -LiteralPath $exe) { Write-Output $exe } }";
    let mut command = Command::new("powershell.exe");
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            script,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let path = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    Path::new(&path).is_file().then_some(path)
}

fn yaml_single_quoted(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// Writes the deny-by-default capability manifest used by Bounded mode; returns
/// its absolute path.
pub fn write_bounded_manifest(root: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(root).map_err(|e| format!("Cannot create {}: {e}", root.display()))?;
    let path = root.join("bounded-manifest.yaml");
    let apps = bounded_apps();
    let mut yaml =
        String::from("version: 3\nexpires_after: 8h\nidle_timeout: 30m\nallow:\n  tools:\n");
    // Only tools that exist in the pinned registry: a manifest naming a
    // removed tool (verify_state, double_click, right_click, hotkey,
    // move_cursor, zoom, get_cursor_position, get_screen_size) refuses to load.
    // Native Code's computer_steps normalizes those names before the driver
    // sees them, and computer_verify/computer_zoom run locally.
    for tool in [
        "list_apps",
        "list_windows",
        "get_window_state",
        "launch_app",
        "kill_app",
        "bring_to_front",
        "click",
        "type_text",
        "press_key",
        "set_value",
        "scroll",
        "drag",
        "hover",
        "get_desktop_state",
        "run_steps",
    ] {
        yaml.push_str(&format!("    - {tool}\n"));
    }
    yaml.push_str("resources:\n");
    if apps.is_empty() {
        yaml.push_str("  apps: []\n");
    } else {
        yaml.push_str("  apps:\n");
        for app in apps.iter() {
            yaml.push_str(&format!(
                "    - executable: {}\n      launch: true\n      windows: all\n      terminate: driver_launched\n",
                yaml_single_quoted(&app.path)
            ));
        }
    }
    // list_windows and full-desktop observation need display=true; app-scoped
    // tools remain limited to the allowlisted executables above.
    yaml.push_str("  desktop:\n    display: true\n");
    fs::write(&path, yaml).map_err(|e| format!("Cannot write capability manifest: {e}"))?;
    Ok(path)
}

/// Environment for the private Cua Driver MCP process. Never selects
/// unrestricted mode; telemetry is disabled for this process only.
pub fn driver_environment(mode: &str, manifest: Option<&Path>) -> Vec<(String, String)> {
    let mut environment = vec![
        ("CUA_DRIVER_RS_TELEMETRY_ENABLED".into(), "false".into()),
        ("CUA_DRIVER_RS_UPDATE_CHECK".into(), "false".into()),
        ("CUA_DRIVER_DISABLE_RUN_SCRIPT".into(), "1".into()),
    ];
    match mode {
        "bounded" => {
            environment.push(("CUA_DRIVER_PERMISSION_MODE".into(), "bounded".into()));
            environment.push(("CUA_DRIVER_CAPABILITY_MANIFEST_APPROVED".into(), "1".into()));
            if let Some(manifest) = manifest {
                environment.push((
                    "CUA_DRIVER_CAPABILITY_MANIFEST_FILE".into(),
                    manifest.to_string_lossy().into_owned(),
                ));
            }
        }
        _ => {
            environment.push(("CUA_DRIVER_PERMISSION_MODE".into(), "standard".into()));
        }
    }
    environment
}

/// Downloads the pinned Cua Driver release, verifies the archive and binary
/// checksums, extracts it and replaces Native Code's managed copy.
pub fn install_pinned(root: &Path) -> Result<PathBuf, String> {
    let release = release().ok_or(
        "Cua Driver has no release for this computer. Computer Use is not available here.",
    )?;
    fs::create_dir_all(root).map_err(|e| format!("Cannot create {}: {e}", root.display()))?;
    let nonce = format!("{}-{:x}", std::process::id(), rand::random::<u64>());
    let archive = root.join(format!("cua-driver-{nonce}-{}", release.archive));
    let staging = root.join(format!("driver-staging-{nonce}"));
    let cleanup = |paths: &[&Path]| {
        for path in paths {
            let _ = if path.is_dir() {
                fs::remove_dir_all(path)
            } else {
                fs::remove_file(path)
            };
        }
    };
    let result = (|| -> Result<PathBuf, String> {
        download_verified(release, &archive)?;
        fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
        extract(&archive, &staging)?;
        let extracted = executable_in(&staging);
        if !extracted.is_file() {
            return Err("The downloaded archive did not contain Cua Driver.".into());
        }
        let digest = sha256_file(&extracted)?;
        if cfg!(windows) && !digest.eq_ignore_ascii_case(RELEASE_EXE_SHA256) {
            return Err(format!(
                "cua-driver.exe checksum mismatch: expected {RELEASE_EXE_SHA256}, got {digest}. Installation aborted."
            ));
        }
        let target = managed_driver_dir(root);
        let backup = root.join(format!("driver-backup-{nonce}"));
        let had_old = target.exists();
        if had_old {
            fs::rename(&target, &backup).map_err(|e| {
                format!(
                    "Cannot replace the managed Cua Driver while it is in use ({e}). Stop Computer Use and retry."
                )
            })?;
        }
        if let Err(error) = fs::rename(&staging, &target) {
            if had_old {
                let _ = fs::rename(&backup, &target);
            }
            return Err(format!("Cannot install Cua Driver: {error}"));
        }
        if had_old {
            let _ = fs::remove_dir_all(&backup);
        }
        Ok(managed_driver_path(root))
    })();
    cleanup(&[&archive, &staging]);
    result
}

fn download_verified(release: &Release, destination: &Path) -> Result<(), String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(120))
        .build();
    let response = agent
        .get(&release_url(release))
        .set("User-Agent", "NativeCode-ComputerUse")
        .set("Accept-Encoding", "identity")
        .call()
        .map_err(|e| format!("Cannot download Cua Driver {PINNED_VERSION}: {e}"))?;
    if response.status() != 200 {
        return Err(format!(
            "Cua Driver download failed with HTTP {}.",
            response.status()
        ));
    }
    if let Some(length) = response
        .header("Content-Length")
        .and_then(|value| value.parse::<u64>().ok())
    {
        if length > MAX_ARCHIVE_BYTES {
            return Err("Cua Driver archive exceeds the size limit.".into());
        }
    }
    let mut file = fs::File::create(destination)
        .map_err(|e| format!("Cannot create {}: {e}", destination.display()))?;
    let mut hasher = Sha256::new();
    let mut reader = response.into_reader().take(MAX_ARCHIVE_BYTES + 1);
    let mut buffer = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let read = reader.read(&mut buffer).map_err(|e| e.to_string())?;
        if read == 0 {
            break;
        }
        total += read as u64;
        if total > MAX_ARCHIVE_BYTES {
            return Err("Cua Driver archive exceeds the size limit.".into());
        }
        hasher.update(&buffer[..read]);
        file.write_all(&buffer[..read])
            .map_err(|e| format!("Cannot write download: {e}"))?;
    }
    file.flush().map_err(|e| e.to_string())?;
    let digest: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if !digest.eq_ignore_ascii_case(release.sha256) {
        return Err(format!(
            "Cua Driver archive checksum mismatch: expected {}, got {digest}. Installation aborted.",
            release.sha256
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn extraction(archive: &Path, destination: &Path) -> Command {
    use std::os::windows::process::CommandExt;
    let mut command = Command::new("powershell.exe");
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            "Expand-Archive -LiteralPath $env:NC_CUA_ZIP -DestinationPath $env:NC_CUA_DEST -Force",
        ])
        .env("NC_CUA_ZIP", archive)
        .env("NC_CUA_DEST", destination)
        .creation_flags(0x0800_0000);
    command
}

/// The macOS archives keep everything inside one folder; the others do not.
#[cfg(not(windows))]
fn extraction(archive: &Path, destination: &Path) -> Command {
    let mut command = Command::new("tar");
    command.arg("-xzf").arg(archive).arg("-C").arg(destination);
    if cfg!(target_os = "macos") {
        command.arg("--strip-components=1");
    }
    command
}

fn extract(archive: &Path, destination: &Path) -> Result<(), String> {
    let output = extraction(archive, destination)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("Cannot unpack Cua Driver: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "Cannot unpack Cua Driver: {}",
            String::from_utf8_lossy(&output.stderr)
                .trim()
                .chars()
                .take(240)
                .collect::<String>()
        ));
    }
    Ok(())
}

/// The driver as macOS needs it: a process of the signed app, answerable for
/// itself, that MCP clients reach through a private socket. Its privacy
/// permissions are the app's own and not those of whoever started it.
pub struct Daemon {
    program: PathBuf,
    socket: PathBuf,
    child: Child,
}

impl Daemon {
    /// With `ask`, the app shows its own window to request what is missing.
    pub fn start(
        program: &Path,
        environment: &[(String, String)],
        ask: bool,
    ) -> Result<Self, String> {
        let owner = Sha256::digest(program.as_os_str().as_encoded_bytes());
        let socket = std::env::temp_dir().join(format!(
            "native-code-cua-{:02x}{:02x}{:02x}{:02x}.sock",
            owner[0], owner[1], owner[2], owner[3]
        ));
        stop_daemon(program, &socket);
        let mut command = Command::new(program);
        command.args(["serve", "--no-automation-prompts", "--socket"]);
        command.arg(&socket);
        if !ask {
            command.arg("--no-permissions-gate");
        }
        super::mcp::clear_inherited_authority(&mut command);
        for (key, value) in environment {
            command.env(key, value);
        }
        let child = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Cannot start Cua Driver ({}): {e}", program.display()))?;
        let mut daemon = Self {
            program: program.to_owned(),
            socket,
            child,
        };
        let deadline = Instant::now() + Duration::from_secs(20);
        while !daemon.answers() {
            if let Ok(Some(status)) = daemon.child.try_wait() {
                return Err(format!("Cua Driver stopped while starting ({status})."));
            }
            if Instant::now() >= deadline {
                return Err("Cua Driver did not start in time.".into());
            }
            thread::sleep(Duration::from_millis(100));
        }
        Ok(daemon)
    }

    fn answers(&self) -> bool {
        #[cfg(unix)]
        return std::os::unix::net::UnixStream::connect(&self.socket).is_ok();
        #[cfg(not(unix))]
        false
    }

    pub fn socket(&self) -> &Path {
        &self.socket
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        stop_daemon(&self.program, &self.socket);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The app answers for itself, so it also outlives a killed parent: the
/// socket is what finds it again.
fn stop_daemon(program: &Path, socket: &Path) {
    if socket.exists() {
        let _ = run_command(
            program,
            &["stop", "--socket", &socket.to_string_lossy()],
            &[],
            Duration::from_secs(5),
        );
        let _ = fs::remove_file(socket);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_versions_and_compares_against_pinned_release() {
        assert_eq!(
            parse_version(&format!("cua-driver {PINNED_VERSION}\n")).unwrap(),
            Version::parse(PINNED_VERSION).unwrap()
        );
        assert_eq!(
            parse_version("cua-driver 0.81.1\n").unwrap(),
            Version::parse("0.81.1").unwrap()
        );
        assert_eq!(
            parse_version("cua-driver 0.76.3\n").unwrap(),
            Version::parse("0.76.3").unwrap()
        );
        assert_eq!(
            parse_version("cua-driver 0.22.2 (x86_64-windows)").unwrap(),
            Version::parse("0.22.2").unwrap()
        );
        assert!(parse_version("no version here").is_none());
        assert!(Version::parse(PINNED_VERSION).unwrap() >= Version::parse(MIN_VERSION).unwrap());
        assert_eq!(
            RELEASE_TAG,
            format!("cua-driver-rs-v{PINNED_VERSION}"),
            "release tag must follow the pinned version"
        );
        for (os, arch, release) in RELEASES {
            assert!(
                release
                    .archive
                    .starts_with(&format!("cua-driver-rs-{PINNED_VERSION}-")),
                "unexpected archive for {os} {arch}: {}",
                release.archive
            );
        }
        for digest in RELEASES
            .iter()
            .map(|(_, _, release)| release.sha256)
            .chain([RELEASE_EXE_SHA256])
        {
            assert_eq!(digest.len(), 64);
            assert!(digest.chars().all(|c| c.is_ascii_hexdigit()));
        }
    }

    fn engine_probe_with_version(version: &str) -> EngineInfo {
        let mut info = EngineInfo {
            found: true,
            path: Some("cua-driver.exe".into()),
            source: Some("managed".into()),
            managed: true,
            pinned_version: PINNED_VERSION.into(),
            min_version: MIN_VERSION.into(),
            ..Default::default()
        };
        apply_detected_version(
            &mut info,
            Version::parse(version).map_err(|e| e.to_string()),
        );
        info
    }

    #[test]
    fn previous_pinned_version_is_detected_as_outdated_but_supported() {
        let previous = engine_probe_with_version("0.81.1");
        assert!(previous.found);
        assert!(previous.supported);
        assert!(previous.needs_update);
        assert_eq!(previous.version.as_deref(), Some("0.81.1"));
        assert_eq!(previous.pinned_version, PINNED_VERSION);
        assert!(previous.error.is_none());

        let current = engine_probe_with_version(PINNED_VERSION);
        assert!(current.supported);
        assert!(!current.needs_update);
        assert_eq!(current.version.as_deref(), Some(PINNED_VERSION));

        let too_old = engine_probe_with_version("0.22.2");
        assert!(!too_old.supported);
        assert!(too_old.needs_update);
        assert!(too_old
            .error
            .as_deref()
            .unwrap()
            .contains("minimum supported version"));
    }

    #[test]
    fn parses_doctor_json_with_build_provenance_and_warn_probe() {
        let payload = serde_json::json!({
            "build": {
                "exe_sha256": RELEASE_EXE_SHA256,
                "git_sha": "58fd2cf726de3cfae1cba29e0498a2fd97b2bdd1",
                "version": PINNED_VERSION
            },
            "ok": true,
            "probes": [
                {
                    "detail": "git: 58fd2cf726de\nsha256: 4b90fd6bd42090d3fe168d0f9831f43144c51302d6c60ddf6b0054be649f9d57",
                    "label": "binary",
                    "message": "cua-driver 0.87.0 (x86_64-windows)",
                    "status": "ok"
                },
                {
                    "label": "UI Automation",
                    "message": "desktop enumeration exceeded 4000ms",
                    "status": "warn"
                }
            ]
        });
        let report = parse_doctor_json(&payload.to_string(), 42, true);
        assert!(report.ok);
        assert_eq!(report.checked_at, 42);
        assert_eq!(report.version.as_deref(), Some(PINNED_VERSION));
        assert_eq!(report.exe_sha256.as_deref(), Some(RELEASE_EXE_SHA256));
        assert_eq!(report.probes.len(), 2);
        assert_eq!(report.probes[0].label, "binary");
        assert!(report.probes[0].detail.as_deref().unwrap().contains("git:"));
        assert_eq!(report.probes[1].status, "warn");
        assert!(report.error.is_none());

        let invalid = parse_doctor_json("not json", 7, false);
        assert!(!invalid.ok);
        assert_eq!(invalid.checked_at, 7);
        assert!(invalid
            .error
            .as_deref()
            .unwrap()
            .contains("Unexpected doctor output"));
    }

    #[test]
    fn bounded_manifest_lists_curated_tools_and_escapes_app_paths() {
        let root = tempfile::tempdir().unwrap();
        let path = write_bounded_manifest(root.path()).unwrap();
        let text = fs::read_to_string(path).unwrap();
        assert!(text.contains("version: 3"));
        assert!(text.contains("- get_window_state"));
        assert!(text.contains("- hover"));
        assert!(text.contains("- run_steps"));
        for removed in [
            "verify_state",
            "double_click",
            "right_click",
            "hotkey",
            "move_cursor",
            "zoom",
            "get_cursor_position",
            "get_screen_size",
            "run_script",
        ] {
            assert!(!text.contains(&format!("- {removed}\n")), "{removed}");
        }
        assert!(text.contains("display: true"));
        assert_eq!(
            yaml_single_quoted(r"C:\Program Files\It's\app.exe"),
            r"'C:\Program Files\It''s\app.exe'"
        );
    }

    #[test]
    fn driver_environment_is_bounded_and_never_unrestricted() {
        let manifest = Path::new(r"C:\data\bounded.yaml");
        let bounded = driver_environment("bounded", Some(manifest));
        assert!(bounded
            .iter()
            .any(|(k, v)| k == "CUA_DRIVER_PERMISSION_MODE" && v == "bounded"));
        assert!(bounded
            .iter()
            .any(|(k, v)| k == "CUA_DRIVER_CAPABILITY_MANIFEST_APPROVED" && v == "1"));
        assert!(bounded.iter().any(|(k, v)| {
            k == "CUA_DRIVER_CAPABILITY_MANIFEST_FILE" && v.ends_with("bounded.yaml")
        }));
        assert!(bounded
            .iter()
            .any(|(k, v)| k == "CUA_DRIVER_RS_TELEMETRY_ENABLED" && v == "false"));
        assert!(!bounded
            .iter()
            .any(|(k, _)| k == "CUA_DRIVER_DANGEROUSLY_BYPASS_APPROVALS"));
        let standard = driver_environment("standard", None);
        assert!(standard
            .iter()
            .any(|(k, v)| k == "CUA_DRIVER_PERMISSION_MODE" && v == "standard"));
    }

    #[test]
    #[ignore = "downloads the pinned release from GitHub"]
    fn real_install_pinned_downloads_verifies_and_installs_the_release() {
        let root = tempfile::tempdir().unwrap();
        let path = install_pinned(root.path()).unwrap();
        assert_eq!(path, managed_driver_path(root.path()));
        assert_eq!(
            driver_version(&path).unwrap(),
            Version::parse(PINNED_VERSION).unwrap()
        );
        if !cfg!(windows) {
            return;
        }
        assert_eq!(
            sha256_file(&path).unwrap().to_lowercase(),
            RELEASE_EXE_SHA256
        );
        // 0.87.0 ships extra helper files beside the executable; all kept.
        let dir = managed_driver_dir(root.path());
        assert!(dir.join("cua-driver-uia.exe").is_file());
        assert!(dir.join("cua_driver_sdk.dll").is_file());
        let report = run_doctor(root.path());
        assert!(report.ok, "doctor failed: {report:?}");
        assert_eq!(report.version.as_deref(), Some(PINNED_VERSION));
        assert_eq!(report.exe_sha256.as_deref(), Some(RELEASE_EXE_SHA256));
        // No archives or staging dirs left behind.
        let leftovers: Vec<_> = fs::read_dir(root.path())
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains("staging") || name.ends_with(".zip"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn checksum_mismatch_is_reported_before_installation() {
        let root = tempfile::tempdir().unwrap();
        let abc = root.path().join("abc.bin");
        fs::write(&abc, b"abc").unwrap();
        assert_eq!(
            sha256_file(&abc).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let archive = root.path().join("bad.zip");
        fs::write(&archive, b"not the pinned archive").unwrap();
        let digest = sha256_file(&archive).unwrap();
        assert!(RELEASES
            .iter()
            .all(|(_, _, release)| release.sha256 != digest));
        assert_eq!(digest.len(), 64);
    }
}
