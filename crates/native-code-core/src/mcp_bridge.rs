//! The MCP servers of one computer for a turn that runs on another. The agent
//! gets the gateway's two tools from `native-code mcp-bridge`, which forwards
//! them over a loopback capability to the process that started the turn; from
//! there they reach the computer that holds the servers and their credentials.
use crate::{
    control::{self, ControlMcpServer},
    mcp_gateway::{self, CALL_TOOL, FIND_TOOL},
    mcp_registry::{ResolvedTransport, ToolLoading},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpStream},
    path::Path,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

/// Not the gateway's name: a turn may also have servers of its own computer.
const SERVER: &str = "native_code_user_mcp";
const ENV_ENDPOINT: &str = "NATIVE_CODE_MCP_BRIDGE_ENDPOINT";
const ENV_TOKEN: &str = "NATIVE_CODE_MCP_BRIDGE_TOKEN";
const ENV_SESSION: &str = "NATIVE_CODE_MCP_BRIDGE_SESSION";
const ENV_KEYS: [&str; 3] = [ENV_ENDPOINT, ENV_TOKEN, ENV_SESSION];
const MAX_WIRE_BYTES: usize = 12 * 1024 * 1024;
/// The longest an MCP server may take, plus the trip.
pub const CALL_WAIT: Duration = Duration::from_secs(630);

/// Runs a meta-tool and returns its MCP result object as JSON text.
pub type Handler = Arc<dyn Fn(&str, &Value) -> Result<String, String> + Send + Sync>;

#[derive(Serialize, Deserialize)]
struct Wire {
    session: i64,
    token: String,
    tool: String,
    #[serde(default)]
    arguments: Value,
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
    pub fn start_with(session: i64, handler: Handler) -> Result<Self, String> {
        let hub = crate::turn_hub::TurnHub::get(&HUB, "mcp", 16, serve_connection)?;
        let generation = hub.attach(session, handler)?;
        Ok(Self {
            hub,
            session,
            generation,
        })
    }

    /// The entry every harness already knows how to load.
    pub fn control_server(&self, executable: &Path) -> ControlMcpServer {
        entry(
            executable,
            vec![
                (ENV_ENDPOINT.into(), self.hub.endpoint().to_owned()),
                (
                    ENV_TOKEN.into(),
                    self.hub.token(self.session).unwrap_or_default(),
                ),
                (ENV_SESSION.into(), self.session.to_string()),
            ],
        )
    }
}

fn entry(executable: &Path, env: Vec<(String, String)>) -> ControlMcpServer {
    ControlMcpServer {
        name: SERVER.into(),
        description: Some("MCP servers from the user's Native Code".into()),
        transport: ResolvedTransport::Stdio {
            command: executable.to_string_lossy().into_owned(),
            args: vec!["mcp-bridge".into()],
            env,
            cwd: None,
        },
        timeout_ms: CALL_WAIT.as_millis().min(600_000) as u64,
        tool_loading: ToolLoading::Eager,
    }
}

/// What a harness needs to know about the servers behind the bridge.
pub fn instructions(names: &[&str]) -> String {
    format!(
        "{} They run on the user's own computer, not on the one you work on: paths in their arguments and results are that computer's.",
        mcp_gateway::instructions_for(SERVER, names)
    )
}

fn read_line(stream: &TcpStream) -> Result<String, String> {
    let mut line = String::new();
    BufReader::new(stream.take((MAX_WIRE_BYTES + 1) as u64))
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    if line.len() > MAX_WIRE_BYTES || !line.ends_with('\n') {
        return Err("The MCP message is too large or incomplete".into());
    }
    Ok(line)
}

fn serve(mut stream: TcpStream, hub: &Arc<crate::turn_hub::TurnHub>) -> Result<(), String> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(60)));
    let wire: Wire =
        serde_json::from_str(&read_line(&stream)?).map_err(|_| "Invalid MCP request")?;
    let authorized = hub
        .authorize_with(wire.session, &wire.token)
        .ok_or("Invalid MCP capability")?;
    let result = if !authorized.active {
        Err("The MCP servers can only be used while a turn is running".into())
    } else if !matches!(wire.tool.as_str(), FIND_TOOL | CALL_TOOL) {
        Err(format!("Unknown gateway tool: {}", wire.tool))
    } else {
        (authorized.handler)(&wire.tool, &wire.arguments)
    };
    let reply = match result {
        Ok(result) => json!({"ok":true,"result":result}),
        Err(error) => json!({"ok":false,"error":error}),
    };
    writeln!(stream, "{reply}").map_err(|e| e.to_string())
}

