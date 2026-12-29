//! Core image-generation tests against a local mock HTTP server. No real
//! provider is contacted and no keys are real.
use super::{
    config::{load_at, save_at, Config, Provider},
    service::{ImageService, ImageToolOutput, MAX_IMAGE_BYTES},
    tools::{execute_tool, ToolContext, TurnMeter},
};
use crate::artifacts::{ArtifactDraft, ArtifactKind};
use crate::store::Store;
use base64::Engine;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use zeroize::Zeroizing;

const SECRET: &str = "test-secret-image-key";
const PNG_B64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";

fn png_bytes() -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(PNG_B64)
        .unwrap()
}

#[derive(Clone, Debug)]
struct Recorded {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

impl Recorded {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

struct MockServer {
    address: SocketAddr,
    requests: Arc<Mutex<Vec<Recorded>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl MockServer {
    fn start(responses: Vec<(u16, &'static str, Vec<u8>)>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let logged = requests.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let owner = stop.clone();
        let responses = Arc::new(Mutex::new(responses));
        let handle = thread::Builder::new()
            .name("nc-image-tests".into())
            .spawn(move || {
                while !owner.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let response = {
                                let mut queue = responses.lock().unwrap();
                                if queue.is_empty() {
                                    (
                                        500,
                                        "application/json",
                                        b"{\"error\":{\"message\":\"unexpected request\"}}"
                                            .to_vec(),
                                    )
                                } else {
                                    queue.remove(0)
                                }
                            };
                            if let Some(recorded) = read_request(&mut stream) {
                                logged.lock().unwrap().push(recorded);
                            }
                            write_response(&mut stream, response);
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(2));
                        }
                        Err(_) => break,
                    }
                }
            })
            .unwrap();
        Self {
            address,
            requests,
            stop,
            handle: Some(handle),
        }
    }

    fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    fn requests(&self) -> Vec<Recorded> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(self.address);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn read_request(stream: &mut TcpStream) -> Option<Recorded> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut data = Vec::new();
    let mut buffer = [0u8; 8192];
    let header_end = loop {
        if let Some(at) = data.windows(4).position(|window| window == b"\r\n\r\n") {
            break at;
        }
        if data.len() > 1024 * 1024 {
            return None;
        }
        let read = stream.read(&mut buffer).ok()?;
        if read == 0 {
            return None;
        }
        data.extend_from_slice(&buffer[..read]);
    };
    let head = String::from_utf8_lossy(&data[..header_end]).into_owned();
    let mut lines = head.lines();
    let request_line = lines.next()?;
    let mut words = request_line.split_whitespace();
    let method = words.next()?.to_owned();
    let path = words.next()?.to_owned();
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    let length = headers
        .get("content-length")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = data[header_end + 4..].to_vec();
    while body.len() < length {
        let read = stream.read(&mut buffer).ok()?;
        if read == 0 {
            break;
        }
        body.extend_from_slice(&buffer[..read]);
    }
    body.truncate(length);
    Some(Recorded {
        method,
        path,
        headers,
        body,
    })
}

fn write_response(
    stream: &mut TcpStream,
    (status, content_type, body): (u16, &'static str, Vec<u8>),
) {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        _ => "Status",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&body);
    let _ = stream.flush();
}

fn json_response(status: u16, value: Value) -> (u16, &'static str, Vec<u8>) {
    (
        status,
        "application/json",
        serde_json::to_vec(&value).unwrap(),
    )
}

fn openai_image_response() -> (u16, &'static str, Vec<u8>) {
    json_response(200, json!({"created": 1, "data": [{"b64_json": PNG_B64}]}))
}

fn test_service(dir: &Path) -> ImageService {
    ImageService::with_key_resolver(
        dir.to_path_buf(),
        Arc::new(|reference| match reference {
            "vault:images-test" => Ok(Zeroizing::new(SECRET.to_owned())),
            other => Err(format!("Unknown test vault entry {other}")),
        }),
    )
    .unwrap()
}

fn configure(
    service: &ImageService,
    provider: Provider,
    model: &str,
    base_url: &str,
    max_per_turn: u32,
    max_per_call: u32,
) {
    service
        .save_config(&Config {
            enabled: true,
            provider,
            model: model.to_owned(),
            api_key_ref: "vault:images-test".into(),
            base_url: base_url.to_owned(),
            max_per_turn,
            max_per_call,
        })
        .unwrap();
}

