//! What this computer is, and keeping it awake while it works.
use crate::{engine::Engine, policy::Policy};
use native_code_core::computer;
use serde_json::{Value, json};
use std::{
    process::{Child, Command, Stdio},
    sync::LazyLock,
};

pub fn name() -> String {
    static NAME: LazyLock<String> = LazyLock::new(|| {
        #[cfg(target_os = "macos")]
        if let Some(name) = output("/usr/sbin/scutil", &["--get", "ComputerName"]) {
            return name;
        }
        hostname::get()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|_| "Remote machine".into())
    });
    NAME.clone()
}

#[cfg(target_os = "macos")]
fn output(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (output.status.success() && !text.is_empty()).then_some(text)
}

pub fn os_version() -> String {
    static VERSION: LazyLock<String> = LazyLock::new(|| {
        #[cfg(target_os = "macos")]
        {
            let version = output("/usr/bin/sw_vers", &["-productVersion"]);
            format!("macOS {}", version.unwrap_or_default())
                .trim()
                .to_owned()
        }
        #[cfg(not(target_os = "macos"))]
        {
            let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
            release
                .lines()
                .find_map(|line| line.strip_prefix("PRETTY_NAME="))
                .map(|name| name.trim_matches('"').to_owned())
                .unwrap_or_else(|| crate::tools::platform_name().into())
        }
    });
    VERSION.clone()
}

/// Held by a running turn: a Mac left alone would go to sleep under it.
pub struct Awake(Option<Child>);

impl Drop for Awake {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub fn stay_awake() -> Awake {
    if !cfg!(target_os = "macos") {
        return Awake(None);
    }
    Awake(
        Command::new("/usr/bin/caffeinate")
            .args(["-i", "-w", &std::process::id().to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok(),
    )
}

fn computer_allowed(engine: &Engine) -> Result<bool, String> {
    Ok(Policy::load(&engine.store())?.computer)
}

pub fn computer_status(engine: &Engine) -> Result<Value, String> {
    let allowed = computer_allowed(engine)?;
    let service = computer::global().ok_or("Computer Use is not available on this machine")?;
    let status = if allowed {
        service.refresh_status()
    } else {
        service.status()
    };
    Ok(json!({"allowed":allowed,"status":status}))
}

pub fn install_computer(engine: &Engine) -> Result<Value, String> {
    if !computer_allowed(engine)? {
        return Err("Allow Computer Use on this machine first".into());
    }
    computer::global()
        .ok_or("Computer Use is not available on this machine")?
        .install_managed()?;
    engine.store().audit("computer.install", &json!({}))?;
    computer_status(engine)
}

/// Shows the driver's own window on this Mac, asking for what macOS withholds.
pub fn ask_for_privacy(engine: &Engine) -> Result<Value, String> {
    if !computer_allowed(engine)? {
        return Err("Allow Computer Use on this machine first".into());
    }
    computer::global()
        .ok_or("Computer Use is not available on this machine")?
        .request_privacy()?;
    engine.store().audit("computer.ask", &json!({}))?;
    Ok(json!({}))
}
