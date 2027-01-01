//! Answers the tool calls of turns that run on another machine but whose data
//! lives here: the app itself, questions and plans, mail, connected apps,
//! artifacts, and what needs the user's keys, such as the Vault, sandboxes,
//! images and MCP servers. Each call runs with what this desktop granted that
//! session and nothing else. The machine never sees a credential, except the
//! value of a secret the user approved for the command it is about to run.
use super::*;
use native_code_core::{
    artifacts::{ArtifactCardRef, ArtifactDraft},
    capabilities::EffectiveCapabilities,
    connectors,
    control::ControlMcpServer,
    desktops, email, image, interact,
    mcp_gateway::Gateway,
    remote::{Connections, parse_remote_path, remote_path},
    sandbox, vault,
};
use std::{io::Seek, sync::OnceLock};

pub(super) const APP: &str = "app";
const INTERACT: &str = "interact";
const EMAIL: &str = "email";
const CONNECTORS: &str = "connectors";
const ARTIFACT: &str = "artifact";
const VAULT: &str = "vault";
/// Asked by the machine's host for the command it runs, never by an agent.
const VAULT_SECRET: &str = "vault-secret";
const SANDBOX: &str = "sandbox";
const IMAGE: &str = "image";
const IMAGE_FILE: &str = "image-file";
const MCP: &str = "mcp";
/// The Bot's Docker desktop, and this computer's own screen.
const DESKTOP: &str = "desktop";
const PC: &str = "pc";
/// What hosts served before they announced `bridge.tools`.
const FIRST: [&str; 5] = [APP, INTERACT, EMAIL, CONNECTORS, ARTIFACT];

const MAX_REPLY: usize = 12 * 1024 * 1024;
const MAX_RUNNING: usize = 64;
const IMAGE_PART: u64 = 4 * 1024 * 1024;

/// What works here with the user's keys or on this computer, as far as a
/// session may use it.
#[derive(Default)]
pub(super) struct Own {
    pub vault: Option<Arc<vault::VaultService>>,
    pub sandbox: Option<Arc<sandbox::SandboxService>>,
    pub image: Option<Arc<image::ImageService>>,
    pub screen: Option<Arc<desktops::TurnRouter>>,
    pub connectors: Option<Arc<connectors::ConnectorsService>>,
    pub mcp: Vec<ControlMcpServer>,
}

impl Own {
    pub(super) fn granted(
        capabilities: EffectiveCapabilities,
        screen: Option<Arc<desktops::TurnRouter>>,
    ) -> Self {
        Self {
            vault: vault::global().filter(|_| capabilities.vault),
            sandbox: sandbox::global().filter(|_| capabilities.sandbox),
            image: image::global().filter(|service| service.available()),
            screen,
            connectors: connectors::global().filter(|_| capabilities.connectors),
            mcp: mcp_servers(capabilities.connectors),
        }
    }
}

/// What a turn holds here until it ends.
struct Held {
    own: Own,
    gateway: Gateway,
    images: Mutex<HashSet<String>>,
    meter: image::TurnMeter,
    over: AtomicBool,
}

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
    /// The machine's name, for the user who approves what it may use.
    machine: String,
    /// The names of the MCP servers it may use.
    pub mcp: Vec<String>,
    /// The sandbox the chat is bound to, for tools that name none.
    sandbox: Option<String>,
    held: Arc<Held>,
}

impl Context {
    pub(super) fn new(
        store: Database,
        summary: Session,
        environment_id: String,
        machine: String,
        settings: &Settings,
        capabilities: EffectiveCapabilities,
        own: Own,
    ) -> Self {
        let mut services = vec![INTERACT, ARTIFACT];
        if settings.bot.is_some() && !settings.environment.is_empty() {
            services.push(APP);
        }
        if capabilities.email && email::global().is_some() {
            services.push(EMAIL);
        }
        if own.connectors.is_some() {
            services.push(CONNECTORS);
        }
        services.extend(own.vault.as_ref().map(|_| VAULT));
        services.extend(own.sandbox.as_ref().map(|_| SANDBOX));
        services.extend(own.image.as_ref().map(|_| IMAGE));
        services.extend(own.screen.as_ref().map(
            |screen| {
                if screen.host_only() { PC } else { DESKTOP }
            },
        ));
        let mcp: Vec<String> = own.mcp.iter().map(|server| server.name.clone()).collect();
        if !mcp.is_empty() {
            services.push(MCP);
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
            machine,
            held: Arc::new(Held {
                gateway: Gateway::for_servers(&own.mcp),
                own,
                images: Mutex::default(),
                meter: Default::default(),
                over: AtomicBool::new(false),
            }),
            mcp,
            sandbox: settings.sandbox.as_ref().map(|binding| binding.id.clone()),
        }
    }