fn output(result: &str) -> ImageToolOutput {
    serde_json::from_str(result).unwrap()
}

#[test]
fn config_round_trips_validates_vault_references_and_limits() {
    let dir = tempfile::tempdir().unwrap();
    let default = load_at(dir.path()).unwrap();
    assert!(!default.enabled);
    assert!(!default.available());
    assert_eq!(default.effective_model(), "gpt-image-1");

    let literal = Config {
        enabled: true,
        provider: Provider::OpenAi,
        model: "gpt-image-1".into(),
        api_key_ref: "sk-literal-secret".into(),
        base_url: String::new(),
        max_per_turn: 4,
        max_per_call: 2,
    };
    assert!(save_at(dir.path(), &literal)
        .unwrap_err()
        .contains("Vault reference"));

    let good = Config {
        api_key_ref: " vault:openai-images ".into(),
        model: " gpt-image-1 ".into(),
        max_per_turn: 10,
        max_per_call: 4,
        ..literal.clone()
    };
    save_at(dir.path(), &good).unwrap();
    let loaded = load_at(dir.path()).unwrap();
    assert_eq!(loaded.api_key_ref, "vault:openai-images");
    assert_eq!(loaded.model, "gpt-image-1");
    assert!(loaded.configured());
    assert!(loaded.available());
    let raw = std::fs::read_to_string(dir.path().join("images.json")).unwrap();
    assert!(raw.contains("\"version\": 1"));
    assert!(!raw.contains(SECRET));

    let mut bad = good.clone();
    bad.max_per_turn = 11;
    assert!(save_at(dir.path(), &bad)
        .unwrap_err()
        .contains("Max images per turn"));
    bad = good.clone();
    bad.max_per_call = 5;
    assert!(save_at(dir.path(), &bad)
        .unwrap_err()
        .contains("Max images per call"));
    bad = good.clone();
    bad.base_url = "https://user:pass@example.com/v1".into();
    assert!(save_at(dir.path(), &bad)
        .unwrap_err()
        .contains("credentials"));
    bad = good.clone();
    bad.base_url = "ftp://example.com".into();
    assert!(save_at(dir.path(), &bad).is_err());

    std::fs::write(
        dir.path().join("images.json"),
        r#"{"version":2,"config":{"enabled":false}}"#,
    )
    .unwrap();
    assert!(load_at(dir.path()).unwrap_err().contains("version 2"));
}

#[test]
fn openai_generate_sends_request_stores_files_and_returns_compact_refs() {
    let dir = tempfile::tempdir().unwrap();
    let png = png_bytes();
    let server = MockServer::start(vec![json_response(
        200,
        json!({
            "data": [
                {"b64_json": PNG_B64},
                {"b64_json": PNG_B64}
            ]
        }),
    )]);
    let service = test_service(dir.path());
    configure(
        &service,
        Provider::OpenAi,
        "gpt-image-1",
        &server.url(),
        4,
        4,
    );
    let result = execute_tool(
        "generate_image",
        &json!({
            "prompt": "a calm monochrome workspace",
            "size": "1536x1024",
            "n": 2
        }),
        &service,
        &ToolContext::new(dir.path().to_path_buf()),
        &TurnMeter::new(),
    )
    .unwrap();
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].path, "/images/generations");
    assert_eq!(
        requests[0].headers.get("authorization").map(String::as_str),
        Some(format!("Bearer {SECRET}").as_str())
    );
    let body = requests[0].json();
    assert_eq!(body["model"], "gpt-image-1");
    assert_eq!(body["prompt"], "a calm monochrome workspace");
    assert_eq!(body["size"], "1536x1024");
    assert_eq!(body["n"], 2);
    assert!(body.get("response_format").is_none());

    let parsed = output(&result);
    assert_eq!(parsed.count, 2);
    assert_eq!(parsed.images.len(), 2);
    assert!(!parsed.partial);
    let image = &parsed.images[0];
    assert!(image.id.starts_with("img-"));
    assert_eq!(image.mime, "image/png");
    assert_eq!(image.provider, "openai");
    assert_eq!(image.model, "gpt-image-1");
    assert_eq!(image.size, "1536x1024");
    assert_eq!((image.width, image.height), (1, 1));
    assert!(image.url.starts_with("file://"));
    let path = Path::new(&image.path);
    assert!(path.is_file());
    assert!(path.starts_with(service.generated_dir()));
    assert_eq!(std::fs::read(path).unwrap(), png);
    assert!(!result.contains(SECRET));
    assert!(!result.contains("calm monochrome"));

    // Identical bytes keep a stable id and path.
    let reused = service
        .store_generated(
            png.clone(),
            None,
            Provider::OpenAi,
            "gpt-image-1",
            "1536x1024",
        )
        .unwrap();
    assert_eq!(reused.id, image.id);
    assert_eq!(reused.path, image.path);

    let meter = TurnMeter::new();
    assert_eq!(meter.used(), 0);
    meter.record(2);
    assert_eq!(meter.used(), 2);
}

