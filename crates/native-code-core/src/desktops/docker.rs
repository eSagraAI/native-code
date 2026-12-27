//! The Docker side: finding the engine, the desktop image and the containers.
//! Every command goes through [`Runner`], so tests drive the whole service
//! without Docker. Only objects carrying this app's labels are ever changed.
use crate::computer::PINNED_VERSION;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        LazyLock, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

pub const BASE_IMAGE: &str =
    "trycua/xfce-cua@sha256:274eb636f5cf3fc58f705916ee72b7a701270b3877369d08533a385c5325be9b";
/// SHA-256 of the pinned release's Linux CLI archives, from its `checksums.txt`.
pub const DRIVER_SHA256_AMD64: &str =
    "cfa4e0088dd8d75933021a1335cbec99a426407a6001dcbfb1a716ba798eab64";
pub const DRIVER_SHA256_ARM64: &str =
    "dd5edb532a7ce8b3697eb6ae3f4f3ef4cb17d09e2d13910e73fe57e2cb2ac409";
pub const IMAGE_REPOSITORY: &str = "native-code-cua";

pub const LABEL_DESKTOP: &str = "com.nativecode.desktop";
pub const LABEL_OWNER: &str = "com.nativecode.owner";
pub const LABEL_KIND: &str = "com.nativecode.kind";
pub const LABEL_BOT: &str = "com.nativecode.bot";
pub const LABEL_SPEC: &str = "com.nativecode.spec";
pub const LABEL_IMAGE: &str = "com.nativecode.image";

pub const DRIVER_ENTRY: &str = "/opt/native-code/nc-driver.sh";
pub const HANDOFF_ENTRY: &str = "/opt/native-code/nc-handoff.sh";
pub const DESKTOP_USER: &str = "cua";
pub const VIEWER_PORT: &str = "6901/tcp";

/// The build context, embedded so the app builds exactly what the repository
/// documents.
pub const IMAGE_FILES: [(&str, &str); 4] = [
    ("Dockerfile", include_str!("image/Dockerfile")),
    ("nc-driver.sh", include_str!("image/nc-driver.sh")),
    ("nc-handoff.sh", include_str!("image/nc-handoff.sh")),
    ("nc-health.sh", include_str!("image/nc-health.sh")),
];

/// Names the image after the driver and the exact context, so any change to
/// either is a different image and existing desktops are recreated on it.
pub fn image_tag() -> &'static str {
    static TAG: LazyLock<String> = LazyLock::new(|| {
        let mut hash = Sha256::new();
        for (name, text) in IMAGE_FILES {
            hash.update(name);
            hash.update([0]);
            hash.update(text.replace("\r\n", "\n"));
            hash.update([0]);
        }
        for value in [DRIVER_SHA256_AMD64, DRIVER_SHA256_ARM64] {
            hash.update(value);
        }
        format!(
            "{IMAGE_REPOSITORY}:{PINNED_VERSION}-{}",
            &hex(&hash.finalize())[..10]
        )
    });
    &TAG
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Output {
    pub success: bool,
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
}

pub type Environment<'a> = &'a [(&'a str, &'a str)];

pub trait Runner: Send + Sync {
    /// The Docker CLI, or None when it is not installed.
    fn program(&self) -> Option<PathBuf>;
    fn run(
        &self,
        args: &[&str],
        environment: Environment<'_>,
        timeout: Duration,
    ) -> Result<Output, String>;
    /// Runs a long command and hands over each line as it is printed.
    fn stream(
        &self,
        args: &[&str],
        timeout: Duration,
        cancel: &AtomicBool,
        line: &(dyn Fn(&str) + Sync),
    ) -> Result<bool, String>;
    /// The process whose stdin and stdout reach a program inside a container.
    fn interactive(&self, args: Vec<String>) -> Option<(PathBuf, Vec<String>)> {
        self.program().map(|program| (program, args))
    }
    /// Starts a command nobody waits for (used while the app is closing).
    fn detach(&self, args: &[&str]);
}

