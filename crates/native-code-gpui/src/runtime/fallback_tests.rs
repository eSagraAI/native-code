use super::*;
use std::path::PathBuf;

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

const QUOTA_THEN_FALLBACK: &str = r#"
import json, os, sys
def send(v):
    print(json.dumps(v), flush=True)
for line in sys.stdin:
    if not line.strip():
        continue
    v = json.loads(line)
    method = v.get("method")
    mid = v.get("id")
    if method == "initialize":
        send({"id": mid, "result": {}})
    elif method in ("thread/start", "thread/resume"):
        send({"id": mid, "result": {"thread": {"id": "thread-fallback"}}})
    elif method == "turn/start":
        with open("turns.log", "a") as log:
            log.write("turn\n")
        if not os.path.exists("quota-exhausted"):
            open("quota-exhausted", "w").write("1")
            send({"id": mid, "result": {"turn": {"id": "turn-primary"}}})
            send({"method": "turn/completed", "params": {"turn": {
                "id": "turn-primary", "status": "failed",
                "error": {"message": "insufficient_balance", "codexErrorInfo": "usageLimitExceeded"}
            }}})
        else:
            send({"id": mid, "result": {"turn": {"id": "turn-fallback"}}})
            send({"method": "thread/tokenUsage/updated", "params": {"tokenUsage": {
                "total": {"totalTokens": 5},
                "last": {"inputTokens": 3, "outputTokens": 2},
                "modelContextWindow": 1000
            }}})
            send({"method": "item/agentMessage/delta", "params": {"itemId": "answer", "delta": "fallback answer"}})
            send({"method": "turn/completed", "params": {"turn": {"id": "turn-fallback", "status": "completed"}}})
"#;

const ALWAYS_QUOTA: &str = r#"
import json, os, sys
def send(v):
    print(json.dumps(v), flush=True)
for line in sys.stdin:
    if not line.strip():
        continue
    v = json.loads(line)
    method = v.get("method")
    mid = v.get("id")
    if method == "initialize":
        send({"id": mid, "result": {}})
    elif method in ("thread/start", "thread/resume"):
        send({"id": mid, "result": {"thread": {"id": "thread-limit"}}})
    elif method == "turn/start":
        with open("turns.log", "a") as log:
            log.write("turn\n")
        send({"id": mid, "result": {"turn": {"id": "turn-limited"}}})
        send({"method": "turn/completed", "params": {"turn": {
            "id": "turn-limited", "status": "failed",
            "error": {"message": "insufficient_balance", "codexErrorInfo": "usageLimitExceeded"}
        }}})
"#;

fn run_worker(
    summary: Session,
    prompt: &str,
    settings: Settings,
    store: Database,
    binary: PathBuf,
) -> (String, Vec<Row>) {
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
    let mut rows = Vec::new();
    let status = loop {
        let update = receive.recv_blocking().expect("runtime closed early");
        rows.extend(update.rows);
        if update.finished {
            break update.status;
        }
    };
    worker.join().unwrap();
    (status, rows)
}

fn fallback_settings() -> Settings {
    Settings {
        model: Some("primary-model".into()),
        effort: Some("high".into()),
        fallback: Some(native_code_core::agent::FallbackTarget {
            harness: "codex".into(),
            model: "fallback-model".into(),
            model_settings: Default::default(),
            effort: Some("low".into()),
        }),
        turn_model: Some(native_code_core::agent::TurnInfo {
            provider: "codex".into(),
            model: "Primary".into(),
            model_id: Some("primary-model".into()),
            started_at: Some(native_code_core::time::now_ms()),
            ..Default::default()
        }),
        ..Default::default()
    }
}

