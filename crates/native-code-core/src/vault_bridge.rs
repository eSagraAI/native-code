//! Ephemeral per-turn capability for the encrypted vault. Providers get an MCP
//! stdio server (`native-code vault-mcp`) and a CLI (`native-code vault ...`);
//! both forward requests to the app process over a loopback capability socket,
//! where the shared [`crate::vault::VaultService`] holds the keys. Agent tools
//! never return secret values: `vault_request` waits for the user's answer in
//! a native form and returns a handle, and `vault_exec` injects the secret into
//! a command while redacting it from the output.
use crate::vault::{self, VaultService};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    thread,
    time::Duration,
};

pub const MCP_SERVER: &str = "native_code_vault";
pub const CLAUDE_ALLOWED_TOOLS: &str = "mcp__native_code_vault";
const ENV_ENDPOINT: &str = "NATIVE_CODE_VAULT_ENDPOINT";
const ENV_TOKEN: &str = "NATIVE_CODE_VAULT_TOKEN";
const ENV_SESSION: &str = "NATIVE_CODE_VAULT_SESSION";
const ENV_EXECUTABLE: &str = "NATIVE_CODE_VAULT_EXECUTABLE";
const ENV_KEYS: [&str; 4] = [ENV_ENDPOINT, ENV_TOKEN, ENV_SESSION, ENV_EXECUTABLE];
const MAX_WIRE_BYTES: usize = 4 * 1024 * 1024;
/// `vault_request` can wait for the user up to 900 s; the socket write timeout
/// and the client read timeout must exceed that.
const REQUEST_WRITE_TIMEOUT: Duration = Duration::from_secs(960);
const REQUEST_READ_TIMEOUT: Duration = Duration::from_secs(960);

pub const HELP: &str = r#"Native Code encrypted vault
Usage:
  native-code vault docs
  native-code vault <tool> --json '{"...": ...}'
  native-code vault <tool> --input FILE|-        (JSON object; - reads stdin)
  native-code vault call <tool> --json '{...}'
The vault_ prefix is optional on the CLI (list == vault_list).
Tools: vault_docs, vault_status, vault_list, vault_request, vault_exec, vault_forget.
Agents never receive secret values: vault_request opens a native approval form
and returns a handle; vault_exec injects the secret into a command and redacts
it from the output. Inside a turn this uses the app's loopback capability; the
CLI requires the NATIVE_CODE_VAULT_* environment of a running turn.
Run `native-code vault docs` for the full agent guide.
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
    service: Option<Arc<VaultService>>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(&self.endpoint);
        // Handles granted to this turn die with the turn.
        if let Some(service) = &self.service {
            service.revoke_session_handles(self.session);
        }
    }
}

impl Server {
    /// Starts the capability listener with the shared vault service.
    pub fn start(session: i64) -> Result<Self, String> {
        Self::start_with_cwd(session, None)
    }

    /// Starts the turn's bridge, remembering the thread's project directory so
    /// `vault_exec` runs there when the model omits `cwd`.
    pub fn start_with_cwd(session: i64, cwd: Option<PathBuf>) -> Result<Self, String> {
        let service = vault::global()
            .ok_or_else(|| "The vault service is not available in this process".to_owned())?;
        if let Some(cwd) = &cwd {
            service.set_default_cwd(Some(cwd.clone()));
        }
        let default_cwd = cwd.map(|cwd| cwd.to_string_lossy().into_owned());
        let handler_service = service.clone();
        let mut server = Self::listen(
            session,
            Arc::new(move |tool: &str, arguments: &Value| {
                vault::execute_tool(tool, arguments, &handler_service, session)
            }),
            "127.0.0.1:0".parse().unwrap(),
            default_cwd,
        )?;
        server.service = Some(service);
        Ok(server)
    }

    pub fn start_with(session: i64, handler: Handler) -> Result<Self, String> {
        Self::listen(session, handler, "127.0.0.1:0".parse().unwrap(), None)
    }

