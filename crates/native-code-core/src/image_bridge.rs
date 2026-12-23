//! Ephemeral per-turn capability for native image generation. Providers get
//! an MCP stdio server (`native-code image-mcp`) and a CLI (`native-code image
//! ...`); both forward requests to the app process over a loopback capability
//! socket, where the shared [`crate::image::ImageService`] resolves the Vault
//! key, calls the configured provider and stores images under
//! `<data>/generated/`. The per-turn image budget lives in this bridge and
//! resets when the turn ends.
use crate::image;
use crate::store::Store;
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
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

pub const MCP_SERVER: &str = "native_code_image";
pub const CLAUDE_ALLOWED_TOOLS: &str = "mcp__native_code_image";
const ENV_ENDPOINT: &str = "NATIVE_CODE_IMAGE_ENDPOINT";
const ENV_TOKEN: &str = "NATIVE_CODE_IMAGE_TOKEN";
const ENV_SESSION: &str = "NATIVE_CODE_IMAGE_SESSION";
const ENV_EXECUTABLE: &str = "NATIVE_CODE_IMAGE_EXECUTABLE";
const ENV_KEYS: [&str; 4] = [ENV_ENDPOINT, ENV_TOKEN, ENV_SESSION, ENV_EXECUTABLE];
const MAX_WIRE_BYTES: usize = 4 * 1024 * 1024;
/// Image calls can wait for up to four provider requests (120 s each), so the
/// capability socket stays generous while the provider timeout still bounds
/// every HTTP request.
const REQUEST_WRITE_TIMEOUT: Duration = Duration::from_secs(600);
const REQUEST_READ_TIMEOUT: Duration = Duration::from_secs(600);

pub const HELP: &str = r#"Native Code image generation
Usage:
  native-code image docs
  native-code image generate --json '{"prompt":"...","size":"1024x1024","n":1}'
  native-code image edit --json '{"prompt":"...","image":"/path/to/source.png"}'
  native-code image <tool> --prompt TEXT [--size SIZE] [--n COUNT] [--image PATH] [--artifact ID]
  native-code image <tool> --input FILE|-        (JSON object; - reads stdin)
  native-code image call <tool> --json '{...}'
