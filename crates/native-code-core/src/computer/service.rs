//! Persistent Computer Use service: owns the private Cua Driver MCP runtime,
//! curates tool calls, stores bounded screenshots and streams a lightweight
//! live preview only while a PiP viewer is visible and a turn is active.
use super::driver::{
    self, DaemonInfo, DoctorReport, EngineInfo, DOCS_URL, INSTALL_COMMAND, MIN_VERSION,
    PINNED_VERSION,
};
use super::mcp::{ImageBlock, McpClient, McpError, ToolResult};
use super::tools::{self, CompactContext, MediaInfo};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    io::Cursor,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Condvar, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

type SnapshotKey = (i64, i64, i64);
type SnapshotDims = (u32, u32);

const MAX_SCREENSHOTS: usize = 80;
const MAX_MCP_IMAGE_BASE64: usize = 4_500_000;
const ACTIVE_WINDOW_MS: u64 = 8_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ComputerConfig {
    pub enabled: bool,
    pub permission_mode: String,
    pub background_only: bool,
    pub preview: bool,
}

impl Default for ComputerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            permission_mode: "standard".into(),
            background_only: true,
            preview: true,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeInfo {
    pub state: String,
    pub pid: Option<u32>,
    pub permission_mode: String,
    pub background_only: bool,
    pub last_error: Option<String>,
    pub started_at_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerStatus {
    pub platform_supported: bool,
    pub enabled: bool,
    pub permission_mode: String,
    pub background_only: bool,
    pub preview_enabled: bool,
    pub engine: EngineInfo,
    pub runtime: RuntimeInfo,
    pub doctor: Option<DoctorReport>,
    pub daemon: Option<DaemonInfo>,
    pub bounded_apps: Vec<String>,
    pub pinned_version: String,
    pub min_version: String,
    pub install_command: String,
    pub docs_url: String,
    pub foreground_allowed: bool,
    pub active_sessions: usize,
    pub latest_activity: Option<String>,
    /// Only macOS asks people for these.
    #[serde(default)]
    pub privacy: Option<PrivacyPermissions>,
}

/// What macOS lets the driver do, as granted in Privacy & Security.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrivacyPermissions {
    pub accessibility: bool,
    pub screen_recording: bool,
}

impl PrivacyPermissions {
    pub fn granted(self) -> bool {
        self.accessibility && self.screen_recording
    }
}

/// How to start a driver process, with the service behind it on macOS.
struct Launch {
    program: PathBuf,
    args: Vec<String>,
    environment: Vec<(String, String)>,
    daemon: Option<driver::Daemon>,
}

#[derive(Clone, Debug, Default)]
pub struct ToolOutput {
    pub text: String,
    pub images: Vec<ImageBlock>,
}

/// A decoded RGBA frame ready for GPUI, plus metadata for the PiP header.
pub struct PreviewFrame {
    pub sequence: u64,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub title: String,
    pub app: String,
    pub action: String,
    pub updated_at_ms: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewSnapshot {
    pub sequence: u64,
    pub title: String,
    pub app: String,
    pub action: String,
    /// "live" | "paused" | "waiting" | "idle" | "hidden" | "error"
    pub state: String,
    pub updated_at_ms: u64,
    pub active: bool,
    pub runtime_running: bool,
    /// Whether the current turn has a window/desktop target to capture.
    #[serde(default)]
    pub has_target: bool,
    pub error: Option<String>,
    /// Increments when a new active Computer Use turn starts.
    pub turn_seq: u64,
    /// Increments on each model-visible computer tool call.
    pub activity_seq: u64,
}

#[derive(Clone, Debug, PartialEq)]
enum StreamTarget {
    Window {
        pid: i64,
        window_id: i64,
        title: String,
        app: String,
    },
    Desktop {
        title: String,
        app: String,
    },
}

impl StreamTarget {
    fn title(&self) -> &str {
        match self {
            Self::Window { title, .. } => title,
            Self::Desktop { title, .. } => title,
        }
    }

    fn app(&self) -> &str {
        match self {
            Self::Window { app, .. } | Self::Desktop { app, .. } => app,
        }
    }
}

#[derive(Default)]
struct PreviewState {
    meta: PreviewSnapshot,
    latest_frame: Option<Arc<PreviewFrame>>,
}

struct StreamState {
    generation: u64,
    preview_visible: bool,
    preview_enabled: bool,
    sessions: HashSet<i64>,
    target: Option<StreamTarget>,
    session_label: Option<String>,
    last_activity_ms: u64,
    capture_ms: u64,
    frame_seq: u64,
    turn_seq: u64,
    activity_seq: u64,
    action: String,
    preview: PreviewState,
    last_error: Option<String>,
}

impl Default for StreamState {
    fn default() -> Self {
        Self {
            generation: 0,
            preview_visible: false,
            preview_enabled: true,
            sessions: HashSet::new(),
            target: None,
            session_label: None,
            last_activity_ms: 0,
            capture_ms: 0,
            frame_seq: 0,
            turn_seq: 0,
            activity_seq: 0,
            action: String::new(),
            preview: PreviewState::default(),
            last_error: None,
        }
    }
}

struct StreamShared {
    state: Mutex<StreamState>,
    ready: Condvar,
}

impl StreamShared {
    fn new() -> Self {
        Self {
            state: Mutex::new(StreamState::default()),
            ready: Condvar::new(),
        }
    }

    fn notify(&self) {
        self.ready.notify_all();
    }
}

struct DriverRuntime {
    client: Arc<McpClient>,
    _daemon: Option<driver::Daemon>,
}

/// A Cua Driver that runs somewhere else, reached through a program that speaks
/// its MCP protocol on stdio (`docker exec -i ...` for Bot desktops). There is no
/// local engine to probe, and its preview is always the whole desktop: the user
/// cannot see that screen otherwise.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteDriver {
    pub program: PathBuf,
    pub args: Vec<String>,
    /// Shown as the preview title, for example "Ada's desktop".
    pub title: String,
}

pub type PreviewChannel = (async_channel::Sender<()>, async_channel::Receiver<()>);

const REMOTE_APP: &str = "Linux desktop";

