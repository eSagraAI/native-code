//! What an agent can use while it works here. The browser, the web and this
//! machine's desktop run on this machine; the app, questions, mail, connected
//! apps, artifacts and what needs the user's keys belong to the desktop and go
//! through [`crate::desktop`].
use crate::{
    desktop::{self, Link},
    engine::Engine,
    proxy,
    turn::Job,
};
use native_code_core::{
    agent::Settings,
    bot::proactivity::{self, NoteInbox, Proactivity, Refusal},
    browser_bridge, computer, computer_bridge, connectors_bridge, email_bridge, image_bridge,
    interact, mcp_bridge,
    provider::Kind,
    sandbox_bridge, vault_bridge, visual_bridge, web_bridge,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Weak, mpsc},
    time::Duration,
};

/// The agent's own client gives up after 60 seconds.
const APP_WAIT: Duration = Duration::from_secs(55);
const SERVICE_WAIT: Duration = Duration::from_secs(110);
/// People answer when they can; the turn's end is what stops the wait.
const PERSON_WAIT: Duration = Duration::from_secs(24 * 60 * 60);

/// The number bridges and the process list know a session by.
pub fn handle(session: &str) -> i64 {
    let digest = Sha256::digest(session.as_bytes());
    let number = i64::from_be_bytes(digest[..8].try_into().unwrap());
    (number & ((1 << 53) - 1)).max(1)
}

pub fn platform_name() -> &'static str {
    match std::env::consts::OS {
        "macos" => "macOS",
        "linux" => "Linux",
        "windows" => "Windows",
        other => other,
    }
}

/// Tells a Bot where it is, so it does not reach for tools that are elsewhere.
pub fn machine_note(job: &Job) -> String {
    let mut lines = vec![format!(
        "You run on {}, a {} machine the user connected to Native Code. Your shell, files, Git and web tools act on this machine. The app itself stays on the user's computer: app actions, questions, mail and connected apps work only while it is online, so carry on without them when they are unavailable.",
        crate::machine::name(),
        platform_name()
    )];
    let serves = |name: &str| job.send.bridges.iter().any(|bridge| bridge == name);
    let own_desktop = job.policy.computer && job.send.tools.computer;
    if own_desktop {
        lines.push("You may use this machine's desktop through your Computer Use tools.".into());
    } else {
        lines.push("You have no permission to control this machine's desktop. Do not work around that with scripts such as osascript or xdotool.".into());
        if serves("desktop") {
            lines.push("Your Computer Use tools drive a separate desktop of yours on the user's computer. Its files and apps are not this machine's.".into());
        } else if serves("pc") {
            lines.push(
                "Your Computer Use tools act on the user's own computer, not on this machine."
                    .into(),
            );
        }
    }
    if serves("vault") {
        lines.push("vault_exec runs its command on this machine with the secret the user approved. Never store that secret here.".into());
    }
    let missing: Vec<&str> = [
        ("vault", "the encrypted Vault"),
        ("sandbox", "cloud sandboxes"),
        ("image", "image generation"),
    ]
    .into_iter()
    .filter(|(service, _)| !serves(service))
    .map(|(_, name)| name)
    .collect();
    if !missing.is_empty() {
        lines.push(format!("Not available here: {}.", missing.join(", ")));
    }
    format!("<machine>\n{}\n</machine>", lines.join("\n"))
}

#[derive(Default)]
pub struct Tools {
    pub hints: Vec<String>,
    pub notes: NoteInbox,
    visual: Option<visual_bridge::Server>,
    artifacts: Option<Artifacts>,
    _interact: Option<interact::Server>,
    _browser: Option<browser_bridge::Server>,
    _computer: Option<computer_bridge::Server>,
    _web: Option<web_bridge::Server>,
    _email: Option<email_bridge::Server>,
    _connectors: Option<connectors_bridge::Server>,
    _sandbox: Option<sandbox_bridge::Server>,
    _vault: Option<vault_bridge::Server>,
    _image: Option<image_bridge::Server>,
    _mcp: Option<mcp_bridge::Server>,
}

pub struct Card {
    pub role: &'static str,
    pub text: String,
    pub value: Value,
    pub reply: mpsc::Sender<Result<Value, String>>,
}

/// Artifacts live in the desktop's library. Publishing one waits for it on
/// its own thread, so the reply keeps streaming.
struct Artifacts {
    engine: Weak<Engine>,
    device: String,
    session: String,
    ready: mpsc::Receiver<Card>,
    done: mpsc::Sender<Card>,
}