#[test]
fn openai_edit_uses_multipart_for_local_paths_and_generated_ids() {
    let dir = tempfile::tempdir().unwrap();
    let png = png_bytes();
    let source = dir.path().join("source.png");
    std::fs::write(&source, &png).unwrap();
    let server = MockServer::start(vec![openai_image_response(), openai_image_response()]);
    let service = test_service(dir.path());
    let context = ToolContext::new(dir.path().to_path_buf());

    configure(&service, Provider::OpenAi, "dall-e-2", &server.url(), 4, 4);
    let result = execute_tool(
        "edit_image",
        &json!({"prompt": "add a lamp", "image": "source.png", "size": "1024x1024"}),
        &service,
        &context,
        &TurnMeter::new(),
    )
    .unwrap();
    assert_eq!(output(&result).count, 1);
    let first = &server.requests()[0];
    assert_eq!(first.path, "/images/edits");
    assert!(first
        .headers
        .get("content-type")
        .unwrap()
        .starts_with("multipart/form-data; boundary="));
    let text = first.text();
    assert!(text.contains("name=\"image\"; filename=\"source.png\""));
    assert!(text.contains("name=\"model\""));
    assert!(text.contains("dall-e-2"));
    assert!(text.contains("name=\"prompt\""));
    assert!(text.contains("add a lamp"));
    assert!(text.contains("name=\"response_format\""));
    assert!(text.contains("b64_json"));
    assert!(text.contains("name=\"size\""));

    configure(
        &service,
        Provider::OpenAi,
        "gpt-image-1",
        &server.url(),
        4,
        4,
    );
    let generated_id = output(&result).images[0].id.clone();
    let second = execute_tool(
        "edit_image",
        &json!({"prompt": "make it night", "image": generated_id}),
        &service,
        &context,
        &TurnMeter::new(),
    )
    .unwrap();
    assert_eq!(output(&second).count, 1);
    let second_request = &server.requests()[1];
    let text = second_request.text();
    assert!(text.contains("name=\"image[]\"; filename=\"source.png\""));
    assert!(!text.contains("response_format"));
    assert!(text.contains("gpt-image-1"));
}

