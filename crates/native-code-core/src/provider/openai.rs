//! Minimal OpenAI-compatible chat-completions transport for custom engines.
//!
//! Streaming text, reasoning and usage are supported. Tools, MCP and permission
//! prompts are not part of this transport; a server that asks for tool calls
//! gets a clear error instead of a silent no-op.
use super::*;
use crate::agent::TurnMetrics;
use crate::engines::EngineType;
use std::io::{BufRead, BufReader, Read};
use std::sync::mpsc as std_mpsc;
use std::time::Duration;

enum Wire {
    Ready,
    Line(String),
    Body(Vec<u8>),
    Failed(String),
    Done,
}

const REQUEST_BODY_LIMIT: usize = 512 * 1024;
const RESPONSE_BODY_LIMIT: usize = 2 * 1024 * 1024;
const ERROR_BODY_LIMIT: usize = 8 * 1024;

fn error_text(value: &Value, fallback: &str) -> String {
    value["error"]["message"]
        .as_str()
        .or_else(|| value["error"].as_str())
        .or_else(|| value["message"].as_str())
        .map(str::trim)
        .filter(|message| !message.is_empty())
        .unwrap_or(fallback)
        .to_owned()
}

fn read_response_text(response: ureq::Response, limit: usize) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Cannot read the response body: {error}"))?;
    if bytes.len() > limit {
        return Err("Response exceeded its size limit.".into());
    }
    Ok(bytes)
}

fn request_system(engine: &crate::engines::Engine, request: &Request) -> String {
    let mut system = format!(
        "You are the assistant behind the custom OpenAI-compatible engine \"{}\" in Native Code. Working directory: {}. Answer the user directly. Do not claim to execute commands, edit files or call tools: this transport is text-only and has no tool or MCP access.",
        engine.name,
        request.cwd.display()
    );
    if let Some(control) = request
        .settings
        .control
        .as_ref()
        .filter(|_| !request.settings.text_only)
    {
        if !control.instructions.trim().is_empty() {
            system.push_str("\n\n");
            system.push_str(&control.instructions);
        }
    }
    system
}

fn request_user(request: &Request) -> String {
    let mut user = request.prompt.clone();
    if !request.settings.attachments.is_empty() {
        let names: Vec<String> = request
            .settings
            .attachments
            .iter()
            .map(|path| path.display().to_string())
            .collect();
        user.push_str("\n\nAttached files (described by path only on this transport):\n- ");
        user.push_str(&names.join("\n- "));
    }
    user
}

fn history_message(message: &crate::agent::ChatMessage) -> Option<Value> {
    let role = match message.role.as_str() {
        "user" | "assistant" => message.role.as_str(),
        _ => return None,
    };
    if message.content.trim().is_empty() {
        return None;
    }
    Some(json!({"role": role, "content": message.content}))
}

fn request_payload(model: &str, system: &Value, history: &[Value], user: &Value) -> Value {
    let mut messages = Vec::with_capacity(history.len() + 2);
    messages.push(system.clone());
    messages.extend_from_slice(history);
    messages.push(user.clone());
    json!({
        "model": model,
        "stream": true,
        "messages": messages
    })
}

fn build_body(
    name: &str,
    model: &str,
    system: Value,
    user: Value,
    history: &[Value],
) -> Result<String, String> {
    let base = serde_json::to_string(&request_payload(model, &system, &[], &user))
        .map_err(|error| error.to_string())?;
    if base.len() > REQUEST_BODY_LIMIT {
        return Err(format!(
            "{name}: the request exceeded the {} KiB limit for this transport.",
            REQUEST_BODY_LIMIT / 1024
        ));
    }
    let mut budget = REQUEST_BODY_LIMIT - base.len();
    let mut start = history.len();
    while start > 0 {
        let cost = serde_json::to_string(&history[start - 1])
            .map_err(|error| error.to_string())?
            .len()
            + 1;
        if cost > budget {
            break;
        }
        budget -= cost;
        start -= 1;
    }
    let mut payload = request_payload(model, &system, &history[start..], &user);
    let mut serialized = serde_json::to_string(&payload).map_err(|error| error.to_string())?;
    while serialized.len() > REQUEST_BODY_LIMIT && start < history.len() {
        start += 1;
        payload = request_payload(model, &system, &history[start..], &user);
        serialized = serde_json::to_string(&payload).map_err(|error| error.to_string())?;
    }
    if serialized.len() > REQUEST_BODY_LIMIT {
        return Err(format!(
            "{name}: the request exceeded the {} KiB limit for this transport.",
            REQUEST_BODY_LIMIT / 1024
        ));
    }
    Ok(serialized)
}