pub struct ComputerService {
    root: PathBuf,
    driver_override: Option<PathBuf>,
    remote: Option<RemoteDriver>,
    config: Mutex<ComputerConfig>,
    engine: Arc<Mutex<EngineInfo>>,
    doctor: Mutex<Option<DoctorReport>>,
    daemon: Mutex<Option<DaemonInfo>>,
    privacy: Mutex<Option<PrivacyPermissions>>,
    runtime: Mutex<Option<Arc<DriverRuntime>>>,
    runtime_info: Mutex<RuntimeInfo>,
    runtime_lock: Mutex<()>,
    shared: Arc<StreamShared>,
    preview_tx: async_channel::Sender<()>,
    preview_rx: async_channel::Receiver<()>,
    screenshot_seq: AtomicU64,
    shutting_down: AtomicBool,
    /// Screenshot size (W×H) of the last snapshot or screenshot for each
    /// (session, pid, window), so local zoom can map its coordinates onto the
    /// native-resolution capture.
    snapshot_space: Mutex<std::collections::HashMap<SnapshotKey, SnapshotDims>>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl ComputerService {
    pub fn start(root: PathBuf) -> Result<Self, String> {
        Self::start_with_driver(root, None)
    }

    pub fn start_with_driver(
        root: PathBuf,
        driver_override: Option<PathBuf>,
    ) -> Result<Self, String> {
        Self::build(root, driver_override, None, async_channel::bounded(1))
    }

    /// A service whose driver runs on another desktop. It stays disabled outside
    /// turns, so the remote driver ends with the last session that used it.
    /// `previews` is shared by every desktop, so one listener follows them all.
    pub fn start_remote(
        root: PathBuf,
        remote: RemoteDriver,
        previews: PreviewChannel,
    ) -> Result<Self, String> {
        Self::build(root, None, Some(remote), previews)
    }

    fn build(
        root: PathBuf,
        driver_override: Option<PathBuf>,
        remote: Option<RemoteDriver>,
        (preview_tx, preview_rx): PreviewChannel,
    ) -> Result<Self, String> {
        std::fs::create_dir_all(root.join("screenshots"))
            .map_err(|e| format!("Cannot create Computer Use data directory: {e}"))?;
        let (quick, spawn_probe) = if remote.is_some() {
            (EngineInfo::default(), false)
        } else if let Some(driver) = &driver_override {
            (probe_engine_override(&root, driver), false)
        } else {
            let quick = driver::probe_engine_quick(&root);
            (quick, true)
        };
        let engine = Arc::new(Mutex::new(quick));
        if spawn_probe && engine.lock().is_ok_and(|engine| engine.found) {
            // Running `cua-driver --version` costs tens of milliseconds; the
            // full probe runs off the UI thread and updates the cached engine.
            let probe_root = root.clone();
            let slot = engine.clone();
            let _ = thread::Builder::new()
                .name("nc-computer-probe".into())
                .spawn(move || {
                    let probed = driver::probe_engine(&probe_root);
                    if let Ok(mut engine) = slot.lock() {
                        *engine = probed;
                    }
                });
        }
        let config = ComputerConfig::default();
        let runtime_info = RuntimeInfo {
            state: if config.enabled {
                "stopped".into()
            } else {
                "disabled".into()
            },
            permission_mode: config.permission_mode.clone(),
            background_only: config.background_only,
            ..Default::default()
        };
        Ok(Self {
            root,
            driver_override,
            remote,
            config: Mutex::new(config),
            engine,
            doctor: Mutex::new(None),
            daemon: Mutex::new(None),
            privacy: Mutex::new(None),
            runtime: Mutex::new(None),
            runtime_info: Mutex::new(runtime_info),
            runtime_lock: Mutex::new(()),
            shared: Arc::new(StreamShared::new()),
            preview_tx,
            preview_rx,
            screenshot_seq: AtomicU64::new(0),
            shutting_down: AtomicBool::new(false),
            snapshot_space: Mutex::new(std::collections::HashMap::new()),
        })
    }

    /// Wakes listeners (the shell's PiP controller) when preview activity or
    /// frame metadata changes. Coalesced to at most one pending event.
    pub fn subscribe_preview(&self) -> async_channel::Receiver<()> {
        self.preview_rx.clone()
    }

    fn ping_preview(&self) {
        let _ = self.preview_tx.try_send(());
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn config(&self) -> ComputerConfig {
        self.config
            .lock()
            .map(|config| config.clone())
            .unwrap_or_default()
    }

    pub fn configure(&self, config: ComputerConfig) {
        let previous = {
            let mut current = self.config.lock().unwrap_or_else(|e| e.into_inner());
            let previous = current.clone();
            let mut next = config.clone();
            if !matches!(next.permission_mode.as_str(), "standard" | "bounded") {
                next.permission_mode = "standard".into();
            }
            *current = next;
            previous
        };
        {
            let mut shared = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            shared.preview_enabled = config.preview;
            if !config.preview {
                shared.preview.latest_frame = None;
                shared.preview.meta.state = "hidden".into();
            }
        }
        self.shared.notify();
        self.ping_preview();
        let mode_changed = previous.permission_mode != config.permission_mode
            || previous.background_only != config.background_only;
        if mode_changed {
            self.stop_runtime(Some("Restarting with new permission settings".into()));
        }
        let active = self
            .shared
            .state
            .lock()
            .map(|state| state.sessions.len())
            .unwrap_or(0);
        if !config.enabled && active == 0 {
            self.stop_runtime(None);
        }
        self.update_runtime_info(|info| {
            info.permission_mode = config.permission_mode.clone();
            info.background_only = config.background_only;
            if config.enabled && (info.state.is_empty() || info.state == "disabled") {
                info.state = "stopped".into();
            } else if !config.enabled && active == 0 {
                info.state = "disabled".into();
            } else if info.state.is_empty() {
                info.state = "stopped".into();
            }
        });
    }

    fn update_runtime_info(&self, change: impl FnOnce(&mut RuntimeInfo)) {
        let mut info = self.runtime_info.lock().unwrap_or_else(|e| e.into_inner());
        change(&mut info);
    }

    fn current_engine(&self) -> EngineInfo {
        self.engine
            .lock()
            .map(|engine| engine.clone())
            .unwrap_or_default()
    }

    /// Returns cached status without spawning processes. UI pages call
    /// [`Self::refresh_status`] on a background thread for fresh diagnostics.
    pub fn status(&self) -> ComputerStatus {
        let config = self.config();
        let engine = self.current_engine();
        let runtime = self
            .runtime_info
            .lock()
            .map(|info| info.clone())
            .unwrap_or_default();
        let shared = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        let latest_activity = if shared.action.is_empty() {
            None
        } else {
            Some(format!(
                "{} · {}",
                shared.action,
                shared
                    .target
                    .as_ref()
                    .map(|target| target.title().to_owned())
                    .unwrap_or_default()
            ))
        };
        ComputerStatus {
            platform_supported: driver::platform_supported(),
            enabled: config.enabled,
            permission_mode: config.permission_mode.clone(),
            background_only: config.background_only,
            preview_enabled: config.preview,
            engine,
            runtime,
            doctor: self.doctor.lock().ok().and_then(|doctor| doctor.clone()),
            daemon: self.daemon.lock().ok().and_then(|daemon| daemon.clone()),
            bounded_apps: driver::bounded_apps()
                .iter()
                .map(|app| app.label.clone())
                .collect(),
            pinned_version: PINNED_VERSION.into(),
            min_version: MIN_VERSION.into(),
            install_command: INSTALL_COMMAND.into(),
            docs_url: DOCS_URL.into(),
            foreground_allowed: !config.background_only,
            active_sessions: shared.sessions.len(),
            latest_activity,
            privacy: self.privacy.lock().ok().and_then(|privacy| *privacy),
        }
    }

    /// Re-probes the engine version, doctor and machine daemon. Blocking; call
    /// from a background executor.
    pub fn refresh_status(&self) -> ComputerStatus {
        if self.remote.is_some() {
            return self.status();
        }
        let engine = if let Some(driver) = &self.driver_override {
            probe_engine_override(&self.root, driver)
        } else {
            driver::probe_engine(&self.root)
        };
        let (doctor, daemon) = if engine.found && engine.supported {
            (
                Some(run_doctor_with_override(
                    &self.root,
                    self.driver_override.as_deref(),
                )),
                run_daemon_with_override(&self.root, self.driver_override.as_deref()),
            )
        } else {
            (None, None)
        };
        if let Ok(mut slot) = self.engine.lock() {
            *slot = engine;
        }
        if let Ok(mut slot) = self.doctor.lock() {
            *slot = doctor;
        }
        if let Ok(mut slot) = self.daemon.lock() {
            *slot = daemon;
        }
        if cfg!(target_os = "macos") {
            let privacy = self.read_privacy();
            if let Ok(mut slot) = self.privacy.lock() {
                *slot = privacy;
            }
        }
        self.status()
    }

    /// macOS answers a process from memory once it has asked, so a refusal is
    /// only current when it comes from a driver that has just started.
    fn read_privacy(&self) -> Option<PrivacyPermissions> {
        let running = self
            .runtime
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some();
        let read = || -> Option<PrivacyPermissions> {
            let runtime = self.ensure_runtime().ok()?;
            let result = runtime
                .client
                .call_tool(
                    "check_permissions",
                    json!({"prompt": false}),
                    Duration::from_secs(20),
                )
                .ok()?;
            serde_json::from_value(result.structured?).ok()
        };
        let found = read();
        let busy = self.status().active_sessions > 0;
        if running && !busy && found.is_some_and(|found| !found.granted()) {
            self.stop_runtime(None);
            return read();
        }
        if !running {
            self.stop_runtime(None);
        }
        found
    }

    /// Lets the driver's own app ask the person at this Mac for what is
    /// missing. Returns once its window is up; the answer comes later.
    pub fn request_privacy(&self) -> Result<(), String> {
        if !cfg!(target_os = "macos") {
            return Err("Only macOS asks for these permissions.".into());
        }
        self.stop_runtime(None);
        self.launch_runtime(true).map(|_| ())
    }

    /// Downloads and installs the pinned Cua Driver into Native Code's managed
    /// directory. Stops the private runtime first so files are not locked.
    pub fn install_managed(&self) -> Result<ComputerStatus, String> {
        self.stop_runtime(None);
        let path = driver::install_pinned(&self.root)?;
        let _ = path;
        Ok(self.refresh_status())
    }

    /// Starts (or reuses) the private Cua Driver MCP runtime.
    pub fn start_runtime(&self) -> Result<RuntimeInfo, String> {
        self.launch_runtime(false)
    }

    fn launch_runtime(&self, ask: bool) -> Result<RuntimeInfo, String> {
        let _start_guard = self.runtime_lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(runtime) = self
            .runtime
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            if runtime.client.is_alive() {
                return Ok(self.runtime_info());
            }
        }
        let config = self.config();
        let launch = match &self.remote {
            Some(remote) => Ok(Launch {
                program: remote.program.clone(),
                args: remote.args.clone(),
                environment: Vec::new(),
                daemon: None,
            }),
            None => self.host_launch(&config, ask),
        };
        let launch = match launch {
            Ok(launch) => launch,
            Err(error) => {
                self.record_runtime_error(error.clone());
                return Err(error);
            }
        };
        self.update_runtime_info(|info| {
            info.state = "starting".into();
            info.permission_mode = config.permission_mode.clone();
            info.background_only = config.background_only;
            info.last_error = None;
        });
        let client = match McpClient::spawn(&launch.program, &launch.args, &launch.environment) {
            Ok(client) => match client.initialize() {
                Ok(_) => Arc::new(client),
                Err(error) => {
                    let detail = error.to_string();
                    client.shutdown();
                    let message = format!("Cua Driver failed to initialize: {detail}");
                    self.record_runtime_error(message.clone());
                    return Err(message);
                }
            },
            Err(error) => {
                self.record_runtime_error(error.clone());
                return Err(error);
            }
        };
        let runtime = Arc::new(DriverRuntime {
            client: client.clone(),
            _daemon: launch.daemon,
        });
        let generation = {
            let mut shared = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            shared.generation = shared.generation.wrapping_add(1);
            shared.last_error = None;
            shared.generation
        };
        *self.runtime.lock().unwrap_or_else(|e| e.into_inner()) = Some(runtime.clone());
        let pid = client.pid();
        self.update_runtime_info(|info| {
            info.state = "running".into();
            info.pid = Some(pid);
            info.permission_mode = config.permission_mode.clone();
            info.background_only = config.background_only;
            info.last_error = None;
            info.started_at_ms = Some(now_ms());
        });
        self.spawn_stream_thread(runtime, generation);
        self.shared.notify();
        Ok(self.runtime_info())
    }

    /// How to start the driver on this computer.
    fn host_launch(&self, config: &ComputerConfig, ask: bool) -> Result<Launch, String> {
        if !driver::platform_supported() {
            return Err("Computer Use is not available for this kind of computer.".into());
        }
        if cfg!(target_os = "linux")
            && ["DISPLAY", "WAYLAND_DISPLAY"]
                .iter()
                .all(|name| std::env::var_os(name).is_none())
        {
            return Err("Computer Use needs a desktop session on this Linux machine.".into());
        }
        let engine = self.refresh_engine_only();
        if !engine.found {
            return Err(format!(
                "Cua Driver {PINNED_VERSION} is not installed. Open Settings → Computer Use and install it, or run: {INSTALL_COMMAND}"
            ));
        }
        if !engine.supported {
            return Err(format!(
                "Cua Driver {} is older than the required minimum {MIN_VERSION}. Update it from Settings → Computer Use (pinned {PINNED_VERSION}).",
                engine.version.as_deref().unwrap_or("?")
            ));
        }
        let manifest = if config.permission_mode == "bounded" {
            Some(driver::write_bounded_manifest(&self.root)?)
        } else {
            None
        };
        let environment = driver::driver_environment(&config.permission_mode, manifest.as_deref());
        let program = match &self.driver_override {
            Some(driver) if driver.is_file() => driver.clone(),
            _ => PathBuf::from(engine.path.unwrap_or_default()),
        };
        // 0.82+ lists only the packed tools on the default MCP surface; Native
        // Code maps its curated computer_* onto the individual tools, so ask
        // for the full registry on drivers that have the flag. 0.76–0.81 do not
        // know `--legacy-mcp` and serve the individual tools by default.
        let daemon = if cfg!(target_os = "macos") {
            Some(driver::Daemon::start(&program, &environment, ask)?)
        } else {
            None
        };
        let mut args = vec!["mcp".to_owned()];
        match &daemon {
            Some(daemon) => args.extend([
                "--socket".to_owned(),
                daemon.socket().to_string_lossy().into_owned(),
            ]),
            None => args.push("--direct".to_owned()),
        }
        if driver_supports_legacy_mcp(engine.version.as_deref()) {
            args.push("--legacy-mcp".to_owned());
        }
        Ok(Launch {
            program,
            args,
            environment,
            daemon,
        })
    }

    /// The whole-desktop preview target of this service.
    fn desktop_target(&self) -> StreamTarget {
        match &self.remote {
            Some(remote) => StreamTarget::Desktop {
                title: remote.title.clone(),
                app: REMOTE_APP.into(),
            },
            None => StreamTarget::Desktop {
                title: "Primary display".into(),
                app: format!("{} desktop", driver::platform_name()),
            },
        }
    }

    /// Whether the driver runs on another desktop.
    pub fn is_remote(&self) -> bool {
        self.remote.is_some()
    }

    /// One picture of the whole desktop, outside any turn: no session starts, so
    /// the PiP does not open. Blocking.
    pub fn capture_desktop(&self, dimension: u32) -> Result<PreviewFrame, String> {
        let runtime = self.ensure_runtime()?;
        let (width, height, rgba, title, app) =
            capture_preview(&runtime, &self.desktop_target(), "nc-viewer", dimension)?;
        Ok(PreviewFrame {
            sequence: self.screenshot_seq.fetch_add(1, Ordering::Relaxed) + 1,
            width,
            height,
            rgba,
            title,
            app,
            action: String::new(),
            updated_at_ms: now_ms(),
        })
    }

    fn refresh_engine_only(&self) -> EngineInfo {
        let engine = if let Some(driver) = &self.driver_override {
            probe_engine_override(&self.root, driver)
        } else {
            driver::probe_engine(&self.root)
        };
        if let Ok(mut slot) = self.engine.lock() {
            *slot = engine.clone();
        }
        engine
    }

    fn runtime_info(&self) -> RuntimeInfo {
        self.runtime_info
            .lock()
            .map(|info| info.clone())
            .unwrap_or_default()
    }

    fn record_runtime_error(&self, error: String) {
        self.update_runtime_info(|info| {
            info.state = if self.config().enabled {
                "error".into()
            } else {
                "disabled".into()
            };
            info.pid = None;
            info.last_error = Some(error.clone());
        });
        if let Ok(mut shared) = self.shared.state.lock() {
            shared.last_error = Some(error.clone());
            shared.preview.meta.error = Some(error);
        }
    }

    pub fn stop_runtime(&self, error: Option<String>) {
        let _guard = self.runtime_lock.lock().unwrap_or_else(|e| e.into_inner());
        let runtime = self
            .runtime
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        {
            let mut shared = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            shared.generation = shared.generation.wrapping_add(1);
            shared.capture_ms = 0;
            shared.preview.latest_frame = None;
        }
        self.shared.notify();
        if let Some(runtime) = runtime {
            runtime.client.shutdown();
        }
        let config = self.config();
        self.update_runtime_info(|info| {
            info.state = if !config.enabled {
                "disabled".into()
            } else if error.is_some() {
                "error".into()
            } else {
                "stopped".into()
            };
            info.pid = None;
            if let Some(error) = error {
                info.last_error = Some(error);
            }
        });
    }

    pub fn restart_runtime(&self) -> Result<RuntimeInfo, String> {
        self.stop_runtime(None);
        self.start_runtime()
    }

    /// Starts a short (8 s) diagnostic desktop preview: ensures the private
    /// runtime works, marks a synthetic active session with the desktop as the
    /// target and lets the normal preview stream + PiP show live frames. Used
    /// by Settings → Computer Use's "Test live preview" action.
    pub fn test_preview(&self) -> Result<(), String> {
        let _runtime = self.ensure_runtime()?;
        {
            let mut shared = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            shared.preview_enabled = true;
            if shared.sessions.is_empty() {
                shared.turn_seq = shared.turn_seq.wrapping_add(1);
                shared.activity_seq = 0;
            }
            shared.sessions.insert(-1);
            shared.activity_seq = shared.activity_seq.wrapping_add(1);
            shared.last_activity_ms = now_ms();
            shared.action = "Preview test".into();
            shared.target = Some(self.desktop_target());
            shared.preview.meta = PreviewSnapshot {
                sequence: shared.preview.meta.sequence,
                title: "Primary display".into(),
                app: format!("{} desktop", driver::platform_name()),
                action: "Preview test".into(),
                state: "waiting".into(),
                updated_at_ms: now_ms(),
                active: true,
                runtime_running: true,
                has_target: true,
                error: None,
                turn_seq: shared.turn_seq,
                activity_seq: shared.activity_seq,
            };
        }
        self.shared.notify();
        self.ping_preview();
        let shared = self.shared.clone();
        let tx = self.preview_tx.clone();
        let _ = thread::Builder::new()
            .name("nc-cua-preview-test".into())
            .spawn(move || {
                thread::sleep(Duration::from_secs(8));
                let emptied = {
                    let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                    if state.sessions.remove(&-1) && state.sessions.is_empty() {
                        state.preview.meta.state = "idle".into();
                        state.preview.meta.active = false;
                        state.preview.latest_frame = None;
                        true
                    } else {
                        false
                    }
                };
                if emptied {
                    let _ = tx.try_send(());
                    shared.ready.notify_all();
                }
            });
        Ok(())
    }

    /// Called when a turn's Computer Use capability server starts.
    pub fn session_started(&self, session: i64) {
        {
            let mut shared = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            if shared.sessions.is_empty() {
                shared.turn_seq = shared.turn_seq.wrapping_add(1);
                shared.activity_seq = 0;
            }
            shared.sessions.insert(session);
        }
        self.ping_preview();
    }

    /// Called when a turn's capability server is dropped. Stops the preview
    /// stream when no session remains and shuts down an unneeded private
    /// runtime when the global toggle is off.
    pub fn session_ended(&self, session: i64) {
        let empty = {
            let mut shared = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            shared.sessions.remove(&session);
            if shared.sessions.is_empty() {
                shared.preview.meta.state = "idle".into();
                shared.preview.latest_frame = None;
            }
            shared.sessions.is_empty()
        };
        self.shared.notify();
        self.ping_preview();
        if empty && !self.config().enabled {
            self.stop_runtime(None);
        }
    }

    pub fn set_preview_visible(&self, visible: bool) {
        {
            let mut shared = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            shared.preview_visible = visible;
            if !visible {
                shared.preview.latest_frame = None;
                shared.preview.meta.state = "hidden".into();
            } else if shared.preview.meta.state == "hidden" || shared.preview.meta.state.is_empty()
            {
                shared.preview.meta.state = "waiting".into();
            }
        }
        self.shared.notify();
        self.ping_preview();
    }

    pub fn preview_visible(&self) -> bool {
        self.shared
            .state
            .lock()
            .map(|state| state.preview_visible)
            .unwrap_or(false)
    }

    pub fn preview_snapshot(&self) -> PreviewSnapshot {
        let shared = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        let runtime_running = self
            .runtime_info
            .lock()
            .map(|info| info.state == "running")
            .unwrap_or(false);
        let mut snapshot = shared.preview.meta.clone();
        snapshot.sequence = shared.preview.meta.sequence;
        snapshot.runtime_running = runtime_running;
        snapshot.has_target = shared.target.is_some();
        snapshot.active = snapshot.state == "live"
            && now_ms().saturating_sub(snapshot.updated_at_ms) < ACTIVE_WINDOW_MS;
        snapshot.turn_seq = shared.turn_seq;
        snapshot.activity_seq = shared.activity_seq;
        snapshot
    }

    /// When an agent last used this desktop, and whether a turn still holds it.
    /// Tells which of several desktops the floating preview should show.
    pub fn activity(&self) -> (u64, bool) {
        let shared = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        (shared.last_activity_ms, !shared.sessions.is_empty())
    }

    pub fn latest_preview_frame(&self) -> Option<Arc<PreviewFrame>> {
        self.shared
            .state
            .lock()
            .ok()
            .and_then(|state| state.preview.latest_frame.clone())
    }

    fn spawn_stream_thread(&self, runtime: Arc<DriverRuntime>, generation: u64) {
        let shared = self.shared.clone();
        let preview_tx = self.preview_tx.clone();
        let label = "nc-preview".to_owned();
        let remote = self.remote.is_some();
        let _ = thread::Builder::new()
            .name("nc-cua-stream".into())
            .spawn(move || stream_loop(runtime, shared, generation, label, preview_tx, remote));
    }

    fn ensure_runtime(&self) -> Result<Arc<DriverRuntime>, String> {
        if let Some(runtime) = self
            .runtime
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            if runtime.client.is_alive() {
                return Ok(runtime.clone());
            }
        }
        self.start_runtime()?;
        self.runtime
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or_else(|| "Cua Driver runtime is unavailable.".into())
    }