    /// Leaves out what the host on that machine is too old to use.
    pub(super) fn limit_to(&mut self, descriptor: &Value) {
        if !offers(descriptor, "bridge.tools") {
            self.services.retain(|service| FIRST.contains(service));
        }
    }

    fn end(&self) {
        self.held.over.store(true, Ordering::Release);
        self.release_screen();
        // A write still waiting for the user's approval must not run now.
        connectors::cancel_pending_approval(self.summary.id);
        if let Some(vault) = &self.held.own.vault {
            vault.end_session(self.summary.id);
        }
    }

    fn release_screen(&self) {
        if let Some(screen) = &self.held.own.screen {
            screen.end();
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
        let service = match kind {
            VAULT_SECRET => VAULT,
            IMAGE_FILE => IMAGE,
            kind => kind,
        };
        if !self.services.contains(&service) {
            return Err("This session may not use that service".into());
        }
        if self.held.over.load(Ordering::Acquire) {
            return Err("The turn is over".into());
        }
        let own = &self.held.own;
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
            INTERACT => {
                let vault = own
                    .vault
                    .as_ref()
                    .filter(|_| self.services.contains(&VAULT));
                interact::execute_stored(
                    &self.store,
                    tool,
                    arguments,
                    interact::ToolContext {
                        session: self.summary.id,
                        store: None,
                        provider: Some(&self.summary.provider),
                        cwd: Some(&self.cwd),
                        vault: vault.map(Arc::as_ref),
                        machine: Some(&self.machine),
                    },
                )
                .map(Value::String)
            }
            EMAIL => {
                let service = email::global().ok_or("Mail is not available")?;
                email::execute_tool(tool, arguments, &service).map(Value::String)
            }
            CONNECTORS => {
                // The write's approval card opens here, where the user is,
                // under this session; the machine only waits for the answer.
                let service = own
                    .connectors
                    .as_ref()
                    .ok_or("Connected apps are not available")?;
                connectors::execute_for_session(tool, arguments, service, self.summary.id)
                    .map(Value::String)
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
            VAULT => {
                let vault = own.vault.as_ref().ok_or("The Vault is not available")?;
                let mut arguments = arguments.clone();
                self.inbound(&mut arguments);
                let place = vault::Elsewhere {
                    project: self.cwd.clone(),
                    machine: self.machine.clone(),
                };
                vault::execute_elsewhere(tool, &arguments, vault, self.summary.id, &place)
                    .map(Value::String)
            }
            VAULT_SECRET => {
                let vault = own.vault.as_ref().ok_or("The Vault is not available")?;
                let secret = vault.release(
                    self.summary.id,
                    payload["handle"].as_str().unwrap_or_default(),
                    payload["envName"].as_str(),
                )?;
                Ok(json!({"value":secret.value.as_str(),"envName":secret.env_name}))
            }
            SANDBOX => {
                let service = own
                    .sandbox
                    .as_ref()
                    .ok_or("Cloud sandboxes are not available")?;
                let arguments = native_code_core::sandbox_bridge::with_default_id(
                    tool,
                    arguments.clone(),
                    self.sandbox.as_deref(),
                );
                sandbox::execute_tool(tool, &arguments, service).map(Value::String)
            }
            IMAGE => self.picture(tool, arguments, payload),
            IMAGE_FILE => self.picture_part(payload),
            MCP => Ok(self.held.gateway.call(tool, arguments)),
            DESKTOP | PC => {
                let screen = own.screen.as_ref().ok_or("No desktop is available")?;
                let output = screen.handle(tool, arguments)?;
                Ok(json!({
                    "text": output.text,
                    "images": output.images.iter().map(|image| json!({
                        "mime": image.mime,
                        "base64": image.base64,
                    })).collect::<Vec<_>>(),
                }))
            }
            _ => Err("Unsupported service".into()),
        }
    }

    fn picture(&self, tool: &str, arguments: &Value, payload: &Value) -> Result<Value, String> {
        let service = self
            .held
            .own
            .image
            .as_ref()
            .ok_or("Image generation is not available")?;
        let source = match payload["source"].as_str() {
            Some(source) => Some(Arc::new(
                STANDARD
                    .decode(source)
                    .map_err(|_| "Invalid source image")?,
            )),
            None => None,
        };
        let context = image::ToolContext {
            store: Some(self.store.clone()),
            files: image::Files::Elsewhere(source),
            ..Default::default()
        };
        let answer = image::execute_tool(tool, arguments, service, &context, &self.held.meter)?;
        if let Ok(made) = serde_json::from_str::<image::ImageToolOutput>(&answer) {
            unpoison(&self.held.images).extend(made.images.into_iter().map(|image| image.id));
        }
        Ok(Value::String(answer))
    }

    /// The machine copies the images its own turn made, and no other file.
    fn picture_part(&self, payload: &Value) -> Result<Value, String> {
        let id = payload["id"].as_str().unwrap_or_default();
        if !unpoison(&self.held.images).contains(id) {
            return Err("This turn did not make that image".into());
        }
        let read = || -> std::io::Result<Option<(u64, Vec<u8>)>> {
            let Some(path) = self
                .held
                .own
                .image
                .as_ref()
                .and_then(|service| service.find_generated(id))
            else {
                return Ok(None);
            };
            let mut file = std::fs::File::open(path)?;
            let size = file.metadata()?.len();
            let mut data = Vec::new();
            file.seek(std::io::SeekFrom::Start(
                payload["offset"].as_u64().unwrap_or_default().min(size),
            ))?;
            file.take(IMAGE_PART).read_to_end(&mut data)?;
            Ok(Some((size, data)))
        };
        let (size, data) = read()
            .map_err(|error| format!("Cannot read the image: {error}"))?
            .ok_or("The image is no longer here")?;
        Ok(json!({"size":size,"data":STANDARD.encode(data)}))
    }
}

/// The servers turned on in Settings and, with connected apps, their own.
fn mcp_servers(connected_apps: bool) -> Vec<ControlMcpServer> {
    let (mut servers, warnings) = native_code_core::control::active_servers();
    for warning in warnings {
        log::warn!("{warning}");
    }
    if connected_apps && let Some(service) = connectors::global() {
        for server in native_code_core::connectors_bridge::direct_control_servers(&service) {
            if !servers.iter().any(|known| known.name == server.name) {
                servers.push(server);
            }
        }
    }
    servers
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
        let held = {
            let mut sessions = unpoison(&self.worker.sessions);
            sessions
                .get(&self.session)
                .is_some_and(|(generation, _)| *generation == self.generation)
                .then(|| sessions.remove(&self.session))
                .flatten()
        };
        if let Some((_, context)) = held {
            context.end();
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
    let replaced = unpoison(&worker.sessions).insert(session.into(), (generation, context));
    drop(workers);
    if let Some((_, context)) = replaced {
        context.release_screen();
    }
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
            let mut full = false;
            for call in work["calls"].as_array().into_iter().flatten() {
                let (Some(id), Some(session), Some(kind)) = (
                    call["id"].as_str().map(str::to_owned),
                    call["sessionId"].as_str(),
                    call["kind"].as_str().map(str::to_owned),
                ) else {
                    continue;
                };
                {
                    let mut running = unpoison(&self.running);
                    if running.contains(&id) {
                        continue;
                    }
                    // Left with the host, which hands it over again.
                    if running.len() >= MAX_RUNNING {
                        full = true;
                        break;
                    }
                    running.insert(id.clone());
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
            if full {
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    }

    /// A reply is worth repeating: the work behind it is already done.
    fn reply(&self, id: &str, result: Result<Value, String>) {
        let result = result.and_then(|result| {
            if result.to_string().len() > MAX_REPLY {
                return Err(
                    "The answer is too large to send to that machine. Ask for less.".into(),
                );
            }
            Ok(result)
        });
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

#[cfg(test)]
#[path = "bridge_tests.rs"]
mod tests;
