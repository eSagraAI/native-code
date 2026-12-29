//! Ephemeral per-turn capability for cloud sandboxes. Providers get an MCP
//! stdio server (`native-code sandbox-mcp`) and a CLI (`native-code sandbox
//! ...`); both forward requests to the app process over a loopback capability
//! socket, where the shared [`crate::sandbox::SandboxService`] holds the keys.
use crate::sandbox;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpStream},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

pub const MCP_SERVER: &str = "native_code_sandbox";
pub const CLAUDE_ALLOWED_TOOLS: &str = "mcp__native_code_sandbox";
const ENV_ENDPOINT: &str = "NATIVE_CODE_SANDBOX_ENDPOINT";
const ENV_TOKEN: &str = "NATIVE_CODE_SANDBOX_TOKEN";
const ENV_SESSION: &str = "NATIVE_CODE_SANDBOX_SESSION";
const ENV_EXECUTABLE: &str = "NATIVE_CODE_SANDBOX_EXECUTABLE";
const ENV_KEYS: [&str; 4] = [ENV_ENDPOINT, ENV_TOKEN, ENV_SESSION, ENV_EXECUTABLE];
const MAX_WIRE_BYTES: usize = 12 * 1024 * 1024;
/// Calls that act on one sandbox, and so accept the thread's bound sandbox when
/// the model omits `id`.
const ID_TOOLS: [&str; 8] = [
    "sandbox_status",
    "sandbox_exec",
    "sandbox_upload",
    "sandbox_download",
    "sandbox_url",
    "sandbox_desktop",
    "sandbox_stop",
    "sandbox_delete",
];

pub const HELP: &str = r#"Native Code cloud sandboxes
Usage:
  native-code sandbox docs
  native-code sandbox <tool> --json '{"...": ...}'
  native-code sandbox <tool> --input FILE|-        (JSON object; - reads stdin)
  native-code sandbox call <tool> --json '{...}'
The sandbox_ prefix is optional on the CLI (list == sandbox_list).
Tools: sandbox_docs, sandbox_providers, sandbox_list, sandbox_create, sandbox_status,
sandbox_exec, sandbox_upload, sandbox_download, sandbox_url, sandbox_desktop,
sandbox_stop, sandbox_delete.
Providers: instabox. Keys live in
Settings -> Sandbox Providers inside the app; this CLI never prints them.
Inside a turn it uses the app's loopback capability; from a terminal without
NATIVE_CODE_SANDBOX_* it reads the local Settings connections directly.
Run `native-code sandbox docs` for the full agent guide.
"#;

/// A tool call forwarded to the app. The handler runs off the provider's event
/// loop on a per-connection worker thread.
pub type Handler = Arc<dyn Fn(&str, &Value) -> Result<String, String> + Send + Sync>;

#[derive(Serialize, Deserialize)]
struct Wire {
    session: i64,
    token: String,
    request_id: String,
    tool: String,
    #[serde(default)]
    arguments: Value,
}

#[derive(Serialize, Deserialize)]
struct Reply {
    ok: bool,
    #[serde(default)]
    result: Option<String>,
    #[serde(default)]
    error: Option<String>,
    request_id: String,
}

pub struct Server {
    hub: Arc<crate::turn_hub::TurnHub>,
    session: i64,
    generation: u64,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.hub.detach(self.session, self.generation);
    }
}

static HUB: OnceLock<Mutex<Option<Arc<crate::turn_hub::TurnHub>>>> = OnceLock::new();

fn serve_connection(stream: TcpStream, hub: &Arc<crate::turn_hub::TurnHub>) {
    let _ = serve(stream, hub);
}

impl Server {
    /// Starts the capability listener with the shared sandbox service.
    pub fn start(session: i64) -> Result<Self, String> {
        Self::start_with_default(session, None)
    }

    /// Starts the turn's bridge with the sandbox the thread is bound to, so the
    /// tools may omit `id` and still reach it.
    pub fn start_with_default(
        session: i64,
        default: Option<sandbox::Binding>,
    ) -> Result<Self, String> {
        let service = sandbox::global()
            .ok_or_else(|| "The sandbox service is not available in this process".to_owned())?;
        let mut meta = HashMap::new();
        if let Some(id) = default.map(|binding| binding.id) {
            meta.insert("default".into(), id);
        }
        Self::listen(
            session,
            Arc::new(move |tool: &str, arguments: &Value| {
                sandbox::execute_tool(tool, arguments, &service)
            }),
            meta,
        )
    }

    pub fn start_with(session: i64, handler: Handler) -> Result<Self, String> {
        Self::listen(session, handler, HashMap::new())
    }

    fn listen(
        session: i64,
        handler: Handler,
        meta: HashMap<String, String>,
    ) -> Result<Self, String> {
        let hub = crate::turn_hub::TurnHub::get(&HUB, "sandbox", 16, serve_connection)?;
        let generation = hub.attach_with(session, handler, meta, None)?;
        Ok(Self {
            hub,
            session,
            generation,
        })
    }