/// Where Docker CLIs live when a desktop app does not inherit the shell's PATH.
fn candidates() -> Vec<PathBuf> {
    let name = if cfg!(windows) {
        "docker.exe"
    } else {
        "docker"
    };
    let mut paths: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|value| {
            std::env::split_paths(&value)
                .filter(|dir| dir.is_absolute())
                .map(|dir| dir.join(name))
                .collect()
        })
        .unwrap_or_default();
    let var = |key: &str| std::env::var_os(key).map(PathBuf::from);
    if cfg!(windows) {
        if let Some(programs) = var("ProgramFiles") {
            paths.push(programs.join("Docker/Docker/resources/bin").join(name));
        }
        if let Some(local) = var("LOCALAPPDATA") {
            paths.push(
                local
                    .join("Programs/DockerDesktop/resources/bin")
                    .join(name),
            );
            paths.push(
                local
                    .join("Programs/Rancher Desktop/resources/resources/win32/bin")
                    .join(name),
            );
        }
    } else {
        if let Some(home) = var("HOME") {
            for dir in [".docker/bin", ".orbstack/bin", ".rd/bin"] {
                paths.push(home.join(dir).join(name));
            }
        }
        for dir in [
            "/usr/local/bin",
            "/opt/homebrew/bin",
            "/usr/bin",
            "/snap/bin",
            "/Applications/Docker.app/Contents/Resources/bin",
        ] {
            paths.push(Path::new(dir).join(name));
        }
    }
    paths
}

/// Finds the Docker CLI: `NATIVE_CODE_DOCKER_PATH`, PATH, then the places
/// Docker Desktop, OrbStack, Rancher Desktop and Linux packages install it.
pub fn discover() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("NATIVE_CODE_DOCKER_PATH").map(PathBuf::from) {
        if path.is_file() {
            return Some(path);
        }
    }
    candidates().into_iter().find(|path| path.is_file())
}

const MAX_OUTPUT: usize = 512 * 1024;

#[derive(Default)]
pub struct CliRunner {
    program: Mutex<Option<PathBuf>>,
}

fn command(program: &Path, args: &[&str], environment: Environment<'_>) -> Command {
    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::null());
    for (key, value) in environment {
        command.env(key, value);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
}

/// Keeps the first bytes and drains the rest, so a chatty child never blocks on
/// a full pipe and is mistaken for a hung one.
fn drain(stream: impl Read + Send + 'static) -> thread::JoinHandle<(Vec<u8>, bool)> {
    thread::spawn(move || {
        let mut stream = stream;
        let mut kept = Vec::new();
        let mut truncated = false;
        let mut buffer = [0u8; 16 * 1024];
        while let Ok(read) = stream.read(&mut buffer) {
            if read == 0 {
                break;
            }
            let room = MAX_OUTPUT - kept.len();
            kept.extend_from_slice(&buffer[..read.min(room)]);
            truncated |= read > room;
        }
        (kept, truncated)
    })
}

impl CliRunner {
    fn required(&self) -> Result<PathBuf, String> {
        self.program().ok_or_else(|| NOT_INSTALLED.to_owned())
    }
}

impl Runner for CliRunner {
    fn program(&self) -> Option<PathBuf> {
        let mut slot = self.program.lock().unwrap_or_else(|e| e.into_inner());
        if slot.as_ref().is_none_or(|path| !path.is_file()) {
            *slot = discover();
        }
        slot.clone()
    }

