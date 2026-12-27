//! Regression tests for the retired Thread notes feature: legacy notes saved
//! in SQLite stay untouched but never enter a turn's prompt again.
use super::*;
use std::path::PathBuf;

struct Fixture(PathBuf);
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

/// A Codex-shaped mock that records the prompt from `turn/start` and answers.
fn mock_provider(dir: &std::path::Path) -> Option<PathBuf> {
    let py = dir.join("provider.py");
    std::fs::write(
        &py,
        r#"import json, os, sys
here = os.path.dirname(os.path.abspath(__file__))
def send(value):
    print(json.dumps(value), flush=True)
for line in sys.stdin:
    frame = json.loads(line)
    method = frame.get('method')
    if method == 'initialize':
        send({'id': frame['id'], 'result': {}})
    elif method in ('thread/start', 'thread/resume'):
        send({'id': frame['id'], 'result': {'thread': {'id': 'thread'}}})
    elif method == 'turn/start':
        with open(os.path.join(here, 'prompt.json'), 'w', encoding='utf-8') as handle:
            json.dump(frame['params'].get('input', []), handle)
        send({'id': frame['id'], 'result': {'turn': {'id': 'turn'}}})
        send({'method': 'item/agentMessage/delta', 'params': {'itemId': 'a', 'delta': 'Done.'}})
        send({'method': 'turn/completed', 'params': {'turn': {'status': 'completed'}}})
        break
"#,
    )
    .ok()?;
    #[cfg(windows)]
    let binary = {
        let python = find_python()?;
        let cmd = dir.join("provider.cmd");
        std::fs::write(
            &cmd,
            format!(
                "@echo off\r\n\"{}\" \"%~dp0provider.py\" %*\r\n",
                python.display()
            ),
        )
        .ok()?;
        cmd
    };
    #[cfg(unix)]
    let binary = {
        use std::os::unix::fs::PermissionsExt;
        let binary = dir.join("provider");
        std::fs::write(
            &binary,
            format!("#!/bin/sh\nexec python3 \"{}\"\n", py.display()),
        )
        .ok()?;
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).ok()?;
        binary
    };
    Some(binary)
}

#[test]
fn legacy_thread_notes_never_reach_the_turn_prompt_and_stay_in_storage() {
    let dir = std::env::temp_dir().join(format!(
        "native-code-removed-notes-{}-{}",
        std::process::id(),
        native_code_core::time::now_ms()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let _fixture = Fixture(dir.clone());
    let Some(binary) = mock_provider(&dir) else {
        // No Python interpreter available: skip on hosts without one.
        return;
    };
    let store = Store::open_desktop(&dir.join("sessions.db")).unwrap();
    let summary = store.create("codex", dir.to_str().unwrap()).unwrap();
    let session = summary.id;
    let legacy =
        r#"[{"id":"legacy-1","text":"LEGACY_NOTE_CANARY_9173","createdAt":1,"updatedAt":1}]"#;
    store
        .save_setting(&format!("thread-notes:{session}"), legacy)
        .unwrap();
    let store = Arc::new(Mutex::new(store));
    let (updates, receive) = async_channel::bounded(64);
    let (_controls, control_rx) = std::sync::mpsc::channel();
    run_turn_using(
        TurnInput {
            summary,
            prompt: "Hello there".into(),
            settings: Settings {
                text_only: true,
                operator_enabled: true,
                ..Default::default()
            },
        },
        control_rx,
        store.clone(),
        Arc::new(AtomicBool::new(false)),
        updates,
        |_| Some(binary.clone()),
    );
    while receive.try_recv().is_ok_and(|update| !update.finished) {}
    let captured = std::fs::read_to_string(dir.join("prompt.json"))
        .expect("the provider should receive a turn/start prompt");
    assert!(!captured.contains("thread_notes"), "{captured}");
    assert!(!captured.contains("LEGACY_NOTE_CANARY_9173"), "{captured}");
    assert!(!captured.contains("sessions.notes"), "{captured}");
    assert!(captured.contains("Hello there"), "{captured}");
    assert_eq!(
        store
            .lock()
            .unwrap()
            .setting(&format!("thread-notes:{session}"))
            .unwrap()
            .as_deref(),
        Some(legacy),
        "legacy notes must remain in SQLite untouched"
    );
}
