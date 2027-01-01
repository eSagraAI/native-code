//! User-level external app access: a loopback grant server inside the running
//! app, and the stdio MCP server that external clients (Claude Desktop, Cursor,
//! other agents) spawn with `native-code mcp serve`.
//!
//! The app writes a grant file next to its database holding a loopback endpoint
//! and a bearer token. The MCP server discovers that file and forwards tool
//! calls over the same one-line JSON wire protocol the in-app bridges use.
//! Calls reach the app as session 0, which no real thread or Bot chat ever has,
//! and are checked against the external action whitelist before any mutation.
//! A CLI or MCP server that an agent starts from inside a turn inherits that
//! turn's per-session capability instead; the app then takes it for the
//! session it is, so it sees only its own scope and never resolves its own
//! requests. It never falls back to the grant: that would shed its identity.
//! The grant file is the capability: it lives in the user's own data directory
//! (owner-only on Unix, user-profile ACL on Windows), so reading it requires the
//! same access as reading the session database itself. The token is never
//! logged or printed.

use crate::bot::bridge::TurnCredential;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Arc, Mutex,
    },
    time::Duration,
};

pub const MCP_SERVER: &str = "native_code";
pub const GRANT_FILE: &str = "external-access.json";
/// The caller session external grants arrive as. Real threads and Bot chats
/// always have positive IDs, so session 0 never collides with their receipt
/// bookkeeping in the app.
pub const EXTERNAL_SESSION: i64 = 0;
const MAX_REQUEST: usize = 1_048_576;
const MAX_RESPONSE: usize = 4_194_304;
const MAX_FRAME: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Grant {
    pub endpoint: String,
    pub token: String,
}

#[derive(Serialize, Deserialize)]
struct Wire {
    token: String,
    request_id: String,
    action: String,
    input: Value,
}

/// One-shot event wait registered by `events.wait`: fires on the next
/// busy-to-idle transition of the watched session.
struct Watch {
    busy: bool,
    seen_busy: bool,
    title: String,
    waiters: Vec<mpsc::Sender<Value>>,
}

/// The app-side external access server. The accept thread holds only the stop
/// flag and the token, never the Server itself, so dropping it still cleans up.
pub struct Server {
    endpoint: String,
    token: String,
    stop: Arc<AtomicBool>,
    grant_path: PathBuf,
    watch: Mutex<HashMap<i64, Watch>>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Wake the blocking accept so its thread sees the stop flag.
        let _ = TcpStream::connect(&self.endpoint);
        // Only remove the grant if it is still ours: a newer app instance may
        // have overwritten it with its own token.
        let ours = std::fs::read_to_string(&self.grant_path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Grant>(&raw).ok())
            .is_some_and(|grant| grant.token == self.token);
        if ours {
            let _ = std::fs::remove_file(&self.grant_path);
        }
    }
}

impl Server {
    /// Binds a loopback listener and writes the grant file. Calls arrive on the
    /// returned receiver as `bot::bridge::Call` with session `EXTERNAL_SESSION`.
    pub fn start(
        grant_path: &Path,
    ) -> Result<(Self, async_channel::Receiver<crate::bot::bridge::Call>), String> {
        // Never replace a grant that still answers: another live app instance
        // owns this capability, even if it skipped the single-instance guard
        // (older build or direct test). A crashed instance leaves a dead
        // endpoint and is replaced normally.
        if let Ok(existing) = read_grant(grant_path) {
            if grant_is_live(&existing) {
                return Err(format!(
                    "Another running Native Code instance already serves external access at {}",
                    existing.endpoint
                ));
            }
        }
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let endpoint = listener
            .local_addr()
            .map_err(|e| e.to_string())?
            .to_string();
        let token = format!("{:032x}", rand::random::<u128>()) + &crate::bot::new_id();
        write_grant(
            grant_path,
            &Grant {
                endpoint: endpoint.clone(),
                token: token.clone(),
            },
        )?;
        let stop = Arc::new(AtomicBool::new(false));
        let connections = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = async_channel::bounded(32);
        let owner = stop.clone();
        let key = token.clone();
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
                token,
                stop,
                grant_path: grant_path.to_path_buf(),
                watch: Mutex::new(HashMap::new()),
            },
            rx,
        ))
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// Registers a one-shot waiter for the next busy-to-idle transition of
    /// `session`. `busy` is the session's current state; `title` travels with
    /// the event.
    pub fn waiter(&self, session: i64, busy: bool, title: &str) -> mpsc::Receiver<Value> {
        let (tx, rx) = mpsc::channel();
        let mut watch = self.watch.lock().unwrap();
        let entry = watch.entry(session).or_insert_with(|| Watch {
            busy,
            seen_busy: false,
            title: title.to_owned(),
            waiters: Vec::new(),
        });
        entry.busy = busy;
        entry.title = title.to_owned();
        entry.waiters.push(tx);
        rx
    }

    /// Called by the app on every session change. Fires waiters when a watched
    /// session settles from busy to idle, then re-arms from the idle state.
    pub fn session_changed(&self, session: i64, busy: bool, title: &str) {
        let mut watch = self.watch.lock().unwrap();
        let Some(entry) = watch.get_mut(&session) else {
            return;
        };
        entry.title = title.to_owned();
        let was_busy = entry.busy || entry.seen_busy;
        entry.busy = busy;
        entry.seen_busy = entry.seen_busy || busy;
        if was_busy && !busy && !entry.waiters.is_empty() {
            let event = json!({"type":"session.idle","sessionId":session,"title":entry.title});
            for waiter in entry.waiters.drain(..) {
                let _ = waiter.send(event.clone());
            }
            entry.seen_busy = false;
        }
    }
}

/// Whether a grant still has a listener behind it. Only loopback endpoints are
/// ours; a refused or missing listener means the previous instance died and
/// its grant is safe to replace.
fn grant_is_live(grant: &Grant) -> bool {
    let Ok(endpoint) = grant.endpoint.parse::<std::net::SocketAddr>() else {
        return false;
    };
    if !endpoint.ip().is_loopback() {
        return false;
    }
    // A live loopback listener accepts immediately; on Windows a refused
    // loopback connect only returns after the TCP retry, so a short timeout
    // keeps startup from waiting a quarter second on a dead grant left by a
    // previous crash.
    TcpStream::connect_timeout(&endpoint, Duration::from_millis(60)).is_ok()
}