impl Artifacts {
    fn publish(
        &self,
        draft: &native_code_core::artifacts::ArtifactDraft,
        reply: mpsc::Sender<Result<Value, String>>,
    ) {
        let (engine, device, session, done) = (
            self.engine.clone(),
            self.device.clone(),
            self.session.clone(),
            self.done.clone(),
        );
        let draft = json!(draft);
        std::thread::spawn(move || {
            let Some(engine) = engine.upgrade() else {
                return;
            };
            let result = engine.proxy.request(proxy::Request {
                device: &device,
                session: &session,
                kind: "artifact",
                payload: json!({"draft":draft}),
                repeatable: false,
                wait: SERVICE_WAIT,
            });
            match result {
                Ok(saved) => {
                    let _ = done.send(Card {
                        role: native_code_core::artifacts::ROLE,
                        text: saved["card"].to_string(),
                        value: saved["result"].clone(),
                        reply,
                    });
                }
                Err(error) => {
                    let _ = reply.send(Err(error));
                }
            }
        });
    }
}

impl Tools {
    pub fn start(
        engine: &Arc<Engine>,
        job: &Job,
        kind: Kind,
        resuming: bool,
        settings: &mut Settings,
    ) -> Result<Self, String> {
        let session = job.session.session.id.clone();
        let id = handle(&session);
        let executable = engine.home.executable.clone();
        let executable: &Path = &executable;
        // These cannot refresh their tool servers for every turn.
        let hinted = matches!(kind, Kind::Pi | Kind::Omp | Kind::OpenCode)
            || (resuming && matches!(kind, Kind::Grok | Kind::Fx));
        let serves = |name: &str| job.send.bridges.iter().any(|bridge| bridge == name);
        let link = Link::new(engine, job);
        let forward = |kind: &'static str, repeatable: bool| {
            let link = link.clone();
            Arc::new(move |tool: &str, arguments: &Value| {
                // People answer when they can: a connected-app write waits for
                // the user's approval on the desktop before it runs.
                let wait = match (kind, tool) {
                    (_, "ask_user") | ("connectors", "connectors_execute") => PERSON_WAIT,
                    _ => SERVICE_WAIT,
                };
                link.tool(kind, tool, arguments, repeatable, wait)
            })
        };
        let mut tools = Self::default();
        let mut hints = Vec::new();

        let visual = visual_bridge::Server::start(id)?;
        settings.environment.extend(visual.environment(executable));
        tools.visual = Some(visual);
        if serves("artifact") {
            let (done, ready) = mpsc::channel();
            tools.artifacts = Some(Artifacts {
                engine: Arc::downgrade(engine),
                device: job.device.clone(),
                session: session.clone(),
                ready,
                done,
            });
        }
        if serves("interact") {
            let mut bridge = interact::Server::start_with(id, forward("interact", true))?;
            settings.environment.extend(bridge.environment(executable));
            hints.push(interact::cli_hint(executable));
            tools._interact = Some(bridge);
        }
        if job.send.tools.browser {
            let bridge = browser_bridge::Server::start(id)?;
            settings.environment.extend(bridge.environment(executable));
            hints.push(browser_bridge::cli_hint(executable));
            tools._browser = Some(bridge);
        }
        if job.send.tools.computer && job.policy.computer {
            let audit = Arc::downgrade(engine);
            let owner = json!({"session":session,"bot":job.session.bot});
            let bridge = computer_bridge::Server::start_with(
                id,
                Arc::new(move |tool, arguments| {
                    let engine = audit.upgrade().ok_or("Host is stopping")?;
                    // The owner may withdraw the permission while a turn runs.
                    {
                        let store = engine.store();
                        if !crate::policy::Policy::load(&store)?.computer {
                            return Err("Computer Use is not allowed on this machine".into());
                        }
                        let mut detail = owner.clone();
                        detail["tool"] = tool.into();
                        store.audit("computer", &detail)?;
                    }
                    computer::execute_tool(id, tool, arguments)
                }),
            )?;
            settings.environment.extend(bridge.environment(executable));
            hints.push(computer_bridge::cli_hint(executable));
            tools._computer = Some(bridge);
        } else if let Some(service) = ["desktop", "pc"].into_iter().find(|name| serves(name)) {
            let own = service == "desktop";
            let bridge =
                computer_bridge::Server::start_forwarded(id, desktop::screen(&link, service), own)?;
            settings.environment.extend(bridge.environment(executable));
            hints.push(if own {
                computer_bridge::bot_desktop_cli_hint(executable)
            } else {
                computer_bridge::cli_hint(executable)
            });
            tools._computer = Some(bridge);
        }
        if native_code_core::web::available() {
            let bridge = web_bridge::Server::start(id)?;
            settings.environment.extend(bridge.environment(executable));
            hints.push(web_bridge::cli_hint(executable));
            tools._web = Some(bridge);
        }
        if serves("email") {
            let bridge = email_bridge::Server::start_with(id, forward("email", false))?;
            settings.environment.extend(bridge.environment(executable));
            hints.push(email_bridge::cli_hint(executable));
            tools._email = Some(bridge);
        }
        if serves("connectors") {
            let bridge = connectors_bridge::Server::start_with(id, forward("connectors", false))?;
            settings.environment.extend(bridge.environment(executable));
            hints.push(connectors_bridge::cli_hint(executable));
            tools._connectors = Some(bridge);
        }
        if serves("sandbox") {
            let bridge = sandbox_bridge::Server::start_with(id, desktop::sandbox(&link))?;
            settings.environment.extend(bridge.environment(executable));
            hints.push(sandbox_bridge::cli_hint(executable));
            tools._sandbox = Some(bridge);
        }
        if serves("vault") {
            let bridge = vault_bridge::Server::start_with(id, desktop::vault(&link))?;
            settings.environment.extend(bridge.environment(executable));
            hints.push(vault_bridge::cli_hint(executable));
            tools._vault = Some(bridge);
        }
        if serves("image") {
            let bridge = image_bridge::Server::start_with(id, desktop::image(&link))?;
            settings.environment.extend(bridge.environment(executable));
            hints.push(image_bridge::cli_hint(executable));
            tools._image = Some(bridge);
        }
        if serves("mcp")
            && !job.send.mcp.is_empty()
            && let Some(control) = &mut settings.control
        {
            let bridge = mcp_bridge::Server::start_with(id, desktop::mcp(&link))?;
            control.mcp.push(bridge.control_server(executable));
            if !control.instructions.trim().is_empty() {
                control.instructions.push_str("\n\n");
            }
            let names: Vec<&str> = job.send.mcp.iter().map(String::as_str).collect();
            control
                .instructions
                .push_str(&mcp_bridge::instructions(&names));
            tools._mcp = Some(bridge);
        }
        if let Some(bot) = &job.send.bot
            && serves("app")
        {
            settings.environment.extend(engine.app_environment(id));
            if let Some(active) = engine.active().get_mut(&session) {
                active.app = Some(AppAccess {
                    notes: tools.notes.clone(),
                    limit: match bot.proactivity {
                        Proactivity::Off => 0,
                        _ => bot.notes_per_turn,
                    },
                });
            }
        }
        if hinted {
            tools.hints = hints;
        }
        Ok(tools)
    }

    /// Cards that are ready to join the conversation.
    pub fn cards(&self) -> Vec<Card> {
        let mut cards = Vec::new();
        for publication in self.visual.iter().flat_map(|visual| visual.drain()) {
            if let Some(document) = &publication.document {
                cards.push(Card {
                    role: "visual",
                    text: json!(document).to_string(),
                    value: json!({"id":document.id,"title":document.title,"saved":true}),
                    reply: publication.reply,
                });
            } else if let Some(draft) = &publication.artifact {
                match &self.artifacts {
                    Some(artifacts) => artifacts.publish(draft, publication.reply),
                    None => {
                        let _ = publication.reply.send(Err(
                            "Artifacts need Native Code on the desktop, which does not offer them to this turn".into(),
                        ));
                    }
                }
            }
        }
        cards.extend(self.artifacts.iter().flat_map(|held| held.ready.try_iter()));
        cards
    }
}