fn spawn_stream(
    engine: crate::engines::Engine,
    body: String,
    bearer: Option<zeroize::Zeroizing<String>>,
    headers: Vec<(String, zeroize::Zeroizing<String>)>,
) -> std_mpsc::Receiver<Wire> {
    let (tx, rx) = std_mpsc::channel();
    let name = engine.name.clone();
    let url = engine.endpoint("chat/completions");
    let base_url = engine.base_url.clone().unwrap_or_default();
    thread::spawn(move || {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(300))
            .timeout_write(Duration::from_secs(15))
            .redirects(0)
            .build();
        let mut call = agent
            .post(&url)
            .set("Content-Type", "application/json")
            .set("Accept", "text/event-stream");
        if let Some(key) = bearer.as_ref() {
            call = call.set("Authorization", &format!("Bearer {}", key.as_str()));
        }
        for (name, value) in &headers {
            call = call.set(name, value.as_str());
        }
        match call.send_string(&body) {
            Ok(response) => {
                let streaming = response
                    .header("content-type")
                    .is_some_and(|value| value.to_ascii_lowercase().contains("text/event-stream"));
                if tx.send(Wire::Ready).is_err() {
                    return;
                }
                if streaming {
                    let mut reader = BufReader::new(response.into_reader());
                    let mut line = String::new();
                    loop {
                        line.clear();
                        match reader.read_line(&mut line) {
                            Ok(0) => break,
                            Ok(_) => {
                                if tx.send(Wire::Line(line.clone())).is_err() {
                                    return;
                                }
                            }
                            Err(error) => {
                                let _ = tx.send(Wire::Failed(format!(
                                    "{name}: stream read failed: {error}"
                                )));
                                return;
                            }
                        }
                    }
                } else {
                    match read_response_text(response, RESPONSE_BODY_LIMIT) {
                        Ok(bytes) => {
                            let _ = tx.send(Wire::Body(bytes));
                        }
                        Err(error) => {
                            let _ = tx.send(Wire::Failed(format!("{name}: {error}")));
                            return;
                        }
                    }
                }
                let _ = tx.send(Wire::Done);
            }
            Err(ureq::Error::Status(status, response)) => {
                let bytes = read_response_text(response, ERROR_BODY_LIMIT).unwrap_or_default();
                let text = String::from_utf8_lossy(&bytes);
                let message = serde_json::from_str::<Value>(&text)
                    .ok()
                    .map(|value| error_text(&value, "request failed"))
                    .unwrap_or_else(|| {
                        text.lines()
                            .next()
                            .map(str::trim)
                            .filter(|line| !line.is_empty())
                            .unwrap_or("request failed")
                            .to_owned()
                    });
                let _ = tx.send(Wire::Failed(format!(
                    "{name}: HTTP {status} from {base_url}: {message}"
                )));
            }
            Err(ureq::Error::Transport(error)) => {
                let _ = tx.send(Wire::Failed(format!(
                    "{name}: cannot reach {base_url}: {}",
                    error.message().unwrap_or("connection failed")
                )));
            }
        }
    });
    rx
}

struct Chunk {
    text: Option<String>,
    reasoning: Option<String>,
    tool_calls: bool,
    metrics: Option<TurnMetrics>,
    error: Option<String>,
}