    fn listen(
        session: i64,
        handler: Handler,
        address: SocketAddr,
        default_cwd: Option<String>,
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
            .name("nc-vault-bridge".into())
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
                            let default_cwd = default_cwd.clone();
                            let _ = thread::Builder::new().name("nc-vault-call".into()).spawn(
                                move || {
                                    let _ = serve(
                                        stream,
                                        session,
                                        &key,
                                        &handler,
                                        default_cwd.as_deref(),
                                    );
                                    connections.fetch_sub(1, Ordering::Relaxed);
                                },
                            );
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(_) => break,
                    }
                }
            })
            .map_err(|e| format!("Cannot start the vault bridge: {e}"))?;
        Ok(Self {
            endpoint,
            secret,
            session,
            stop,
            service: None,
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

/// Fills the thread's project directory when `vault_exec` names no `cwd`. An
/// explicit cwd always wins.
fn with_default_cwd(tool: &str, mut arguments: Value, default_cwd: Option<&str>) -> Value {
    let Some(cwd) = default_cwd else {
        return arguments;
    };
    if tool != "vault_exec" {
        return arguments;
    }
    let Some(object) = arguments.as_object_mut() else {
        return arguments;
    };
    if object.get("cwd").is_none_or(Value::is_null) {
        object.insert("cwd".into(), json!(cwd));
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
    default_cwd: Option<&str>,
) -> Result<(), String> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(REQUEST_WRITE_TIMEOUT));
    let mut line = String::new();
    BufReader::new((&stream).take((MAX_WIRE_BYTES + 1) as u64))
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    if line.len() > MAX_WIRE_BYTES || !line.ends_with('\n') {
        return Err("Invalid vault request".into());
    }
    let wire: Wire = serde_json::from_str(&line).map_err(|_| "Invalid vault request")?;
    let expected = token(secret, session);
    if wire.session != session
        || wire.request_id.is_empty()
        || wire.request_id.len() > 128
        || !constant_time_eq(&wire.token, &expected)
        || wire.tool.is_empty()
        || wire.tool.len() > 80
    {
        return Err("Invalid vault capability".into());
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
    let arguments = with_default_cwd(&wire.tool, arguments, default_cwd);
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
        .map_err(|_| "Invalid vault capability endpoint".to_owned())?;
    let mut stream =
        TcpStream::connect_timeout(&address, Duration::from_secs(3)).map_err(|_| {
            "The vault capability is not reachable. Is Native Code still running in this chat?"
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
            "The vault tool call timed out or the app closed the capability.".to_owned()
        })?;
    if line.len() > MAX_WIRE_BYTES {
        return Err("Oversized vault tool reply".into());
    }
    let reply: Reply = serde_json::from_str(&line).map_err(|_| "Invalid vault tool reply")?;
    if reply.ok {
        Ok(reply.result.unwrap_or_default())
    } else {
        Err(reply.error.unwrap_or_else(|| "Vault tool failed".into()))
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
            "Vault capability is unavailable. Start this chat from Native Code with the Vault capability enabled. Missing environment: {}.",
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
        .map_err(|_| "Invalid vault capability session".to_owned())?;
    if tool == "vault_docs" {
        return Ok(vault::documentation_text());
    }
    if !tool.starts_with("vault_") {
        return Err(format!("Unknown vault tool {tool:?}. Call vault_docs."));
    }
    call_endpoint(
        &environment[ENV_ENDPOINT],
        session,
        &environment[ENV_TOKEN],
        tool,
        arguments,
        REQUEST_READ_TIMEOUT,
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
            .ok_or("vault call needs a tool name (for example vault_list)")?;
    } else {
        args.next();
    }
    if action == "docs" {
        return Ok(ClientInvocation::Docs);
    }
    let tool = if action.starts_with("vault_") {
        action.to_owned()
    } else {
        format!("vault_{action}")
    };
    if !vault::TOOL_NAMES.contains(&tool.as_str()) {
        return Err(format!(
            "Unknown vault tool {action:?}. Run `native-code vault --help` or `native-code vault docs`."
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
                    return Err("Vault tool input exceeds 4 MiB".into());
                }
                input = serde_json::from_str(&text)
                    .map_err(|e| format!("Invalid --input JSON: {e}"))?;
            }
            other if other.starts_with('{') => {
                input =
                    serde_json::from_str(other).map_err(|e| format!("Invalid JSON input: {e}"))?;
            }
            other => return Err(format!("Unknown vault argument: {other}")),
        }
    }
    if !input.is_object() {
        return Err("Vault tool input must be a JSON object".into());
    }
    Ok(ClientInvocation::Tool { tool, input })
}

fn client_with_environment(
    args: &[String],
    environment: &HashMap<String, String>,
) -> Result<Value, String> {
    match parse_client(args)? {
        ClientInvocation::Help => Ok(json!({"help": HELP})),
        ClientInvocation::Docs => Ok(json!({"guide": vault::documentation_text()})),
        ClientInvocation::Tool { tool, input } => {
            let text = call_with_environment(&tool, input, environment)?;
            Ok(json!({"tool": tool, "text": text}))
        }
    }
}

/// CLI entry point used by `native-code vault ...`: requires the turn
/// capability (the vault never opens stands alone in a CLI process).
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
        "tools/list" => Ok(json!({"tools": vault::tool_definitions()})),
        "tools/call" => {
            let name = request["params"]["name"].as_str().unwrap_or("").to_owned();
            let arguments = match &request["params"]["arguments"] {
                Value::Null => json!({}),
                value => value.clone(),
            };
            let result = if name == "vault_docs" {
                Ok(vault::documentation_text())
            } else if vault::TOOL_NAMES.contains(&name.as_str()) {
                handler(&name, arguments)
            } else {
                Err(format!("Unknown vault tool {name:?}. Call vault_docs."))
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
            " The native_code_vault tools may be deferred: load them with ToolSearch before calling them."
        } else {
            ""
        };
        format!(
            "### Encrypted vault\n\nWhen a task needs one of the user's API keys, passwords, tokens or connection strings, use the native_code_vault tools: read `vault_docs` once, check `vault_status`, and call `vault_list` to see which secrets exist (metadata only). The vault is ready and unlocked automatically at startup. To use a secret, call `vault_request` with an honest reason: an inline native credential card opens in the conversation; the user can paste a masked value (saved encrypted) or choose an existing vault entry, then approve or deny. On approval you receive a handle, never the value; run commands with `vault_exec` (the secret is injected as an environment variable or temporary file and redacted from the output) and revoke it with `vault_forget` when done. Never ask the user to paste a secret into chat, never print a secret or the NATIVE_CODE_VAULT_* variables, and never retry a denied request.{suffix}"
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
        "Encrypted vault: when a task needs one of the user's secrets, run `{quoted} vault docs` once for the guide, then `{quoted} vault <tool> --json '{{...}}'` (status, list, request, exec, forget; the vault_ prefix is optional). The vault is ready and unlocked automatically at startup. `vault request` opens an inline native credential card in the conversation (new masked value saved to the vault or an existing entry) and returns a handle, never the value; `vault exec` runs a command with the secret injected and redacted from the output. Never ask the user to paste a secret into chat and never print secrets or the NATIVE_CODE_VAULT_* variables."
    )
}

pub fn configured(environment: &HashMap<String, String>) -> bool {
    ENV_KEYS.iter().all(|key| environment.contains_key(*key))
}

/// Claude-style stdio server entry, or None without a capability.
pub fn mcp_server(environment: &HashMap<String, String>) -> Option<Value> {
    configured(environment)
        .then(|| json!({"type":"stdio","command":environment[ENV_EXECUTABLE],"args":["vault-mcp"]}))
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
        ("args", json!(["vault-mcp"])),
        ("env_vars", json!(ENV_KEYS)),
    ] {
        command.args(["-c", &format!("mcp_servers.{MCP_SERVER}.{key}={value}")]);
    }
}

/// Test-only client over the real loopback wire, using the server's own
/// endpoint, session and token.
#[cfg(test)]
pub fn call_for_test(server: &Server, tool: &str, arguments: Value) -> Result<String, String> {
    call_endpoint(
        &server.endpoint,
        server.session,
        &token(&server.secret, server.session),
        tool,
        arguments,
        Duration::from_secs(60),
    )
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
            "vault_list",
            json!({"value": "ok"}),
            Duration::from_secs(3),
        )
        .unwrap();
        assert_eq!(result, "vault_list:ok");
        assert!(call_endpoint(
            &environment[ENV_ENDPOINT],
            7,
            "not-the-token",
            "vault_list",
            json!({}),
            Duration::from_secs(3),
        )
        .is_err());
        assert!(call_endpoint(
            &environment[ENV_ENDPOINT],
            8,
            &environment[ENV_TOKEN],
            "vault_list",
            json!({}),
            Duration::from_secs(3),
        )
        .is_err());
    }

    #[test]
    fn a_default_cwd_fills_a_missing_cwd_and_explicit_cwd_wins() {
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
            Some("C:/project".into()),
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
        call("vault_exec", json!({"handle": "vh_1", "command": "ls"})).unwrap();
        call(
            "vault_exec",
            json!({"handle": "vh_1", "command": "ls", "cwd": "D:/other"}),
        )
        .unwrap();
        call("vault_list", json!({})).unwrap();
        let seen = seen.lock().unwrap();
        assert_eq!(seen[0].1["cwd"], "C:/project");
        assert_eq!(seen[1].1["cwd"], "D:/other");
        assert!(seen[2].1.get("cwd").is_none());
    }

    #[test]
    fn mcp_servers_codex_config_and_hints_are_ephemeral() {
        let server = Server::start_with(3, Arc::new(|_, _| Ok("ok".into()))).unwrap();
        let environment = env(&server);
        assert!(mcp_server(&HashMap::new()).is_none());
        let claude = mcp_server(&environment).unwrap();
        assert_eq!(claude["args"], json!(["vault-mcp"]));
        let acp = acp_servers(&environment);
        assert_eq!(acp[0]["name"], MCP_SERVER);
        assert_eq!(acp[0]["env"].as_array().unwrap().len(), 4);
        let mut codex = std::process::Command::new("codex");
        configure_codex(&mut codex, &environment);
        let debug = format!("{codex:?}");
        assert!(debug.contains("mcp_servers.native_code_vault"));
        assert!(instructions(&environment, true)
            .unwrap()
            .contains("ToolSearch"));
        assert!(instructions(&environment, false)
            .unwrap()
            .contains("vault_request"));
        assert!(cli_hint(std::path::Path::new(
            "C:/Program Files/Native Code/native-code.exe"
        ))
        .contains("\"C:/Program Files/Native Code/native-code.exe\" vault docs"));
    }

    #[test]
    fn mcp_lists_and_routes_every_tool_with_errors() {
        let handler = |tool: &str, _args: Value| -> Result<String, String> {
            if tool == "vault_request" {
                return Err("The user denied the secret request in Native Code.".into());
            }
            Ok(format!("{tool} ok"))
        };
        let init = mcp_response(
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}),
            &handler,
        )
        .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], MCP_SERVER);
        let list = mcp_response(json!({"id":2,"method":"tools/list"}), &handler).unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), vault::TOOL_NAMES.len());
        assert!(tools.iter().any(|tool| tool["name"] == "vault_exec"));
        let ok = mcp_response(
            json!({"id":3,"method":"tools/call","params":{"name":"vault_status","arguments":{}}}),
            &handler,
        )
        .unwrap();
        assert_eq!(ok["result"]["isError"], false);
        assert_eq!(ok["result"]["content"][0]["text"], "vault_status ok");
        let denied = mcp_response(
            json!({"id":4,"method":"tools/call","params":{"name":"vault_request","arguments":{}}}),
            &handler,
        )
        .unwrap();
        assert_eq!(denied["result"]["isError"], true);
        assert!(denied["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("denied"));
        let unknown = mcp_response(
            json!({"id":5,"method":"tools/call","params":{"name":"nope","arguments":{}}}),
            &handler,
        )
        .unwrap();
        assert_eq!(unknown["result"]["isError"], true);
        assert!(mcp_response(json!({"method":"notifications/initialized"}), &handler).is_none());
        assert!(!configured(&HashMap::new()));
    }

    #[test]
    fn calling_without_a_capability_reports_the_missing_environment() {
        let error = call_with_environment("vault_list", json!({}), &HashMap::new()).unwrap_err();
        assert!(error.contains(ENV_ENDPOINT));
        assert!(error.contains("unavailable"));
    }

    #[test]
    fn cli_help_documents_tools_and_never_prints_secrets() {
        let help = client(&[]).unwrap();
        let text = help["help"].as_str().unwrap();
        assert!(text.contains("vault_list"));
        assert!(text.contains("vault_request"));
        assert!(!text.contains("NATIVE_CODE_VAULT_TOKEN"));
        let unknown = client(&["bogus".into()]).unwrap_err();
        assert!(unknown.contains("vault docs"));
    }
}
