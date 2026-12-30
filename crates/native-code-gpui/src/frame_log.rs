//! A frame readout for profiling: launched with `NATIVE_CODE_FRAME_LOG=<file>`,
//! the app appends one line per second it drew anything, so you can see how
//! many frames streaming or scrolling costs and which views keep asking for
//! them.
//! `open --env NATIVE_CODE_FRAME_LOG=/tmp/native-code-frames.log "Native Code.app"`
//!
//! - `fps`: draws per second, split into `layout` (content changed),
//!   `paint` (only animation steps) and `refresh` (whole-window redraws).
//! - `draw`: average and slowest time inside GPUI's draw, in milliseconds.
//! - `main`: main-thread CPU over the second, the number to keep low.
//! - `views`: entity views rendered vs. cached ones reused.
//! - `by`: the views whose own `notify` caused frames, with frame counts.
//! - after `|`: counts the app adds with `gpui::frame_stats::count`.
use gpui::App;
use std::{
    io::Write,
    sync::OnceLock,
    time::{Duration, Instant},
};

const PERIOD: Duration = Duration::from_secs(1);
const ORIGINS: usize = 6;

/// Start of the process, for startup readouts. Set once at the top of `main`.
static PROCESS_START: OnceLock<Instant> = OnceLock::new();

pub(crate) fn mark_process_start() {
    let _ = PROCESS_START.get_or_init(Instant::now);
}

/// Milliseconds from the process start, when `main` marked it.
pub(crate) fn since_start_ms() -> Option<u128> {
    PROCESS_START.get().map(|start| start.elapsed().as_millis())
}

pub(crate) fn start(cx: &mut App) {
    let Some(path) = std::env::var_os("NATIVE_CODE_FRAME_LOG") else {
        return;
    };
    gpui::frame_stats::enable();
    cx.spawn(async move |cx| {
        // The task runs on the main thread, so this is the thread to measure.
        let mut cpu = MainThreadCpu::new();
        let mut last = Instant::now();
        loop {
            cx.background_executor().timer(PERIOD).await;
            let stats = gpui::frame_stats::take();
            let now = Instant::now();
            let main = cpu.percent_since_last(now.duration_since(last));
            last = now;
            if !should_log(&stats, main) {
                continue;
            }
            let line = format_line(&stats, main);
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
            {
                let _ = writeln!(file, "{line}");
            }
        }
    })
    .detach();
}

/// Seconds with no frame are still written when the main thread was busy, so
/// a frozen interface shows up instead of vanishing from the log.
fn should_log(stats: &gpui::frame_stats::FrameStats, main: Option<f64>) -> bool {
    stats.frames > 0 || main.is_some_and(|main| main >= 50.)
}

fn format_line(stats: &gpui::frame_stats::FrameStats, main: Option<f64>) -> String {
    let ms = |d: Duration| d.as_secs_f64() * 1000.;
    let average = ms(stats.draw_time) / f64::from(stats.frames.max(1));
    let by = stats
        .origins
        .iter()
        .take(ORIGINS)
        .map(|(name, frames)| format!("{name}={frames}"))
        .collect::<Vec<_>>()
        .join(" ");
    let counters = stats
        .counters
        .iter()
        .map(|(name, count)| format!(" {name}={count}"))
        .collect::<String>();
    let main = main.map_or_else(|| "?".into(), |main| format!("{main:.1}%"));
    format!(
        "{} fps={} layout={} paint={} refresh={} draw={average:.2}/{:.2}ms busy={:.1}% \
         main={main} views={}/{} by: {by}{}",
        chrono::Local::now().format("%H:%M:%S"),
        stats.frames,
        stats.layout_frames,
        stats.paint_frames,
        stats.refresh_frames,
        ms(stats.max_draw),
        100. * stats.draw_time.as_secs_f64() / PERIOD.as_secs_f64(),
        stats.views_rendered,
        stats.views_reused,
        if counters.is_empty() {
            String::new()
        } else {
            format!(" |{counters}")
        },
    )
}

/// CPU time of the thread that created it, read through Mach.
struct MainThreadCpu {
    #[cfg(target_os = "macos")]
    thread: libc::mach_port_t,
    last: Option<Duration>,
}

impl MainThreadCpu {
    fn new() -> Self {
        let mut cpu = Self {
            // SAFETY: names the calling thread's Mach port without taking a
            // new right, so there is nothing to deallocate.
            #[cfg(target_os = "macos")]
            thread: unsafe { libc::pthread_mach_thread_np(libc::pthread_self()) },
            last: None,
        };
        cpu.last = cpu.used();
        cpu
    }

    fn percent_since_last(&mut self, wall: Duration) -> Option<f64> {
        let used = self.used()?;
        let previous = self.last.replace(used)?;
        let busy = used.saturating_sub(previous);
        Some(100. * busy.as_secs_f64() / wall.as_secs_f64().max(f64::EPSILON))
    }

    #[cfg(windows)]
    fn used(&self) -> Option<Duration> {
        use windows::Win32::Foundation::FILETIME;
        use windows::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        // SAFETY: the calling thread's pseudo-handle needs no close, and the
        // four pointers name valid FILETIME locals.
        unsafe {
            GetThreadTimes(
                GetCurrentThread(),
                &mut creation,
                &mut exit,
                &mut kernel,
                &mut user,
            )
            .ok()?;
        }
        let ticks =
            |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
        // FILETIME counts 100-nanosecond intervals.
        Some(Duration::from_nanos(
            ticks(kernel)
                .saturating_add(ticks(user))
                .saturating_mul(100),
        ))
    }

    #[cfg(target_os = "macos")]
    fn used(&self) -> Option<Duration> {
        let mut info = std::mem::MaybeUninit::<libc::thread_basic_info>::zeroed();
        let mut count = libc::THREAD_BASIC_INFO_COUNT;
        // SAFETY: the buffer is a thread_basic_info and `count` its size in
        // integers, which is what THREAD_BASIC_INFO fills.
        let status = unsafe {
            libc::thread_info(
                self.thread,
                libc::THREAD_BASIC_INFO as u32,
                info.as_mut_ptr().cast(),
                &mut count,
            )
        };
        if status != libc::KERN_SUCCESS {
            return None;
        }
        // SAFETY: a successful call initialized the struct.
        let info = unsafe { info.assume_init() };
        let time = |t: libc::time_value_t| {
            Duration::from_secs(t.seconds as u64) + Duration::from_micros(t.microseconds as u64)
        };
        Some(time(info.user_time) + time(info.system_time))
    }

    #[cfg(not(any(target_os = "macos", windows)))]
    fn used(&self) -> Option<Duration> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silent_seconds_are_logged_only_when_the_main_thread_is_busy() {
        let idle = gpui::frame_stats::FrameStats::default();
        assert!(!should_log(&idle, Some(49.9)));
        assert!(!should_log(&idle, None));
        assert!(should_log(&idle, Some(50.)));
        assert!(should_log(&idle, Some(95.2)));
        let busy = gpui::frame_stats::FrameStats {
            frames: 1,
            ..Default::default()
        };
        assert!(should_log(&busy, None));
    }
}
