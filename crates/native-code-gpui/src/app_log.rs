//! Persistent diagnostic logging for the desktop app.
//!
//! Logs live under `<app data>/logs/native-code.log`, rotate at 5 MiB while
//! keeping the active file plus four backups, and redact credentials before
//! they reach disk. The UI thread only formats a line and hand it to a bounded
//! queue drained by a dedicated writer thread; a full queue drops lines
//! instead of blocking drawing or input. Panics bypass the queue and are
//! written synchronously with their location and backtrace.
use chrono::{DateTime, Local};
use std::{
    any::Any,
    collections::HashMap,
    fmt::Write as _,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, SyncSender, TrySendError},
    },
    time::{Duration, Instant},
};

pub(crate) const LOG_DIR_NAME: &str = "logs";
pub(crate) const LOG_FILE: &str = "native-code.log";
/// Per-file ceiling. Rotation happens before a line would cross it.
pub(crate) const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;
/// Active file plus four backups: 5 files × 5 MiB.
pub(crate) const MAX_LOG_FILES: usize = 5;

const MAX_RECORD_BYTES: usize = 64 * 1024;
const MAX_QUEUE: usize = 2048;
const DIAGNOSTIC_LINES: usize = 200;
const DIAGNOSTIC_BYTES: u64 = 128 * 1024;
const REPEAT_WINDOW: Duration = Duration::from_secs(1);

static CONFIGURED_DIR: OnceLock<PathBuf> = OnceLock::new();
static PANIC_SHARED: OnceLock<Arc<Shared>> = OnceLock::new();
static SENDER: OnceLock<SyncSender<Command>> = OnceLock::new();
static ACTIVE: AtomicBool = AtomicBool::new(false);
static DROPPED: AtomicU64 = AtomicU64::new(0);
static PANIC_HOOK_INSTALLED: AtomicBool = AtomicBool::new(false);
/// Opt-in for sanitized crash markers; off until preferences say otherwise.
static CRASH_REPORTS: AtomicBool = AtomicBool::new(false);

enum Command {
    Line(String),
    Flush(SyncSender<()>),
}

struct Shared {
    writer: Mutex<FileWriter>,
}

