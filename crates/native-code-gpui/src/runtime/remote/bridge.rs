//! Answers the tool calls of turns that run on another machine but whose data
//! lives here: the app itself, questions and plans, mail, connected apps and
//! artifacts. The machine names a session and never sees a credential; each
//! call runs with what this desktop granted that session and nothing else.
use super::*;
use native_code_core::{
    artifacts::{ArtifactCardRef, ArtifactDraft},
    connectors, email, interact,
    remote::{Connections, parse_remote_path, remote_path},
};
use std::sync::OnceLock;

pub(super) const APP: &str = "app";
const INTERACT: &str = "interact";
const EMAIL: &str = "email";
const CONNECTORS: &str = "connectors";
const ARTIFACT: &str = "artifact";

/// What one session may ask for.
#[derive(Clone)]
pub(super) struct Context {
    pub store: Database,
    pub summary: Session,
    pub environment_id: String,
    pub cwd: String,
    /// The session's own app credentials, when it belongs to a Bot.
    pub app: HashMap<String, String>,
    pub services: Vec<&'static str>,
}

impl Context {
    pub(super) fn new(
        store: Database,
        summary: Session,
        environment_id: String,
        settings: &Settings,
        capabilities: native_code_core::capabilities::EffectiveCapabilities,
    ) -> Self {
        let mut services = vec![INTERACT, ARTIFACT];
        if settings.bot.is_some() && !settings.environment.is_empty() {
            services.push(APP);
        }
        if capabilities.email && email::global().is_some() {
            services.push(EMAIL);
        }
        if capabilities.connectors && connectors::global().is_some() {
            services.push(CONNECTORS);
        }
        Self {
            cwd: settings
                .worktree_cwd
                .clone()
                .unwrap_or_else(|| summary.cwd.clone()),
            store,
            summary,
            environment_id,
            app: settings.environment.clone(),
            services,
        }
    }

    /// Folders are named as the agent sees them; the app needs to know on
    /// which machine they are.
    fn inbound(&self, input: &mut Value) {
        for key in ["project", "cwd", "worktreeCwd"] {
            if let Some(path) = input[key].as_str().and_then(|path| self.qualify(path)) {
                input[key] = path.into();
            }
        }
        for path in input["projects"].as_array_mut().into_iter().flatten() {
            if let Some(qualified) = path.as_str().and_then(|path| self.qualify(path)) {
                *path = qualified.into();
            }
        }
    }

    fn qualify(&self, path: &str) -> Option<String> {
        path.starts_with('/')
            .then(|| remote_path(&self.environment_id, path))
    }

    fn outbound(&self, value: &mut Value) {
        match value {
            Value::String(text) => {
                if let Some(path) = parse_remote_path(text)
                    .filter(|path| path.environment_id == self.environment_id)
                {
                    *text = path.host_path;
                }
            }
            Value::Array(items) => items.iter_mut().for_each(|item| self.outbound(item)),
            Value::Object(fields) => fields.values_mut().for_each(|item| self.outbound(item)),
            _ => {}
        }
    }

    fn answer(&self, kind: &str, payload: &Value) -> Result<Value, String> {
        if !self.services.contains(&kind) {
            return Err("This session may not use that service".into());
        }
        let tool = payload["tool"].as_str().unwrap_or_default();
        let arguments = &payload["arguments"];
        match kind {
            APP => {
                let mut input = payload["input"].clone();
                self.inbound(&mut input);
                let reply = native_code_core::bot::bridge::call_with(
                    |key| self.app.get(key).cloned(),
                    payload["action"].as_str().unwrap_or_default().to_owned(),
                    input,
                    payload["requestId"].as_str().unwrap_or_default().to_owned(),
                )?;
                if reply["ok"] != true {
                    return Err(reply["error"]
                        .as_str()
                        .unwrap_or("The app could not complete this")
                        .to_owned());
                }
                let mut result = reply["result"].clone();
                self.outbound(&mut result);
                Ok(result)
            }
            INTERACT => interact::execute_stored(
                &self.store,
                self.summary.id,
                Some(&self.summary.provider),
                Some(&self.cwd),
                None,
                tool,
                arguments,
            )
            .map(Value::String),
            EMAIL => {
                let service = email::global().ok_or("Mail is not available")?;
                email::execute_tool(tool, arguments, &service).map(Value::String)
            }
            CONNECTORS => {
                let service = connectors::global().ok_or("Connected apps are not available")?;
                connectors::execute_tool(tool, arguments, &service).map(Value::String)
            }
            ARTIFACT => {
                let draft: ArtifactDraft = serde_json::from_value(payload["draft"].clone())
                    .map_err(|_| "Invalid artifact")?;
                let saved = locked(&self.store)?.publish_artifact(
                    draft,
                    self.summary.id,
                    &self.summary.cwd,
                    &self.summary.provider,
                )?;
                Ok(json!({
                    "card": ArtifactCardRef::of(&saved),
                    "result": {
                        "id": saved.id,
                        "version": saved.version,
                        "kind": saved.kind,
                        "title": saved.title,
                        "streaming": saved.streaming,
                        "saved": true,
                    },
                }))
            }
            _ => Err("Unsupported service".into()),
        }
    }
}

