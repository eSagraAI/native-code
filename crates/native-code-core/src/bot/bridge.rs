//! Session-scoped local app access. Provider children inherit only their own
//! capability; all requests are checked again against the Bot's project list.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Arc,
    },
    time::Duration,
};

pub const HELP: &str = r#"Native Code app access
Usage: native-code app ACTION --json '{...}' [--request-id ID]
Pass --input FILE or --input - to read a JSON object instead.
Actions:
logs.path {}   (app data logs folder and current log file; redacted, never secrets)
models.list {}
sessions.list {project?}
sessions.read {sessionId,project?,before?,limit?,maxChars?,charOffset?}
sessions.start {prompt,project?,harness?,model?,modelSettings?,effort?,runtimeMode?,title?,draft?,reveal?,workspaceMode?,worktreeBase?,worktreeCwd?,placement?,besideSessionId?,notifyOnComplete?}
sessions.send {sessionId,prompt,project?,notifyOnComplete?,mode?:auto|steer|queue}
sessions.draft {sessionId,prompt,project?}
sessions.stop / sessions.archive / sessions.delete {sessionId,project?}
worktrees.list {project?}
worktrees.create {branch,base?,existing?,project?}
folders.list {project?}
folders.move {sessionId,folderId?,newFolderName?,project?}
notes.list {limit?,offset?}; notes.read {id}; notes.write {id?,title?,body?,tags?}  (legacy Notes; prefer todos.* for work)
todos.list {status?,project?,limit?,offset?}; todos.read {id}; todos.create {title,body?,status?,priority?,project?,tags?}
todos.update {id,title?,body?,status?,priority?,project?,tags?}; todos.complete {id,done?}; todos.delete {id}
inbox.list {kind?,botId?,sessionId?,limit?}; inbox.resolve {id,action:"allow"|"deny"|"answer"|"choose"|"dismiss",answers?,option?}  (what waits on the user; each item lists the actions open to you; never your own requests)
artifacts.list {kind?,limit?,offset?}; artifacts.read {id}; artifacts.write {id?,kind:"document",title,body,summary?}
soul.read {}; soul.update {text,expectedHash}
memory.read {topic?}; memory.search {query,since?,limit?}; memory.add {fact,topic?,until?,kind?,tags?,pin?,importance?,source?,scope?}; memory.replace {find,fact,topic?,until?,kind?,tags?,pin?,importance?,source?,scope?}; memory.remove {find,topic?}; memory.pin {find,topic?,pin}; memory.fit {topic?}
memory.history {topic?,limit?}; memory.show_revision {id}; memory.diff {id}; memory.revert {id}
habits.list {}; habits.add {name,instructions,schedule:{kind,time?,minute?,dayOfWeek?}}; habits.update {id,name?,instructions?,schedule?,enabled?}; habits.run {id}; habits.remove {id}
automations.list {project?,limit?,offset?}; automations.read {id}
automations.create {name,prompt,project?,schedule?,triggers?,harness?,model?,modelSettings?,runtimeMode?,workspaceMode?,reuseSession?,missedRunGraceMinutes?,onLimit?,enabled?}
automations.update {id,name?,prompt?,project?,schedule?,triggers?,harness?,model?,modelSettings?,runtimeMode?,workspaceMode?,reuseSession?,missedRunGraceMinutes?,onLimit?,enabled?}
automations.pause {id}; automations.resume {id}; automations.run {id}; automations.delete {id}; automations.undo {id}
chat.note {text,kind?:"progress"}   (one short progress note in your chat while a turn runs; not a reply)
chat.card {type:"pr",repo?,number,note?} / {type:"session",sessionId,note?} / {type:"choices",options:[text]} / {type:"habit",name,instructions,schedule}
cards.list {limit?}; cards.dismiss {id}
diary.read {limit?}; diary.add {text}
bots.list {includeArchived?}; bots.read {id}
bots.create {name?,role?,mascot?,color?,projects?,proactivity?,notesPerTurn?,quietHours?,heartbeatMinutes?,maxActiveSessions?,showStartedSessionsInSidebar?,useSidebarFolders?,subsessions?,fallback?,pinned?,category?}
bots.update {id,name?,role?,mascot?,color?,projects?,proactivity?,notesPerTurn?,quietHours?,heartbeatMinutes?,maxActiveSessions?,showStartedSessionsInSidebar?,useSidebarFolders?,subsessions?,fallback?,pinned?,category?}
bots.categories.list {}
bots.categories.create {name}; bots.categories.rename {id|name, newName}; bots.categories.delete {id|name}; bots.categories.reorder {order:[id|name,...]}
bots.archive {id}; bots.restore {id}
bots.send {id|name, text, threadId?, botThread?, mode?:auto|steer|queue}   (send a message to another Bot as a visible delegation; botThread picks its conversation thread by id or title, threadId continues a delegation chain; default mode queue)
bots.threads.list {id?, includeArchived?}; bots.threads.create {id?, title?, folder?}
bots.threads.rename {id?, thread, title}; bots.threads.archive {id?, thread, archived?}; bots.threads.move {id?, thread, folder|null}
bots.threads.folders.list {id?}; bots.threads.folders.create {id?, name, global?}; bots.threads.folders.rename {id?, folder, newName}; bots.threads.folders.delete {id?, folder}
bots.groups.list {}; bots.groups.read {id|name}
bots.groups.create {name, botIds, leadBotId?, instructions?, mascot?, color?}
bots.groups.update {id|name, name?, botIds?, leadBotId?, instructions?, mascot?, color?}
bots.groups.delete {id|name}   (deletes the room and its transcript; never deletes Bots)
bots.export_template {id?|ids?, name?, description?, markdown?} -> validated portable Bot/team template (no projects, chats, keys or tokens; seeds redacted)
bots.import_template {template, preview?, overwrite?, importSkills?} -> detailed preview by default; preview:false applies (renames conflicts unless overwrite:true, habits imported paused)
skills.list {}; skills.preview {definition}; skills.install {definition}; skills.remove {name}; skills.assign {bot, skill, enabled?}
mcp.list {}; mcp.add {name, server, enabled?}; mcp.update {name, server, enabled?}; mcp.remove {name}; mcp.test {name}; mcp.import {provider?, name?}
bots.list/read include pinned and category/categoryId. pinned is true/false; category is a category id or name, or null to move a Bot to Uncategorized. bots.categories.list returns ordered categories with their Bot counts; deleting a category never deletes Bots (they become uncategorized). bots.groups.* manage Bot rooms: shared conversations with up to 8 non-archived Bots and the user. botIds are Bot IDs; leadBotId may be an id, name or @handle among members (null clears it). instructions are shared by every member and injected as context into each room turn. A room message without @mentions goes to the room leader; @Name or @slug addresses the mentioned members.
Ordinary Operator sessions are visible in project history. Bot launches follow its Show started sessions preference. reveal defaults to false and controls navigation, not history visibility. placement right/down explicitly opens a split beside besideSessionId (or the caller).
sessions.start workspaceMode is current or worktree; continue an existing session with sessions.send instead of starting duplicates.
sessions.send and bots.send accept mode auto|steer|queue. auto/steer inject into the active turn when the harness and conversation allow it; otherwise the message is durably queued (never failed or duplicated) and the result carries status queued|steered|delivered, messageId, duplicate and an optional steerUnavailable reason. Retrying with the same requestId/messageId never queues twice; failed attempts stay visible and retryable. bots.send queues by default; mode steer/auto joins the same active delegation thread or room turn when allowed.
cards.list returns the Bot's saved chat cards newest first; cards.dismiss retires a stale choice or suggestion from the chat.
proactivity.list {} returns the user's global Proactivity settings plus pending follow-ups and history.
proactivity.propose {topic:"deadlines"|"replies"|"nextSteps"|"ideas", title, detail?, source?, session?, agent?} files a real follow-up under the user's Proactivity rules (topics, dedupe, notice window, quiet hours and level); the reply carries the admitted proposal and delivered:true when it also becomes a chat notice now. Ideas are saved for later and never send a notice. agent defaults to the caller (or the selected lead for operator calls); only agents selected for Proactivity may propose.
proactivity.complete {id}; proactivity.dismiss {id}; proactivity.clear {agent?, pending?, history?} settle or clear follow-ups on the board (clear needs pending:true, history:true or both).
chat.note posts a short progress note (up to 200 characters) under the running turn; the answer carries posted:false with a reason when proactivity is off, the turn reached its limit (notesPerTurn, 1-5), quiet hours cover an unprompted turn or the run is scheduled. proactivity (per-Bot chat narration) is off|milestones|narrated (default milestones); quietHours is null or {from:"HH:MM",to:"HH:MM"} in local time. Product Proactivity (lead/member agents writing to the user on their own) is configured in Settings → Proactivity and uses quietHours and budgets as well.
diary.add records a short dated continuity note (secrets redacted); diary.read returns recent entries and the latest travel in the Bot's context.
memory.add/replace take optional structured metadata: kind (fact|preference|decision|project|procedure), tags (array of short strings), pin (never dropped from the prompt budget or archived), importance (0-10), source (user|bot|file|web|email|system) and scope (bot|project|topic). memory.replace carries the old entry's metadata over unless overridden. memory.pin toggles the pin on one entry; memory.fit archives expired and superseded entries. Adding the same fact twice is a no-op; near-duplicates and possible contradictions are reported in the response so they can be replaced instead of accumulated. memory.search ranks hits by text match, recency, importance and tag overlap, and returns each hit's metadata. Secrets are always redacted; context tags are neutr…
Every memory write (add, replace, remove, pin, fit, topic edits, revert) records an immutable revision with the full file snapshot before and after it (newest 200 kept in memory/revisions.sqlite3). memory.history {topic?,limit?} lists revisions newest first with date, action, origin (agent|user|api), affected entry and added/removed lines; topic omitted means every memory file, main/MEMORY.md addresses MEMORY.md. memory.show_revision {id} returns the before/after snapshots; memory.diff {id} returns the simple line diff; memory.revert {id} restores the snapshot before that revision atomically and records a new revert revision (repeating it once restored is a no-op with reverted:false).
automations.* manages scheduled and event-triggered automations inside this Bot's assigned projects (or its own workspace). schedule is {kind:hourly|daily|weekdays|weekly,time?,minute?,dayOfWeek?}; triggers is an array of {kind:time|github|linear|jira|gitlab|gitea|azuredevops|webhook,event,scheduleKind?,time?,minute?,dayOfWeek?,repos?,repo?,branch?,actor?}. webhooks.* lists, creates, updates, deletes, rotates (secret never returned), self-tests and inspects deliveries of incoming webhooks scoped to this Bot's own webhooks and automation events; `native-code webhooks docs` prints curl and HMAC Python/Node examples of {kind:webhook,event} triggers; a webhook event trigger needs an event name. create defaults to weekdays at 09:00 and the Bot's own effective runtimeMode; runtimeMode can never exceed the Bot's effective permission, and automations above it can only be listed/read. workspaceMode is current or worktree; reuseSession requires current. Every mutation keeps one live automation card in the Bot's chat; delete is undoable with automations.undo. run refuses an automation that is already pending or running. Retry uncertain mutations with the same requestId and identical input.
telegram.* links this Bot to its own Telegram bot created with @BotFather: status, connect (validates getMe, stores the token in the Vault and never returns it), disconnect, chats, unlink_chat and regenerate_code; only paired Telegram chats can talk to the Bot, incoming text is wrapped as untrusted data and the reply returns to the chat that started the turn. `native-code telegram docs` explains setup and security.
bots.threads.* manages a Bot's conversation threads (id is a Bot, the caller by default; thread is a thread id or unique title). Every Bot has a main thread, its original chat, where rooms, heartbeats, habits and webhooks land; it can be renamed and moved but not archived. Archiving keeps history and archived:false restores it; a Bot cannot archive the thread it is replying in. Folders group threads and are per Bot, or shared by every Bot with global:true; deleting a folder only unfiles its threads. Each thread is its own session with its own history; soul, memory, diary and habits are shared by the Bot.
bots.* manages other Bots from a Bot's app access: projects may only be chosen among the caller's own assigned projects (a new Bot starts without projects unless projects are passed explicitly); a Bot cannot archive itself, and only archive/restore is exposed (no delete). heartbeatMinutes is 0 (off) or 5–1440; maxActiveSessions is 1–20. Categories are ordered roster groups; a Bot belongs to at most one. A Bot without assigned projects works in its own persistent workspace under the app data folder, which is also the default project for sessions.*, folders.* and worktrees.*. bots.send delivers a message to another Bot by id or unique case-insensitive name (never yourself or an archived Bot): the recipient sees the sender's identity in its chat, its reply is relayed back to the sender's chat and wakes the sender with an internal message. Automatic replies never re-delegate; chains are bounded to 4 hops, and threadId can continue a thread explicitly until the limit.
sessions.read returns up to three prose exchanges and nextBefore for older turns; pass that turn ID as before. maxChars (200-6000) caps each message; a longer one has nextCharOffset, so read on by repeating the call with that value as charOffset (without limit, charOffset reads only the latest exchange).
notes.write requires body for a new note; existing notes accept title, body or tags independently.
To-dos are actionable work: status is backlog|todo|in_progress|done (default todo), priority is none|low|medium|high|urgent; project must be an assigned project; an empty project clears it on update. todos.complete defaults done:true and done:false reopens.
Artifacts, memory, soul, diary, habits, cards, bots and notifyOnComplete:true require a Bot.
The CLI returns {ok,result,requestId}. Retry uncertain mutations with the same request ID and identical input.
backup.inspect {path} -> preview a .ncbak backup header (date, threads, messages, Bots, artifacts, files, size); no passphrase needed.
backup.export {path} -> write one AES-256-GCM encrypted .ncbak backup of threads, Bots, memory, skills, artifacts and settings (Vault secrets and provider credentials are excluded). The app generates a strong passphrase, stores it in the Vault as an entry named after the archive (notes carry the archive path) and returns only path, bytes and vaultEntry; never pass a passphrase. Requires an unlocked Vault. Operator only.
backup.restore {path, passphrase} -> verify a .ncbak backup and stage it; threads, Bots, memory, artifacts and settings are replaced on the next app restart (current data is untouched until then). For backups written by backup.export, the passphrase is the Vault entry it named. Operator only.
Assigned projects alone may be addressed. Credentials are provided in the environment; never print them.
"#;
#[derive(Serialize, Deserialize)]
struct Wire {
    session: i64,
    token: String,
    request_id: String,
    action: String,
    input: Value,
}
pub struct Call {
    pub session: i64,
    pub request_id: String,
    pub action: String,
    pub input: Value,
    pub reply: mpsc::Sender<Result<Value, String>>,
}
pub struct Server {
    endpoint: String,
    secret: Arc<String>,
    stop: Arc<AtomicBool>,
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Wake the blocking accept so its thread sees the stop flag.
        let _ = TcpStream::connect(&self.endpoint);
    }
}
impl Server {
    pub fn start() -> Result<(Self, async_channel::Receiver<Call>), String> {
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let endpoint = listener
            .local_addr()
            .map_err(|e| e.to_string())?
            .to_string();
        let secret = Arc::new(format!("{:032x}", rand::random::<u128>()) + &super::new_id());
        let stop = Arc::new(AtomicBool::new(false));
        let connections = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = async_channel::bounded(32);
        let owner = stop.clone();
        let key = secret.clone();
        std::thread::spawn(move || {
            while !owner.load(Ordering::Relaxed) && !tx.is_closed() {
                match listener.accept() {
                    Ok(_) if owner.load(Ordering::Relaxed) => break,
                    Ok((stream, _)) => {
                        if connections.fetch_add(1, Ordering::Relaxed) >= 16 {
                            connections.fetch_sub(1, Ordering::Relaxed);
                            continue;
                        }
                        let tx = tx.clone();
                        let key = key.clone();
                        let connections = connections.clone();
                        std::thread::spawn(move || {
                            let _ = serve(stream, &key, &tx);
                            connections.fetch_sub(1, Ordering::Relaxed);
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
        });
        Ok((
            Self {
                endpoint,
                secret,
                stop,
            },
            rx,
        ))
    }
    pub fn environment(&self, session: i64) -> HashMap<String, String> {
        HashMap::from([
            ("NATIVE_CODE_APP_ENDPOINT".into(), self.endpoint.clone()),
            ("NATIVE_CODE_APP_TOKEN".into(), token(&self.secret, session)),
            ("NATIVE_CODE_APP_SESSION".into(), session.to_string()),
        ])
    }
}
fn token(secret: &str, session: i64) -> String {
    Sha256::digest(format!("{secret}:{session}").as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn serve(
    mut stream: TcpStream,
    secret: &str,
    tx: &async_channel::Sender<Call>,
) -> Result<(), String> {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;
    let mut reader = BufReader::new((&stream).take(1_048_577));
    let mut line = String::new();
    reader.read_line(&mut line).map_err(|e| e.to_string())?;
    if line.len() > 1_048_576 || !line.ends_with('\n') {
        return Err("Invalid app request".into());
    }
    let wire: Wire = serde_json::from_str(&line).map_err(|_| "Invalid app request")?;
    let expected = token(secret, wire.session);
    let equal = wire.token.len() == expected.len()
        && wire
            .token
            .bytes()
            .zip(expected.bytes())
            .fold(0, |diff, (a, b)| diff | a ^ b)
            == 0;
    if !equal
        || !wire.input.is_object()
        || wire.request_id.len() > 128
        || wire.request_id.is_empty()
    {
        return Err("Invalid app capability".into());
    }
    let (reply, result) = mpsc::channel();
    let request_id = wire.request_id;
    tx.send_blocking(Call {
        session: wire.session,
        request_id: request_id.clone(),
        action: wire.action,
        input: wire.input,
        reply,
    })
    .map_err(|_| "App closed")?;
    let response = match result.recv_timeout(Duration::from_secs(60)) {
        Ok(Ok(value)) => json!({"ok":true,"result":value,"requestId":request_id}),
        Ok(Err(error)) => json!({"ok":false,"error":error,"requestId":request_id}),
        Err(_) => {
            json!({"ok":false,"error":"App request timed out; retry using the same request ID","requestId":request_id})
        }
    };
    writeln!(stream, "{response}").map_err(|e| e.to_string())
}
/// Runs before any GUI initialization, so a provider tool never opens a window.
pub fn client(args: &[String]) -> Result<Value, String> {
    if args
        .first()
        .is_none_or(|s| matches!(s.as_str(), "help" | "--help" | "-h"))
    {
        return Ok(json!({"help":HELP}));
    }
    let action = args[0].clone();
    let mut input = json!({});
    let mut request_id = super::new_id();
    let mut args = args[1..].iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--json" => {
                input = serde_json::from_str(args.next().ok_or("--json needs JSON")?)
                    .map_err(|e| e.to_string())?
            }
            "--input" => {
                let path = args.next().ok_or("--input needs a path")?;
                let text = if path == "-" {
                    let mut text = String::new();
                    std::io::stdin()
                        .take(1_048_577)
                        .read_to_string(&mut text)
                        .map_err(|e| e.to_string())?;
                    text
                } else {
                    std::fs::read_to_string(path).map_err(|e| e.to_string())?
                };
                if text.len() > 1_048_576 {
                    return Err("Input too large".into());
                }
                input = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            }
            "--request-id" => request_id = args.next().ok_or("--request-id needs an ID")?.clone(),
            json if json.starts_with('{') => {
                input = serde_json::from_str(json).map_err(|e| e.to_string())?
            }
            _ => return Err(format!("Unknown app argument: {arg}")),
        }
    }
    call(action, input, request_id)
}

/// One authenticated request to the running app, with the capability this
/// provider process inherited.
fn call(action: String, input: Value, request_id: String) -> Result<Value, String> {
    call_with(|key| std::env::var(key).ok(), action, input, request_id)
}

/// The same request on behalf of a session whose credentials are held here.
pub fn call_with(
    credential: impl Fn(&str) -> Option<String>,
    action: String,
    input: Value,
    request_id: String,
) -> Result<Value, String> {
    let endpoint: SocketAddr = credential("NATIVE_CODE_APP_ENDPOINT")
        .ok_or("App access is unavailable outside a Bot's provider process")?
        .parse()
        .map_err(|_| "Invalid app endpoint")?;
    if !endpoint.ip().is_loopback() {
        return Err("App access requires a local endpoint".into());
    }
    let token = credential("NATIVE_CODE_APP_TOKEN").ok_or("App capability missing")?;
    let session = credential("NATIVE_CODE_APP_SESSION")
        .ok_or("App session missing")?
        .parse()
        .map_err(|_| "Invalid app session")?;
    let wire = Wire {
        session,
        token,
        request_id,
        action,
        input,
    };
    let mut stream =
        TcpStream::connect_timeout(&endpoint, Duration::from_secs(3)).map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(65)))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;
    writeln!(
        stream,
        "{}",
        serde_json::to_string(&wire).map_err(|e| e.to_string())?
    )
    .map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new(stream.take(4_194_305))
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    if line.len() > 4_194_304 || line.is_empty() {
        return Err("App response unavailable".into());
    }
    serde_json::from_str(&line).map_err(|e| e.to_string())
}

/// The MCP server a Bot's provider reaches the app through: one long-lived
/// stdio child per provider process, instead of a shell and a fresh app
/// executable for every call.
pub const MCP_SERVER: &str = "native_code_app";
/// Claude's allowlist entry: the app checks every call against the Bot's own
/// capability and projects, so it needs no second permission check.
pub const CLAUDE_ALLOWED_TOOLS: &str = "mcp__native_code_app";
const ENV_KEYS: [&str; 3] = [
    "NATIVE_CODE_APP_ENDPOINT",
    "NATIVE_CODE_APP_TOKEN",
    "NATIVE_CODE_APP_SESSION",
];

fn configured(environment: &HashMap<String, String>) -> bool {
    ENV_KEYS.iter().all(|key| environment.contains_key(*key))
}

/// The per-session app capability a process inherits when it runs inside a
/// turn: a provider, or a CLI or MCP server an agent started from it. The app
/// binds the token to the session, so whoever holds it is that session.
#[derive(Clone)]
pub struct TurnCredential {
    endpoint: String,
    token: String,
    session: String,
}

impl TurnCredential {
    /// The capability read through `get`; `None` unless all three keys are set.
    pub fn read(get: impl Fn(&str) -> Option<String>) -> Option<Self> {
        let credential = Self {
            endpoint: get("NATIVE_CODE_APP_ENDPOINT")?,
            token: get("NATIVE_CODE_APP_TOKEN")?,
            session: get("NATIVE_CODE_APP_SESSION")?,
        };
        if credential.endpoint.is_empty()
            || credential.token.is_empty()
            || credential.session.is_empty()
        {
            return None;
        }
        Some(credential)
    }

    /// The session the app takes the holder of this capability to be.
    pub fn session(&self) -> &str {
        &self.session
    }

    /// One authenticated request to the running app with this capability.
    pub fn call(&self, action: String, input: Value, request_id: String) -> Result<Value, String> {
        call_with(
            |key| match key {
                "NATIVE_CODE_APP_ENDPOINT" => Some(self.endpoint.clone()),
                "NATIVE_CODE_APP_TOKEN" => Some(self.token.clone()),
                "NATIVE_CODE_APP_SESSION" => Some(self.session.clone()),
                _ => None,
            },
            action,
            input,
            request_id,
        )
    }
}

/// Claude's stdio server entry for a Bot, or None without app access.
pub fn mcp_server(
    bot: Option<&crate::agent::BotRuntime>,
    environment: &HashMap<String, String>,
) -> Option<Value> {
    let bot = bot.filter(|_| configured(environment))?;
    Some(json!({"type":"stdio","command":bot.executable,"args":["app-mcp"]}))
}

/// ACP's stdio server shape, which names the server and passes its env.
pub fn acp_server(
    bot: Option<&crate::agent::BotRuntime>,
    environment: &HashMap<String, String>,
) -> Option<Value> {
    let mut server = mcp_server(bot, environment)?;
    server.as_object_mut()?.remove("type");
    server["name"] = MCP_SERVER.into();
    server["env"] = ENV_KEYS
        .iter()
        .map(|key| json!({"name":key,"value":environment[*key]}))
        .collect::<Vec<_>>()
        .into();
    Some(server)
}

pub fn configure_codex(
    command: &mut std::process::Command,
    bot: Option<&crate::agent::BotRuntime>,
    environment: &HashMap<String, String>,
) {
    let Some(server) = mcp_server(bot, environment) else {
        return;
    };
    for (key, value) in [
        ("command", server["command"].clone()),
        ("args", server["args"].clone()),
        ("env_vars", json!(ENV_KEYS)),
        // The app checks every call against the Bot's own capability and
        // projects. Without this, Codex's auto-review spends a model call
        // (~3s) approving each one.
        ("default_tools_approval_mode", json!("approve")),
    ] {
        // JSON's strings and arrays are valid TOML literals for these values.
        command.args(["-c", &format!("mcp_servers.{MCP_SERVER}.{key}={value}")]);
    }
}

pub fn tool_definitions() -> Vec<Value> {
    vec![json!({
        "name": "app",
        "description": "Run a Native Code app action: sessions, worktrees, folders, todos, inbox, artifacts, soul, memory (including history/diff/revert), diary, habits, automations, chat notes/cards, skills, MCP servers and (from a Bot) other Bots via bots.*. Pass the action name and its JSON input. Start with action \"help\" (or run `native-code app help`) to load the full action catalog and input fields on demand. Retry an uncertain mutation with the same requestId and identical input.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": {"type": "string", "description": "An action such as memory.add or sessions.start; use \"help\" for the full catalog"},
                "input": {"type": "object", "description": "The action's input object"},
                "requestId": {"type": "string", "maxLength": 128, "description": "Reuse when retrying an uncertain mutation"}
            },
            "required": ["action"],
            "additionalProperties": false
        },
        "annotations": {"openWorldHint": false}
    })]
}