#[test]
fn gemini_and_openrouter_generate_edit_and_loop_for_n() {
    let dir = tempfile::tempdir().unwrap();
    let png = png_bytes();
    let source = dir.path().join("source.png");
    std::fs::write(&source, &png).unwrap();
    let encoded = base64::engine::general_purpose::STANDARD.encode(&png);
    let gemini = json_response(
        200,
        json!({"candidates": [{"content": {"parts": [
            {"text": "Here is your image"},
            {"inlineData": {"mimeType": "image/png", "data": PNG_B64}}
        ]}}]}),
    );
    let server = MockServer::start(vec![gemini.clone(), gemini.clone(), gemini]);
    let service = test_service(dir.path());
    let context = ToolContext::new(dir.path().to_path_buf());
    configure(
        &service,
        Provider::Gemini,
        "gemini-2.5-flash-image",
        &server.url(),
        4,
        4,
    );

    let generated = execute_tool(
        "generate_image",
        &json!({"prompt": "monochrome desk", "size": "1536x1024", "n": 2}),
        &service,
        &context,
        &TurnMeter::new(),
    )
    .unwrap();
    let parsed = output(&generated);
    assert_eq!(parsed.count, 2);
    assert_eq!(parsed.images[0].provider, "gemini");
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    for request in &requests {
        assert_eq!(
            request.path,
            "/v1beta/models/gemini-2.5-flash-image:generateContent"
        );
        assert_eq!(
            request.headers.get("x-goog-api-key").map(String::as_str),
            Some(SECRET)
        );
        assert!(!request.headers.contains_key("authorization"));
        let body = request.json();
        let text = body["contents"][0]["parts"][0]["text"].as_str().unwrap();
        assert!(text.contains("monochrome desk"));
        assert!(text.contains("3:2"));
        assert_eq!(
            body["generationConfig"]["responseModalities"],
            json!(["TEXT", "IMAGE"])
        );
    }

    execute_tool(
        "edit_image",
        &json!({"prompt": "add a cup", "image": "source.png"}),
        &service,
        &context,
        &TurnMeter::new(),
    )
    .unwrap();
    let edit = &server.requests()[2];
    let body = edit.json();
    let parts = body["contents"][0]["parts"].as_array().unwrap();
    assert_eq!(parts[1]["inlineData"]["mimeType"], "image/png");
    assert_eq!(parts[1]["inlineData"]["data"], encoded);

    let dir2 = tempfile::tempdir().unwrap();
    std::fs::write(dir2.path().join("source.png"), &png).unwrap();
    let server2 = MockServer::start(vec![
        json_response(
            200,
            json!({"choices": [{"message": {"images": [
                {"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{PNG_B64}")}}
            ]}}]}),
        ),
        json_response(
            200,
            json!({"choices": [{"message": {"content": [
                {"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{PNG_B64}")}}
            ]}}]}),
        ),
    ]);
    let service2 = test_service(dir2.path());
    configure(
        &service2,
        Provider::OpenRouter,
        "google/gemini-2.5-flash-image",
        &server2.url(),
        4,
        4,
    );
    let result = execute_tool(
        "generate_image",
        &json!({"prompt": "poster", "size": "1024x1024"}),
        &service2,
        &ToolContext::new(dir2.path().to_path_buf()),
        &TurnMeter::new(),
    )
    .unwrap();
    assert_eq!(output(&result).images[0].provider, "openrouter");
    let openrouter = &server2.requests()[0];
    assert_eq!(openrouter.path, "/chat/completions");
    assert_eq!(
        openrouter.headers.get("authorization").map(String::as_str),
        Some(format!("Bearer {SECRET}").as_str())
    );
    let body = openrouter.json();
    assert_eq!(body["modalities"], json!(["image", "text"]));
    assert_eq!(body["messages"][0]["content"][0]["type"], "text");
    assert_eq!(body["model"], "google/gemini-2.5-flash-image");

    execute_tool(
        "edit_image",
        &json!({"prompt": "brighter", "image": "source.png"}),
        &service2,
        &ToolContext::new(dir2.path().to_path_buf()),
        &TurnMeter::new(),
    )
    .unwrap();
    let edit = &server2.requests()[1];
    let body = edit.json();
    assert_eq!(body["messages"][0]["content"][1]["type"], "image_url");
    assert!(body["messages"][0]["content"][1]["image_url"]["url"]
        .as_str()
        .unwrap()
        .starts_with("data:image/png;base64,"));
}