struct Worker {
    client: Arc<Connections>,
    machine: String,
    process: String,
    sessions: Mutex<HashMap<String, (u64, Context)>>,
    running: Mutex<HashSet<String>>,
}

type Key = (usize, String);
type Workers = Mutex<HashMap<Key, Arc<Worker>>>;

fn workers() -> &'static Workers {
    static WORKERS: OnceLock<Workers> = OnceLock::new();
    WORKERS.get_or_init(Default::default)
}

fn unpoison<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Keeps a session's calls answered while its turn is being followed.
pub(super) struct Lease {
    worker: Arc<Worker>,
    session: String,
    generation: u64,
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut sessions = unpoison(&self.worker.sessions);
        if sessions
            .get(&self.session)
            .is_some_and(|(generation, _)| *generation == self.generation)
        {
            sessions.remove(&self.session);
        }
    }
}

pub(super) fn serve(
    client: Arc<Connections>,
    machine: &str,
    session: &str,
    context: Context,
) -> Lease {
    static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let generation = GENERATION.fetch_add(1, Ordering::Relaxed);
    let key = (Arc::as_ptr(&client) as usize, machine.to_owned());
    let mut workers = unpoison(workers());
    let worker = workers.get(&key).cloned().unwrap_or_else(|| {
        let worker = Arc::new(Worker {
            client,
            machine: machine.into(),
            process: native_code_core::bot::new_id(),
            sessions: Mutex::default(),
            running: Mutex::default(),
        });
        workers.insert(key.clone(), worker.clone());
        let polling = worker.clone();
        std::thread::spawn(move || polling.poll(&key));
        worker
    });
    unpoison(&worker.sessions).insert(session.into(), (generation, context));
    drop(workers);
    Lease {
        worker,
        session: session.into(),
        generation,
    }
}

impl Worker {
    fn poll(self: Arc<Self>, key: &Key) {
        loop {
            {
                let mut workers = unpoison(workers());
                if unpoison(&self.sessions).is_empty() && unpoison(&self.running).is_empty() {
                    workers.remove(key);
                    return;
                }
            }
            let active: Vec<String> = unpoison(&self.running).iter().cloned().collect();
            let work = self.client.request(
                &self.machine,
                "bridge.poll",
                json!({"client":self.process,"active":active}),
            );
            let Ok(work) = work else {
                std::thread::sleep(Duration::from_secs(2));
                continue;
            };
            for call in work["calls"].as_array().into_iter().flatten() {
                let (Some(id), Some(session), Some(kind)) = (
                    call["id"].as_str().map(str::to_owned),
                    call["sessionId"].as_str(),
                    call["kind"].as_str().map(str::to_owned),
                ) else {
                    continue;
                };
                if !unpoison(&self.running).insert(id.clone()) {
                    continue;
                }
                let context = unpoison(&self.sessions)
                    .get(session)
                    .map(|(_, context)| context.clone());
                let worker = self.clone();
                let payload = call["payload"].clone();
                std::thread::spawn(move || {
                    let result = context
                        .ok_or_else(|| "This conversation is not open on the desktop".to_owned())
                        .and_then(|context| context.answer(&kind, &payload));
                    worker.reply(&id, result);
                    unpoison(&worker.running).remove(&id);
                });
            }
        }
    }

    /// A reply is worth repeating: the work behind it is already done.
    fn reply(&self, id: &str, result: Result<Value, String>) {
        let reply = match result {
            Ok(result) => json!({"callId":id,"ok":true,"result":result}),
            Err(error) => json!({"callId":id,"ok":false,"error":error}),
        };
        for _ in 0..20 {
            match self
                .client
                .request(&self.machine, "bridge.reply", reply.clone())
            {
                Err(error) if native_code_core::remote::unreachable(&error) => {
                    std::thread::sleep(Duration::from_secs(2));
                }
                _ => return,
            }
        }
    }
}