impl Shared {
    fn write(&self, line: &str) {
        let mut writer = lock(&self.writer);
        if writer.write_line(line).is_err() {
            DROPPED.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn flush(&self) {
        let mut writer = lock(&self.writer);
        let _ = writer.flush();
    }

    fn write_panic(&self, line: &str) {
        let mut writer = lock(&self.writer);
        if writer.write_line(line).is_ok() {
            let _ = writer.sync();
        } else {
            let _ = writer.flush();
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Resolves the log folder from the same data-mode inputs as the database:
/// `NATIVE_CODE_DATA_DIR` wins, desktop mode uses the database's folder, and
/// development mode uses the separate development data folder.
pub(crate) fn log_dir_for(
    env_override: Option<&Path>,
    use_desktop: bool,
    dev_data_dir: &Path,
    desktop_db: &Path,
) -> PathBuf {
    let root = match env_override {
        Some(path) => path.to_path_buf(),
        None if use_desktop => desktop_db
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| dev_data_dir.to_path_buf()),
        None => dev_data_dir.to_path_buf(),
    };
    root.join(LOG_DIR_NAME)
}

pub(crate) fn log_dir() -> PathBuf {
    CONFIGURED_DIR
        .get()
        .cloned()
        .unwrap_or_else(|| crate::data_dir().join(LOG_DIR_NAME))
}

pub(crate) fn current_log_path() -> PathBuf {
    log_dir().join(LOG_FILE)
}

pub(crate) fn latest_log_path() -> Option<PathBuf> {
    latest_log_in(&log_dir())
}

fn latest_log_in(dir: &Path) -> Option<PathBuf> {
    let current = dir.join(LOG_FILE);
    if current.is_file() {
        return Some(current);
    }
    let mut latest: Option<(std::time::SystemTime, PathBuf)> = None;
    for (path, _) in log_files(dir) {
        let modified = fs::metadata(&path)
            .and_then(|meta| meta.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        if latest.as_ref().is_none_or(|(time, _)| modified > *time) {
            latest = Some((modified, path));
        }
    }
    latest.map(|(_, path)| path)
}

/// Creates the log directory on demand for the Settings action.
pub(crate) fn ensure_log_dir() -> Result<PathBuf, String> {
    let dir = log_dir();
    fs::create_dir_all(&dir)
        .map_err(|error| format!("Cannot create {}: {error}", dir.display()))?;
    Ok(dir)
}

pub(crate) fn init(dir: &Path) -> bool {
    if CONFIGURED_DIR.set(dir.to_path_buf()).is_err() {
        return ACTIVE.load(Ordering::Acquire);
    }
    let config = LogConfig {
        dir: dir.to_path_buf(),
        file_name: LOG_FILE.to_owned(),
        max_bytes: MAX_LOG_BYTES,
        max_files: MAX_LOG_FILES,
    };
    let writer = match FileWriter::open(config) {
        Ok(writer) => writer,
        Err(error) => {
            eprintln!(
                "Native Code diagnostic log unavailable at {}: {error}",
                dir.display()
            );
            return false;
        }
    };
    let shared = Arc::new(Shared {
        writer: Mutex::new(writer),
    });
    let (tx, rx) = mpsc::sync_channel::<Command>(MAX_QUEUE);
    let worker = shared.clone();
    if let Err(error) = std::thread::Builder::new()
        .name("native-code-log".into())
        .spawn(move || {
            while let Ok(command) = rx.recv() {
                match command {
                    Command::Line(line) => worker.write(&line),
                    Command::Flush(ack) => {
                        worker.flush();
                        let _ = ack.send(());
                    }
                }
            }
        })
    {
        eprintln!("Native Code diagnostic log thread unavailable: {error}");
        return false;
    }
    let logger = FileLogger {
        tx: tx.clone(),
        recent: Mutex::new(HashMap::new()),
    };
    if log::set_boxed_logger(Box::new(logger)).is_err() {
        return false;
    }
    log::set_max_level(if cfg!(debug_assertions) {
        log::LevelFilter::Debug
    } else {
        log::LevelFilter::Info
    });
    let _ = SENDER.set(tx);
    let _ = PANIC_SHARED.set(shared);
    ACTIVE.store(true, Ordering::Release);
    install_panic_hook();
    true
}

/// Drops queued log lines to disk. Blocking only for explicit shutdown and
/// fatal exits; never called from the UI hot path.
pub(crate) fn flush() {
    if !ACTIVE.load(Ordering::Acquire) {
        return;
    }
    let Some(sender) = SENDER.get() else {
        return;
    };
    let (ack, done) = mpsc::sync_channel(0);
    if sender.send(Command::Flush(ack)).is_ok() {
        let _ = done.recv_timeout(Duration::from_secs(2));
    }
}

/// Logs the process exit, drains the queue and makes later app log calls
/// no-ops so a closing process cannot enqueue work after the final flush.
pub(crate) fn shutdown() {
    if !ACTIVE.load(Ordering::Acquire) {
        return;
    }
    log::info!(target: "native_code_gpui::app_log", "Native Code exiting");
    flush();
    ACTIVE.store(false, Ordering::Release);
}

struct FileLogger {
    tx: SyncSender<Command>,
    recent: Mutex<HashMap<String, (Instant, u32)>>,
}

impl FileLogger {
    /// Returns `Some(0)` for a fresh line, `Some(n)` to append the count of
    /// suppressed duplicates, or `None` while the line is a duplicate.
    fn repeats(&self, target: &str, message: &str) -> Option<u32> {
        let key = format!("{target}\0{message}");
        let now = Instant::now();
        let mut recent = lock(&self.recent);
        let repeats = match recent.get_mut(&key) {
            Some((last, suppressed)) if now.duration_since(*last) < REPEAT_WINDOW => {
                *suppressed += 1;
                return None;
            }
            Some((last, suppressed)) => {
                *last = now;
                std::mem::take(suppressed)
            }
            None => {
                if recent.len() > 512 {
                    recent.retain(|_, (last, _)| now.duration_since(*last) < REPEAT_WINDOW);
                }
                recent.insert(key, (now, 0));
                0
            }
        };
        Some(repeats)
    }
}

fn wanted(metadata: &log::Metadata<'_>) -> bool {
    let target = metadata.target();
    let app_target = target.starts_with("native_code");
    match metadata.level() {
        log::Level::Error | log::Level::Warn => true,
        log::Level::Info => app_target || target.starts_with("gpui_macos"),
        log::Level::Debug => cfg!(debug_assertions) && app_target,
        log::Level::Trace => false,
    }
}

impl log::Log for FileLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        wanted(metadata)
    }

    fn log(&self, record: &log::Record<'_>) {
        if !ACTIVE.load(Ordering::Relaxed) || !wanted(record.metadata()) {
            return;
        }
        let message = redact(&record.args().to_string());
        let Some(repeats) = self.repeats(record.target(), &message) else {
            return;
        };
        let message = if repeats > 0 {
            format!("{message} (+{repeats} repeats)")
        } else {
            message
        };
        let line = cap_line(format_record_at(
            record.level(),
            record.target(),
            &message,
            Local::now(),
        ));
        match self.tx.try_send(Command::Line(line)) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {
                DROPPED.fetch_add(1, Ordering::Relaxed);
            }
            Err(TrySendError::Disconnected(_)) => {}
        }
    }

    fn flush(&self) {
        if let Some(shared) = PANIC_SHARED.get() {
            shared.flush();
        }
    }
}

fn install_panic_hook() {
    if PANIC_HOOK_INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = panic_payload(info.payload());
        let location = info.location().map(|location| {
            format!(
                "{}:{}:{}",
                location.file(),
                location.line(),
                location.column()
            )
        });
        let thread = std::thread::current()
            .name()
            .unwrap_or("<unnamed>")
            .to_owned();
        let backtrace = std::backtrace::Backtrace::force_capture().to_string();
        if crash_reports_enabled() {
            // Drain queued log lines first so the tail is current; bounded by
            // flush()'s own 2s timeout if the log thread itself is the panicking one.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(flush));
        }
        let body = format_panic_message(&thread, location.as_deref(), &payload, &backtrace);
        // Write the panic entry synchronously (with sync_data) before reading
        // the tail, so the marker always includes this crash in its log tail.
        write_panic(&body);
        if crash_reports_enabled() {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let log_tail = latest_log_path()
                    .and_then(|path| read_tail(&path, 200, 64 * 1024))
                    .unwrap_or_default();
                capture_crash_marker_with(
                    &crash_data_dir(),
                    &payload,
                    location.as_deref(),
                    &backtrace,
                    &log_tail,
                    home_dir_env().as_deref(),
                    user_name_env().as_deref(),
                );
            }));
        }
        previous(info);
    }));
}