    pub fn endpoint(&self) -> &str {
        self.hub.endpoint()
    }

    /// Environment inherited by the provider child for this turn.
    pub fn environment(&self, executable: &std::path::Path) -> HashMap<String, String> {
        HashMap::from([
            (ENV_ENDPOINT.into(), self.hub.endpoint().to_owned()),
            (
                ENV_TOKEN.into(),
                self.hub.token(self.session).unwrap_or_default(),
            ),
            (ENV_SESSION.into(), self.session.to_string()),
            (
                ENV_EXECUTABLE.into(),
                executable.to_string_lossy().into_owned(),
            ),
        ])
    }
}

/// Fills the thread's bound sandbox when the call named no `id`. An explicit id
/// always wins, and calls that create or list sandboxes are left alone.
/// Fills in the sandbox the thread is bound to when a tool names none.
pub fn with_default_id(tool: &str, mut arguments: Value, default: Option<&str>) -> Value {
    let Some(id) = default else {
        return arguments;
    };
    if !ID_TOOLS.contains(&tool) {
        return arguments;
    }
    let Some(object) = arguments.as_object_mut() else {
        return arguments;
    };
    if object.get("id").is_none_or(Value::is_null) {
        object.insert("id".into(), json!(id));
    }
    arguments
}

fn serve(mut stream: TcpStream, hub: &Arc<crate::turn_hub::TurnHub>) -> Result<(), String> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(180)));
    let mut line = String::new();
    BufReader::new((&stream).take((MAX_WIRE_BYTES + 1) as u64))
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    if line.len() > MAX_WIRE_BYTES || !line.ends_with('\n') {
        return Err("Invalid sandbox request".into());
    }
    let wire: Wire = serde_json::from_str(&line).map_err(|_| "Invalid sandbox request")?;
    let Some(authorized) = hub.authorize_with(wire.session, &wire.token) else {
        return Err("Invalid sandbox capability".into());
    };
    if !authorized.active {
        return Err("Sandbox capability requires an active session turn".into());
    }
    let handler = authorized.handler;
    let default = authorized.meta.get("default").cloned();
    if wire.request_id.is_empty()
        || wire.request_id.len() > 128
        || wire.tool.is_empty()
        || wire.tool.len() > 80
    {
        return Err("Invalid sandbox capability".into());
    }
    let arguments = if wire.arguments.is_null() {
        json!({})
    } else {
        wire.arguments
    };
    if !arguments.is_object() {
        let reply = Reply {
            ok: false,
            result: None,
            error: Some("arguments must be a JSON object".into()),
            request_id: wire.request_id,
        };
        return writeln!(stream, "{}", serde_json::to_string(&reply).unwrap())
            .map_err(|e| e.to_string());
    }
    let arguments = with_default_id(&wire.tool, arguments, default.as_deref());
    let reply = match handler(&wire.tool, &arguments) {
        Ok(text) => Reply {
            ok: true,
            result: Some(text),
            error: None,
            request_id: wire.request_id,
        },
        Err(error) => Reply {
            ok: false,
            result: None,
            error: Some(error),
            request_id: wire.request_id,
        },
    };
    writeln!(stream, "{}", serde_json::to_string(&reply).unwrap()).map_err(|e| e.to_string())
}

fn call_endpoint(
    endpoint: &str,
    session: i64,
    token: &str,
    tool: &str,
    arguments: Value,
    timeout: Duration,
) -> Result<String, String> {
    let address: SocketAddr = endpoint
        .parse()
        .map_err(|_| "Invalid sandbox capability endpoint".to_owned())?;
    let mut stream =
        TcpStream::connect_timeout(&address, Duration::from_secs(3)).map_err(|_| {
            "The sandbox capability is not reachable. Is Native Code still running in this chat?"
                .to_owned()
        })?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let wire = Wire {
        session,
        token: token.to_owned(),
        request_id: format!("s{:x}", rand::random::<u128>()),
        tool: tool.to_owned(),
        arguments,
    };
    writeln!(
        stream,
        "{}",
        serde_json::to_string(&wire).map_err(|e| e.to_string())?
    )
    .map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new((&stream).take((MAX_WIRE_BYTES + 1) as u64))
        .read_line(&mut line)
        .map_err(|_| {
            "The sandbox tool call timed out or the app closed the capability.".to_owned()
        })?;
    if line.len() > MAX_WIRE_BYTES {
        return Err("Oversized sandbox tool reply".into());
    }
    let reply: Reply = serde_json::from_str(&line).map_err(|_| "Invalid sandbox tool reply")?;
    if reply.ok {
        Ok(reply.result.unwrap_or_default())
    } else {
        Err(reply.error.unwrap_or_else(|| "Sandbox tool failed".into()))
    }
}

