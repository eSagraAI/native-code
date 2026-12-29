use super::ssh_askpass::Askpass;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex, PoisonError,
};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SshTarget {
    pub target: String,
    pub port: Option<u16>,
    pub remote_port: u16,
    /// A private key to use instead of the agent and `~/.ssh/config`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<PathBuf>,
}

pub fn validate_identity(path: &str) -> Result<Option<PathBuf>, String> {
    let path = path.trim();
    if path.is_empty() {
        return Ok(None);
    }
    let path = crate::scm::expand_home(Path::new(path));
    if !path.is_absolute() || !path.is_file() {
        return Err("Choose an existing private key file, or leave it empty.".into());
    }
    if path.extension().is_some_and(|extension| extension == "pub") {
        return Err("That is the public half of the key. Choose the file without .pub.".into());
    }
    Ok(Some(path))
}

pub fn validate_target(target: &str, port: Option<u16>) -> Result<String, String> {
    let target = target.trim();
    if target.is_empty()
        || target.len() > 255
        || target.starts_with('-')
        || port == Some(0)
        || !target
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-@:[ ]".contains(&b) && b != b' ')
        || target.matches('@').count() > 1
        || target.starts_with('@')
        || target.ends_with('@')
    {
        return Err(
            "Enter an SSH hostname or alias, such as user@my-mac-mini, and a valid port.".into(),
        );
    }
    Ok(target.into())
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Prompt {
    pub id: String,
    pub message: String,
    pub confirm: bool,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct JobView {
    pub id: String,
    pub message: String,
    pub prompt: Option<Prompt>,
    pub done: bool,
    pub error: Option<String>,
    pub machine: Option<crate::remote::Machine>,
}
struct JobData {
    view: JobView,
    answer: Option<String>,
    /// How many times this setup has started SSH.
    runs: u32,
    /// Answers given during this setup, and the run that last used each.
    /// Adding one machine opens several connections in a row.
    given: HashMap<String, (u32, String)>,
}
pub struct Job {
    inner: Mutex<JobData>,
    pub cancelled: AtomicBool,
}
impl Job {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(JobData {
                view: JobView {
                    id: uuid::Uuid::new_v4().to_string(),
                    message: "Connecting to SSH and setting up Native Code Host…".into(),
                    prompt: None,
                    done: false,
                    error: None,
                    machine: None,
                },
                answer: None,
                runs: 0,
                given: HashMap::new(),
            }),
            cancelled: AtomicBool::new(false),
        })
    }
    pub fn view(&self) -> JobView {
        self.inner.lock().unwrap().view.clone()
    }
    pub fn message(&self, text: &str) {
        self.inner.lock().unwrap().view.message = text.into();
    }
    pub fn complete(&self, action: impl FnOnce() -> Result<crate::remote::Machine, String>) {
        let mut inner = self.inner.lock().unwrap();
        let result = if self.cancelled.load(Ordering::Relaxed) {
            Err("Connection cancelled".into())
        } else {
            action()
        };
        inner.view.done = true;
        inner.view.prompt = None;
        inner.answer = None;
        inner.given.clear();
        match result {
            Ok(machine) => {
                inner.view.message = "Connected".into();
                inner.view.machine = Some(machine);
            }
            Err(error) => inner.view.error = Some(error),
        }
    }
    pub fn cancel(&self) {
        let inner = self.inner.lock().unwrap();
        if !inner.view.done {
            self.cancelled.store(true, Ordering::Relaxed);
        }
    }
    pub fn answer(&self, id: &str, answer: String) -> Result<(), String> {
        let mut inner = self.inner.lock().map_err(|_| "SSH prompt is unavailable")?;
        let prompt = inner
            .view
            .prompt
            .as_ref()
            .filter(|p| p.id == id)
            .ok_or("This SSH prompt has expired")?;
        if answer.len() > 8192
            || answer.contains(['\n', '\r', '\0'])
            || (prompt.confirm && answer != "yes" && answer != "no")
        {
            return Err("Invalid SSH prompt response".into());
        }
        inner.answer = Some(answer);
        Ok(())
    }
    fn prompt(&self, message: String, confirm: bool) -> Option<String> {
        let deadline = Instant::now() + Duration::from_secs(120);
        {
            let mut inner = self.inner.lock().unwrap();
            let run = inner.runs;
            // The same run asking again means that SSH refused the answer.
            if let Some((used, answer)) = inner.given.get_mut(&message) {
                if *used < run {
                    *used = run;
                    return Some(answer.clone());
                }
            }
            inner.given.remove(&message);
            inner.answer = None;
            inner.view.prompt = Some(Prompt {
                id: uuid::Uuid::new_v4().to_string(),
                message: message.clone(),
                confirm,
            });
        }
        loop {
            let mut inner = self.inner.lock().unwrap();
            if self.cancelled.load(Ordering::Relaxed)
                || Instant::now() >= deadline
                || inner.view.done
            {
                inner.view.prompt = None;
                inner.answer = None;
                return None;
            }
            if let Some(answer) = inner.answer.take() {
                inner.view.prompt = None;
                if !confirm {
                    let run = inner.runs;
                    inner.given.insert(message, (run, answer.clone()));
                }
                return Some(answer);
            }
            drop(inner);
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    fn starts_ssh(&self) {
        self.inner.lock().unwrap().runs += 1;
    }
    pub fn askpass(self: &Arc<Self>) -> Result<Askpass, String> {
        let job = self.clone();
        Askpass::start(move |message, confirm| job.prompt(message, confirm))
    }
}

fn command(target: &SshTarget, interactive: bool) -> Command {
    let mut command = Command::new("ssh");
    command.args([
        "-T",
        // OpenSSH before 8.7, as on Windows 10, has no such option to turn off.
        "-o",
        "IgnoreUnknown=ForkAfterAuthentication",
        "-o",
        "ConnectTimeout=15",
        "-o",
        "ConnectionAttempts=1",
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ServerAliveCountMax=3",
        "-o",
        "ForwardAgent=no",
        "-o",
        "ForwardX11=no",
        "-o",
        "ControlMaster=no",
        "-o",
        "ControlPath=none",
        "-o",
        "PermitLocalCommand=no",
        "-o",
        "ExitOnForwardFailure=yes",
        "-o",
        "StrictHostKeyChecking=ask",
        "-o",
        "NumberOfPasswordPrompts=3",
        "-o",
        "ForkAfterAuthentication=no",
    ]);
    command.args([
        "-o",
        if interactive {
            "BatchMode=no"
        } else {
            "BatchMode=yes"
        },
    ]);
    if let Some(port) = target.port {
        command.args(["-p", &port.to_string()]);
    }
    if let Some(identity) = &target.identity {
        command
            .arg("-i")
            .arg(identity)
            .args(["-o", "IdentitiesOnly=yes"]);
    }
    command
        .env("LC_ALL", "C")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    command
}

fn capture(mut reader: impl Read + Send + 'static) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut output = Vec::new();
        let mut buffer = [0; 4096];
        while let Ok(count) = reader.read(&mut buffer) {
            if count == 0 {
                break;
            }
            let remaining = (64 * 1024usize).saturating_sub(output.len());
            output.extend_from_slice(&buffer[..count.min(remaining)]);
        }
        output
    })
}