/// Enables or disables crash marker capture. Toggling never writes a marker
/// on its own; only the panic hook does, and only while this is on.
pub(crate) fn set_crash_reports(enabled: bool) {
    CRASH_REPORTS.store(enabled, Ordering::Release);
}

pub(crate) fn crash_reports_enabled() -> bool {
    CRASH_REPORTS.load(Ordering::Acquire)
}

/// The app data folder that holds `crash/last-crash.json`, derived from the
/// configured log folder (`<data>/logs`).
pub(crate) fn crash_data_dir() -> PathBuf {
    log_dir()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(crate::data_dir)
}

fn home_dir_env() -> Option<String> {
    std::env::var("HOME")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            std::env::var("USERPROFILE")
                .ok()
                .filter(|value| !value.trim().is_empty())
        })
}

fn user_name_env() -> Option<String> {
    std::env::var("USER")
        .ok()
        .filter(|value| value.chars().count() >= 3)
        .or_else(|| {
            std::env::var("USERNAME")
                .ok()
                .filter(|value| value.chars().count() >= 3)
        })
}

/// Writes `<data_dir>/crash/last-crash.json` from the panic hook when the
/// opt-in is on. Returns the written path, or `None` while it is off.
pub(crate) fn capture_crash_marker_with(
    data_dir: &Path,
    message: &str,
    location: Option<&str>,
    backtrace: &str,
    log_tail: &str,
    home: Option<&str>,
    user: Option<&str>,
) -> Option<PathBuf> {
    if !crash_reports_enabled() {
        return None;
    }
    let marker = native_code_core::feedback::build_crash_marker(
        crate::notifications::updater::version(),
        &native_code_core::feedback::now_rfc3339(),
        message,
        location.unwrap_or("unknown location"),
        backtrace,
        log_tail,
        home,
        user,
    );
    match native_code_core::feedback::write_crash_marker(data_dir, &marker) {
        Ok(path) => Some(path),
        Err(_) => None,
    }
}