/// Resolves `localPath` where the agent works, which may not be the computer
/// that holds the provider's key: the file's bytes travel, never its path.
fn with_local_file(
    tool: &str,
    mut arguments: Value,
    folder: &Path,
    call: impl FnOnce(&str, Value) -> Result<String, String>,
) -> Result<String, String> {
    let local = match arguments.as_object_mut() {
        Some(fields) if matches!(tool, "sandbox_upload" | "sandbox_download") => {
            fields.remove("localPath").filter(|path| !path.is_null())
        }
        _ => None,
    };
    let Some(local) = local else {
        return call(tool, arguments);
    };
    let local = local
        .as_str()
        .filter(|path| !path.trim().is_empty())
        .ok_or("localPath must be a file path")?;
    if tool == "sandbox_upload" {
        if ["content", "contentBase64"]
            .iter()
            .any(|key| !arguments[*key].is_null())
        {
            return Err("Provide localPath or content, not both".into());
        }
        let path = std::fs::canonicalize(folder.join(local))
            .map_err(|error| format!("Cannot read {local}: {error}"))?;
        inside(&path, folder)?;
        arguments["contentBase64"] = STANDARD.encode(read_file(&path, local)?).into();
        return call(tool, arguments);
    }
    let path = folder.join(local);
    let name = path.file_name().ok_or("localPath must name a file")?;
    let parent = path
        .parent()
        .and_then(|parent| std::fs::canonicalize(parent).ok())
        .ok_or_else(|| format!("The folder for {local} does not exist"))?;
    inside(&parent, folder)?;
    let path = parent.join(name);
    if path.symlink_metadata().is_ok() {
        return Err(format!("{local} already exists. Choose another name."));
    }
    arguments["encoding"] = "base64".into();
    arguments["maxBytes"] = sandbox::MAX_FILE.into();
    let mut reply: Value = serde_json::from_str(&call(tool, arguments)?)
        .map_err(|_| "Invalid sandbox download reply")?;
    if reply["truncated"] == true {
        return Err(format!(
            "The file has {} bytes; at most {} can be copied",
            reply["bytes"],
            sandbox::MAX_FILE
        ));
    }
    let bytes = STANDARD
        .decode(reply["contentBase64"].as_str().unwrap_or_default())
        .map_err(|_| "Invalid sandbox download reply")?;
    if bytes.len() > sandbox::MAX_FILE {
        return Err(format!(
            "The file has {} bytes; at most {} can be copied",
            bytes.len(),
            sandbox::MAX_FILE
        ));
    }
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .and_then(|mut file| file.write_all(&bytes))
        .map_err(|error| format!("Cannot write {local}: {error}"))?;
    if let Some(fields) = reply.as_object_mut() {
        fields.remove("contentBase64");
        fields.insert("savedTo".into(), local.into());
    }
    Ok(reply.to_string())
}

/// Tool servers run outside the agent's own sandbox, so they stay in its folder.
fn inside(path: &Path, folder: &Path) -> Result<(), String> {
    let folder = std::fs::canonicalize(folder).map_err(|error| error.to_string())?;
    if path.starts_with(&folder) {
        Ok(())
    } else {
        Err("localPath must be inside the folder you work in".into())
    }
}

fn read_file(path: &Path, name: &str) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|error| format!("Cannot read {name}: {error}"))?;
    if !file.metadata().is_ok_and(|metadata| metadata.is_file()) {
        return Err(format!("{name} is not a file"));
    }
    let mut bytes = Vec::new();
    file.take(sandbox::MAX_FILE as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Cannot read {name}: {error}"))?;
    if bytes.len() > sandbox::MAX_FILE {
        return Err(format!("{name} is larger than {} bytes", sandbox::MAX_FILE));
    }
    Ok(bytes)
}

fn working_folder() -> Result<PathBuf, String> {
    std::env::current_dir().map_err(|error| error.to_string())
}

fn current_environment() -> HashMap<String, String> {
    ENV_KEYS
        .into_iter()
        .filter_map(|key| std::env::var(key).ok().map(|value| (key.to_owned(), value)))
        .collect()
}