    fn run(
        &self,
        args: &[&str],
        environment: Environment<'_>,
        timeout: Duration,
    ) -> Result<Output, String> {
        let program = self.required()?;
        let mut child = command(&program, args, environment)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Cannot run {}: {e}", program.display()))?;
        let stdout = drain(child.stdout.take().ok_or("Docker stdout is unavailable")?);
        let stderr = drain(child.stderr.take().ok_or("Docker stderr is unavailable")?);
        let deadline = Instant::now() + timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(15)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "Docker did not answer `{}` within {}s.",
                        args.first().copied().unwrap_or_default(),
                        timeout.as_secs()
                    ));
                }
            }
        };
        let (stdout, cut_out) = stdout.join().unwrap_or_default();
        let (stderr, cut_err) = stderr.join().unwrap_or_default();
        Ok(Output {
            success: status.success(),
            code: status.code(),
            stdout: String::from_utf8_lossy(&stdout).into_owned(),
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
            truncated: cut_out || cut_err,
        })
    }

    fn stream(
        &self,
        args: &[&str],
        timeout: Duration,
        cancel: &AtomicBool,
        line: &(dyn Fn(&str) + Sync),
    ) -> Result<bool, String> {
        let program = self.required()?;
        let mut child = command(&program, args, &[])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Cannot run {}: {e}", program.display()))?;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        thread::scope(|scope| {
            let read = |stream: Option<Box<dyn Read + Send>>| {
                if let Some(stream) = stream {
                    scope.spawn(move || {
                        for text in BufReader::new(stream).lines().map_while(Result::ok) {
                            line(&text);
                        }
                    });
                }
            };
            read(stdout.map(|s| Box::new(s) as Box<dyn Read + Send>));
            read(stderr.map(|s| Box::new(s) as Box<dyn Read + Send>));
            let deadline = Instant::now() + timeout;
            loop {
                match child.try_wait() {
                    Ok(Some(status)) => return Ok(status.success()),
                    Ok(None) if Instant::now() < deadline && !cancel.load(Ordering::Acquire) => {
                        thread::sleep(Duration::from_millis(80));
                    }
                    _ => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(if cancel.load(Ordering::Acquire) {
                            "Cancelled.".into()
                        } else {
                            format!(
                                "Docker did not finish within {} min.",
                                timeout.as_secs() / 60
                            )
                        });
                    }
                }
            }
        })
    }

    fn detach(&self, args: &[&str]) {
        if let Some(program) = self.program() {
            let _ = command(&program, args, &[])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
    }
}

pub const NOT_INSTALLED: &str = "Docker is not installed. Install Docker Desktop (or Docker Engine on Linux), start it and check again.";
const NOT_RUNNING: &str =
    "Docker is installed but not running. Start Docker Desktop (or the docker service) and check again.";
const NOT_ANSWERING: &str =
    "Docker is not answering. It may still be starting; check again in a moment, or restart it.";
const WINDOWS_CONTAINERS: &str = "Docker is set to Windows containers. Switch it to Linux containers from the Docker Desktop menu.";
const DENIED: &str =
    "Docker refused access. On Linux, add your user to the `docker` group and sign in again.";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EngineState {
    #[default]
    Unknown,
    NotInstalled,
    NotRunning,
    NotAnswering,
    WindowsContainers,
    Denied,
    Ready,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Engine {
    pub state: EngineState,
    pub program: Option<PathBuf>,
    pub version: String,
    pub platform: String,
    /// What Docker printed when it did not work.
    pub detail: String,
}

impl Engine {
    pub fn label(&self) -> &'static str {
        match self.state {
            EngineState::Unknown => "Checking…",
            EngineState::NotInstalled => "Not installed",
            EngineState::NotRunning => "Not running",
            EngineState::NotAnswering => "Not answering",
            EngineState::WindowsContainers => "Wrong container mode",
            EngineState::Denied => "No access",
            EngineState::Ready => "Running",
        }
    }
    /// What to do about it; None when it works.
    pub fn problem(&self) -> Option<&'static str> {
        match self.state {
            EngineState::Unknown | EngineState::Ready => None,
            EngineState::NotInstalled => Some(NOT_INSTALLED),
            EngineState::NotRunning => Some(NOT_RUNNING),
            EngineState::NotAnswering => Some(NOT_ANSWERING),
            EngineState::WindowsContainers => Some(WINDOWS_CONTAINERS),
            EngineState::Denied => Some(DENIED),
        }
    }
}