#[test]
fn image_artifacts_and_local_sources_are_validated_for_edits() {
    let dir = tempfile::tempdir().unwrap();
    let server = MockServer::start(vec![openai_image_response()]);
    let service = test_service(dir.path());
    configure(
        &service,
        Provider::OpenAi,
        "gpt-image-1",
        &server.url(),
        4,
        4,
    );
    let store = Arc::new(Mutex::new(
        Store::open_desktop(Path::new(":memory:")).unwrap(),
    ));
    let session = store.lock().unwrap().create("codex", "/repo").unwrap();
    let data_uri = format!("data:image/png;base64,{PNG_B64}");
    store
        .lock()
        .unwrap()
        .publish_artifact(
            ArtifactDraft {
                id: Some("painted".into()),
                kind: Some(ArtifactKind::Image),
                title: Some("Painted".into()),
                body: Some(data_uri.clone()),
                ..Default::default()
            },
            session.id,
            "/repo",
            "codex",
        )
        .unwrap();
    store
        .lock()
        .unwrap()
        .publish_artifact(
            ArtifactDraft {
                id: Some("report".into()),
                kind: Some(ArtifactKind::Document),
                title: Some("Report".into()),
                body: Some("# Notes".into()),
                ..Default::default()
            },
            session.id,
            "/repo",
            "codex",
        )
        .unwrap();
    let context = ToolContext {
        cwd: dir.path().to_path_buf(),
        store: Some(store.clone()),
        ..Default::default()
    };
    let result = execute_tool(
        "edit_image",
        &json!({"prompt": "add moonlight", "artifact": "painted"}),
        &service,
        &context,
        &TurnMeter::new(),
    )
    .unwrap();
    assert_eq!(output(&result).count, 1);
    let text = server.requests()[0].text();
    assert!(text.contains("add moonlight"));
    assert!(text.contains("filename=\"source.png\""));

    let non_image = execute_tool(
        "edit_image",
        &json!({"prompt": "x", "artifact": "report"}),
        &service,
        &context,
        &TurnMeter::new(),
    )
    .unwrap_err();
    assert!(non_image.contains("not an image artifact"));
    assert!(execute_tool(
        "edit_image",
        &json!({"prompt": "x", "artifact": "missing"}),
        &service,
        &context,
        &TurnMeter::new(),
    )
    .unwrap_err()
    .contains("not found"));

    assert!(execute_tool(
        "edit_image",
        &json!({"prompt": "x"}),
        &service,
        &context,
        &TurnMeter::new(),
    )
    .unwrap_err()
    .contains("needs image"));
    assert!(execute_tool(
        "edit_image",
        &json!({"prompt": "x", "image": "a.png", "artifact": "painted"}),
        &service,
        &context,
        &TurnMeter::new(),
    )
    .unwrap_err()
    .contains("either image or artifact"));
    assert!(execute_tool(
        "edit_image",
        &json!({"prompt": "x", "image": "missing.png"}),
        &service,
        &context,
        &TurnMeter::new(),
    )
    .unwrap_err()
    .contains("not found"));
    let not_image = dir.path().join("notes.txt");
    std::fs::write(&not_image, "plain text").unwrap();
    assert!(execute_tool(
        "edit_image",
        &json!({"prompt": "x", "image": "notes.txt"}),
        &service,
        &context,
        &TurnMeter::new(),
    )
    .unwrap_err()
    .contains("not a supported"));
}

#[test]
fn limits_configuration_and_argument_errors_do_not_call_the_provider() {
    let dir = tempfile::tempdir().unwrap();
    let server = MockServer::start(vec![json_response(
        200,
        json!({"data": [{"b64_json": PNG_B64}, {"b64_json": PNG_B64}]}),
    )]);
    let service = test_service(dir.path());
    let context = ToolContext::new(dir.path().to_path_buf());

    service
        .save_config(&Config {
            enabled: false,
            api_key_ref: "vault:images-test".into(),
            base_url: server.url(),
            ..Default::default()
        })
        .unwrap();
    let disabled = execute_tool(
        "generate_image",
        &json!({"prompt": "x"}),
        &service,
        &context,
        &TurnMeter::new(),
    )
    .unwrap_err();
    assert!(disabled.contains("disabled"));
    assert!(disabled.contains("Settings -> Images"));

    service
        .save_config(&Config {
            enabled: true,
            api_key_ref: String::new(),
            base_url: server.url(),
            ..Default::default()
        })
        .unwrap();
    let unconfigured = execute_tool(
        "generate_image",
        &json!({"prompt": "x"}),
        &service,
        &context,
        &TurnMeter::new(),
    )
    .unwrap_err();
    assert!(unconfigured.contains("not configured"));
    assert!(unconfigured.contains("Vault"));

    configure(
        &service,
        Provider::OpenAi,
        "gpt-image-1",
        &server.url(),
        2,
        1,
    );
    let per_call = execute_tool(
        "generate_image",
        &json!({"prompt": "x", "n": 2}),
        &service,
        &context,
        &TurnMeter::new(),
    )
    .unwrap_err();
    assert!(per_call.contains("per-call"));
    assert!(server.requests().is_empty());

    configure(
        &service,
        Provider::OpenAi,
        "gpt-image-1",
        &server.url(),
        2,
        2,
    );
    let meter = TurnMeter::new();
    let first = execute_tool(
        "generate_image",
        &json!({"prompt": "x", "n": 2}),
        &service,
        &context,
        &meter,
    )
    .unwrap();
    assert_eq!(output(&first).count, 2);
    assert_eq!(meter.used(), 2);
    let exhausted = execute_tool(
        "generate_image",
        &json!({"prompt": "x"}),
        &service,
        &context,
        &meter,
    )
    .unwrap_err();
    assert!(exhausted.contains("per-turn image limit"));
    assert!(exhausted.contains("(2)"));
    assert_eq!(server.requests().len(), 1);

    for (args, needle) in [
        (json!({"prompt": "x", "extra": 1}), "Unknown argument"),
        (json!({"prompt": "   "}), "empty"),
        (json!({"prompt": "x", "size": "huge"}), "size must"),
        (json!({"prompt": "x", "size": "10x10"}), "size sides"),
        (json!({"prompt": "x", "n": 5}), "between 1 and 4"),
        (json!({"prompt": "x", "n": "two"}), "n must be"),
    ] {
        let error = execute_tool(
            "generate_image",
            &args,
            &service,
            &context,
            &TurnMeter::new(),
        )
        .unwrap_err();
        assert!(error.contains(needle), "{args}: {error}");
    }
    assert!(execute_tool(
        "generated_image",
        &json!({}),
        &service,
        &context,
        &TurnMeter::new()
    )
    .unwrap_err()
    .contains("Unknown image tool"));
    assert!(execute_tool(
        "image_docs",
        &json!({}),
        &service,
        &context,
        &TurnMeter::new()
    )
    .unwrap()
    .contains("generate_image"));
}

