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
    pid_file: PathBuf,
    #[cfg(windows)]
    _job: Option<JobGuard>,
}

impl BrowserLaunch {
    pub fn kill(&mut self) {
        kill_tree(self.pid, &mut self.child);
        let _ = fs::remove_file(&self.pid_file);
    }
}

#[cfg(windows)]
struct JobGuard {
    handle: windows_sys::Win32::Foundation::HANDLE,
}

// The job handle is only ever closed on drop; no thread touches the handle.
#[cfg(windows)]
unsafe impl Send for JobGuard {}

#[cfg(windows)]
impl Drop for JobGuard {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.handle) };
    }
}

/// Assigns the browser process to a kill-on-close Job Object so an abruptly
/// terminated app (crash, Task Manager, killed test run) cannot leave the
/// engine running and holding the isolated profile lock.
#[cfg(windows)]
fn attach_kill_on_close_job(child: &Child) -> Option<JobGuard> {
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return None;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let configured = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const c_void,
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        let assigned =
            configured != 0 && AssignProcessToJobObject(job, child.as_raw_handle() as HANDLE) != 0;
        if !assigned {
            CloseHandle(job);
            return None;
        }
        Some(JobGuard { handle: job })
    }
}

fn pid_path(profile_dir: &Path) -> PathBuf {
    profile_dir
        .parent()
        .unwrap_or(profile_dir)
        .join("browser.pid")
}

fn write_pid_file(pid_file: &Path, pid: u32) {
    let _ = fs::write(pid_file, format!("{pid}\n"));
}

/// Stops every headless engine process whose command line still points at this
/// isolated profile, waits briefly for exit and clears the stale pid/port
/// files. Returns how many root processes were terminated.
pub fn reclaim_profile_processes(profile_dir: &Path) -> usize {
    let pids = profile_processes(profile_dir);
    for pid in &pids {
        kill_pid_tree(*pid);
    }
    if !pids.is_empty() {
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            thread::sleep(Duration::from_millis(120));
            if profile_processes(profile_dir).is_empty() {
                break;
            }
        }
    }
    let _ = fs::remove_file(pid_path(profile_dir));
    let _ = fs::remove_file(profile_dir.join("DevToolsActivePort"));
    pids.len()
}

fn user_data_dir_of(command_line: &str) -> Option<String> {
    let marker = "--user-data-dir=";
    let idx = command_line.find(marker)?;
    let rest = &command_line[idx + marker.len()..];
    let value = if let Some(stripped) = rest.strip_prefix('"') {
        stripped.split('"').next().unwrap_or("")
    } else {
        rest.split_whitespace().next().unwrap_or("")
    };
    Some(value.to_owned())
}

fn normalize_profile_path(path: &str) -> String {
    let replaced = if cfg!(windows) {
        path.replace('/', "\\")
    } else {
        path.to_string()
    };
    let trimmed = replaced.trim_end_matches(['\\', '/']).to_owned();
    if cfg!(windows) {
        trimmed.to_ascii_lowercase()
    } else {
        trimmed
    }
}

fn same_profile(command_line: &str, profile_dir: &Path) -> bool {
    let Some(dir) = user_data_dir_of(command_line) else {
        return false;
    };
    normalize_profile_path(&dir) == normalize_profile_path(&profile_dir.display().to_string())
}

/// PID/command-line pairs printed by the OS process scan.
fn parse_process_lines(output: &str, profile_dir: &Path) -> Vec<u32> {
    let current = std::process::id();
    let mut pids = Vec::new();
    for line in output.lines() {
        let Some((pid_text, command_line)) = line.split_once('\t') else {
            continue;
        };
        let Ok(pid) = pid_text.trim().parse::<u32>() else {
            continue;
        };
        if pid != current && same_profile(command_line, profile_dir) && !pids.contains(&pid) {
            pids.push(pid);
        }
    }
    pids
}

#[cfg(windows)]
fn profile_processes(profile_dir: &Path) -> Vec<u32> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const SCRIPT: &str = r#"Get-CimInstance Win32_Process -Filter "Name = 'msedge.exe' OR Name = 'chrome.exe' OR Name = 'brave.exe' OR Name = 'chromium.exe'" | ForEach-Object { if ($_.CommandLine) { "$($_.ProcessId)`t$($_.CommandLine)" } }"#;
    let output = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    match output {
        Ok(out) => parse_process_lines(&String::from_utf8_lossy(&out.stdout), profile_dir),
        Err(_) => Vec::new(),
    }
}

#[cfg(not(windows))]
fn profile_processes(profile_dir: &Path) -> Vec<u32> {
    let output = Command::new("ps")
        .args(["-eo", "pid=,args="])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output();
    let Ok(out) = output else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut pairs = String::with_capacity(text.len());
    for line in text.lines() {
        let trimmed = line.trim_start();
        if let Some((pid, command_line)) = trimmed.split_once(char::is_whitespace) {
            pairs.push_str(pid);
            pairs.push('\t');
            pairs.push_str(command_line.trim_start());
            pairs.push('\n');
        }
    }
    parse_process_lines(&pairs, profile_dir)
}

