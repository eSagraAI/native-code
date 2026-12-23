use super::*;
use std::{collections::HashMap, path::PathBuf};

struct Fixture(PathBuf);
impl Fixture {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "native-code-{tag}-{}-{}",
            std::process::id(),
            native_code_core::time::now_ms()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> &std::path::Path {
        &self.0
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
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
    if os.environ.get("MOCK_FAIL") == "1":
        if v.get("method") == "initialize":
            send({"id": v.get("id"), "error": {"message": "provider unavailable"}})
            break
        continue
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

#[cfg(windows)]
fn find_python() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        for name in ["python.exe", "python3.exe"] {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn python_fixture(tag: &str, script: &str) -> Option<(Fixture, PathBuf)> {
    let temp = Fixture::new(tag);
    let py = temp.path().join("fixture.py");
    std::fs::write(&py, script).ok()?;
    #[cfg(windows)]
    let binary = {
        let python = find_python()?;
        let cmd = temp.path().join("fixture.cmd");
        std::fs::write(
            &cmd,
            format!(
                "@echo off\r\n\"{}\" \"%~dp0fixture.py\" %*\r\n",
                python.display()
            ),
        )
        .ok()?;
        cmd
    };
    #[cfg(unix)]
    let binary = {
        use std::os::unix::fs::PermissionsExt;
        let binary = temp.path().join("fixture");
        std::fs::write(
            &binary,
            format!("#!/bin/sh\nexec python3 \"{}\"\n", py.display()),
        )
        .ok()?;
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).ok()?;
        binary
    };
    Some((temp, binary))
}

fn frames(path: &std::path::Path) -> Vec<serde_json::Value> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn run_worker(
    summary: Session,
    prompt: &str,
    settings: Settings,
    store: Database,
    binary: PathBuf,
) -> String {
    let prompt = prompt.to_owned();
    let (updates, receive) = async_channel::bounded(64);
    let worker = std::thread::spawn(move || {
        run_turn_using(
            TurnInput {
                summary,
                prompt,
                settings,
            },
            std::sync::mpsc::channel().1,
            store,
            Arc::new(AtomicBool::new(false)),
            updates,
            |_| Some(binary.clone()),
        );
    });
    let status = loop {
        let update = receive.recv_blocking().expect("runtime closed early");
        if update.finished {
            break update.status;
        }
    };
    worker.join().unwrap();
    status
}

#[test]
fn bot_chat_turns_send_their_images_as_native_blocks() {
    let Some((fixture, binary)) = python_fixture("attachment-bot", CODEX_MOCK) else {
        eprintln!("sin Python: se omite");
        return;
    };
    let image = fixture.path().join("screenshot.png");
    let png = {
        let mut bytes = Vec::new();
        image::RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255]))
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        bytes
    };
    std::fs::write(&image, png).unwrap();
    let log = fixture.path().join("frames.log");
    let store = Store::open_desktop(&fixture.path().join("sessions.db")).unwrap();
    let summary = store
        .create("codex", fixture.path().to_str().unwrap())
        .unwrap();
    let store = Arc::new(Mutex::new(store));
    let status = run_worker(
        summary,
        "What is in this screenshot?",
        Settings {
            attachments: vec![image.clone()],
            mono: Some(native_code_core::agent::MonoContext {
                mono: native_code_core::mono::Mono {
                    id: "bot-1".into(),
                    ..Default::default()
                },
                root: fixture.path().into(),
                executable: "native-code".into(),
            }),
            environment: HashMap::from([("MOCK_LOG".into(), log.to_string_lossy().into_owned())]),
            ..Default::default()
        },
        store,
        binary,
    );
    assert_eq!(status, "Ready");
    let recorded = frames(&log);
    let turn = recorded
        .iter()
        .find(|frame| frame["method"] == "turn/start")
        .expect("turn/start frame");
    let input = turn["params"]["input"].as_array().unwrap();
    assert!(
        input[0]["text"]
            .as_str()
            .unwrap()
            .contains("Attached file:")
    );
    assert_eq!(input[1]["type"], "localImage");
    assert_eq!(input[1]["path"], serde_json::json!(image));
}

#[test]
fn failed_provider_switch_carries_the_image_to_the_next_accepted_turn() {
    let Some((fixture, binary)) = python_fixture("attachment-handoff", CODEX_MOCK) else {
        eprintln!("sin Python: se omite");
        return;
    };
    let image = fixture.path().join("screenshot.png");
    let png = {
        let mut bytes = Vec::new();
        image::RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255]))
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        bytes
    };
    std::fs::write(&image, png).unwrap();
    let failing_log = fixture.path().join("failing.log");
    let success_log = fixture.path().join("success.log");
    let store = Store::open_desktop(&fixture.path().join("sessions.db")).unwrap();
    let summary = store
        .create("codex", fixture.path().to_str().unwrap())
        .unwrap();
    let session = summary.id;
    let store = Arc::new(Mutex::new(store));
    let failed = run_worker(
        summary.clone(),
        "Look at this image",
        Settings {
            attachments: vec![image.clone()],
            pending_provider_switch: Some(native_code_core::agent::ProviderSwitch {
                from: "claude".into(),
                skip_outgoing_recap: true,
                ..Default::default()
            }),
            environment: HashMap::from([
                (
                    "MOCK_LOG".into(),
                    failing_log.to_string_lossy().into_owned(),
                ),
                ("MOCK_FAIL".into(), "1".into()),
            ]),
            ..Default::default()
        },
        store.clone(),
        binary.clone(),
    );
    assert_ne!(failed, "Ready");
    let handed = locked(&store)
        .unwrap()
        .agent_settings(session)
        .unwrap()
        .unwrap()
        .handoff
        .expect("failed switch keeps the handoff");
    assert_eq!(handed.attachments, vec![image.clone()]);
    assert!(handed.brief.contains("Attached file:"));
    assert!(handed.brief.contains("Look at this image"));

    let continued = locked(&store)
        .unwrap()
        .agent_settings(session)
        .unwrap()
        .unwrap_or_default();
    let status = run_worker(
        summary,
        "Please continue",
        Settings {
            handoff: continued.handoff,
            environment: HashMap::from([(
                "MOCK_LOG".into(),
                success_log.to_string_lossy().into_owned(),
            )]),
            ..continued
        },
        store.clone(),
        binary,
    );
    assert_eq!(status, "Ready");
    let recorded = frames(&success_log);
    let turn = recorded
        .iter()
        .find(|frame| frame["method"] == "turn/start")
        .expect("second turn/start frame");
    let input = turn["params"]["input"].as_array().unwrap();
    let text = input[0]["text"].as_str().unwrap();
    assert!(text.contains("Attached file:"));
    assert!(text.contains("Look at this image"));
    assert_eq!(input[1]["type"], "localImage");
    assert_eq!(input[1]["path"], serde_json::json!(image));
    let saved = locked(&store)
        .unwrap()
        .agent_settings(session)
        .unwrap()
        .unwrap_or_default();
    assert!(saved.handoff.is_none(), "an accepted handoff is cleared");
}