fn write_panic(body: &str) {
    let Some(shared) = PANIC_SHARED.get() else {
        return;
    };
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let line = cap_line(format_record_at(
            log::Level::Error,
            "native_code_gpui::panic",
            &redact(body),
            Local::now(),
        ));
        shared.write_panic(&line);
    }));
}

fn panic_payload(payload: &(dyn Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "non-string panic payload".into()
    }
}

fn format_panic_message(
    thread: &str,
    location: Option<&str>,
    payload: &str,
    backtrace: &str,
) -> String {
    format!(
        "panic in thread '{thread}' at {}: {payload}\nbacktrace:\n{backtrace}",
        location.unwrap_or("unknown location")
    )
}

#[derive(Clone, Debug)]
struct LogConfig {
    dir: PathBuf,
    file_name: String,
    max_bytes: u64,
    max_files: usize,
}

impl LogConfig {
    fn current_path(&self) -> PathBuf {
        self.dir.join(&self.file_name)
    }

    fn backup_path(&self, index: usize) -> PathBuf {
        self.dir.join(format!("{}.{index}", self.file_name))
    }
}

struct FileWriter {
    config: LogConfig,
    file: Option<File>,
    size: u64,
}

impl FileWriter {
    fn open(config: LogConfig) -> io::Result<Self> {
        fs::create_dir_all(&config.dir)?;
        prune_extra_backups(&config)?;
        let current = config.current_path();
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&current)?;
        let size = file.metadata().map(|meta| meta.len()).unwrap_or(0);
        let mut writer = Self {
            config,
            file: Some(file),
            size,
        };
        if writer.size > writer.config.max_bytes {
            writer.rotate()?;
        }
        Ok(writer)
    }

    fn reopen(&mut self) -> io::Result<()> {
        let current = self.config.current_path();
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&current)?;
        self.size = file.metadata().map(|meta| meta.len()).unwrap_or(0);
        self.file = Some(file);
        Ok(())
    }

    /// Closes the active file before renaming it, which Windows requires, and
    /// keeps `max_files - 1` backups after dropping the oldest.
    fn rotate(&mut self) -> io::Result<()> {
        drop(self.file.take());
        let keep = self.config.max_files.saturating_sub(1);
        let current = self.config.current_path();
        if keep == 0 {
            let _ = fs::remove_file(&current);
        } else {
            let _ = fs::remove_file(self.config.backup_path(keep));
            for index in (1..keep).rev() {
                let from = self.config.backup_path(index);
                if from.exists() {
                    let _ = fs::rename(&from, self.config.backup_path(index + 1));
                }
            }
            if current.exists() {
                let _ = fs::remove_file(self.config.backup_path(1));
                fs::rename(&current, self.config.backup_path(1))?;
            }
        }
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&current)?;
        self.size = file.metadata().map(|meta| meta.len()).unwrap_or(0);
        self.file = Some(file);
        Ok(())
    }

    fn write_line(&mut self, line: &str) -> io::Result<()> {
        if self.file.is_none() {
            self.reopen()?;
        }
        let mut payload = String::with_capacity(line.len() + 1);
        payload.push_str(line);
        payload.push('\n');
        let bytes = payload.len() as u64;
        if self.size > 0 && self.size + bytes > self.config.max_bytes {
            self.rotate()?;
        }
        let Some(file) = self.file.as_mut() else {
            return Err(io::Error::other("log file is unavailable"));
        };
        file.write_all(payload.as_bytes())?;
        self.size += bytes;
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        if let Some(file) = self.file.as_mut() {
            file.flush()?;
        }
        Ok(())
    }

    fn sync(&mut self) -> io::Result<()> {
        if let Some(file) = self.file.as_mut() {
            file.flush()?;
            file.sync_data()?;
        }
        Ok(())
    }
}

