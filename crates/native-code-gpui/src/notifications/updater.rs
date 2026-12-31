//! Shared app updater: one check/install across windows; no I/O on the UI thread.
use crate::{
    runtime::{Database, locked},
    theme::*,
};
use gpui::{App, Context, Entity, EventEmitter, Global, Role, div, prelude::*, px};
use native_code_core::app_update::{self, Config, Installation, Installed, Update};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Clone)]
pub(crate) struct Shared(pub Entity<Updater>, Arc<Mutex<InstallGate>>);
impl Global for Shared {}
#[derive(Default)]
struct InstallGate {
    installing: bool,
    quitting: bool,
}

/// A normal quit can cancel a download, but must not interrupt a file swap or
/// a privileged package install. Keep this gate outside the entity borrow so
/// successful installation can call the regular quit path from its callback.
pub(crate) fn defer_quit(cx: &App) -> bool {
    let Some(shared) = cx.try_global::<Shared>() else {
        return false;
    };
    let mut gate = shared.1.lock().unwrap_or_else(|e| e.into_inner());
    gate.quitting = true;
    gate.installing
}
pub(crate) enum Event {
    Changed,
    Error(String),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Disabled,
    Idle,
    Checking,
    Current,
    Available,
    Downloading,
    Installing,
}
enum Progress {
    Download(u64, Option<u64>),
    Installing,
}

const DEFAULT_UPDATE_ENDPOINT: &str =
    "https://github.com/eSagraAI/native-code/releases/latest/download/latest.json";
const POLL_INTERVAL: Duration = Duration::from_secs(4 * 60 * 60);
/// A window focus is a cheap moment to refresh the feed, but never more often
/// than this so switching apps cannot hammer GitHub.
const FOCUS_RECHECK: Duration = Duration::from_secs(30 * 60);
const DISMISSED_KEY: &str = "native-code.dismissedUpdate";

pub(crate) fn version() -> &'static str {
    env!("NATIVE_CODE_VERSION")
}

fn build_config() -> Result<Config, String> {
    let endpoint = option_env!("NATIVE_CODE_UPDATER_ENDPOINT")
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(DEFAULT_UPDATE_ENDPOINT);
    let key = option_env!("NATIVE_CODE_UPDATER_PUBKEY")
        .filter(|value| !value.trim().is_empty())
        .ok_or("This build has no embedded update verification key (set NATIVE_CODE_UPDATER_PUBKEY at build time)")?;
    Config::new(endpoint, key, version())
}
pub(crate) fn shared(store: Database, cx: &mut App) -> Entity<Updater> {
    if let Some(shared) = cx.try_global::<Shared>() {
        return shared.0.clone();
    }
    let entity = cx.new(|cx| Updater::new(store, cx));
    let gate = entity.read(cx).gate.clone();
    cx.set_global(Shared(entity.clone(), gate));
    entity
}