#[test]
fn provider_errors_are_actionable_and_redact_keys() {
    let dir = tempfile::tempdir().unwrap();
    let server = MockServer::start(vec![
        json_response(
            401,
            json!({"error": {"message": format!("invalid api key {SECRET}")}}),
        ),
        json_response(429, json!({"error": {"message": "slow down"}})),
        json_response(500, json!({"error": {"message": "boom"}})),
        (200, "application/json", b"{not json".to_vec()),
        json_response(200, json!({"data": []})),
    ]);
    let service = test_service(dir.path());
    configure(
        &service,
        Provider::OpenAi,
        "gpt-image-1",
        &server.url(),
        4,
        4,
    );
    let context = ToolContext::new(dir.path().to_path_buf());
    let call = |meter: &TurnMeter| {
        execute_tool(
            "generate_image",
            &json!({"prompt": "secret prompt"}),
            &service,
            &context,
            meter,
        )
    };
    let unauthorized = call(&TurnMeter::new()).unwrap_err();
    assert!(unauthorized.contains("HTTP 401"));
    assert!(unauthorized.contains("Vault"));
    assert!(!unauthorized.contains(SECRET));
    let limited = call(&TurnMeter::new()).unwrap_err();
    assert!(limited.contains("HTTP 429"));
    assert!(limited.contains("rate-limited"));
    let server_error = call(&TurnMeter::new()).unwrap_err();
    assert!(server_error.contains("HTTP 500"));
    assert!(server_error.contains("server error"));
    let invalid = call(&TurnMeter::new()).unwrap_err();
    assert!(invalid.contains("invalid JSON"));
    let empty = call(&TurnMeter::new()).unwrap_err();
    assert!(empty.contains("no image"));
    let files: Vec<_> = std::fs::read_dir(service.generated_dir())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert!(
        files.is_empty(),
        "failed calls must not store images: {files:?}"
    );
    assert_eq!(server.requests().len(), 5);
}

#[test]
fn storage_normalizes_other_raster_formats_and_enforces_limits() {
    use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
    let dir = tempfile::tempdir().unwrap();
    let service = test_service(dir.path());
    let bmp = {
        let image = DynamicImage::ImageRgb8(RgbImage::from_pixel(2, 2, Rgb([10, 20, 30])));
        let mut bytes = Vec::new();
        image
            .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Bmp)
            .unwrap();
        bytes
    };
    let stored = service
        .store_generated(
            bmp,
            Some("image/bmp"),
            Provider::OpenAi,
            "gpt-image-1",
            "1024x1024",
        )
        .unwrap();
    assert_eq!(stored.mime, "image/png");
    assert_eq!((stored.width, stored.height), (2, 2));
    assert!(stored.path.ends_with(".png"));
    assert!(Path::new(&stored.path).is_file());

    assert!(service
        .store_generated(
            b"not an image".to_vec(),
            None,
            Provider::OpenAi,
            "m",
            "1024x1024"
        )
        .unwrap_err()
        .contains("not a supported"));

    let wide = {
        let image = DynamicImage::ImageRgb8(RgbImage::from_pixel(9000, 1, Rgb([1, 2, 3])));
        let mut bytes = Vec::new();
        image
            .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
            .unwrap();
        bytes
    };
    assert!(wide.len() as u64 <= MAX_IMAGE_BYTES);
    assert!(service
        .store_generated(wide, None, Provider::OpenAi, "m", "1024x1024")
        .unwrap_err()
        .contains("dimensions"));
}