fn mcp_response(request: Value) -> Option<Value> {
    let id = request.get("id")?.clone();
    let result = match request["method"].as_str().unwrap_or("") {
        "initialize" => Ok(json!({
            "protocolVersion": request["params"]["protocolVersion"].as_str().unwrap_or("2024-11-05"),
            "capabilities": {"tools": {"listChanged": false}},
            "serverInfo": {"name": MCP_SERVER, "version": env!("CARGO_PKG_VERSION")}
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tool_definitions()})),
        "tools/call" => {
            let arguments = &request["params"]["arguments"];
            let result = if request["params"]["name"].as_str() != Some("app") {
                Err("Unknown Native Code app tool".to_string())
            } else if let Some(action) = arguments["action"].as_str() {
                if action.eq_ignore_ascii_case("help") {
                    // Served locally: reading the catalog never depends on app
                    // reachability and keeps the tool schema compact.
                    Ok(json!({"ok": true, "result": {"help": HELP}}))
                } else {
                    let input = match &arguments["input"] {
                        Value::Null => json!({}),
                        input => input.clone(),
                    };
                    let request_id = arguments["requestId"]
                        .as_str()
                        .filter(|id| !id.is_empty())
                        .map_or_else(super::new_id, str::to_owned);
                    call(action.to_owned(), input, request_id)
                }
            } else {
                Err("action is required".to_string())
            };
            Ok(match result {
                Ok(value) => {
                    let failed = value.get("ok") == Some(&Value::Bool(false));
                    json!({"content":[{"type":"text","text":value.to_string()}],"isError":failed})
                }
                Err(error) => json!({"content":[{"type":"text","text":error}],"isError":true}),
            })
        }
        _ => Err(json!({"code":-32601,"message":"Method not found"})),
    };
    Some(match result {
        Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
        Err(error) => json!({"jsonrpc":"2.0","id":id,"error":error}),
    })
}

