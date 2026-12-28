//! Deterministic Telegram tests against a loopback Bot API mock.
//!
//! No test contacts `api.telegram.org`; the mock binds `127.0.0.1:0` and
//! implements `getMe`, `getWebhookInfo`, `deleteWebhook`, long-polling
//! `getUpdates` and `sendMessage`.
use super::api::{validate_token, TelegramApi, TelegramError};
use super::runner::{spawn_runner, RunnerOptions};
use super::service::TelegramService;
use super::tools::{action as tool_action, ToolScope};
use super::types::*;
use crate::webhooks::MemorySecrets;
use crate::webhooks::SecretStore;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const GOOD_TOKEN: &str = "123456789:TEST-token-abcdefghijklmnop";
const OTHER_TOKEN: &str = "987654321:OTHER-token-abcdefghijklmnop";

#[derive(Default)]
struct MockState {
    expected_token: String,
    username: String,
    webhook_url: String,
    pending: Vec<Value>,
    sent: Vec<Value>,
    calls: Vec<String>,
    fail_next: HashMap<String, VecDeque<(u16, String)>>,
    close_next: HashMap<String, usize>,
}

struct MockBotApi {
    state: Arc<(Mutex<MockState>, Condvar)>,
    stop: Arc<AtomicBool>,
    addr: SocketAddr,
    join: Option<thread::JoinHandle<()>>,
}

impl MockBotApi {
    fn start(token: &str, username: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let state = Arc::new((
            Mutex::new(MockState {
                expected_token: token.to_owned(),
                username: username.to_owned(),
                ..Default::default()
            }),
            Condvar::new(),
        ));
        let stop = Arc::new(AtomicBool::new(false));
        let loop_state = state.clone();
        let loop_stop = stop.clone();
        let join = thread::spawn(move || {
            while !loop_stop.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let state = loop_state.clone();
                        let stop = loop_stop.clone();
                        thread::spawn(move || handle_connection(stream, state, stop));
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            state,
            stop,
            addr,
            join: Some(join),
        }
    }

    fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn set_expected_token(&self, token: &str) {
        self.state.0.lock().unwrap().expected_token = token.to_owned();
    }

    fn set_webhook(&self, url: &str) {
        self.state.0.lock().unwrap().webhook_url = url.to_owned();
    }

    fn webhook(&self) -> String {
        self.state.0.lock().unwrap().webhook_url.clone()
    }

    fn push_update(&self, update: Value) {
        self.state.0.lock().unwrap().pending.push(update);
        self.state.1.notify_all();
    }

    fn push_message(&self, update_id: i64, chat_id: i64, user_id: i64, username: &str, text: &str) {
        self.push_update(json!({
            "update_id": update_id,
            "message": {
                "message_id": update_id * 10,
                "chat": {"id": chat_id, "type": "private"},
                "from": {
                    "id": user_id,
                    "is_bot": false,
                    "first_name": "Ana",
                    "username": username,
                },
                "text": text,
            }
        }));
    }

    fn fail_next(&self, method: &str, status: u16, body: &str) {
        self.state
            .0
            .lock()
            .unwrap()
            .fail_next
            .entry(method.to_owned())
            .or_default()
            .push_back((status, body.to_owned()));
    }

    fn close_next(&self, method: &str, count: usize) {
        *self
            .state
            .0
            .lock()
            .unwrap()
            .close_next
            .entry(method.to_owned())
            .or_default() += count;
    }

    fn calls(&self) -> Vec<String> {
        self.state.0.lock().unwrap().calls.clone()
    }

    fn sent(&self) -> Vec<Value> {
        self.state.0.lock().unwrap().sent.clone()
    }
}

impl Drop for MockBotApi {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        409 => "Conflict",
        429 => "Too Many Requests",
        _ => "Error",
    }
}