fn write_grant(path: &Path, grant: &Grant) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    // Unique temp next to the destination; rename replaces it in one step on
    // POSIX and Windows, with no window where the grant is absent.
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| GRANT_FILE.to_owned());
    let temp = path.with_file_name(format!(".{name}.{}.tmp", crate::bot::new_id()));
    let write = || -> Result<(), String> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temp).map_err(|e| e.to_string())?;
        file.write_all(
            serde_json::to_string(grant)
                .map_err(|e| e.to_string())?
                .as_bytes(),
        )
        .map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        drop(file);
        std::fs::rename(&temp, path).map_err(|e| e.to_string())
    };
    let result = write();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

fn serve(
    mut stream: TcpStream,
    token: &str,
    tx: &async_channel::Sender<crate::bot::bridge::Call>,
) -> Result<(), String> {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;
    let mut reader = BufReader::new((&stream).take((MAX_REQUEST + 1) as u64));
    let mut line = String::new();
    reader.read_line(&mut line).map_err(|e| e.to_string())?;
    if line.len() > MAX_REQUEST || !line.ends_with('\n') {
        return Err("Invalid external app request".into());
    }
    let wire: Wire = serde_json::from_str(&line).map_err(|_| "Invalid external app request")?;
    let equal = wire.token.len() == token.len()
        && wire
            .token
            .bytes()
            .zip(token.bytes())
            .fold(0, |diff, (a, b)| diff | a ^ b)
            == 0;
    if !equal
        || !wire.input.is_object()
        || wire.request_id.len() > 128
        || wire.request_id.is_empty()
        || !wire
            .request_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err("Invalid external app capability".into());
    }
    let (reply, result) = mpsc::channel();
    let request_id = wire.request_id;
    tx.send_blocking(crate::bot::bridge::Call {
        session: EXTERNAL_SESSION,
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

/// The development data directory, mirroring the app's own resolution so the
/// MCP server finds a development instance's grant without configuration.
fn dev_data_dir() -> PathBuf {
    if let Some(path) = std::env::var_os("NATIVE_CODE_DATA_DIR") {
        return path.into();
    }
    #[cfg(target_os = "macos")]
    let base = PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
        .join("Library/Application Support");
    #[cfg(windows)]
    let base = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default());
    #[cfg(not(any(target_os = "macos", windows)))]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share")
        });
    base.join("Native Code Development")
}

/// Grant file candidates, most explicit first.
fn grant_candidates(explicit: Option<&Path>) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut push = |path: PathBuf| {
        if !paths.contains(&path) {
            paths.push(path);
        }
    };
    if let Some(path) = explicit {
        push(path.to_path_buf());
    }
    if let Some(path) = std::env::var_os("NATIVE_CODE_MCP_GRANT") {
        push(PathBuf::from(path));
    }
    if std::env::var_os("NATIVE_CODE_DATA_DIR").is_some() {
        push(dev_data_dir().join(GRANT_FILE));
    }
    push(dev_data_dir().join(GRANT_FILE));
    if let Some(parent) = crate::store::desktop_database().parent() {
        push(parent.join(GRANT_FILE));
    }
    paths
}

fn read_grant(path: &Path) -> Result<Grant, String> {
    let raw = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&raw).map_err(|e| format!("{}: {e}", path.display()))
}

/// How a client reaches the app, which decides who the app takes the caller
/// to be. Each call opens a fresh loopback connection, like the in-app
/// app-access CLI does.
#[derive(Clone)]
enum Transport {
    /// The user-level grant. The caller is an external client (session 0): it
    /// sees every pending request and can only grant with the user's opt-in.
    Grant(Grant),
    /// The per-session capability of the turn this process runs inside. The
    /// app binds the token to that session, so the caller is identified: it
    /// sees only its own scope and never resolves its own requests.
    Turn(TurnCredential),
}

/// A client of the running app: an external one, or one that runs inside a
/// turn and is known to the app as that turn's session.
#[derive(Clone)]
pub struct Client {
    transport: Transport,
}

impl Client {
    /// Finds a running app: tries each grant candidate and pings it. The error
    /// lists every path tried so the user can act on it.
    pub fn discover(explicit: Option<&Path>) -> Result<Self, String> {
        Self::discover_with(|key| std::env::var(key).ok(), explicit)
    }

