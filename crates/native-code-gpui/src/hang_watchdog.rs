//! Notices a UI stall while it is happening, before a restart erases it: macOS
//! samples the blocked stacks, and every platform records in the app log when
//! the interface stopped answering and for how long. A dedicated thread works
//! even if GPUI's workers stall.
use gpui::App;
#[cfg(target_os = "macos")]
use std::path::Path;
use std::{
    path::PathBuf,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU64, AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

/// Last operation the interface thread began, for stall reports: a static
/// pointer and length, written together with release/acquire ordering.
static OP_PTR: AtomicUsize = AtomicUsize::new(0);
static OP_LEN: AtomicUsize = AtomicUsize::new(0);
static OP_AT_MS: AtomicU64 = AtomicU64::new(0);
static OP_EPOCH: OnceLock<Instant> = OnceLock::new();

/// Names the operation the interface thread is starting (a patch, a rebuild,
/// a scheduler tick...), so a stall report says what it was doing. Only static
/// strings are stored, so the pointer stays valid for the process lifetime.
pub(crate) fn mark_ui_op(op: &'static str) {
    let epoch = OP_EPOCH.get_or_init(Instant::now);
    OP_LEN.store(op.len(), Ordering::Relaxed);
    OP_PTR.store(op.as_ptr() as usize, Ordering::Release);
    OP_AT_MS.store(epoch.elapsed().as_millis() as u64, Ordering::Relaxed);
}

/// The last marked operation and how long ago it began.
pub(crate) fn last_ui_op() -> Option<(&'static str, Duration)> {
    let ptr = OP_PTR.load(Ordering::Acquire);
    if ptr == 0 {
        return None;
    }
    let len = OP_LEN.load(Ordering::Relaxed);
    // SAFETY: `mark_ui_op` only stores pointers and lengths of `&'static str`
    // values, which remain valid for the rest of the process.
    let bytes: &'static [u8] = unsafe { std::slice::from_raw_parts(ptr as *const u8, len) };
    let name = std::str::from_utf8(bytes).unwrap_or("?");
    let at = Duration::from_millis(OP_AT_MS.load(Ordering::Relaxed));
    let ago = OP_EPOCH
        .get()
        .map_or(Duration::ZERO, |epoch| epoch.elapsed().saturating_sub(at));
    Some((name, ago))
}

const PERIOD: Duration = Duration::from_secs(1);
const STALL: Duration = Duration::from_secs(5);
const COOLDOWN: Duration = Duration::from_secs(60);
#[cfg(target_os = "macos")]
const MAX_REPORTS: usize = 5;

pub(crate) fn start(directory: PathBuf, cx: &mut App) {
    if cx.is_test() {
        return;
    }
    #[cfg(not(target_os = "macos"))]
    let _ = directory;
    let epoch = Instant::now();
    let heartbeat = Arc::new(AtomicU64::new(0));
    let beat = heartbeat.clone();
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(PERIOD).await;
            cx.update(|_| beat.store(epoch.elapsed().as_secs(), Ordering::Relaxed));
        }
    })
    .detach();
    let (stop, stopped) = mpsc::channel();
    cx.on_app_quit(move |_| {
        let _ = stop.send(());
        async {}
    })
    .detach();
    if let Err(error) = std::thread::Builder::new()
        .name("ui-watchdog".into())
        .spawn(move || {
            let mut watch = Watch::default();
            while let Err(mpsc::RecvTimeoutError::Timeout) = stopped.recv_timeout(PERIOD) {
                let now = epoch.elapsed();
                let beat = Duration::from_secs(heartbeat.load(Ordering::Relaxed));
                let stalled = watch.poll(now, beat);
                if let Some(pause) = watch.recovered.take() {
                    log::warn!(
                        target: "native_code_gpui::app_log",
                        "The interface answers again after about {}s", pause.as_secs()
                    );
                }
                if stalled {
                    let last = last_ui_op()
                        .map(|(name, ago)| {
                            format!(" (last operation: {name}, {} ms before)", ago.as_millis())
                        })
                        .unwrap_or_default();
                    log::warn!(
                        target: "native_code_gpui::app_log",
                        "The interface has not answered for {}s{last}", STALL.as_secs()
                    );
                    #[cfg(target_os = "macos")]
                    capture(&directory);
                }
            }
        })
    {
        eprintln!("Could not start UI watchdog: {error}");
    }
}