    fn drop_dead_runtime(&self, runtime: &Arc<DriverRuntime>, error: Option<String>) {
        let same = self
            .runtime
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, runtime));
        if same {
            self.stop_runtime(error);
        }
    }

    /// Executes a curated computer tool for a conversation. Tool output text is
    /// compact and any screenshot is saved under `<root>/screenshots` and
    /// attached as an MCP image when within the size bound.
    pub fn execute_tool(
        &self,
        session: i64,
        tool: &str,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        if self.shutting_down.load(Ordering::Acquire) {
            return Err("Native Code is closing; Computer Use is unavailable.".into());
        }
        if tool == "computer_docs" {
            return Ok(ToolOutput {
                text: super::documentation_text(),
                images: Vec::new(),
            });
        }
        if !super::TOOL_NAMES.contains(&tool) {
            return Err(format!(
                "Unknown computer tool {tool:?}. Call computer_docs."
            ));
        }
        if tool == "computer_status" {
            let _ = self.refresh_status();
            return Ok(ToolOutput {
                text: tools::format_status(&self.status()),
                images: Vec::new(),
            });
        }
        let config = self.config();
        let allowed_session = self
            .shared
            .state
            .lock()
            .map(|state| state.sessions.contains(&session))
            .unwrap_or(false);
        if !config.enabled && !allowed_session {
            return Err(
                "Computer Use is disabled for this thread. Enable it in Settings → Computer Use or in the thread's Tools menu."
                    .into(),
            );
        }
        let context = CompactContext {
            background_only: config.background_only,
            bounded: config.permission_mode == "bounded",
        };
        // Tools Cua Driver 0.82+ retired but Native Code still promises:
        // framed here, against the driver's own capture, instead of failing
        // with an unknown-tool error. Same rules: background-only is already
        // enforced inside (zoom is read-only; verify is a read-only wait).
        if tool == "computer_zoom" {
            return self.zoom(session, tool, args);
        }
        if tool == "computer_verify" {
            return self.verify(session, tool, args);
        }
        let session_label = format!("nc-{session}");
        let call = match tools::build_call(tool, args, &session_label, config.background_only)? {
            Some(call) => call,
            None => {
                return Err(format!(
                    "Computer Use cannot run {tool}: it has no Cua Driver mapping."
                ));
            }
        };
        self.mark_activity(session, tool, args);
        let runtime = match self.ensure_runtime() {
            Ok(runtime) => runtime,
            Err(error) => {
                self.mark_error(&error);
                return Err(error);
            }
        };
        let result = match runtime.client.call_tool(
            &call.tool,
            call.arguments.clone(),
            call.timeout,
        ) {
            Ok(result) => result,
            Err(McpError::Timeout(message)) => {
                let note = format!(
                    "{message} The Computer Use runtime was restarted to clear the stuck call; take a fresh computer_snapshot before retrying."
                );
                self.drop_dead_runtime(&runtime, Some(note.clone()));
                self.mark_error(&note);
                return Err(note);
            }
            Err(McpError::Closed(message)) => {
                let note = format!("{message} The runtime will restart on the next call; take a fresh snapshot if it was already running.");
                self.drop_dead_runtime(&runtime, Some(message));
                self.mark_error(&note);
                return Err(note);
            }
            Err(McpError::Protocol(message)) => {
                self.mark_error(&message);
                return Err(format!("Cua Driver rejected {}: {message}", call.tool));
            }
        };
        if result.is_error {
            let text = tools::compact_error(tool, &result, context);
            self.mark_error(&text);
            return Err(text);
        }
        if matches!(tool, "computer_snapshot" | "computer_screenshot") {
            if let Some(structured) = result.structured.as_ref() {
                if let (Some(pid), Some(window_id), Some(w), Some(h)) = (
                    structured.get("pid").and_then(Value::as_i64),
                    structured.get("window_id").and_then(Value::as_i64),
                    structured.get("screenshot_width").and_then(Value::as_u64),
                    structured.get("screenshot_height").and_then(Value::as_u64),
                ) {
                    if let Ok(mut space) = self.snapshot_space.lock() {
                        space.insert((session, pid, window_id), (w as u32, h as u32));
                    }
                }
            }
        }
        let (media, attach_image) =
            self.store_result_image(session, tool, args, &result, &config)?;
        let text = tools::compact_success(tool, args, &result, media.as_ref(), context);
        self.finish_activity(session, tool, args, &result, media.as_ref());
        Ok(ToolOutput {
            text,
            images: attach_image.into_iter().collect(),
        })
    }

    /// `computer_zoom`: Cua Driver 0.82+ retired its `zoom` tool. A fresh
    /// window capture (display-only, so the agent's snapshot tokens stay
    /// valid) is cropped here and encoded as JPEG.
    fn zoom(&self, session: i64, tool: &str, args: &Value) -> Result<ToolOutput, String> {
        let config = self.config();
        let pid = args["pid"]
            .as_i64()
            .ok_or("computer_zoom requires \"pid\".")?;
        let window_id = args["windowId"]
            .as_i64()
            .ok_or("computer_zoom requires \"windowId\".")?;
        let (x1, y1, x2, y2) = tools::zoom_box(args)?;
        let runtime = match self.ensure_runtime() {
            Ok(runtime) => runtime,
            Err(error) => {
                self.mark_error(&error);
                return Err(error);
            }
        };
        let session_label = format!("nc-{session}");
        let call_args = json!({
            "session": session_label,
            "pid": pid,
            "window_id": window_id,
            "include_accessibility_tree": false,
            "include_screenshot": true,
            "display_only": true,
            "max_image_dimension": 0
        });
        self.mark_activity(session, tool, args);
        let result = runtime
            .client
            .call_tool("get_window_state", call_args, Duration::from_secs(25))
            .map_err(|error| self.runtime_failure(&runtime, error))?;
        if result.is_error {
            let text = tools::compact_error(
                tool,
                &result,
                CompactContext {
                    background_only: config.background_only,
                    bounded: config.permission_mode == "bounded",
                },
            );
            self.mark_error(&text);
            return Err(text);
        }
        let Some(image) = tools::primary_image(&result.images) else {
            return Err("computer_zoom: Cua Driver returned no screenshot for that window.".into());
        };
        let bytes = image.bytes()?;
        let (width, height) = image_dimensions(&bytes);
        let (width, height) = (
            width.ok_or("computer_zoom: the window screenshot has no size.")?,
            height.ok_or("computer_zoom: the window screenshot has no size.")?,
        );
        let decoded = image::load_from_memory(&bytes)
            .map_err(|e| format!("Invalid screenshot from Cua Driver: {e}"))?;
        // Zoom coordinates follow the last snapshot/screenshot PNG (capped by
        // its maxDimension); the display-only capture is native resolution, so
        // map the region between both spaces.
        let snapshot = self
            .snapshot_space
            .lock()
            .ok()
            .and_then(|space| space.get(&(session, pid, window_id)).copied());
        let (left, top, right, bottom) =
            tools::map_zoom_box(x1, y1, x2, y2, snapshot, width, height);
        if right <= left || bottom <= top {
            return Err(format!(
                "computer_zoom: the requested region lies outside the {width}x{height} window screenshot."
            ));
        }
        let crop = decoded.crop_imm(left, top, right - left, bottom - top);
        let mut jpeg = Vec::new();
        crop.write_to(&mut Cursor::new(&mut jpeg), image::ImageFormat::Jpeg)
            .map_err(|e| format!("Cannot encode the zoomed region: {e}"))?;
        let path = self.save_screenshot(tool, &jpeg, "jpg")?;
        let media = MediaInfo {
            path: path.to_string_lossy().into_owned(),
            width: Some(right - left),
            height: Some(bottom - top),
        };
        let attach = (jpeg.len() * 4 / 3 <= MAX_MCP_IMAGE_BASE64).then(|| ImageBlock {
            mime: "image/jpeg".into(),
            base64: base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &jpeg),
        });
        let fake = ToolResult {
            structured: Some(json!({
                "width": right - left,
                "height": bottom - top,
            })),
            ..Default::default()
        };
        let text =
            tools::compact_success(tool, args, &fake, Some(&media), CompactContext::default());
        self.finish_activity(session, tool, args, &fake, Some(&media));
        Ok(ToolOutput {
            text,
            images: attach.into_iter().collect(),
        })
    }

    /// `computer_verify`: Cua Driver 0.85+ removed `verify_state`. Native Code
    /// keeps the same contract by polling `get_window_state` (elements format)
    /// and evaluating the predicates here. `unknown` never counts as success.
    fn verify(&self, session: i64, tool: &str, args: &Value) -> Result<ToolOutput, String> {
        let config = self.config();
        let pid = args["pid"]
            .as_i64()
            .ok_or("computer_verify requires \"pid\".")?;
        let window_id = args["windowId"]
            .as_i64()
            .ok_or("computer_verify requires \"windowId\".")?;
        let expect = args
            .get("expect")
            .and_then(Value::as_array)
            .filter(|items| !items.is_empty())
            .ok_or("computer_verify requires a non-empty \"expect\" array of predicates.")?;
        if expect.len() > 8 {
            return Err("computer_verify accepts up to 8 predicates.".into());
        }
        let timeout_ms = args["timeoutMs"].as_u64().unwrap_or(5000).min(30_000);
        let stable = args["stableSamples"].as_u64().unwrap_or(2).clamp(1, 5) as u32;
        let runtime = match self.ensure_runtime() {
            Ok(runtime) => runtime,
            Err(error) => {
                self.mark_error(&error);
                return Err(error);
            }
        };
        let session_label = format!("nc-{session}");
        let call_args = json!({
            "session": session_label,
            "pid": pid,
            "window_id": window_id,
            "include_accessibility_tree": true,
            "include_screenshot": false,
            "tree_format": "elements",
            "max_elements": 5000,
            "timeout_ms": 2000
        });
        self.mark_activity(session, tool, args);
        let started = Instant::now();
        let deadline = started + Duration::from_millis(timeout_ms);
        let mut samples = 0u32;
        let mut streak = 0u32;
        let (status, last) = loop {
            let result = runtime
                .client
                .call_tool(
                    "get_window_state",
                    call_args.clone(),
                    Duration::from_secs(30),
                )
                .map_err(|error| self.runtime_failure(&runtime, error))?;
            let (status, predicates, settled) = if result.is_error {
                // A window that vanished or refused the read yields unknown,
                // never satisfied.
                let predicates = expect
                    .iter()
                    .map(|_| tools::VerifyPredicate {
                        status: "unknown",
                        observed: String::new(),
                        unknown_reason: Some("window_unreadable".into()),
                    })
                    .collect::<Vec<_>>();
                ("unknown", predicates, false)
            } else {
                samples += 1;
                let state = result.structured.unwrap_or(Value::Null);
                let predicates = tools::evaluate_verify(expect, &state);
                let any_false = predicates.iter().any(|p| p.status == "unsatisfied");
                let any_unknown = predicates.iter().any(|p| p.status == "unknown");
                let status = if any_false {
                    "unsatisfied"
                } else if any_unknown {
                    "unknown"
                } else {
                    "satisfied"
                };
                // Only a readable window whose bounds already miss the
                // predicate is settled; elements may still appear or update.
                let settled = status == "unsatisfied"
                    && tools::verify_is_settled(expect, &state, &predicates);
                (status, predicates, settled)
            };
            if status == "satisfied" {
                streak += 1;
            } else {
                streak = 0;
            }
            if (status == "satisfied" && streak >= stable) || settled || Instant::now() >= deadline
            {
                break (status, predicates);
            }
            std::thread::sleep(Duration::from_millis(150));
        };
        let elapsed_ms = started.elapsed().as_millis() as u64;
        let structured = json!({
            "status": status,
            "elapsed_ms": elapsed_ms,
            "samples": samples,
            "predicates": last.iter().enumerate().map(|(index, p)| json!({
                "index": index,
                "status": p.status,
                "observed_json": p.observed,
                "unknown_reason": p.unknown_reason,
            })).collect::<Vec<_>>()
        });
        let context = CompactContext {
            background_only: config.background_only,
            bounded: config.permission_mode == "bounded",
        };
        let mut output = ToolOutput {
            text: tools::compact_success(
                tool,
                args,
                &ToolResult {
                    structured: Some(structured),
                    ..Default::default()
                },
                None,
                context,
            ),
            images: Vec::new(),
        };
        if args.get("includeScreenshot").and_then(Value::as_bool) == Some(true) {
            let shot = json!({
                "session": format!("nc-{session}"),
                "pid": pid,
                "window_id": window_id,
                "include_accessibility_tree": false,
                "include_screenshot": true,
                "display_only": true,
                "max_image_dimension": 1280
            });
            if let Ok(result) =
                runtime
                    .client
                    .call_tool("get_window_state", shot, Duration::from_secs(20))
            {
                if !result.is_error {
                    if let Ok((media, attach)) =
                        self.store_result_image(session, tool, args, &result, &config)
                    {
                        if let Some(media) = media {
                            output
                                .text
                                .push_str(&format!("\nScreenshot: {}", media.path));
                        }
                        if let Some(image) = attach {
                            output.images.push(image);
                        }
                    }
                }
            }
        }
        let fake = ToolResult::default();
        self.finish_activity(session, tool, args, &fake, None);
        Ok(output)
    }

    fn runtime_failure(&self, runtime: &Arc<DriverRuntime>, error: McpError) -> String {
        match error {
            McpError::Timeout(message) => {
                let note = format!(
                    "{message} The Computer Use runtime was restarted to clear the stuck call; take a fresh computer_snapshot before retrying."
                );
                self.drop_dead_runtime(runtime, Some(note.clone()));
                self.mark_error(&note);
                note
            }
            McpError::Closed(message) => {
                let note = format!("{message} The runtime will restart on the next call; take a fresh snapshot if it was already running.");
                self.drop_dead_runtime(runtime, Some(message));
                self.mark_error(&note);
                note
            }
            McpError::Protocol(message) => {
                self.mark_error(&message);
                format!("Cua Driver rejected the request: {message}")
            }
        }
    }

    fn store_result_image(
        &self,
        session: i64,
        tool: &str,
        args: &Value,
        result: &ToolResult,
        config: &ComputerConfig,
    ) -> Result<(Option<MediaInfo>, Option<ImageBlock>), String> {
        let Some(image) = tools::primary_image(&result.images) else {
            return Ok((None, None));
        };
        let bytes = image.bytes()?;
        if bytes.is_empty() {
            return Ok((None, None));
        }
        let extension = tools::image_extension(&image.mime);
        let (width, height) = image_dimensions(&bytes);
        let path = self.save_screenshot(tool, &bytes, extension)?;
        let media = MediaInfo {
            path: path.to_string_lossy().into_owned(),
            width,
            height,
        };
        let attach = (image.base64.len() <= MAX_MCP_IMAGE_BASE64).then(|| image.clone());
        // A remote desktop streams its whole screen; one window would flicker in.
        let preview_pixels = if self.remote.is_none() && config.preview && self.preview_visible() {
            let (w, h, pixels) = decode_rgba(&bytes)?;
            Some((w, h, pixels))
        } else {
            None
        };
        if let Some((w, h, pixels)) = preview_pixels {
            self.install_preview_frame(session, tool, args, result, (w, h, pixels));
        }
        Ok((Some(media), attach))
    }

    fn save_screenshot(
        &self,
        tool: &str,
        bytes: &[u8],
        extension: &str,
    ) -> Result<PathBuf, String> {
        let dir = self.root.join("screenshots");
        std::fs::create_dir_all(&dir).map_err(|e| format!("Cannot create screenshots dir: {e}"))?;
        let seq = self.screenshot_seq.fetch_add(1, Ordering::Relaxed);
        let name = tool.strip_prefix("computer_").unwrap_or(tool);
        let path = dir.join(format!("{name}-{}-{seq}.{extension}", now_ms()));
        std::fs::write(&path, bytes).map_err(|e| format!("Cannot save screenshot: {e}"))?;
        if seq.is_multiple_of(8) {
            prune_screenshots(&dir, MAX_SCREENSHOTS);
        }
        Ok(path)
    }

    fn install_preview_frame(
        &self,
        _session: i64,
        action: &str,
        args: &Value,
        result: &ToolResult,
        pixels: (u32, u32, Vec<u8>),
    ) {
        let (width, height, rgba) = pixels;
        let mut shared = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if !shared.preview_enabled || !shared.preview_visible {
            return;
        }
        shared.frame_seq += 1;
        let sequence = shared.frame_seq;
        let (title, app) = preview_identity(result, args);
        shared.action = action_label(action, args);
        let updated = now_ms();
        shared.preview.meta = PreviewSnapshot {
            sequence,
            title: title.clone(),
            app: app.clone(),
            action: shared.action.clone(),
            state: "live".into(),
            updated_at_ms: updated,
            active: true,
            runtime_running: true,
            has_target: shared.target.is_some(),
            error: None,
            turn_seq: shared.turn_seq,
            activity_seq: shared.activity_seq,
        };
        shared.preview.latest_frame = Some(Arc::new(PreviewFrame {
            sequence,
            width,
            height,
            rgba,
            title,
            app,
            action: shared.action.clone(),
            updated_at_ms: updated,
        }));
        drop(shared);
        self.ping_preview();
    }

    fn mark_activity(&self, session: i64, tool: &str, args: &Value) {
        let mut shared = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        shared.last_activity_ms = now_ms();
        shared.activity_seq = shared.activity_seq.wrapping_add(1);
        shared.action = action_label(tool, args);
        let desktop = self.remote.is_some()
            || tool == "computer_desktop"
            || args.get("scope").and_then(Value::as_str) == Some("desktop");
        if desktop {
            shared.target = Some(self.desktop_target());
        } else if let Some(pid) = args.get("pid").and_then(Value::as_i64) {
            let window_id = args.get("windowId").and_then(Value::as_i64);
            if let Some(window_id) = window_id {
                let (title, app) = match shared.target.as_ref() {
                    Some(StreamTarget::Window {
                        pid: current_pid,
                        window_id: current_window,
                        title,
                        app,
                    }) if *current_pid == pid && *current_window == window_id => {
                        (title.clone(), app.clone())
                    }
                    _ => (format!("Window {window_id}"), format!("pid {pid}")),
                };
                shared.target = Some(StreamTarget::Window {
                    pid,
                    window_id,
                    title,
                    app,
                });
            }
        }
        let target_identity = shared
            .target
            .as_ref()
            .map(|target| (target.title().to_owned(), target.app().to_owned()));
        let target_title = target_identity
            .as_ref()
            .map(|(title, _)| title.clone())
            .unwrap_or_default();
        if shared.preview.meta.action != shared.action || shared.preview.meta.title != target_title
        {
            shared.preview.meta.action = shared.action.clone();
            if let Some((title, app)) = target_identity {
                shared.preview.meta.title = title;
                shared.preview.meta.app = app;
            }
            if shared.preview.meta.state.is_empty() || shared.preview.meta.state == "idle" {
                shared.preview.meta.state = "waiting".into();
            }
        }
        shared.session_label = Some(format!("nc-{session}"));
        drop(shared);
        self.shared.notify();
        self.ping_preview();
    }

    fn finish_activity(
        &self,
        _session: i64,
        tool: &str,
        args: &Value,
        result: &ToolResult,
        _media: Option<&MediaInfo>,
    ) {
        let mut shared = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        shared.last_activity_ms = now_ms();
        shared.action = action_label(tool, args);
        // Refine the target identity from structured window data.
        if let Some(structured) = result.structured.as_ref().filter(|_| self.remote.is_none()) {
            if let Some(pid) = structured.get("pid").and_then(Value::as_i64) {
                if let Some(window_id) = structured.get("window_id").and_then(Value::as_i64) {
                    let title = structured
                        .get("window_title")
                        .and_then(Value::as_str)
                        .unwrap_or("Window")
                        .to_owned();
                    let app = structured
                        .get("app_name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    shared.target = Some(StreamTarget::Window {
                        pid,
                        window_id,
                        title,
                        app,
                    });
                }
            }
            if tool == "computer_launch" {
                if let Some(window) = structured
                    .get("windows")
                    .and_then(Value::as_array)
                    .and_then(|windows| windows.first())
                {
                    let pid = structured.get("pid").and_then(Value::as_i64).unwrap_or(0);
                    let window_id = window.get("window_id").and_then(Value::as_i64).unwrap_or(0);
                    let title = window
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("Window")
                        .to_owned();
                    let app = structured
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    shared.target = Some(StreamTarget::Window {
                        pid,
                        window_id,
                        title,
                        app,
                    });
                }
            }
        }
        if let Some(target) = &shared.target {
            let title = target.title().to_owned();
            let app = target.app().to_owned();
            shared.preview.meta.title = title;
            shared.preview.meta.app = app;
        }
        shared.preview.meta.action = shared.action.clone();
        shared.preview.meta.updated_at_ms = now_ms();
        shared.preview.meta.error = None;
        if shared.preview.meta.state.is_empty() || shared.preview.meta.state == "idle" {
            shared.preview.meta.state = "waiting".into();
        }
        drop(shared);
        self.shared.notify();
        self.ping_preview();
    }

    fn mark_error(&self, error: &str) {
        let mut shared = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        shared.last_error = Some(error.to_owned());
        shared.preview.meta.error = Some(error.chars().take(300).collect());
        shared.preview.meta.state = "error".into();
        drop(shared);
        self.shared.notify();
        self.ping_preview();
    }

    /// Shuts down the private runtime (app quit).
    pub fn shutdown(&self) {
        self.shutting_down.store(true, Ordering::Release);
        self.stop_runtime(None);
        if let Ok(mut shared) = self.shared.state.lock() {
            shared.preview.latest_frame = None;
        }
    }
}

