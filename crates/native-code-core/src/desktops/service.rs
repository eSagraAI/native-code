//! Owns the Bot desktops of this app: creates, starts, stops and removes their
//! containers, hands out drivers for them and stops the idle ones.
use super::{
    audit::Audit,
    docker::{self, Container, ContainerState, Engine, EngineState, Image, Runner},
    lease::{QueueView, ScreenQueue},
    place::{DesktopTarget, DockerReadiness, Workplace},
};
use crate::computer::{
    ComputerConfig, ComputerService, PreviewChannel, PreviewFrame, RemoteDriver,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard, Weak,
    },
    thread,
    time::{Duration, Instant},
};

/// Bump when the way containers are created changes, so existing ones follow.
const SPEC_FORMAT: u32 = 1;
const READY_WAIT: Duration = Duration::from_secs(75);
const STALE: Duration = Duration::from_secs(20);

/// Settings of the feature. Saved next to its data so the command line uses the
/// same limits as the app.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DesktopConfig {
    /// Where Bots without a choice of their own work.
    pub default_place: Workplace,
    pub cpus: f32,
    pub memory_mb: u32,
    /// 0 keeps desktops running until the app closes.
    pub idle_minutes: u32,
    /// Private desktops running at once before Automatic moves to the shared one.
    pub max_private: u32,
    /// Close a Bot's apps before another Bot takes the shared screen.
    pub reset_between_bots: bool,
    /// Keys, scrolling and raw pointer input inside Bot desktops. X11 has no
    /// background path for them; it never affects this computer's own screen.
    pub full_input: bool,
    pub preview: bool,
}

impl Default for DesktopConfig {
    fn default() -> Self {
        Self {
            default_place: Workplace::Automatic,
            cpus: 2.0,
            memory_mb: 3072,
            idle_minutes: 15,
            max_private: 3,
            reset_between_bots: true,
            full_input: false,
            preview: true,
        }
    }
}

