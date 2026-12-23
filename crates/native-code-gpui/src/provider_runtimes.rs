//! Shared GPUI plumbing for managed provider CLI downloads and update checks.
//! All network, hashing and extraction run on the background executor; views
//! only receive coarse progress and final results.
use gpui::{Context, Task};
use native_code_core::{
    provider::{self, Kind},
    runtimes::{self, Entry, InstallEvent, InstalledRuntime, UpdateCache},
};
use std::{collections::HashMap, path::Path, time::Instant};

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RuntimePhase {
    Downloading { downloaded: u64, total: Option<u64> },
    Verifying,
    Extracting,
    Installed { version: String },
    Failed { error: String },
}

impl RuntimePhase {
    pub(crate) fn busy(&self) -> bool {
        matches!(
            self,
            Self::Downloading { .. } | Self::Verifying | Self::Extracting
        )
    }
    pub(crate) fn percent(&self) -> Option<f32> {
        match self {
            Self::Downloading {
                downloaded,
                total: Some(total),
            } if *total > 0 => Some((*downloaded as f64 / *total as f64 * 100.0) as f32),
            _ => None,
        }
    }
    pub(crate) fn label(&self) -> String {
        match self {
            Self::Downloading {
                downloaded,
                total: Some(total),
            } => {
                let pct = if *total > 0 {
                    (*downloaded as f64 / *total as f64 * 100.0).min(100.0) as u32
                } else {
                    0
                };
                format!(
                    "Downloading {pct}% · {:.1} / {:.1} MB",
                    *downloaded as f64 / (1024.0 * 1024.0),
                    *total as f64 / (1024.0 * 1024.0)
                )
            }
            Self::Downloading { downloaded, .. } => format!(
                "Downloading · {:.1} MB",
                *downloaded as f64 / (1024.0 * 1024.0)
            ),
            Self::Verifying => "Verifying SHA-256…".into(),
            Self::Extracting => "Extracting…".into(),
            Self::Installed { version } => format!("Installed v{version}"),
            Self::Failed { error } => error.clone(),
        }
    }
}

impl From<InstallEvent> for RuntimePhase {
    fn from(event: InstallEvent) -> Self {
        match event {
            InstallEvent::Downloading { downloaded, total } => {
                Self::Downloading { downloaded, total }
            }
            InstallEvent::Verifying => Self::Verifying,
            InstallEvent::Extracting => Self::Extracting,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum InstallMessage {
    Phase(RuntimePhase),
    Done(Result<InstalledRuntime, String>),
}

/// Snapshot of all provider runtimes plus the cached upstream update check.
pub(crate) fn snapshot(
    data_dir: Option<&Path>,
) -> (HashMap<Kind, provider::ProviderRuntimeStatus>, UpdateCache) {
    let updates = data_dir
        .and_then(runtimes::read_update_cache)
        .unwrap_or_default();
    let statuses = Kind::ALL
        .into_iter()
        .map(|kind| (kind, provider::runtime_status(kind)))
        .collect();
    (statuses, updates)
}

/// Runs the blocking installer off the UI thread and streams progress back.
pub(crate) fn install_in_background<T: 'static>(
    cx: &mut Context<T>,
    data_dir: std::path::PathBuf,
    kind: Kind,
    entry: Entry,
    apply: impl Fn(&mut T, &mut Context<T>, InstallMessage) + 'static,
) {
    let (sender, receiver) = async_channel::unbounded::<InstallMessage>();
    let worker = cx.background_executor().spawn(async move {
        let root = runtimes::root_for_data(&data_dir);
        let mut last_sent = Instant::now();
        let mut first = true;
        let mut progress = |event: InstallEvent| {
            let phase = RuntimePhase::from(event);
            match &phase {
                RuntimePhase::Downloading {
                    downloaded, total, ..
                } => {
                    let finished = total.is_some_and(|total| *downloaded >= total);
                    if !first && !finished && last_sent.elapsed().as_millis() < 150 {
                        return;
                    }
                    first = false;
                    last_sent = Instant::now();
                }
                _ => {
                    last_sent = Instant::now();
                }
            }
            let _ = sender.try_send(InstallMessage::Phase(phase));
        };
        let result = runtimes::install_entry(&root, kind, &entry, &mut progress);
        let _ = sender.try_send(InstallMessage::Done(result));
    });
    cx.spawn(async move |this, cx| {
        loop {
            let Ok(message) = receiver.recv().await else {
                break;
            };
            let done = matches!(message, InstallMessage::Done(_));
            let _ = this.update(cx, |this, cx| {
                apply(this, cx, message);
                cx.notify();
            });
            if done {
                break;
            }
        }
        let _ = worker.await;
    })
    .detach();
}

/// Runs the daily-cached (or forced) upstream update check off the UI thread.
pub(crate) fn check_in_background<T: 'static>(
    cx: &mut Context<T>,
    data_dir: std::path::PathBuf,
    force: bool,
    apply: impl Fn(&mut T, &mut Context<T>, UpdateCache) + 'static,
) -> Task<()> {
    let worker = cx
        .background_executor()
        .spawn(async move { runtimes::check_updates(&data_dir, force) });
    cx.spawn(async move |this, cx| {
        let cache = worker.await;
        let _ = this.update(cx, |this, cx| {
            apply(this, cx, cache);
            cx.notify();
        });
    })
}

/// Run the daily startup check without touching UI state.
pub(crate) fn check_at_startup(executor: &gpui::BackgroundExecutor, data_dir: std::path::PathBuf) {
    executor
        .spawn(async move {
            let _ = runtimes::check_updates(&data_dir, false);
        })
        .detach();
}

pub(crate) fn human_checked(cache: &UpdateCache, now: u64) -> Option<String> {
    if cache.checked_at == 0 {
        return None;
    }
    let relative = native_code_core::time::relative(cache.checked_at, now);
    let when = if relative == "now" {
        "just now".to_owned()
    } else {
        format!("{relative} ago")
    };
    Some(if cache.offline() {
        format!("Last checked {when} · offline, showing cached releases")
    } else {
        format!("Pinned CLIs checked {when}")
    })
}