impl Drop for ComputerService {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// 0.82+ needs `--legacy-mcp` to serve the individual tools Native Code maps
/// onto; 0.76–0.81 reject the flag. Unparseable/absent versions keep the old
/// invocation, matching the minimum supported series.
pub(crate) fn driver_supports_legacy_mcp(version: Option<&str>) -> bool {
    let (Some(version), Ok(since)) = (
        version.and_then(|v| semver::Version::parse(v).ok()),
        semver::Version::parse(driver::LEGACY_MCP_SINCE),
    ) else {
        return false;
    };
    version >= since
}

fn probe_engine_override(root: &Path, driver: &Path) -> EngineInfo {
    let mut info = EngineInfo {
        found: driver.is_file(),
        path: Some(driver.to_string_lossy().into_owned()),
        source: Some("env".into()),
        supported: false,
        needs_update: false,
        managed: driver.starts_with(root.join("driver")),
        pinned_version: PINNED_VERSION.into(),
        min_version: MIN_VERSION.into(),
        ..Default::default()
    };
    if !info.found {
        info.error = Some(format!("Driver not found at {}", driver.display()));
        return info;
    }
    driver::apply_detected_version(&mut info, driver::driver_version(driver));
    info
}

fn run_doctor_with_override(root: &Path, driver: Option<&Path>) -> DoctorReport {
    if driver.is_none() {
        return driver::run_doctor(root);
    }
    // Primary path: temporarily reuse the doctor runner with the discovered
    // executable resolved directly.
    let Some(path) = driver else {
        return driver::run_doctor(root);
    };
    let checked_at = now_ms();
    let output = match driver::run_command(
        path,
        &["doctor", "--json"],
        &[
            ("CUA_DRIVER_RS_UPDATE_CHECK".into(), "false".into()),
            ("CUA_DRIVER_RS_TELEMETRY_ENABLED".into(), "false".into()),
        ],
        Duration::from_secs(12),
    ) {
        Ok(output) => output,
        Err(error) => {
            return DoctorReport {
                ok: false,
                checked_at,
                error: Some(error),
                ..Default::default()
            };
        }
    };
    parse_doctor_output(&output.stdout, &output.stderr, checked_at, output.success)
}

fn run_daemon_with_override(root: &Path, driver: Option<&Path>) -> Option<DaemonInfo> {
    if driver.is_none() {
        return driver::daemon_status(root);
    }
    None
}

fn parse_doctor_output(stdout: &str, stderr: &str, checked_at: u64, success: bool) -> DoctorReport {
    let text = if stdout.trim().is_empty() {
        stderr
    } else {
        stdout
    };
    driver::parse_doctor_json(text, checked_at, success)
}

fn action_label(tool: &str, args: &Value) -> String {
    let base = match tool {
        "computer_snapshot" => "Snapshot",
        "computer_screenshot" => "Screenshot",
        "computer_desktop" => "Desktop capture",
        "computer_zoom" => "Zoom",
        "computer_click" => "Click",
        "computer_type" => "Type",
        "computer_press_key" => "Key",
        "computer_set_value" => "Set value",
        "computer_scroll" => "Scroll",
        "computer_drag" => "Drag",
        "computer_move_cursor" => "Cursor",
        "computer_verify" => "Verify",
        "computer_steps" => "Steps",
        "computer_launch" => "Launch",
        "computer_focus" => "Focus",
        "computer_quit" => "Quit",
        "computer_windows" => "Windows",
        "computer_apps" => "Apps",
        _ => "Computer Use",
    };
    let mode = args
        .get("deliveryMode")
        .and_then(Value::as_str)
        .unwrap_or("background");
    if matches!(
        tool,
        "computer_click"
            | "computer_type"
            | "computer_press_key"
            | "computer_scroll"
            | "computer_drag"
            | "computer_set_value"
    ) {
        format!("{base} · {mode}")
    } else {
        base.to_owned()
    }
}

fn preview_identity(result: &ToolResult, args: &Value) -> (String, String) {
    if let Some(structured) = &result.structured {
        if structured
            .get("window_id")
            .and_then(Value::as_i64)
            .is_some()
        {
            let title = structured
                .get("window_title")
                .and_then(Value::as_str)
                .unwrap_or("Window")
                .to_owned();
            let app = structured
                .get("app_name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            return (title, app);
        }
        let sw = structured.get("screen_width").and_then(Value::as_i64);
        if sw.is_some() {
            return (
                "Primary display".into(),
                format!("{} desktop", driver::platform_name()),
            );
        }
    }
    if let Some(window_id) = args.get("windowId").and_then(Value::as_i64) {
        return (format!("Window {window_id}"), String::new());
    }
    ("Desktop".into(), String::new())
}

fn image_dimensions(bytes: &[u8]) -> (Option<u32>, Option<u32>) {
    let reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format();
    match reader.ok().and_then(|reader| reader.into_dimensions().ok()) {
        Some((w, h)) => (Some(w), Some(h)),
        None => (None, None),
    }
}

fn decode_rgba(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let decoded = image::load_from_memory(bytes)
        .map_err(|e| format!("Invalid screenshot from Cua Driver: {e}"))?;
    let rgba = decoded.to_rgba8();
    let (w, h) = (rgba.width(), rgba.height());
    Ok((w, h, rgba.into_raw()))
}

fn prune_screenshots(dir: &Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .map(|path| {
            let modified = std::fs::metadata(&path)
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            (modified, path)
        })
        .collect();
    if files.len() <= keep {
        return;
    }
    files.sort_by_key(|(modified, _)| *modified);
    let excess = files.len() - keep;
    for (_, path) in files.into_iter().take(excess) {
        let _ = std::fs::remove_file(path);
    }
}

fn stream_loop(
    runtime: Arc<DriverRuntime>,
    shared: Arc<StreamShared>,
    generation: u64,
    fallback_label: String,
    preview_tx: async_channel::Sender<()>,
    remote: bool,
) {
    loop {
        let (target, label, active, wait_hint) = {
            let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if state.generation != generation || !runtime.client.is_alive() {
                    return;
                }
                let runnable = state.preview_enabled
                    && state.preview_visible
                    && !state.sessions.is_empty()
                    && state.target.is_some();
                if runnable {
                    break;
                }
                state.preview.meta.active = false;
                state.preview.meta.state = if !state.preview_enabled || !state.preview_visible {
                    "hidden"
                } else if state.sessions.is_empty() {
                    "idle"
                } else if state.target.is_none() {
                    "waiting"
                } else {
                    "paused"
                }
                .into();
                state = shared.ready.wait(state).unwrap_or_else(|e| e.into_inner());
            }
            let target = state.target.clone().expect("checked target");
            let label = state
                .session_label
                .clone()
                .unwrap_or_else(|| fallback_label.clone());
            let active = now_ms().saturating_sub(state.last_activity_ms) < ACTIVE_WINDOW_MS;
            // If a capture is already in flight, target/label snapshots stay
            // valid for this iteration.
            (target, label, active, state.capture_ms)
        };
        let _ = wait_hint;
        let (dimension, interval_ms) = match (&target, active) {
            // Each frame crosses the container boundary on the same CPU budget
            // the Bot's apps run on.
            (StreamTarget::Desktop { .. }, true) if remote => (720, 400u64),
            (StreamTarget::Desktop { .. }, false) if remote => (560, 1200),
            (StreamTarget::Window { .. }, true) => (640, 120u64),
            (StreamTarget::Window { .. }, false) => (480, 650),
            (StreamTarget::Desktop { .. }, true) => (720, 110),
            (StreamTarget::Desktop { .. }, false) => (560, 350),
        };
        let started = Instant::now();
        let result = capture_preview(&runtime, &target, &label, dimension);
        let elapsed = started.elapsed().as_millis() as u64;
        let wait_ms = {
            let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.generation != generation {
                return;
            }
            // A capture may finish after the PiP was hidden, the turn ended or
            // the target changed. Discard that stale frame instead of
            // publishing it into a paused/hidden preview.
            let still_runnable = state.preview_enabled
                && state.preview_visible
                && !state.sessions.is_empty()
                && state.target.is_some();
            if !still_runnable {
                state.preview.meta.active = false;
                state.preview.meta.state = if !state.preview_enabled || !state.preview_visible {
                    "hidden"
                } else if state.sessions.is_empty() {
                    "idle"
                } else {
                    "waiting"
                }
                .into();
                if !state.preview_enabled || !state.preview_visible || state.sessions.is_empty() {
                    state.preview.latest_frame = None;
                }
                drop(state);
                let _ = preview_tx.try_send(());
                shared.ready.notify_all();
                continue;
            }
            match result {
                Ok((width, height, pixels, title, app)) => {
                    state.capture_ms = elapsed;
                    state.frame_seq += 1;
                    let sequence = state.frame_seq;
                    let updated = now_ms();
                    state.last_error = None;
                    state.preview.meta = PreviewSnapshot {
                        sequence,
                        title: title.clone(),
                        app: app.clone(),
                        action: state.action.clone(),
                        state: "live".into(),
                        updated_at_ms: updated,
                        active: true,
                        runtime_running: true,
                        has_target: true,
                        error: None,
                        turn_seq: state.turn_seq,
                        activity_seq: state.activity_seq,
                    };
                    if state.preview_visible && state.preview_enabled {
                        state.preview.latest_frame = Some(Arc::new(PreviewFrame {
                            sequence,
                            width,
                            height,
                            rgba: pixels,
                            title,
                            app,
                            action: state.action.clone(),
                            updated_at_ms: updated,
                        }));
                    }
                    drop(state);
                    let _ = preview_tx.try_send(());
                    shared.ready.notify_all();
                    interval_ms
                }
                Err(error) => {
                    let backoff = elapsed.max(700);
                    state.capture_ms = backoff;
                    state.last_error = Some(error.clone());
                    state.preview.meta.error = Some(error);
                    state.preview.meta.active = false;
                    drop(state);
                    let _ = preview_tx.try_send(());
                    shared.ready.notify_all();
                    backoff.max(interval_ms)
                }
            }
        };
        // Interruptible sleep: new activity or visibility changes wake us early.
        let remaining = wait_ms.saturating_sub(elapsed.min(wait_ms));
        if remaining > 0 {
            let state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.generation != generation {
                return;
            }
            let _ = shared
                .ready
                .wait_timeout(state, Duration::from_millis(remaining));
        }
        // Avoid a tight loop when a capture returns almost instantly but an
        // error occurred; a tiny floor keeps CPU bounded.
        let floor = if active { 25 } else { 120 };
        if elapsed < floor {
            let state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.generation != generation {
                return;
            }
            let _ = shared
                .ready
                .wait_timeout(state, Duration::from_millis(floor - elapsed));
        }
    }
}

fn capture_preview(
    runtime: &Arc<DriverRuntime>,
    target: &StreamTarget,
    label: &str,
    dimension: u32,
) -> Result<(u32, u32, Vec<u8>, String, String), String> {
    let (tool, args) = match target {
        StreamTarget::Window { pid, window_id, .. } => (
            "get_window_state",
            json!({
                "session": label,
                "pid": pid,
                "window_id": window_id,
                "include_accessibility_tree": false,
                "include_screenshot": true,
                "display_only": true,
                "max_image_dimension": dimension
            }),
        ),
        StreamTarget::Desktop { .. } => (
            "get_desktop_state",
            json!({
                "session": label,
                "max_image_dimension": dimension
            }),
        ),
    };
    let result = runtime
        .client
        .call_tool(tool, args, Duration::from_secs(4))
        .map_err(|error| error.to_string())?;
    if result.is_error {
        return Err(result
            .text
            .lines()
            .next()
            .unwrap_or("capture failed")
            .chars()
            .take(200)
            .collect());
    }
    let image = tools::primary_image(&result.images)
        .ok_or_else(|| "Preview capture returned no image".to_owned())?;
    let bytes = image.bytes()?;
    let (width, height, pixels) = decode_rgba(&bytes)?;
    let (title, app) = preview_identity(&result, &json!({}));
    let (title, app) = if matches!(target, StreamTarget::Desktop { .. }) {
        (target.title().to_owned(), target.app().to_owned())
    } else if let Some(structured) = &result.structured {
        (
            structured
                .get("window_title")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| target.title().to_owned()),
            structured
                .get("app_name")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_default(),
        )
    } else {
        (title, app)
    };
    Ok((width, height, pixels, title, app))
}