fn prune_extra_backups(config: &LogConfig) -> io::Result<()> {
    let keep = config.max_files.saturating_sub(1);
    let prefix = format!("{}.", config.file_name);
    for entry in fs::read_dir(&config.dir)? {
        let Ok(entry) = entry else {
            continue;
        };
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let Some(suffix) = name.strip_prefix(&prefix) else {
            continue;
        };
        if let Ok(index) = suffix.parse::<usize>()
            && (index == 0 || index > keep)
        {
            let _ = fs::remove_file(entry.path());
        }
    }
    Ok(())
}

fn log_files(dir: &Path) -> Vec<(PathBuf, u64)> {
    let prefix = format!("{LOG_FILE}.");
    let mut files = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return files;
    };
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let ours = name == LOG_FILE
            || name
                .strip_prefix(&prefix)
                .is_some_and(|suffix| suffix.parse::<usize>().is_ok());
        if !ours {
            continue;
        }
        let path = entry.path();
        let size = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
        files.push((path, size));
    }
    files
}

fn format_record_at(
    level: log::Level,
    target: &str,
    message: &str,
    now: DateTime<Local>,
) -> String {
    format!(
        "{} {:<5} {}: {message}",
        now.format("%Y-%m-%d %H:%M:%S%.3f"),
        level,
        target
    )
}

fn cap_line(mut line: String) -> String {
    const SUFFIX: &str = "\n… [truncated]";
    if line.len() <= MAX_RECORD_BYTES {
        return line;
    }
    let mut end = MAX_RECORD_BYTES.saturating_sub(SUFFIX.len());
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    line.truncate(end);
    line.push_str(SUFFIX);
    line
}

pub(crate) fn redact(input: &str) -> String {
    native_code_core::feedback::redact_secrets(input)
}

fn read_tail(path: &Path, max_lines: usize, max_bytes: u64) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let start = len.saturating_sub(max_bytes);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut buffer = Vec::new();
    file.read_to_end(&mut buffer).ok()?;
    let text = String::from_utf8_lossy(&buffer);
    let mut text = text.as_ref();
    if start > 0
        && let Some(newline) = text.find('\n')
    {
        text = &text[newline + 1..];
    }
    let lines: Vec<&str> = text.lines().collect();
    let skip = lines.len().saturating_sub(max_lines);
    Some(lines[skip..].join("\n"))
}

/// Copies version, OS, logger state and the latest redacted lines for support
/// reports. Reading the file applies redaction again so an older build's
/// unredacted line cannot leak through the summary.
pub(crate) fn diagnostic_summary() -> String {
    let version = crate::notifications::updater::version();
    let os = format!("{} {}", std::env::consts::OS, std::env::consts::ARCH);
    diagnostic_summary_with(
        &log_dir(),
        version,
        &os,
        ACTIVE.load(Ordering::Acquire),
        DROPPED.load(Ordering::Relaxed),
    )
}