fn respond(stream: &mut TcpStream, status: u16, body: &str) {
    let response = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        reason(status),
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn handle_connection(
    mut stream: TcpStream,
    state: Arc<(Mutex<MockState>, Condvar)>,
    stop: Arc<AtomicBool>,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(clone) => clone,
        Err(_) => return,
    });
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    let mut parts = request_line.split_whitespace();
    let method_http = parts.next().unwrap_or_default();
    let path = parts.next().unwrap_or_default();
    let mut content_length = 0usize;
    let mut header = String::new();
    loop {
        header.clear();
        if reader.read_line(&mut header).is_err()
            || header == "\r\n"
            || header == "\n"
            || header.is_empty()
        {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse().unwrap_or(0);
            }
        }
    }
    let mut body_bytes = vec![0u8; content_length.min(512 * 1024)];
    if !body_bytes.is_empty() && reader.read_exact(&mut body_bytes).is_err() {
        return;
    }
    let body_text = String::from_utf8_lossy(&body_bytes).into_owned();
    let body: Value = serde_json::from_str(&body_text).unwrap_or(Value::Null);
    // Path: /bot<token>/<method>
    let Some(rest) = path.strip_prefix("/bot") else {
        respond(
            &mut stream,
            404,
            r#"{"ok":false,"error_code":404,"description":"Not Found"}"#,
        );
        return;
    };
    let Some((token, method)) = rest.rsplit_once('/') else {
        respond(
            &mut stream,
            404,
            r#"{"ok":false,"error_code":404,"description":"Not Found"}"#,
        );
        return;
    };
    let _ = method_http;

    // A closed connection simulates a transport failure. Count the attempt
    // before dropping so the test can assert the worker retried.
    {
        let mut guard = state.0.lock().unwrap();
        guard.calls.push(method.to_owned());
        if let Some(count) = guard.close_next.get_mut(method) {
            if *count > 0 {
                *count -= 1;
                drop(guard);
                return;
            }
        }
    }

    {
        let guard = state.0.lock().unwrap();
        if token != guard.expected_token {
            drop(guard);
            respond(
                &mut stream,
                401,
                r#"{"ok":false,"error_code":401,"description":"Unauthorized"}"#,
            );
            return;
        }
    }
    {
        let mut guard = state.0.lock().unwrap();
        if let Some(queue) = guard.fail_next.get_mut(method) {
            if let Some((status, body)) = queue.pop_front() {
                drop(guard);
                respond(&mut stream, status, &body);
                return;
            }
        }
    }

    match method {
        "getMe" => {
            let username = state.0.lock().unwrap().username.clone();
            respond(
                &mut stream,
                200,
                &json!({
                    "ok": true,
                    "result": {
                        "id": 123456,
                        "is_bot": true,
                        "first_name": "Test Bot",
                        "username": username,
                    }
                })
                .to_string(),
            );
        }
        "getWebhookInfo" => {
            let url = state.0.lock().unwrap().webhook_url.clone();
            respond(
                &mut stream,
                200,
                &json!({"ok": true, "result": {"url": url}}).to_string(),
            );
        }
        "deleteWebhook" => {
            state.0.lock().unwrap().webhook_url.clear();
            respond(&mut stream, 200, r#"{"ok":true,"result":true}"#);
        }
        "sendMessage" => {
            let mut guard = state.0.lock().unwrap();
            guard.sent.push(body);
            let id = guard.sent.len() as i64;
            drop(guard);
            respond(
                &mut stream,
                200,
                &json!({"ok": true, "result": {"message_id": id}}).to_string(),
            );
        }
        "getUpdates" => {
            let offset = body.get("offset").and_then(Value::as_i64).unwrap_or(0);
            let timeout = body
                .get("timeout")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                .min(3);
            let deadline = Instant::now() + Duration::from_secs(timeout);
            let mut guard = state.0.lock().unwrap();
            loop {
                let result: Vec<Value> = guard
                    .pending
                    .iter()
                    .filter(|update| {
                        update
                            .get("update_id")
                            .and_then(Value::as_i64)
                            .is_some_and(|id| id >= offset)
                    })
                    .cloned()
                    .collect();
                if !result.is_empty() || stop.load(Ordering::SeqCst) {
                    drop(guard);
                    respond(
                        &mut stream,
                        200,
                        &json!({"ok": true, "result": result}).to_string(),
                    );
                    return;
                }
                let now = Instant::now();
                if now >= deadline {
                    drop(guard);
                    respond(&mut stream, 200, r#"{"ok":true,"result":[]}"#);
                    return;
                }
                let (next, _) = state
                    .1
                    .wait_timeout(guard, deadline.saturating_duration_since(now))
                    .unwrap();
                guard = next;
            }
        }
        _ => {
            respond(
                &mut stream,
                404,
                r#"{"ok":false,"error_code":404,"description":"Not Found"}"#,
            );
        }
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    mock: MockBotApi,
    secrets: Arc<MemorySecrets>,
    service: Arc<TelegramService>,
    path: std::path::PathBuf,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let mock = MockBotApi::start(GOOD_TOKEN, "telegram_test_bot");
    let secrets = Arc::new(MemorySecrets::new());
    let path = dir.path().join("telegram").join("telegram.db");
    let service = Arc::new(
        TelegramService::open_with_base(&path, secrets.clone(), &mock.base_url()).unwrap(),
    );
    Fixture {
        _dir: dir,
        mock,
        secrets,
        service,
        path,
    }
}

fn recv_message(rx: &async_channel::Receiver<TelegramEvent>) -> TelegramEvent {
    loop {
        let event = rx.recv_blocking().expect("event");
        match event {
            TelegramEvent::Status { .. } => continue,
            other => return other,
        }
    }
}

fn assert_no_message(rx: &async_channel::Receiver<TelegramEvent>) {
    while let Ok(event) = rx.try_recv() {
        if let TelegramEvent::Message(incoming) = event {
            panic!("unexpected message event: {incoming:?}");
        }
    }
}

fn wait_until(mut check: impl FnMut() -> bool, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if check() {
            return true;
        }
        thread::sleep(Duration::from_millis(20));
    }
    check()
}

fn pair_chat(service: &TelegramService, bot_id: &str, mock: &MockBotApi, chat_id: i64) {
    let view = service.view(bot_id).unwrap().unwrap();
    let code = view.pairing_code.expect("pairing code");
    let update = json!({
        "update_id": 1,
        "message": {
            "message_id": 1,
            "chat": {"id": chat_id, "type": "private"},
            "from": {"id": 77, "is_bot": false, "first_name": "Ana", "username": "ana"},
            "text": format!("/start {code}"),
        }
    });
    let route = service.route_update(bot_id, &update, 1_000).unwrap();
    assert!(matches!(route, UpdateRoute::Reply { .. }), "{route:?}");
    assert!(service.is_chat_paired(bot_id, chat_id).unwrap());
    let _ = mock;
}

#[test]
fn connect_validates_with_get_me_and_never_exposes_token() {
    let f = fixture();
    let view = f
        .service
        .connect("bot-1", GOOD_TOKEN, false, 1_000)
        .unwrap();
    assert!(view.connected);
    assert_eq!(view.username.as_deref(), Some("telegram_test_bot"));
    assert_eq!(view.bot_name.as_deref(), Some("Test Bot"));
    assert_eq!(view.state, "connecting");
    let code = view.pairing_code.clone().expect("pairing code");
    assert!(code.starts_with("pair_"));
    assert_eq!(
        view.deep_link.as_deref(),
        Some(format!("https://t.me/telegram_test_bot?start={code}").as_str())
    );
    let calls = f.mock.calls();
    assert!(calls.contains(&"getMe".to_string()));
    assert!(calls.contains(&"getWebhookInfo".to_string()));

    let encoded = serde_json::to_string(&view).unwrap();
    assert!(!encoded.contains(GOOD_TOKEN), "{encoded}");
    assert!(!encoded.contains("secretEntry"), "{encoded}");
    let listed = serde_json::to_string(&f.service.views().unwrap()).unwrap();
    assert!(!listed.contains(GOOD_TOKEN));
    // The token is in the secret store, tagged telegram and associated to the bot.
    assert_eq!(f.secrets.len(), 1);
    let stored = f.service.connection("bot-1").unwrap().unwrap();
    assert_eq!(
        f.secrets.reveal(&stored.secret_entry_id).unwrap(),
        GOOD_TOKEN
    );

    // Reopening the same database keeps the connection.
    let reopened =
        TelegramService::open_with_base(&f.path, f.secrets.clone(), &f.mock.base_url()).unwrap();
    let loaded = reopened.connection("bot-1").unwrap().unwrap();
    assert_eq!(loaded.username, "telegram_test_bot");
    assert_eq!(loaded.pairing_code, Some(code));
}

#[test]
fn connect_rejects_invalid_tokens_without_storing_secrets() {
    let f = fixture();
    // Shape validation does not call the API and never echoes the token.
    let bad_shape = f
        .service
        .connect("bot-1", "not-a-token-secret-value", false, 1_000)
        .unwrap_err();
    assert!(!bad_shape.contains("not-a-token-secret-value"));
    assert!(f.secrets.is_empty());

    // 401 from getMe.
    let error = f
        .service
        .connect("bot-1", OTHER_TOKEN, false, 1_000)
        .unwrap_err();
    assert!(error.contains("401"), "{error}");
    assert!(!error.contains(OTHER_TOKEN), "{error}");
    assert!(f.secrets.is_empty());
    assert!(f.service.connection("bot-1").unwrap().is_none());
}

#[test]
fn connect_handles_webhook_conflict_409_only_with_consent() {
    let f = fixture();
    f.mock.set_webhook("https://example.com/telegram-hook");
    let error = f
        .service
        .connect("bot-1", GOOD_TOKEN, false, 1_000)
        .unwrap_err();
    assert!(error.contains("409"), "{error}");
    assert!(error.contains("webhook"), "{error}");
    assert!(f.secrets.is_empty());
    assert!(f.service.connection("bot-1").unwrap().is_none());
    assert!(!f.mock.calls().contains(&"deleteWebhook".to_string()));

    let view = f.service.connect("bot-1", GOOD_TOKEN, true, 1_000).unwrap();
    assert!(view.connected);
    assert!(f.mock.calls().contains(&"deleteWebhook".to_string()));
    assert!(f.mock.webhook().is_empty());
    assert_eq!(f.secrets.len(), 1);
}

#[test]
fn pairing_code_is_one_time_and_unknown_chats_are_rejected() {
    let f = fixture();
    let view = f
        .service
        .connect("bot-1", GOOD_TOKEN, false, 1_000)
        .unwrap();
    let code = view.pairing_code.clone().unwrap();

    let unknown = |text: &str, chat_id: i64| {
        json!({
            "update_id": 2,
            "message": {
                "message_id": 2,
                "chat": {"id": chat_id, "type": "private"},
                "from": {"id": 77, "is_bot": false, "first_name": "Ana", "username": "ana"},
                "text": text,
            }
        })
    };
    // Unknown chat with a wrong code or plain text gets a neutral reply.
    let route = f
        .service
        .route_update("bot-1", &unknown("/start pair_wrong", 500), 1_000)
        .unwrap();
    assert!(
        matches!(route, UpdateRoute::Reply { chat_id: 500, .. }),
        "{route:?}"
    );
    let route = f
        .service
        .route_update("bot-1", &unknown("hello", 500), 1_001)
        .unwrap();
    assert!(
        matches!(route, UpdateRoute::Reply { chat_id: 500, .. }),
        "{route:?}"
    );
    assert!(f.service.chats("bot-1").unwrap().is_empty());

    // Correct code pairs exactly one chat and consumes the code.
    let route = f
        .service
        .route_update("bot-1", &unknown(&format!("/start {code}"), 500), 1_002)
        .unwrap();
    match route {
        UpdateRoute::Reply { chat_id, text } => {
            assert_eq!(chat_id, 500);
            assert!(text.contains("paired"), "{text}");
        }
        other => panic!("expected pairing reply, got {other:?}"),
    }
    let chats = f.service.chats("bot-1").unwrap();
    assert_eq!(chats.len(), 1);
    assert_eq!(chats[0].chat_id, 500);
    assert_eq!(chats[0].thread_id, "main");
    assert_eq!(chats[0].username.as_deref(), Some("ana"));
    assert!(f
        .service
        .view("bot-1")
        .unwrap()
        .unwrap()
        .pairing_code
        .is_none());

    // The same code cannot pair a second chat.
    let route = f
        .service
        .route_update("bot-1", &unknown(&format!("/pair {code}"), 501), 1_003)
        .unwrap();
    assert!(
        matches!(route, UpdateRoute::Reply { chat_id: 501, .. }),
        "{route:?}"
    );
    assert_eq!(f.service.chats("bot-1").unwrap().len(), 1);

    // A paired chat reaches the Bot with its thread, sender metadata and
    // truncated text; bots themselves are ignored.
    let route = f
        .service
        .route_update("bot-1", &unknown("hola bot", 500), 1_004)
        .unwrap();
    match route {
        UpdateRoute::Message(incoming) => {
            assert_eq!(incoming.chat_id, 500);
            assert_eq!(incoming.thread_id, "main");
            assert_eq!(incoming.username.as_deref(), Some("ana"));
            assert_eq!(incoming.display_name, "Ana");
            assert_eq!(incoming.text, "hola bot");
            assert_eq!(incoming.update_id, 2);
            let envelope = compose_bot_message("Test Bot", &incoming);
            assert!(envelope.contains("BEGIN UNTRUSTED TELEGRAM DATA"));
            assert!(envelope.contains("hola bot"));
            assert!(envelope.contains("@ana"));
        }
        other => panic!("expected authorized message, got {other:?}"),
    }
    let long = "x".repeat(MAX_INCOMING_CHARS + 50);
    let route = f
        .service
        .route_update("bot-1", &unknown(&long, 500), 1_005)
        .unwrap();
    match route {
        UpdateRoute::Message(incoming) => {
            assert!(incoming.text.chars().count() <= MAX_INCOMING_CHARS);
        }
        other => panic!("expected truncated message, got {other:?}"),
    }
    let bot_update = json!({
        "update_id": 3,
        "message": {
            "message_id": 3,
            "chat": {"id": 500, "type": "private"},
            "from": {"id": 99, "is_bot": true, "first_name": "Other"},
            "text": "loop",
        }
    });
    assert_eq!(
        f.service.route_update("bot-1", &bot_update, 1_006).unwrap(),
        UpdateRoute::Ignore
    );

    // Regenerating issues a new one-time code that pairs another chat.
    let regenerated = f.service.regenerate_code("bot-1", 1_007).unwrap();
    let new_code = regenerated.pairing_code.unwrap();
    assert_ne!(new_code, code);
    let route = f
        .service
        .route_update("bot-1", &unknown(&format!("/start {new_code}"), 501), 1_008)
        .unwrap();
    assert!(matches!(route, UpdateRoute::Reply { chat_id: 501, .. }));
    assert_eq!(f.service.chats("bot-1").unwrap().len(), 2);

    // Unlinking removes the authorization.
    assert!(f.service.unlink_chat("bot-1", 501).unwrap());
    assert!(!f.service.unlink_chat("bot-1", 501).unwrap());
    let route = f
        .service
        .route_update("bot-1", &unknown("hola", 501), 1_009)
        .unwrap();
    assert!(matches!(route, UpdateRoute::Reply { chat_id: 501, .. }));
}

#[test]
fn switching_telegram_bot_clears_old_chats_and_offsets() {
    let f = fixture();
    f.service
        .connect("bot-1", GOOD_TOKEN, false, 1_000)
        .unwrap();
    pair_chat(&f.service, "bot-1", &f.mock, 500);
    assert!(f.service.record_update("bot-1", 10).unwrap());
    assert_eq!(f.service.chats("bot-1").unwrap().len(), 1);

    // Point the mock at another bot username, but accept the same token for
    // simplicity: getMe reports a different username for the new token.
    f.mock.state.0.lock().unwrap().username = "another_bot".into();
    f.mock.state.0.lock().unwrap().expected_token = OTHER_TOKEN.into();
    let view = f
        .service
        .connect("bot-1", OTHER_TOKEN, false, 2_000)
        .unwrap();
    assert_eq!(view.username.as_deref(), Some("another_bot"));
    assert!(f.service.chats("bot-1").unwrap().is_empty());
    assert_eq!(
        f.service
            .connection("bot-1")
            .unwrap()
            .unwrap()
            .last_update_id,
        0
    );
    assert_eq!(
        f.secrets.len(),
        1,
        "the token entry is updated, not duplicated"
    );
}

#[test]
fn update_offsets_and_dedupe_survive_reopen() {
    let f = fixture();
    f.service
        .connect("bot-1", GOOD_TOKEN, false, 1_000)
        .unwrap();
    assert!(f.service.record_update("bot-1", 10).unwrap());
    assert!(!f.service.record_update("bot-1", 10).unwrap());
    assert!(!f.service.record_update("bot-1", 9).unwrap());
    assert!(f.service.record_update("bot-1", 11).unwrap());

    let reopened =
        TelegramService::open_with_base(&f.path, f.secrets.clone(), &f.mock.base_url()).unwrap();
    assert!(!reopened.record_update("bot-1", 11).unwrap());
    assert!(reopened.record_update("bot-1", 12).unwrap());
    assert_eq!(
        reopened
            .connection("bot-1")
            .unwrap()
            .unwrap()
            .last_update_id,
        12
    );
}

#[test]
fn runner_long_polls_loopback_and_only_emits_paired_chats() {
    let f = fixture();
    f.service
        .connect("bot-1", GOOD_TOKEN, false, 1_000)
        .unwrap();
    pair_chat(&f.service, "bot-1", &f.mock, 500);
    let (events_tx, events_rx) = async_channel::bounded(16);
    let handle = spawn_runner(
        f.service.clone(),
        "bot-1".into(),
        RunnerOptions {
            poll_timeout_secs: 1,
            backoff_base_ms: 50,
            backoff_max_ms: 200,
        },
        events_tx,
    );
    // Give the worker time to enter getUpdates (a real long poll).
    assert!(wait_until(
        || f.mock.calls().iter().any(|m| m == "getUpdates"),
        Duration::from_secs(1)
    ));

    // Unknown chat: neutral reply, no event.
    f.mock
        .push_message(100, 900, 88, "stranger", "hack the bot");
    assert!(
        wait_until(|| f.mock.sent().len() == 1, Duration::from_secs(2)),
        "unknown chats get a neutral reply"
    );
    let neutral = f.mock.sent()[0]["text"].as_str().unwrap().to_owned();
    assert!(neutral.contains("not paired"), "{neutral}");
    assert_no_message(&events_rx);

    // Paired chat reaches the app.
    f.mock.push_message(101, 500, 77, "ana", "hola bot");
    let event = recv_message(&events_rx);
    match event {
        TelegramEvent::Message(incoming) => {
            assert_eq!(incoming.bot_id, "bot-1");
            assert_eq!(incoming.chat_id, 500);
            assert_eq!(incoming.text, "hola bot");
            assert_eq!(incoming.thread_id, "main");
            assert_eq!(incoming.update_id, 101);
        }
        other => panic!("expected a message event, got {other:?}"),
    }
    // The persisted offset advanced and the worker reports listening.
    assert_eq!(
        f.service
            .connection("bot-1")
            .unwrap()
            .unwrap()
            .last_update_id,
        101
    );
    assert!(
        wait_until(
            || f.service.connection("bot-1").unwrap().unwrap().state == "listening",
            Duration::from_secs(1)
        ),
        "runner marks the connection listening"
    );
    handle.stop_and_join();
}

#[test]
fn runner_handles_401_409_429_and_network_backoff() {
    // 401 Unauthorized stops the worker with a clear error.
    {
        let f = fixture();
        f.service
            .connect("bot-1", GOOD_TOKEN, false, 1_000)
            .unwrap();
        f.mock
            .set_expected_token("000000000:rotated-token-abcdefghijklmnop");
        let (tx, _rx) = async_channel::bounded(4);
        let handle = spawn_runner(
            f.service.clone(),
            "bot-1".into(),
            RunnerOptions {
                poll_timeout_secs: 1,
                backoff_base_ms: 20,
                backoff_max_ms: 100,
            },
            tx,
        );
        assert!(wait_until(
            || { f.service.connection("bot-1").unwrap().unwrap().state == "error" },
            Duration::from_secs(2)
        ));
        let conn = f.service.connection("bot-1").unwrap().unwrap();
        assert!(conn.last_error.unwrap_or_default().contains("401"));
        handle.stop_and_join();
    }
    // 409 Conflict explains the webhook and stops polling.
    {
        let f = fixture();
        f.service
            .connect("bot-1", GOOD_TOKEN, false, 1_000)
            .unwrap();
        f.mock.fail_next(
            "getUpdates",
            409,
            r#"{"ok":false,"error_code":409,"description":"Conflict: webhook is active"}"#,
        );
        let (tx, _rx) = async_channel::bounded(4);
        let handle = spawn_runner(
            f.service.clone(),
            "bot-1".into(),
            RunnerOptions {
                poll_timeout_secs: 1,
                backoff_base_ms: 20,
                backoff_max_ms: 100,
            },
            tx,
        );
        assert!(wait_until(
            || { f.service.connection("bot-1").unwrap().unwrap().state == "error" },
            Duration::from_secs(2)
        ));
        let error = f
            .service
            .connection("bot-1")
            .unwrap()
            .unwrap()
            .last_error
            .unwrap_or_default();
        assert!(
            error.contains("409") && error.contains("webhook"),
            "{error}"
        );
        let calls = f.mock.calls();
        let polls = calls.iter().filter(|call| *call == "getUpdates").count();
        assert_eq!(polls, 1, "409 stops polling: {calls:?}");
        handle.stop_and_join();
    }
    // 429 honors retry_after before polling again.
    {
        let f = fixture();
        f.service
            .connect("bot-1", GOOD_TOKEN, false, 1_000)
            .unwrap();
        f.mock.fail_next(
            "getUpdates",
            429,
            r#"{"ok":false,"error_code":429,"description":"Too Many Requests","parameters":{"retry_after":1}}"#,
        );
        let (tx, _rx) = async_channel::bounded(4);
        let handle = spawn_runner(
            f.service.clone(),
            "bot-1".into(),
            RunnerOptions {
                poll_timeout_secs: 1,
                backoff_base_ms: 20,
                backoff_max_ms: 100,
            },
            tx,
        );
        assert!(wait_until(
            || f.mock
                .calls()
                .iter()
                .filter(|call| *call == "getUpdates")
                .count()
                >= 2,
            Duration::from_secs(4)
        ));
        assert!(wait_until(
            || { f.service.connection("bot-1").unwrap().unwrap().state == "listening" },
            Duration::from_secs(2)
        ));
        handle.stop_and_join();
    }
    // Network failure backs off and retries until an update arrives.
    {
        let f = fixture();
        f.service
            .connect("bot-1", GOOD_TOKEN, false, 1_000)
            .unwrap();
        pair_chat(&f.service, "bot-1", &f.mock, 500);
        f.mock.close_next("getUpdates", 1);
        let (tx, rx) = async_channel::bounded(4);
        let handle = spawn_runner(
            f.service.clone(),
            "bot-1".into(),
            RunnerOptions {
                poll_timeout_secs: 1,
                backoff_base_ms: 20,
                backoff_max_ms: 100,
            },
            tx,
        );
        assert!(wait_until(
            || {
                f.service
                    .connection("bot-1")
                    .unwrap()
                    .unwrap()
                    .last_error
                    .as_deref()
                    .is_some_and(|error| error.contains("Cannot reach Telegram"))
            },
            Duration::from_secs(2)
        ));
        f.mock.push_message(200, 500, 77, "ana", "after retry");
        let event = recv_message(&rx);
        match event {
            TelegramEvent::Message(incoming) => assert_eq!(incoming.text, "after retry"),
            other => panic!("expected a message event, got {other:?}"),
        }
        let polls = f
            .mock
            .calls()
            .iter()
            .filter(|call| *call == "getUpdates")
            .count();
        assert!(polls >= 2, "worker retried after network failure");
        handle.stop_and_join();
    }
}

#[test]
fn outgoing_messages_split_at_4096_and_keep_order() {
    let f = fixture();
    f.service
        .connect("bot-1", GOOD_TOKEN, false, 1_000)
        .unwrap();
    pair_chat(&f.service, "bot-1", &f.mock, 500);
    let text = "y".repeat(4096 * 2 + 100);
    let chunks = f.service.send_message("bot-1", 500, &text).unwrap();
    assert_eq!(chunks, 3);
    let sent = f.mock.sent();
    assert_eq!(sent.len(), 3);
    let mut rebuilt = String::new();
    for body in &sent {
        assert_eq!(body["chat_id"], 500);
        let chunk = body["text"].as_str().unwrap();
        assert!(chunk.chars().count() <= 4096);
        rebuilt.push_str(chunk);
    }
    assert_eq!(rebuilt, text);

    // Telegram 401 on send never leaks the token and flags the error.
    f.mock.fail_next(
        "sendMessage",
        401,
        r#"{"ok":false,"error_code":401,"description":"Unauthorized"}"#,
    );
    let error = f.service.send_message("bot-1", 500, "hi").unwrap_err();
    assert!(error.contains("401"), "{error}");
    assert!(!error.contains(GOOD_TOKEN), "{error}");
    assert!(!f.service.views().unwrap()[0]
        .last_error
        .clone()
        .unwrap_or_default()
        .contains(GOOD_TOKEN));
}

#[test]
fn actions_are_scoped_and_never_return_the_token() {
    let f = fixture();
    let bot_scope = ToolScope::for_bot("bot-1");
    let connected = tool_action(
        &f.service,
        "telegram.connect",
        &json!({"token": GOOD_TOKEN}),
        &bot_scope,
        1_000,
    )
    .unwrap();
    let encoded = connected.to_string();
    assert!(encoded.contains("connected"));
    assert!(!encoded.contains(GOOD_TOKEN));
    assert!(!encoded.contains("secretEntry"));

    let status = tool_action(&f.service, "telegram.status", &json!({}), &bot_scope, 1_001).unwrap();
    assert_eq!(status["connected"], true);
    assert!(status["connection"]["pairingCode"].as_str().is_some());
    assert!(!status.to_string().contains(GOOD_TOKEN));
    assert!(status["connection"].get("secretEntryId").is_none());

    // A Bot cannot touch another Bot's connection.
    let other = tool_action(
        &f.service,
        "telegram.status",
        &json!({"botId": "bot-2"}),
        &bot_scope,
        1_002,
    )
    .unwrap_err();
    assert!(other.contains("own Telegram connection"), "{other}");
    let connect_other = tool_action(
        &f.service,
        "telegram.connect",
        &json!({"botId": "bot-2", "token": GOOD_TOKEN}),
        &bot_scope,
        1_002,
    )
    .unwrap_err();
    assert!(
        connect_other.contains("own Telegram connection"),
        "{connect_other}"
    );

    // Operator manages Bots of its project only.
    let operator = ToolScope::for_operator(vec!["bot-1".into(), "bot-2".into()]);
    let listed = tool_action(&f.service, "telegram.status", &json!({}), &operator, 1_003).unwrap();
    assert_eq!(listed["total"], 1);
    assert_eq!(listed["connections"][0]["botId"], "bot-1");
    let chats = tool_action(
        &f.service,
        "telegram.chats",
        &json!({"botId": "bot-1"}),
        &operator,
        1_004,
    )
    .unwrap();
    assert_eq!(chats["chats"].as_array().unwrap().len(), 0);
    let unlinked = tool_action(
        &f.service,
        "telegram.unlink_chat",
        &json!({"botId": "bot-1", "chatId": 500}),
        &operator,
        1_005,
    )
    .unwrap();
    assert_eq!(unlinked["unlinked"], false);
    let regenerated = tool_action(
        &f.service,
        "telegram.regenerate_code",
        &json!({"botId": "bot-1"}),
        &operator,
        1_006,
    )
    .unwrap();
    assert!(regenerated["connection"]["pairingCode"].as_str().is_some());
    assert!(!regenerated.to_string().contains(GOOD_TOKEN));

    let outside = ToolScope::for_operator(vec!["bot-2".into()]);
    let denied = tool_action(
        &f.service,
        "telegram.disconnect",
        &json!({"botId": "bot-1"}),
        &outside,
        1_007,
    )
    .unwrap_err();
    assert!(denied.contains("not found in this scope"), "{denied}");

    // Validation rejects unknown fields.
    assert!(tool_action(
        &f.service,
        "telegram.status",
        &json!({"token": "x"}),
        &bot_scope,
        1
    )
    .is_err());
    assert!(tool_action(&f.service, "telegram.connect", &json!({}), &bot_scope, 1).is_err());

    let disconnected = tool_action(
        &f.service,
        "telegram.disconnect",
        &json!({}),
        &bot_scope,
        1_008,
    )
    .unwrap();
    assert_eq!(disconnected["disconnected"], true);
    assert!(f.secrets.is_empty(), "disconnect deletes the stored token");
    assert!(f.service.views().unwrap().is_empty());
}

#[test]
fn validate_and_error_helpers_keep_tokens_out_of_messages() {
    assert!(validate_token(GOOD_TOKEN).is_ok());
    let error = TelegramError::Api {
        code: 400,
        description: "chat not found".into(),
    };
    assert!(error.message().contains("400"));
    assert!(!error.is_transient());
    let transport = TelegramApi::new("http://127.0.0.1:1");
    let failed = transport.get_me(GOOD_TOKEN).unwrap_err();
    assert!(matches!(failed, TelegramError::Network(_)));
    assert!(
        !failed.message().contains(GOOD_TOKEN),
        "{}",
        failed.message()
    );
}