const PLATFORM_PROBE: &[&str] = &["echo", "NATIVE_CODE_PLATFORM", "$env:OS", "%OS%", "$OS"];

fn check_platform(output: &str) -> Result<(), String> {
    let marker = output
        .rsplit_once("NATIVE_CODE_PLATFORM")
        .ok_or("Could not identify the remote shell. Connect to a Mac or a Linux machine.")?
        .1;
    if marker
        .split_whitespace()
        .any(|word| word.eq_ignore_ascii_case("Windows_NT"))
    {
        return Err("Native Code Host runs on macOS and Linux. This machine runs Windows.".into());
    }
    Ok(())
}

/// Runs a script on the machine over SSH and returns what it printed.
pub fn run_script(
    target: &SshTarget,
    script: String,
    job: &Arc<Job>,
    askpass: &Askpass,
) -> Result<String, String> {
    run_remote_command(target, script, job, askpass, &["sh", "-l", "-s"])
}

/// Refuses machines the host cannot run on before anything is sent to them.
pub fn probe(target: &SshTarget, job: &Arc<Job>, askpass: &Askpass) -> Result<(), String> {
    job.message("Checking the remote machine…");
    check_platform(&run_remote_command(
        target,
        String::new(),
        job,
        askpass,
        PLATFORM_PROBE,
    )?)
}

