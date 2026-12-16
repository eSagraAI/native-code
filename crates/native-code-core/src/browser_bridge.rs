//! Ephemeral per-turn capability for the integrated browser. Providers get MCP
//! stdio (`native-code browser-mcp`) and a CLI (`native-code browser ...`); both
//! forward requests to the app process over a loopback capability socket.
use crate::browser;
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

pub const MCP_SERVER: &str = "native_code_browser";
pub const CLAUDE_ALLOWED_TOOLS: &str = "mcp__native_code_browser";
const ENV_ENDPOINT: &str = "NATIVE_CODE_BROWSER_ENDPOINT";
const ENV_TOKEN: &str = "NATIVE_CODE_BROWSER_TOKEN";
const ENV_SESSION: &str = "NATIVE_CODE_BROWSER_SESSION";
const ENV_EXECUTABLE: &str = "NATIVE_CODE_BROWSER_EXECUTABLE";
const ENV_KEYS: [&str; 4] = [ENV_ENDPOINT, ENV_TOKEN, ENV_SESSION, ENV_EXECUTABLE];
const MAX_WIRE_BYTES: usize = 4 * 1024 * 1024;

pub const HELP: &str = r#"Native Code integrated browser
Usage:
  native-code browser docs
  native-code browser <tool> --json '{"...": ...}'
  native-code browser <tool> --input FILE|-        (JSON object; - reads stdin)
  native-code browser call <tool> --json '{...}'
The browser_ prefix is optional on the CLI (navigate == browser_navigate).
Tools: browser_docs, browser_navigate, browser_snapshot, browser_click, browser_type,
browser_press_key, browser_scroll, browser_wait, browser_navigation, browser_tabs,
browser_history, browser_bookmarks, browser_extract, browser_screenshot, browser_upload,
browser_downloads, browser_annotate, browser_dialog, browser_eval, browser_console.
Run `native-code browser docs` for the full agent guide. Credentials come from the
environment; never print capability variables.
"#;

