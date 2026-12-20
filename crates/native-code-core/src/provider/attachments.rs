//! Translate the same validated local images into each transport's wire format.
use super::*;
impl Request {
    pub(super) fn codex_input(&self) -> Result<Value, String> {
        let mut blocks = vec![json!({"type":"text","text":self.prompt})];
        for path in &self.settings.attachments {
            if let Some(path) = crate::composer::image_path(path)? {
                blocks.push(json!({"type":"localImage","path":path}));
            }
        }
        Ok(json!(blocks))
    }
    pub(super) fn claude_content(&self, prompt: &str) -> Result<Value, String> {
        let mut blocks = vec![json!({"type":"text","text":prompt})];
        let mut images = 0;
        for path in &self.settings.attachments {
            if let Some(image) = crate::composer::image_payload(path)? {
                blocks.push(json!({"type":"image","source":{"type":"base64","media_type":image.mime,"data":image.base64}}));
                images += 1;
            }
        }
        if images == 0 {
            return Ok(json!(prompt));
        }
        Ok(json!(blocks))
    }
    pub(super) fn acp_content(&self) -> Result<Value, String> {
        let mut blocks = vec![json!({"type":"text","text":self.prompt})];
        for path in &self.settings.attachments {
            if let Some(image) = crate::composer::image_payload(path)? {
                blocks.push(json!({"type":"image","mimeType":image.mime,"data":image.base64}));
            }
        }
        Ok(json!(blocks))
    }
    pub(super) fn pi_images(&self) -> Result<Value, String> {
        let mut blocks = Vec::new();
        for path in &self.settings.attachments {
            if let Some(image) = crate::composer::image_payload(path)? {
                blocks.push(json!({"type":"image","mimeType":image.mime,"data":image.base64}));
            }
        }
        Ok(json!(blocks))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG_SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];

    fn request(kind: Kind, cwd: &Path, prompt: &str) -> Request {
        Request {
            kind,
            binary: "unused".into(),
            cwd: cwd.into(),
            prompt: prompt.into(),
            provider_id: None,
            model: None,
            settings: Settings::default(),
        }
    }

    fn bitmap(path: &Path) {
        let image = image::RgbaImage::from_pixel(2, 2, image::Rgba([10, 20, 30, 255]));
        image
            .write_to(
                &mut std::fs::File::create(path).unwrap(),
                image::ImageFormat::Bmp,
            )
            .unwrap();
    }

    fn decode64(data: &str) -> Vec<u8> {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD
            .decode(data)
            .unwrap()
    }