fn run_remote_command(
    target: &SshTarget,
    script: String,
    job: &Arc<Job>,
    askpass: &Askpass,
    remote: &[&str],
) -> Result<String, String> {
    if job.cancelled.load(Ordering::Relaxed) {
        return Err("Connection cancelled".into());
    }
    let mut command = command(target, true);
    askpass.configure(&mut command)?;
    job.starts_ssh();
    command.args(["--", &target.target]).args(remote);
    let mut child = command
        .spawn()
        .map_err(|e| format!("Could not start OpenSSH: {e}"))?;
    let stdout = capture(child.stdout.take().unwrap());
    let stderr = capture(child.stderr.take().unwrap());
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || stdin.write_all(script.as_bytes()));
    let deadline = Instant::now() + Duration::from_secs(300);
    let result = loop {
        if job.cancelled.load(Ordering::Relaxed) || Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            break Err(if job.cancelled.load(Ordering::Relaxed) {
                "Connection cancelled"
            } else {
                "SSH setup timed out. Check the host's network connection and try again."
            }
            .to_string());
        }
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status.success()),
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                break Err(error.to_string());
            }
        }
    };
    let _ = writer.join();
    let output = String::from_utf8_lossy(&stdout.join().unwrap_or_default()).to_string();
    let errors = String::from_utf8_lossy(&stderr.join().unwrap_or_default()).to_string();
    if !result? {
        return Err(format!(
            "SSH setup failed: {}",
            errors.trim().chars().take(4000).collect::<String>()
        ));
    }
    Ok(output)
}

pub fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// A locally built host package, for trying a version that has no release yet.
pub struct Package {
    file: PathBuf,
}

impl Package {
    /// The folder `scripts/package-host.sh` wrote to, when one is configured.
    pub fn directory() -> Option<PathBuf> {
        std::env::var_os("NATIVE_CODE_HOST_PACKAGE_DIR")
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
    }

    /// Picks the package for what `uname -sm` printed on the machine.
    pub fn choose(directory: &Path, uname: &str) -> Result<Self, String> {
        let mut words = uname.lines().last().unwrap_or_default().split_whitespace();
        let os = match words.next() {
            Some("Darwin") => "darwin",
            Some("Linux") => "linux",
            _ => return Err("Native Code Host supports macOS and Linux.".into()),
        };
        let arch = match words.next() {
            Some("arm64" | "aarch64") => "arm64",
            Some("x86_64" | "amd64") => "x64",
            _ => return Err("Unsupported host architecture.".into()),
        };
        Ok(Self {
            file: directory.join(format!("native-code-host-{os}-{arch}.tar.gz")),
        })
    }
}

/// Installs the host when it is missing, starts it and prints how to reach it.
pub fn bootstrap_script(package: Option<&Package>) -> Result<String, String> {
    bootstrap_script_from_template(include_str!("remote_bootstrap.sh"), package)
}

fn bootstrap_script_from_template(
    template: &str,
    package: Option<&Package>,
) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let version = env!("CARGO_PKG_VERSION");
    let url = format!("https://github.com/eSagraAI/native-code/releases/download/v{version}");
    let (checksum, content) = match package {
        None => (String::new(), String::new()),
        Some(package) => {
            let bytes = std::fs::read(&package.file)
                .map_err(|error| format!("Cannot read {}: {error}", package.file.display()))?;
            let checksum: String = Sha256::digest(&bytes)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            let text = base64::engine::general_purpose::STANDARD.encode(bytes);
            let lines: Vec<&str> = (0..text.len())
                .step_by(76)
                .map(|at| &text[at..text.len().min(at + 76)])
                .collect();
            let content = format!(
                "\n  base64 --decode <<'NATIVE_CODE_PACKAGE'\n{}\nNATIVE_CODE_PACKAGE",
                lines.join("\n")
            );
            (checksum, content)
        }
    };
    // include_str! preserves checkout line endings, including Windows CRLF.
    Ok(template
        .replace("\r\n", "\n")
        .replace("@@VERSION@@", &shell_quote(version))
        .replace("@@RELEASE@@", &shell_quote(&url))
        .replace("@@PACKAGE_SHA256@@", &shell_quote(&checksum))
        .replace("@@PACKAGE@@", &content))
}