pub(crate) struct Updater {
    config: Option<Config>,
    installation: Option<Installation>,
    store: Database,
    phase: Phase,
    pending: Option<Update>,
    progress: Option<u64>,
    message: Option<String>,
    install_error: Option<String>,
    dismissed: Option<String>,
    last_check: Option<Instant>,
    poll: Option<gpui::Task<()>>,
    gate: Arc<Mutex<InstallGate>>,
}
impl EventEmitter<Event> for Updater {}
impl Updater {
    fn new(store: Database, cx: &mut Context<Self>) -> Self {
        let setup = build_config();
        let (config, message) = match setup {
            Ok(config) => (Some(config), None),
            Err(error) => (None, Some(error)),
        };
        let dismissed = load_dismissed(&store);
        let mut this = Self {
            phase: if config.is_some() {
                Phase::Idle
            } else {
                Phase::Disabled
            },
            config,
            installation: None,
            store,
            pending: None,
            progress: None,
            message,
            install_error: None,
            dismissed,
            last_check: None,
            poll: None,
            gate: Arc::new(Mutex::new(InstallGate::default())),
        };
        if this.config.is_some() {
            this.check(false, cx);
            this.poll = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(POLL_INTERVAL).await;
                    if this.update(cx, |this, cx| this.check(false, cx)).is_err() {
                        break;
                    }
                }
            }));
        }
        this
    }
    fn busy(&self) -> bool {
        matches!(
            self.phase,
            Phase::Checking | Phase::Downloading | Phase::Installing
        )
    }
    pub(crate) fn actionable(&self) -> bool {
        matches!(
            self.phase,
            Phase::Available | Phase::Downloading | Phase::Installing
        )
    }
    fn changed(&self, cx: &mut Context<Self>) {
        cx.emit(Event::Changed);
        cx.notify();
    }
    pub(crate) fn check(&mut self, manual: bool, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let Some(config) = self.config.clone() else {
            self.changed(cx);
            return;
        };
        self.last_check = Some(Instant::now());
        self.phase = Phase::Checking;
        self.message = None;
        self.changed(cx);
        let installation = self.installation.clone();
        let work = cx.background_executor().spawn(async move {
            let installation = match installation {
                Some(installation) => installation,
                None => Installation::detect()?,
            };
            let update = app_update::check(&config, &installation)?;
            Ok::<_, String>((installation, update))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| this.apply_check(result, manual, cx));
        })
        .detach();
    }
    fn apply_check(
        &mut self,
        result: Result<(Installation, Option<Update>), String>,
        manual: bool,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok((installation, update)) => {
                self.installation = Some(installation);
                // Asking from Settings or the app menu is explicit, but only a
                // confirmed newer release clears a dismissal: a failed or
                // current check keeps the preference intact.
                if manual && update.is_some() {
                    self.clear_dismissed(cx);
                }
                self.phase = if update.is_some() {
                    Phase::Available
                } else {
                    Phase::Current
                };
                if update.is_some() {
                    self.install_error = None;
                }
                self.pending = update;
            }
            Err(error) => {
                if self.pending.is_some() {
                    // Keep the pending update's own card/error intact.
                    self.phase = Phase::Available;
                } else {
                    self.phase = Phase::Idle;
                    self.message = Some(error.clone());
                }
                if manual {
                    cx.emit(Event::Error(format!("Couldn’t check for updates: {error}")));
                }
            }
        }
        self.changed(cx);
    }
    pub(crate) fn dismiss(&mut self, cx: &mut Context<Self>) {
        let version = self.pending_version();
        if version.is_empty() || self.busy() {
            return;
        }
        if self.dismissed.as_deref() == Some(version.as_str()) {
            return;
        }
        self.dismissed = Some(version.clone());
        self.install_error = None;
        self.changed(cx);
        self.persist_dismissed(Some(version), cx);
    }
    fn clear_dismissed(&mut self, cx: &mut Context<Self>) {
        if self.dismissed.take().is_some() {
            self.persist_dismissed(None, cx);
        }
    }
    /// Write outside the UI thread; failures only lose the preference, never
    /// the running session.
    fn persist_dismissed(&self, version: Option<String>, cx: &mut Context<Self>) {
        let value = version
            .map(|version| serde_json::json!({"version": version}).to_string())
            .unwrap_or_default();
        let store = self.store.clone();
        cx.background_executor()
            .spawn(async move {
                if let Err(error) =
                    locked(&store).and_then(|store| store.save_setting(DISMISSED_KEY, &value))
                {
                    log::warn!("Could not save dismissed update version: {error}");
                }
            })
            .detach();
    }
    /// Refresh quietly after the window regains focus when the last check is
    /// old enough; a failure stays silent and is retried on the next window.
    pub(crate) fn check_if_stale(&mut self, cx: &mut Context<Self>) {
        if self.config.is_none()
            || self.busy()
            || !matches!(self.phase, Phase::Idle | Phase::Current)
        {
            return;
        }
        if self
            .last_check
            .is_some_and(|at| at.elapsed() < FOCUS_RECHECK)
        {
            return;
        }
        self.check(false, cx);
    }
    fn install(&mut self, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let (Some(update), Some(installation)) = (self.pending.clone(), self.installation.clone())
        else {
            return;
        };
        self.phase = Phase::Downloading;
        self.progress = Some(0);
        self.message = None;
        self.install_error = None;
        self.clear_dismissed(cx);
        self.changed(cx); // Close the double-click window before starting I/O.
        let store = self.store.clone();
        let gate = self.gate.clone();
        let (tx, rx) = async_channel::bounded(8);
        let work = cx.background_executor().spawn(async move {
            let result = (|| {
                let mut last_bytes = 0;
                let mut last_percent = None;
                let download = update.download(|n, total| {
                    let percent = total.filter(|n| *n > 0).map(|total| n.saturating_mul(100) / total);
                    if (percent.is_some() && percent != last_percent) || (percent.is_none() && n - last_bytes >= 1024 * 1024) {
                        let _ = tx.try_send(Progress::Download(n, total));
                        last_percent = percent;
                        last_bytes = n;
                    }
                })?;
                {
                    let mut gate = gate.lock().unwrap_or_else(|e| e.into_inner());
                    if gate.quitting { return Err("The app is closing; the update was not installed".into()); }
                    gate.installing = true;
                }
                let _ = tx.send_blocking(Progress::Installing);
                locked(&store)?.save_setting(
                    "native-code.installedUpdate",
                    &serde_json::json!({"version": update.version.to_string()}).to_string(),
                )?;
                locked(&store)?.save_setting(
                    "native-code.nativeReleaseNotes",
                    &serde_json::json!({"version": update.version.to_string(), "body": update.notes})
                        .to_string(),
                )?;
                update.install(download, &installation)
            })();
            if result.is_err() {
                let _ = locked(&store)
                    .and_then(|store| store.save_setting("native-code.installedUpdate", ""));
            }
            gate.lock().unwrap_or_else(|e| e.into_inner()).installing = false;
            result
        });
        cx.spawn(async move |this, cx| {
            while let Ok(progress) = rx.recv().await {
                if this
                    .update(cx, |this, cx| {
                        match progress {
                            Progress::Download(n, total) => {
                                this.progress = total
                                    .filter(|n| *n > 0)
                                    .map(|total| (n.saturating_mul(100) / total).min(100))
                            }
                            Progress::Installing => this.phase = Phase::Installing,
                        }
                        this.changed(cx);
                    })
                    .is_err()
                {
                    return;
                }
            }
            let result = work.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(Installed::Relaunch(path)) => {
                    if let Err(error) = app_update::schedule_relaunch(&path) {
                        this.phase = Phase::Available;
                        this.message = Some(error.clone());
                        this.install_error = Some(error.clone());
                        cx.emit(Event::Error(format!(
                            "The update was installed. Reopen Native Code to finish: {error}"
                        )));
                        this.changed(cx);
                    } else {
                        crate::quit(cx);
                    }
                }
                Ok(Installed::InstallerStarted) => crate::quit(cx),
                Err(error) => {
                    this.phase = Phase::Available;
                    this.message = Some(error.clone());
                    this.install_error = Some(error.clone());
                    cx.emit(Event::Error(format!(
                        "Couldn’t install the update: {error}"
                    )));
                    this.changed(cx);
                    if this.gate.lock().unwrap_or_else(|e| e.into_inner()).quitting {
                        crate::quit(cx);
                    }
                }
            });
        })
        .detach();
    }
}
/// What the updater offers right now, for Settings' About button.
pub(crate) enum Action {
    Check,
    Install(String),
    Busy(String),
}
pub(crate) fn action(entity: &Entity<Updater>, cx: &App) -> Action {
    let state = entity.read(cx);
    match state.phase {
        Phase::Available => Action::Install(state.pending_version()),
        Phase::Checking => Action::Busy("Checking…".into()),
        Phase::Downloading | Phase::Installing => Action::Busy(state.progress_label()),
        Phase::Disabled | Phase::Idle | Phase::Current => Action::Check,
    }
}
/// A line for Settings' About description: the current state or last outcome.
pub(crate) fn status(entity: &Entity<Updater>, cx: &App) -> Option<String> {
    let state = entity.read(cx);
    match state.phase {
        Phase::Disabled => Some(
            state
                .message
                .clone()
                .unwrap_or_else(|| "Automatic updates aren’t configured for this build.".into()),
        ),
        Phase::Idle => state.message.clone(),
        Phase::Checking => Some("Checking for updates…".into()),
        Phase::Current => Some("You’re on the latest version.".into()),
        Phase::Available => Some(format!(
            "Native Code {} is available.",
            state.pending_version()
        )),
        Phase::Downloading => Some(match state.progress {
            Some(progress) => format!("Downloading update… {progress}%"),
            None => "Downloading update…".into(),
        }),
        Phase::Installing => Some("Installing update…".into()),
    }
}
pub(crate) fn install(entity: &Entity<Updater>, cx: &mut App) {
    entity.update(cx, |updater, cx| updater.install(cx));
}
/// Quiet focus re-check for the shell's window activation observer.
pub(crate) fn check_on_focus(cx: &mut App) {
    let Some(shared) = cx.try_global::<Shared>() else {
        return;
    };
    let entity = shared.0.clone();
    entity.update(cx, |updater, cx| updater.check_if_stale(cx));
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NoticePhase {
    Available { error: Option<String> },
    Downloading { percent: Option<u64> },
    Installing,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Notice {
    pub version: String,
    pub notes: String,
    pub phase: NoticePhase,
}
/// The proactive update card's view-model: an available release the user has
/// not dismissed for that exact version, or an install already in progress.
pub(crate) fn notice(entity: &Entity<Updater>, cx: &App) -> Option<Notice> {
    let state = entity.read(cx);
    let pending = state.pending.as_ref()?;
    let version = pending.version.to_string();
    let phase = match state.phase {
        Phase::Available => {
            if state.dismissed.as_deref() == Some(version.as_str()) {
                return None;
            }
            NoticePhase::Available {
                error: state.install_error.clone(),
            }
        }
        Phase::Downloading => NoticePhase::Downloading {
            percent: state.progress,
        },
        Phase::Installing => NoticePhase::Installing,
        Phase::Disabled | Phase::Idle | Phase::Checking | Phase::Current => return None,
    };
    Some(Notice {
        version,
        notes: pending.notes.clone(),
        phase,
    })
}
fn load_dismissed(store: &Database) -> Option<String> {
    let raw = locked(store).ok()?.setting(DISMISSED_KEY).ok()??;
    parse_dismissed(&raw)
}
fn parse_dismissed(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    match serde_json::from_str::<serde_json::Value>(raw) {
        Ok(value) => value["version"]
            .as_str()
            .map(str::trim)
            .filter(|version| !version.is_empty())
            .map(str::to_owned),
        Err(_) => Some(raw.to_owned()),
    }
}
#[cfg(test)]
pub(crate) fn test_update(version: &str, notes: &str) -> Update {
    Update {
        version: native_code_core::app_update::Version::parse(version).unwrap(),
        notes: notes.into(),
        published_at: None,
        filename: "NativeCode_x64-setup.exe".into(),
        url: format!(
            "https://github.com/eSagraAI/native-code/releases/download/v{version}/NativeCode_x64-setup.exe"
        ),
        sha256: "0".repeat(64),
        size: 10,
        signature: "sig".into(),
        public_key: "key".into(),
    }
}
#[cfg(test)]
pub(crate) fn test_set_available(
    entity: &Entity<Updater>,
    version: &str,
    notes: &str,
    cx: &mut App,
) {
    let update = test_update(version, notes);
    entity.update(cx, |updater, cx| {
        updater.installation = Some(Installation {
            kind: app_update::PackageKind::Nsis,
            path: std::path::PathBuf::from("native-code.exe"),
        });
        updater.pending = Some(update);
        updater.phase = Phase::Available;
        updater.message = None;
        updater.install_error = None;
        updater.changed(cx);
    });
}
#[cfg(test)]
pub(crate) fn test_set_phase(
    entity: &Entity<Updater>,
    phase: &str,
    percent: Option<u64>,
    cx: &mut App,
) {
    entity.update(cx, |updater, cx| {
        updater.phase = match phase {
            "downloading" => Phase::Downloading,
            "installing" => Phase::Installing,
            _ => updater.phase,
        };
        updater.progress = percent;
        updater.changed(cx);
    });
}
#[cfg(test)]
pub(crate) fn test_set_pending_url(entity: &Entity<Updater>, url: &str, cx: &mut App) {
    entity.update(cx, |updater, cx| {
        if let Some(pending) = updater.pending.as_mut() {
            pending.url = url.into();
        }
        updater.changed(cx);
    });
}
impl Updater {
    fn pending_version(&self) -> String {
        self.pending
            .as_ref()
            .map(|u| u.version.to_string())
            .unwrap_or_default()
    }
    fn progress_label(&self) -> String {
        match self.phase {
            Phase::Installing => "Installing…".into(),
            _ => self
                .progress
                .map(|p| format!("Downloading {p}%"))
                .unwrap_or_else(|| "Downloading…".into()),
        }
    }
}
/// The sidebar's update card, shown while an update is available or installing.
pub(crate) fn row(entity: Entity<Updater>, cx: &App) -> gpui::AnyElement {
    let action = entity.clone();
    let state = entity.read(cx);
    let available = state.phase == Phase::Available;
    // Matches the desktop footer: one line, accent-tinted until it starts.
    let label = if available {
        format!("Update to v{}", state.pending_version())
    } else {
        state.progress_label()
    };
    let glyph = if state.busy() {
        crate::pulse::looping(
            "native-update-spin",
            Duration::from_secs(1),
            crate::pulse::Rate::Smooth,
            |turn| {
                icon("loader", 16.)
                    .text_color(content(0.7))
                    .with_transformation(gpui::Transformation::rotate(gpui::percentage(turn)))
            },
        )
        .into_any_element()
    } else {
        icon("arrow-down-circle", 16.)
            .text_color(accent_color())
            .into_any_element()
    };
    let mut button = div()
        .id("install-native-update")
        .role(Role::Button)
        .rounded(px(8.))
        .px_2()
        .py_2()
        .flex()
        .items_center()
        .gap_2()
        .bg(if available {
            accent_color().opacity(0.15)
        } else {
            content(0.05)
        })
        .text_color(content(if available { 1. } else { 0.75 }))
        .child(
            div()
                .size(px(18.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(glyph),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(label),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(11.))
                        .text_color(content(0.4))
                        .child(format!("v{}", version())),
                ),
        );
    if available {
        button = button
            .aria_label("Install the available Native Code update")
            .cursor_pointer()
            .hover(|s| s.bg(accent_color().opacity(0.2)))
            .on_click(move |_, _, cx| action.update(cx, |updater, cx| updater.install(cx)));
    }
    div()
        .id("native-app-update")
        .role(Role::Status)
        .w_full()
        .min_w_0()
        .child(button)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;
    use std::sync::{Arc, Mutex};
    #[gpui::test]
    fn quit_waits_for_installation_to_finish(cx: &mut TestAppContext) {
        let store = Arc::new(Mutex::new(
            native_code_core::store::Store::open(std::path::Path::new(":memory:")).unwrap(),
        ));
        let updater = cx.update(|cx| shared(store, cx));
        let gate = updater.read_with(cx, |updater, _| updater.gate.clone());
        gate.lock().unwrap().installing = true;
        assert!(cx.update(|cx| defer_quit(cx)));
        assert!(gate.lock().unwrap().quitting);
        gate.lock().unwrap().installing = false;
        assert!(!cx.update(|cx| defer_quit(cx)));
    }
    #[test]
    fn embedded_version_matches_cargo_package() {
        assert_eq!(version(), env!("CARGO_PKG_VERSION"));
        match build_config() {
            Ok(config) => assert_eq!(config.current.to_string(), version()),
            Err(error) => assert!(!error.is_empty()),
        }
    }

    #[gpui::test]
    fn settings_status_and_actions_reflect_each_updater_phase(cx: &mut TestAppContext) {
        let store = Arc::new(Mutex::new(
            native_code_core::store::Store::open(std::path::Path::new(":memory:")).unwrap(),
        ));
        let updater = cx.update(|cx| shared(store, cx));
        let update = Update {
            version: native_code_core::app_update::Version::parse("0.2.0").unwrap(),
            notes: "Notes".into(),
            published_at: None,
            filename: "NativeCode_0.2.0_x64-setup.exe".into(),
            url: "https://github.com/eSagraAI/native-code/releases/download/v0.2.0/NativeCode_0.2.0_x64-setup.exe".into(),
            sha256: "0".repeat(64),
            size: 10,
            signature: "sig".into(),
            public_key: "key".into(),
        };
        let status_of = |cx: &mut TestAppContext| cx.update(|cx| status(&updater, cx));
        let action_of = |cx: &mut TestAppContext| cx.update(|cx| action(&updater, cx));

        updater.update(cx, |view, _| {
            view.phase = Phase::Disabled;
            view.message = Some("disabled".into());
        });
        assert_eq!(status_of(cx).as_deref(), Some("disabled"));
        assert!(matches!(action_of(cx), Action::Check));

        updater.update(cx, |view, _| {
            view.phase = Phase::Idle;
            view.message = Some("temporary failure".into());
        });
        assert_eq!(status_of(cx).as_deref(), Some("temporary failure"));
        assert!(matches!(action_of(cx), Action::Check));

        updater.update(cx, |view, _| {
            view.phase = Phase::Checking;
            view.message = None;
        });
        assert_eq!(status_of(cx).as_deref(), Some("Checking for updates…"));
        assert!(matches!(action_of(cx), Action::Busy(label) if label == "Checking…"));

        updater.update(cx, |view, _| {
            view.phase = Phase::Current;
            view.message = None;
            view.pending = None;
        });
        assert_eq!(
            status_of(cx).as_deref(),
            Some("You’re on the latest version.")
        );
        assert!(matches!(action_of(cx), Action::Check));

        updater.update(cx, |view, _| {
            view.phase = Phase::Available;
            view.message = None;
            view.pending = Some(update.clone());
            view.progress = None;
        });
        assert_eq!(
            status_of(cx).as_deref(),
            Some("Native Code 0.2.0 is available.")
        );
        assert!(matches!(action_of(cx), Action::Install(version) if version == "0.2.0"));

        updater.update(cx, |view, _| {
            view.phase = Phase::Downloading;
            view.progress = Some(42);
            view.message = None;
        });
        assert_eq!(status_of(cx).as_deref(), Some("Downloading update… 42%"));
        assert!(matches!(action_of(cx), Action::Busy(label) if label == "Downloading 42%"));

        updater.update(cx, |view, _| {
            view.phase = Phase::Installing;
            view.message = None;
        });
        assert_eq!(status_of(cx).as_deref(), Some("Installing update…"));
        assert!(matches!(action_of(cx), Action::Busy(label) if label == "Installing…"));
    }

    #[gpui::test]
    fn notice_tracks_available_progress_dismissal_and_errors(cx: &mut TestAppContext) {
        let store = Arc::new(Mutex::new(
            native_code_core::store::Store::open(std::path::Path::new(":memory:")).unwrap(),
        ));
        let updater = cx.update(|cx| shared(store.clone(), cx));
        let update = test_update("0.2.0", "- Faster startup\n- Fixed sync");
        assert!(cx.update(|cx| notice(&updater, cx)).is_none());
        updater.update(cx, |view, _| {
            view.phase = Phase::Disabled;
            view.pending = Some(update.clone());
        });
        assert!(
            cx.update(|cx| notice(&updater, cx)).is_none(),
            "builds without a native installation stay quiet"
        );
        updater.update(cx, |view, _| {
            view.phase = Phase::Current;
            view.pending = None;
        });
        assert!(cx.update(|cx| notice(&updater, cx)).is_none());

        updater.update(cx, |view, _| {
            view.phase = Phase::Available;
            view.pending = Some(update.clone());
            view.install_error = None;
            view.dismissed = None;
        });
        let available = cx
            .update(|cx| notice(&updater, cx))
            .expect("available notice");
        assert_eq!(available.version, "0.2.0");
        assert_eq!(available.notes, "- Faster startup\n- Fixed sync");
        assert_eq!(available.phase, NoticePhase::Available { error: None });
        assert!(cx.update(|cx| status(&updater, cx)).is_some());

        updater.update(cx, |view, cx| view.dismiss(cx));
        assert!(cx.update(|cx| notice(&updater, cx)).is_none());
        cx.run_until_parked();
        let stored = locked(&store)
            .unwrap()
            .setting(DISMISSED_KEY)
            .unwrap()
            .expect("dismissal persisted");
        assert_eq!(parse_dismissed(&stored).as_deref(), Some("0.2.0"));
        // Settings still offers the update; the card stays hidden only for 0.2.0.
        assert!(matches!(
            cx.update(|cx| action(&updater, cx)),
            Action::Install(version) if version == "0.2.0"
        ));
        updater.update(cx, |view, _| {
            view.pending = Some(test_update("0.3.0", "- Next release"));
            view.phase = Phase::Available;
        });
        let next = cx
            .update(|cx| notice(&updater, cx))
            .expect("new version shows again");
        assert_eq!(next.version, "0.3.0");

        // Manual checks resurface a dismissed version only when the check
        // confirms the newer release; a failing check keeps the preference.
        updater.update(cx, |view, _| view.pending = Some(update.clone()));
        updater.update(cx, |view, cx| view.dismiss(cx));
        assert!(cx.update(|cx| notice(&updater, cx)).is_none());
        updater.update(cx, |view, cx| {
            view.apply_check(Err("offline".into()), true, cx)
        });
        assert!(cx.update(|cx| notice(&updater, cx)).is_none());
        updater.update(cx, |view, cx| {
            let installation = Installation {
                kind: native_code_core::app_update::PackageKind::Nsis,
                path: std::path::PathBuf::from("native-code.exe"),
            };
            view.apply_check(Ok((installation, Some(update.clone()))), true, cx);
        });
        assert!(cx.update(|cx| notice(&updater, cx)).is_some());
        cx.run_until_parked();

        updater.update(cx, |view, _| {
            view.phase = Phase::Downloading;
            view.progress = Some(42);
        });
        assert_eq!(
            cx.update(|cx| notice(&updater, cx)).unwrap().phase,
            NoticePhase::Downloading { percent: Some(42) }
        );
        updater.update(cx, |view, _| {
            view.phase = Phase::Installing;
            view.progress = Some(100);
        });
        assert_eq!(
            cx.update(|cx| notice(&updater, cx)).unwrap().phase,
            NoticePhase::Installing
        );
        updater.update(cx, |view, _| {
            view.phase = Phase::Available;
            view.install_error = Some("network down".into());
        });
        assert_eq!(
            cx.update(|cx| notice(&updater, cx)).unwrap().phase,
            NoticePhase::Available {
                error: Some("network down".into())
            }
        );
    }

    #[gpui::test]
    fn stale_focus_check_waits_for_the_interval_and_skips_busy_phases(cx: &mut TestAppContext) {
        let store = Arc::new(Mutex::new(
            native_code_core::store::Store::open(std::path::Path::new(":memory:")).unwrap(),
        ));
        let updater = cx.update(|cx| shared(store, cx));
        // Without an embedded feed there is nothing to re-check.
        updater.update(cx, |view, cx| {
            view.phase = Phase::Current;
            view.last_check = None;
            view.check_if_stale(cx);
            assert_eq!(view.phase, Phase::Current);
        });
        updater.update(cx, |view, cx| {
            view.config = Some(
                Config::new(
                    DEFAULT_UPDATE_ENDPOINT,
                    include_str!(
                        "../../../native-code-core/src/app_update/fixtures/public-key.txt"
                    ),
                    version(),
                )
                .unwrap(),
            );
            view.phase = Phase::Current;
            view.last_check = Some(Instant::now());
            view.check_if_stale(cx);
            assert_eq!(view.phase, Phase::Current, "fresh check is not repeated");
            view.phase = Phase::Available;
            view.last_check = Some(Instant::now() - FOCUS_RECHECK * 2);
            view.check_if_stale(cx);
            assert_eq!(view.phase, Phase::Available, "available update is kept");
            view.phase = Phase::Checking;
            view.check_if_stale(cx);
            assert_eq!(view.phase, Phase::Checking, "busy check is not restarted");
        });
    }

    #[gpui::test]
    fn windows_share_one_updater_and_busy_operations_cannot_start_again(cx: &mut TestAppContext) {
        let store = Arc::new(Mutex::new(
            native_code_core::store::Store::open(std::path::Path::new(":memory:")).unwrap(),
        ));
        let first = cx.update(|cx| shared(store.clone(), cx));
        let second = cx.update(|cx| shared(store, cx));
        assert_eq!(first.entity_id(), second.entity_id());
        first.update(cx, |view, cx| {
            assert!(!view.actionable());
            for phase in [Phase::Downloading, Phase::Installing] {
                view.phase = phase;
                view.progress = Some(42);
                view.install(cx);
                view.check(true, cx);
                assert_eq!(view.phase, phase);
                assert_eq!(view.progress, Some(42));
                assert!(view.actionable());
            }
            view.phase = Phase::Current;
            assert!(!view.actionable());
        });
    }
}

#[cfg(test)]
mod dismiss_tests {
    use super::*;
    #[test]
    fn dismissed_version_loads_independently_of_the_feed_config() {
        let store: Database = Arc::new(Mutex::new(
            native_code_core::store::Store::open(std::path::Path::new(":memory:")).unwrap(),
        ));
        locked(&store)
            .unwrap()
            .save_setting(DISMISSED_KEY, r#"{"version":"0.4.0"}"#)
            .unwrap();
        assert_eq!(load_dismissed(&store).as_deref(), Some("0.4.0"));
    }
    #[test]
    fn dismissed_versions_parse_from_json_or_plain_text() {
        assert_eq!(
            parse_dismissed(r#"{"version":"0.2.0"}"#).as_deref(),
            Some("0.2.0")
        );
        assert_eq!(parse_dismissed(" 0.2.0 ").as_deref(), Some("0.2.0"));
        assert_eq!(parse_dismissed(""), None);
        assert_eq!(parse_dismissed("{}"), None);
    }
}