/// A tool call forwarded to the app. The handler runs off the provider's
/// event loop on a per-connection worker thread.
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
    /// Starts the capability listener with the default handler, which executes
    /// tools against the shared browser service in this process.
    pub fn start(session: i64) -> Result<Self, String> {
        Self::start_with(session, Arc::new(browser::execute_tool))
    }

    pub fn start_with(session: i64, handler: Handler) -> Result<Self, String> {
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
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
            .name("nc-browser-bridge".into())
            .spawn(move || {
                while !owner.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok(_) if owner.load(Ordering::Acquire) => break,
                        Ok((stream, _)) => {
                            if connections.fetch_add(1, Ordering::Relaxed) >= 24 {
                                connections.fetch_sub(1, Ordering::Relaxed);
                                continue;
                            }
                            let key = key.clone();
                            let handler = handler.clone();
                            let connections = connections.clone();
                            let _ = thread::Builder::new().name("nc-browser-call".into()).spawn(
                                move || {
                                    let _ = serve(stream, session, &key, &handler);
                                    connections.fetch_sub(1, Ordering::Relaxed);
                                },
                            );
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(_) => break,
                    }
                }
            })
            .map_err(|e| format!("Cannot start the browser bridge: {e}"))?;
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
) -> Result<(), String> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(120)));
    let mut line = String::new();
    BufReader::new((&stream).take((MAX_WIRE_BYTES + 1) as u64))
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    if line.len() > MAX_WIRE_BYTES || !line.ends_with('\n') {
        return Err("Invalid browser request".into());
    }
    let wire: Wire = serde_json::from_str(&line).map_err(|_| "Invalid browser request")?;
    let expected = token(secret, session);
    if wire.session != session
        || wire.request_id.is_empty()
        || wire.request_id.len() > 128
        || !constant_time_eq(&wire.token, &expected)
        || wire.tool.is_empty()
        || wire.tool.len() > 80
    {
        return Err("Invalid browser capability".into());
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
    let outcome = handler(&wire.tool, &arguments);
    let reply = match outcome {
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
        .map_err(|_| "Invalid browser capability endpoint".to_owned())?;
    let mut stream =
        TcpStream::connect_timeout(&address, Duration::from_secs(3)).map_err(|_| {
            "The integrated browser is not reachable. Is Native Code still running in this chat?"
                .to_owned()
        })?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let wire = Wire {
        session,
        token: token.to_owned(),
        request_id: format!("b{:x}", rand::random::<u128>()),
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
            "The browser tool call timed out or the app closed the capability.".to_owned()
        })?;
    if line.len() > MAX_WIRE_BYTES {
        return Err("Oversized browser tool reply".into());
    }
    let reply: Reply = serde_json::from_str(&line).map_err(|_| "Invalid browser tool reply")?;
    if reply.ok {
        Ok(reply.result.unwrap_or_default())
    } else {
        Err(reply.error.unwrap_or_else(|| "Browser tool failed".into()))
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
            "Integrated browser capability is unavailable. Start this chat from Native Code or run /browser inside the running app. Missing environment: {}.",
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
        .map_err(|_| "Invalid browser capability session".to_owned())?;
    if tool == "browser_docs" {
        return Ok(browser::documentation_text());
    }
    if !tool.starts_with("browser_") {
        return Err(format!("Unknown browser tool {tool:?}. Call browser_docs."));
    }
    // Wait bounds mirror the longest tool timeout (60s) with headroom for CDP.
    call_endpoint(
        &environment[ENV_ENDPOINT],
        session,
        &environment[ENV_TOKEN],
        tool,
        arguments,
        Duration::from_secs(90),
    )
}

/// CLI entry point used by `native-code browser ...` in a provider shell.
pub fn client(args: &[String]) -> Result<Value, String> {
    let mut args = args.iter().map(String::as_str).peekable();
    let Some(first) = args.peek().copied() else {
        return Ok(json!({"help": HELP}));
    };
    if matches!(first, "help" | "--help" | "-h") {
        return Ok(json!({"help": HELP}));
    }
    let mut action = first;
    if action == "call" {
        args.next();
        action = args
            .next()
            .ok_or("browser call needs a tool name (for example browser_snapshot)")?;
    } else {
        args.next();
    }
    if action == "docs" {
        return Ok(json!({"guide": browser::documentation_text()}));
    }
    let tool = if action.starts_with("browser_") {
        action.to_owned()
    } else {
        format!("browser_{action}")
    };
    if !browser::TOOL_NAMES.contains(&tool.as_str()) {
        return Err(format!(
            "Unknown browser tool {action:?}. Run `native-code browser --help` or `native-code browser docs`."
        ));
    }
    let mut input = json!({});
    let mut has_input = false;
    while let Some(arg) = args.next() {
        match arg {
            "--json" => {
                let raw = args.next().ok_or("--json needs a JSON object")?;
                input =
                    serde_json::from_str(raw).map_err(|e| format!("Invalid --json input: {e}"))?;
                has_input = true;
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
                    return Err("Browser tool input exceeds 4 MiB".into());
                }
                input = serde_json::from_str(&text)
                    .map_err(|e| format!("Invalid --input JSON: {e}"))?;
                has_input = true;
            }
            other if other.starts_with('{') => {
                input =
                    serde_json::from_str(other).map_err(|e| format!("Invalid JSON input: {e}"))?;
                has_input = true;
            }
            other => return Err(format!("Unknown browser argument: {other}")),
        }
    }
    let _ = has_input;
    if !input.is_object() {
        return Err("Browser tool input must be a JSON object".into());
    }
    let text = call_with_environment(&tool, input, &current_environment())?;
    Ok(json!({"tool": tool, "text": text}))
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
        "tools/list" => Ok(json!({"tools": browser::tool_definitions()})),
        "tools/call" => {
            let name = request["params"]["name"].as_str().unwrap_or("").to_owned();
            let arguments = match &request["params"]["arguments"] {
                Value::Null => json!({}),
                value => value.clone(),
            };
            let result = if name == "browser_docs" {
                Ok(browser::documentation_text())
            } else if browser::TOOL_NAMES.contains(&name.as_str()) {
                handler(&name, arguments)
            } else {
                Err(format!("Unknown browser tool {name:?}. Call browser_docs."))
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
            " The native_code_browser tools may be deferred: load them with ToolSearch before calling them."
        } else {
            ""
        };
        format!(
            "### Integrated browser\n\nWhen the user asks to open, inspect or interact with a website, use the native_code_browser tools: read `browser_docs` once, call `browser_navigate` or `browser_snapshot`, then act on element refs with `browser_click`, `browser_type`, `browser_scroll`, `browser_upload`, `browser_annotate` and the other typed tools. The browser panel is shared with the user; snapshots are compact and refs turn stale after navigation — take a fresh `browser_snapshot` then. Never read cookies or credentials.{suffix}"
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
        "Integrated browser: when a task involves a website, use the user's shared browser tools. Run `{quoted} browser docs` once for the guide, then `{quoted} browser <tool> --json '{{...}}'` (for example `navigate`, `snapshot`, `click`, `type`, `upload`, `downloads`, `annotate`; the browser_ prefix is optional). Capability variables are already in your environment; never print them."
    )
}

pub fn configured(environment: &HashMap<String, String>) -> bool {
    ENV_KEYS.iter().all(|key| environment.contains_key(*key))
}

/// Claude-style stdio server entry, or None without a capability.
pub fn mcp_server(environment: &HashMap<String, String>) -> Option<Value> {
    configured(environment).then(
        || json!({"type":"stdio","command":environment[ENV_EXECUTABLE],"args":["browser-mcp"]}),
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
        ("args", json!(["browser-mcp"])),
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
        let env = env(&server);
        let session = 7;
        let result = call_endpoint(
            &env[ENV_ENDPOINT],
            session,
            &env[ENV_TOKEN],
            "browser_eval",
            json!({"value": "ok"}),
            Duration::from_secs(3),
        )
        .unwrap();
        assert_eq!(result, "browser_eval:ok");
        let wrong_token = call_endpoint(
            &env[ENV_ENDPOINT],
            7,
            "not-the-token",
            "browser_eval",
            json!({}),
            Duration::from_secs(3),
        );
        assert!(wrong_token.is_err());
        let wrong_session = call_endpoint(
            &env[ENV_ENDPOINT],
            8,
            &env[ENV_TOKEN],
            "browser_eval",
            json!({}),
            Duration::from_secs(3),
        );
        assert!(wrong_session.is_err());
    }

    #[test]
    fn mcp_servers_and_provider_adapters_are_ephemeral() {
        let server = Server::start_with(3, Arc::new(|_, _| Ok("ok".into()))).unwrap();
        let env = env(&server);
        assert!(mcp_server(&HashMap::new()).is_none());
        let claude = mcp_server(&env).unwrap();
        assert_eq!(claude["args"], json!(["browser-mcp"]));
        let acp = acp_servers(&env);
        assert_eq!(acp[0]["name"], MCP_SERVER);
        assert_eq!(acp[0]["env"].as_array().unwrap().len(), 4);
        let mut codex = std::process::Command::new("codex");
        configure_codex(&mut codex, &env);
        let debug = format!("{:?}", codex);
        assert!(debug.contains("mcp_servers.native_code_browser"));
        assert!(instructions(&env, true).unwrap().contains("ToolSearch"));
        assert!(instructions(&env, false)
            .unwrap()
            .contains("browser_snapshot"));
        assert!(cli_hint(std::path::Path::new(
            "C:/Program Files/Native Code/native-code.exe"
        ))
        .contains("\"C:/Program Files/Native Code/native-code.exe\" browser docs"));
    }

    #[test]
    fn mcp_exposes_definitions_and_routes_tool_calls_with_errors() {
        let env = HashMap::new();
        let handler = |tool: &str, args: Value| -> Result<String, String> {
            if tool == "browser_navigate" {
                if args["url"] == "https://bad.example" {
                    return Err("blocked".into());
                }
                Ok(format!("snapshot for {}", args["url"].as_str().unwrap()))
            } else if tool == "browser_snapshot" {
                Ok("snapshot".into())
            } else {
                Err("unexpected tool".into())
            }
        };
        let response = mcp_response(
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}),
            &handler,
        )
        .unwrap();
        assert_eq!(response["result"]["serverInfo"]["name"], MCP_SERVER);
        assert_eq!(response["result"]["protocolVersion"], "2025-06-18");
        let list = mcp_response(json!({"id":2,"method":"tools/list"}), &handler).unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), browser::TOOL_NAMES.len());
        assert!(tools.iter().any(|t| t["name"] == "browser_upload"));
        let ok = mcp_response(
            json!({"id":3,"method":"tools/call","params":{"name":"browser_navigate","arguments":{"url":"https://example.com"}}}),
            &handler,
        )
        .unwrap();
        assert_eq!(ok["result"]["isError"], false);
        assert_eq!(
            ok["result"]["content"][0]["text"],
            "snapshot for https://example.com"
        );
        let docs = mcp_response(
            json!({"id":4,"method":"tools/call","params":{"name":"browser_docs","arguments":{}}}),
            &handler,
        )
        .unwrap();
        assert!(docs["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("browser_snapshot"));
        let bad = mcp_response(
            json!({"id":5,"method":"tools/call","params":{"name":"browser_navigate","arguments":{"url":"https://bad.example"}}}),
            &handler,
        )
        .unwrap();
        assert_eq!(bad["result"]["isError"], true);
        assert_eq!(bad["result"]["content"][0]["text"], "blocked");
        let unknown = mcp_response(
            json!({"id":6,"method":"tools/call","params":{"name":"nope","arguments":{}}}),
            &handler,
        )
        .unwrap();
        assert_eq!(unknown["result"]["isError"], true);
        assert!(mcp_response(json!({"method":"notifications/initialized"}), &handler).is_none());
        assert!(!configured(&env));
    }

    #[test]
    fn calling_without_capability_reports_missing_environment() {
        let error =
            call_with_environment("browser_snapshot", json!({}), &HashMap::new()).unwrap_err();
        assert!(error.contains(ENV_ENDPOINT));
        assert!(error.contains("unavailable"));
    }
}