/// A Bot turn's right to act in the app, for as long as the turn runs.
pub(crate) struct AppAccess {
    notes: NoteInbox,
    limit: u32,
}

impl AppAccess {
    fn note(&self, input: &Value) -> Result<Value, String> {
        let card = proactivity::note_card(input, native_code_core::time::now_ms())?;
        let id = card["id"].clone();
        match self.notes.push(card, self.limit) {
            Ok(count) => {
                Ok(json!({"posted":true,"note":id,"remaining":self.limit.saturating_sub(count)}))
            }
            Err(Refusal::Full) => Ok(json!({
                "posted": false,
                "reason": "No more progress notes are allowed in this turn; just reply when you are done.",
            })),
            Err(Refusal::Closed) => {
                Err("Progress notes can only be posted while a turn is running".into())
            }
        }
    }
}

/// Hands app calls to the desktop that started each turn.
pub(crate) fn serve_app(
    engine: Weak<Engine>,
    calls: async_channel::Receiver<native_code_core::bot::bridge::Call>,
) {
    std::thread::spawn(move || {
        while let Ok(call) = calls.recv_blocking() {
            let Some(engine) = engine.upgrade() else {
                return;
            };
            let owner = engine
                .active()
                .iter()
                .find(|(session, _)| handle(session) == call.session)
                .and_then(|(session, active)| {
                    let app = active.app.as_ref()?;
                    let note = (call.action == "chat.note").then(|| app.note(&call.input));
                    Some((session.clone(), active.device.clone(), note))
                });
            let Some((session, device, note)) = owner else {
                let _ = call
                    .reply
                    .send(Err("App access ends with the Bot's turn".into()));
                continue;
            };
            if let Some(note) = note {
                let _ = call.reply.send(note);
                continue;
            }
            std::thread::spawn(move || {
                let result = engine.proxy.request(proxy::Request {
                    device: &device,
                    session: &session,
                    kind: "app",
                    payload: json!({"action":call.action,"input":call.input,"requestId":call.request_id}),
                    repeatable: true,
                    wait: APP_WAIT,
                });
                let _ = call.reply.send(result);
            });
        }
    });
}

impl Engine {
    fn app_environment(&self, id: i64) -> HashMap<String, String> {
        self.app
            .get()
            .map(|app| app.environment(id))
            .unwrap_or_default()
    }
}