Tools: image_docs, generate_image, edit_image.
Images are saved under <data>/generated/ and the result carries compact
id/path/url references. A per-turn budget from Settings -> Images applies.
Inside a turn this uses the app's loopback capability; the CLI requires the
NATIVE_CODE_IMAGE_* environment of a running turn.
Run `native-code image docs` for the full agent guide.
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
    /// Starts the capability listener using the shared image service, the
    /// calling session and workspace root for relative edit paths.
    pub fn start(store: Arc<Mutex<Store>>, session: i64, cwd: PathBuf) -> Result<Self, String> {
        let service = image::global()
            .ok_or_else(|| "The image service is not available in this process".to_owned())?;
        let meter = Arc::new(image::TurnMeter::new());
        let context = Arc::new(image::ToolContext {
            cwd,
            store: Some(store),
        });
        Self::start_with(
            session,
            Arc::new(move |tool: &str, arguments: &Value| {
                image::execute_tool(tool, arguments, &service, &context, &meter)
            }),
        )
    }

    pub fn start_with(session: i64, handler: Handler) -> Result<Self, String> {
        Self::listen(session, handler, "127.0.0.1:0".parse().unwrap())
    }

    fn listen(session: i64, handler: Handler, address: SocketAddr) -> Result<Self, String> {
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
            .name("nc-image-bridge".into())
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
                            let _ = thread::Builder::new().name("nc-image-call".into()).spawn(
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
            .map_err(|e| format!("Cannot start the image bridge: {e}"))?;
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
    let _ = stream.set_write_timeout(Some(REQUEST_WRITE_TIMEOUT));
    let mut line = String::new();
    BufReader::new((&stream).take((MAX_WIRE_BYTES + 1) as u64))
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    if line.len() > MAX_WIRE_BYTES || !line.ends_with('\n') {
        return Err("Invalid image request".into());
    }
    let wire: Wire = serde_json::from_str(&line).map_err(|_| "Invalid image request")?;
    let expected = token(secret, session);
    if wire.session != session
        || wire.request_id.is_empty()
        || wire.request_id.len() > 128
        || !constant_time_eq(&wire.token, &expected)
        || wire.tool.is_empty()
        || wire.tool.len() > 80
    {
        return Err("Invalid image capability".into());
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
        .map_err(|_| "Invalid image capability endpoint".to_owned())?;
    let mut stream =
        TcpStream::connect_timeout(&address, Duration::from_secs(3)).map_err(|_| {
            "The image capability is not reachable. Is Native Code still running in this turn?"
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
            "The image tool call timed out or the app closed the capability.".to_owned()
        })?;
    if line.len() > MAX_WIRE_BYTES {
        return Err("Oversized image tool reply".into());
    }
    let reply: Reply = serde_json::from_str(&line).map_err(|_| "Invalid image tool reply")?;
    if reply.ok {
        Ok(reply.result.unwrap_or_default())
    } else {
        Err(reply.error.unwrap_or_else(|| "Image tool failed".into()))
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
    if tool == "image_docs" {
        return Ok(image::documentation_text());
    }
    if !configured(environment) {
        return Err(format!(
            "Image capability is unavailable. Start this chat from Native Code with image generation enabled in Settings -> Images. Missing environment: {}.",
            ENV_KEYS
                .iter()
                .filter(|key| !environment.contains_key(**key))
                .copied()
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !image::TOOL_NAMES.contains(&tool) {
        return Err(format!("Unknown image tool {tool:?}. Call image_docs."));
    }
    let session = environment[ENV_SESSION]
        .parse::<i64>()
        .map_err(|_| "Invalid image capability session".to_owned())?;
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
            .ok_or("image call needs a tool name (for example generate_image)")?;
    } else {
        args.next();
    }
    if matches!(action, "docs" | "image_docs") {
        return Ok(ClientInvocation::Docs);
    }
    let tool = match action {
        "generate" | "generate_image" => "generate_image",
        "edit" | "edit_image" => "edit_image",
        other => {
            return Err(format!(
                "Unknown image action {other:?}. Run `native-code image --help` or `native-code image docs`."
            ));
        }
    };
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
                    return Err("Image tool input exceeds 4 MiB".into());
                }
                input = serde_json::from_str(&text)
                    .map_err(|e| format!("Invalid --input JSON: {e}"))?;
            }
            "--prompt" => {
                let value = args.next().ok_or("--prompt needs text")?;
                input["prompt"] = json!(value);
            }
            "--size" => {
                let value = args.next().ok_or("--size needs a size such as 1024x1024")?;
                input["size"] = json!(value);
            }
            "--n" => {
                let value = args.next().ok_or("--n needs a number from 1 to 4")?;
                let count = value
                    .parse::<u64>()
                    .map_err(|_| "--n needs a number from 1 to 4")?;
                input["n"] = json!(count);
            }
            "--image" => {
                let value = args.next().ok_or("--image needs a path or image id")?;
                input["image"] = json!(value);
            }
            "--artifact" => {
                let value = args.next().ok_or("--artifact needs an artifact id")?;
                input["artifact"] = json!(value);
            }
            other if other.starts_with('{') => {
                input =
                    serde_json::from_str(other).map_err(|e| format!("Invalid JSON input: {e}"))?;
            }
            other => return Err(format!("Unknown image argument: {other}")),
        }
    }
    if !input.is_object() {
        return Err("Image tool input must be a JSON object".into());
    }
    Ok(ClientInvocation::Tool {
        tool: tool.to_owned(),
        input,
    })
}

fn client_with_environment(
    args: &[String],
    environment: &HashMap<String, String>,
) -> Result<Value, String> {
    match parse_client(args)? {
        ClientInvocation::Help => Ok(json!({"help": HELP})),
        ClientInvocation::Docs => Ok(json!({"guide": image::documentation_text()})),
        ClientInvocation::Tool { tool, input } => {
            let text = call_with_environment(&tool, input, environment)?;
            Ok(json!({"tool": tool, "text": text}))
        }
    }
}

/// CLI entry point used by `native-code image ...`: requires the turn
/// capability for live calls; `docs` and `--help` work standalone.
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
        "tools/list" => Ok(json!({"tools": image::tool_definitions()})),
        "tools/call" => {
            let name = request["params"]["name"].as_str().unwrap_or("").to_owned();
            let arguments = match &request["params"]["arguments"] {
                Value::Null => json!({}),
                value => value.clone(),
            };
            let result = if name == "image_docs" {
                Ok(image::documentation_text())
            } else if image::TOOL_NAMES.contains(&name.as_str()) {
                handler(&name, arguments)
            } else {
                Err(format!("Unknown image tool {name:?}. Call image_docs."))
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
            " The native_code_image tools may be deferred: load them with ToolSearch before calling them."
        } else {
            ""
        };
        format!(
            "### Image generation\n\nWhen the user asks to create or edit an image, use the native_code_image tools: read `image_docs` once, then call `generate_image {{prompt, size?, n?}}` or `edit_image {{prompt, image?|artifact?, size?, n?}}`. Images are saved under the app's generated folder and appear as native cards in the chat; reference them by the returned id or path. Respect the configured per-turn limit and relay configuration or limit errors clearly. Never print API keys or capability environment variables.{suffix}"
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
        "Image generation: when the user asks to create or edit an image, run `{quoted} image docs` once for the guide, then `{quoted} image generate --json '{{\"prompt\":\"...\"}}'` or `{quoted} image edit --json '{{\"prompt\":\"...\",\"image\":\"...\"}}'`. Generated images are saved under the app's generated folder and show as cards in the chat."
    )
}

pub fn configured(environment: &HashMap<String, String>) -> bool {
    ENV_KEYS.iter().all(|key| environment.contains_key(*key))
}

/// Claude-style stdio server entry, or None without a capability.
pub fn mcp_server(environment: &HashMap<String, String>) -> Option<Value> {
    configured(environment)
        .then(|| json!({"type":"stdio","command":environment[ENV_EXECUTABLE],"args":["image-mcp"]}))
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
        ("args", json!(["image-mcp"])),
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
            "generate_image",
            json!({"value": "ok"}),
            Duration::from_secs(3),
        )
        .unwrap();
        assert_eq!(result, "generate_image:ok");
        assert!(call_endpoint(
            &environment[ENV_ENDPOINT],
            7,
            "not-the-token",
            "generate_image",
            json!({}),
            Duration::from_secs(3),
        )
        .is_err());
        assert!(call_endpoint(
            &environment[ENV_ENDPOINT],
            8,
            &environment[ENV_TOKEN],
            "generate_image",
            json!({}),
            Duration::from_secs(3),
        )
        .is_err());
    }

    #[test]
    fn mcp_servers_codex_config_and_hints_are_ephemeral() {
        let server = Server::start_with(3, Arc::new(|_, _| Ok("ok".into()))).unwrap();
        let environment = env(&server);
        assert!(mcp_server(&HashMap::new()).is_none());
        let claude = mcp_server(&environment).unwrap();
        assert_eq!(claude["args"], json!(["image-mcp"]));
        let acp = acp_servers(&environment);
        assert_eq!(acp[0]["name"], MCP_SERVER);
        assert_eq!(acp[0]["env"].as_array().unwrap().len(), 4);
        let mut codex = std::process::Command::new("codex");
        configure_codex(&mut codex, &environment);
        let debug = format!("{codex:?}");
        assert!(debug.contains("mcp_servers.native_code_image"));
        assert!(instructions(&environment, true)
            .unwrap()
            .contains("ToolSearch"));
        assert!(instructions(&environment, false)
            .unwrap()
            .contains("generate_image"));
        let hint = cli_hint(std::path::Path::new(
            "C:/Program Files/Native Code/native-code.exe",
        ));
        assert!(hint.contains("\"C:/Program Files/Native Code/native-code.exe\" image docs"));
        assert!(hint.contains("image generate"));
        assert!(!hint.contains(ENV_TOKEN));
    }

    #[test]
    fn mcp_lists_and_routes_every_tool_with_errors() {
        let handler = |tool: &str, _args: Value| -> Result<String, String> {
            if tool == "edit_image" {
                return Err("Source image not found".into());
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
        assert_eq!(tools.len(), image::TOOL_NAMES.len());
        assert!(tools.iter().any(|tool| tool["name"] == "generate_image"));
        assert!(tools.iter().any(|tool| tool["name"] == "edit_image"));
        let ok = mcp_response(
            json!({"id":3,"method":"tools/call","params":{"name":"generate_image","arguments":{}}}),
            &handler,
        )
        .unwrap();
        assert_eq!(ok["result"]["isError"], false);
        assert_eq!(ok["result"]["content"][0]["text"], "generate_image ok");
        let docs = mcp_response(
            json!({"id":4,"method":"tools/call","params":{"name":"image_docs","arguments":{}}}),
            &handler,
        )
        .unwrap();
        assert!(docs["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("generate_image"));
        let failed = mcp_response(
            json!({"id":5,"method":"tools/call","params":{"name":"edit_image","arguments":{}}}),
            &handler,
        )
        .unwrap();
        assert_eq!(failed["result"]["isError"], true);
        assert!(failed["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Source image"));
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
    fn calling_without_a_capability_reports_missing_environment_but_docs_work() {
        assert!(
            call_with_environment("image_docs", json!({}), &HashMap::new())
                .unwrap()
                .contains("generate_image")
        );
        let error =
            call_with_environment("generate_image", json!({}), &HashMap::new()).unwrap_err();
        assert!(error.contains(ENV_ENDPOINT));
        assert!(error.contains("unavailable"));
        let server = Server::start_with(1, Arc::new(|_, _| Ok("ok".into()))).unwrap();
        let environment = env(&server);
        assert!(call_with_environment("bogus", json!({}), &environment)
            .unwrap_err()
            .contains("Unknown image tool"));
    }

    #[test]
    fn cli_help_docs_flags_and_loopback_client_never_print_secrets() {
        let help = client(&[]).unwrap();
        let text = help["help"].as_str().unwrap();
        assert!(text.contains("generate_image"));
        assert!(text.contains("edit_image"));
        assert!(text.contains("image docs"));
        assert!(!text.contains(ENV_TOKEN));
        assert!(!text.contains("NATIVE_CODE_IMAGE_TOKEN"));
        let docs = client(&["docs".into()]).unwrap();
        assert!(docs["guide"]
            .as_str()
            .unwrap()
            .contains("Settings -> Images"));
        let unknown = client(&["bogus".into()]).unwrap_err();
        assert!(unknown.contains("image docs"));

        let server = Server::start_with(9, Arc::new(|_, args| Ok(args.to_string()))).unwrap();
        let environment = env(&server);
        let flags = client_with_environment(
            &[
                "generate".into(),
                "--prompt".into(),
                "a quiet room".into(),
                "--size".into(),
                "1536x1024".into(),
                "--n".into(),
                "2".into(),
            ],
            &environment,
        )
        .unwrap();
        assert_eq!(flags["tool"], "generate_image");
        let text_value: Value = serde_json::from_str(flags["text"].as_str().unwrap()).unwrap();
        assert_eq!(text_value["prompt"], "a quiet room");
        assert_eq!(text_value["size"], "1536x1024");
        assert_eq!(text_value["n"], 2);

        let inline = client_with_environment(
            &[
                "edit".into(),
                r#"{"prompt":"warmer","image":"source.png"}"#.into(),
            ],
            &environment,
        )
        .unwrap();
        assert_eq!(inline["tool"], "edit_image");
        let text_value: Value = serde_json::from_str(inline["text"].as_str().unwrap()).unwrap();
        assert_eq!(text_value["image"], "source.png");
        assert_eq!(
            client_with_environment(
                &["generate".into(), "--n".into(), "two".into()],
                &environment
            )
            .unwrap_err(),
            "--n needs a number from 1 to 4"
        );
        assert!(client_with_environment(
            &["generate".into(), "--json".into(), "[1]".into()],
            &environment
        )
        .unwrap_err()
        .contains("JSON object"));
    }
}