/// Injects a single screenshot-sized image into the PiP when preview is
/// visible. Kept for tests that want to exercise frame decoding without a
/// running driver.
#[cfg(test)]
pub(crate) fn preview_test_frame(width: u32, height: u32) -> (u32, u32, Vec<u8>) {
    (width, height, vec![0u8; (width * height * 4) as usize])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn override_doctor_output_uses_shared_parser_and_stderr_fallback() {
        let payload = json!({
            "build": {
                "version": PINNED_VERSION,
                "exe_sha256": driver::RELEASE_EXE_SHA256,
                "git_sha": "58fd2cf726de3cfae1cba29e0498a2fd97b2bdd1"
            },
            "ok": true,
            "probes": [{"label": "binary", "status": "ok", "message": format!("cua-driver {} (x86_64-windows)", PINNED_VERSION)}]
        });
        let report = parse_doctor_output("", &payload.to_string(), 9, true);
        assert!(report.ok);
        assert_eq!(report.checked_at, 9);
        assert_eq!(report.version.as_deref(), Some(PINNED_VERSION));
        assert_eq!(
            report.exe_sha256.as_deref(),
            Some(driver::RELEASE_EXE_SHA256)
        );
        assert_eq!(report.probes.len(), 1);
        assert!(report.error.is_none());

        let failed = parse_doctor_output(&payload.to_string(), "", 10, false);
        assert!(failed.ok);
        assert!(failed.error.is_some());
    }

    #[test]
    fn image_dimensions_and_pruning_are_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let mut rgba = Vec::new();
        for y in 0..4u8 {
            for x in 0..4u8 {
                rgba.extend_from_slice(&[x * 10, y * 10, 7, 255]);
            }
        }
        let mut png = Vec::new();
        {
            let mut cursor = Cursor::new(&mut png);
            image::DynamicImage::ImageRgba8(
                image::RgbaImage::from_raw(4, 4, rgba.clone()).unwrap(),
            )
            .write_to(&mut cursor, image::ImageFormat::Png)
            .unwrap();
        }
        let (w, h) = image_dimensions(&png);
        assert_eq!((w, h), (Some(4), Some(4)));
        let (dw, dh, decoded) = decode_rgba(&png).unwrap();
        assert_eq!((dw, dh), (4, 4));
        assert_eq!(decoded, rgba);
        for ix in 0..12 {
            std::fs::write(dir.path().join(format!("f{ix:02}.png")), b"x").unwrap();
            std::thread::sleep(Duration::from_millis(2));
        }
        prune_screenshots(dir.path(), 5);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 5);
    }

    #[test]
    fn service_exposes_disabled_and_stopped_states_without_spawning() {
        let root = tempfile::tempdir().unwrap();
        let service = ComputerService::start(root.path().to_path_buf()).unwrap();
        let status = service.status();
        assert!(!status.enabled);
        assert_eq!(status.runtime.state, "disabled");
        assert_eq!(status.permission_mode, "standard");
        assert!(status.background_only);
        assert!(status.preview_enabled);
        assert_eq!(status.pinned_version, PINNED_VERSION);
        assert_eq!(status.install_command, INSTALL_COMMAND);
        service.configure(ComputerConfig {
            enabled: true,
            permission_mode: "bounded".into(),
            background_only: true,
            preview: false,
        });
        let status = service.status();
        assert!(status.enabled);
        assert_eq!(status.permission_mode, "bounded");
        assert!(!status.preview_enabled);
        assert!(!status.foreground_allowed);
        // Docs work without a runtime.
        let docs = service
            .execute_tool(1, "computer_docs", &json!({}))
            .unwrap();
        assert!(docs.text.contains("background-only"));
        service.configure(ComputerConfig::default());
        let error = service
            .execute_tool(1, "computer_snapshot", &json!({"pid": 1, "windowId": 2}))
            .unwrap_err();
        assert!(error.contains("disabled"), "unexpected error: {error}");
        // Foreground guards still apply once a turn capability is active.
        service.session_started(1);
        let error = service
            .execute_tool(
                1,
                "computer_click",
                &json!({"pid": 1, "windowId": 2, "deliveryMode": "foreground"}),
            )
            .unwrap_err();
        assert!(
            error.contains("background-only"),
            "unexpected error: {error}"
        );
        service.session_ended(1);
    }

    #[test]
    fn preview_visibility_clears_retained_frames() {
        let root = tempfile::tempdir().unwrap();
        let service = ComputerService::start(root.path().to_path_buf()).unwrap();
        service.set_preview_visible(true);
        assert!(service.preview_visible());
        {
            let mut state = service.shared.state.lock().unwrap();
            let (w, h, pixels) = preview_test_frame(2, 2);
            state.preview.latest_frame = Some(Arc::new(PreviewFrame {
                sequence: 1,
                width: w,
                height: h,
                rgba: pixels,
                title: "Demo".into(),
                app: "Demo.exe".into(),
                action: "Snapshot".into(),
                updated_at_ms: now_ms(),
            }));
        }
        assert!(service.latest_preview_frame().is_some());
        service.set_preview_visible(false);
        assert!(service.latest_preview_frame().is_none());
        let snapshot = service.preview_snapshot();
        assert_eq!(snapshot.state, "hidden");
        assert!(!snapshot.active);
    }
}