#[test]
fn quota_fallback_retries_once_notes_the_transcript_and_attributes_the_reply() {
    let Some((fixture, binary)) = python_fixture("fallback-success", QUOTA_THEN_FALLBACK) else {
        eprintln!("sin Python: se omite");
        return;
    };
    let store = Store::open_desktop(&fixture.path().join("sessions.db")).unwrap();
    let summary = store
        .create("codex", fixture.path().to_str().unwrap())
        .unwrap();
    let id = summary.id;
    let store = Arc::new(Mutex::new(store));
    let (status, rows) = run_worker(summary, "Hello", fallback_settings(), store.clone(), binary);
    assert_eq!(status, "Ready");
    let turns = std::fs::read_to_string(fixture.path().join("turns.log")).unwrap();
    assert_eq!(
        turns.lines().count(),
        2,
        "one primary attempt and one fallback"
    );
    let notice = rows
        .iter()
        .find(|row| row.role == "interjection")
        .map(|row| {
            serde_json::from_str::<native_code_core::transcript::Interjection>(&row.text).unwrap()
        })
        .expect("quota fallback notice");
    assert!(notice.text.contains("Usage limit reached on"));
    assert!(notice.text.contains("fallback-model"));
    assert!(notice.text.contains("fallback for this turn"));
    assert!(
        rows.iter()
            .any(|row| row.role == "assistant" && row.text.contains("fallback answer"))
    );
    assert!(
        !rows.iter().any(|row| row.role == "error"),
        "a successful fallback is not an error turn"
    );

    let db = locked(&store).unwrap();
    let saved = db.agent_settings(id).unwrap().unwrap();
    assert_eq!(saved.model.as_deref(), Some("primary-model"));
    assert_eq!(saved.effort.as_deref(), Some("high"));
    assert_eq!(
        saved.fallback.as_ref().unwrap().model,
        "fallback-model",
        "the configured fallback survives the turn"
    );
    let receipt = saved.turns.values().next().expect("turn receipt");
    assert_eq!(receipt.provider, "codex");
    assert_eq!(
        receipt.model_id.as_deref(),
        Some("codex:fallback-model"),
        "the shared schema stores the fallback model that actually replied"
    );
    let now = native_code_core::time::now_ms();
    let day = native_code_core::usage_ledger::local_day(now as i64);
    let usage = db
        .usage_summary_between(
            native_code_core::usage_ledger::UsageRange::Today,
            &day,
            &day,
        )
        .unwrap();
    assert_eq!(usage.totals.turns, 1);
    assert_eq!(usage.by_model[0].key, "fallback-model");
    assert_eq!(usage.totals.tokens.input, 3);
    assert_eq!(usage.totals.tokens.output, 2);
}

#[test]
fn fallback_also_failing_returns_the_normal_error_without_looping() {
    let Some((fixture, binary)) = python_fixture("fallback-loop", ALWAYS_QUOTA) else {
        eprintln!("sin Python: se omite");
        return;
    };
    let store = Store::open_desktop(&fixture.path().join("sessions.db")).unwrap();
    let summary = store
        .create("codex", fixture.path().to_str().unwrap())
        .unwrap();
    let id = summary.id;
    let store = Arc::new(Mutex::new(store));
    let (status, _rows) = run_worker(summary, "Hello", fallback_settings(), store.clone(), binary);
    assert!(status.contains("Usage limit reached"), "status: {status}");
    let turns = std::fs::read_to_string(fixture.path().join("turns.log")).unwrap();
    assert_eq!(
        turns.lines().count(),
        2,
        "the fallback is never retried again"
    );
    let db = locked(&store).unwrap();
    let stored = db.load(id).unwrap();
    assert_eq!(
        stored
            .rows
            .iter()
            .filter(|row| row.role == "interjection")
            .count(),
        1,
        "one quota notice only"
    );
    assert!(
        stored
            .rows
            .iter()
            .any(|row| row.role == "error" && row.text.contains("Usage limit reached"))
    );
    let saved = db.agent_settings(id).unwrap().unwrap();
    assert_eq!(saved.model.as_deref(), Some("primary-model"));
}
