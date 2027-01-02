//! A per-user login entry for Windows. There is no unprivileged service
//! manager here: `schtasks /SC ONLOGON` is denied without an elevated token,
//! so the host registers a value under
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` (which every desktop
//! app starts from at sign-in) and starts now as a detached process. `stop`
//! ends the running process; `uninstall` removes the login entry. Everything
//! works in the signed-in user's session without administrator rights.
use super::{detach, program, run, terminate, text};
use crate::home::Home;
use std::process::Command;

pub const KIND: &str = "run-key";
const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "Native Code Host";

/// The command Windows runs at sign-in. Quoting the executable keeps paths
/// with spaces intact; `serve` enables the relay when `relay.json` exists.
pub fn command_line(home: &Home, port: u16) -> String {
    format!("\"{}\" serve --port {port}", program(home).display())
}

fn add_args(home: &Home, port: u16) -> Vec<String> {
    vec![
        "add".into(),
        KEY.into(),
        "/v".into(),
        NAME.into(),
        "/t".into(),
        "REG_SZ".into(),
        "/d".into(),
        command_line(home, port),
        "/f".into(),
    ]
}

fn query_args() -> Vec<String> {
    vec!["query".into(), KEY.into(), "/v".into(), NAME.into()]
}

fn delete_args() -> Vec<String> {
    vec![
        "delete".into(),
        KEY.into(),
        "/v".into(),
        NAME.into(),
        "/f".into(),
    ]
}

fn reg(args: &[String]) -> Result<std::process::Output, String> {
    run(Command::new("reg").args(args))
}

pub fn installed() -> Result<bool, String> {
    Ok(reg(&query_args())?.status.success())
}

pub fn install(home: &Home, port: u16) -> Result<(), String> {
    let output = reg(&add_args(home, port))?;
    if !output.status.success() {
        return Err(format!(
            "Windows did not save the host at sign-in: {}",
            text(&output)
        ));
    }
    detach(home, port)
}

pub fn notice() -> Option<&'static str> {
    None
}

pub fn stop(home: &Home) -> Result<(), String> {
    terminate(home);
    Ok(())
}

pub fn uninstall(_: &Home) -> Result<(), String> {
    if !installed()? {
        return Ok(());
    }
    let output = reg(&delete_args())?;
    if !output.status.success() && installed()? {
        return Err(format!(
            "Windows did not remove the host at sign-in: {}",
            text(&output)
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn home(dir: &std::path::Path) -> Home {
        Home {
            root: dir.join("host"),
            bots: dir.join("Bots"),
            executable: PathBuf::from(r"C:\Program Files\Native Code\native-code-host.exe"),
        }
    }

    #[test]
    fn login_command_quotes_the_executable_and_passes_the_port() {
        let dir = tempfile::tempdir().unwrap();
        let home = home(dir.path());
        assert_eq!(
            command_line(&home, 41234),
            r#""C:\Program Files\Native Code\native-code-host.exe" serve --port 41234"#
        );
    }

    #[test]
    fn installed_launcher_wins_over_the_current_executable() {
        let dir = tempfile::tempdir().unwrap();
        let home = home(dir.path());
        let launcher = home.launcher();
        std::fs::create_dir_all(launcher.parent().unwrap()).unwrap();
        std::fs::write(&launcher, b"").unwrap();
        assert!(command_line(&home, 3774).starts_with(&format!("\"{}\"", launcher.display())));
    }

    #[test]
    fn registry_arguments_target_the_per_user_run_value() {
        let dir = tempfile::tempdir().unwrap();
        let home = home(dir.path());
        let add = add_args(&home, 3774);
        assert_eq!(add[0], "add");
        assert_eq!(
            add[1],
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run"
        );
        assert_eq!(&add[2..5], ["/v", "Native Code Host", "/t"]);
        assert_eq!(&add[5..7], ["REG_SZ", "/d"]);
        assert!(add[7].contains("serve --port 3774"));
        assert_eq!(add[8], "/f");
        assert_eq!(query_args(), ["query", KEY, "/v", NAME]);
        assert_eq!(delete_args(), ["delete", KEY, "/v", NAME, "/f"]);
    }
}
