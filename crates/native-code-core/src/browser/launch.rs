//! Starts the app's isolated headless Chromium-family engine (Edge, Chrome,
//! Brave or Chromium). The user's own browser profile is never opened.
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub struct BrowserLaunch {
    pub child: Child,
    pub pid: u32,
    pub ws_url: String,
}

impl BrowserLaunch {
    pub fn kill(&mut self) {
        kill_tree(self.pid, &mut self.child);
    }
}

pub fn discover_executable() -> Result<PathBuf, String> {
    // `NATIVE_CODE_BROWSER_EXECUTABLE` is reserved for the provider capability:
    // it points at the Native Code binary, never at the Chromium engine.
    if let Some(path) = std::env::var_os("NATIVE_CODE_CHROMIUM_PATH").filter(|p| !p.is_empty()) {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Ok(path);
        }
        return Err(format!(
            "NATIVE_CODE_CHROMIUM_PATH points to a missing file: {}",
            path.display()
        ));
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    {
        let program_files = std::env::var_os("ProgramFiles").map(PathBuf::from);
        let program_files_x86 = std::env::var_os("ProgramFiles(x86)").map(PathBuf::from);
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        for base in [program_files_x86.as_ref(), program_files.as_ref()]
            .into_iter()
            .flatten()
        {
            candidates.push(base.join("Microsoft/Edge/Application/msedge.exe"));
            candidates.push(base.join("Google/Chrome/Application/chrome.exe"));
            candidates.push(base.join("BraveSoftware/Brave-Browser/Application/brave.exe"));
            candidates.push(base.join("Chromium/Application/chrome.exe"));
        }
        if let Some(local) = &local {
            candidates.push(local.join("Microsoft/Edge/Application/msedge.exe"));
            candidates.push(local.join("Google/Chrome/Application/chrome.exe"));
            candidates.push(local.join("Chromium/Application/chrome.exe"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        for app in [
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Chromium.app/Contents/MacOS/Chromium",
            "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
        ] {
            candidates.push(PathBuf::from(app));
        }
    }
    #[cfg(target_os = "linux")]
    {
        let path = std::env::var_os("PATH").unwrap_or_default();
        for dir in std::env::split_paths(&path) {
            for name in [
                "google-chrome",
                "google-chrome-stable",
                "microsoft-edge",
                "microsoft-edge-stable",
                "chromium",
                "chromium-browser",
                "brave-browser",
            ] {
                candidates.push(dir.join(name));
            }
        }
    }
    candidates
        .into_iter()
        .find(|path| path.is_file())
        .ok_or_else(|| {
            "No Chromium-family browser was found. Install Microsoft Edge, Google Chrome or Brave, or set NATIVE_CODE_CHROMIUM_PATH to a Chromium executable."
                .to_owned()
        })
}

pub fn browser_label(executable: &Path) -> String {
    let name = executable
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or("Chromium")
        .to_ascii_lowercase();
    if name.contains("msedge") || name.contains("edge") {
        "Microsoft Edge".into()
    } else if name.contains("chrome") {
        "Google Chrome".into()
    } else if name.contains("brave") {
        "Brave".into()
    } else if name.contains("chromium") {
        "Chromium".into()
    } else {
        executable
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or("Chromium")
            .to_owned()
    }
}

pub fn launch(profile_dir: &Path, executable: &Path) -> Result<BrowserLaunch, String> {
    fs::create_dir_all(profile_dir).map_err(|e| {
        format!(
            "Cannot create the isolated browser profile at {}: {e}",
            profile_dir.display()
        )
    })?;
    let port_file = profile_dir.join("DevToolsActivePort");
    let _ = fs::remove_file(&port_file);
    let log_path = profile_dir
        .parent()
        .unwrap_or(profile_dir)
        .join("browser-launch.log");
    let log = fs::File::create(&log_path).map_err(|e| {
        format!(
            "Cannot create the browser log at {}: {e}",
            log_path.display()
        )
    })?;
    let log_err = log.try_clone().map_err(|e| e.to_string())?;
    let mut command = Command::new(executable);
    command
        .arg("--headless=new")
        .arg("--remote-debugging-port=0")
        .arg(format!("--user-data-dir={}", profile_dir.display()))
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--disable-background-networking")
        .arg("--disable-sync")
        .arg("--disable-extensions")
        .arg("--disable-component-extensions-with-background-pages")
        .arg("--disable-default-apps")
        .arg("--disable-popup-blocking")
        .arg("--disable-background-timer-throttling")
        .arg("--disable-backgrounding-occluded-windows")
        .arg("--disable-renderer-backgrounding")
        .arg("--disable-features=Translate,msEdgeSidebarV2,msEdgeIdentityFRE,msEdgeFirstRunExperience,EdgeCollections,msEdgeSplitScreen,msEdgeWorkspaces")
        .arg("--force-device-scale-factor=1")
        .arg("--window-size=1280,900")
        .arg("--autoplay-policy=no-user-gesture-required")
        .arg("--mute-audio")
        .arg("--password-store=basic")
        .arg("about:blank")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(log_err));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("Could not start {}: {e}", executable.display()))?;
    let pid = child.id();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(ws_url) = read_active_port(&port_file) {
            return Ok(BrowserLaunch { child, pid, ws_url });
        }
        if let Ok(Some(status)) = child.try_wait() {
            let tail = log_tail(&log_path);
            return Err(format!(
                "{} exited during startup ({status}). {tail}",
                browser_label(executable)
            ));
        }
        if Instant::now() >= deadline {
            kill_tree(pid, &mut child);
            let tail = log_tail(&log_path);
            return Err(format!(
                "{} did not open its DevTools port within 20s. The isolated profile may be locked by another process. {tail}",
                browser_label(executable)
            ));
        }
        thread::sleep(Duration::from_millis(80));
    }
}

fn read_active_port(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let port: u16 = lines.next()?.parse().ok()?;
    let browser_path = lines.next()?;
    if !browser_path.starts_with("/devtools/") {
        return None;
    }
    Some(format!("ws://127.0.0.1:{port}{browser_path}"))
}

fn log_tail(path: &Path) -> String {
    let text = fs::read_to_string(path).unwrap_or_default();
    let tail: String = text
        .lines()
        .rev()
        .filter(|line| !line.trim().is_empty())
        .take(3)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join(" | ");
    if tail.is_empty() {
        String::new()
    } else {
        format!("Log: {}", tail.chars().take(400).collect::<String>())
    }
}

pub fn kill_tree(pid: u32, child: &mut Child) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

pub fn open_with_os(path: &Path, reveal: bool) -> Result<(), String> {
    if !path.exists() {
        return Err(format!("File no longer exists: {}", path.display()));
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut command = if reveal {
            let mut command = Command::new("explorer.exe");
            command.arg(format!("/select,{}", path.display()));
            command
        } else {
            let mut command = Command::new("explorer.exe");
            command.arg(path);
            command
        };
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("Could not open {}: {e}", path.display()))?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        let mut command = Command::new("open");
        if reveal {
            command.arg("-R");
        }
        command.arg(path);
        command.spawn().map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let target = if reveal {
            path.parent().unwrap_or(path)
        } else {
            path
        };
        Command::new("xdg-open")
            .arg(target)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}
