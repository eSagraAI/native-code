//! Integrated browser engine: launches an isolated headless Edge/Chrome,
//! streams its active tab into the GPUI surface and exposes blocking commands
//! for the native browser UI and the model tools.
mod events;
mod tools;

use super::{
    cdp::{CdpConnection, CdpEvent},
    launch::{self, BrowserLaunch},
    snapshot,
    store::{now_ms, Bookmark, BookmarkStore, HistoryEntry, HistoryStore},
    util::{normalize_address, truncate_chars},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, Weak,
    },
    thread,
    time::{Duration, Instant},
};

pub const DEFAULT_VIEWPORT_WIDTH: f64 = 900.;
pub const DEFAULT_VIEWPORT_HEIGHT: f64 = 620.;
pub const MIN_ZOOM: f64 = 0.5;
pub const MAX_ZOOM: f64 = 2.5;
const DIALOG_TIMEOUT: Duration = Duration::from_secs(300);
const VIEWER_MANUAL: u8 = 1;
const VIEWER_SIDEBAR: u8 = 2;
const VIEWER_PIP: u8 = 4;

/// Independent consumers of the active tab's screencast. The engine encodes
/// frames while at least one viewer is visible; closing the sidebar browser
/// keeps the floating preview live and vice versa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserViewer {
    Manual,
    Sidebar,
    Pip,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct DownloadInfo {
    pub id: String,
    pub filename: String,
    pub url: String,
    pub state: String,
    pub received: u64,
    pub total: u64,
    pub path: Option<String>,
    pub started_at: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DialogInfo {
    pub id: String,
    pub tab_id: String,
    pub kind: String,
    pub message: String,
    pub default_prompt: String,
    pub deadline_ms: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TabInfo {
    pub id: String,
    pub title: String,
    pub url: String,
    pub loading: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub zoom: f64,
    pub active: bool,
}

#[derive(Clone, Debug, Default)]
pub struct UiSnapshot {
    pub running: bool,
    pub launching: bool,
    pub browser_name: Option<String>,
    pub browser_version: Option<String>,
    pub error: Option<String>,
    pub tabs: Vec<TabInfo>,
    pub active: Option<String>,
    pub downloads: Vec<DownloadInfo>,
    pub dialog: Option<DialogInfo>,
    pub downloads_dir: String,
}

#[derive(Clone, Debug)]
pub struct FramePixels {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    pub sequence: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClickOutcome {
    Dispatched,
    /// The click landed on an `<input type=file>`; the UI must open a picker
    /// and call [`BrowserService::upload_files_at_surface`].
    FileInput,
}

#[derive(Clone, Debug)]
pub struct AnnotationResult {
    pub path: String,
    pub url: String,
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub note: String,
    pub target: Option<Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ElementDetails {
    #[serde(flatten)]
    pub raw: Value,
}

pub(super) struct Notifier {
    subscribers: Mutex<Vec<async_channel::Sender<()>>>,
}

impl Notifier {
    fn new() -> Self {
        Self {
            subscribers: Mutex::new(Vec::new()),
        }
    }
    pub(super) fn subscribe(&self) -> async_channel::Receiver<()> {
        let (tx, rx) = async_channel::bounded(1);
        if let Ok(mut subscribers) = self.subscribers.lock() {
            subscribers.retain(|sender| !sender.is_closed());
            subscribers.push(tx);
        }
        rx
    }
    pub(super) fn notify(&self) {
        if let Ok(mut subscribers) = self.subscribers.lock() {
            subscribers.retain(|sender| {
                if sender.is_closed() {
                    return false;
                }
                let _ = sender.try_send(());
                true
            });
        }
    }
}

pub(super) struct Inner {
    pub root: PathBuf,
    pub profile_dir: PathBuf,
    pub downloads_dir: PathBuf,
    pub shots_dir: PathBuf,
    pub annotations_dir: PathBuf,
    pub history: Mutex<HistoryStore>,
    pub bookmarks: Mutex<BookmarkStore>,
    pub live: Mutex<Option<Arc<Live>>>,
    pub launch_lock: Mutex<()>,
    pub launching: AtomicBool,
    viewers: std::sync::atomic::AtomicU8,
    pub launch_error: Mutex<Option<String>>,
    pub notifier: Notifier,
    pub executable_override: Option<PathBuf>,
    pub input_tx: async_channel::Sender<UiInput>,
    pub shutdown: AtomicBool,
}

impl Inner {
    fn viewer_mask(&self) -> u8 {
        self.viewers.load(Ordering::Acquire)
    }

    fn viewer_visible(&self) -> bool {
        self.viewer_mask() != 0
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        let live = self.live.lock().ok().and_then(|mut live| live.take());
        if let Some(live) = live {
            live.stop();
        }
    }
}

#[derive(Clone)]
pub struct BrowserService {
    pub(super) inner: Arc<Inner>,
}

pub(super) enum UiInput {
    MouseDown {
        tab_id: String,
        x: f64,
        y: f64,
        button: String,
        click_count: u32,
        modifiers: u8,
    },
    MouseUp {
        tab_id: String,
        x: f64,
        y: f64,
        button: String,
        click_count: u32,
        modifiers: u8,
    },
    MouseMove {
        tab_id: String,
        x: f64,
        y: f64,
        buttons: u8,
    },
    Wheel {
        tab_id: String,
        x: f64,
        y: f64,
        delta_x: f64,
        delta_y: f64,
    },
    Key {
        tab_id: String,
        key: String,
        modifiers: Vec<String>,
    },
    Text {
        tab_id: String,
        text: String,
    },
}

pub(super) struct TabRecord {
    pub target_id: String,
    pub session_id: String,
    pub title: String,
    pub url: String,
    pub loading: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub zoom: f64,
    pub surface_width: f64,
    pub surface_height: f64,
    pub visible: bool,
    pub nav_seq: u64,
    pub load_seq: u64,
    pub inflight: usize,
    pub idle_since: Option<Instant>,
    pub pending_dialog: Option<DialogInfo>,
    pub console: VecDeque<ConsoleEntry>,
}

#[derive(Clone, Debug)]
pub(super) struct ConsoleEntry {
    pub level: String,
    pub text: String,
}

pub(super) struct LiveState {
    pub tabs: Vec<TabRecord>,
    pub active: Option<String>,
    pub downloads: Vec<DownloadInfo>,
    pub frame: Option<Arc<FramePixels>>,
    pub frame_seq: u64,
    pub error: Option<String>,
}

pub(super) struct Live {
    pub inner: Weak<Inner>,
    pub cdp: Arc<CdpConnection>,
    pub process: Mutex<BrowserLaunch>,
    pub state: Mutex<LiveState>,
    pub attach_lock: Mutex<()>,
    pub browser_name: String,
    pub browser_version: Option<String>,
    pub user_agent: Option<String>,
    pub stop_flag: AtomicBool,
    pub open_seq: AtomicU64,
    pub dialog_seq: AtomicU64,
}

impl Live {
    fn launch(inner: &Arc<Inner>) -> Result<Arc<Self>, String> {
        let executable = match &inner.executable_override {
            Some(path) => path.clone(),
            None => launch::discover_executable()?,
        };
        let mut process = launch::launch(&inner.profile_dir, &executable)?;
        let (cdp, events_rx) =
            match CdpConnection::connect(&process.ws_url, Duration::from_secs(10)) {
                Ok(connection) => connection,
                Err(error) => {
                    process.kill();
                    return Err(format!(
                        "Could not connect to the browser DevTools endpoint: {error}"
                    ));
                }
            };
        let version = cdp
            .call_timeout(
                "Browser.getVersion",
                json!({}),
                None,
                Duration::from_secs(5),
            )
            .unwrap_or(Value::Null);
        let user_agent = version["userAgent"]
            .as_str()
            .map(|ua| ua.replace("HeadlessChrome", "Chrome"));
        let browser_version = version["product"].as_str().map(|product| {
            product
                .trim_start_matches("HeadlessChrome/")
                .trim_start_matches("Chrome/")
                .trim_start_matches("Edg/")
                .to_owned()
        });
        let live = Arc::new(Self {
            inner: Arc::downgrade(inner),
            cdp,
            process: Mutex::new(process),
            state: Mutex::new(LiveState {
                tabs: Vec::new(),
                active: None,
                downloads: Vec::new(),
                frame: None,
                frame_seq: 0,
                error: None,
            }),
            attach_lock: Mutex::new(()),
            browser_name: launch::browser_label(&executable),
            browser_version,
            user_agent,
            stop_flag: AtomicBool::new(false),
            open_seq: AtomicU64::new(1),
            dialog_seq: AtomicU64::new(1),
        });
        if let Err(error) = live.initialize() {
            live.stop();
            return Err(error);
        }
        let pump = live.clone();
        thread::Builder::new()
            .name("nc-browser-pump".into())
            .spawn(move || pump.pump(events_rx))
            .map_err(|e| format!("Cannot start the browser event pump: {e}"))?;
        Ok(live)
    }

    fn initialize(self: &Arc<Self>) -> Result<(), String> {
        let downloads = self
            .inner
            .upgrade()
            .ok_or_else(|| "Browser service closed".to_owned())?
            .downloads_dir
            .clone();
        std::fs::create_dir_all(&downloads).map_err(|e| e.to_string())?;
        self.cdp.call_timeout(
            "Browser.setDownloadBehavior",
            json!({"behavior":"allowAndName","downloadPath":downloads,"eventsEnabled":true}),
            None,
            Duration::from_secs(5),
        )?;
        self.cdp.call_timeout(
            "Target.setDiscoverTargets",
            json!({"discover": true}),
            None,
            Duration::from_secs(5),
        )?;
        let targets =
            self.cdp
                .call_timeout("Target.getTargets", json!({}), None, Duration::from_secs(5))?;
        let mut initial = Vec::new();
        for info in targets["targetInfos"].as_array().into_iter().flatten() {
            if info["type"] == "page" && web_target(info["url"].as_str().unwrap_or("")) {
                if let Some(id) = info["targetId"].as_str() {
                    initial.push(id.to_owned());
                }
            }
        }
        for target in initial {
            let _ = self.attach_target(&target, false);
        }
        if self.with_state(|state| state.tabs.is_empty()) {
            let created = self.cdp.call_timeout(
                "Target.createTarget",
                json!({"url": "about:blank"}),
                None,
                Duration::from_secs(5),
            )?;
            let target = created["targetId"]
                .as_str()
                .ok_or("Browser did not create a tab")?;
            self.attach_target(target, true)?;
        }
        // Ensure exactly one tab is active and screencast follows visibility.
        let (active, visible) = self.with_state(|state| {
            let active = state
                .active
                .clone()
                .or_else(|| state.tabs.first().map(|tab| tab.target_id.clone()));
            (active, self.is_visible())
        });
        if let Some(active) = active {
            self.set_active(&active, visible)?;
        }
        Ok(())
    }

    fn with_state<T>(&self, f: impl FnOnce(&mut LiveState) -> T) -> T {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        f(&mut state)
    }

    fn notify(&self) {
        if let Some(inner) = self.inner.upgrade() {
            inner.notifier.notify();
        }
    }

    fn is_visible(&self) -> bool {
        self.inner
            .upgrade()
            .is_some_and(|inner| inner.viewer_visible())
    }

    fn set_error(&self, error: Option<String>) {
        self.with_state(|state| state.error = error);
        self.notify();
    }

    fn stop(&self) {
        if self.stop_flag.swap(true, Ordering::AcqRel) {
            return;
        }
        self.cdp.close();
        if let Ok(mut process) = self.process.lock() {
            process.kill();
        }
    }

    fn session_for(&self, target_id: &str) -> Result<String, String> {
        self.with_state(|state| {
            state
                .tabs
                .iter()
                .find(|tab| tab.target_id == target_id)
                .map(|tab| tab.session_id.clone())
        })
        .ok_or_else(|| "That browser tab no longer exists.".to_owned())
    }

    fn target_for_session(&self, session_id: &str) -> Option<String> {
        self.with_state(|state| {
            state
                .tabs
                .iter()
                .find(|tab| tab.session_id == session_id)
                .map(|tab| tab.target_id.clone())
        })
    }

    pub(super) fn active_tab(&self) -> Result<String, String> {
        self.with_state(|state| {
            state
                .active
                .clone()
                .or_else(|| state.tabs.first().map(|tab| tab.target_id.clone()))
        })
        .ok_or_else(|| "No browser tab is open.".to_owned())
    }

    fn resolve_tab(&self, tab_id: Option<&str>) -> Result<String, String> {
        match tab_id {
            Some(id) if !id.trim().is_empty() => {
                if self.with_state(|state| state.tabs.iter().any(|tab| tab.target_id == id)) {
                    Ok(id.to_owned())
                } else {
                    Err(format!(
                        "Unknown tabId {id}. Use browser_tabs to list open tabs."
                    ))
                }
            }
            _ => self.active_tab(),
        }
    }

    fn cdp_call(&self, tab_id: &str, method: &str, params: Value) -> Result<Value, String> {
        let session = self.session_for(tab_id)?;
        self.cdp.call(method, params, Some(&session))
    }

    fn cdp_call_timeout(
        &self,
        tab_id: &str,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        let session = self.session_for(tab_id)?;
        self.cdp
            .call_timeout(method, params, Some(&session), timeout)
    }

    fn attach_target(self: &Arc<Self>, target_id: &str, activate: bool) -> Result<String, String> {
        let _guard = self.attach_lock.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(session) = self.with_state(|state| {
            state
                .tabs
                .iter()
                .find(|tab| tab.target_id == target_id)
                .map(|tab| tab.session_id.clone())
        }) {
            return Ok(session);
        }
        let attached = self.cdp.call_timeout(
            "Target.attachToTarget",
            json!({"targetId": target_id, "flatten": true}),
            None,
            Duration::from_secs(6),
        )?;
        let session = attached["sessionId"]
            .as_str()
            .ok_or("Browser did not attach the new tab")?
            .to_owned();
        for (method, params) in [
            ("Page.enable", json!({})),
            ("Page.setLifecycleEventsEnabled", json!({"enabled": true})),
            ("Runtime.enable", json!({})),
            ("Network.enable", json!({})),
            ("Log.enable", json!({})),
            ("DOM.enable", json!({})),
        ] {
            let _ = self
                .cdp
                .call_timeout(method, params, Some(&session), Duration::from_secs(5));
        }
        if let Some(user_agent) = &self.user_agent {
            let _ = self.cdp.call_timeout(
                "Network.setUserAgentOverride",
                json!({"userAgent": user_agent}),
                Some(&session),
                Duration::from_secs(4),
            );
        }
        let mut info = self
            .cdp
            .call_timeout(
                "Target.getTargetInfo",
                json!({"targetId": target_id}),
                None,
                Duration::from_secs(4),
            )
            .unwrap_or(Value::Null);
        if info["targetInfo"].is_null() {
            info = json!({"targetInfo": {"title": "", "url": "about:blank"}});
        }
        let target = &info["targetInfo"];
        let title = target["title"].as_str().unwrap_or("").to_owned();
        let url = target["url"].as_str().unwrap_or("about:blank").to_owned();
        let (width, height) = self.with_state(|state| {
            state
                .tabs
                .iter()
                .find(|tab| tab.target_id == state.active.clone().unwrap_or_default())
                .map(|tab| (tab.surface_width, tab.surface_height))
                .unwrap_or((DEFAULT_VIEWPORT_WIDTH, DEFAULT_VIEWPORT_HEIGHT))
        });
        let tab = TabRecord {
            target_id: target_id.to_owned(),
            session_id: session.clone(),
            title,
            url,
            loading: false,
            can_go_back: false,
            can_go_forward: false,
            zoom: 1.0,
            surface_width: width,
            surface_height: height,
            visible: false,
            nav_seq: 0,
            load_seq: 0,
            inflight: 0,
            idle_since: None,
            pending_dialog: None,
            console: VecDeque::new(),
        };
        self.with_state(|state| {
            state.tabs.push(tab);
            if state.active.is_none() {
                state.active = Some(target_id.to_owned());
            }
        });
        let _ = self.apply_metrics(target_id);
        self.notify();
        if activate || self.with_state(|state| state.active.as_deref() == Some(target_id)) {
            let _ = self.set_active(target_id, self.is_visible());
        }
        Ok(session)
    }

    fn set_active(&self, target_id: &str, screencast: bool) -> Result<(), String> {
        let (previous, session) = self.with_state(|state| {
            if !state.tabs.iter().any(|tab| tab.target_id == target_id) {
                return (None, None);
            }
            let previous = state.active.clone().filter(|active| active != target_id);
            state.active = Some(target_id.to_owned());
            let session = state
                .tabs
                .iter()
                .find(|tab| tab.target_id == target_id)
                .map(|tab| tab.session_id.clone());
            (previous, session)
        });
        if session.is_none() {
            return Err("That browser tab no longer exists.".into());
        }
        if let Some(previous) = previous {
            if let Ok(old_session) = self.session_for(&previous) {
                let _ = self.cdp.call_timeout(
                    "Page.stopScreencast",
                    json!({}),
                    Some(&old_session),
                    Duration::from_secs(3),
                );
            }
            self.with_state(|state| {
                for tab in &mut state.tabs {
                    if tab.target_id == previous {
                        tab.visible = false;
                    }
                }
            });
        }
        self.with_state(|state| {
            for tab in &mut state.tabs {
                tab.visible = tab.target_id == target_id && screencast;
            }
        });
        if screencast {
            self.apply_metrics(target_id)?;
            self.start_screencast(target_id)?;
        }
        self.notify();
        Ok(())
    }

    fn apply_metrics(&self, target_id: &str) -> Result<(), String> {
        let (width, height, zoom) = self
            .with_state(|state| {
                state
                    .tabs
                    .iter()
                    .find(|tab| tab.target_id == target_id)
                    .map(|tab| (tab.surface_width, tab.surface_height, tab.zoom))
            })
            .ok_or_else(|| "That browser tab no longer exists.".to_owned())?;
        let surface_width = width.clamp(240.0, 2400.0);
        let surface_height = height.clamp(180.0, 2000.0);
        let css_width = (surface_width / zoom).round().max(120.0);
        let css_height = (surface_height / zoom).round().max(120.0);
        let session = self.session_for(target_id)?;
        self.cdp.call_timeout(
            "Emulation.setDeviceMetricsOverride",
            json!({
                "width": css_width,
                "height": css_height,
                "deviceScaleFactor": zoom,
                "mobile": false,
                "screenWidth": css_width,
                "screenHeight": css_height
            }),
            Some(&session),
            Duration::from_secs(4),
        )?;
        Ok(())
    }

    fn start_screencast(&self, target_id: &str) -> Result<(), String> {
        let (width, height) = self
            .with_state(|state| {
                state
                    .tabs
                    .iter()
                    .find(|tab| tab.target_id == target_id)
                    .map(|tab| (tab.surface_width, tab.surface_height))
            })
            .ok_or_else(|| "That browser tab no longer exists.".to_owned())?;
        let session = self.session_for(target_id)?;
        let _ = self.cdp.call_timeout(
            "Page.stopScreencast",
            json!({}),
            Some(&session),
            Duration::from_secs(3),
        );
        self.cdp.call_timeout(
            "Page.startScreencast",
            json!({
                "format": "jpeg",
                "quality": 72,
                "maxWidth": width.clamp(240.0, 2400.0).ceil() as i64,
                "maxHeight": height.clamp(180.0, 2000.0).ceil() as i64,
                "everyNthFrame": 1
            }),
            Some(&session),
            Duration::from_secs(4),
        )?;
        Ok(())
    }

    fn refresh_nav_state(&self, target_id: &str) {
        let Ok(session) = self.session_for(target_id) else {
            return;
        };
        let Ok(history) = self.cdp.call_timeout(
            "Page.getNavigationHistory",
            json!({}),
            Some(&session),
            Duration::from_secs(3),
        ) else {
            return;
        };
        let current = history["currentIndex"].as_i64().unwrap_or(0).max(0) as usize;
        let count = history["entries"].as_array().map_or(0, Vec::len);
        let back = current > 0;
        let forward = current + 1 < count;
        self.with_state(|state| {
            if let Some(tab) = state.tabs.iter_mut().find(|tab| tab.target_id == target_id) {
                tab.can_go_back = back;
                tab.can_go_forward = forward;
            }
        });
    }

    fn note_history(&self, target_id: &str, title: Option<&str>) {
        let tab = self.with_state(|state| {
            state
                .tabs
                .iter()
                .find(|tab| tab.target_id == target_id)
                .map(|tab| (tab.url.clone(), tab.title.clone()))
        });
        let Some((url, current_title)) = tab else {
            return;
        };
        let title = title
            .filter(|t| !t.trim().is_empty())
            .unwrap_or(&current_title);
        let inner = self.inner.upgrade();
        if let Some(inner) = inner {
            let mut history = inner.history.lock().ok();
            if let Some(history) = history.as_mut() {
                if title.trim().is_empty() {
                    history.record(&url, &url);
                } else {
                    history.record(&url, title);
                }
            }
        }
    }

    fn latest_tab_snapshot(&self, target_id: &str) -> TabInfo {
        self.with_state(|state| {
            state
                .tabs
                .iter()
                .find(|tab| tab.target_id == target_id)
                .map(|tab| TabInfo {
                    id: tab.target_id.clone(),
                    title: tab.title.clone(),
                    url: tab.url.clone(),
                    loading: tab.loading,
                    can_go_back: tab.can_go_back,
                    can_go_forward: tab.can_go_forward,
                    zoom: tab.zoom,
                    active: state.active.as_deref() == Some(tab.target_id.as_str()),
                })
                .unwrap_or(TabInfo {
                    id: target_id.to_owned(),
                    title: String::new(),
                    url: String::new(),
                    loading: false,
                    can_go_back: false,
                    can_go_forward: false,
                    zoom: 1.0,
                    active: false,
                })
        })
    }

    fn tab_url_title(&self, target_id: &str) -> (String, String) {
        self.with_state(|state| {
            state
                .tabs
                .iter()
                .find(|tab| tab.target_id == target_id)
                .map(|tab| (tab.url.clone(), tab.title.clone()))
                .unwrap_or_default()
        })
    }

    fn pending_dialog(&self, target_id: &str) -> Option<DialogInfo> {
        self.with_state(|state| {
            state
                .tabs
                .iter()
                .find(|tab| tab.target_id == target_id)
                .and_then(|tab| tab.pending_dialog.clone())
        })
    }

    /// Removes the tab from the live registry. The caller handles activating a
    /// neighbour; the pump also calls this for `Target.targetDestroyed`.
    fn remove_tab_state(&self, target_id: &str) -> bool {
        let mut notify = false;
        self.with_state(|state| {
            let before = state.tabs.len();
            state.tabs.retain(|tab| tab.target_id != target_id);
            if state.tabs.len() != before {
                notify = true;
                if state.active.as_deref() == Some(target_id) {
                    state.active = state.tabs.last().map(|tab| tab.target_id.clone());
                }
                if state.tabs.is_empty() {
                    state.frame = None;
                }
            }
        });
        if notify {
            self.notify();
        }
        notify
    }

    fn snapshot_state(&self) -> LiveSnapshot {
        self.with_state(|state| LiveSnapshot {
            tabs: state
                .tabs
                .iter()
                .map(|tab| TabInfo {
                    id: tab.target_id.clone(),
                    title: tab.title.clone(),
                    url: tab.url.clone(),
                    loading: tab.loading,
                    can_go_back: tab.can_go_back,
                    can_go_forward: tab.can_go_forward,
                    zoom: tab.zoom,
                    active: state.active.as_deref() == Some(tab.target_id.as_str()),
                })
                .collect(),
            active: state.active.clone(),
            downloads: state.downloads.clone(),
            dialog: state
                .tabs
                .iter()
                .filter_map(|tab| tab.pending_dialog.clone())
                .next(),
            error: state.error.clone(),
        })
    }
}

struct LiveSnapshot {
    tabs: Vec<TabInfo>,
    active: Option<String>,
    downloads: Vec<DownloadInfo>,
    dialog: Option<DialogInfo>,
    error: Option<String>,
}

impl BrowserService {
    pub fn start(root: PathBuf) -> Result<Self, String> {
        Self::start_with_executable(root, None)
    }

    pub fn start_with_executable(
        root: PathBuf,
        executable_override: Option<PathBuf>,
    ) -> Result<Self, String> {
        let profile_dir = root.join("profile");
        let downloads_dir = root.join("downloads");
        let shots_dir = root.join("screenshots");
        let annotations_dir = root.join("annotations");
        for dir in [&root, &downloads_dir, &shots_dir, &annotations_dir] {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
        }
        let history = HistoryStore::load(&root);
        let bookmarks = BookmarkStore::load(&root);
        let (input_tx, input_rx) = async_channel::unbounded::<UiInput>();
        let inner = Arc::new(Inner {
            root,
            profile_dir,
            downloads_dir,
            shots_dir,
            annotations_dir,
            history: Mutex::new(history),
            bookmarks: Mutex::new(bookmarks),
            live: Mutex::new(None),
            launch_lock: Mutex::new(()),
            launching: AtomicBool::new(false),
            // The sidebar browser's first visit calls set_viewer_visible;
            // starting with no viewers avoids encoding frames for a closed panel.
            viewers: std::sync::atomic::AtomicU8::new(0),
            launch_error: Mutex::new(None),
            notifier: Notifier::new(),
            executable_override,
            input_tx,
            shutdown: AtomicBool::new(false),
        });
        let service = Self {
            inner: inner.clone(),
        };
        let input_inner = Arc::downgrade(&inner);
        let _ = thread::Builder::new()
            .name("nc-browser-input".into())
            .spawn(move || {
                while let Ok(input) = input_rx.recv_blocking() {
                    let Some(inner) = input_inner.upgrade() else {
                        break;
                    };
                    if inner.shutdown.load(Ordering::Acquire) {
                        break;
                    }
                    let worker = Self { inner };
                    worker.handle_ui_input(input);
                }
            });
        Ok(service)
    }

    pub fn root(&self) -> &Path {
        &self.inner.root
    }

    pub fn downloads_dir(&self) -> &Path {
        &self.inner.downloads_dir
    }

    pub fn subscribe(&self) -> async_channel::Receiver<()> {
        self.inner.notifier.subscribe()
    }

    /// Legacy single-toggle used by tests and headless callers.
    pub fn set_visible(&self, visible: bool) {
        self.set_viewer_visible(BrowserViewer::Manual, visible);
    }

    /// Sets whether one viewer (sidebar browser, floating preview or manual)
    /// needs screencast frames. Screencast runs while any viewer is visible.
    pub fn set_viewer_visible(&self, viewer: BrowserViewer, visible: bool) {
        let bit = match viewer {
            BrowserViewer::Manual => VIEWER_MANUAL,
            BrowserViewer::Sidebar => VIEWER_SIDEBAR,
            BrowserViewer::Pip => VIEWER_PIP,
        };
        let previous = self.inner.viewer_mask();
        let next = if visible {
            previous | bit
        } else {
            previous & !bit
        };
        if previous == next {
            return;
        }
        self.inner.viewers.store(next, Ordering::Release);
        let was_visible = previous != 0;
        let now_visible = next != 0;
        if was_visible == now_visible {
            return;
        }
        let live = self.inner.live.lock().ok().and_then(|live| live.clone());
        if let Some(live) = live {
            let active = live.with_state(|state| {
                state
                    .active
                    .clone()
                    .or_else(|| state.tabs.first().map(|tab| tab.target_id.clone()))
            });
            if let Some(active) = active {
                let _ = live.set_active(&active, now_visible);
            } else {
                live.notify();
            }
        }
    }

    pub fn record_error(&self, error: Option<String>) {
        if let Ok(mut slot) = self.inner.launch_error.lock() {
            *slot = error;
        }
        self.inner.notifier.notify();
    }

    pub(super) fn ensure_live(&self) -> Result<Arc<Live>, String> {
        if let Some(live) = self.live() {
            return Ok(live);
        }
        let _guard = self
            .inner
            .launch_lock
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(live) = self.live() {
            return Ok(live);
        }
        self.inner.launching.store(true, Ordering::Release);
        self.inner.notifier.notify();
        let result = Live::launch(&self.inner);
        self.inner.launching.store(false, Ordering::Release);
        match result {
            Ok(live) => {
                if let Ok(mut slot) = self.inner.live.lock() {
                    *slot = Some(live.clone());
                }
                if let Ok(mut error) = self.inner.launch_error.lock() {
                    *error = None;
                }
                self.inner.notifier.notify();
                Ok(live)
            }
            Err(error) => {
                if let Ok(mut slot) = self.inner.launch_error.lock() {
                    *slot = Some(error.clone());
                }
                self.inner.notifier.notify();
                Err(error)
            }
        }
    }

    /// Launches the engine if needed and returns the live browser handle.
    pub fn open(&self) -> Result<(), String> {
        self.ensure_live().map(|_| ())
    }

    pub fn shutdown(&self) {
        self.inner.shutdown.store(true, Ordering::Release);
        let live = self.inner.live.lock().ok().and_then(|mut live| live.take());
        if let Some(live) = live {
            live.stop();
        }
        self.inner.notifier.notify();
    }

    pub fn ui_snapshot(&self) -> UiSnapshot {
        let launching = self.inner.launching.load(Ordering::Acquire);
        let launch_error = self.inner.launch_error.lock().ok().and_then(|e| e.clone());
        let live = self.inner.live.lock().ok().and_then(|live| live.clone());
        let Some(live) = live.filter(|live| live.cdp.is_alive()) else {
            return UiSnapshot {
                running: false,
                launching,
                error: launch_error,
                downloads_dir: self.inner.downloads_dir.to_string_lossy().into_owned(),
                ..UiSnapshot::default()
            };
        };
        let snapshot = live.snapshot_state();
        UiSnapshot {
            running: true,
            launching,
            browser_name: Some(live.browser_name.clone()),
            browser_version: live.browser_version.clone(),
            error: snapshot.error.or(launch_error),
            tabs: snapshot.tabs,
            active: snapshot.active,
            downloads: snapshot.downloads,
            dialog: snapshot.dialog,
            downloads_dir: self.inner.downloads_dir.to_string_lossy().into_owned(),
        }
    }

    /// Latest encoded frame, shared cheaply between the sidebar surface and
    /// the floating preview. Consumers compare `sequence` to avoid reuploads.
    pub fn latest_frame(&self) -> Option<Arc<FramePixels>> {
        let live = self.inner.live.lock().ok().and_then(|live| live.clone())?;
        live.with_state(|state| state.frame.clone())
    }

    /// Compatibility helper: a snapshot copy of the latest frame.
    pub fn take_frame(&self) -> Option<FramePixels> {
        self.latest_frame().map(|frame| (*frame).clone())
    }

    pub fn dismiss_error(&self) {
        self.record_error(None);
        if let Some(live) = self.live() {
            live.set_error(None);
        }
    }

    fn live(&self) -> Option<Arc<Live>> {
        self.inner
            .live
            .lock()
            .ok()
            .and_then(|live| live.clone())
            .filter(|live| live.cdp.is_alive())
    }

    fn enqueue(&self, input: UiInput) {
        let _ = self.inner.input_tx.try_send(input);
    }

    pub fn new_tab_ui(&self) -> Result<(), String> {
        let live = self.ensure_live()?;
        let _ = live.create_tab(Some("about:blank"))?;
        Ok(())
    }

    pub fn open_address(&self, input: &str) -> Result<(), String> {
        let url = normalize_address(input)?;
        let live = self.ensure_live()?;
        let tab = live.active_tab()?;
        live.navigate_nowait(&tab, &url)
    }

    pub fn open_url_in_new_tab(&self, input: &str) -> Result<(), String> {
        let url = normalize_address(input)?;
        let live = self.ensure_live()?;
        let _ = live.create_tab(Some("about:blank"))?;
        let tab = live.active_tab()?;
        live.navigate_nowait(&tab, &url)
    }

    pub fn activate_tab(&self, tab_id: &str) -> Result<(), String> {
        let live = self.ensure_live()?;
        live.set_active(tab_id, live.is_visible())
    }

    pub fn close_tab(&self, tab_id: &str) -> Result<(), String> {
        let live = self.ensure_live()?;
        live.close_tab(tab_id)
    }

    pub fn back(&self) -> Result<(), String> {
        let live = self.ensure_live()?;
        let tab = live.active_tab()?;
        live.go_back(&tab, false)
    }

    pub fn forward(&self) -> Result<(), String> {
        let live = self.ensure_live()?;
        let tab = live.active_tab()?;
        live.go_forward(&tab, false)
    }

    pub fn reload(&self) -> Result<(), String> {
        let live = self.ensure_live()?;
        let tab = live.active_tab()?;
        live.reload_nowait(&tab)
    }

    pub fn stop(&self) -> Result<(), String> {
        let live = self.ensure_live()?;
        let tab = live.active_tab()?;
        live.cdp_call(&tab, "Page.stopLoading", json!({}))?;
        live.with_state(|state| {
            for record in &mut state.tabs {
                if record.target_id == tab {
                    record.loading = false;
                }
            }
        });
        live.notify();
        Ok(())
    }

    pub fn set_zoom(&self, zoom: f64) -> Result<(), String> {
        let live = self.ensure_live()?;
        let target = live.active_tab()?;
        let zoom = ((zoom.clamp(MIN_ZOOM, MAX_ZOOM)) * 10.0).round() / 10.0;
        let id = target.clone();
        live.with_state(|state| {
            if let Some(record) = state.tabs.iter_mut().find(|tab| tab.target_id == id) {
                record.zoom = zoom;
            }
        });
        live.apply_metrics(&target)?;
        if live.is_visible()
            && live.with_state(|state| state.active.as_deref() == Some(target.as_str()))
        {
            live.start_screencast(&target)?;
        }
        live.notify();
        Ok(())
    }

    pub fn active_zoom(&self) -> f64 {
        self.live()
            .and_then(|live| {
                let tab = live.active_tab().ok()?;
                live.with_state(|state| {
                    state
                        .tabs
                        .iter()
                        .find(|record| record.target_id == tab)
                        .map(|record| record.zoom)
                })
            })
            .unwrap_or(1.0)
    }

    /// Called by the browser surface after layout or a resize debounce.
    pub fn set_viewport(&self, tab_id: &str, width: f64, height: f64) -> Result<(), String> {
        let Some(live) = self.live() else {
            return Ok(());
        };
        if width < 40.0 || height < 40.0 {
            return Ok(());
        }
        let changed = live.with_state(|state| {
            let Some(tab) = state.tabs.iter_mut().find(|tab| tab.target_id == tab_id) else {
                return false;
            };
            if (tab.surface_width - width).abs() < 1.0 && (tab.surface_height - height).abs() < 1.0
            {
                return false;
            }
            tab.surface_width = width;
            tab.surface_height = height;
            true
        });
        if changed {
            live.apply_metrics(tab_id)?;
            if live.is_visible() && live.with_state(|state| state.active.as_deref() == Some(tab_id))
            {
                live.start_screencast(tab_id)?;
            }
            live.notify();
        }
        Ok(())
    }

    pub fn set_page_visible(&self, tab_id: &str, visible: bool) {
        let Some(live) = self.live() else {
            return;
        };
        if !live.is_visible() {
            return;
        }
        let was_visible = live.with_state(|state| {
            state
                .tabs
                .iter()
                .find(|tab| tab.target_id == tab_id)
                .map(|tab| tab.visible)
                .unwrap_or(false)
        });
        if was_visible == visible {
            return;
        }
        if visible {
            let _ = live.apply_metrics(tab_id);
            let _ = live.start_screencast(tab_id);
        } else if let Ok(session) = live.session_for(tab_id) {
            let _ = live.cdp.call_timeout(
                "Page.stopScreencast",
                json!({}),
                Some(&session),
                Duration::from_secs(3),
            );
        }
        live.with_state(|state| {
            if let Some(tab) = state.tabs.iter_mut().find(|tab| tab.target_id == tab_id) {
                tab.visible = visible;
            }
        });
    }

    pub fn mouse_down(
        &self,
        tab_id: String,
        x: f64,
        y: f64,
        button: &str,
        click_count: u32,
        modifiers: u8,
    ) {
        self.enqueue(UiInput::MouseDown {
            tab_id,
            x,
            y,
            button: button.to_owned(),
            click_count,
            modifiers,
        });
    }

    pub fn mouse_up(
        &self,
        tab_id: String,
        x: f64,
        y: f64,
        button: &str,
        click_count: u32,
        modifiers: u8,
    ) {
        self.enqueue(UiInput::MouseUp {
            tab_id,
            x,
            y,
            button: button.to_owned(),
            click_count,
            modifiers,
        });
    }

    pub fn mouse_move(&self, tab_id: String, x: f64, y: f64, buttons: u8) {
        self.enqueue(UiInput::MouseMove {
            tab_id,
            x,
            y,
            buttons,
        });
    }

    pub fn wheel(&self, tab_id: String, x: f64, y: f64, delta_x: f64, delta_y: f64) {
        self.enqueue(UiInput::Wheel {
            tab_id,
            x,
            y,
            delta_x,
            delta_y,
        });
    }

    pub fn key(&self, tab_id: String, key: impl Into<String>, modifiers: Vec<String>) {
        self.enqueue(UiInput::Key {
            tab_id,
            key: key.into(),
            modifiers,
        });
    }

    pub fn text(&self, tab_id: String, text: impl Into<String>) {
        self.enqueue(UiInput::Text {
            tab_id,
            text: text.into(),
        });
    }

    /// Synchronous click used by the annotation/upload flow to know whether the
    /// click hit a file input. Ordinary surface clicks use `mouse_down`/`mouse_up`.
    pub fn click_surface_now(
        &self,
        tab_id: &str,
        x: f64,
        y: f64,
        button: &str,
        click_count: u32,
    ) -> Result<ClickOutcome, String> {
        let live = self.live().ok_or("The browser is not running.")?;
        live.click_surface(tab_id, x, y, button, click_count)
    }

    pub fn upload_files_at_surface(
        &self,
        tab_id: &str,
        x: f64,
        y: f64,
        paths: &[PathBuf],
    ) -> Result<String, String> {
        let live = self.ensure_live()?;
        live.upload_files_at_surface(tab_id, x, y, paths)
    }

    pub fn find_in_page(
        &self,
        query: &str,
        forward: bool,
        match_case: bool,
    ) -> Result<bool, String> {
        let live = self.ensure_live()?;
        let tab = live.active_tab()?;
        if live.pending_dialog(&tab).is_some() {
            return Err("A JavaScript dialog is blocking the page.".into());
        }
        let expression = snapshot::find_expression(query, forward, match_case);
        let value = live.eval(&tab, &expression, true, false)?;
        Ok(value.as_bool().unwrap_or(false))
    }

    pub fn element_at_surface(&self, tab_id: &str, x: f64, y: f64) -> Result<Value, String> {
        let live = self.live().ok_or("The browser is not running.")?;
        live.element_at_surface(tab_id, x, y)
    }

    pub fn file_input_at_surface(&self, tab_id: &str, x: f64, y: f64) -> Result<bool, String> {
        let Some(live) = self.live() else {
            return Ok(false);
        };
        live.file_input_at_surface(tab_id, x, y)
    }

    pub fn respond_dialog(&self, action: &str, prompt: Option<&str>) -> Result<(), String> {
        let live = self.ensure_live()?;
        let tab = live.active_tab()?;
        if live.pending_dialog(&tab).is_none() {
            return Err("No JavaScript dialog is pending.".into());
        }
        let accept = match action {
            "accept" => true,
            "dismiss" => false,
            _ => return Err("action must be accept or dismiss".into()),
        };
        live.respond_dialog_raw(&tab, accept, prompt)
    }

    pub fn annotate_region(
        &self,
        tab_id: &str,
        rect: (f64, f64, f64, f64),
        note: &str,
    ) -> Result<AnnotationResult, String> {
        let live = self.ensure_live()?;
        let (x, y, width, height) = rect;
        let rect = json!({"x": x, "y": y, "width": width, "height": height});
        live.annotate(tab_id, None, Some(&rect), note, &self.inner.annotations_dir)
    }

    pub fn inspect_at_surface(&self, tab_id: &str, x: f64, y: f64) -> Result<Value, String> {
        self.element_at_surface(tab_id, x, y)
    }

    pub fn history(&self, query: Option<&str>, limit: usize) -> Vec<HistoryEntry> {
        self.inner
            .history
            .lock()
            .map(|store| store.search(query.unwrap_or(""), limit))
            .unwrap_or_default()
    }

    pub fn clear_history(&self) {
        if let Ok(mut store) = self.inner.history.lock() {
            store.clear();
        }
        self.inner.notifier.notify();
    }

    pub fn bookmarks(&self) -> Vec<Bookmark> {
        self.inner
            .bookmarks
            .lock()
            .map(|store| store.list())
            .unwrap_or_default()
    }

    pub fn is_bookmarked(&self, url: &str) -> bool {
        self.inner
            .bookmarks
            .lock()
            .map(|store| store.contains(url))
            .unwrap_or(false)
    }

    pub fn toggle_bookmark(&self, url: &str, title: &str) -> Result<bool, String> {
        let mut store = self
            .inner
            .bookmarks
            .lock()
            .map_err(|_| "Bookmark store unavailable".to_owned())?;
        if store.contains(url) {
            store.remove(url);
            drop(store);
            self.inner.notifier.notify();
            Ok(false)
        } else {
            store.add(url, title)?;
            drop(store);
            self.inner.notifier.notify();
            Ok(true)
        }
    }

    pub fn remove_bookmark(&self, url: &str) -> bool {
        let removed = self
            .inner
            .bookmarks
            .lock()
            .map(|mut store| store.remove(url))
            .unwrap_or(false);
        if removed {
            self.inner.notifier.notify();
        }
        removed
    }

    pub fn cancel_download(&self, id: &str) -> Result<(), String> {
        let live = self.live().ok_or("The browser is not running.")?;
        live.cdp
            .call("Browser.cancelDownload", json!({"guid": id}), None)?;
        Ok(())
    }

    pub fn open_download(&self, id: &str, reveal: bool) -> Result<(), String> {
        let path = {
            let live = self.live().ok_or("The browser is not running.")?;
            let path = live.with_state(|state| {
                state
                    .downloads
                    .iter()
                    .find(|download| download.id == id)
                    .and_then(|download| download.path.clone())
            });
            path.ok_or("That download has not finished yet.")?
        };
        launch::open_with_os(Path::new(&path), reveal)
    }

    pub fn open_downloads_folder(&self) -> Result<(), String> {
        let dir = &self.inner.downloads_dir;
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        launch::open_with_os(dir, false)
    }

    fn handle_ui_input(&self, input: UiInput) {
        let Some(live) = self.live() else {
            return;
        };
        let result = match input {
            UiInput::MouseDown {
                tab_id,
                x,
                y,
                button,
                click_count,
                modifiers,
            } => live.surface_mouse(
                &tab_id,
                "mousePressed",
                x,
                y,
                &button,
                click_count,
                modifiers,
            ),
            UiInput::MouseUp {
                tab_id,
                x,
                y,
                button,
                click_count,
                modifiers,
            } => live.surface_mouse(
                &tab_id,
                "mouseReleased",
                x,
                y,
                &button,
                click_count,
                modifiers,
            ),
            UiInput::MouseMove {
                tab_id,
                x,
                y,
                buttons,
            } => live.surface_mouse_move(&tab_id, x, y, buttons),
            UiInput::Wheel {
                tab_id,
                x,
                y,
                delta_x,
                delta_y,
            } => live.surface_wheel(&tab_id, x, y, delta_x, delta_y),
            UiInput::Key {
                tab_id,
                key,
                modifiers,
            } => live.press_key_in_tab(&tab_id, &key, &modifiers).map(|_| ()),
            UiInput::Text { tab_id, text } => live.insert_text_in_tab(&tab_id, &text),
        };
        if let Err(error) = result {
            if !error.contains("dialog") {
                live.set_error(Some(error));
            }
        }
    }
}

/// Writes a text file atomically beside the browser data.
pub(super) fn write_text_atomic(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let temp = path.with_extension("tmp");
    let mut file = std::fs::File::create(&temp).map_err(|e| e.to_string())?;
    file.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    drop(file);
    std::fs::rename(&temp, path).map_err(|e| e.to_string())
}

fn web_target(url: &str) -> bool {
    !is_internal_url(url)
}

pub(super) fn is_internal_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("chrome-extension://")
        || lower.starts_with("chrome://")
        || lower.starts_with("devtools://")
        || lower.starts_with("edge://")
        || lower.starts_with("extension://")
}

pub(super) fn sanitize_filename(name: &str) -> String {
    let base = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(name)
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
        .collect::<String>();
    let trimmed = base.trim().trim_end_matches(['.', ' ']).trim();
    let mut clean = if trimmed.is_empty() {
        "download".to_owned()
    } else {
        trimmed.to_owned()
    };
    if clean.chars().count() > 160 {
        let ext = Path::new(&clean)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{}", truncate_chars(e, 12)))
            .unwrap_or_default();
        let stem_len = 160usize.saturating_sub(ext.chars().count());
        let stem: String = clean.chars().take(stem_len).collect();
        clean = format!("{stem}{ext}");
    }
    let upper = clean.to_ascii_uppercase();
    let stem = upper.split('.').next().unwrap_or("");
    if matches!(
        stem,
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "LPT1"
            | "LPT2"
            | "LPT3"
    ) {
        clean.insert(0, '_');
    }
    clean
}

pub(super) fn unique_download_path(dir: &Path, filename: &str) -> PathBuf {
    let candidate = dir.join(filename);
    if !candidate.exists() {
        return candidate;
    }
    let path = Path::new(filename);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("download");
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    for index in 1..10_000 {
        let candidate = dir.join(format!("{stem} ({index}){ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    dir.join(format!("{}-{}{}", stem, now_ms(), ext))
}

pub(super) fn json_string_arg(args: &Value, key: &str) -> Result<String, String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| format!("{key} is required"))
}

pub(super) fn optional_string_arg(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

pub(super) fn json_bool_arg(args: &Value, key: &str, default: bool) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(default)
}

pub(super) fn json_u64_arg(args: &Value, key: &str, default: u64, min: u64, max: u64) -> u64 {
    args.get(key)
        .and_then(Value::as_u64)
        .unwrap_or(default)
        .clamp(min, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filenames_are_sanitized_and_collisions_get_suffixes() {
        assert_eq!(sanitize_filename("../../evil.exe"), "evil.exe");
        assert_eq!(sanitize_filename("report:final?.pdf"), "reportfinal.pdf");
        assert_eq!(sanitize_filename("CON.txt"), "_CON.txt");
        assert_eq!(sanitize_filename("  "), "download");
        let dir = std::env::temp_dir().join(format!(
            "nc-download-names-{}-{}",
            std::process::id(),
            now_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.pdf"), b"x").unwrap();
        assert_eq!(unique_download_path(&dir, "a.pdf"), dir.join("a (1).pdf"));
        assert_eq!(unique_download_path(&dir, "b.pdf"), dir.join("b.pdf"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn argument_helpers_enforce_required_and_clamped_values() {
        let args = json!({"url": " https://example.com ", "full": true, "maxElements": 9999});
        assert_eq!(
            json_string_arg(&args, "url").unwrap(),
            "https://example.com"
        );
        assert!(json_string_arg(&args, "missing").is_err());
        assert!(json_bool_arg(&args, "full", false));
        assert!(!json_bool_arg(&args, "other", false));
        assert_eq!(json_u64_arg(&args, "maxElements", 80, 10, 200), 200);
        assert_eq!(json_u64_arg(&args, "absent", 80, 10, 200), 80);
    }
}