fn kill_pid_tree(pid: u32) {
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
    #[cfg(not(windows))]
    {
        let _ = Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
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
    let pid_file = pid_path(profile_dir);
    let port_file = profile_dir.join("DevToolsActivePort");
    // A previous app or test run may have died without stopping its headless
    // engine. That orphan keeps the Chromium profile lock and makes every new
    // launch exit early (profile in use), so reclaim the profile before starting.
    if pid_file.exists() {
        reclaim_profile_processes(profile_dir);
    }
    let _ = fs::remove_file(&port_file);
    match launch_once(profile_dir, executable, &pid_file) {
        Ok(launched) => {
            write_pid_file(&pid_file, launched.pid);
            Ok(launched)
        }
        Err(first) => {
            // Orphans from builds without a pid file (or a crash mid-write)
            // can still hold the profile: reclaim once and retry.
            if reclaim_profile_processes(profile_dir) > 0 {
                let _ = fs::remove_file(&port_file);
                match launch_once(profile_dir, executable, &pid_file) {
                    Ok(launched) => {
                        write_pid_file(&pid_file, launched.pid);
                        Ok(launched)
                    }
                    Err(second) => Err(second),
                }
            } else {
                Err(first)
            }
        }
    }
}

fn launch_once(
    profile_dir: &Path,
    executable: &Path,
    pid_file: &Path,
) -> Result<BrowserLaunch, String> {
    let port_file = profile_dir.join("DevToolsActivePort");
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
    #[cfg(windows)]
    let job = attach_kill_on_close_job(&child);
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(ws_url) = read_active_port(&port_file) {
            return Ok(BrowserLaunch {
                child,
                pid,
                ws_url,
                pid_file: pid_file.to_path_buf(),
                #[cfg(windows)]
                _job: job,
            });
        }
        if let Ok(Some(status)) = child.try_wait() {
            let tail = log_tail(&log_path);
            let hint = if status.code() == Some(21) {
                " The isolated profile is locked by another browser process."
            } else {
                ""
            };
            return Err(format!(
                "{} exited during startup ({status}).{hint} {tail}",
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_scan_matches_only_the_exact_isolated_profile() {
        let profile = if cfg!(windows) {
            Path::new(r"C:\Users\Ana\AppData\Local\Temp\nc-test\browser\profile")
        } else {
            Path::new("/tmp/nc-test/browser/profile")
        };
        let wanted = format!(
            "111\tmsedge.exe --headless=new --user-data-dir=\"{}\" --no-first-run",
            profile.display()
        );
        let separator = if cfg!(windows) { '\\' } else { '/' };
        let sibling = format!(
            "222\tmsedge.exe --headless=new --user-data-dir={}{}sibling --no-first-run",
            profile.display(),
            separator
        );
        let unquoted = format!(
            "333\tchrome.exe --headless=new --user-data-dir={} about:blank",
            profile.display()
        );
        let output = format!("{wanted}\n{sibling}\n{unquoted}\n");
        assert_eq!(parse_process_lines(&output, profile), vec![111, 333]);
    }

    #[test]
    fn process_scan_ignores_processes_without_the_isolated_profile() {
        let profile = Path::new("/tmp/nc-test/browser/profile");
        let output = "444\tmsedge.exe --type=renderer --no-sandbox\n555\tmsedge.exe --user-data-dir=/tmp/other/profile\nnot-a-pid\tmsedge.exe --user-data-dir=/tmp/nc-test/browser/profile\n";
        assert!(parse_process_lines(output, profile).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn launch_recovers_a_profile_held_by_an_orphan_engine() {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let Ok(engine) = discover_executable() else {
            return; // No Chromium-family engine installed: nothing to exercise.
        };
        let root = std::env::temp_dir().join(format!("nc-browser-orphan-{}", std::process::id()));
        let profile = root.join("profile");
        fs::create_dir_all(&profile).unwrap();
        let mut orphan = Command::new(&engine)
            .arg("--headless=new")
            .arg("--remote-debugging-port=0")
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg("--no-first-run")
            .arg("about:blank")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        let orphan_pid = orphan.id();
        let port_file = profile.join("DevToolsActivePort");
        let deadline = Instant::now() + Duration::from_secs(20);
        while read_active_port(&port_file).is_none() {
            if Instant::now() >= deadline || orphan.try_wait().ok().flatten().is_some() {
                let _ = orphan.kill();
                let _ = orphan.wait();
                let _ = fs::remove_dir_all(&root);
                return; // Engine could not start in this environment (e.g. sandboxed CI).
            }
            thread::sleep(Duration::from_millis(100));
        }
        // No browser.pid file: simulates an orphan from an older build (or a
        // crash before the pid file existed). Launch must reclaim it and start
        // a healthy engine instead of failing with a locked profile.
        let mut launched = launch(&profile, &engine).expect("launch must recover the profile");
        assert_ne!(launched.pid, orphan_pid);
        assert!(orphan.try_wait().ok().flatten().is_some());
        launched.kill();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn pid_file_helpers_use_the_browser_root() {
        let root = std::env::temp_dir().join(format!("nc-browser-launch-{}", std::process::id()));
        let profile = root.join("profile");
        fs::create_dir_all(&profile).unwrap();
        let path = pid_path(&profile);
        assert_eq!(path, root.join("browser.pid"));
        write_pid_file(&path, 4242);
        assert_eq!(fs::read_to_string(&path).unwrap(), "4242\n");
        let _ = fs::remove_dir_all(root);
    }
}