/// `docker info` tells more but asks every CLI plugin first, which takes
/// several seconds on a busy computer.
const SERVER: &str = "{{.Server.Version}}|{{.Server.Os}}|{{.Server.Arch}}";
/// A question the engine answers from memory; only a stuck engine needs more.
const ASK: Duration = Duration::from_secs(25);

pub fn probe(runner: &dyn Runner) -> Engine {
    let mut engine = Engine {
        program: runner.program(),
        ..Default::default()
    };
    if engine.program.is_none() {
        engine.state = EngineState::NotInstalled;
        return engine;
    }
    let output = match runner.run(&["version", "--format", SERVER], &[], ASK) {
        Ok(output) => output,
        Err(error) => {
            engine.state = EngineState::NotAnswering;
            engine.detail = error;
            return engine;
        }
    };
    let fields: Vec<&str> = output.stdout.trim().split('|').collect();
    if output.success && fields.len() == 3 && !fields[0].is_empty() {
        engine.version = fields[0].to_owned();
        engine.platform = format!("{}/{}", fields[1], fields[2]);
        engine.state = if fields[1] == "windows" {
            EngineState::WindowsContainers
        } else {
            EngineState::Ready
        };
        return engine;
    }
    engine.detail = error_line(&output);
    let lower = output.stderr.to_lowercase();
    engine.state = if lower.contains("permission denied") || lower.contains("access is denied") {
        EngineState::Denied
    } else {
        EngineState::NotRunning
    };
    engine
}

/// The line of a failed command worth showing.
pub fn error_line(output: &Output) -> String {
    let text = if output.stderr.trim().is_empty() {
        &output.stdout
    } else {
        &output.stderr
    };
    let line = text
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .unwrap_or("Docker failed without a message.");
    line.trim_start_matches("Error response from daemon: ")
        .chars()
        .take(400)
        .collect()
}

pub fn checked(
    runner: &dyn Runner,
    args: &[&str],
    environment: Environment<'_>,
    timeout: Duration,
) -> Result<String, String> {
    let output = runner.run(args, environment, timeout)?;
    if output.success {
        Ok(output.stdout)
    } else {
        Err(error_line(&output))
    }
}

