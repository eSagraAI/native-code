//! Ephemeral per-turn capability for cloud sandboxes. Providers get an MCP
//! stdio server (`native-code sandbox-mcp`) and a CLI (`native-code sandbox
//! ...`); both forward requests to the app process over a loopback capability
//! socket, where the shared [`crate::sandbox::SandboxService`] holds the keys.
use crate::sandbox;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    thread,
    time::Duration,
};

pub const MCP_SERVER: &str = "native_code_sandbox";
pub const CLAUDE_ALLOWED_TOOLS: &str = "mcp__native_code_sandbox";
const ENV_ENDPOINT: &str = "NATIVE_CODE_SANDBOX_ENDPOINT";
const ENV_TOKEN: &str = "NATIVE_CODE_SANDBOX_TOKEN";
const ENV_SESSION: &str = "NATIVE_CODE_SANDBOX_SESSION";
const ENV_EXECUTABLE: &str = "NATIVE_CODE_SANDBOX_EXECUTABLE";
const ENV_KEYS: [&str; 4] = [ENV_ENDPOINT, ENV_TOKEN, ENV_SESSION, ENV_EXECUTABLE];
const MAX_WIRE_BYTES: usize = 4 * 1024 * 1024;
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
    endpoint: String,
    secret: Arc<String>,
    session: i64,
    stop: Arc<AtomicBool>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(&self.endpoint);
    }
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
        Self::listen(
            session,
            Arc::new(move |tool: &str, arguments: &Value| {
                sandbox::execute_tool(tool, arguments, &service)
            }),
            "127.0.0.1:0".parse().unwrap(),
            default.map(|binding| binding.id),
        )
    }

    pub fn start_with(session: i64, handler: Handler) -> Result<Self, String> {
        Self::listen(session, handler, "127.0.0.1:0".parse().unwrap(), None)
    }

    fn listen(
        session: i64,
        handler: Handler,
        address: SocketAddr,
        default: Option<String>,
    ) -> Result<Self, String> {
        let listener = TcpListener::bind(address).map_err(|e| e.to_string())?;
        let endpoint = listener
            .local_addr()
            .map_err(|e| e.to_string())?
            .to_string();
        let secret = Arc::new(format!(
            "{:032x}{}",
            rand::random::<u128>(),
            crate::mono::new_id()
        ));
        let stop = Arc::new(AtomicBool::new(false));
        let connections = Arc::new(AtomicUsize::new(0));
        let owner = stop.clone();
        let key = secret.clone();
        thread::Builder::new()
            .name("nc-sandbox-bridge".into())
            .spawn(move || {
                while !owner.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok(_) if owner.load(Ordering::Acquire) => break,
                        Ok((stream, _)) => {
                            if connections.fetch_add(1, Ordering::Relaxed) >= 16 {
                                connections.fetch_sub(1, Ordering::Relaxed);
                                continue;
                            }
                            let key = key.clone();
                            let handler = handler.clone();
                            let connections = connections.clone();
                            let default = default.clone();
                            let _ = thread::Builder::new().name("nc-sandbox-call".into()).spawn(
                                move || {
                                    let _ =
                                        serve(stream, session, &key, &handler, default.as_deref());
                                    connections.fetch_sub(1, Ordering::Relaxed);
                                },
                            );
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(_) => break,
                    }
                }
            })
            .map_err(|e| format!("Cannot start the sandbox bridge: {e}"))?;
        Ok(Self {
            endpoint,
            secret,
            session,
            stop,
        })
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// Environment inherited by the provider child for this turn.
    pub fn environment(&self, executable: &std::path::Path) -> HashMap<String, String> {
        HashMap::from([
            (ENV_ENDPOINT.into(), self.endpoint.clone()),
            (ENV_TOKEN.into(), token(&self.secret, self.session)),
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
fn with_default_id(tool: &str, mut arguments: Value, default: Option<&str>) -> Value {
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

fn token(secret: &str, session: i64) -> String {
    Sha256::digest(format!("{secret}:{session}").as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |diff, (x, y)| diff | (x ^ y))
            == 0
}

fn serve(
    mut stream: TcpStream,
    session: i64,
    secret: &str,
    handler: &Handler,
    default: Option<&str>,
) -> Result<(), String> {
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
    let expected = token(secret, session);
    if wire.session != session
        || wire.request_id.is_empty()
        || wire.request_id.len() > 128
        || !constant_time_eq(&wire.token, &expected)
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
    let arguments = with_default_id(&wire.tool, arguments, default);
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
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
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
    call_endpoint(
        &environment[ENV_ENDPOINT],
        session,
        &environment[ENV_TOKEN],
        tool,
        arguments,
        // Providers answer slowly on create; the longest tool timeout is 600s.
        Duration::from_secs(660),
    )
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
                    return Err("Sandbox tool input exceeds 4 MiB".into());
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
            let text = sandbox::execute_tool(&tool, &input, &service)?;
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
        let server = Server::listen(
            11,
            handler,
            "127.0.0.1:0".parse().unwrap(),
            Some("b-42".into()),
        )
        .unwrap();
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
}