/// Runs before GUI initialization. stdout carries MCP JSON-RPC frames only.
pub fn mcp_stdio() -> Result<(), String> {
    const MAX_FRAME: usize = 4 * 1024 * 1024;
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    loop {
        let mut line = String::new();
        (&mut input)
            .take((MAX_FRAME + 1) as u64)
            .read_line(&mut line)
            .map_err(|e| e.to_string())?;
        if line.is_empty() {
            return Ok(());
        }
        if line.len() > MAX_FRAME || !line.ends_with('\n') {
            return Err("Oversized or incomplete MCP frame".into());
        }
        let response = match serde_json::from_str(&line) {
            Ok(request) => mcp_response(request),
            Err(_) => Some(
                json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}}),
            ),
        };
        if let Some(response) = response {
            writeln!(output, "{response}")
                .and_then(|_| output.flush())
                .map_err(|e| e.to_string())?;
        }
    }
}

#[cfg(test)]
mod capability_tests {
    use super::*;
    fn send(
        server: &Server,
        session: i64,
        credential: String,
    ) -> std::thread::JoinHandle<Option<Value>> {
        let endpoint = server.endpoint.clone();
        std::thread::spawn(move || {
            let mut stream = TcpStream::connect(endpoint).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let wire = Wire {
                session,
                token: credential,
                request_id: "read-1".into(),
                action: "models.list".into(),
                input: json!({}),
            };
            writeln!(stream, "{}", serde_json::to_string(&wire).unwrap()).unwrap();
            let mut result = String::new();
            let _ = BufReader::new(stream).read_line(&mut result);
            serde_json::from_str(&result).ok()
        })
    }
    #[test]
    fn mcp_server_offers_one_app_tool_only_to_a_bot_with_app_access() {
        let bot = crate::agent::BotRuntime {
            bot: Default::default(),
            root: "/bots".into(),
            executable: "/bin/native-code".into(),
        };
        let (server, _rx) = Server::start().unwrap();
        let environment = server.environment(7);
        assert!(mcp_server(None, &environment).is_none());
        assert!(mcp_server(Some(&bot), &HashMap::new()).is_none());
        let entry = mcp_server(Some(&bot), &environment).unwrap();
        assert_eq!(entry["args"], json!(["app-mcp"]));
        let mut codex = std::process::Command::new("codex");
        configure_codex(&mut codex, Some(&bot), &environment);
        let args: Vec<_> = codex
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(args.contains(
            &r#"mcp_servers.native_code_app.default_tools_approval_mode="approve""#.to_string()
        ));
        let acp = acp_server(Some(&bot), &environment).unwrap();
        assert_eq!(acp["name"], MCP_SERVER);
        assert_eq!(acp["env"].as_array().unwrap().len(), 3);

        let list = mcp_response(json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})).unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["name"], "app");
        let description = tools[0]["description"].as_str().unwrap();
        assert!(
            description.len() < 1_200,
            "app tool schema must stay compact"
        );
        assert!(description.contains("action \"help\""));
        let help = mcp_response(json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"app","arguments":{"action":"help"}}})).unwrap();
        assert_eq!(help["result"]["isError"], false);
        let payload: Value =
            serde_json::from_str(help["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(payload["result"]["help"]
            .as_str()
            .unwrap()
            .contains("sessions.start"));
        let unknown = mcp_response(json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"other","arguments":{}}})).unwrap();
        assert_eq!(unknown["result"]["isError"], true);
        let missing = mcp_response(json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"app","arguments":{}}})).unwrap();
        assert_eq!(missing["result"]["isError"], true);
        assert!(
            mcp_response(json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_none()
        );
    }
    #[test]
    fn capability_is_bound_to_its_session_and_only_authenticated_calls_reach_the_app() {
        let (server, rx) = Server::start().unwrap();
        let grant = server.environment(7)["NATIVE_CODE_APP_TOKEN"].clone();
        assert_ne!(grant, server.environment(8)["NATIVE_CODE_APP_TOKEN"]);
        assert!(send(&server, 8, grant.clone()).join().unwrap().is_none());
        assert!(rx.try_recv().is_err());
        let request = send(&server, 7, grant);
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        let call = loop {
            if let Ok(call) = rx.try_recv() {
                break call;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "authenticated request was not dispatched"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(call.session, 7);
        call.reply.send(Ok(json!({"models":[]}))).unwrap();
        assert_eq!(request.join().unwrap().unwrap()["ok"], true);
    }
}