#[derive(Default)]
struct Watch {
    polled: Duration,
    captured: Option<Duration>,
    heartbeat: Option<Duration>,
    /// One report per stall; a resumed heartbeat arms the watchdog again.
    reported: bool,
    stalled: bool,
    /// How long the stall that just ended lasted.
    recovered: Option<Duration>,
}
impl Watch {
    fn poll(&mut self, now: Duration, heartbeat: Duration) -> bool {
        let paused = now.saturating_sub(self.polled) > PERIOD * 3;
        self.polled = now;
        if self.heartbeat != Some(heartbeat) {
            if std::mem::take(&mut self.stalled) {
                self.recovered = self.heartbeat.map(|last| heartbeat.saturating_sub(last));
            }
            self.heartbeat = Some(heartbeat);
            self.reported = false;
        }
        if paused {
            // After system sleep, give the main thread a chance to resume.
            self.reported = true;
        }
        if !self.reported
            && now.saturating_sub(heartbeat) >= STALL
            && self
                .captured
                .is_none_or(|at| now.saturating_sub(at) >= COOLDOWN)
        {
            self.captured = Some(now);
            self.reported = true;
            self.stalled = true;
            return true;
        }
        false
    }
}

#[cfg(target_os = "macos")]
fn capture(directory: &Path) {
    let result = (|| -> std::io::Result<()> {
        std::fs::create_dir_all(directory)?;
        let mut reports = std::fs::read_dir(directory)?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with("ui-hang-"))
                    && path.extension().is_some_and(|ext| ext == "txt")
            })
            .collect::<Vec<_>>();
        reports.sort();
        let keep = reports.len().saturating_sub(MAX_REPORTS - 1);
        for path in reports.into_iter().take(keep) {
            let _ = std::fs::remove_file(path);
        }
        let path = directory.join(format!(
            "ui-hang-{}-{}.txt",
            chrono::Local::now().format("%Y%m%d-%H%M%S"),
            std::process::id()
        ));
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        let status = std::process::Command::new("/usr/bin/sample")
            .args([
                std::process::id().to_string(),
                "2".into(),
                "10".into(),
                "-file".into(),
            ])
            .arg(&path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()?;
        if !status.success() {
            let _ = std::fs::remove_file(&path);
            return Err(std::io::Error::other(format!(
                "sample exited with {status}"
            )));
        }
        eprintln!(
            "UI stalled for at least {}s; saved {}",
            STALL.as_secs(),
            path.display()
        );
        Ok(())
    })();
    if let Err(error) = result {
        eprintln!("Could not sample UI stall: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn seconds(value: u64) -> Duration {
        Duration::from_secs(value)
    }

    #[test]
    fn healthy_heartbeats_do_not_capture_and_a_stall_is_sampled_once() {
        let mut watch = Watch::default();
        for time in 1..10 {
            assert!(!watch.poll(seconds(time), seconds(time)));
        }
        for time in 10..14 {
            assert!(!watch.poll(seconds(time), seconds(9)));
        }
        assert!(watch.poll(seconds(14), seconds(9)));
        for time in 15..100 {
            assert!(!watch.poll(seconds(time), seconds(9)));
        }
        assert_eq!(watch.recovered, None);
        assert!(!watch.poll(seconds(100), seconds(100)));
        assert_eq!(watch.recovered.take(), Some(seconds(91)));
        for time in 101..105 {
            assert!(!watch.poll(seconds(time), seconds(100)));
        }
        assert!(watch.poll(seconds(105), seconds(100)));
    }

    #[test]
    fn sleep_and_repeated_short_stalls_do_not_flood_reports() {
        let mut watch = Watch::default();
        assert!(!watch.poll(seconds(1), seconds(1)));
        assert!(!watch.poll(seconds(600), seconds(1)));
        assert!(!watch.poll(seconds(601), seconds(601)));
        for time in 602..606 {
            assert!(!watch.poll(seconds(time), seconds(601)));
        }
        assert!(watch.poll(seconds(606), seconds(601)));
        assert!(!watch.poll(seconds(607), seconds(607)));
        for time in 608..666 {
            assert!(!watch.poll(seconds(time), seconds(607)));
        }
        assert!(watch.poll(seconds(666), seconds(607)));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn captures_private_stack_reports_and_keeps_only_five() {
        let directory = std::env::temp_dir().join(format!(
            "native-code-watchdog-test-{}",
            native_code_core::bot::new_id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        for i in 0..MAX_REPORTS {
            std::fs::write(
                directory.join(format!("ui-hang-20000101-00000{i}.txt")),
                "old report",
            )
            .unwrap();
        }
        let other = directory.join("unrelated.txt");
        std::fs::write(&other, "keep").unwrap();
        capture(&directory);
        let reports = std::fs::read_dir(&directory)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("ui-hang-")
            })
            .collect::<Vec<_>>();
        assert_eq!(reports.len(), MAX_REPORTS);
        let report = reports
            .iter()
            .find(|path| {
                !path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("ui-hang-2000")
            })
            .expect("watchdog did not save a stack sample");
        let sample = std::fs::read_to_string(report).unwrap();
        assert!(
            sample.contains("Call graph:"),
            "missing stack sample: {sample}"
        );
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(report).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "keep");
        std::fs::remove_dir_all(&directory).unwrap();
    }
}