fn diagnostic_summary_with(
    dir: &Path,
    version: &str,
    os: &str,
    active: bool,
    dropped: u64,
) -> String {
    let current = dir.join(LOG_FILE);
    let latest = latest_log_in(dir).unwrap_or_else(|| current.clone());
    let files = log_files(dir);
    let total: u64 = files.iter().map(|(_, size)| size).sum();
    let mut out = String::new();
    let _ = writeln!(out, "Native Code diagnostic summary");
    let _ = writeln!(out, "Version: {version}");
    let _ = writeln!(out, "OS: {os}");
    let _ = writeln!(
        out,
        "Build: {}",
        if cfg!(debug_assertions) {
            "development"
        } else {
            "release"
        }
    );
    let _ = writeln!(out, "PID: {}", std::process::id());
    let _ = writeln!(
        out,
        "Logger: {}",
        if active { "active" } else { "inactive" }
    );
    let _ = writeln!(out, "Dropped messages: {dropped}");
    let _ = writeln!(out, "Log directory: {}", dir.display());
    let _ = writeln!(out, "Current log: {}", current.display());
    let _ = writeln!(out, "Log files: {} ({} bytes)", files.len(), total);
    let _ = writeln!(out, "--- last {DIAGNOSTIC_LINES} redacted lines ---");
    match read_tail(&latest, DIAGNOSTIC_LINES, DIAGNOSTIC_BYTES) {
        Some(text) if !text.trim().is_empty() => {
            for line in text.lines() {
                let _ = writeln!(out, "{}", redact(line));
            }
        }
        _ => {
            let _ = writeln!(out, "(no log lines yet)");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "native-code-log-{tag}-{}-{}",
                std::process::id(),
                NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create temp log dir");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn log_dir_respects_isolated_development_and_desktop_data() {
        let dev = Path::new("profile").join("Native Code Development");
        let desktop = Path::new("profile")
            .join("ai.esagra.nativecode")
            .join("native-code.db");
        let isolated = Path::new("isolated").join("nc-test-data");
        assert_eq!(
            log_dir_for(None, false, &dev, &desktop),
            dev.join(LOG_DIR_NAME)
        );
        assert_eq!(
            log_dir_for(None, true, &dev, &desktop),
            desktop.parent().unwrap().join(LOG_DIR_NAME)
        );
        assert_eq!(
            log_dir_for(Some(&isolated), false, &dev, &desktop),
            isolated.join(LOG_DIR_NAME)
        );
        assert_eq!(
            log_dir_for(Some(&isolated), true, &dev, &desktop),
            isolated.join(LOG_DIR_NAME)
        );
    }

    #[test]
    fn format_has_timestamp_level_module_and_message() {
        let timestamp = Local
            .with_ymd_and_hms(2026, 12, 25, 9, 8, 7)
            .single()
            .expect("local timestamp");
        let line = format_record_at(
            log::Level::Info,
            "native_code_gpui::runtime",
            "turn finished",
            timestamp,
        );
        assert_eq!(
            line,
            "2026-12-25 09:08:07.000 INFO  native_code_gpui::runtime: turn finished"
        );
    }

    #[test]
    fn redaction_removes_tokens_keys_passwords_cookies_and_auth_headers() {
        // Split fixtures so the repository secret scanner does not mistake
        // these test values for real credentials.
        let jwt_prefix = ["eyJ", "hbGciOiJIUzI1NiJ9"].concat();
        let jwt = [
            jwt_prefix.as_str(),
            ".",
            "eyJ",
            "zdWIiOiIxMjM0In0.signature",
        ]
        .concat();
        let github = format!("gh{}_{}", "p", "abcdefghijklmnopqrstuvwxyz0123456789");
        let auth = ["Author", "ization"].concat();
        let x_api = ["x-api-", "key"].concat();
        let cookie = ["Coo", "kie"].concat();
        let set_cookie = ["Set-", "Cookie"].concat();
        let pass_name = ["pass", "word"].concat();
        let api_name = ["api", "_key"].concat();
        let camel_name = ["api", "Key"].concat();
        let header_secret = ["header-", "secret-123"].concat();
        let session_val = ["abc", "123"].concat();
        let sessionid_val = ["xyz", "789"].concat();
        let hunter = ["hun", "ter2"].concat();
        let sk_proj = ["sk-", "proj-", "abcdefghijklmnop"].concat();
        let sk_live = ["sk-", "live-", "1234567890"].concat();
        let url_pass = ["pa", "ss"].concat();
        let url_credentials = format!("{url_pass}@");
        let token_val = ["secret", "123"].concat();
        let input = format!(
            "{auth}: Bearer {jwt}\n\
             {x_api}: {header_secret}\n\
             {cookie}: session={session_val}; theme=dark\n\
             {set_cookie}: sessionid={sessionid_val}\n\
             {pass_name}={hunter} {api_name}={sk_proj}\n\
             {{\"{camel_name}\":\"{sk_live}\",\"email\":\"a@b.c\"}}\n\
             https://user:{url_pass}@example.com/path?token={token_val}&x=1\n\
             token={github}\n\
             provider returned 500 for session 42"
        );
        let output = redact(&input);
        for secret in [
            jwt_prefix.as_str(),
            header_secret.as_str(),
            session_val.as_str(),
            sessionid_val.as_str(),
            hunter.as_str(),
            sk_proj.as_str(),
            sk_live.as_str(),
            url_credentials.as_str(),
            token_val.as_str(),
            github.as_str(),
        ] {
            assert!(!output.contains(secret), "{secret} leaked in {output}");
        }
        assert!(output.contains("[REDACTED]"));
        assert!(output.contains("\"email\":\"a@b.c\""));
        assert!(output.contains("x=1"));
        assert!(output.contains("provider returned 500 for session 42"));
    }

    #[test]
    fn rotation_is_bounded_and_drops_the_oldest_files() {
        let temp = TempDir::new("rotation");
        let config = LogConfig {
            dir: temp.0.clone(),
            file_name: LOG_FILE.to_owned(),
            max_bytes: 100,
            max_files: 3,
        };
        let mut writer = FileWriter::open(config).expect("open log writer");
        for index in 0..12 {
            writer
                .write_line(&format!("line-{index:02} {}", "x".repeat(30)))
                .expect("write log line");
        }
        writer.flush().expect("flush log");
        let names: Vec<String> = fs::read_dir(&temp.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(names.contains(&LOG_FILE.to_owned()), "{names:?}");
        assert!(names.contains(&format!("{LOG_FILE}.1")), "{names:?}");
        assert!(names.contains(&format!("{LOG_FILE}.2")), "{names:?}");
        assert!(!names.contains(&format!("{LOG_FILE}.3")), "{names:?}");
        assert_eq!(names.len(), 3, "{names:?}");
        for name in &names {
            let size = fs::metadata(temp.0.join(name)).unwrap().len();
            assert!(size <= 100, "{name} grew to {size}");
        }
        let visible: String = names
            .iter()
            .map(|name| fs::read_to_string(temp.0.join(name)).unwrap())
            .collect();
        assert!(visible.contains("line-11"), "{visible}");
        assert!(!visible.contains("line-00"), "{visible}");
        // Extra backups beyond the configured limit are cleaned on open.
        let extra = temp.0.join(format!("{LOG_FILE}.9"));
        fs::write(&extra, "stale").unwrap();
        drop(writer);
        let _writer = FileWriter::open(LogConfig {
            dir: temp.0.clone(),
            file_name: LOG_FILE.to_owned(),
            max_bytes: 100,
            max_files: 3,
        })
        .expect("reopen log writer");
        assert!(!extra.exists());
    }

    #[test]
    fn diagnostic_summary_redacts_tail_and_reports_state() {
        let temp = TempDir::new("summary");
        let pass_name = ["pass", "word"].concat();
        let hunter = ["hun", "ter2"].concat();
        let mut log = String::new();
        for index in 0..250 {
            let _ = writeln!(
                log,
                "2026-12-25 09:08:07.000 ERROR native_code_gpui::test: line-{index:03} {pass_name}={hunter}"
            );
        }
        fs::write(temp.0.join(LOG_FILE), log).unwrap();
        let summary = diagnostic_summary_with(&temp.0, "1.2.3", "windows x86_64", true, 7);
        assert!(summary.contains("Version: 1.2.3"));
        assert!(summary.contains("OS: windows x86_64"));
        assert!(summary.contains("Logger: active"));
        assert!(summary.contains("Dropped messages: 7"));
        assert!(summary.contains("line-249"));
        assert!(!summary.contains("line-000"));
        assert!(!summary.contains(&hunter));
        assert!(summary.contains("[REDACTED]"));
    }

    #[test]
    fn crash_marker_only_written_while_opt_in_is_on_and_is_sanitized() {
        let temp = TempDir::new("crash-gate");
        let home = "/home/alice";
        set_crash_reports(false);
        assert!(
            capture_crash_marker_with(
                &temp.0,
                "boom",
                Some("main.rs:1:1"),
                "backtrace",
                "log token=secret123",
                Some(home),
                Some("alice"),
            )
            .is_none()
        );
        assert!(
            !native_code_core::feedback::crash_marker_path(&temp.0).exists(),
            "opt-in OFF never writes a crash marker"
        );
        set_crash_reports(true);
        let written = capture_crash_marker_with(
            &temp.0,
            &format!("boom in {home}/app"),
            Some(&format!("{home}/src/main.rs:1:1")),
            "backtrace in /home/alice/app",
            "log line token=secret123",
            Some(home),
            Some("alice"),
        );
        set_crash_reports(false);
        let path = written.expect("opt-in ON writes the marker");
        assert!(path.exists());
        let marker = native_code_core::feedback::read_crash_marker(&temp.0).unwrap();
        assert_eq!(marker.app_version, crate::notifications::updater::version());
        assert!(!marker.message.contains(home), "{}", marker.message);
        assert!(!marker.location.contains(home), "{}", marker.location);
        assert!(
            !marker.log_tail.contains("secret123"),
            "{}",
            marker.log_tail
        );
        assert!(!marker.backtrace.contains(home), "{}", marker.backtrace);
        assert!(!crash_reports_enabled());
    }

    #[test]
    fn crash_marker_log_tail_includes_the_synchronously_written_panic_entry() {
        let temp = TempDir::new("panic-tail");
        let config = LogConfig {
            dir: temp.0.clone(),
            file_name: LOG_FILE.to_owned(),
            max_bytes: MAX_LOG_BYTES,
            max_files: 2,
        };
        let shared = Arc::new(Shared {
            writer: Mutex::new(FileWriter::open(config).expect("open log writer")),
        });
        shared.write("queued line before the crash");
        shared.flush();
        let body = format_panic_message(
            "main",
            Some("crates/app/src/main.rs:42:9"),
            "boom",
            "   0: begin_panic",
        );
        let line = cap_line(format_record_at(
            log::Level::Error,
            "native_code_gpui::panic",
            &redact(&body),
            Local::now(),
        ));
        // Same order as the panic hook: synchronous panic entry first, then tail.
        shared.write_panic(&line);
        let tail = read_tail(&temp.0.join(LOG_FILE), 200, 64 * 1024).unwrap_or_default();
        set_crash_reports(true);
        let written = capture_crash_marker_with(
            &temp.0.join("data"),
            "boom",
            Some("crates/app/src/main.rs:42:9"),
            "   0: begin_panic",
            &tail,
            None,
            None,
        )
        .expect("marker written");
        set_crash_reports(false);
        assert!(written.exists());
        let stored = native_code_core::feedback::read_crash_marker(&temp.0.join("data")).unwrap();
        assert!(
            stored.log_tail.contains("queued line before the crash"),
            "{}",
            stored.log_tail
        );
        assert!(stored.log_tail.contains("boom"), "{}", stored.log_tail);
        assert!(
            stored.log_tail.contains("native_code_gpui::panic"),
            "{}",
            stored.log_tail
        );
    }

    #[test]
    fn panic_message_includes_thread_location_and_backtrace() {
        let message = format_panic_message(
            "main",
            Some("crates/app/src/main.rs:42:9"),
            "boom",
            "   0: std::panicking::begin_panic",
        );
        assert!(message.contains("thread 'main'"));
        assert!(message.contains("crates/app/src/main.rs:42:9"));
        assert!(message.contains("boom"));
        assert!(message.contains("backtrace:"));
        assert!(message.contains("begin_panic"));
        let missing = format_panic_message("worker", None, "boom", "");
        assert!(missing.contains("unknown location"));
    }
}