fn call(environment: &[String; 3], tool: &str, arguments: &Value) -> Result<Value, String> {
    let [endpoint, token, session] = environment;
    let address: SocketAddr = endpoint.parse().map_err(|_| "Invalid MCP endpoint")?;
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(3))
        .map_err(|_| "The MCP servers are not reachable. The turn may have ended.")?;
    let _ = stream.set_read_timeout(Some(CALL_WAIT + Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let wire = Wire {
        session: session.parse().map_err(|_| "Invalid MCP session")?,
        token: token.clone(),
        tool: tool.into(),
        arguments: arguments.clone(),
    };
    writeln!(
        stream,
        "{}",
        serde_json::to_string(&wire).map_err(|e| e.to_string())?
    )
    .map_err(|e| e.to_string())?;
    let reply: Value =
        serde_json::from_str(&read_line(&stream)?).map_err(|_| "Invalid MCP reply")?;
    if reply["ok"] != true {
        return Err(reply["error"].as_str().unwrap_or("MCP call failed").into());
    }
    serde_json::from_str(reply["result"].as_str().unwrap_or_default())
        .map_err(|_| "Invalid MCP result".into())
}

/// Some harnesses set the variables under the names [`control::bindings`]
/// generates instead of the server's own.
fn environment(lookup: impl Fn(&str) -> Option<String>) -> Option<[String; 3]> {
    let blank = ENV_KEYS.map(|key| (key.to_owned(), String::new())).to_vec();
    let bound = control::bindings(&entry(Path::new(""), blank)).env;
    let mut found = ENV_KEYS
        .iter()
        .zip(&bound)
        .map(|(key, (_, generated))| lookup(key).or_else(|| lookup(generated)));
    Some([found.next()??, found.next()??, found.next()??])
}

fn respond(request: &Value, call: &dyn Fn(&str, &Value) -> Result<Value, String>) -> Option<Value> {
    let id = request.get("id")?.clone();
    let params = &request["params"];
    let result = match request["method"].as_str().unwrap_or_default() {
        "initialize" => json!({
            "protocolVersion": params["protocolVersion"].as_str().unwrap_or("2024-11-05"),
            "capabilities": {"tools": {"listChanged": false}},
            "serverInfo": {"name": SERVER, "version": env!("CARGO_PKG_VERSION")},
            "instructions": mcp_gateway::init_instructions(),
        }),
        "ping" => json!({}),
        "tools/list" => json!({"tools": mcp_gateway::meta_tools()}),
        "tools/call" => {
            let tool = params["name"].as_str().unwrap_or_default();
            call(tool, &params["arguments"]).unwrap_or_else(
                |error| json!({"content":[{"type":"text","text":error}],"isError":true}),
            )
        }
        _ => {
            return Some(json!({
                "jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not found"}
            }))
        }
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}

/// `native-code mcp-bridge`. stdout carries MCP JSON-RPC frames only.
pub fn mcp_stdio() -> Result<(), String> {
    let environment = environment(|key| std::env::var(key).ok())
        .ok_or("The MCP bridge only works inside a Native Code turn")?;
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
        if line.len() > MAX_WIRE_BYTES {
            return Err("Oversized MCP frame".into());
        }
        let Ok(request) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(response) = respond(&request, &|tool, arguments| {
            call(&environment, tool, arguments)
        }) {
            writeln!(output, "{response}")
                .and_then(|()| output.flush())
                .map_err(|e| e.to_string())?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variables(server: &ControlMcpServer) -> Vec<(String, String)> {
        match &server.transport {
            ResolvedTransport::Stdio { env, .. } => env.clone(),
            ResolvedTransport::Http { .. } => unreachable!(),
        }
    }

    #[test]
    fn a_turn_reaches_the_two_tools_and_only_with_its_own_credentials() {
        let server = Server::start_with(
            11,
            Arc::new(|tool, arguments| {
                Ok(
                    json!({"content":[{"type":"text","text":format!("{tool} {arguments}")}]})
                        .to_string(),
                )
            }),
        )
        .unwrap();
        let entry = server.control_server(Path::new("/host/native-code-host"));
        let held = variables(&entry);
        let own = environment(|key| {
            held.iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.clone())
        })
        .unwrap();
        let found = call(&own, FIND_TOOL, &json!({"query":"x"})).unwrap();
        assert_eq!(found["content"][0]["text"], r#"find_tools {"query":"x"}"#);
        assert!(call(&own, "vault_exec", &json!({})).is_err());
        let [endpoint, token, session] = own.clone();
        assert!(call(
            &[endpoint.clone(), "wrong".into(), session],
            FIND_TOOL,
            &json!({})
        )
        .is_err());
        assert!(call(&[endpoint, token, "12".into()], FIND_TOOL, &json!({})).is_err());
        drop(server);
        assert!(call(&own, FIND_TOOL, &json!({}))
            .unwrap_err()
            .contains("while a turn is running"));
    }

    #[test]
    fn the_generated_names_some_harnesses_use_are_understood() {
        let server = Server::start_with(12, Arc::new(|_, _| Ok("{}".into()))).unwrap();
        let entry = server.control_server(Path::new("/host/native-code-host"));
        let mut command = std::process::Command::new("codex");
        control::configure_codex(&mut command, std::slice::from_ref(&entry));
        let set: std::collections::HashMap<String, String> = command
            .get_envs()
            .filter_map(|(key, value)| Some((key.to_str()?.into(), value?.to_str()?.into())))
            .collect();
        let read = environment(|key| set.get(key).cloned()).unwrap();
        assert_eq!(
            read.to_vec(),
            variables(&entry)
                .into_iter()
                .map(|(_, value)| value)
                .collect::<Vec<_>>()
        );
        assert!(!format!("{:?}", command.get_args().collect::<Vec<_>>()).contains(&read[1]));
    }

    #[test]
    fn failures_come_back_as_tool_errors() {
        let failed = respond(
            &json!({"id":1,"method":"tools/call","params":{"name":"call_tool"}}),
            &|_, _| Err("offline".into()),
        )
        .unwrap();
        assert_eq!(failed["result"]["isError"], true);
        assert_eq!(failed["result"]["content"][0]["text"], "offline");
        let listed = respond(
            &json!({"id":2,"method":"tools/list"}),
            &|_, _| unreachable!(),
        )
        .unwrap();
        assert_eq!(listed["result"]["tools"].as_array().unwrap().len(), 2);
        assert!(
            respond(&json!({"method":"notifications/initialized"}), &|_, _| {
                unreachable!()
            })
            .is_none()
        );
    }
}