    #[test]
    fn images_use_native_transport_blocks_and_text_stays_text() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("image.png");
        std::fs::write(&path, [137, 80, 78, 71]).unwrap();
        let mut request = request(Kind::Codex, temp.path(), "Look at this");
        assert_eq!(request.claude_content("hello").unwrap(), json!("hello"));
        request.settings.attachments.push(path.clone());
        assert_eq!(
            request.codex_input().unwrap()[1],
            json!({"type":"localImage","path":path})
        );
        let claude = request.claude_content("hello").unwrap();
        assert_eq!(claude[0], json!({"type":"text","text":"hello"}));
        assert_eq!(claude[1]["source"]["media_type"], "image/png");
        assert_eq!(claude[1]["source"]["data"], "iVBORw==");
        assert!(!claude[1]["source"]["data"]
            .as_str()
            .unwrap()
            .starts_with("data:"));
        let acp = request.acp_content().unwrap();
        assert_eq!(acp[1]["mimeType"], "image/png");
        assert_eq!(acp[1]["data"], "iVBORw==");
        let pi = request.pi_images().unwrap();
        assert_eq!(pi[0]["type"], "image");
        assert_eq!(pi[0]["mimeType"], "image/png");
        assert_eq!(pi[0]["data"], "iVBORw==");
        let prompt = crate::composer::prepare_prompt(
            "Look at this",
            temp.path().to_str().unwrap(),
            &request.settings.attachments,
        )
        .unwrap();
        assert!(prompt.contains(&format!("Attached file: {}", path.display())));
        assert!(prompt.ends_with("Look at this"));
        assert_eq!(request.codex_input().unwrap()[1]["type"], "localImage");
    }

    #[test]
    fn clipboard_bitmap_images_become_png_native_blocks_everywhere() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("pasted.bmp");
        bitmap(&path);
        assert_eq!(crate::composer::image_mime(&path), Some("image/bmp"));
        assert_eq!(crate::composer::direct_image_mime(&path), None);
        let payload = crate::composer::image_payload(&path).unwrap().unwrap();
        assert_eq!(payload.mime, "image/png");
        assert!(!payload.base64.starts_with("data:"));
        assert!(!payload.base64.contains('\n'));
        let png = decode64(&payload.base64);
        assert_eq!(&png[..8], &PNG_SIGNATURE);
        assert_eq!(
            image::load_from_memory(&png).unwrap().width(),
            2,
            "BMP decoded and re-encoded as PNG"
        );

        let mut request = request(Kind::Codex, temp.path(), "Describe this image");
        request.settings.attachments.push(path.clone());
        let codex = request.codex_input().unwrap();
        let local = codex[1]["path"].as_str().unwrap();
        assert_ne!(Path::new(local), path.as_path());
        assert!(Path::new(local).is_file());
        let cached = std::fs::read(local).unwrap();
        assert_eq!(&cached[..8], &PNG_SIGNATURE);
        // The conversion is cached, not rewritten on every frame.
        assert_eq!(
            request.codex_input().unwrap()[1]["path"].as_str().unwrap(),
            local
        );
        let claude = request.claude_content("Describe this image").unwrap();
        assert_eq!(claude[1]["source"]["media_type"], "image/png");
        assert_eq!(claude[1]["source"]["data"], payload.base64);
        let acp = request.acp_content().unwrap();
        assert_eq!(acp[1]["type"], "image");
        assert_eq!(acp[1]["mimeType"], "image/png");
        assert_eq!(acp[1]["data"], payload.base64);
        let pi = request.pi_images().unwrap();
        assert_eq!(pi[0]["mimeType"], "image/png");
        assert_eq!(pi[0]["data"], payload.base64);
        let prepared = crate::composer::prepare_prompt(
            "Describe this image",
            temp.path().to_str().unwrap(),
            &request.settings.attachments,
        )
        .unwrap();
        assert!(prepared.contains(&format!("Attached file: {}", path.display())));
        assert!(
            !prepared.contains("<attached_file>"),
            "a binary bitmap must never be embedded as text"
        );
    }

    #[test]
    fn steer_frames_keep_images_and_a_rejected_codex_steer_retries_with_them() {
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("image.png");
        std::fs::write(&image, [137, 80, 78, 71]).unwrap();
        for kind in [Kind::Codex, Kind::Claude, Kind::Pi, Kind::Omp] {
            let mut request = request(kind, temp.path(), "hello");
            request.provider_id = Some("thread".into());
            request.settings.attachments.push(image.clone());
            let mut protocol = Protocol::new(request);
            protocol.active_turn = Some("turn".into());
            protocol.follow_up_ready = true;
            let message = crate::follow_up::Message {
                id: "steer".into(),
                text: "look closer".into(),
                attachments: vec![image.clone()],
                ..Default::default()
            };
            let mut out = Vec::new();
            let events = protocol.steer(message.clone(), &mut out).unwrap();
            let frame: Value = serde_json::from_slice(&out).unwrap();
            match kind {
                Kind::Codex => {
                    assert_eq!(frame["method"], "turn/steer");
                    assert_eq!(frame["params"]["input"][1]["type"], "localImage");
                    assert_eq!(frame["params"]["input"][1]["path"], json!(image));
                    let wire = frame["id"].clone();
                    let failed = protocol
                        .frame(
                            json!({"id":wire,"error":{"message":"turn is closing"}}),
                            &mut out,
                        )
                        .unwrap();
                    assert!(matches!(
                        &failed[0],
                        Event::FollowUpFailed { id, .. } if id == "steer"
                    ));
                    out.clear();
                    protocol.steer(message.clone(), &mut out).unwrap();
                    let retry: Value = serde_json::from_slice(&out).unwrap();
                    assert_ne!(retry["id"], wire);
                    assert_eq!(retry["params"]["input"][1]["type"], "localImage");
                    assert_eq!(retry["params"]["input"][1]["path"], json!(image));
                    assert!(retry["params"]["input"][0]["text"]
                        .as_str()
                        .unwrap()
                        .contains("Attached file:"));
                }
                Kind::Claude => {
                    assert_eq!(frame["type"], "user");
                    assert_eq!(frame["message"]["content"][1]["type"], "image");
                    assert_eq!(
                        frame["message"]["content"][1]["source"]["media_type"],
                        "image/png"
                    );
                    assert_eq!(frame["message"]["content"][1]["source"]["data"], "iVBORw==");
                    assert_eq!(events, vec![Event::FollowUp(message)]);
                }
                Kind::Pi | Kind::Omp => {
                    assert_eq!(frame["type"], "steer");
                    assert_eq!(frame["images"][0]["type"], "image");
                    assert_eq!(frame["images"][0]["mimeType"], "image/png");
                    assert_eq!(frame["images"][0]["data"], "iVBORw==");
                    let wire = frame["id"].clone();
                    let delivered = protocol
                        .frame(
                            json!({"type":"response","id":wire,"success":true}),
                            &mut out,
                        )
                        .unwrap();
                    assert_eq!(delivered, vec![Event::FollowUp(message)]);
                }
                _ => unreachable!(),
            }
        }
    }

    #[test]
    fn codex_resume_fallback_sends_the_image_again() {
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("image.png");
        std::fs::write(&image, [137, 80, 78, 71]).unwrap();
        let mut request = request(Kind::Codex, temp.path(), "hello");
        request.provider_id = Some("gone".into());
        request.settings.attachments.push(image.clone());
        let mut protocol = Protocol::new(request);
        let mut out = Vec::new();
        protocol
            .frame(
                json!({"id":2,"error":{"message":"thread not found"}}),
                &mut out,
            )
            .unwrap();
        out.clear();
        protocol
            .frame(json!({"id":2,"result":{"thread":{"id":"fresh"}}}), &mut out)
            .unwrap();
        let frames: Vec<Value> = String::from_utf8_lossy(&out)
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let turn = frames
            .iter()
            .find(|frame| frame["method"] == "turn/start")
            .unwrap();
        assert_eq!(turn["params"]["input"][1]["type"], "localImage");
        assert_eq!(turn["params"]["input"][1]["path"], json!(image));
    }

    const CODEX_MOCK: &str = r#"