pub fn upgrade_script(package: Option<&Package>, port: u16) -> Result<String, String> {
    Ok(format!(
        "NATIVE_CODE_HOST_FORCE_UPGRADE=1\nNATIVE_CODE_HOST_PORT={port}\n{}",
        bootstrap_script(package)?
    ))
}

/// Prints a code that this desktop then redeems through its own tunnel, so
/// the credential itself never crosses the SSH session's output.
pub fn pairing_script(name: &str) -> String {
    format!(
        "\"$HOME/.native-code-host/bin/native-code-host\" pair --name {} --json\n",
        shell_quote(name)
    )
}

pub struct Tunnel {
    child: Child,
    pub port: u16,
    stderr: Arc<Mutex<String>>,
}
impl Drop for Tunnel {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Tunnel {
    fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
    pub fn start(
        target: &SshTarget,
        job: Option<&Arc<Job>>,
        askpass: Option<&Askpass>,
    ) -> Result<Self, String> {
        let mut command = command(target, askpass.is_some());
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        if let Some(askpass) = askpass {
            askpass.configure(&mut command)?;
        }
        command.args([
            "-N",
            "-L",
            &format!("127.0.0.1:{port}:127.0.0.1:{}", target.remote_port),
            "--",
            &target.target,
        ]);
        command.stdin(Stdio::null()).stdout(Stdio::null());
        if let Some(job) = job {
            job.starts_ssh();
        }
        drop(listener);
        let mut child = command
            .spawn()
            .map_err(|e| format!("Could not start OpenSSH: {e}"))?;
        let mut reader = child.stderr.take().unwrap();
        let stderr = Arc::new(Mutex::new(String::new()));
        let errors = stderr.clone();
        std::thread::spawn(move || {
            let mut buffer = [0; 2048];
            while let Ok(count) = reader.read(&mut buffer) {
                if count == 0 {
                    break;
                }
                let mut errors = errors.lock().unwrap();
                if errors.len() < 8192 {
                    errors.push_str(&String::from_utf8_lossy(&buffer[..count]));
                }
            }
        });
        let mut tunnel = Self {
            child,
            port,
            stderr,
        };
        let deadline = Instant::now() + Duration::from_secs(if job.is_some() { 150 } else { 20 });
        loop {
            if job.is_some_and(|j| j.cancelled.load(Ordering::Relaxed)) {
                return Err("Connection cancelled".into());
            }
            if !tunnel.alive() {
                return Err(format!(
                    "SSH connection failed: {}. Open Settings → Connections and reconnect to check access.",
                    tunnel.stderr.lock().unwrap().trim()
                ));
            }
            if TcpStream::connect_timeout(
                &([127, 0, 0, 1], port).into(),
                Duration::from_millis(100),
            )
            .is_ok()
            {
                return Ok(tunnel);
            }
            if Instant::now() >= deadline {
                return Err(
                    "SSH timed out. Open Settings → Connections and reconnect to authenticate."
                        .into(),
                );
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

#[derive(Default)]
struct Slot {
    tunnel: Option<Tunnel>,
    failure: Option<(Instant, String)>,
    generation: u64,
}

pub struct TunnelLease {
    pub endpoint: String,
    slot: Arc<Mutex<Slot>>,
    generation: u64,
}

/// Each machine has its own lock: restarting one machine's tunnel (up to
/// 20 seconds) must not block requests to other machines.
#[derive(Default)]
pub struct Tunnels {
    slots: Mutex<HashMap<String, Arc<Mutex<Slot>>>>,
}
impl Tunnels {
    fn slots(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Mutex<Slot>>>> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }
    pub fn insert(&self, id: String, tunnel: Tunnel) {
        // A fresh slot never waits for a reconnect in progress; that attempt's
        // tunnel is dropped with the replaced slot.
        let slot = Slot {
            tunnel: Some(tunnel),
            failure: None,
            generation: 1,
        };
        let old = self.slots().insert(id, Arc::new(Mutex::new(slot)));
        drop(old);
    }
    pub fn remove(&self, id: &str) {
        let old = self.slots().remove(id);
        drop(old);
    }
    pub fn endpoint(&self, id: &str, target: &SshTarget) -> Result<TunnelLease, String> {
        let slot = self.slots().entry(id.into()).or_default().clone();
        let mut current = slot.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(tunnel) = current.tunnel.as_mut() {
            if tunnel.alive() {
                return Ok(TunnelLease {
                    endpoint: format!("http://127.0.0.1:{}", tunnel.port),
                    slot: slot.clone(),
                    generation: current.generation,
                });
            }
        }
        current.tunnel = None;
        if let Some((when, error)) = &current.failure {
            if when.elapsed() < Duration::from_secs(10) {
                return Err(error.clone());
            }
        }
        match Tunnel::start(target, None, None) {
            Ok(tunnel) => {
                let endpoint = format!("http://127.0.0.1:{}", tunnel.port);
                current.failure = None;
                current.generation = current.generation.wrapping_add(1);
                current.tunnel = Some(tunnel);
                Ok(TunnelLease {
                    endpoint,
                    slot: slot.clone(),
                    generation: current.generation,
                })
            }
            Err(error) => {
                current.failure = Some((Instant::now(), error.clone()));
                Err(error)
            }
        }
    }
    pub fn invalidate(&self, id: &str, lease: &TunnelLease) {
        let Some(slot) = self.slots().get(id).cloned() else {
            return;
        };
        if !Arc::ptr_eq(&slot, &lease.slot) {
            return;
        }
        let mut current = slot.lock().unwrap_or_else(PoisonError::into_inner);
        if current.generation == lease.generation {
            current.tunnel = None;
            current.failure = None;
        }
    }
    pub fn clear(&self) {
        let old = std::mem::take(&mut *self.slots());
        drop(old);
    }
}

/// How this desktop appears in the host's device list.
pub fn device_name() -> String {
    #[cfg(not(windows))]
    let run = |program: &str, args: &[&str]| {
        Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
    };
    #[cfg(target_os = "macos")]
    let name = run("scutil", &["--get", "ComputerName"]).or_else(|| run("hostname", &[]));
    #[cfg(windows)]
    let name = std::env::var("COMPUTERNAME").ok();
    #[cfg(not(any(target_os = "macos", windows)))]
    let name = std::fs::read_to_string("/etc/hostname")
        .ok()
        .or_else(|| run("hostname", &[]));
    let name: String = name
        .unwrap_or_default()
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect();
    if name.is_empty() {
        "Native Code desktop".into()
    } else {
        format!("Native Code on {name}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_requests_cannot_invalidate_a_newer_tunnel() {
        let tunnels = Tunnels::default();
        let slot = |generation| {
            Arc::new(Mutex::new(Slot {
                tunnel: None,
                failure: Some((Instant::now(), "keep".into())),
                generation,
            }))
        };
        let old = slot(1);
        tunnels.slots().insert("host".into(), old.clone());
        let old_lease = TunnelLease {
            endpoint: String::new(),
            slot: old,
            generation: 1,
        };
        let newer = slot(2);
        tunnels.slots().insert("host".into(), newer.clone());
        tunnels.invalidate("host", &old_lease);
        assert!(newer.lock().unwrap().failure.is_some());
        let stale_lease = TunnelLease {
            endpoint: String::new(),
            slot: newer.clone(),
            generation: 1,
        };
        tunnels.invalidate("host", &stale_lease);
        assert!(newer.lock().unwrap().failure.is_some());
        tunnels.invalidate(
            "host",
            &TunnelLease {
                generation: 2,
                ..stale_lease
            },
        );
        assert!(newer.lock().unwrap().failure.is_none());
    }
    // scripts/test-remote-ssh.py creates an isolated sshd, host and keypair.
    #[test]
    fn ssh_targets_cannot_inject_options_or_shell_commands() {
        for target in [
            "home",
            "me@mac-mini.local",
            "user@192.168.1.4",
            "user@[::1]",
        ] {
            assert!(validate_target(target, None).is_ok());
        }
        for target in [
            "",
            "-oProxyCommand=bad",
            "host;touch /tmp/x",
            "host\nname",
            "$(whoami)",
            "user@host command",
            "host/../../x",
            "ssh://user@host",
            "a@b@c",
        ] {
            assert!(validate_target(target, None).is_err(), "{target}");
        }
        assert!(validate_target("host", Some(0)).is_err());
        assert_eq!(shell_quote("a'b"), "'a'\\''b'");
    }
    #[test]
    fn bootstrap_accepts_windows_checkout_line_endings() {
        let lf_template = include_str!("remote_bootstrap.sh").replace("\r\n", "\n");
        let crlf_template = lf_template.replace('\n', "\r\n");
        let script = bootstrap_script_from_template(&crlf_template, None).unwrap();
        assert!(script.starts_with("set -eu\n"));
        assert!(!script.contains('\r'));
        assert_eq!(
            script,
            bootstrap_script_from_template(&lf_template, None).unwrap()
        );
    }
    #[test]
    fn bootstrap_only_trusts_our_own_versioned_and_checked_releases() {
        let script = bootstrap_script(None).unwrap();
        assert!(!script.contains("@@"));
        assert_eq!(script.matches("https://").count(), 1);
        assert!(script.contains(&format!(
            "'https://github.com/eSagraAI/native-code/releases/download/v{}'",
            env!("CARGO_PKG_VERSION")
        )));
        assert!(script.contains("--proto '=https'"));
        assert!(script.contains("checksum mismatch"));
        assert!(script.contains("version mismatch"));
        let upgrade = upgrade_script(None, 3774).unwrap();
        assert!(upgrade.starts_with("NATIVE_CODE_HOST_FORCE_UPGRADE=1"));
        assert!(pairing_script("Nick's $PC").contains("'Nick'\\''s $PC'"));
    }
    #[test]
    fn a_local_package_travels_inside_the_script() {
        let dir = tempfile::tempdir().unwrap();
        let package = Package::choose(dir.path(), "motd\nDarwin x86_64\n").unwrap();
        assert!(package.file.ends_with("native-code-host-darwin-x64.tar.gz"));
        assert!(bootstrap_script(Some(&package)).is_err());
        std::fs::write(&package.file, vec![7; 200]).unwrap();
        let script = bootstrap_script(Some(&package)).unwrap();
        assert!(script.contains("base64 --decode <<'NATIVE_CODE_PACKAGE'\nBwcH"));
        assert!(!script.contains("PACKAGE_SHA256=''"));
        assert!(Package::choose(dir.path(), "FreeBSD amd64").is_err());
    }
    #[test]
    fn remote_platform_probe_refuses_windows_and_accepts_unix() {
        for output in [
            "NATIVE_CODE_PLATFORM $env:OS Windows_NT $OS\r\n",
            "NATIVE_CODE_PLATFORM\r\nWindows_NT\r\n%OS%\r\n",
        ] {
            assert!(check_platform(output).unwrap_err().contains("Windows"));
        }
        assert!(check_platform("NATIVE_CODE_PLATFORM :OS %OS%\n").is_ok());
        assert!(check_platform("unrecognized shell").is_err());
    }
    #[test]
    fn a_password_is_asked_once_per_setup_unless_it_was_wrong() {
        let job = Job::new();
        let answer = |text: &'static str| {
            let job = job.clone();
            std::thread::spawn(move || {
                while job.view().prompt.is_none() {
                    std::thread::sleep(Duration::from_millis(5));
                }
                job.answer(&job.view().prompt.unwrap().id, text.into())
                    .unwrap();
            })
        };
        job.starts_ssh();
        let user = answer("wrong");
        assert_eq!(
            job.prompt("Unlock the key?".into(), false).unwrap(),
            "wrong"
        );
        user.join().unwrap();
        let user = answer("right");
        assert_eq!(
            job.prompt("Unlock the key?".into(), false).unwrap(),
            "right"
        );
        user.join().unwrap();
        job.starts_ssh();
        assert_eq!(
            job.prompt("Unlock the key?".into(), false).unwrap(),
            "right"
        );
    }
    #[test]
    fn device_names_are_bounded_single_lines() {
        let name = device_name();
        assert!(name.starts_with("Native Code"));
        assert!(name.chars().count() <= 100);
        assert!(!name.chars().any(char::is_control));
    }
    #[test]
    fn answers_must_match_the_current_prompt() {
        let job = Job::new();
        assert!(job.answer("old", "yes".into()).is_err());
        let waiter = job.clone();
        let thread = std::thread::spawn(move || waiter.prompt("Trust this host?".into(), true));
        while job.view().prompt.is_none() {
            std::thread::sleep(Duration::from_millis(5));
        }
        let prompt = job.view().prompt.unwrap();
        assert!(job.answer(&prompt.id, "arbitrary".into()).is_err());
        job.answer(&prompt.id, "yes".into()).unwrap();
        assert_eq!(thread.join().unwrap(), Some("yes".into()));
        assert!(job.answer(&prompt.id, "yes".into()).is_err());
    }
}