fn missing(error: &str) -> bool {
    error.to_lowercase().contains("no such")
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Image {
    pub id: String,
    pub size_mb: u64,
}

pub fn image(runner: &dyn Runner, tag: &str) -> Result<Option<Image>, String> {
    let args = ["image", "inspect", "--format", "{{.Id}}|{{.Size}}", tag];
    match checked(runner, &args, &[], ASK) {
        Ok(text) => {
            let (id, size) = text.trim().split_once('|').unwrap_or((text.trim(), "0"));
            Ok(Some(Image {
                id: id.to_owned(),
                size_mb: size.parse::<u64>().unwrap_or(0) / 1_000_000,
            }))
        }
        Err(error) if missing(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Writes the embedded context into a fresh directory under `root`.
pub fn write_context(root: &Path) -> Result<tempfile::TempDir, String> {
    std::fs::create_dir_all(root).map_err(|e| format!("Cannot create {}: {e}", root.display()))?;
    let dir = tempfile::Builder::new()
        .prefix("image-")
        .tempdir_in(root)
        .map_err(|e| format!("Cannot prepare the desktop image: {e}"))?;
    for (name, text) in IMAGE_FILES {
        std::fs::write(dir.path().join(name), text.replace("\r\n", "\n"))
            .map_err(|e| format!("Cannot write {name}: {e}"))?;
    }
    Ok(dir)
}

pub fn build_args(tag: &str, context: &str) -> Vec<String> {
    let mut args: Vec<String> = ["build", "--progress=plain", "-t", tag]
        .map(str::to_owned)
        .into();
    for (key, value) in [
        ("DRIVER_VERSION", PINNED_VERSION),
        ("DRIVER_SHA256_AMD64", DRIVER_SHA256_AMD64),
        ("DRIVER_SHA256_ARM64", DRIVER_SHA256_ARM64),
    ] {
        args.extend(["--build-arg".into(), format!("{key}={value}")]);
    }
    args.extend([
        "--label".into(),
        format!("{LABEL_IMAGE}={PINNED_VERSION}"),
        context.to_owned(),
    ]);
    args
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ContainerState {
    #[default]
    Missing,
    Stopped,
    Starting,
    Running,
    Unhealthy,
    /// Paused, dead, or being removed.
    Other,
}

impl ContainerState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Missing => "Not created",
            Self::Stopped => "Stopped",
            Self::Starting => "Starting…",
            Self::Running => "Running",
            Self::Unhealthy => "Not responding",
            Self::Other => "Unavailable",
        }
    }
    pub fn is_up(self) -> bool {
        matches!(self, Self::Starting | Self::Running | Self::Unhealthy)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Container {
    pub name: String,
    pub state: ContainerState,
    pub owner: String,
    pub kind: String,
    pub bot: String,
    pub spec: String,
    pub image: String,
    pub port: Option<u16>,
    /// Why it stopped, when it did so on its own.
    pub detail: String,
    pub(super) password: String,
}

fn label(value: &Value, key: &str) -> String {
    value["Config"]["Labels"][key]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

pub fn parse_container(value: &Value) -> Container {
    let state = &value["State"];
    let health = state["Health"]["Status"].as_str();
    let status = state["Status"].as_str().unwrap_or_default();
    let state_kind = match (status, health) {
        ("running", Some("starting")) => ContainerState::Starting,
        ("running", Some("unhealthy")) => ContainerState::Unhealthy,
        ("running", _) => ContainerState::Running,
        ("restarting", _) => ContainerState::Starting,
        ("created" | "exited", _) => ContainerState::Stopped,
        _ => ContainerState::Other,
    };
    let detail = if state["OOMKilled"].as_bool() == Some(true) {
        "It ran out of memory. Raise the limit in Settings → Bot desktops.".to_owned()
    } else {
        state["Error"].as_str().unwrap_or_default().to_owned()
    };
    Container {
        name: value["Name"]
            .as_str()
            .unwrap_or_default()
            .trim_start_matches('/')
            .to_owned(),
        state: state_kind,
        owner: label(value, LABEL_OWNER),
        kind: label(value, LABEL_KIND),
        bot: label(value, LABEL_BOT),
        spec: label(value, LABEL_SPEC),
        image: value["Image"].as_str().unwrap_or_default().to_owned(),
        port: value["NetworkSettings"]["Ports"][VIEWER_PORT][0]["HostPort"]
            .as_str()
            .and_then(|port| port.parse().ok()),
        detail,
        password: value["Config"]["Env"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .find_map(|line| line.strip_prefix("VNC_PW="))
            .unwrap_or_default()
            .to_owned(),
    }
}

pub fn inspect(runner: &dyn Runner, name: &str) -> Result<Option<Container>, String> {
    match checked(runner, &["container", "inspect", name], &[], ASK) {
        Ok(text) => {
            let value: Value = serde_json::from_str(&text)
                .map_err(|e| format!("Unexpected Docker output: {e}"))?;
            Ok(value.get(0).map(parse_container))
        }
        Err(error) if missing(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Every container of this app instance, running or not.
pub fn list(runner: &dyn Runner, owner: &str) -> Result<Vec<Container>, String> {
    let filter = format!("label={LABEL_OWNER}={owner}");
    let names = checked(
        runner,
        &[
            "container",
            "ls",
            "-a",
            "--filter",
            &filter,
            "--format",
            "{{.Names}}",
        ],
        &[],
        ASK,
    )?;
    let names: Vec<&str> = names.split_whitespace().collect();
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let mut args = vec!["container", "inspect"];
    args.extend(&names);
    // A container removed since `ls` fails the command but the rest still print.
    let output = runner.run(&args, &[], ASK)?;
    let value: Value = serde_json::from_str(&output.stdout)
        .map_err(|_| format!("Unexpected Docker output: {}", error_line(&output)))?;
    Ok(value
        .as_array()
        .into_iter()
        .flatten()
        .map(parse_container)
        .filter(|container| container.owner == owner)
        .collect())
}

/// A `--mount` value: comma-separated, so paths holding one are quoted as CSV.
pub fn mount(fields: &[(&str, &str)]) -> String {
    fields
        .iter()
        .map(|(key, value)| {
            let field = format!("{key}={value}");
            if field.contains([',', '"']) {
                format!("\"{}\"", field.replace('"', "\"\""))
            } else {
                field
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_image_is_pinned_and_named_after_its_context() {
        let dockerfile = IMAGE_FILES[0].1;
        assert!(dockerfile.contains(&format!("FROM {BASE_IMAGE}")));
        assert!(dockerfile.contains("sha256sum -c -"));
        assert!(image_tag().starts_with(&format!("native-code-cua:{PINNED_VERSION}-")));
        let args = build_args(image_tag(), "ctx");
        assert!(args.contains(&format!("DRIVER_VERSION={PINNED_VERSION}")));
        assert_eq!(args.last().unwrap(), "ctx");
        let root = tempfile::tempdir().unwrap();
        let context = write_context(root.path()).unwrap();
        for (name, _) in IMAGE_FILES {
            let text = std::fs::read_to_string(context.path().join(name)).unwrap();
            assert!(!text.contains('\r'), "{name} must keep LF endings");
        }
    }

    #[test]
    fn containers_parse_state_health_labels_and_port() {
        let value = |status: &str, health: Value| {
            json!({
                "Name": "/native-code-bot-a", "Image": "sha256:1",
                "State": {"Status": status, "Health": health, "OOMKilled": false, "Error": ""},
                "Config": {
                    "Labels": {LABEL_OWNER: "o", LABEL_KIND: "private", LABEL_BOT: "a", LABEL_SPEC: "s"},
                    "Env": ["PATH=/bin", "VNC_PW=secret12"]
                },
                "NetworkSettings": {"Ports": {VIEWER_PORT: [{"HostIp": "127.0.0.1", "HostPort": "50123"}]}}
            })
        };
        let up = parse_container(&value("running", json!({"Status": "healthy"})));
        assert_eq!(up.state, ContainerState::Running);
        assert_eq!(
            (up.name.as_str(), up.port, up.password.as_str()),
            ("native-code-bot-a", Some(50123), "secret12")
        );
        for (status, health, expected) in [
            (
                "running",
                json!({"Status": "starting"}),
                ContainerState::Starting,
            ),
            (
                "running",
                json!({"Status": "unhealthy"}),
                ContainerState::Unhealthy,
            ),
            ("running", Value::Null, ContainerState::Running),
            ("exited", Value::Null, ContainerState::Stopped),
            ("created", Value::Null, ContainerState::Stopped),
            ("paused", Value::Null, ContainerState::Other),
        ] {
            assert_eq!(parse_container(&value(status, health)).state, expected);
        }
        let mut killed = value("exited", Value::Null);
        killed["State"]["OOMKilled"] = json!(true);
        assert!(parse_container(&killed).detail.contains("memory"));
        assert_eq!(parse_container(&json!({})).state, ContainerState::Other);
    }

    #[test]
    fn mounts_quote_paths_with_commas() {
        assert_eq!(
            mount(&[("type", "bind"), ("src", r"C:\Users\a b\x")]),
            r"type=bind,src=C:\Users\a b\x"
        );
        assert_eq!(mount(&[("src", "/a,b")]), "\"src=/a,b\"");
    }
}
