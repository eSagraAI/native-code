//! A systemd user service that lingers, so it starts with the machine and not
//! with a login. Containers and other systems whose systemd does not take
//! user services get a detached process, started again after each restart.
use super::{detach, program, run, terminate, text, user_dir};
use crate::home::{Home, user_home, write_private};
use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
    time::Duration,
};

pub const KIND: &str = "systemd";
const UNIT: &str = "native-code-host.service";
/// Left when we turned lingering on, so that removing the service turns off
/// only what installing it changed.
const LINGER: &str = "linger-enabled";

fn systemctl(args: &[&str]) -> Result<Output, String> {
    let mut command = Command::new("systemctl");
    if std::env::var_os("XDG_RUNTIME_DIR").is_none() {
        // SAFETY: getuid cannot fail.
        let runtime = format!("/run/user/{}", unsafe { libc::getuid() });
        command.env(
            "DBUS_SESSION_BUS_ADDRESS",
            format!("unix:path={runtime}/bus"),
        );
        command.env("XDG_RUNTIME_DIR", runtime);
    }
    run(command.arg("--user").args(args))
}

fn available() -> bool {
    Path::new("/run/systemd/system").is_dir()
}

/// Lingering starts the user's service manager, which takes a moment.
fn takes_user_services() -> bool {
    (0..25).any(|attempt| {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(200));
        }
        systemctl(&["show-environment"]).is_ok_and(|output| output.status.success())
    })
}

fn loginctl(action: &str) -> Result<Output, String> {
    run(Command::new("loginctl").arg(action))
}

fn lingers() -> bool {
    let user = run(Command::new("id").arg("-un")).map(|output| text(&output));
    user.is_ok_and(|user| Path::new("/var/lib/systemd/linger").join(user).exists())
}

fn unit_path() -> Result<PathBuf, String> {
    Ok(user_dir(".config/systemd/user")?.join(UNIT))
}

fn quoted(path: &Path) -> String {
    let path = path.to_string_lossy();
    format!(
        "\"{}\"",
        path.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('%', "%%")
            .replace('$', "$$")
    )
}

pub fn unit(home: &Home, port: u16) -> Result<String, String> {
    let log = home.log().to_string_lossy().replace('%', "%%");
    let local = user_home()?
        .join(".local/bin")
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%");
    Ok(format!(
        "[Unit]\n\
         Description=Native Code Host\n\
         \n\
         [Service]\n\
         ExecStart={} serve --port {port}\n\
         Environment=\"PATH={local}:/usr/local/bin:/usr/bin:/bin:/usr/local/sbin:/usr/sbin:/sbin\"\n\
         Restart=on-failure\n\
         RestartSec=5\n\
         TimeoutStopSec=15\n\
         KillMode=mixed\n\
         UMask=0077\n\
         StandardOutput=append:{log}\n\
         StandardError=append:{log}\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n",
        quoted(&program(home))
    ))
}

pub fn installed() -> Result<bool, String> {
    Ok(unit_path()?.is_file())
}

fn checked(args: &[&str]) -> Result<(), String> {
    let output = systemctl(args)?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!("systemctl {}: {}", args.join(" "), text(&output)))
    }
}

pub fn install(home: &Home, port: u16) -> Result<(), String> {
    if !available() {
        return detach(home, port);
    }
    if !lingers() {
        let lingering = loginctl("enable-linger")?;
        if lingering.status.success() {
            write_private(&home.root.join(LINGER), b"")?;
        } else {
            crate::log::write(&format!(
                "The host will stop when you log out, because lingering could not be enabled: {}",
                text(&lingering)
            ));
        }
    }
    if !takes_user_services() {
        crate::log::write(
            "systemd takes no services from this user, so the host will not start again by itself after a restart",
        );
        return detach(home, port);
    }
    write_private(&unit_path()?, unit(home, port)?.as_bytes())?;
    checked(&["daemon-reload"])?;
    checked(&["enable", UNIT])?;
    checked(&["restart", UNIT])
}

pub fn notice() -> Option<&'static str> {
    if !installed().unwrap_or(false) {
        Some(
            "This machine has no systemd user services, so the host has to be started again after a restart: connect again from Native Code.",
        )
    } else if !lingers() {
        Some(
            "The host stops when you sign out of this machine. To keep it running, run there: sudo loginctl enable-linger $USER",
        )
    } else {
        None
    }
}

pub fn stop(home: &Home) -> Result<(), String> {
    if available() && installed()? {
        checked(&["stop", UNIT])?;
    }
    terminate(home);
    Ok(())
}

pub fn uninstall(home: &Home) -> Result<(), String> {
    if !installed()? {
        return Ok(());
    }
    let unit = unit_path()?;
    if available() {
        systemctl(&["disable", UNIT])?;
    }
    std::fs::remove_file(unit).map_err(|error| error.to_string())?;
    if available() {
        checked(&["daemon-reload"])?;
        let marker = home.root.join(LINGER);
        if marker.exists() {
            let settled = loginctl("disable-linger")?;
            if !settled.status.success() {
                crate::log::write(
                    "Lingering stays on for this user. To turn it off: loginctl disable-linger",
                );
            }
            std::fs::remove_file(marker).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}
