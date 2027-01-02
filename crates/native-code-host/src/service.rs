//! Keeps the host running in the background: a launchd agent on macOS, a
//! systemd user service on Linux, a per-user Run entry on Windows, and a
//! detached process where none of those exists.
use crate::home::{Home, write_private};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    process::{Command, Output},
    time::{Duration, Instant},
};

const READY_WITHIN: Duration = Duration::from_secs(20);

#[cfg(target_os = "macos")]
#[path = "service/launchd.rs"]
mod manager;
#[cfg(target_os = "linux")]
#[path = "service/systemd.rs"]
mod manager;
#[cfg(target_os = "windows")]
#[path = "service/windows.rs"]
mod manager;
#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
mod manager {
    use super::*;
    const UNSUPPORTED: &str = "Native Code Host runs as a service on macOS, Linux and Windows only";
    pub const KIND: &str = "none";
    pub fn installed() -> Result<bool, String> {
        Ok(false)
    }
    pub fn install(_: &Home, _: u16) -> Result<(), String> {
        Err(UNSUPPORTED.into())
    }
    pub fn notice() -> Option<&'static str> {
        None
    }
    pub fn stop(_: &Home) -> Result<(), String> {
        Err(UNSUPPORTED.into())
    }
    pub fn uninstall(_: &Home) -> Result<(), String> {
        Err(UNSUPPORTED.into())
    }
}

/// What a serving host leaves for its command line.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Running {
    pub pid: u32,
    pub port: u16,
    pub version: String,
}

/// The host that serves this data directory now. The lock tells a live one
/// from the file a crash left behind.
pub fn running(home: &Home) -> Option<Running> {
    if home.own().is_ok() {
        return None;
    }
    serde_json::from_slice(&std::fs::read(home.running()).ok()?).ok()
}

pub fn announce(home: &Home, port: u16) -> Result<(), String> {
    let running = Running {
        pid: std::process::id(),
        port,
        version: env!("CARGO_PKG_VERSION").into(),
    };
    write_private(&home.running(), json!(running).to_string().as_bytes())
}

fn run(command: &mut Command) -> Result<Output, String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Do not flash a console window when the CLI runs `reg` from a GUI shell.
        command.creation_flags(0x0800_0000);
    }
    command
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| {
            format!(
                "Cannot run {}: {error}",
                command.get_program().to_string_lossy()
            )
        })
}

fn text(output: &Output) -> String {
    let text = if output.stderr.is_empty() {
        &output.stdout
    } else {
        &output.stderr
    };
    String::from_utf8_lossy(text).trim().to_owned()
}

/// The program the service starts: the installer's launcher when this copy
/// was installed, so an update only has to move the launcher.
fn program(home: &Home) -> PathBuf {
    let launcher = home.launcher();
    if launcher.is_file() {
        launcher
    } else {
        home.executable.clone()
    }
}

fn wait_until_ready(home: &Home, port: u16) -> Result<Running, String> {
    let deadline = Instant::now() + READY_WITHIN;
    loop {
        if let Some(running) = running(home)
            && running.port == port
            && running.version == env!("CARGO_PKG_VERSION")
            && std::net::TcpStream::connect(("127.0.0.1", port)).is_ok()
        {
            return Ok(running);
        }
        if Instant::now() > deadline {
            let log = std::fs::read_to_string(home.log()).unwrap_or_default();
            let last = log.lines().rev().find(|line| !line.trim().is_empty());
            return Err(format!(
                "The host did not start. {}",
                last.unwrap_or("Its log is empty.")
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn wait_until_stopped(home: &Home) -> Result<(), String> {
    let deadline = Instant::now() + READY_WITHIN;
    while running(home).is_some() {
        if Instant::now() > deadline {
            return Err("The host is still finishing its work; try again in a moment".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

/// What keeps the host from always being there, for the person to settle.
pub fn notice() -> Option<&'static str> {
    manager::notice()
}

pub fn install(home: &Home, port: u16) -> Result<Value, String> {
    crate::log::trim(home);
    drop(crate::home::private_file(&home.log())?);
    manager::stop(home)?;
    wait_until_stopped(home)?;
    manager::install(home, port)?;
    wait_until_ready(home, port)?;
    status(home)
}

pub fn restart(home: &Home) -> Result<Value, String> {
    let port = running(home).map_or(crate::home::DEFAULT_PORT, |running| running.port);
    install(home, port)
}

pub fn uninstall(home: &Home) -> Result<Value, String> {
    manager::stop(home)?;
    wait_until_stopped(home)?;
    manager::uninstall(home)?;
    let _ = std::fs::remove_file(home.running());
    status(home)
}

pub fn status(home: &Home) -> Result<Value, String> {
    let running = running(home);
    Ok(json!({
        "service": manager::KIND,
        "installed": manager::installed()?,
        "running": running.is_some(),
        "pid": running.as_ref().map(|running| running.pid),
        "port": running.as_ref().map(|running| running.port),
        "version": running.as_ref().map(|running| running.version.clone()),
        "log": home.log(),
    }))
}

/// Starts the host outside any service manager, in its own session.
#[cfg(target_os = "linux")]
fn detach(home: &Home, port: u16) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    let log = crate::home::private_file(&home.log())?;
    let mut command = Command::new(program(home));
    command
        .args(["serve", "--port", &port.to_string()])
        .stdin(std::process::Stdio::null())
        .stdout(log.try_clone().map_err(|error| error.to_string())?)
        .stderr(log);
    // SAFETY: setsid only touches the new process and is async-signal-safe.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    command
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Cannot start the host: {error}"))
}

/// Starts the host outside any service manager, in its own session.
#[cfg(target_os = "windows")]
fn detach(home: &Home, port: u16) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    crate::windows::detach_standard_handles();
    let log = crate::home::private_file(&home.log())?;
    let mut command = Command::new(program(home));
    command
        .args(["serve", "--port", &port.to_string()])
        .stdin(std::process::Stdio::null())
        .stdout(log.try_clone().map_err(|error| error.to_string())?)
        .stderr(log)
        .creation_flags(DETACHED_PROCESS | CREATE_NO_WINDOW);
    command
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Cannot start the host: {error}"))
}

/// Asks a host no service manager owns to finish and leave.
#[cfg(target_os = "linux")]
fn terminate(home: &Home) {
    if let Some(running) = running(home) {
        // SAFETY: the lock proves that this process is our live host.
        unsafe {
            libc::kill(running.pid as i32, libc::SIGTERM);
        }
    }
}

/// Ends a host no service manager owns on Windows.
#[cfg(target_os = "windows")]
fn terminate(home: &Home) {
    if let Some(running) = running(home) {
        crate::windows::terminate_process(running.pid);
    }
}

#[cfg(unix)]
fn user_dir(path: &str) -> Result<PathBuf, String> {
    let path = crate::home::user_home()?.join(path);
    if !path.is_dir() {
        crate::home::private_dir(&path)?;
    }
    Ok(path)
}
