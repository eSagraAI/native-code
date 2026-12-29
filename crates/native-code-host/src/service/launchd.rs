//! A per-user launchd agent. It belongs to the desktop session, because that
//! is where macOS lets a process see the screen and use the login keychain.
use super::{program, run, text, user_dir};
use crate::home::{Home, user_home, write_private};
use std::{path::PathBuf, process::Command};

pub const KIND: &str = "launchd";
const LABEL: &str = "ai.esagra.native-code-host";

fn domain() -> String {
    // SAFETY: getuid cannot fail.
    format!("gui/{}", unsafe { libc::getuid() })
}

fn launchctl(args: &[&str]) -> Result<std::process::Output, String> {
    run(Command::new("/bin/launchctl").args(args))
}

fn agent() -> Result<PathBuf, String> {
    Ok(user_dir("Library/LaunchAgents")?.join(format!("{LABEL}.plist")))
}

fn loaded() -> Result<bool, String> {
    Ok(launchctl(&["print", &format!("{}/{LABEL}", domain())])?
        .status
        .success())
}

pub fn installed() -> Result<bool, String> {
    Ok(agent()?.is_file())
}

pub fn plist(home: &Home, port: u16) -> Result<Vec<u8>, String> {
    let user = user_home()?;
    let mut agent = plist::Dictionary::new();
    agent.insert("Label".into(), LABEL.into());
    let arguments: Vec<plist::Value> = [
        program(home).to_string_lossy().into_owned(),
        "serve".into(),
        "--port".into(),
        port.to_string(),
    ]
    .into_iter()
    .map(plist::Value::String)
    .collect();
    agent.insert("ProgramArguments".into(), arguments.into());
    agent.insert("RunAtLoad".into(), true.into());
    agent.insert("KeepAlive".into(), true.into());
    agent.insert("ThrottleInterval".into(), 10.into());
    agent.insert("ProcessType".into(), "Interactive".into());
    agent.insert("ExitTimeOut".into(), 15.into());
    agent.insert("Umask".into(), 0o077.into());
    let log = home.log().to_string_lossy().into_owned();
    agent.insert("StandardOutPath".into(), log.clone().into());
    agent.insert("StandardErrorPath".into(), log.into());
    agent.insert(
        "WorkingDirectory".into(),
        user.to_string_lossy().into_owned().into(),
    );
    let mut environment = plist::Dictionary::new();
    environment.insert(
        "PATH".into(),
        format!(
            "{}/.local/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin",
            user.display()
        )
        .into(),
    );
    agent.insert("EnvironmentVariables".into(), environment.into());
    let mut bytes = Vec::new();
    plist::Value::Dictionary(agent)
        .to_writer_xml(&mut bytes)
        .map_err(|error| error.to_string())?;
    Ok(bytes)
}

pub fn install(home: &Home, port: u16) -> Result<(), String> {
    if !launchctl(&["print", &domain()])?.status.success() {
        return Err("Sign in at the Mac's desktop once, so its background service can start, then try again.".into());
    }
    let path = agent()?;
    write_private(&path, &plist(home, port)?)?;
    let target = format!("{}/{LABEL}", domain());
    launchctl(&["enable", &target])?;
    let started = launchctl(&["bootstrap", &domain(), &path.to_string_lossy()])?;
    if !started.status.success() && !loaded()? {
        return Err(format!(
            "macOS did not start the service: {}",
            text(&started)
        ));
    }
    Ok(())
}

/// A login agent runs for as long as its user is signed in at the Mac.
pub fn notice() -> Option<&'static str> {
    None
}

pub fn stop(_: &Home) -> Result<(), String> {
    if loaded()? {
        let stopped = launchctl(&["bootout", &format!("{}/{LABEL}", domain())])?;
        // 36 means it is on its way out; the caller waits for that.
        if !stopped.status.success() && stopped.status.code() != Some(36) && loaded()? {
            return Err(format!(
                "macOS did not stop the service: {}",
                text(&stopped)
            ));
        }
    }
    Ok(())
}

pub fn uninstall(_: &Home) -> Result<(), String> {
    match std::fs::remove_file(agent()?) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
        _ => Ok(()),
    }
}
