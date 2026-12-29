//! Owns every session on this machine. A command is accepted once it is
//! stored, so a desktop may repeat one whose reply it never saw; the turn it
//! starts belongs to the host and keeps going when the desktop leaves.
use crate::{
    attachments,
    command::{self, Command, Envelope, Intent, Reply, Send},
    home::Home,
    policy::Policy,
    proxy::Hub,
    store::{Changes, Receipt, Session, Status, Store},
    turn::{self, Job},
};
use native_code_core::{
    agent::{Control, Decision, Question},
    follow_up,
    provider::{self, Event, Kind, Request},
    store::Store as Desktop,
    time::now_ms,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

pub const NEW_TITLE: &str = "New remote session";

pub type Emit<'a> = &'a mut dyn FnMut(Vec<Event>) -> Result<(), String>;

/// The agents installed on this machine.
pub trait Agents: std::marker::Send + Sync {
    fn resolve(&self, kind: Kind) -> Option<PathBuf>;
    fn run(
        &self,
        request: Request,
        cancel: Arc<AtomicBool>,
        controls: Option<mpsc::Receiver<Control>>,
        emit: Emit,
    ) -> Result<(), String>;
    fn compact(&self, request: Request, cancel: Arc<AtomicBool>, emit: Emit) -> Result<(), String>;
    fn title(&self, kind: Kind, cwd: &Path, prompt: &str) -> Option<String>;
    fn models(&self, kind: Kind) -> Result<Vec<native_code_core::catalog::Model>, String>;
}

pub struct Installed;

impl Agents for Installed {
    fn resolve(&self, kind: Kind) -> Option<PathBuf> {
        provider::resolve(kind)
    }
    fn run(
        &self,
        request: Request,
        cancel: Arc<AtomicBool>,
        controls: Option<mpsc::Receiver<Control>>,
        emit: Emit,
    ) -> Result<(), String> {
        provider::run_with_controls(request, cancel, controls, emit)
    }
    fn compact(&self, request: Request, cancel: Arc<AtomicBool>, emit: Emit) -> Result<(), String> {
        provider::compact(request, cancel, emit)
    }
    fn title(&self, kind: Kind, cwd: &Path, prompt: &str) -> Option<String> {
        native_code_core::session_title::generate(kind, cwd, prompt, Default::default())
            .map(|generated| generated.title)
    }
    fn models(&self, kind: Kind) -> Result<Vec<native_code_core::catalog::Model>, String> {
        native_code_core::catalog::models(kind)
    }
}

/// A running turn, as commands see it.
pub(crate) struct Active {
    pub device: String,
    pub cancel: Arc<AtomicBool>,
    pub controls: mpsc::Sender<Control>,
    pub approvals: HashMap<i64, String>,
    pub questions: Vec<(i64, Question)>,
    pub next_request: i64,
    pub app: Option<crate::tools::AppAccess>,
}

pub struct Engine {
    store: Mutex<Store>,
    pub home: Home,
    pub agents: Arc<dyn Agents>,
    pub proxy: Hub,
    active: Mutex<HashMap<String, Active>>,
    switching: Mutex<HashSet<String>>,
    pub(crate) closing: AtomicBool,
    pub(crate) app: OnceLock<native_code_core::bot::bridge::Server>,
}

fn unpoison<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

impl Engine {
    pub fn start(home: Home, agents: Arc<dyn Agents>) -> Result<Arc<Self>, String> {
        let store = Store::open(&home.database())?;
        if let Some(legacy) = home.legacy_database()
            && let Err(error) = store.adopt_legacy(&legacy)
        {
            crate::log::write(&format!(
                "Projects of the previous host were not imported: {error}"
            ));
        }
        // Whatever a provider did before the host went away cannot be known, so
        // a turn is never repeated on its own.
        for mut session in store.sessions(None)? {
            if session.status == Status::Running {
                turn::interrupt(
                    &store,
                    &mut session,
                    "The host restarted and this turn was interrupted. Check its work before continuing.",
                )?;
            }
        }
        Policy::load(&store)?.apply();
        let engine = Arc::new(Self {
            store: Mutex::new(store),
            home,
            agents,
            proxy: Hub::default(),
            active: Mutex::default(),
            switching: Mutex::default(),
            closing: AtomicBool::new(false),
            app: OnceLock::new(),
        });
        let (app, calls) = native_code_core::bot::bridge::Server::start()?;
        let _ = engine.app.set(app);
        crate::tools::serve_app(Arc::downgrade(&engine), calls);
        Ok(engine)
    }

    pub fn store(&self) -> MutexGuard<'_, Store> {
        unpoison(&self.store)
    }

    pub(crate) fn active(&self) -> MutexGuard<'_, HashMap<String, Active>> {
        unpoison(&self.active)
    }

    pub fn busy(&self) -> bool {
        !self.active().is_empty()
    }

    pub fn open_project(&self, path: &str) -> Result<crate::store::Project, String> {
        let path = Path::new(path);
        if !path.is_absolute() {
            return Err("Choose an absolute directory path on the host".into());
        }
        let cwd = canonical(path)?;
        if !cwd.is_dir() {
            return Err("Project path is not a directory".into());
        }
        let name = cwd.file_name().unwrap_or(cwd.as_os_str());
        self.store()
            .add_project(&cwd.to_string_lossy(), &name.to_string_lossy(), None)
    }

    /// The Bot's own folder on this machine, created on first use.
    pub fn open_bot(&self, id: &str, name: &str) -> Result<crate::store::Project, String> {
        let store = self.store();
        self.allow_bots(&store)?;
        let workspace = native_code_core::bot::ensure_workspace(&self.home.bots, id)?;
        let cwd = canonical(&workspace)?;
        let name = if name.trim().is_empty() {
            "Bot"
        } else {
            name.trim()
        };
        let project = store.add_project(&cwd.to_string_lossy(), name, Some(id))?;
        store.audit("bot.open", &json!({"bot":id}))?;
        Ok(project)
    }

    fn allow_bots(&self, store: &Store) -> Result<Policy, String> {
        let policy = Policy::load(store)?;
        if policy.bots {
            Ok(policy)
        } else {
            Err("Bots are not allowed on this machine. Allow them in Settings → Connections, or run native-code-host allow bots on it.".into())
        }
    }

    /// Runs a branch change while no session of the project is working.
    pub fn with_idle_project<T>(
        &self,
        project: &str,
        run: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        struct Release<'a>(&'a Engine, &'a str);
        impl Drop for Release<'_> {
            fn drop(&mut self) {
                unpoison(&self.0.switching).remove(self.1);
            }
        }
        {
            let store = self.store();
            let running = store
                .sessions(Some(project))?
                .iter()
                .any(|session| session.status == Status::Running);
            if running {
                return Err("Wait for running host sessions before switching branches".into());
            }
            if !unpoison(&self.switching).insert(project.into()) {
                return Err("A branch switch is already in progress".into());
            }
        }
        let _release = Release(self, project);
        run()
    }

    /// Accepts a command from a paired device. The receipt means it is saved.
    pub fn command(self: &Arc<Self>, device: &str, raw: &Value) -> Result<Receipt, String> {
        if self.closing.load(Ordering::Acquire) {
            return Err("Host is stopping".into());
        }
        let Envelope {
            id,
            session,
            command,
        } = command::parse(raw)?;
        let signature: String = Sha256::digest(raw.to_string().as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let store = self.store();
        if let Some(receipt) = store.receipt(&id, &signature)? {
            return Ok(receipt);
        }
        let mut effect = Effect::None;
        let receipt = store.transaction(|_| {
            let session = match command {
                Command::Create {
                    project,
                    worktree,
                    harness,
                    configuration,
                    bot,
                    title,
                } => {
                    let project = store.project(&project)?;
                    self.check_switching(&project.id)?;
                    if let Some(bot) = &bot {
                        self.allow_bots(&store)?;
                        store.audit("bot.session", &json!({"bot":bot,"device":device}))?;
                    }
                    let cwd = crate::workspace::working_copy(&project.cwd, worktree.as_deref())?;
                    let now = now_ms();
                    let mut session = Session {
                        project_id: project.id,
                        created_at: now,
                        updated_at: now,
                        bot,
                        ..Default::default()
                    };
                    let chat = &mut session.session;
                    chat.id = uuid::Uuid::new_v4().to_string();
                    chat.worktree_cwd = (cwd != project.cwd).then(|| cwd.clone());
                    chat.cwd = cwd;
                    chat.harness = harness.id().into();
                    session.private.placeholder_title = title.is_none();
                    chat.title = title.unwrap_or_else(|| NEW_TITLE.into());
                    configure(&mut session, configuration);
                    store.save(&mut session, Changes::default())?;
                    session
                }
                command => {
                    let mut current = store.session(&session)?;
                    effect = self.apply(&store, device, &id, &mut current, command)?;
                    current
                }
            };
            let receipt = Receipt {
                command_id: id.clone(),
                session_id: session.session.id.clone(),
                revision: session.revision,
            };
            store.record_receipt(&signature, &receipt)?;
            Ok(receipt)
        })?;
        match effect {
            Effect::None => {}
            Effect::Start(start) => self.launch(start.0, start.1),
            Effect::Cancel => {
                if let Some(active) = self.active().get(&receipt.session_id) {
                    active.cancel.store(true, Ordering::Release);
                }
            }
            Effect::Control(control) => {
                if let Some(active) = self.active().get(&receipt.session_id) {
                    let _ = active.controls.send(control);
                }
            }
        }
        Ok(receipt)
    }

    fn check_switching(&self, project: &str) -> Result<(), String> {
        if unpoison(&self.switching).contains(project) {
            return Err("Wait for the branch switch to finish".into());
        }
        Ok(())
    }

    fn apply(
        &self,
        store: &Store,
        device: &str,
        id: &str,
        session: &mut Session,
        command: Command,
    ) -> Result<Effect, String> {
        let running = session.status == Status::Running;
        let files = |files: &[attachments::Reference]| {
            attachments::resolve(&self.home.attachments(), files)
        };
        match command {
            Command::Create { .. } => unreachable!("handled by the caller"),
            Command::Configure(configuration) => {
                if running {
                    return Err("Wait for the current turn before changing settings".into());
                }
                configure(session, configuration);
                store.save(session, Changes::default())?;
                Ok(Effect::None)
            }
            Command::Draft { text, attachments } => {
                if running || session.private.draft {
                    return Err("This session cannot save another draft right now".into());
                }
                let block = json!({"id":id,"role":"user","text":text,"draft":true,"attachments":files(&attachments)?});
                if session.private.placeholder_title {
                    session.session.title = title(&text);
                }
                session.private.draft = true;
                store.save(session, Changes::put(&block))?;
                Ok(Effect::None)
            }
            Command::RemoveDraft(draft) => {
                store
                    .block(&session.session.id, &draft)?
                    .filter(|block| block["draft"] == true)
                    .ok_or("Draft not found")?;
                session.private.draft = false;
                store.save(
                    session,
                    Changes {
                        remove: vec![draft],
                        ..Default::default()
                    },
                )?;
                Ok(Effect::None)
            }
            Command::Post(rows) => {
                bots_only(session)?;
                let blocks = Desktop::merge_remote_rows(Vec::new(), 0, &rows)?;
                store.save(session, Changes::all(&blocks))?;
                Ok(Effect::None)
            }
            Command::Card(row) => {
                bots_only(session)?;
                let mut blocks = Desktop::merge_remote_rows(Vec::new(), 0, &[row])?;
                let block = blocks.first_mut().ok_or("Invalid card")?;
                let id = block["id"].as_str().unwrap_or_default();
                if let Some(saved) = store.block(&session.session.id, id)? {
                    if !saved["botCard"].is_object() {
                        return Err("Invalid card".into());
                    }
                    block["sentAt"] = saved["sentAt"].clone();
                }
                store.save(session, Changes::put(block))?;
                Ok(Effect::None)
            }
            Command::Compact => {
                let kind = Kind::from_id(&session.session.harness);
                if !native_code_core::provider::supports_compact(kind) {
                    return Err("Context compaction is unavailable for this provider".into());
                }
                let send = Send {
                    text: "/compact".into(),
                    compact: true,
                    ..Default::default()
                };
                self.start_turn(store, device, id, session, send, Vec::new())
            }
            Command::Send(send) => {
                let attachments = files(&send.attachments)?;
                self.start_turn(store, device, id, session, *send, attachments)
            }
            command => {
                let (Command::Cancel { run }
                | Command::Steer { run, .. }
                | Command::Approve { run, .. }
                | Command::Answer { run, .. }) = &command
                else {
                    unreachable!("every other command is handled above");
                };
                if !running || session.run_id.as_ref() != Some(run) {
                    return Err("This request belongs to a finished or replaced turn".into());
                }
                self.control(store, id, session, command)
            }
        }
    }

    fn control(
        &self,
        store: &Store,
        id: &str,
        session: &mut Session,
        command: Command,
    ) -> Result<Effect, String> {
        let mut active = self.active();
        let active = active
            .get_mut(&session.session.id)
            .ok_or("This request belongs to a finished or replaced turn")?;
        let effect = match command {
            Command::Cancel { .. } => Effect::Cancel,
            Command::Steer {
                text,
                prepared,
                attachments,
                ..
            } => {
                let files = attachments::resolve(&self.home.attachments(), &attachments)?;
                Effect::Control(Control {
                    id: id.into(),
                    decision: Decision::Steer(follow_up::Message {
                        id: id.into(),
                        text,
                        sent_at: Some(now_ms()),
                        prepared_prompt: prepared,
                        attachments: paths(&files),
                        steer: true,
                        ..Default::default()
                    }),
                })
            }
            Command::Approve { request, allow, .. } => {
                let provider_id = active
                    .approvals
                    .remove(&request)
                    .ok_or("Approval is already resolved")?;
                turn::decide(
                    store,
                    session,
                    request,
                    if allow { "allow" } else { "deny" },
                )?;
                Effect::Control(Control {
                    id: provider_id,
                    decision: if allow {
                        Decision::Allow
                    } else {
                        Decision::Deny
                    },
                })
            }
            Command::Answer { request, reply, .. } => {
                let at = active
                    .questions
                    .iter()
                    .position(|(id, _)| *id == request)
                    .ok_or("Question is already resolved")?;
                let (_, question) = active.questions.remove(at);
                session.session.pending_question = active.questions.first().map(turn::question);
                Effect::Control(Control {
                    id: question.id.clone(),
                    decision: match reply {
                        Reply::Skipped => Decision::Deny,
                        Reply::Answered { answers, custom } => {
                            Decision::Answer(answered(&question, &answers, &custom))
                        }
                    },
                })
            }
            _ => unreachable!("only running-turn commands reach here"),
        };
        store.save(session, Changes::default())?;
        Ok(effect)
    }

    fn start_turn(
        &self,
        store: &Store,
        device: &str,
        id: &str,
        session: &mut Session,
        send: Send,
        mut files: Vec<Value>,
    ) -> Result<Effect, String> {
        self.check_switching(&session.project_id)?;
        if session.status == Status::Running {
            return Err("This session is already running".into());
        }
        let kind = Kind::from_id(&session.session.harness);
        let policy = Policy::load(store)?;
        if let Some(bot) = &send.bot {
            self.allow_bots(store)?;
            if session.bot.as_ref() != Some(&bot.id) {
                return Err("This session belongs to someone else".into());
            }
        } else if session.bot.is_some() {
            if !send.compact {
                return Err("Only its Bot can continue this session".into());
            }
            self.allow_bots(store)?;
        }
        let session_id = session.session.id.clone();
        let mut changes = Changes::default();
        let mut text = send.text.clone();
        if let Some(draft) = &send.draft {
            let draft = store
                .block(&session_id, draft)?
                .filter(|block| block["draft"] == true)
                .ok_or("Draft not found")?;
            files = draft["attachments"].as_array().cloned().unwrap_or_default();
            if text.trim().is_empty() {
                text = draft["text"].as_str().unwrap_or_default().into();
            }
        }
        let history = store.blocks(&session_id)?;
        changes.remove.extend(
            history
                .iter()
                .filter(|block| block["draft"] == true)
                .filter_map(|block| block["id"].as_str().map(str::to_owned)),
        );
        let mut plan = None;
        if let Some(id) = &send.plan {
            let mut block = store
                .block(&session_id, id)?
                .filter(|block| block["role"] == "plan" && block["plan"]["status"] == "ready")
                .ok_or("Plan is not ready to build")?;
            block["plan"]["status"] = "building".into();
            plan = Some(block);
        }
        if let Some(plan) = &plan {
            changes
                .put
                .push((send.plan.as_deref().unwrap(), plan.to_string()));
        }
        let model = native_model(kind, &session.session.model);
        let mut user = json!({
            "id": id,
            "role": "user",
            "text": text,
            "startedAt": now_ms(),
            "turnModel": {
                "harness": kind.id(),
                "id": session.session.model,
                "name": native_code_core::catalog::cached_name(kind, &model).unwrap_or(model),
            },
        });
        if !files.is_empty() {
            user["attachments"] = files.clone().into();
        }
        if send.bot.as_ref().is_some_and(|bot| bot.internal) {
            user["internal"] = true.into();
        }
        changes.put.push((id, user.to_string()));
        let first = history.iter().all(|block| block["draft"] == true);
        if first && session.private.placeholder_title {
            session.session.title = title(&text);
        }
        let run = uuid::Uuid::new_v4().to_string();
        session.status = Status::Running;
        session.run_id = Some(run.clone());
        session.refused_steers.clear();
        session.session.busy = true;
        session.session.pending_question = None;
        session.private.approvals.clear();
        session.private.draft = false;
        store.save(session, changes)?;
        if let Some(bot) = &send.bot {
            store.audit(
                "bot.turn",
                &json!({"bot":bot.id,"session":session_id,"device":device,
                    "computer":send.tools.computer && policy.computer,"unattended":bot.unattended}),
            )?;
        }
        let (controls, receiver) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let active = Active {
            device: device.into(),
            cancel: cancel.clone(),
            controls,
            approvals: HashMap::new(),
            questions: Vec::new(),
            next_request: 1,
            app: None,
        };
        let job = Job {
            session: session.clone(),
            run,
            device: device.into(),
            first,
            text,
            files,
            user,
            history: history
                .into_iter()
                .filter(|block| block["draft"] != true)
                .collect(),
            policy,
            send,
            cancel,
            controls: receiver,
        };
        Ok(Effect::Start(Box::new((job, active))))
    }

    fn launch(self: &Arc<Self>, job: Job, active: Active) {
        let engine = self.clone();
        let session = job.session.session.id.clone();
        self.active().insert(session.clone(), active);
        if job.first && job.session.private.placeholder_title && job.session.bot.is_none() {
            self.name_later(&job);
        }
        let spawned = std::thread::Builder::new()
            .name("nc-host-turn".into())
            .spawn(move || turn::run(&engine, job));
        if let Err(error) = spawned {
            self.active().remove(&session);
            // The caller still holds the store.
            let engine = self.clone();
            let text = format!("The turn could not start: {error}");
            crate::log::write(&text);
            std::thread::spawn(move || {
                let store = engine.store();
                if let Ok(mut session) = store.session(&session) {
                    let _ = turn::interrupt(&store, &mut session, &text);
                }
            });
        }
    }

    /// Replaces the title taken from the first prompt with a short one.
    fn name_later(self: &Arc<Self>, job: &Job) {
        let engine = self.clone();
        let chat = &job.session.session;
        let (id, cwd, provisional, prompt) = (
            chat.id.clone(),
            chat.cwd.clone(),
            chat.title.clone(),
            job.text.clone(),
        );
        let kind = Kind::from_id(&chat.harness);
        std::thread::spawn(move || {
            let Some(title) = engine.agents.title(kind, Path::new(&cwd), &prompt) else {
                return;
            };
            let store = engine.store();
            let Ok(mut session) = store.session(&id) else {
                return;
            };
            if session.session.title == provisional {
                session.session.title = title;
                session.private.placeholder_title = false;
                if let Err(error) =
                    store.transaction(|_| store.save(&mut session, Changes::default()))
                {
                    crate::log::write(&format!("Saving a session title failed: {error}"));
                }
            }
        });
    }

    pub fn update_session(&self, params: &Value) -> Result<Value, String> {
        let store = self.store();
        let mut session = self.owned_session(&store, params)?;
        let mut changed = false;
        if let Some(value) = params.get("title") {
            session.session.title = command::text(value, "session title", 200)?.trim().into();
            session.private.placeholder_title = false;
            changed = true;
        }
        for (key, slot) in [
            ("archived", &mut session.archived),
            ("pinned", &mut session.pinned),
        ] {
            if let Some(value) = params.get(key) {
                *slot = value
                    .as_bool()
                    .ok_or_else(|| format!("Invalid {key} value"))?;
                changed = true;
            }
        }
        if let Some(item) = params.get("linkedWorkItem") {
            let valid = item.is_null()
                || (item.to_string().len() <= 4096
                    && item["url"]
                        .as_str()
                        .is_some_and(|url| url.starts_with("https://")));
            if !valid {
                return Err("Invalid linked work item".into());
            }
            session.session.linked_work_item = (!item.is_null()).then(|| item.clone());
            changed = true;
        }
        if !changed {
            return Err("No session changes supplied".into());
        }
        store.transaction(|_| store.save(&mut session, Changes::default()))?;
        Ok(session.summary())
    }

    pub fn delete_session(&self, params: &Value) -> Result<Value, String> {
        let store = self.store();
        let session = self.owned_session(&store, params)?;
        store.delete_session(&session.session.id)?;
        Ok(json!({"deleted":true}))
    }

    fn owned_session(&self, store: &Store, params: &Value) -> Result<Session, String> {
        let session = store.session(params["sessionId"].as_str().unwrap_or_default())?;
        if params["projectId"] != session.project_id.as_str() {
            return Err("Session does not belong to this project".into());
        }
        Ok(session)
    }

    /// Stops every turn and waits for their results to be stored.
    pub fn close(&self) {
        self.closing.store(true, Ordering::Release);
        for active in self.active().values() {
            active.cancel.store(true, Ordering::Release);
        }
        self.proxy.end(|_, _| true);
        for _ in 0..200 {
            if !self.busy() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        native_code_core::process::shutdown_all();
    }
}

enum Effect {
    None,
    Start(Box<(Job, Active)>),
    Cancel,
    Control(Control),
}

fn bots_only(session: &Session) -> Result<(), String> {
    if session.bot.is_some() {
        Ok(())
    } else {
        Err("Only a Bot's chat takes messages from the app".into())
    }
}

fn configure(session: &mut Session, configuration: command::Configuration) {
    session.session.model = configuration.model;
    session.session.model_settings = configuration.settings;
    session.session.runtime_mode = configuration.access.id().into();
}

/// Catalog models travel as `provider:model`.
pub(crate) fn native_model(kind: Kind, model: &str) -> String {
    model
        .strip_prefix(&format!("{}:", kind.id()))
        .unwrap_or(model)
        .to_owned()
}

pub(crate) fn paths(files: &[Value]) -> Vec<PathBuf> {
    files
        .iter()
        .filter_map(|file| file["path"].as_str().map(PathBuf::from))
        .collect()
}

pub(crate) fn canonical(path: &Path) -> Result<PathBuf, String> {
    let path = std::fs::canonicalize(path)
        .map_err(|error| format!("Cannot open {}: {error}", path.display()))?;
    // Windows' verbatim prefix would not match the paths Git and agents report.
    Ok(
        match path.to_str().and_then(|text| text.strip_prefix(r"\\?\")) {
            Some(plain) if !plain.starts_with("UNC") => PathBuf::from(plain),
            _ => path,
        },
    )
}

fn answered(
    question: &Question,
    answers: &HashMap<String, Vec<String>>,
    custom: &HashMap<String, String>,
) -> Vec<Vec<String>> {
    question
        .items
        .iter()
        .map(|item| {
            answers
                .get(&item.id)
                .into_iter()
                .flatten()
                .map(|id| {
                    item.options
                        .iter()
                        .find(|option| option.id == *id)
                        .map_or_else(|| id.clone(), |option| option.label.clone())
                })
                .chain(custom.get(&item.id).cloned())
                .collect()
        })
        .collect()
}

fn title(prompt: &str) -> String {
    let line = prompt
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("Attached files");
    let mut title: String = line.chars().take(60).collect();
    if line.chars().count() > 60 {
        title = format!("{}…", title.trim_end());
    }
    title
}

impl Send {
    pub(crate) fn plans(&self) -> bool {
        self.intent == Intent::Plan
    }
}