import json, os, sys
log = os.environ.get("MOCK_LOG")
def record(v):
    with open(log, "a") as f: f.write(json.dumps(v) + "\n")
def send(v):
    print(json.dumps(v), flush=True)
record({"__start": os.getpid()})
turn = 0
for line in sys.stdin:
    if not line.strip(): continue
    v = json.loads(line)
    record(v)
    mid = v.get("id")
    method = v.get("method")
    if method == "initialize":
        send({"id": mid, "result": {}})
    elif method in ("thread/start", "thread/resume"):
        send({"id": mid, "result": {"thread": {"id": "thread-1"}}})
    elif method == "turn/start":
        turn += 1
        send({"id": mid, "result": {"turn": {"id": "turn-%d" % turn}}})
        send({"method": "item/agentMessage/delta", "params": {"itemId": "answer", "delta": "ok"}})
        send({"method": "turn/completed", "params": {"turn": {"id": "turn-%d" % turn, "status": "completed"}}})
"#;

    const CLAUDE_MOCK: &str = r#"
import json, os, sys
log = os.environ.get("MOCK_LOG")
def record(v):
    with open(log, "a") as f: f.write(json.dumps(v) + "\n")
def send(v):
    print(json.dumps(v), flush=True)
record({"__start": os.getpid()})
for line in sys.stdin:
    if not line.strip(): continue
    v = json.loads(line)
    record(v)
    if v.get("type") == "control_request":
        send({"type":"control_response","response":{"subtype":"success","request_id":v["request_id"],"response":{}}})
    elif v.get("type") == "user":
        send({"type":"system","subtype":"init","session_id":"claude-sess","model":"claude-x"})
        send({"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"ok"}],"usage":{}}})
        send({"type":"result","subtype":"success","is_error":False,"result":"ok","session_id":"claude-sess"})
"#;

    const ACP_MOCK: &str = r#"
import json, os, sys
log = os.environ.get("MOCK_LOG")
def record(v):
    with open(log, "a") as f: f.write(json.dumps(v) + "\n")
def send(v):
    print(json.dumps(v), flush=True)
record({"__start": os.getpid()})
for line in sys.stdin:
    if not line.strip(): continue
    v = json.loads(line)
    record(v)
    mid = v.get("id")
    method = v.get("method")
    if mid is None:
        continue
    if method == "initialize":
        send({"id": mid, "result": {"protocolVersion": 1, "authMethods": [], "agentCapabilities": {}}})
    elif method == "authenticate":
        send({"id": mid, "result": {}})
    elif method in ("session/new", "session/load", "session/resume"):
        send({"id": mid, "result": {"sessionId": "acp-sess", "configOptions": []}})
    elif method == "session/prompt":
        send({"id": mid, "result": {"stopReason": "end_turn"}})
"#;

    const PI_MOCK: &str = r#"
import json, os, sys
log = os.environ.get("MOCK_LOG")
def record(v):
    with open(log, "a") as f: f.write(json.dumps(v) + "\n")
def send(v):
    print(json.dumps(v), flush=True)
record({"__start": os.getpid()})
for line in sys.stdin:
    if not line.strip(): continue
    v = json.loads(line)
    record(v)
    typ = v.get("type")
    mid = v.get("id")
    if typ == "get_state":
        send({"type":"response","id":mid,"success":True,"data":{"sessionId":"pi-sess","model":{"provider":"p","id":"m","contextWindow":100000}}})
    elif typ in ("get_commands", "get_available_commands"):
        send({"type":"response","id":mid,"success":True,"data":{"commands":[]}})
    elif typ == "set_fast_mode":
        send({"type":"response","id":mid,"success":True})
    elif typ == "prompt":
        send({"type":"response","id":mid,"success":True})
        send({"type":"agent_start"})
        send({"type":"agent_end"})
    elif typ == "get_session_stats":
        send({"type":"response","id":mid,"success":True,"data":{"contextUsage":{"tokens":1,"contextWindow":100000}}})
"#;

    fn frames(path: &Path) -> Vec<Value> {
        std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    #[test]
    fn mock_transports_receive_the_bitmap_as_a_native_image_frame() {
        let temp = tempfile::tempdir().unwrap();
        let bitmap_path = temp.path().join("shot.bmp");
        bitmap(&bitmap_path);
        let payload = crate::composer::image_payload(&bitmap_path)
            .unwrap()
            .unwrap();
        let prompt = crate::composer::prepare_prompt(
            "What is in this screenshot?",
            temp.path().to_str().unwrap(),
            std::slice::from_ref(&bitmap_path),
        )
        .unwrap();
        let cases: &[(&str, Kind, &str)] = &[
            ("codex", Kind::Codex, CODEX_MOCK),
            ("claude", Kind::Claude, CLAUDE_MOCK),
            ("cursor", Kind::Cursor, ACP_MOCK),
            ("pi", Kind::Pi, PI_MOCK),
            ("omp", Kind::Omp, PI_MOCK),
        ];
        for (name, kind, script) in cases {
            let Some((fixture, binary)) = crate::provider::test_support::python_fixture(script)
            else {
                eprintln!("sin Python: se omiten los frames mock");
                return;
            };
            let log = fixture.path().join("frames.log");
            let request = Request {
                kind: *kind,
                binary,
                cwd: fixture.path().into(),
                prompt: prompt.clone(),
                provider_id: None,
                model: match kind {
                    Kind::Pi | Kind::Omp => Some("p/m".into()),
                    _ => None,
                },
                settings: Settings {
                    attachments: vec![bitmap_path.clone()],
                    environment: HashMap::from([(
                        "MOCK_LOG".into(),
                        log.to_string_lossy().into_owned(),
                    )]),
                    ..Default::default()
                },
            };
            run(request, Arc::new(AtomicBool::new(false)), |_| Ok(())).unwrap();
            let recorded = frames(&log);
            match kind {
                Kind::Codex => {
                    let turn = recorded
                        .iter()
                        .find(|frame| frame["method"] == "turn/start")
                        .unwrap();
                    assert_eq!(turn["params"]["input"][0]["type"], "text");
                    assert!(turn["params"]["input"][0]["text"]
                        .as_str()
                        .unwrap()
                        .contains("Attached file:"));
                    assert_eq!(turn["params"]["input"][1]["type"], "localImage");
                    let path = Path::new(turn["params"]["input"][1]["path"].as_str().unwrap());
                    assert!(path.is_file(), "{name}: converted image file missing");
                    assert_eq!(&std::fs::read(path).unwrap()[..8], &PNG_SIGNATURE);
                }
                Kind::Claude => {
                    let user = recorded
                        .iter()
                        .find(|frame| frame["type"] == "user")
                        .unwrap();
                    let content = &user["message"]["content"];
                    assert!(content[0]["text"]
                        .as_str()
                        .unwrap()
                        .contains("Attached file:"));
                    assert_eq!(content[1]["type"], "image");
                    assert_eq!(content[1]["source"]["media_type"], "image/png");
                    assert_eq!(content[1]["source"]["data"], payload.base64);
                }
                Kind::Cursor => {
                    let prompt = recorded
                        .iter()
                        .find(|frame| frame["method"] == "session/prompt")
                        .unwrap();
                    let content = &prompt["params"]["prompt"];
                    assert!(content[0]["text"]
                        .as_str()
                        .unwrap()
                        .contains("Attached file:"));
                    assert_eq!(content[1]["type"], "image");
                    assert_eq!(content[1]["mimeType"], "image/png");
                    assert_eq!(content[1]["data"], payload.base64);
                }
                Kind::Pi | Kind::Omp => {
                    let prompt = recorded
                        .iter()
                        .find(|frame| frame["type"] == "prompt")
                        .unwrap();
                    assert!(prompt["message"]
                        .as_str()
                        .unwrap()
                        .contains("Attached file:"));
                    assert_eq!(prompt["images"][0]["type"], "image");
                    assert_eq!(prompt["images"][0]["mimeType"], "image/png");
                    assert_eq!(prompt["images"][0]["data"], payload.base64);
                }
                _ => unreachable!(),
            }
        }
    }

    const PARKED_CHILD: &str = "NATIVE_CODE_ATTACHMENT_PARKED_CHILD";

    #[test]
    fn parked_reuse_sends_each_turns_own_images() {
        if std::env::var_os(PARKED_CHILD).is_none() {
            // The idle pool is process-wide; isolate it like parked::tests.
            let output = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "provider::attachments::tests::parked_reuse_sends_each_turns_own_images",
                    "--nocapture",
                ])
                .env(PARKED_CHILD, "1")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let Some((fixture, binary)) = crate::provider::test_support::python_fixture(CODEX_MOCK)
        else {
            return;
        };
        let first_image = fixture.path().join("first.png");
        let second_image = fixture.path().join("second.png");
        std::fs::write(&first_image, [137, 80, 78, 71]).unwrap();
        std::fs::write(&second_image, [1, 2, 3, 4]).unwrap();
        let log = fixture.path().join("frames.log");
        configure_idle_agents(1);
        let make = |provider_id: Option<String>, image: &Path, prompt: &str| Request {
            kind: Kind::Codex,
            binary: binary.clone(),
            cwd: fixture.path().into(),
            prompt: crate::composer::prepare_prompt(
                prompt,
                fixture.path().to_str().unwrap(),
                std::slice::from_ref(&image.to_path_buf()),
            )
            .unwrap(),
            provider_id,
            model: None,
            settings: Settings {
                attachments: vec![image.to_path_buf()],
                environment: HashMap::from([(
                    "MOCK_LOG".into(),
                    log.to_string_lossy().into_owned(),
                )]),
                ..Default::default()
            },
        };
        let mut session = None;
        run(
            make(None, &first_image, "first"),
            Arc::new(AtomicBool::new(false)),
            |events| {
                for event in events {
                    if let Event::SessionId(id) = event {
                        session = Some(id);
                    }
                }
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(session.as_deref(), Some("thread-1"));
        run(
            make(session.clone(), &second_image, "second"),
            Arc::new(AtomicBool::new(false)),
            |_| Ok(()),
        )
        .unwrap();
        configure_idle_agents(0);
        let recorded = frames(&log);
        assert_eq!(
            recorded
                .iter()
                .filter(|frame| frame.get("__start").is_some())
                .count(),
            1,
            "the second turn reused the parked provider process"
        );
        assert!(recorded
            .iter()
            .any(|frame| frame["method"] == "thread/resume"));
        let turns: Vec<_> = recorded
            .iter()
            .filter(|frame| frame["method"] == "turn/start")
            .collect();
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[0]["params"]["input"][1]["path"], json!(first_image));
        assert_eq!(turns[1]["params"]["input"][1]["path"], json!(second_image));
        assert_eq!(turns[1]["params"]["input"][0]["type"], "text");
        assert!(turns[1]["params"]["input"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Attached file:"));
    }
}