    /// The same lookup with the environment read through `get`. Inside a turn
    /// the inherited capability names the caller, and if the app no longer
    /// accepts it (the turn ended) the lookup fails: falling back to the grant
    /// would let an agent shed its identity and answer as an external client.
    fn discover_with(
        get: impl Fn(&str) -> Option<String>,
        explicit: Option<&Path>,
    ) -> Result<Self, String> {
        if let Some(turn) = TurnCredential::read(get) {
            let client = Self {
                transport: Transport::Turn(turn),
            };
            return match client.call("ping", json!({}), &crate::bot::new_id()) {
                Ok(_) => Ok(client),
                Err(error) => Err(format!(
                    "This process runs inside a Native Code turn whose capability the app no longer accepts ({error}); it cannot fall back to the external grant"
                )),
            };
        }
        let candidates = grant_candidates(explicit);
        let mut tried = Vec::new();
        for path in &candidates {
            let Ok(grant) = read_grant(path) else {
                continue;
            };
            tried.push(path.display().to_string());
            let client = Self {
                transport: Transport::Grant(grant),
            };
            if client
                .call("ping", json!({}), &crate::bot::new_id())
                .is_ok()
            {
                return Ok(client);
            }
        }
        if tried.is_empty() {
            Err(format!(
                "Native Code is not running (no {GRANT_FILE} found). Open Native Code and try again. Looked in: {}",
                candidates
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        } else {
            Err(format!(
                "Native Code accepted no connection at: {}. Is the app running with external access enabled (NATIVE_CODE_DISABLE_EXTERNAL_ACCESS unset)?",
                tried.join(", ")
            ))
        }
    }

    pub fn from_grant(grant: Grant) -> Self {
        Self {
            transport: Transport::Grant(grant),
        }
    }

    /// One authenticated request to the running app.
    pub fn call(&self, action: &str, input: Value, request_id: &str) -> Result<Value, String> {
        match &self.transport {
            Transport::Turn(turn) => {
                envelope(turn.call(action.to_owned(), input, request_id.to_owned())?)
            }
            Transport::Grant(grant) => self.call_grant(grant, action, input, request_id),
        }
    }

    /// One request with the user-level grant.
    fn call_grant(
        &self,
        grant: &Grant,
        action: &str,
        input: Value,
        request_id: &str,
    ) -> Result<Value, String> {
        let endpoint: std::net::SocketAddr = grant
            .endpoint
            .parse()
            .map_err(|_| "Invalid app endpoint in grant file")?;
        if !endpoint.ip().is_loopback() {
            return Err("External app access requires a local endpoint".into());
        }
        let wire = Wire {
            token: grant.token.clone(),
            request_id: request_id.to_owned(),
            action: action.to_owned(),
            input,
        };
        let mut stream =
            TcpStream::connect_timeout(&endpoint, Duration::from_secs(3)).map_err(|e| {
                format!("Cannot reach the running Native Code app: {e}. Is it still open?")
            })?;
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
        BufReader::new(stream.take((MAX_RESPONSE + 1) as u64))
            .read_line(&mut line)
            .map_err(|e| e.to_string())?;
        if line.len() > MAX_RESPONSE || line.is_empty() {
            return Err("App response unavailable".into());
        }
        envelope(serde_json::from_str(&line).map_err(|e| e.to_string())?)
    }
}

/// Unwraps the app's reply envelope into the action's result or its error.
fn envelope(response: Value) -> Result<Value, String> {
    if response["ok"] == true {
        Ok(response["result"].clone())
    } else {
        Err(response["error"]
            .as_str()
            .unwrap_or("App request failed")
            .to_owned())
    }
}

/// Field and type whitelist for external actions, checked in the app before any
/// mutation. Required-field presence is checked by each action's handler.
pub fn validate(action: &str, input: &Value) -> Result<(), String> {
    let fields = match action {
        "ping" | "projects.list" => "",
        "sessions.list" => "project includeArchived",
        "sessions.read" => "sessionId before limit maxChars charOffset",
        "sessions.start" => {
            "prompt project harness model modelSettings effort runtimeMode title draft workspaceMode worktreeBase worktreeCwd"
        }
        "sessions.send" => "sessionId prompt mode",
        "sessions.stop" | "sessions.archive" | "sessions.delete" => "sessionId",
        "worktrees.list" => "project",
        "bots.list" => "includeArchived",
        "bots.read" | "bots.archive" | "bots.restore" => "id",
        "bots.create" => {
            "name mascot color projects proactivity notesPerTurn quietHours heartbeatMinutes maxActiveSessions showStartedSessionsInSidebar useSidebarFolders subsessions fallback pinned category"
        }
        "bots.update" => {
            "id name mascot color projects proactivity notesPerTurn quietHours heartbeatMinutes maxActiveSessions showStartedSessionsInSidebar useSidebarFolders subsessions fallback pinned category"
        }
        "bots.categories.list" => "",
        "bots.categories.create" => "name",
        "bots.categories.rename" => "id name newName",
        "bots.categories.delete" => "id name",
        "bots.categories.reorder" => "order",
        "bots.groups.list" => "",
        "bots.groups.read" | "bots.groups.delete" => "id name",
        "bots.groups.create" => "name mascot color botIds leadBotId instructions",
        "bots.groups.update" => "id name mascot color botIds leadBotId instructions",
        "bots.send" => "id text botThread mode",
        "bots.chat" => "id before limit maxChars charOffset",
        "bots.cards.list" => "id limit",
        "bots.cards.dismiss" => "id cardId",
        "bots.diary.read" => "id limit",
        "events.wait" => "sessionId timeoutMs",
        "automations.read" | "automations.run" => "id",
        "inbox.list" => "kind botId sessionId limit",
        "inbox.resolve" => "id action answers option",
        _ => return Err("Unknown external action".into()),
    };
    for (key, value) in input.as_object().ok_or("Input must be an object")? {
        if !fields.split_whitespace().any(|f| f == key) {
            return Err(format!("{action} does not take {key}"));
        }
        if [
            "draft",
            "includeArchived",
            "showStartedSessionsInSidebar",
            "useSidebarFolders",
            "pinned",
        ]
        .contains(&key.as_str())
            && !value.is_boolean()
        {
            return Err(format!("{key} must be true or false"));
        }
        if [
            "limit",
            "maxChars",
            "charOffset",
            "heartbeatMinutes",
            "maxActiveSessions",
            "notesPerTurn",
            "timeoutMs",
        ]
        .contains(&key.as_str())
            && value.as_u64().is_none()
        {
            return Err(format!("{key} must be a non-negative integer"));
        }
        if key == "before" && !value.is_string() && value.as_u64().is_none() {
            return Err("before must be a turn ID".into());
        }
        if matches!(key.as_str(), "id" | "sessionId")
            && !value.is_string()
            && value.as_i64().is_none()
        {
            return Err(format!("{key} must be an ID"));
        }
        if action.starts_with("bots.")
            && key == "id"
            && value.as_str().is_none_or(|s| s.trim().is_empty())
        {
            return Err("id must be a Bot ID string".into());
        }
        if action.starts_with("automations.")
            && key == "id"
            && value.as_str().is_none_or(|s| s.trim().is_empty())
        {
            return Err("id must be an Automation ID string".into());
        }
        if key == "cardId" && value.as_str().is_none_or(|s| s.trim().is_empty()) {
            return Err("cardId must be a card ID string".into());
        }
        if key == "mode"
            && value
                .as_str()
                .and_then(crate::delivery::SendMode::parse)
                .is_none()
        {
            return Err("mode must be auto, steer or queue".into());
        }
        if key == "botThread"
            && value
                .as_str()
                .is_none_or(|thread| thread.trim().is_empty() || thread.len() > 128)
        {
            return Err("botThread must be a non-empty string of at most 128 bytes".into());
        }
        if ![
            "draft",
            "includeArchived",
            "showStartedSessionsInSidebar",
            "useSidebarFolders",
            "pinned",
            "category",
            "order",
            "before",
            "limit",
            "maxChars",
            "charOffset",
            "heartbeatMinutes",
            "maxActiveSessions",
            "notesPerTurn",
            "quietHours",
            "timeoutMs",
            "id",
            "sessionId",
            "cardId",
            "modelSettings",
            "projects",
            "subsessions",
            "fallback",
            "botIds",
            "leadBotId",
            "instructions",
        ]
        .contains(&key.as_str())
            && !value.is_string()
        {
            return Err(format!("{key} must be text"));
        }
        if key == "projects"
            && value.as_array().is_none_or(|paths| {
                paths.len() > 20
                    || paths.iter().any(|path| {
                        path.as_str()
                            .is_none_or(|p| p.trim().is_empty() || p.len() > 4096)
                    })
            })
        {
            return Err("projects must be an array of up to 20 project paths".into());
        }
        if key == "category"
            && !value.is_null()
            && value.as_str().is_none_or(|target| target.len() > 256)
        {
            return Err("category must be null or a category id or name".into());
        }
        if key == "botIds"
            && value.as_array().is_none_or(|items| {
                items.len() > crate::bot::room::MAX_GROUP_MEMBERS
                    || items.iter().any(|item| {
                        item.as_str()
                            .is_none_or(|id| id.trim().is_empty() || id.len() > 128)
                    })
            })
        {
            return Err(format!(
                "botIds must be an array of up to {} Bot IDs",
                crate::bot::room::MAX_GROUP_MEMBERS
            ));
        }
        if key == "leadBotId"
            && !value.is_null()
            && value
                .as_str()
                .is_none_or(|lead| lead.trim().is_empty() || lead.len() > 128)
        {
            return Err("leadBotId must be null or a Bot ID, name or @handle".into());
        }
        if key == "order"
            && value.as_array().is_none_or(|items| {
                items.len() > crate::bot::MAX_CATEGORIES
                    || items.iter().any(|item| {
                        item.as_str()
                            .is_none_or(|name| name.trim().is_empty() || name.len() > 256)
                    })
            })
        {
            return Err("order must be an array of category ids or names".into());
        }
        if key == "subsessions"
            && !value.is_null()
            && value.as_object().is_none_or(|object| {
                object
                    .keys()
                    .any(|k| !matches!(k.as_str(), "harness" | "model" | "effort"))
                    || object.values().any(|v| {
                        !v.is_null()
                            && v.as_str()
                                .is_none_or(|s| s.trim().is_empty() || s.len() > 256)
                    })
            })
        {
            return Err(
                "subsessions must be null or an object with harness, model and effort".into(),
            );
        }
        if key == "fallback" {
            crate::agent::fallback_from_json(value)?;
        }
    }
    if let Some(name) = input.get("name") {
        if name.as_str().is_none_or(|s| s.chars().count() > 40) {
            return Err("name must be at most 40 characters".into());
        }
    }
    if let Some(new_name) = input.get("newName") {
        let valid = new_name.as_str().is_some_and(|name| {
            let trimmed = name.trim();
            !trimmed.is_empty() && trimmed.chars().count() <= crate::bot::MAX_CATEGORY_NAME_CHARS
        });
        if !valid {
            return Err(format!(
                "newName must contain 1–{} characters",
                crate::bot::MAX_CATEGORY_NAME_CHARS
            ));
        }
    }
    if matches!(
        action,
        "bots.groups.read" | "bots.groups.delete" | "bots.groups.update"
    ) && input
        .get("id")
        .and_then(Value::as_str)
        .is_none_or(|id| id.trim().is_empty())
        && input
            .get("name")
            .and_then(Value::as_str)
            .is_none_or(|name| name.trim().is_empty())
    {
        return Err(format!("{action} needs id or name"));
    }
    if action == "bots.groups.create"
        && input
            .get("name")
            .and_then(Value::as_str)
            .is_none_or(|name| name.trim().is_empty())
    {
        return Err("bots.groups.create needs a room name".into());
    }
    if action == "bots.groups.create"
        && input
            .get("botIds")
            .and_then(Value::as_array)
            .is_none_or(|ids| ids.is_empty())
    {
        return Err("bots.groups.create needs botIds".into());
    }
    if let Some(instructions) = input.get("instructions") {
        if instructions.as_str().is_none_or(|text| {
            text.chars().count() > crate::bot::room::MAX_GROUP_INSTRUCTIONS_CHARS
        }) {
            return Err(format!(
                "instructions must be at most {} characters",
                crate::bot::room::MAX_GROUP_INSTRUCTIONS_CHARS
            ));
        }
    }
    if action == "bots.categories.create"
        && input
            .get("name")
            .and_then(Value::as_str)
            .is_none_or(|name| name.trim().is_empty())
    {
        return Err("bots.categories.create needs a category name".into());
    }
    if action == "bots.categories.rename"
        && input
            .get("id")
            .and_then(Value::as_str)
            .is_none_or(|id| id.trim().is_empty())
        && input
            .get("name")
            .and_then(Value::as_str)
            .is_none_or(|name| name.trim().is_empty())
    {
        return Err("bots.categories.rename needs id or name".into());
    }
    if action == "bots.categories.rename"
        && input
            .get("newName")
            .and_then(Value::as_str)
            .is_none_or(|name| name.trim().is_empty())
    {
        return Err("bots.categories.rename needs newName".into());
    }
    if action == "bots.categories.delete"
        && input
            .get("id")
            .and_then(Value::as_str)
            .is_none_or(|id| id.trim().is_empty())
        && input
            .get("name")
            .and_then(Value::as_str)
            .is_none_or(|name| name.trim().is_empty())
    {
        return Err("bots.categories.delete needs id or name".into());
    }
    if let Some(color) = input.get("color") {
        let valid = color.as_str().is_some_and(|text| {
            let hex = text.trim().strip_prefix('#').unwrap_or(text);
            hex.len() == 6
                && hex.chars().all(|c| c.is_ascii_hexdigit())
                && u32::from_str_radix(hex, 16).is_ok_and(|c| c <= 0xffffff)
        });
        if !valid {
            return Err("color must be a hex color like #4f8ef7".into());
        }
    }
    if let Some(minutes) = input.get("heartbeatMinutes").and_then(Value::as_u64) {
        if minutes != 0 && !(5..=1440).contains(&minutes) {
            return Err("heartbeatMinutes must be 0 (off) or from 5 to 1440".into());
        }
    }
    if let Some(max) = input.get("maxActiveSessions").and_then(Value::as_u64) {
        if !(1..=crate::bot::MAX_ACTIVE_SESSIONS as u64).contains(&max) {
            return Err(format!(
                "maxActiveSessions must be from 1 to {}",
                crate::bot::MAX_ACTIVE_SESSIONS
            ));
        }
    }
    if input.get("runtimeMode").is_some_and(|v| {
        !matches!(
            v.as_str(),
            Some("read-only" | "supervised" | "auto-accept-edits" | "auto" | "full-access")
        )
    }) {
        return Err("Unknown runtimeMode".into());
    }
    if input
        .get("workspaceMode")
        .is_some_and(|v| !matches!(v.as_str(), Some("current" | "worktree")))
    {
        return Err("workspaceMode must be current or worktree".into());
    }
    if input.get("modelSettings").is_some_and(|value| {
        value
            .as_object()
            .is_none_or(|values| values.values().any(|v| !v.is_string()))
    }) {
        return Err("modelSettings must be an object of strings".into());
    }
    Ok(())
}

/// The transport the MCP server uses to reach the app, abstracted so tests can
/// substitute a fake.
trait AppAccess: Send {
    fn call(&mut self, action: &str, input: Value, request_id: &str) -> Result<Value, String>;
    /// An independent connection for background watcher threads.
    fn fork(&self) -> Box<dyn AppAccess>;
}

/// Discovers the running app lazily and re-discovers after any failure, so an
/// app restart (which rotates the grant token) needs no client restart.
#[derive(Clone)]
struct McpClient {
    explicit: Option<PathBuf>,
    cached: Option<Client>,
}

impl AppAccess for McpClient {
    fn call(&mut self, action: &str, input: Value, request_id: &str) -> Result<Value, String> {
        if self.cached.is_none() {
            self.cached = Some(Client::discover(self.explicit.as_deref())?);
        }
        let result = self
            .cached
            .as_ref()
            .unwrap()
            .call(action, input, request_id);
        if result.is_err() {
            // The app may have restarted with a new grant; the next call
            // re-discovers. Retries are the caller's job, with the same
            // request ID so the app can deduplicate mutations.
            self.cached = None;
        }
        result
    }

    fn fork(&self) -> Box<dyn AppAccess> {
        Box::new(self.clone())
    }
}

const INSTRUCTIONS: &str = "Native Code external access. Threads are the user's conversations; Bots are persistent agents with memory, files and projects. Use projects_list to find project paths, threads_create to start a thread (draft:true saves an unsent draft), threads_read to page a transcript (pass nextBefore as before, nextCharOffset as charOffset), bots_send to message a Bot and bots_chat to read its conversation. Bot rooms (bots_groups_*) are shared conversations with several Bots: a message without @mentions goes to the room leader, while @Name or @slug addresses mentioned members and shared instructions travel as context. Mutating tools accept an optional requestId: retry an uncertain mutation with the same requestId and identical arguments. threads_create with notifyOnComplete:true emits a notifications/message when the thread's turn settles. Never print credentials; the app never returns them.";

fn schema(properties: Map<String, Value>, required: &[&str]) -> Value {
    let mut value = json!({"type":"object","properties":Value::Object(properties),"additionalProperties":false});
    if !required.is_empty() {
        value["required"] = json!(required);
    }
    value
}

fn paging_properties() -> Map<String, Value> {
    let mut properties = Map::new();
    properties.insert(
        "before".into(),
        json!({"type":["string","integer"],"description":"Turn ID from a previous nextBefore to page older turns"}),
    );
    properties.insert(
        "limit".into(),
        json!({"type":"integer","minimum":1,"maximum":3,"description":"Exchanges per page (default 3, or 1 when paging with charOffset)"}),
    );
    properties.insert(
        "maxChars".into(),
        json!({"type":"integer","minimum":200,"maximum":6000,"description":"Cap per message (default 1200); longer messages return nextCharOffset"}),
    );
    properties.insert(
        "charOffset".into(),
        json!({"type":"integer","minimum":0,"description":"From a previous nextCharOffset to keep reading a long message"}),
    );
    properties
}

fn request_id_property(properties: &mut Map<String, Value>) {
    properties.insert(
        "requestId".into(),
        json!({"type":"string","maxLength":128,"description":"Reuse when retrying an uncertain mutation"}),
    );
}

fn tool_definitions() -> Vec<Value> {
    let session_id = || json!({"type":["string","integer"],"description":"Thread ID (number or saved UUID string)"});
    let bot_id = || json!({"type":"string","description":"Bot ID from bots_list"});
    let mut tools = Vec::new();
    let mut add =
        |name: &str, description: &str, properties: Map<String, Value>, required: &[&str]| {
            tools.push(json!({
                "name":name,
                "description":description,
                "inputSchema":schema(properties, required)
            }));
        };
    add(
        "projects_list",
        "List the projects Native Code knows (opened projects and projects with threads), with thread counts. Use these paths as `project` in other tools.",
        Map::new(),
        &[],
    );
    let mut properties = Map::new();
    properties.insert(
        "project".into(),
        json!({"type":"string","description":"Only threads of this project path"}),
    );
    properties.insert(
        "includeArchived".into(),
        json!({"type":"boolean","default":false}),
    );
    add(
        "threads_list",
        "List threads (sessions). Bot chat conversations are not threads; read them with bots_chat. Archived threads are hidden unless includeArchived is true.",
        properties,
        &[],
    );
    let mut properties = paging_properties();
    properties.insert("sessionId".into(), session_id());
    add(
        "threads_read",
        "Read a thread's transcript as prose exchanges, with busy/draft state. Pages with before (turn ID) and charOffset (within a long message).",
        properties,
        &["sessionId"],
    );
    let mut properties = Map::new();
    for (key, value) in [
        (
            "project",
            json!({"type":"string","description":"Existing project directory path"}),
        ),
        ("prompt", json!({"type":"string","maxLength":240000})),
        ("title", json!({"type":"string","maxLength":160})),
        (
            "harness",
            json!({"type":"string","description":"Provider id, e.g. codex or claude"}),
        ),
        ("model", json!({"type":"string"})),
        ("modelSettings", json!({"type":"object"})),
        ("effort", json!({"type":"string"})),
        (
            "runtimeMode",
            json!({"type":"string","enum":["read-only","supervised","auto-accept-edits","auto","full-access"]}),
        ),
        (
            "workspaceMode",
            json!({"type":"string","enum":["current","worktree"]}),
        ),
        ("worktreeBase", json!({"type":"string"})),
        ("worktreeCwd", json!({"type":"string"})),
        (
            "draft",
            json!({"type":"boolean","default":false,"description":"Save the prompt as an unsent draft instead of submitting it"}),
        ),
        (
            "notifyOnComplete",
            json!({"type":"boolean","default":false,"description":"Emit a notifications/message when the first turn settles"}),
        ),
    ] {
        properties.insert(key.into(), value);
    }
    request_id_property(&mut properties);
    add(
        "threads_create",
        "Start a thread in a project with a prompt. harness/model/effort are optional; workspaceMode is current or worktree (worktreeBase/worktreeCwd select the checkout).",
        properties,
        &["project", "prompt"],
    );
    for (name, description) in [
        ("threads_send", "Send a user message to an existing thread. mode: auto (default) steers an active turn when the harness allows it, otherwise queues; steer prefers steering and falls back to queue; queue always waits for the next turn. draft:true stays unsupported and an unsent draft is preserved."),
        ("threads_stop", "Stop a thread's running turn."),
        ("threads_archive", "Archive a thread (stops its turn first). It stays readable with includeArchived."),
        ("threads_delete", "Delete a thread and its data. Cannot be undone."),
    ] {
        let mut properties = Map::new();
        properties.insert("sessionId".into(), session_id());
        if name == "threads_send" {
            properties.insert("prompt".into(), json!({"type":"string","maxLength":240000}));
            properties.insert(
                "mode".into(),
                json!({"type":"string","enum":["auto","steer","queue"],"default":"auto","description":"auto steers an active turn when possible, otherwise queues; steer prefers steering and falls back to queue; queue waits for the next turn"}),
            );
        }
        request_id_property(&mut properties);
        let required: &[&str] = if name == "threads_send" {
            &["sessionId", "prompt"]
        } else {
            &["sessionId"]
        };
        add(name, description, properties, required);
    }
    let mut properties = Map::new();
    properties.insert("project".into(), json!({"type":"string"}));
    add(
        "worktrees_list",
        "List a project's git worktrees and branches.",
        properties,
        &["project"],
    );
    let mut properties = Map::new();
    properties.insert(
        "includeArchived".into(),
        json!({"type":"boolean","default":false}),
    );
    add(
        "bots_list",
        "List Bots. Archived Bots are hidden unless includeArchived is true.",
        properties,
        &[],
    );
    let mut properties = Map::new();
    properties.insert("id".into(), bot_id());
    add(
        "bots_read",
        "Read one Bot's configuration and state.",
        properties,
        &["id"],
    );
    let bot_fields = |properties: &mut Map<String, Value>| {
        for (key, value) in [
            ("name", json!({"type":"string","maxLength":40})),
            ("mascot", json!({"type":"string"})),
            (
                "color",
                json!({"type":"string","description":"Hex color like #4f8ef7"}),
            ),
            (
                "projects",
                json!({"type":"array","items":{"type":"string"},"maxItems":20,"description":"Known project paths (see projects_list); omitted inherits all known projects on create"}),
            ),
            (
                "proactivity",
                json!({"type":"string","enum":["off","milestones","narrated"],"description":"How much the Bot says while working and unprompted"}),
            ),
            (
                "notesPerTurn",
                json!({"type":"integer","minimum":1,"maximum":5,"description":"Progress notes it may post in one turn"}),
            ),
            (
                "quietHours",
                json!({"type":["object","null"],"description":"Local {from,to} as HH:MM with no unprompted messages; null clears it"}),
            ),
            (
                "heartbeatMinutes",
                json!({"type":"integer","minimum":0,"maximum":1440,"description":"0 turns heartbeats off; otherwise 5-1440"}),
            ),
            (
                "maxActiveSessions",
                json!({"type":"integer","minimum":1,"maximum":20}),
            ),
            ("showStartedSessionsInSidebar", json!({"type":"boolean"})),
            ("useSidebarFolders", json!({"type":"boolean"})),
            ("pinned", json!({"type":"boolean"})),
            (
                "category",
                json!({"type":["string","null"],"description":"Category id or name; null clears it"}),
            ),
            (
                "subsessions",
                json!({"type":["object","null"],"description":"Default harness/model/effort for sessions the Bot starts"}),
            ),
            (
                "fallback",
                json!({"type":["object","null"],"description":"One-shot fallback harness/model/model_settings/effort when a turn exhausts quota"}),
            ),
        ] {
            properties.insert(key.into(), value);
        }
    };
    let mut properties = Map::new();
    bot_fields(&mut properties);
    request_id_property(&mut properties);
    add(
        "bots_create",
        "Create a Bot. projects must be known Native Code projects (see projects_list).",
        properties,
        &[],
    );
    let mut properties = Map::new();
    properties.insert("id".into(), bot_id());
    bot_fields(&mut properties);
    request_id_property(&mut properties);
    add(
        "bots_update",
        "Update a Bot's configuration. Only supplied fields change.",
        properties,
        &["id"],
    );
    for (name, description) in [
        ("bots_archive", "Archive a Bot: stops its turns, heartbeats and sub-agents; files, memory and history are kept."),
        ("bots_restore", "Restore an archived Bot."),
    ] {
        let mut properties = Map::new();
        properties.insert("id".into(), bot_id());
        request_id_property(&mut properties);
        add(name, description, properties, &["id"]);
    }
    let mut properties = Map::new();
    properties.insert("id".into(), bot_id());
    properties.insert("text".into(), json!({"type":"string","maxLength":240000}));
    properties.insert(
        "botThread".into(),
        json!({"type":"string","maxLength":128,"description":"Recipient Bot thread id or unique title; omitted targets its main chat"}),
    );
    properties.insert(
        "mode".into(),
        json!({"type":"string","enum":["auto","steer","queue"],"default":"queue","description":"queue waits for the next turn; steer/auto join an active same-thread turn when allowed and otherwise queue"}),
    );
    request_id_property(&mut properties);
    add(
        "bots_send",
        "Send a user message to a Bot's chat (optionally a chosen thread). The Bot answers asynchronously; read the reply with bots_chat. mode: queue (default) waits, steer prefers joining the active turn when allowed.",
        properties,
        &["id", "text"],
    );
    let mut properties = paging_properties();
    properties.insert("id".into(), bot_id());
    add(
        "bots_chat",
        "Read a Bot's chat conversation, paged like threads_read.",
        properties,
        &["id"],
    );
    let mut properties = Map::new();
    properties.insert("id".into(), bot_id());
    properties.insert(
        "limit".into(),
        json!({"type":"integer","minimum":1,"maximum":100,"default":30}),
    );
    add(
        "bots_cards_list",
        "List a Bot's saved chat cards, newest first.",
        properties,
        &["id"],
    );
    let mut properties = Map::new();
    properties.insert("id".into(), bot_id());
    properties.insert("cardId".into(), json!({"type":"string"}));
    request_id_property(&mut properties);
    add(
        "bots_cards_dismiss",
        "Dismiss a stale card from a Bot's chat.",
        properties,
        &["id", "cardId"],
    );
    let mut properties = Map::new();
    properties.insert("id".into(), bot_id());
    properties.insert(
        "limit".into(),
        json!({"type":"integer","minimum":1,"maximum":50,"default":20}),
    );
    add(
        "bots_diary_read",
        "Read a Bot's recent diary entries (continuity notes).",
        properties,
        &["id"],
    );
    let mut properties = Map::new();
    request_id_property(&mut properties);
    add(
        "bots_categories_list",
        "List Bot categories in display order with their Bot counts.",
        properties,
        &[],
    );
    let mut properties = Map::new();
    properties.insert("name".into(), json!({"type":"string","maxLength":40}));
    request_id_property(&mut properties);
    add(
        "bots_categories_create",
        "Create a Bot category.",
        properties,
        &["name"],
    );
    let mut properties = Map::new();
    properties.insert("id".into(), json!({"type":"string"}));
    properties.insert("name".into(), json!({"type":"string"}));
    properties.insert("newName".into(), json!({"type":"string","maxLength":40}));
    request_id_property(&mut properties);
    add(
        "bots_categories_rename",
        "Rename a Bot category by id or current name.",
        properties,
        &["newName"],
    );
    let mut properties = Map::new();
    properties.insert("id".into(), json!({"type":"string"}));
    properties.insert("name".into(), json!({"type":"string"}));
    request_id_property(&mut properties);
    add(
        "bots_categories_delete",
        "Delete a Bot category; its Bots become uncategorized.",
        properties,
        &[],
    );
    let mut properties = Map::new();
    properties.insert(
        "order".into(),
        json!({"type":"array","items":{"type":"string"},"description":"Category ids or names in display order"}),
    );
    request_id_property(&mut properties);
    add(
        "bots_categories_reorder",
        "Reorder Bot categories.",
        properties,
        &["order"],
    );
    let properties = Map::new();
    add(
        "bots_groups_list",
        "List Bot rooms (shared conversations with several Bots).",
        properties,
        &[],
    );
    let mut properties = Map::new();
    properties.insert("id".into(), json!({"type":"string"}));
    properties.insert("name".into(), json!({"type":"string"}));
    add(
        "bots_groups_read",
        "Read one Bot room by id or name.",
        properties,
        &[],
    );
    let group_fields = |properties: &mut Map<String, Value>| {
        properties.insert("name".into(), json!({"type":"string","maxLength":40}));
        properties.insert("mascot".into(), json!({"type":"string"}));
        properties.insert(
            "color".into(),
            json!({"type":"string","description":"Hex color like #4f8ef7"}),
        );
        properties.insert("botIds".into(), json!({"type":"array","items":{"type":"string"},"maxItems":8,"description":"Member Bot IDs (1-8, non-archived)"}));
        properties.insert("leadBotId".into(), json!({"type":["string","null"],"description":"Leader Bot id, name or @handle; null clears it"}));
        properties.insert("instructions".into(), json!({"type":"string","maxLength":4000,"description":"Shared instructions injected into every member's room turn"}));
        request_id_property(properties);
    };
    let mut properties = Map::new();
    group_fields(&mut properties);
    add(
        "bots_groups_create",
        "Create a Bot room. A message without @mentions goes to the leader; @Name or @slug addresses the mentioned members.",
        properties,
        &["name", "botIds"],
    );
    let mut properties = Map::new();
    properties.insert("id".into(), json!({"type":"string"}));
    group_fields(&mut properties);
    add(
        "bots_groups_update",
        "Update a Bot room's name, members, leader or shared instructions. Only supplied fields change.",
        properties,
        &[],
    );
    let mut properties = Map::new();
    properties.insert("id".into(), json!({"type":"string"}));
    properties.insert("name".into(), json!({"type":"string"}));
    request_id_property(&mut properties);
    add(
        "bots_groups_delete",
        "Delete a Bot room and its transcript; member Bots stay untouched.",
        properties,
        &[],
    );
    let mut properties = Map::new();
    properties.insert(
        "kind".into(),
        json!({"type":"string","enum":["approval","question","choice","secret"]}),
    );
    properties.insert("botId".into(), bot_id());
    properties.insert("sessionId".into(), session_id());
    properties.insert(
        "limit".into(),
        json!({"type":"integer","minimum":1,"maximum":200,"default":100}),
    );
    add(
        "inbox_list",
        "List everything waiting on the user across threads and Bots (\"Needs you\"): approvals, questions, card choices and Vault requests. Each item carries the actions this client may take.",
        properties,
        &[],
    );
    let mut properties = Map::new();
    properties.insert(
        "id".into(),
        json!({"type":"string","description":"Item id from inbox_list"}),
    );
    properties.insert(
        "action".into(),
        json!({"type":"string","enum":["allow","deny","answer","choose","dismiss"]}),
    );
    properties.insert(
        "answers".into(),
        json!({"description":"For answer: a string, a list per question, or an object keyed by question id"}),
    );
    properties.insert(
        "option".into(),
        json!({"type":"string","description":"For choose: the reply to send"}),
    );
    request_id_property(&mut properties);
    add(
        "inbox_resolve",
        "Resolve one item from inbox_list. Deny and dismiss are always available; allow and answer need the user's \"Let agents answer Needs you\" setting. Secrets are only typed by the user.",
        properties,
        &["id", "action"],
    );
    tools
}

/// Maps an MCP tool call to the app action, its input, and whether a completion
/// watcher should follow. `requestId` and `notifyOnComplete` are MCP-side only.
fn tool_action(name: &str, arguments: &Value) -> Result<(String, Value, bool), String> {
    let mut input = arguments.clone();
    let mut watch = false;
    if let Some(object) = input.as_object_mut() {
        object.remove("requestId");
        watch = object
            .remove("notifyOnComplete")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
    }
    let action = match name {
        "projects_list" => "projects.list",
        "threads_list" => "sessions.list",
        "threads_read" => "sessions.read",
        "threads_create" => "sessions.start",
        "threads_send" => "sessions.send",
        "threads_stop" => "sessions.stop",
        "threads_archive" => "sessions.archive",
        "threads_delete" => "sessions.delete",
        "worktrees_list" => "worktrees.list",
        "bots_list" => "bots.list",
        "bots_read" => "bots.read",
        "bots_create" => "bots.create",
        "bots_update" => "bots.update",
        "bots_archive" => "bots.archive",
        "bots_restore" => "bots.restore",
        "bots_send" => "bots.send",
        "bots_chat" => "bots.chat",
        "bots_cards_list" => "bots.cards.list",
        "bots_cards_dismiss" => "bots.cards.dismiss",
        "bots_diary_read" => "bots.diary.read",
        "bots_categories_list" => "bots.categories.list",
        "bots_categories_create" => "bots.categories.create",
        "bots_categories_rename" => "bots.categories.rename",
        "bots_categories_delete" => "bots.categories.delete",
        "bots_categories_reorder" => "bots.categories.reorder",
        "bots_groups_list" => "bots.groups.list",
        "bots_groups_read" => "bots.groups.read",
        "bots_groups_create" => "bots.groups.create",
        "bots_groups_update" => "bots.groups.update",
        "bots_groups_delete" => "bots.groups.delete",
        "inbox_list" => "inbox.list",
        "inbox_resolve" => "inbox.resolve",
        _ => return Err(format!("Unknown tool {name}")),
    };
    let watch = watch && name == "threads_create" && input["draft"] != true;
    Ok((action.to_owned(), input, watch))
}

fn spawn_watcher(
    mut access: Box<dyn AppAccess>,
    out: Arc<Mutex<std::io::Stdout>>,
    session: i64,
    title: String,
) {
    std::thread::spawn(move || {
        let mut waiting = true;
        while waiting {
            match access.call(
                "events.wait",
                json!({"sessionId":session,"timeoutMs":50000}),
                &crate::bot::new_id(),
            ) {
                Ok(value) => {
                    let Some(event) = value.get("event") else {
                        continue;
                    };
                    let frame = json!({
                        "jsonrpc":"2.0",
                        "method":"notifications/message",
                        "params":{"level":"info","logger":MCP_SERVER,"data":{
                            "type":"thread.completed","sessionId":session,"title":title,"event":event
                        }}
                    });
                    let mut out = out.lock().unwrap();
                    let _ = writeln!(out, "{frame}").and_then(|_| out.flush());
                    waiting = false;
                }
                Err(_) => waiting = false,
            }
        }
    });
}

struct Mcp {
    access: Box<dyn AppAccess>,
    out: Arc<Mutex<std::io::Stdout>>,
}

impl Mcp {
    fn reply(&mut self, request: &Value) -> Option<Value> {
        let id = request.get("id")?.clone();
        let result = match request["method"].as_str().unwrap_or("") {
            "initialize" => Ok(json!({
                "protocolVersion": request["params"]["protocolVersion"].as_str().unwrap_or("2024-11-05"),
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": MCP_SERVER, "version": env!("CARGO_PKG_VERSION")},
                "instructions": INSTRUCTIONS
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": tool_definitions()})),
            "tools/call" => {
                let params = &request["params"];
                let name = params["name"].as_str().unwrap_or("");
                let arguments = &params["arguments"];
                let request_id = arguments["requestId"]
                    .as_str()
                    .filter(|id| !id.is_empty() && id.len() <= 128)
                    .map_or_else(crate::bot::new_id, str::to_owned);
                let result = tool_action(name, arguments).and_then(|(action, input, watch)| {
                    let value = self.access.call(&action, input, &request_id)?;
                    if watch {
                        if let Some(session) = value["sessionId"].as_i64() {
                            spawn_watcher(
                                self.access.fork(),
                                self.out.clone(),
                                session,
                                value["title"].as_str().unwrap_or_default().to_owned(),
                            );
                        }
                    }
                    Ok(value)
                });
                Ok(match result {
                    Ok(value) => json!({"content":[{"type":"text","text":value.to_string()}]}),
                    Err(error) => {
                        json!({"content":[{"type":"text","text":error}],"isError":true})
                    }
                })
            }
            _ => Err(json!({"code":-32601,"message":"Method not found"})),
        };
        Some(match result {
            Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
            Err(error) => json!({"jsonrpc":"2.0","id":id,"error":error}),
        })
    }
}

fn write_frame(out: &Arc<Mutex<std::io::Stdout>>, frame: &Value) -> Result<(), String> {
    let mut out = out.lock().unwrap();
    writeln!(out, "{frame}")
        .and_then(|_| out.flush())
        .map_err(|e| e.to_string())
}

/// Runs before GUI initialization. stdout carries MCP JSON-RPC frames only.
pub fn mcp_stdio(explicit_grant: Option<PathBuf>) -> Result<(), String> {
    let out = Arc::new(Mutex::new(std::io::stdout()));
    let mut mcp = Mcp {
        access: Box::new(McpClient {
            explicit: explicit_grant,
            cached: None,
        }),
        out: out.clone(),
    };
    let mut input = std::io::stdin().lock();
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
            Ok(request) => mcp.reply(&request),
            Err(_) => Some(
                json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}}),
            ),
        };
        if let Some(response) = response {
            write_frame(&out, &response)?;
        }
    }
}

const USAGE: &str = "Native Code MCP server\nUsage: native-code mcp serve [--grant PATH]\nRuns a stdio JSON-RPC MCP server that operates the running Native Code app.\nThe app must be open; its grant file (external-access.json next to the database)\nis discovered automatically, or pass --grant PATH / set NATIVE_CODE_MCP_GRANT.\nSet NATIVE_CODE_DISABLE_EXTERNAL_ACCESS in the app to disable external access.";

/// CLI entry for `native-code mcp`.
pub fn mcp_main(args: &[String]) -> Result<(), String> {
    let mut grant = None;
    let mut serve = args.is_empty();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "serve" => serve = true,
            "--grant" => {
                grant = Some(PathBuf::from(args.next().ok_or("--grant needs a path")?));
            }
            "help" | "--help" | "-h" => {
                println!("{USAGE}");
                return Ok(());
            }
            _ => return Err(format!("Unknown mcp argument: {arg}\n{USAGE}")),
        }
    }
    if !serve {
        return Err(USAGE.into());
    }
    mcp_stdio(grant)
}

#[cfg(test)]
mod tests;