fn call_with_environment(
    tool: &str,
    arguments: Value,
    environment: &HashMap<String, String>,
) -> Result<String, String> {
    if !configured(environment) {
        return Err(format!(
            "Sandbox capability is unavailable. Start this chat from Native Code or run /sandbox inside the running app. Missing environment: {}.",
            ENV_KEYS
                .iter()
                .filter(|key| !environment.contains_key(**key))
                .copied()
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let session = environment[ENV_SESSION]
        .parse::<i64>()
        .map_err(|_| "Invalid sandbox capability session".to_owned())?;
    if tool == "sandbox_docs" {
        return Ok(sandbox::documentation_text());
    }
    if !tool.starts_with("sandbox_") {
        return Err(format!("Unknown sandbox tool {tool:?}. Call sandbox_docs."));
    }
    with_local_file(tool, arguments, &working_folder()?, |tool, arguments| {
        call_endpoint(
            &environment[ENV_ENDPOINT],
            session,
            &environment[ENV_TOKEN],
            tool,
            arguments,
            // Providers answer slowly on create; the longest tool timeout is 600s.
            Duration::from_secs(660),
        )
    })
}

enum ClientInvocation {
    Help,
    Docs,
    Tool { tool: String, input: Value },
}

fn parse_client(args: &[String]) -> Result<ClientInvocation, String> {
    let mut args = args.iter().map(String::as_str).peekable();
    let Some(first) = args.peek().copied() else {
        return Ok(ClientInvocation::Help);
    };
    if matches!(first, "help" | "--help" | "-h") {
        return Ok(ClientInvocation::Help);
    }
    let mut action = first;
    if action == "call" {
        args.next();
        action = args
            .next()
            .ok_or("sandbox call needs a tool name (for example sandbox_list)")?;
    } else {
        args.next();
    }
    if action == "docs" {
        return Ok(ClientInvocation::Docs);
    }
    let tool = if action.starts_with("sandbox_") {
        action.to_owned()
    } else {
        format!("sandbox_{action}")
    };
    if !sandbox::TOOL_NAMES.contains(&tool.as_str()) {
        return Err(format!(
            "Unknown sandbox tool {action:?}. Run `native-code sandbox --help` or `native-code sandbox docs`."
        ));
    }
    let mut input = json!({});
    while let Some(arg) = args.next() {
        match arg {
            "--json" => {
                let raw = args.next().ok_or("--json needs a JSON object")?;
                input =
                    serde_json::from_str(raw).map_err(|e| format!("Invalid --json input: {e}"))?;
            }
            "--input" => {
                let path = args.next().ok_or("--input needs a file path or -")?;
                let mut text = String::new();
                if path == "-" {
                    std::io::stdin()
                        .take((MAX_WIRE_BYTES + 1) as u64)
                        .read_to_string(&mut text)
                        .map_err(|e| e.to_string())?;
                } else {
                    text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
                }
                if text.len() > MAX_WIRE_BYTES {
                    return Err("Sandbox tool input exceeds 12 MiB".into());
                }
                input = serde_json::from_str(&text)
                    .map_err(|e| format!("Invalid --input JSON: {e}"))?;
            }
            other if other.starts_with('{') => {
                input =
                    serde_json::from_str(other).map_err(|e| format!("Invalid JSON input: {e}"))?;
            }
            other => return Err(format!("Unknown sandbox argument: {other}")),
        }
    }
    if !input.is_object() {
        return Err("Sandbox tool input must be a JSON object".into());
    }
    Ok(ClientInvocation::Tool { tool, input })
}

fn client_with_environment(
    args: &[String],
    environment: &HashMap<String, String>,
) -> Result<Value, String> {
    match parse_client(args)? {
        ClientInvocation::Help => Ok(json!({"help": HELP})),
        ClientInvocation::Docs => Ok(json!({"guide": sandbox::documentation_text()})),
        ClientInvocation::Tool { tool, input } => {
            let text = call_with_environment(&tool, input, environment)?;
            Ok(json!({"tool": tool, "text": text}))
        }
    }
}

fn capability_started(environment: &HashMap<String, String>) -> bool {
    ENV_KEYS.iter().any(|key| environment.contains_key(*key))
}

/// The Vault lives beside the sandbox connections under the app's data
/// directory: `<data>/sandbox` -> `<data>/vault`.
fn local_vault_root(sandbox_root: &std::path::Path) -> std::path::PathBuf {
    sandbox_root
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(|parent| parent.join("vault"))
        .unwrap_or_else(|| sandbox_root.join("vault"))
}

/// Opens the local Settings connections and runs the tool without a turn
/// capability. Used by `native-code sandbox ...` from a terminal; a turn's
/// capability environment still takes precedence. Keys are read from the
/// DPAPI Vault; a missing or legacy-passphrase Vault yields an actionable error.
pub fn client_local(args: &[String], root: &std::path::Path) -> Result<Value, String> {
    let vault_root = local_vault_root(root);
    let vault = Arc::new(crate::vault::VaultService::start(vault_root)?);
    client_local_with_vault(args, root, Some(vault))
}

fn client_local_with_vault(
    args: &[String],
    root: &std::path::Path,
    vault: Option<Arc<crate::vault::VaultService>>,
) -> Result<Value, String> {
    match parse_client(args)? {
        ClientInvocation::Help => Ok(json!({"help": HELP})),
        ClientInvocation::Docs => Ok(json!({"guide": sandbox::documentation_text()})),
        ClientInvocation::Tool { tool, input } => {
            let service = sandbox::SandboxService::start_with(root.to_path_buf(), vault)?;
            let text = with_local_file(&tool, input, &working_folder()?, |tool, input| {
                sandbox::execute_tool(tool, &input, &service)
            })?;
            Ok(json!({"tool": tool, "text": text}))
        }
    }
}

/// CLI entry point used by `native-code sandbox ...`: forwards to the app's
/// turn capability when one is in the environment, otherwise uses the local
/// provider connections under `local_root`.
pub fn client_auto(args: &[String], local_root: &std::path::Path) -> Result<Value, String> {
    let environment = current_environment();
    if capability_started(&environment) {
        client_with_environment(args, &environment)
    } else {
        client_local(args, local_root)
    }
}

/// CLI entry point that requires the turn capability (or docs/help).
pub fn client(args: &[String]) -> Result<Value, String> {
    client_with_environment(args, &current_environment())
}

/// Runs before GUI initialization. stdout carries MCP JSON-RPC frames only.
pub fn mcp_stdio() -> Result<(), String> {
    let environment = current_environment();
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    loop {
        let mut line = String::new();
        (&mut input)
            .take((MAX_WIRE_BYTES + 1) as u64)
            .read_line(&mut line)
            .map_err(|e| e.to_string())?;
        if line.is_empty() {
            return Ok(());
        }
        if line.len() > MAX_WIRE_BYTES || !line.ends_with('\n') {
            return Err("Oversized or incomplete MCP frame".into());
        }
        let request: Value = match serde_json::from_str(&line) {
            Ok(request) => request,
            Err(_) => {
                writeln!(
                    output,
                    "{}",
                    json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}})
                )
                .map_err(|e| e.to_string())?;
                output.flush().map_err(|e| e.to_string())?;
                continue;
            }
        };
        let Some(response) = mcp_response(request, &|tool, arguments| {
            call_with_environment(tool, arguments, &environment)
        }) else {
            continue;
        };
        writeln!(output, "{response}")
            .and_then(|_| output.flush())
            .map_err(|e| e.to_string())?;
    }
}