fn metrics_from(value: &Value) -> Option<TurnMetrics> {
    let usage = value.get("usage")?;
    let input = usage["prompt_tokens"].as_u64().unwrap_or(0);
    let output = usage["completion_tokens"].as_u64().unwrap_or(0);
    if input == 0 && output == 0 {
        return None;
    }
    Some(TurnMetrics {
        input_tokens: input,
        output_tokens: output,
        cache_read_tokens: usage["prompt_tokens_details"]["cached_tokens"]
            .as_u64()
            .unwrap_or(0),
        ..Default::default()
    })
}

fn parse_chunk(value: &Value) -> Chunk {
    if let Some(error) = value.get("error").filter(|error| !error.is_null()) {
        return Chunk {
            text: None,
            reasoning: None,
            tool_calls: false,
            metrics: None,
            error: Some(error_text(&json!({"error": error}), "provider error")),
        };
    }
    let choice = &value["choices"][0];
    let delta = choice.get("delta").unwrap_or(&Value::Null);
    let message = choice.get("message").unwrap_or(&Value::Null);
    let pick = |field: &str| {
        delta[field]
            .as_str()
            .or_else(|| message[field].as_str())
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    Chunk {
        text: pick("content"),
        reasoning: pick("reasoning_content").or_else(|| pick("reasoning")),
        tool_calls: delta["tool_calls"]
            .as_array()
            .is_some_and(|calls| !calls.is_empty())
            || message["tool_calls"]
                .as_array()
                .is_some_and(|calls| !calls.is_empty()),
        metrics: metrics_from(value),
        error: None,
    }
}

pub(super) fn run(
    request: Request,
    cancel: Arc<AtomicBool>,
    _controls: Option<mpsc::Receiver<Control>>,
    mut emit: impl FnMut(Vec<Event>) -> Result<(), String>,
) -> Result<(), String> {
    let engine = request
        .engine()
        .cloned()
        .ok_or_else(|| "Missing custom engine configuration".to_string())?;
    if engine.kind != EngineType::OpenAi {
        return Err(format!(
            "Engine \"{}\" is not OpenAI-compatible.",
            engine.name
        ));
    }
    engine.validate()?;
    let name = engine.name.clone();
    let model = request
        .model
        .clone()
        .filter(|model| !model.trim().is_empty())
        .or_else(|| engine.model.clone())
        .ok_or_else(|| format!("Engine \"{name}\" has no model configured."))?;
    let bearer = engine.api_key()?;
    let headers = engine.resolved_headers()?;
    let system = json!({"role": "system", "content": request_system(&engine, &request)});
    let user = json!({"role": "user", "content": request_user(&request)});
    let history: Vec<Value> = request
        .settings
        .history
        .iter()
        .filter_map(history_message)
        .collect();
    let body = build_body(&name, &model, system, user, &history)?;
    let rx = spawn_stream(engine, body, bearer, headers);
    let mut began = false;
    let mut delivered = false;
    let mut finished = false;
    let mut pending: Vec<Event> = Vec::new();
    let push_text = |text: String, pending: &mut Vec<Event>, began: &mut bool| {
        if text.is_empty() {
            return;
        }
        if !*began {
            pending.push(Event::BeginAssistant);
            *began = true;
        }
        pending.push(Event::Text(text));
    };
    let mut result = Ok(());
    loop {
        if cancel.load(Ordering::Relaxed) {
            result = Err("Stopped".into());
            break;
        }
        match rx.recv_timeout(TICK) {
            Ok(Wire::Ready) => {
                pending.push(Event::Ready);
            }
            Ok(Wire::Line(line)) => {
                let line = line.trim_end_matches(['\r', '\n']);
                if line.is_empty()
                    || line.starts_with(':')
                    || line.starts_with("event:")
                    || line.starts_with("id:")
                {
                    continue;
                }
                let data = line
                    .strip_prefix("data:")
                    .map(str::trim)
                    .unwrap_or(line.trim());
                if data == "[DONE]" {
                    finished = true;
                    break;
                }
                let value: Value = match serde_json::from_str(data) {
                    Ok(value) => value,
                    Err(_) if !line.starts_with('{') && !line.starts_with("data:") => continue,
                    Err(error) => {
                        result = Err(format!("{name}: invalid stream frame: {error}"));
                        break;
                    }
                };
                let chunk = parse_chunk(&value);
                if let Some(error) = chunk.error {
                    result = Err(format!("{name}: {error}"));
                    break;
                }
                if chunk.tool_calls {
                    result = Err(format!(
                        "{name} requested tool calls, which the OpenAI-compatible transport does not support."
                    ));
                    break;
                }
                if let Some(reasoning) = chunk.reasoning {
                    delivered = true;
                    pending.push(Event::Reasoning(reasoning));
                }
                if let Some(text) = chunk.text {
                    if !text.is_empty() {
                        delivered = true;
                    }
                    push_text(text, &mut pending, &mut began);
                }
                if let Some(metrics) = chunk.metrics {
                    pending.push(Event::Metrics(metrics));
                }
                if !pending.is_empty() {
                    emit(std::mem::take(&mut pending))?;
                }
            }
            Ok(Wire::Body(bytes)) => {
                let value: Value = match serde_json::from_slice(&bytes) {
                    Ok(value) => value,
                    Err(error) => {
                        result = Err(format!("{name}: invalid JSON response: {error}"));
                        break;
                    }
                };
                let chunk = parse_chunk(&value);
                if let Some(error) = chunk.error {
                    result = Err(format!("{name}: {error}"));
                    break;
                }
                if chunk.tool_calls {
                    result = Err(format!(
                        "{name} requested tool calls, which the OpenAI-compatible transport does not support."
                    ));
                    break;
                }
                if let Some(reasoning) = chunk.reasoning {
                    delivered = true;
                    pending.push(Event::Reasoning(reasoning));
                }
                if let Some(text) = chunk.text {
                    if !text.is_empty() {
                        delivered = true;
                    }
                    push_text(text, &mut pending, &mut began);
                }
                if let Some(metrics) = chunk.metrics {
                    pending.push(Event::Metrics(metrics));
                }
                if !pending.is_empty() {
                    emit(std::mem::take(&mut pending))?;
                }
                finished = true;
                break;
            }
            Ok(Wire::Failed(error)) => {
                result = Err(error);
                break;
            }
            Ok(Wire::Done) => {
                finished = true;
                break;
            }
            Err(std_mpsc::RecvTimeoutError::Timeout) => {}
            Err(std_mpsc::RecvTimeoutError::Disconnected) => {
                finished = true;
                break;
            }
        }
    }
    if result.is_ok() && !delivered && !finished {
        result = Err(format!("{name}: the server returned no response."));
    }
    if result.is_ok() && pending.is_empty() && !delivered {
        // Some compatible servers stream [DONE] immediately; keep the turn
        // explicit instead of silently finishing with no assistant frame.
        result = Err(format!("{name}: the server returned an empty response."));
    }
    if result.is_ok() {
        pending.push(Event::Done);
        emit(pending)?;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::{ChatMessage, Settings};
    use crate::engines::{Engine, EngineType};
    use std::collections::BTreeMap;
    use std::io::Write;
    use std::net::TcpListener;

    fn engine(base_url: String) -> Engine {
        Engine {
            id: "mock-openai".into(),
            name: "Mock OpenAI".into(),
            kind: EngineType::OpenAi,
            command: None,
            args: Vec::new(),
            env: BTreeMap::new(),
            base_url: Some(base_url),
            model: Some("mock-model".into()),
            api_key_ref: None,
            headers: BTreeMap::new(),
        }
    }

    fn request(engine: Engine) -> Request {
        Request {
            kind: Kind::Hermes,
            binary: PathBuf::new(),
            cwd: PathBuf::from("/work"),
            prompt: "Hello".into(),
            provider_id: None,
            model: Some("mock-model".into()),
            settings: Settings {
                engine: Some(Arc::new(engine)),
                ..Default::default()
            },
        }
    }

    fn serve_once(response: String) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut bytes = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                let read = stream.read(&mut chunk).unwrap();
                if read == 0 {
                    break;
                }
                bytes.extend_from_slice(&chunk[..read]);
                if let Some(head) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&bytes[..head]);
                    let length = head
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(str::trim)
                                .and_then(|value| value.parse::<usize>().ok())
                        })
                        .unwrap_or(0);
                    if bytes.len() >= head_len(&bytes) + length {
                        break;
                    }
                }
            }
            stream.write_all(response.as_bytes()).unwrap();
            String::from_utf8_lossy(&bytes).into_owned()
        });
        (format!("http://{addr}/v1"), handle)
    }

    fn head_len(bytes: &[u8]) -> usize {
        bytes.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4
    }

    #[test]
    fn streams_sse_text_reasoning_and_usage_from_a_local_mock() {
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"Thinking\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"lo\"}}]}\n\n",
            "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":4,\"completion_tokens\":2}}\n\n",
            "data: [DONE]\n\n"
        );
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{body}"
        );
        let (base, server) = serve_once(response);
        let mut events = Vec::new();
        run(
            request(engine(base)),
            Arc::new(AtomicBool::new(false)),
            None,
            |batch| {
                events.extend(batch);
                Ok(())
            },
        )
        .unwrap();
        let request_text = server.join().unwrap();
        assert!(request_text.contains("\"stream\":true"));
        assert!(!request_text.contains("Authorization"));
        assert!(events.contains(&Event::Ready));
        assert!(events.contains(&Event::Reasoning("Thinking".into())));
        assert!(events.windows(2).any(|w| {
            matches!(&w[0], Event::BeginAssistant)
                && matches!(&w[1], Event::Text(text) if text == "Hel")
        }));
        assert!(events.contains(&Event::Done));
        let text: String = events
            .iter()
            .filter_map(|event| match event {
                Event::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(text, "Hello");
        assert!(events.iter().any(|event| matches!(
            event,
            Event::Metrics(metrics) if metrics.input_tokens == 4 && metrics.output_tokens == 2
        )));
    }

    #[test]
    fn parses_non_stream_json_and_http_errors_without_leaking_headers() {
        let body = r#"{"choices":[{"message":{"content":"Hi","reasoning":"Plan"}}],"usage":{"prompt_tokens":3,"completion_tokens":1}}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let (base, server) = serve_once(response);
        let mut events = Vec::new();
        run(
            request(engine(base)),
            Arc::new(AtomicBool::new(false)),
            None,
            |batch| {
                events.extend(batch);
                Ok(())
            },
        )
        .unwrap();
        server.join().unwrap();
        assert!(events.contains(&Event::Text("Hi".into())));
        assert!(events.contains(&Event::Reasoning("Plan".into())));

        let body = r#"{"error":{"message":"Invalid model"}}"#;
        let response = format!(
            "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let (base, server) = serve_once(response);
        let error = run(
            request(engine(base)),
            Arc::new(AtomicBool::new(false)),
            None,
            |_| Ok(()),
        )
        .unwrap_err();
        server.join().unwrap();
        assert!(error.contains("HTTP 400"));
        assert!(error.contains("Invalid model"));
        assert!(!error.contains("Authorization"));
    }

    #[test]
    fn sends_custom_headers_and_full_multiturn_history_in_order() {
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"OK\"}}]}\n\n",
            "data: [DONE]\n\n"
        );
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{body}"
        );
        let (base, server) = serve_once(response);
        let mut engine = engine(base);
        engine
            .headers
            .insert("X-CE-Free-Only".into(), "true".into());
        engine
            .headers
            .insert("X-CE-Pin-Offer".into(), "offer-42".into());
        let mut req = request(engine);
        req.prompt = "Current question".into();
        req.settings.history = vec![
            ChatMessage {
                role: "user".into(),
                content: "First question".into(),
            },
            ChatMessage {
                role: "assistant".into(),
                content: "First answer".into(),
            },
            ChatMessage {
                role: "user".into(),
                content: "Second question".into(),
            },
            ChatMessage {
                role: "assistant".into(),
                content: "Second answer".into(),
            },
            ChatMessage {
                role: "tool".into(),
                content: "ignored tool row".into(),
            },
        ];
        let mut events = Vec::new();
        run(req, Arc::new(AtomicBool::new(false)), None, |batch| {
            events.extend(batch);
            Ok(())
        })
        .unwrap();
        let request_text = server.join().unwrap();
        let lower = request_text.to_ascii_lowercase();
        assert!(lower.contains("x-ce-free-only: true"));
        assert!(lower.contains("x-ce-pin-offer: offer-42"));
        let payload: Value = serde_json::from_str(
            request_text
                .split_once("\r\n\r\n")
                .map(|(_, body)| body)
                .unwrap(),
        )
        .unwrap();
        let messages = payload["messages"].as_array().unwrap();
        let pairs: Vec<_> = messages
            .iter()
            .map(|message| {
                (
                    message["role"].as_str().unwrap(),
                    message["content"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            pairs.iter().map(|(role, _)| *role).collect::<Vec<_>>(),
            vec!["system", "user", "assistant", "user", "assistant", "user"]
        );
        assert!(pairs[0].1.contains("Mock OpenAI"));
        assert_eq!(pairs[1].1, "First question");
        assert_eq!(pairs[2].1, "First answer");
        assert_eq!(pairs[3].1, "Second question");
        assert_eq!(pairs[4].1, "Second answer");
        assert_eq!(pairs[5].1, "Current question");
        assert!(events.contains(&Event::Text("OK".into())));
    }

    #[test]
    fn history_trims_oldest_turns_when_the_request_exceeds_its_limit() {
        let system = json!({"role": "system", "content": "system"});
        let user = json!({"role": "user", "content": "now"});
        let old = json!({"role": "user", "content": "a".repeat(300_000)});
        let middle = json!({"role": "assistant", "content": "b".repeat(300_000)});
        let recent = json!({"role": "user", "content": "recent"});
        let history = vec![old, middle, recent];
        let body = build_body("Mock", "mock-model", system, user, &history).unwrap();
        assert!(body.len() <= REQUEST_BODY_LIMIT);
        let payload: Value = serde_json::from_str(&body).unwrap();
        let contents: Vec<_> = payload["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|message| message["content"].as_str().unwrap())
            .collect();
        assert_eq!(contents[0], "system");
        assert!(!contents.iter().any(|content| content.starts_with("aa")));
        assert!(contents.iter().any(|content| content.starts_with("bb")));
        assert!(contents.contains(&"recent"));
        assert_eq!(contents.last(), Some(&"now"));
    }

    #[test]
    fn history_is_kept_when_the_base_prompt_uses_more_than_half_the_limit() {
        let system = json!({"role": "system", "content": "s".repeat(300_000)});
        let user = json!({"role": "user", "content": "now"});
        let recent = json!({"role": "assistant", "content": "recent"});
        let body = build_body("Mock", "mock-model", system, user, &[recent]).unwrap();
        assert!(body.len() <= REQUEST_BODY_LIMIT);
        let payload: Value = serde_json::from_str(&body).unwrap();
        let messages = payload["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 3);
        assert_eq!(messages[1]["content"], "recent");
    }

    #[test]
    fn tool_call_responses_fail_with_a_clear_error_and_cancel_stops_the_turn() {
        let body =
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c\"}]}}]}\n\n";
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{body}"
        );
        let (base, server) = serve_once(response);
        let error = run(
            request(engine(base)),
            Arc::new(AtomicBool::new(false)),
            None,
            |_| Ok(()),
        )
        .unwrap_err();
        server.join().unwrap();
        assert!(error.contains("tool calls"));

        let cancel = Arc::new(AtomicBool::new(true));
        let error = run(
            request(engine("http://127.0.0.1:9/v1".into())),
            cancel,
            None,
            |_| Ok(()),
        )
        .unwrap_err();
        assert_eq!(error, "Stopped");
    }
}