impl DesktopConfig {
    fn normalized(mut self) -> Self {
        self.default_place = self.default_place.as_default();
        self.cpus = if self.cpus.is_finite() {
            self.cpus.clamp(0.5, 16.0)
        } else {
            2.0
        };
        self.memory_mb = self.memory_mb.clamp(1024, 32 * 1024);
        self.idle_minutes = self.idle_minutes.min(24 * 60);
        self.max_private = self.max_private.clamp(1, 20);
        self
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum BuildState {
    #[default]
    Idle,
    /// The step being run and the last line it printed.
    Building {
        step: String,
        detail: String,
    },
    Failed(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DesktopView {
    pub name: String,
    pub shared: bool,
    /// Empty for the shared desktop.
    pub bot: String,
    pub state: ContainerState,
    /// It runs an older image or other limits; the next start recreates it.
    pub outdated: bool,
    pub sessions: usize,
    pub queue: QueueView,
    pub detail: String,
    pub can_view: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Overview {
    /// False until Docker was asked once.
    pub checked: bool,
    pub engine: Engine,
    pub image: Option<Image>,
    pub build: BuildState,
    pub desktops: Vec<DesktopView>,
    pub error: Option<String>,
}

impl Overview {
    pub fn find(&self, name: &str) -> Option<&DesktopView> {
        self.desktops.iter().find(|desktop| desktop.name == name)
    }
}

#[derive(Default)]
struct Snapshot {
    at: Option<Instant>,
    engine: Engine,
    image: Option<Image>,
    build: BuildState,
    containers: Vec<Container>,
    error: Option<String>,
}

/// What this process knows about one container besides Docker's own state.
pub(super) struct Desk {
    pub queue: ScreenQueue,
    /// Active turns attached to this desktop, by session id, with their Bot label.
    sessions: Mutex<HashMap<i64, String>>,
    used: Mutex<Instant>,
    touched: AtomicBool,
    /// Why the desktop was last stopped in this app session.
    last_stop: Mutex<Option<String>>,
    /// Someone else's apps may still be open (first use in this process).
    pub inherited: AtomicBool,
    /// One create/start/stop at a time.
    operation: Mutex<()>,
}

impl Desk {
    fn new() -> Self {
        Self {
            queue: ScreenQueue::default(),
            sessions: Mutex::default(),
            used: Mutex::new(Instant::now()),
            touched: AtomicBool::new(false),
            last_stop: Mutex::default(),
            inherited: AtomicBool::new(true),
            operation: Mutex::default(),
        }
    }
    pub fn touch(&self) {
        *lock(&self.used) = Instant::now();
        self.touched.store(true, Ordering::Release);
    }
    fn active(&self) -> usize {
        lock(&self.sessions).len()
    }
    /// Labels of other active turns attached to this container besides `session`.
    /// Queue labels are richer ("ADA on the shared desktop"); skip a plain Bot
    /// label already covered by one of them.
    pub(super) fn others_using(&self, session: i64) -> Vec<String> {
        let mut others = self.queue.others(session);
        for (_, label) in lock(&self.sessions)
            .iter()
            .filter(|(id, _)| **id != session)
        {
            let covered = others.iter().any(|existing| {
                existing == label
                    || existing.starts_with(&format!("{label}'s "))
                    || existing.starts_with(&format!("{label} on the "))
            });
            if !covered {
                others.push(label.clone());
            }
        }
        others
    }
    fn idle_secs(&self) -> u64 {
        lock(&self.used).elapsed().as_secs()
    }
    fn last_used_secs(&self) -> Option<u64> {
        self.touched
            .load(Ordering::Acquire)
            .then(|| self.idle_secs())
    }
    fn stop_reason(&self) -> Option<String> {
        lock(&self.last_stop).clone()
    }
    fn set_stop_reason(&self, reason: Option<&str>) {
        *lock(&self.last_stop) = reason.map(str::to_owned);
    }
}

/// Result of stopping a Bot desktop through the agent's `desktop_stop`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum StopOutcome {
    Stopped,
    AlreadyStopped(String),
    Missing,
}

struct Viewer {
    service: Arc<ComputerService>,
    used: Instant,
}

pub struct DesktopService {
    root: PathBuf,
    prefix: String,
    owner: String,
    runner: Arc<dyn Runner>,
    config: Mutex<DesktopConfig>,
    snapshot: Mutex<Snapshot>,
    desks: Mutex<HashMap<String, Arc<Desk>>>,
    drivers: Mutex<HashMap<(String, String), Arc<ComputerService>>>,
    viewers: Mutex<HashMap<String, Viewer>>,
    pub audit: Audit,
    changed: (async_channel::Sender<()>, async_channel::Receiver<()>),
    previews: PreviewChannel,
    refreshing: AtomicBool,
    cancel_build: AtomicBool,
    building: Mutex<()>,
    closing: AtomicBool,
    ready_wait: Duration,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Ids are hex today; anything else is hashed so it is always a valid, unique
/// container, volume and folder name.
fn slug(id: &str) -> String {
    let safe = !id.is_empty()
        && id.len() <= 48
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if safe {
        id.to_owned()
    } else {
        docker::hex(&Sha256::digest(id))[..24].to_owned()
    }
}

/// One Bot on one desktop: every path and name that goes with it.
#[derive(Clone, Debug)]
pub struct Seat {
    pub target: DesktopTarget,
    pub container: String,
    pub bot: String,
    /// `HOME` inside the desktop; browser profiles and sign-ins live there.
    pub home: String,
    /// The Bot's folder inside the desktop and on this computer.
    pub workdir: String,
    pub host_dir: PathBuf,
}

impl DesktopService {
    pub fn start(root: PathBuf) -> Result<Arc<Self>, String> {
        // An isolated instance (tests, development) keeps its containers apart.
        let prefix = std::env::var("NATIVE_CODE_DOCKER_PREFIX")
            .ok()
            .filter(|prefix| {
                (1..=40).contains(&prefix.len())
                    && prefix.starts_with(|c: char| c.is_ascii_lowercase())
                    && prefix
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            });
        Self::start_with(
            root,
            prefix.as_deref().unwrap_or("native-code"),
            Arc::new(docker::CliRunner::default()),
            READY_WAIT,
        )
    }

    /// `prefix` starts every container and volume name, so tests against a real
    /// engine can never meet the user's desktops.
    pub fn start_with(
        root: PathBuf,
        prefix: &str,
        runner: Arc<dyn Runner>,
        ready_wait: Duration,
    ) -> Result<Arc<Self>, String> {
        std::fs::create_dir_all(&root)
            .map_err(|e| format!("Cannot create the Bot desktops folder: {e}"))?;
        // Docker needs the plain form; Windows' `\\?\` prefix is not a valid mount.
        let root = std::path::absolute(&root).unwrap_or(root);
        let config = std::fs::read(root.join("config.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<DesktopConfig>(&bytes).ok())
            .unwrap_or_default()
            .normalized();
        // The app and the CLI may spell the same folder differently.
        let same = root.canonicalize().unwrap_or_else(|_| root.clone());
        let owner =
            docker::hex(&Sha256::digest(same.to_string_lossy().as_bytes()))[..16].to_owned();
        let service = Arc::new(Self {
            audit: Audit::new(&root),
            root,
            prefix: prefix.to_owned(),
            owner,
            runner,
            config: Mutex::new(config),
            snapshot: Mutex::default(),
            desks: Mutex::default(),
            drivers: Mutex::default(),
            viewers: Mutex::default(),
            changed: async_channel::bounded(1),
            previews: async_channel::bounded(1),
            refreshing: AtomicBool::new(false),
            cancel_build: AtomicBool::new(false),
            building: Mutex::default(),
            closing: AtomicBool::new(false),
            ready_wait,
        });
        let weak = Arc::downgrade(&service);
        thread::Builder::new()
            .name("nc-desktops-idle".into())
            .spawn(move || idle_loop(weak))
            .map_err(|e| e.to_string())?;
        Ok(service)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Wakes one listener when anything shown in [`Self::overview`] changed.
    pub fn subscribe(&self) -> async_channel::Receiver<()> {
        self.changed.1.clone()
    }

    /// Wakes one listener when any Bot's screen has news for the live preview.
    pub fn subscribe_previews(&self) -> async_channel::Receiver<()> {
        self.previews.1.clone()
    }

    /// Every driver Bots used so far, with the desktop it belongs to.
    pub fn drivers(&self) -> Vec<(String, Arc<ComputerService>)> {
        lock(&self.drivers)
            .iter()
            .map(|((name, _), driver)| (name.clone(), driver.clone()))
            .collect()
    }

    fn ping(&self) {
        let _ = self.changed.0.try_send(());
    }

    pub fn config(&self) -> DesktopConfig {
        lock(&self.config).clone()
    }

    pub fn configure(&self, config: DesktopConfig) {
        let config = config.normalized();
        {
            let mut current = lock(&self.config);
            if *current == config {
                return;
            }
            *current = config.clone();
        }
        if let Ok(text) = serde_json::to_vec_pretty(&config) {
            let _ = write_config(&self.root.join("config.json"), &text);
        }
        for driver in lock(&self.drivers).values() {
            driver.configure(driver_config(&config));
        }
        self.ping();
    }

    // ---- names ----

    pub fn container_name(&self, target: DesktopTarget, bot: &str) -> String {
        match target {
            DesktopTarget::Shared => format!("{}-shared-vm", self.prefix),
            _ => format!("{}-bot-{}", self.prefix, slug(bot)),
        }
    }

    pub fn seat(&self, target: DesktopTarget, bot: &str) -> Seat {
        let id = slug(bot);
        let shared = target == DesktopTarget::Shared;
        Seat {
            target,
            container: self.container_name(target, bot),
            bot: bot.to_owned(),
            home: if shared {
                format!("/home/cua/bots/{id}")
            } else {
                "/home/cua".into()
            },
            workdir: format!("/workspace/{id}"),
            host_dir: self
                .root
                .join(if shared { "shared" } else { "private" })
                .join(id),
        }
    }

    pub(super) fn desk(&self, container: &str) -> Arc<Desk> {
        lock(&self.desks)
            .entry(container.to_owned())
            .or_insert_with(|| Arc::new(Desk::new()))
            .clone()
    }

    // ---- state ----

    /// What was last seen, without waiting for Docker.
    pub fn overview(&self) -> Overview {
        let (checked, engine, image, build, containers, error) = {
            let snapshot = lock(&self.snapshot);
            (
                snapshot.at.is_some(),
                snapshot.engine.clone(),
                snapshot.image.clone(),
                snapshot.build.clone(),
                snapshot.containers.clone(),
                snapshot.error.clone(),
            )
        };
        let mut desktops: Vec<DesktopView> = containers
            .into_iter()
            .map(|container| {
                let desk = self.desk(&container.name);
                let shared = container.kind == "shared";
                DesktopView {
                    outdated: container.spec != self.spec_of(&container.kind, &container.bot),
                    shared,
                    sessions: desk.active(),
                    queue: desk.queue.view(),
                    can_view: container.state.is_up() && container.port.is_some(),
                    state: container.state,
                    detail: container.detail,
                    bot: container.bot,
                    name: container.name,
                }
            })
            .collect();
        desktops.sort_by(|a, b| b.shared.cmp(&a.shared).then(a.name.cmp(&b.name)));
        Overview {
            checked,
            engine,
            image,
            build,
            desktops,
            error,
        }
    }

    /// Asks Docker again. Blocking.
    pub fn refresh(&self) -> Overview {
        let engine = docker::probe(self.runner.as_ref());
        let mut error = None;
        let (image, containers) = if engine.state == EngineState::Ready {
            let image = docker::image(self.runner.as_ref(), docker::image_tag());
            let list = docker::list(self.runner.as_ref(), &self.owner);
            error = image.as_ref().err().or(list.as_ref().err()).cloned();
            (image.unwrap_or_default(), list.unwrap_or_default())
        } else {
            (None, Vec::new())
        };
        {
            let mut snapshot = lock(&self.snapshot);
            snapshot.at = Some(Instant::now());
            snapshot.engine = engine;
            snapshot.image = image;
            snapshot.containers = containers;
            snapshot.error = error;
        }
        self.ping();
        self.overview()
    }

    /// Refreshes in the background when what is known is old.
    pub fn refresh_soon(self: &Arc<Self>) {
        let fresh = lock(&self.snapshot)
            .at
            .is_some_and(|at| at.elapsed() < STALE);
        if !fresh {
            self.refresh_now();
        }
    }

    pub fn refresh_now(self: &Arc<Self>) {
        if self.refreshing.swap(true, Ordering::AcqRel) {
            return;
        }
        let service = self.clone();
        let spawned = thread::Builder::new()
            .name("nc-desktops-refresh".into())
            .spawn(move || {
                service.refresh();
                service.refreshing.store(false, Ordering::Release);
            });
        if spawned.is_err() {
            self.refreshing.store(false, Ordering::Release);
        }
    }

    pub fn readiness(&self) -> DockerReadiness {
        let snapshot = lock(&self.snapshot);
        // Stale knowledge must not decide a turn's fallback: treat it as
        // unknown and refresh on the first call that actually needs a desktop.
        if snapshot.at.is_none_or(|at| at.elapsed() >= STALE) {
            return DockerReadiness::Unknown;
        }
        if let Some(problem) = snapshot.engine.problem() {
            return DockerReadiness::Unavailable(problem.into());
        }
        if snapshot.image.is_none() {
            return DockerReadiness::Unavailable(IMAGE_MISSING.into());
        }
        DockerReadiness::Ready
    }

    /// Whether Automatic should send this Bot to the shared desktop.
    pub fn private_full(&self, bot: &str) -> bool {
        let own = self.container_name(DesktopTarget::Private, bot);
        let snapshot = lock(&self.snapshot);
        let running: Vec<&Container> = snapshot
            .containers
            .iter()
            .filter(|c| c.kind == "private" && c.state.is_up())
            .collect();
        running.len() >= self.config().max_private as usize
            && !running.iter().any(|container| container.name == own)
    }

    /// Refreshes Docker now when the cached view is stale or was never read.
    /// Called before choosing a destination or managing power, never by status.
    pub fn refresh_if_stale(&self) {
        let fresh = lock(&self.snapshot)
            .at
            .is_some_and(|at| at.elapsed() < STALE);
        if !fresh {
            self.refresh();
        }
    }

    /// Number of private containers currently up, from the cached snapshot.
    pub(super) fn running_private(&self) -> usize {
        lock(&self.snapshot)
            .containers
            .iter()
            .filter(|container| container.kind == "private" && container.state.is_up())
            .count()
    }

    // ---- image ----

    /// Builds the desktop image. Blocking and long; progress shows in
    /// [`Self::overview`].
    pub fn build_image(&self, line: &(dyn Fn(&str) + Sync)) -> Result<(), String> {
        let Ok(_one) = self.building.try_lock() else {
            return Err("The desktop image is already being built.".into());
        };
        self.cancel_build.store(false, Ordering::Release);
        let set = |build: BuildState| {
            lock(&self.snapshot).build = build;
            self.ping();
        };
        set(BuildState::Building {
            step: "Starting".into(),
            detail: String::new(),
        });
        let last = Mutex::new((Instant::now(), String::new(), String::new()));
        let result = (|| {
            let engine = docker::probe(self.runner.as_ref());
            if let Some(problem) = engine.problem() {
                return Err(problem.to_owned());
            }
            let context = docker::write_context(&self.root)?;
            let path = context.path().to_string_lossy().into_owned();
            let args = docker::build_args(docker::image_tag(), &path);
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let done = self.runner.stream(
                &args,
                Duration::from_secs(45 * 60),
                &self.cancel_build,
                &|text| {
                    line(text);
                    let (step, detail) = build_line(text);
                    let mut last = lock(&last);
                    if let Some(step) = step {
                        last.1 = step;
                    }
                    if !detail.is_empty() {
                        last.2 = detail;
                    }
                    // Layer downloads print many lines a second.
                    if last.0.elapsed() > Duration::from_millis(250) {
                        last.0 = Instant::now();
                        set(BuildState::Building {
                            step: last.1.clone(),
                            detail: last.2.clone(),
                        });
                    }
                },
            )?;
            if done {
                Ok(())
            } else {
                Err(format!(
                    "The desktop image did not build: {}",
                    lock(&last).2
                ))
            }
        })();
        set(match &result {
            Err(error) if !self.cancel_build.load(Ordering::Acquire) => {
                BuildState::Failed(error.clone())
            }
            _ => BuildState::Idle,
        });
        self.refresh();
        result
    }

    pub fn cancel_build(&self) {
        self.cancel_build.store(true, Ordering::Release);
    }

    // ---- containers ----

    fn spec_of(&self, kind: &str, bot: &str) -> String {
        let config = self.config();
        let text = format!(
            "{SPEC_FORMAT}|{}|{kind}|{}|{}|{}|{}",
            docker::image_tag(),
            slug(bot),
            config.cpus,
            config.memory_mb,
            self.root.display()
        );
        docker::hex(&Sha256::digest(text))[..16].to_owned()
    }

    fn create(&self, seat: &Seat) -> Result<(), String> {
        let shared = seat.target == DesktopTarget::Shared;
        let kind = seat.target.id();
        let bot = if shared { "" } else { seat.bot.as_str() };
        let config = self.config();
        let (source, mounted) = if shared {
            (self.root.join("shared"), "/workspace".to_owned())
        } else {
            (seat.host_dir.clone(), seat.workdir.clone())
        };
        std::fs::create_dir_all(&source)
            .map_err(|e| format!("Cannot create {}: {e}", source.display()))?;
        open_to_desktop_user(&source);
        let source = source.to_string_lossy();
        let labels = [
            (docker::LABEL_DESKTOP, "1".to_owned()),
            (docker::LABEL_OWNER, self.owner.clone()),
            (docker::LABEL_KIND, kind.to_owned()),
            (docker::LABEL_BOT, bot.to_owned()),
            (docker::LABEL_SPEC, self.spec_of(kind, bot)),
        ]
        .map(|(key, value)| format!("{key}={value}"));
        let memory = format!("{}m", config.memory_mb);
        let cpus = config.cpus.to_string();
        let volume = format!("{}-home", seat.container);
        let home = docker::mount(&[("type", "volume"), ("src", &volume), ("dst", "/home/cua")]);
        let work = docker::mount(&[("type", "bind"), ("src", &source), ("dst", &mounted)]);
        let mut args = vec![
            "run",
            "-d",
            "--name",
            &seat.container,
            "--hostname",
            "desktop",
            // Its init only needs to become the desktop user.
            "--cap-drop",
            "ALL",
            "--cap-add",
            "SETUID",
            "--cap-add",
            "SETGID",
            "--security-opt",
            "no-new-privileges",
            "--memory",
            &memory,
            "--memory-swap",
            &memory,
            "--cpus",
            &cpus,
            "--pids-limit",
            "2048",
            "--shm-size",
            "512m",
            "--restart",
            "on-failure:3",
            "--log-opt",
            "max-size=5m",
            "--log-opt",
            "max-file=2",
            // The viewer never listens beyond this computer.
            "-p",
            "127.0.0.1::6901",
            "-e",
            "VNC_PW",
            "--mount",
            &home,
            "--mount",
            &work,
        ];
        for label in &labels {
            args.extend(["--label", label.as_str()]);
        }
        args.push(docker::image_tag());
        // VNC only looks at the first eight characters. Passed through the
        // environment so it never shows in this computer's process list.
        let password = docker::hex(&rand::random::<[u8; 4]>());
        docker::checked(
            self.runner.as_ref(),
            &args,
            &[("VNC_PW", &password)],
            Duration::from_secs(60),
        )
        .map(|_| ())
        .map_err(|e| {
            // `run` leaves the container behind when only the start failed.
            self.discard(&seat.container);
            format!("Cannot create the desktop: {e}")
        })
    }

    /// The container, only if this app instance created it.
    fn owned(&self, name: &str) -> Result<Option<Container>, String> {
        match docker::inspect(self.runner.as_ref(), name)? {
            Some(container) if container.owner != self.owner => Err(format!(
                "A container named {name} already exists and does not belong to this copy of Native Code. Rename or remove it yourself; Native Code will not touch it."
            )),
            other => Ok(other),
        }
    }

    fn discard(&self, name: &str) {
        if matches!(self.owned(name), Ok(Some(_))) {
            let _ = self
                .runner
                .run(&["rm", "-f", name], &[], Duration::from_secs(30));
        }
    }

    /// Brings a desktop up and waits until it can be used. Blocking.
    pub fn ensure(&self, target: DesktopTarget, bot: &str) -> Result<Seat, String> {
        self.ensure_for(target, bot, None)
    }

    /// `session` is the turn asking, already attached: only other turns keep an
    /// outdated desktop from being recreated.
    pub(super) fn ensure_for(
        &self,
        target: DesktopTarget,
        bot: &str,
        session: Option<i64>,
    ) -> Result<Seat, String> {
        if target == DesktopTarget::Host {
            return Err("This PC is not a Bot desktop.".into());
        }
        if self.closing.load(Ordering::Acquire) {
            return Err("Native Code is closing.".into());
        }
        let seat = self.seat(target, bot);
        let desk = self.desk(&seat.container);
        let _one = lock(&desk.operation);
        desk.touch();
        let mut current = match self.owned(&seat.container) {
            Ok(current) => current,
            Err(error) => {
                // Say what is wrong with Docker rather than how the command failed.
                let engine = docker::probe(self.runner.as_ref());
                let problem = engine.problem().map(str::to_owned);
                if problem.is_some() {
                    lock(&self.snapshot).engine = engine;
                    self.ping();
                }
                return Err(problem.unwrap_or(error));
            }
        };
        let kind = target.id();
        let bot_label = if target == DesktopTarget::Shared {
            ""
        } else {
            bot
        };
        let healthy = current
            .as_ref()
            .is_some_and(|c| c.state == ContainerState::Running);
        let outdated = current
            .as_ref()
            .is_some_and(|c| c.spec != self.spec_of(kind, bot_label));
        let in_use = lock(&desk.sessions).keys().any(|id| Some(*id) != session);
        if healthy && (!outdated || in_use) {
            return Ok(seat);
        }
        if docker::image(self.runner.as_ref(), docker::image_tag())?.is_none() {
            if healthy {
                return Ok(seat);
            }
            return Err(IMAGE_MISSING.into());
        }
        if outdated && !in_use {
            // Its files and sign-ins live in the volume and the bind mount.
            self.stop_drivers(&seat.container);
            docker::checked(
                self.runner.as_ref(),
                &["rm", "-f", &seat.container],
                &[],
                Duration::from_secs(30),
            )?;
            current = None;
        }
        match current.as_ref().map(|c| c.state) {
            None => {
                desk.inherited.store(false, Ordering::Release);
                self.create(&seat)?;
            }
            Some(ContainerState::Stopped) => {
                desk.inherited.store(false, Ordering::Release);
                docker::checked(
                    self.runner.as_ref(),
                    &["start", &seat.container],
                    &[],
                    Duration::from_secs(40),
                )
                .map_err(|e| format!("Cannot start the desktop: {e}"))?;
                desk.set_stop_reason(None);
            }
            Some(ContainerState::Unhealthy | ContainerState::Other) => {
                self.stop_drivers(&seat.container);
                desk.inherited.store(false, Ordering::Release);
                docker::checked(
                    self.runner.as_ref(),
                    &["restart", "-t", "5", &seat.container],
                    &[],
                    Duration::from_secs(60),
                )
                .map_err(|e| format!("Cannot restart the desktop: {e}"))?;
            }
            Some(_) => {}
        }
        let result = self.wait_ready(&seat.container);
        if result.is_ok() {
            desk.set_stop_reason(None);
        }
        self.refresh();
        result.map(|()| seat)
    }

    fn wait_ready(&self, name: &str) -> Result<(), String> {
        let deadline = Instant::now() + self.ready_wait;
        loop {
            match self.owned(name)? {
                Some(c) if c.state == ContainerState::Running => return Ok(()),
                Some(c) if matches!(c.state, ContainerState::Stopped | ContainerState::Other) => {
                    let reason = if c.detail.is_empty() {
                        self.logs(name)
                    } else {
                        c.detail
                    };
                    return Err(format!("The desktop stopped while starting. {reason}"));
                }
                None => return Err("The desktop was removed while it started.".into()),
                _ => {}
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "The desktop did not become ready within {}s. Restart it from Settings → Bot desktops.",
                    self.ready_wait.as_secs()
                ));
            }
            thread::sleep(Duration::from_millis(400));
        }
    }

    fn logs(&self, name: &str) -> String {
        self.runner
            .run(&["logs", "--tail", "5", name], &[], Duration::from_secs(5))
            .map(|output| docker::error_line(&output))
            .unwrap_or_default()
    }

    /// Runs one management command on a desktop this app created. The caller
    /// holds `desk.operation`.
    fn manage_locked(
        &self,
        desk: &Desk,
        name: &str,
        args: &[&str],
        what: &str,
    ) -> Result<(), String> {
        if self.owned(name)?.is_none() {
            return Err("That desktop does not exist.".into());
        }
        self.stop_drivers(name);
        desk.inherited.store(false, Ordering::Release);
        docker::checked(self.runner.as_ref(), args, &[], Duration::from_secs(60))
            .map(|_| ())
            .map_err(|e| format!("Cannot {what} the desktop: {e}"))
    }

    /// Runs one management command on a desktop this app created.
    fn manage(&self, name: &str, args: &[&str], what: &str) -> Result<(), String> {
        let desk = self.desk(name);
        let _one = lock(&desk.operation);
        self.manage_locked(&desk, name, args, what)
    }

    pub fn stop(&self, name: &str) -> Result<(), String> {
        self.stop_with_reason(name, "stopped on request")
    }

    fn stop_with_reason(&self, name: &str, reason: &str) -> Result<(), String> {
        let result = self.manage(name, &["stop", "-t", "5", name], "stop");
        if result.is_ok() {
            self.desk(name).set_stop_reason(Some(reason));
        }
        self.refresh();
        result
    }

    /// Stops the turn's Bot desktop if nobody else is using it. Keeps all data
    /// (browser profile volume and Bot folder); ownership is enforced.
    pub(super) fn stop_for_turn(&self, seat: &Seat, session: i64) -> Result<StopOutcome, String> {
        let desk = self.desk(&seat.container);
        let _one = lock(&desk.operation);
        let others = desk.others_using(session);
        if !others.is_empty() {
            return Err(format!(
                "Cannot stop {}: it is in use by {}. Nothing was stopped.",
                seat.target.label(),
                others.join(", ")
            ));
        }
        let Some(container) = self.owned(&seat.container)? else {
            return Ok(StopOutcome::Missing);
        };
        if !container.state.is_up() {
            return Ok(StopOutcome::AlreadyStopped(container.detail));
        }
        self.manage_locked(
            &desk,
            &seat.container,
            &["stop", "-t", "5", &seat.container],
            "stop",
        )?;
        desk.set_stop_reason(Some("stopped with desktop_stop"));
        self.refresh();
        Ok(StopOutcome::Stopped)
    }

    /// Restarts the turn's Bot desktop if nobody else is using it. Keeps data
    /// and enforces ownership; fails when the container does not exist yet.
    pub(super) fn restart_for_turn(&self, seat: &Seat, session: i64) -> Result<(), String> {
        let desk = self.desk(&seat.container);
        let _one = lock(&desk.operation);
        let others = desk.others_using(session);
        if !others.is_empty() {
            return Err(format!(
                "Cannot restart {}: it is in use by {}. Nothing was restarted.",
                seat.target.label(),
                others.join(", ")
            ));
        }
        if self.owned(&seat.container)?.is_none() {
            return Err(format!(
                "The {} does not exist yet; use desktop_start first.",
                seat.target.label()
            ));
        }
        self.manage_locked(
            &desk,
            &seat.container,
            &["restart", "-t", "5", &seat.container],
            "restart",
        )?;
        self.wait_ready(&seat.container)?;
        desk.touch();
        desk.set_stop_reason(None);
        self.refresh();
        Ok(())
    }

    pub fn restart(&self, name: &str) -> Result<(), String> {
        let result = self
            .manage(name, &["restart", "-t", "5", name], "restart")
            .and_then(|()| self.wait_ready(name));
        self.desk(name).touch();
        if result.is_ok() {
            self.desk(name).set_stop_reason(None);
        }
        self.refresh();
        result
    }

    /// Deletes the container and its home (browser profile, sign-ins, installed
    /// apps). The Bot's folder on this computer is kept.
    pub fn remove(&self, name: &str) -> Result<(), String> {
        let result = self
            .manage(name, &["rm", "-f", name], "remove")
            .and_then(|()| {
                let volume = format!("{name}-home");
                docker::checked(
                    self.runner.as_ref(),
                    &["volume", "rm", "-f", &volume],
                    &[],
                    Duration::from_secs(30),
                )
                .map(|_| ())
                .map_err(|e| format!("The desktop is gone but its saved data is not: {e}"))
            });
        self.refresh();
        result
    }

    /// Removes images of earlier versions of this app that no container uses.
    pub fn remove_old_images(&self) -> Result<usize, String> {
        let filter = format!("label={}", docker::LABEL_IMAGE);
        let listed = docker::checked(
            self.runner.as_ref(),
            &[
                "image",
                "ls",
                "--filter",
                &filter,
                "--format",
                "{{.Repository}}:{{.Tag}}",
            ],
            &[],
            Duration::from_secs(10),
        )?;
        let own = format!("{}:", docker::IMAGE_REPOSITORY);
        let mut removed = 0;
        for tag in listed.split_whitespace() {
            if tag.starts_with(&own) && tag != docker::image_tag() {
                // Without -f Docker keeps an image some container still needs.
                let output =
                    self.runner
                        .run(&["image", "rm", tag], &[], Duration::from_secs(60))?;
                removed += usize::from(output.success);
            }
        }
        self.refresh();
        Ok(removed)
    }

    /// The desktop in a browser on this computer. The password sits in the
    /// fragment, which browsers never send anywhere. Do not log it.
    pub fn viewer_url(&self, name: &str) -> Result<String, String> {
        let container = self.owned(name)?.ok_or("That desktop does not exist.")?;
        let port = container
            .port
            .filter(|_| container.state.is_up())
            .ok_or("That desktop is not running.")?;
        self.desk(name).touch();
        Ok(format!(
            "http://127.0.0.1:{port}/vnc.html?autoconnect=true&resize=scale&reconnect=true#password={}",
            container.password
        ))
    }

    // ---- drivers ----

    /// The driver of one Bot on one desktop. Bots sharing a desktop have one
    /// each, with a home of their own.
    pub fn driver(&self, seat: &Seat, title: &str) -> Result<Arc<ComputerService>, String> {
        let key = (seat.container.clone(), seat.bot.clone());
        if let Some(driver) = lock(&self.drivers).get(&key) {
            return Ok(driver.clone());
        }
        let driver = self.new_driver(seat, title, self.previews.clone())?;
        Ok(lock(&self.drivers).entry(key).or_insert(driver).clone())
    }

    /// The driver a Bot already has, to show its screen.
    pub fn existing_driver(&self, container: &str, bot: &str) -> Option<Arc<ComputerService>> {
        lock(&self.drivers)
            .get(&(container.to_owned(), bot.to_owned()))
            .cloned()
    }

    fn new_driver(
        &self,
        seat: &Seat,
        title: &str,
        previews: PreviewChannel,
    ) -> Result<Arc<ComputerService>, String> {
        let args: Vec<String> = [
            "exec",
            "-i",
            "-u",
            docker::DESKTOP_USER,
            &seat.container,
            docker::DRIVER_ENTRY,
            &seat.home,
            &seat.workdir,
        ]
        .map(str::to_owned)
        .into();
        let (program, args) = self.runner.interactive(args).ok_or(docker::NOT_INSTALLED)?;
        let driver = ComputerService::start_remote(
            self.root.join("captures").join(&seat.container),
            RemoteDriver {
                program,
                args,
                title: title.to_owned(),
            },
            previews,
        )?;
        driver.configure(driver_config(&self.config()));
        Ok(Arc::new(driver))
    }

    /// Ends every driver on a desktop, before it stops or changes hands.
    fn stop_drivers(&self, container: &str) {
        let drivers: Vec<_> = lock(&self.drivers)
            .iter()
            .filter(|((name, _), _)| name == container)
            .map(|(_, driver)| driver.clone())
            .collect();
        for driver in drivers {
            driver.stop_runtime(None);
        }
        let viewer = lock(&self.viewers).remove(container);
        if let Some(viewer) = viewer {
            viewer.service.shutdown();
        }
    }

    /// Clears the shared screen for the next Bot. The caller holds the queue.
    pub(super) fn hand_over(&self, seat: &Seat, previous: Option<&str>) -> Result<(), String> {
        if let Some(driver) = previous.and_then(|bot| self.existing_driver(&seat.container, bot)) {
            driver.stop_runtime(None);
        }
        if !self.config().reset_between_bots {
            return Ok(());
        }
        docker::checked(
            self.runner.as_ref(),
            &[
                "exec",
                "-u",
                docker::DESKTOP_USER,
                &seat.container,
                docker::HANDOFF_ENTRY,
            ],
            &[],
            Duration::from_secs(20),
        )
        .map(|_| ())
        .map_err(|e| format!("The shared desktop could not be cleared for this Bot: {e}"))
    }

    /// Creates the Bot's folders inside the desktop. Needed on the shared one,
    /// where they are not mounts of their own.
    pub(super) fn prepare_seat(&self, seat: &Seat) -> Result<(), String> {
        docker::checked(
            self.runner.as_ref(),
            &[
                "exec",
                "-u",
                docker::DESKTOP_USER,
                &seat.container,
                "mkdir",
                "-p",
                &seat.home,
                &seat.workdir,
            ],
            &[],
            Duration::from_secs(15),
        )
        .map(|_| ())
        .map_err(|e| format!("Cannot prepare the Bot's folder: {e}"))
    }

    /// Runs a shell command inside the desktop, without its screen.
    pub(super) fn exec(
        &self,
        seat: &Seat,
        command: &str,
        seconds: u64,
        background: bool,
    ) -> Result<docker::Output, String> {
        self.desk(&seat.container).touch();
        let home = format!("HOME={}", seat.home);
        let limit = seconds.to_string();
        let mut args = vec![
            "exec",
            "-u",
            docker::DESKTOP_USER,
            "-w",
            &seat.workdir,
            "-e",
            &home,
        ];
        if background {
            args.push("-d");
        }
        args.push(&seat.container);
        if !background {
            // Ending the Docker client would leave the command running inside.
            args.extend(["timeout", "-k", "5", &limit]);
        }
        args.extend(["bash", "-lc", command]);
        let result = self
            .runner
            .run(&args, &[], Duration::from_secs(seconds + 15));
        self.desk(&seat.container).touch();
        result
    }

    // ---- turns ----

    pub(super) fn attach(&self, container: &str, session: i64, label: &str) {
        let desk = self.desk(container);
        lock(&desk.sessions).insert(session, label.to_owned());
        desk.touch();
        self.ping();
    }

    pub(super) fn detach(&self, container: &str, session: i64) {
        let desk = self.desk(container);
        desk.queue.release(session);
        lock(&desk.sessions).remove(&session);
        desk.touch();
        self.ping();
    }

    /// What this process knows about a container without calling Docker.
    pub(super) fn cached_state(&self, name: &str) -> Option<Container> {
        lock(&self.snapshot)
            .containers
            .iter()
            .find(|container| container.name == name)
            .cloned()
    }

    pub(super) fn last_used_secs(&self, name: &str) -> Option<u64> {
        self.desk(name).last_used_secs()
    }

    pub(super) fn stop_reason(&self, name: &str) -> Option<String> {
        self.desk(name).stop_reason()
    }

    /// One picture of a running desktop for the Bot's card. Never starts one.
    pub fn thumbnail(&self, name: &str) -> Result<PreviewFrame, String> {
        let container = self.owned(name)?.ok_or("That desktop does not exist.")?;
        if container.state != ContainerState::Running {
            return Err("That desktop is not running.".into());
        }
        let existing = lock(&self.viewers).get_mut(name).map(|viewer| {
            viewer.used = Instant::now();
            viewer.service.clone()
        });
        let service = match existing {
            Some(service) => service,
            None => {
                let seat = Seat {
                    target: DesktopTarget::Private,
                    container: name.to_owned(),
                    bot: String::new(),
                    home: "/home/cua/.native-code-viewer".into(),
                    workdir: "/workspace".into(),
                    host_dir: PathBuf::new(),
                };
                let service = self.new_driver(&seat, "Desktop", async_channel::bounded(1))?;
                lock(&self.viewers).insert(
                    name.to_owned(),
                    Viewer {
                        service: service.clone(),
                        used: Instant::now(),
                    },
                );
                service
            }
        };
        service.capture_desktop(720)
    }

    // ---- lifetime ----

    /// Stops desktops nobody used for the configured time. Returns their names.
    pub fn stop_idle(&self) -> Vec<String> {
        let unused: Vec<Viewer> = {
            let mut viewers = lock(&self.viewers);
            let names: Vec<String> = viewers
                .iter()
                .filter(|(_, viewer)| viewer.used.elapsed() > Duration::from_secs(20))
                .map(|(name, _)| name.clone())
                .collect();
            names
                .iter()
                .filter_map(|name| viewers.remove(name))
                .collect()
        };
        for viewer in unused {
            viewer.service.shutdown();
        }
        let minutes = self.config().idle_minutes;
        if minutes == 0 {
            return Vec::new();
        }
        self.stop_unused_for(Duration::from_secs(u64::from(minutes) * 60))
    }

    pub(super) fn stop_unused_for(&self, limit: Duration) -> Vec<String> {
        let up: Vec<String> = lock(&self.snapshot)
            .containers
            .iter()
            .filter(|container| container.state.is_up())
            .map(|container| container.name.clone())
            .collect();
        let reason = format!(
            "stopped after {} min without use",
            (limit.as_secs() / 60).max(1)
        );
        up.into_iter()
            .filter(|name| {
                let desk = self.desk(name);
                let idle = lock(&desk.used).elapsed() >= limit;
                desk.active() == 0 && idle && self.stop_with_reason(name, &reason).is_ok()
            })
            .collect()
    }

    /// App quit: ends the drivers and lets Docker stop the desktops on its own.
    pub fn shutdown(&self) {
        if self.closing.swap(true, Ordering::AcqRel) {
            return;
        }
        self.cancel_build();
        for (_, driver) in lock(&self.drivers).drain() {
            driver.shutdown();
        }
        for (_, viewer) in lock(&self.viewers).drain() {
            viewer.service.shutdown();
        }
        let up: Vec<String> = lock(&self.snapshot)
            .containers
            .iter()
            .filter(|container| container.state.is_up())
            .map(|container| container.name.clone())
            .collect();
        if !up.is_empty() {
            for name in &up {
                self.desk(name).set_stop_reason(Some("Native Code closed"));
            }
            let mut args = vec!["stop", "-t", "5"];
            args.extend(up.iter().map(String::as_str));
            self.runner.detach(&args);
        }
    }
}

pub const IMAGE_MISSING: &str =
    "The Bot desktop image is not on this computer yet. Download it in Settings → Bot desktops.";

fn driver_config(config: &DesktopConfig) -> ComputerConfig {
    ComputerConfig {
        // Sessions switch it on; outside them nothing keeps running.
        enabled: false,
        permission_mode: "standard".into(),
        background_only: !config.full_input,
        preview: config.preview,
    }
}

/// The desktop user has its own numeric id, which on Linux may not be the
/// user's. The parent folder stays private to the user.
fn open_to_desktop_user(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o777));
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// BuildKit's plain output: `#7 [2/4] RUN …` names a step, `#7 12.3 text` is
/// what it prints.
fn build_line(text: &str) -> (Option<String>, String) {
    let text = text.trim();
    let rest = match text.strip_prefix('#').and_then(|t| t.split_once(' ')) {
        Some((number, rest)) if number.bytes().all(|b| b.is_ascii_digit()) => rest.trim(),
        _ => text,
    };
    let clip = |text: &str| text.chars().take(160).collect::<String>();
    if let Some((step, _)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
        let label = match step.split_whitespace().last().unwrap_or(step) {
            "1/4" => "Downloading the base desktop",
            "2/4" => "Adding the driver",
            "3/4" | "4/4" => "Finishing",
            _ => return (None, String::new()),
        };
        return (Some(label.into()), String::new());
    }
    let detail = match rest.split_once(' ') {
        Some((seconds, detail)) if seconds.parse::<f32>().is_ok() => detail,
        _ => rest,
    };
    (None, clip(detail))
}

fn idle_loop(service: Weak<DesktopService>) {
    let mut ticks = 0u32;
    loop {
        thread::sleep(Duration::from_secs(5));
        let Some(service) = service.upgrade() else {
            return;
        };
        if service.closing.load(Ordering::Acquire) {
            return;
        }
        ticks += 1;
        if ticks.is_multiple_of(4) {
            service.stop_idle();
        }
    }
}

fn write_config(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let parent = path.parent().ok_or("No folder for the settings")?;
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    file.write_all(bytes).map_err(|e| e.to_string())?;
    file.persist(path).map(|_| ()).map_err(|e| e.to_string())
}