fn mcp_response(
    request: Value,
    handler: &dyn Fn(&str, Value) -> Result<String, String>,
) -> Option<Value> {
    let id = request.get("id")?.clone();
    let result = match request["method"].as_str().unwrap_or("") {
        "initialize" => Ok(json!({
            "protocolVersion": request["params"]["protocolVersion"].as_str().unwrap_or("2024-11-05"),
            "capabilities": {"tools": {"listChanged": false}},
            "serverInfo": {"name": MCP_SERVER, "version": env!("CARGO_PKG_VERSION")}
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": sandbox::tool_definitions()})),
        "tools/call" => {
            let name = request["params"]["name"].as_str().unwrap_or("").to_owned();
            let arguments = match &request["params"]["arguments"] {
                Value::Null => json!({}),
                value => value.clone(),
            };
            let result = if name == "sandbox_docs" {
                Ok(sandbox::documentation_text())
            } else if sandbox::TOOL_NAMES.contains(&name.as_str()) {
                handler(&name, arguments)
            } else {
                Err(format!("Unknown sandbox tool {name:?}. Call sandbox_docs."))
            };
            Ok(match result {
                Ok(text) => json!({
                    "content": [{"type": "text", "text": text}],
                    "isError": false
                }),
                Err(error) => json!({
                    "content": [{"type": "text", "text": error}],
                    "isError": true
                }),
            })
        }
        _ => Err(json!({"code": -32601, "message": "Method not found"})),
    };
    Some(match result {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(error) => json!({"jsonrpc": "2.0", "id": id, "error": error}),
    })
}

/// Compact system-prompt section for providers that received the MCP server.
pub fn instructions(environment: &HashMap<String, String>, deferred: bool) -> Option<String> {
    configured(environment).then(|| {
        let suffix = if deferred {
            " The native_code_sandbox tools may be deferred: load them with ToolSearch before calling them."
        } else {
            ""
        };
        format!(
            "### Cloud sandboxes\n\nWhen the user asks for a cloud sandbox, a remote machine to run code on, or work inside one of their existing sandboxes, use the native_code_sandbox tools: read `sandbox_docs` once, call `sandbox_providers` to see which providers are connected, then `sandbox_list`, `sandbox_create`, `sandbox_exec`, `sandbox_upload`, `sandbox_download`, `sandbox_status` and `sandbox_stop`. Providers are connected in Settings -> Sandbox Providers; never ask for a key in chat and never print one. Deleting a sandbox is permanent: do it only when asked.{suffix}"
        )
    })
}

/// Short prompt used for providers whose RPC transport cannot refresh MCP
/// servers per turn (OMP, Pi, OpenCode and resumed ACP contexts).
pub fn cli_hint(executable: &std::path::Path) -> String {
    let exe = executable.to_string_lossy();
    let quoted = if exe.contains(' ') {
        format!("\"{exe}\"")
    } else {
        exe.into_owned()
    };
    format!(
        "Cloud sandboxes: when a task needs a cloud machine, use the providers the user connected. Run `{quoted} sandbox docs` once for the guide, then `{quoted} sandbox <tool> --json '{{...}}'` (for example `providers`, `list`, `create`, `exec`, `upload`, `download`, `status`, `stop`; the sandbox_ prefix is optional). When the user bound a sandbox to this thread from the composer's Environment menu, `id` may be omitted. Never ask for or print API keys; they live in Settings -> Sandbox Providers."
    )
}

pub fn configured(environment: &HashMap<String, String>) -> bool {
    ENV_KEYS.iter().all(|key| environment.contains_key(*key))
}

/// Claude-style stdio server entry, or None without a capability.
pub fn mcp_server(environment: &HashMap<String, String>) -> Option<Value> {
    configured(environment).then(
        || json!({"type":"stdio","command":environment[ENV_EXECUTABLE],"args":["sandbox-mcp"]}),
    )
}

/// ACP's stdio server shape, naming the server and passing its env.
pub fn acp_servers(environment: &HashMap<String, String>) -> Value {
    let Some(mut server) = mcp_server(environment) else {
        return json!([]);
    };
    server.as_object_mut().unwrap().remove("type");
    server["name"] = MCP_SERVER.into();
    server["env"] = ENV_KEYS
        .into_iter()
        .map(|key| json!({"name": key, "value": environment[key]}))
        .collect::<Vec<_>>()
        .into();
    json!([server])
}

pub fn configure_codex(command: &mut std::process::Command, environment: &HashMap<String, String>) {
    if !configured(environment) {
        return;
    }
    for (key, value) in [
        ("command", json!(environment[ENV_EXECUTABLE])),
        ("args", json!(["sandbox-mcp"])),
        ("env_vars", json!(ENV_KEYS)),
    ] {
        command.args(["-c", &format!("mcp_servers.{MCP_SERVER}.{key}={value}")]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(server: &Server) -> HashMap<String, String> {
        server.environment(std::path::Path::new("/test/native-code"))
    }

    #[test]
    fn files_travel_as_bytes_and_stay_inside_the_folder() {
        let outside = tempfile::tempdir().unwrap();
        let folder = outside.path().join("project");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("in.bin"), [0, 159, 146, 150]).unwrap();
        std::fs::write(outside.path().join("private"), "x").unwrap();
        let sent = with_local_file(
            "sandbox_upload",
            json!({"path":"/tmp/in.bin","localPath":"in.bin"}),
            &folder,
            |_, arguments| Ok(arguments.to_string()),
        )
        .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&sent).unwrap(),
            json!({"path":"/tmp/in.bin","contentBase64":"AJ+Slg=="})
        );
        let download = |local: &str| {
            with_local_file(
                "sandbox_download",
                json!({"path":"/tmp/out.bin","localPath":local}),
                &folder,
                |_, arguments| {
                    assert_eq!(arguments["encoding"], "base64");
                    assert!(arguments.get("localPath").is_none());
                    Ok(json!({"bytes":4,"truncated":false,"contentBase64":"AJ+Slg=="}).to_string())
                },
            )
        };
        let saved: Value = serde_json::from_str(&download("out.bin").unwrap()).unwrap();
        assert_eq!(
            saved,
            json!({"bytes":4,"truncated":false,"savedTo":"out.bin"})
        );
        assert_eq!(
            std::fs::read(folder.join("out.bin")).unwrap(),
            [0, 159, 146, 150]
        );
        assert!(download("out.bin").unwrap_err().contains("already exists"));
        assert!(download("../stolen").unwrap_err().contains("inside"));
        assert!(!outside.path().join("stolen").exists());
        assert!(with_local_file(
            "sandbox_upload",
            json!({"path":"/tmp/x","localPath":"../private"}),
            &folder,
            |_, _| unreachable!(),
        )
        .unwrap_err()
        .contains("inside"));
    }

    #[test]
    fn a_download_that_does_not_fit_leaves_nothing_behind() {
        let folder = tempfile::tempdir().unwrap();
        let error = with_local_file(
            "sandbox_download",
            json!({"path":"/tmp/big","localPath":"big"}),
            folder.path(),
            |_, _| Ok(json!({"bytes":9_000_000,"truncated":true,"contentBase64":""}).to_string()),
        )
        .unwrap_err();
        assert!(error.contains("9000000"), "{error}");
        assert!(!folder.path().join("big").exists());
    }

    #[test]
    fn a_download_over_the_limit_is_rejected_before_writing() {
        let folder = tempfile::tempdir().unwrap();
        let content = STANDARD.encode(vec![0u8; sandbox::MAX_FILE + 1]);
        let error = with_local_file(
            "sandbox_download",
            json!({"path":"/tmp/big","localPath":"big"}),
            folder.path(),
            |_, _| {
                Ok(json!({
                    "bytes": sandbox::MAX_FILE + 1,
                    "truncated": false,
                    "contentBase64": content
                })
                .to_string())
            },
        )
        .unwrap_err();
        assert!(
            error.contains(&(sandbox::MAX_FILE + 1).to_string()),
            "{error}"
        );
        assert!(!folder.path().join("big").exists());
    }

    #[test]
    fn capability_routes_tools_and_rejects_wrong_session_or_token() {
        let server = Server::start_with(
            7,
            Arc::new(|tool, arguments| {
                Ok(format!(
                    "{tool}:{}",
                    arguments["value"].as_str().unwrap_or("")
                ))
            }),
        )
        .unwrap();
        let environment = env(&server);
        let result = call_endpoint(
            &environment[ENV_ENDPOINT],
            7,
            &environment[ENV_TOKEN],
            "sandbox_list",
            json!({"value": "ok"}),
            Duration::from_secs(3),
        )
        .unwrap();
        assert_eq!(result, "sandbox_list:ok");
        assert!(call_endpoint(
            &environment[ENV_ENDPOINT],
            7,
            "not-the-token",
            "sandbox_list",
            json!({}),
            Duration::from_secs(3),
        )
        .is_err());
        assert!(call_endpoint(
            &environment[ENV_ENDPOINT],
            8,
            &environment[ENV_TOKEN],
            "sandbox_list",
            json!({}),
            Duration::from_secs(3),
        )
        .is_err());
    }

    #[test]
    fn a_bound_sandbox_fills_a_missing_id_and_explicit_ids_win() {
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = seen.clone();
        let handler: Handler = Arc::new(move |tool: &str, arguments: &Value| {
            log.lock()
                .unwrap()
                .push((tool.to_owned(), arguments.clone()));
            Ok("ok".into())
        });
        let mut meta = HashMap::new();
        meta.insert("default".to_string(), "b-42".to_string());
        let server = Server::listen(11, handler, meta).unwrap();
        let environment = env(&server);
        let call = |tool: &str, arguments: Value| {
            call_endpoint(
                &environment[ENV_ENDPOINT],
                11,
                &environment[ENV_TOKEN],
                tool,
                arguments,
                Duration::from_secs(3),
            )
        };
        call(
            "sandbox_exec",
            json!({"provider": "instabox", "command": "ls"}),
        )
        .unwrap();
        call(
            "sandbox_exec",
            json!({"provider": "instabox", "id": "b-7", "command": "ls"}),
        )
        .unwrap();
        call("sandbox_create", json!({"provider": "instabox"})).unwrap();
        call(
            "sandbox_status",
            json!({"provider": "instabox", "id": null}),
        )
        .unwrap();
        let seen = seen.lock().unwrap();
        assert_eq!(seen[0].1["id"], "b-42");
        assert_eq!(seen[1].1["id"], "b-7");
        assert!(seen[2].1.get("id").is_none());
        assert_eq!(seen[3].1["id"], "b-42");
    }

    #[test]
    fn mcp_servers_codex_config_and_hints_are_ephemeral() {
        let server = Server::start_with(3, Arc::new(|_, _| Ok("ok".into()))).unwrap();
        let environment = env(&server);
        assert!(mcp_server(&HashMap::new()).is_none());
        let claude = mcp_server(&environment).unwrap();
        assert_eq!(claude["args"], json!(["sandbox-mcp"]));
        let acp = acp_servers(&environment);
        assert_eq!(acp[0]["name"], MCP_SERVER);
        assert_eq!(acp[0]["env"].as_array().unwrap().len(), 4);
        let mut codex = std::process::Command::new("codex");
        configure_codex(&mut codex, &environment);
        let debug = format!("{codex:?}");
        assert!(debug.contains("mcp_servers.native_code_sandbox"));
        assert!(instructions(&environment, true)
            .unwrap()
            .contains("ToolSearch"));
        assert!(instructions(&environment, false)
            .unwrap()
            .contains("sandbox_providers"));
        assert!(cli_hint(std::path::Path::new(
            "C:/Program Files/Native Code/native-code.exe"
        ))
        .contains("\"C:/Program Files/Native Code/native-code.exe\" sandbox docs"));
    }

    #[test]
    fn mcp_lists_and_routes_every_tool_with_errors() {
        let handler = |tool: &str, args: Value| -> Result<String, String> {
            if tool == "sandbox_create" && args["provider"] == "instabox" {
                return Err("Instabox: not connected".into());
            }
            Ok(format!("{tool} ok"))
        };
        let init = mcp_response(
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}),
            &handler,
        )
        .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], MCP_SERVER);
        assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
        let list = mcp_response(json!({"id":2,"method":"tools/list"}), &handler).unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), sandbox::TOOL_NAMES.len());
        assert!(tools.iter().any(|tool| tool["name"] == "sandbox_download"));
        let ok = mcp_response(
            json!({"id":3,"method":"tools/call","params":{"name":"sandbox_list","arguments":{}}}),
            &handler,
        )
        .unwrap();
        assert_eq!(ok["result"]["isError"], false);
        assert_eq!(ok["result"]["content"][0]["text"], "sandbox_list ok");
        let docs = mcp_response(
            json!({"id":4,"method":"tools/call","params":{"name":"sandbox_docs","arguments":{}}}),
            &handler,
        )
        .unwrap();
        assert!(docs["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("sandbox_providers"));
        let bad = mcp_response(
            json!({"id":5,"method":"tools/call","params":{"name":"sandbox_create","arguments":{"provider":"instabox"}}}),
            &handler,
        )
        .unwrap();
        assert_eq!(bad["result"]["isError"], true);
        assert_eq!(
            bad["result"]["content"][0]["text"],
            "Instabox: not connected"
        );
        let unknown = mcp_response(
            json!({"id":6,"method":"tools/call","params":{"name":"nope","arguments":{}}}),
            &handler,
        )
        .unwrap();
        assert_eq!(unknown["result"]["isError"], true);
        assert!(mcp_response(json!({"method":"notifications/initialized"}), &handler).is_none());
        assert!(!configured(&HashMap::new()));
    }

    #[test]
    fn calling_without_a_capability_reports_the_missing_environment() {
        let error = call_with_environment("sandbox_list", json!({}), &HashMap::new()).unwrap_err();
        assert!(error.contains(ENV_ENDPOINT));
        assert!(error.contains("unavailable"));
    }

    #[test]
    fn cli_help_documents_tools_and_never_prints_keys() {
        let help = client(&[]).unwrap();
        let text = help["help"].as_str().unwrap();
        assert!(text.contains("sandbox_list"));
        assert!(text.contains("Settings -> Sandbox Providers"));
        assert!(!text.contains("NATIVE_CODE_SANDBOX_TOKEN"));
        let unknown = client(&["bogus".into()]).unwrap_err();
        assert!(unknown.contains("sandbox docs"));
    }

    #[test]
    fn local_cli_reads_providers_without_a_turn_capability() {
        let dir = tempfile::tempdir().unwrap();
        let vault_root = dir.path().join("vault");
        let vault = Arc::new(crate::vault::VaultService::start(vault_root).unwrap());
        vault
            .initialize(
                crate::vault::KeyMode::Passphrase,
                Some("fixture-passphrase"),
            )
            .unwrap();
        let sandbox_root = dir.path().join("sandbox");
        assert_eq!(local_vault_root(&sandbox_root), dir.path().join("vault"));
        let service =
            sandbox::SandboxService::start_with(sandbox_root.clone(), Some(vault.clone())).unwrap();
        service
            .save(
                sandbox::ProviderId::Instabox,
                &sandbox::ConnectInput {
                    api_key: "ibk_example_123456".into(),
                    template: "ci".into(),
                    enabled: true,
                    ..Default::default()
                },
            )
            .unwrap();
        let args = ["providers".to_owned(), "--json".to_owned(), "{}".to_owned()];
        let reply = client_local_with_vault(&args, &sandbox_root, Some(vault.clone())).unwrap();
        let text = reply["text"].as_str().unwrap();
        assert!(text.contains("\"provider\":\"instabox\""));
        assert!(text.contains("\"connected\":true"));
        assert!(text.contains("\"template\":\"ci\""));
        assert!(!text.contains("ibk_example_123456"));
        let text = std::fs::read_to_string(sandbox_root.join("providers.json")).unwrap();
        assert!(!text.contains("ibk_example_123456"));
        let unknown =
            client_local_with_vault(&["bogus".into()], &sandbox_root, Some(vault)).unwrap_err();
        assert!(unknown.contains("sandbox docs"));
    }

    #[test]
    fn credentials_stay_stable_between_turns_and_die_with_the_turn() {
        let session = 910_003;
        let first = Server::start_with(session, Arc::new(|_, _| Ok("ok".into()))).unwrap();
        let before = env(&first);
        drop(first);
        assert!(call_endpoint(
            &before[ENV_ENDPOINT],
            session,
            &before[ENV_TOKEN],
            "sandbox_list",
            json!({}),
            Duration::from_secs(3),
        )
        .is_err());
        let second = Server::start_with(session, Arc::new(|_, _| Ok("ok".into()))).unwrap();
        let after = env(&second);
        assert_eq!(before[ENV_ENDPOINT], after[ENV_ENDPOINT]);
        assert_eq!(before[ENV_TOKEN], after[ENV_TOKEN]);
    }
}
