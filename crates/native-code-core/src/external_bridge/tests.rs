use super::*;
use serde_json::json;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};

fn temp_grant() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(GRANT_FILE);
    (dir, path)
}

fn send_raw(endpoint: &str, line: &str) -> Option<String> {
    let mut stream = TcpStream::connect(endpoint).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    writeln!(stream, "{line}").ok()?;
    let mut result = String::new();
    BufReader::new(stream).read_line(&mut result).ok()?;
    (!result.is_empty()).then_some(result)
}

fn wire(token: &str, request_id: &str, action: &str, input: Value) -> String {
    serde_json::to_string(&Wire {
        token: token.into(),
        request_id: request_id.into(),
        action: action.into(),
        input,
    })
    .unwrap()
}

fn recv_call(rx: &async_channel::Receiver<crate::bot::bridge::Call>) -> crate::bot::bridge::Call {
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    loop {
        if let Ok(call) = rx.try_recv() {
            return call;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "authenticated request was not dispatched"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn grant_file_round_trips_with_owner_only_permissions() {
    let (_dir, path) = temp_grant();
    let grant = Grant {
        endpoint: "127.0.0.1:1234".into(),
        token: "secret-token".into(),
    };
    write_grant(&path, &grant).unwrap();
    let loaded = read_grant(&path).unwrap();
    assert_eq!(loaded.endpoint, grant.endpoint);
    assert_eq!(loaded.token, grant.token);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "the grant file must be owner-only");
    }
    // A rewrite replaces the token atomically.
    let next = Grant {
        endpoint: "127.0.0.1:9999".into(),
        token: "next-token".into(),
    };
    write_grant(&path, &next).unwrap();
    assert_eq!(read_grant(&path).unwrap().token, "next-token");
}

#[test]
fn server_authenticates_the_token_and_dispatches_session_zero() {
    let (_dir, path) = temp_grant();
    let (server, rx) = Server::start(&path).unwrap();
    let grant = read_grant(&path).unwrap();
    assert_eq!(grant.endpoint, server.endpoint());

    // A wrong token never reaches the app and gets no response.
    let bad = wire("wrong", "read-1", "ping", json!({}));
    let response = send_raw(&grant.endpoint, &bad);
    let deadline = std::time::Instant::now() + Duration::from_millis(500);
    while std::time::Instant::now() < deadline {
        assert!(
            rx.try_recv().is_err(),
            "unauthenticated call was dispatched"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(response.is_none(), "unauthenticated call got a response");

    // A malformed request ID is rejected at the bridge.
    let bad_id = wire(&grant.token, "bad id!", "ping", json!({}));
    assert!(send_raw(&grant.endpoint, &bad_id).is_none());
    assert!(rx.try_recv().is_err());

    // The right token dispatches as the external session and answers.
    let good = wire(
        &grant.token,
        "read-1",
        "sessions.list",
        json!({"project":"/work"}),
    );
    let handle = std::thread::spawn(move || send_raw(&grant.endpoint, &good));
    let call = recv_call(&rx);
    assert_eq!(call.session, EXTERNAL_SESSION);
    assert_eq!(call.action, "sessions.list");
    assert_eq!(call.input, json!({"project":"/work"}));
    call.reply.send(Ok(json!({"sessions":[]}))).unwrap();
    let response = handle.join().unwrap().unwrap();
    let response: Value = serde_json::from_str(&response).unwrap();
    assert_eq!(response["ok"], true);
    assert_eq!(response["result"], json!({"sessions":[]}));
    assert_eq!(response["requestId"], "read-1");
}

#[test]
fn oversized_requests_are_rejected_before_dispatch() {
    let (_dir, path) = temp_grant();
    let (server, rx) = Server::start(&path).unwrap();
    let grant = read_grant(&path).unwrap();
    let huge = format!(
        "{}{}",
        wire(&grant.token, "big", "ping", json!({})),
        "x".repeat(MAX_REQUEST)
    );
    assert!(send_raw(&grant.endpoint, &huge).is_none());
    std::thread::sleep(Duration::from_millis(100));
    assert!(rx.try_recv().is_err());
    drop(server);
}

#[test]
fn dropping_the_server_removes_only_its_own_grant() {
    let (_dir, path) = temp_grant();
    let (server, _rx) = Server::start(&path).unwrap();
    let mine = read_grant(&path).unwrap();
    // A newer instance overwrote the grant: dropping must not remove it.
    write_grant(
        &path,
        &Grant {
            endpoint: mine.endpoint.clone(),
            token: "newer-instance".into(),
        },
    )
    .unwrap();
    drop(server);
    assert!(path.exists(), "another instance's grant must survive");
    let (server, _rx) = Server::start(&path).unwrap();
    drop(server);
    assert!(!path.exists(), "the owner's grant is removed on exit");
}

#[test]
fn a_second_instance_does_not_overwrite_a_live_grant() {
    let (_dir, path) = temp_grant();
    let (first, _rx) = Server::start(&path).unwrap();
    let mine = read_grant(&path).unwrap();
    assert_eq!(mine.endpoint, first.endpoint());

    let error = Server::start(&path)
        .err()
        .expect("a live grant is not replaced");
    assert!(error.contains("already serves external access"), "{error}");
    let after = read_grant(&path).unwrap();
    assert_eq!(after.endpoint, mine.endpoint);
    assert_eq!(after.token, mine.token);

    drop(first);
    assert!(!path.exists(), "the first owner still removes its grant");
}

#[test]
fn a_stale_grant_is_replaced_atomically() {
    let (_dir, path) = temp_grant();
    let dead = TcpListener::bind("127.0.0.1:0").unwrap();
    let dead_endpoint = dead.local_addr().unwrap().to_string();
    drop(dead);
    write_grant(
        &path,
        &Grant {
            endpoint: dead_endpoint,
            token: "dead-instance".into(),
        },
    )
    .unwrap();

    let (server, _rx) = Server::start(&path).unwrap();
    let fresh = read_grant(&path).unwrap();
    assert_eq!(fresh.endpoint, server.endpoint());
    assert_ne!(fresh.token, "dead-instance");
    let leftovers = std::fs::read_dir(path.parent().unwrap())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
        .count();
    assert_eq!(leftovers, 0, "the temp file is renamed away");
}

#[test]
fn event_waiters_fire_on_the_busy_to_idle_transition() {
    let (_dir, path) = temp_grant();
    let (server, _rx) = Server::start(&path).unwrap();

    // Armed while busy: the settle fires the waiter.
    let waiter = server.waiter(7, true, "Thread");
    server.session_changed(7, true, "Thread");
    assert!(waiter.try_recv().is_err(), "still busy must not fire");
    server.session_changed(7, false, "Thread");
    let event = waiter.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(event["type"], "session.idle");
    assert_eq!(event["sessionId"], 7);
    assert_eq!(event["title"], "Thread");

    // Armed while idle: a full busy cycle is needed before firing.
    let waiter = server.waiter(8, false, "Other");
    server.session_changed(8, false, "Other");
    assert!(waiter.try_recv().is_err());
    server.session_changed(8, true, "Other");
    assert!(waiter.try_recv().is_err(), "starting must not fire");
    server.session_changed(8, false, "Other");
    assert!(waiter.recv_timeout(Duration::from_secs(1)).is_ok());

    // Unwatched sessions are ignored, and a fired waiter stays fired once.
    server.session_changed(99, false, "Nope");
    let waiter = server.waiter(7, false, "Thread");
    server.session_changed(7, false, "Thread");
    assert!(waiter.try_recv().is_err());
}

#[test]
fn validate_whitelists_fields_and_types() {
    assert!(validate("ping", &json!({})).is_ok());
    assert!(validate("ping", &json!({"extra":1})).is_err());
    assert!(validate("unknown.action", &json!({})).is_err());
    assert!(validate(
        "sessions.list",
        &json!({"project":"/work","includeArchived":true})
    )
    .is_ok());
    assert!(validate("sessions.list", &json!({"includeArchived":"yes"})).is_err());
    assert!(validate("sessions.read", &json!({"sessionId":7,"maxChars":1200})).is_ok());
    assert!(validate("sessions.read", &json!({"sessionId":7,"maxChars":"a lot"})).is_err());
    assert!(validate(
        "sessions.start",
        &json!({"project":"/work","prompt":"hi","workspaceMode":"worktree","draft":true})
    )
    .is_ok());
    assert!(validate(
        "sessions.start",
        &json!({"project":"/work","prompt":"hi","workspaceMode":"checkout"})
    )
    .is_err());
    assert!(validate(
        "sessions.start",
        &json!({"project":"/work","prompt":"hi","runtimeMode":"unsafe"})
    )
    .is_err());
    assert!(validate("sessions.send", &json!({"sessionId":"abc","prompt":"hi"})).is_ok());
    assert!(validate(
        "sessions.send",
        &json!({"sessionId":"abc","prompt":"hi","mode":"steer"})
    )
    .is_ok());
    assert!(validate(
        "sessions.send",
        &json!({"sessionId":"abc","prompt":"hi","mode":"later"})
    )
    .is_err());
    assert!(validate("sessions.stop", &json!({"sessionId":7,"force":true})).is_err());
    for action in [
        "sessions.notes.list",
        "sessions.notes.add",
        "sessions.notes.update",
        "sessions.notes.delete",
    ] {
        assert!(
            validate(action, &json!({"sessionId":7})).is_err(),
            "{action} was removed and must be rejected"
        );
    }
    assert!(validate("bots.list", &json!({})).is_ok());
    assert!(validate("bots.read", &json!({"id":"bot-1"})).is_ok());
    assert!(validate("bots.read", &json!({"id":7})).is_err());
    assert!(
        validate(
            "bots.create",
            &json!({"name":"Atlas","color":"#4f8ef7","projects":["/work"],"heartbeatMinutes":30,"maxActiveSessions":4})
        )
        .is_ok()
    );
    assert!(validate("bots.create", &json!({"color":"blue"})).is_err());
    assert!(validate("bots.create", &json!({"heartbeatMinutes":2})).is_err());
    assert!(validate("bots.create", &json!({"heartbeatMinutes":0})).is_ok());
    assert!(validate("bots.create", &json!({"maxActiveSessions":0})).is_err());
    assert!(validate("bots.create", &json!({"maxActiveSessions":21})).is_err());
    assert!(validate("bots.create", &json!({"projects":"/work"})).is_err());
    assert!(validate("bots.send", &json!({"id":"m","text":"hello"})).is_ok());
    assert!(validate("bots.send", &json!({"id":"m","text":7})).is_err());
    assert!(validate(
        "bots.send",
        &json!({"id":"m","text":"hello","botThread":"Triage","mode":"auto"})
    )
    .is_ok());
    assert!(validate(
        "bots.send",
        &json!({"id":"m","text":"hello","botThread":" "})
    )
    .is_err());
    assert!(validate("bots.send", &json!({"id":"m","text":"hello","mode":"now"})).is_err());
    assert!(validate("bots.cards.dismiss", &json!({"id":"m","cardId":"c-1"})).is_ok());
    assert!(validate("bots.cards.dismiss", &json!({"id":"m","cardId":""})).is_err());
    assert!(validate("events.wait", &json!({"sessionId":7,"timeoutMs":50000})).is_ok());
    assert!(validate("events.wait", &json!({"sessionId":7,"timeoutMs":"soon"})).is_err());
    assert!(validate("automations.read", &json!({"id":"auto-1"})).is_ok());
    assert!(validate("automations.run", &json!({"id":"auto-1"})).is_ok());
    assert!(validate("automations.run", &json!({"id":7})).is_err());
    assert!(validate("automations.run", &json!({"id":""})).is_err());
    assert!(validate("automations.run", &json!({"id":"auto-1","force":true})).is_err());
    assert!(validate("sessions.list", &json!("not an object")).is_err());
}

#[test]
fn tool_definitions_expose_delivery_mode_and_bot_thread() {
    let tools = tool_definitions();
    let find = |name: &str| {
        tools
            .iter()
            .find(|tool| tool["name"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("missing tool {name}"))
    };
    let send = find("threads_send");
    assert_eq!(
        send["inputSchema"]["properties"]["mode"]["enum"],
        json!(["auto", "steer", "queue"])
    );
    let bot_send = find("bots_send");
    assert_eq!(
        bot_send["inputSchema"]["properties"]["mode"]["enum"],
        json!(["auto", "steer", "queue"])
    );
    assert!(bot_send["inputSchema"]["properties"]
        .get("botThread")
        .is_some());
}

#[test]
fn tool_action_maps_tools_to_app_actions() {
    let (action, input, watch) = tool_action(
        "threads_create",
        &json!({"project":"/work","prompt":"hi","notifyOnComplete":true,"requestId":"r-1"}),
    )
    .unwrap();
    assert_eq!(action, "sessions.start");
    assert_eq!(input, json!({"project":"/work","prompt":"hi"}));
    assert!(watch);
    let (_, input, watch) = tool_action(
        "threads_create",
        &json!({"project":"/work","prompt":"hi","draft":true,"notifyOnComplete":true}),
    )
    .unwrap();
    assert_eq!(input["draft"], true);
    assert!(!watch, "a draft never submits, so nothing completes");
    let (action, input, watch) =
        tool_action("threads_list", &json!({"includeArchived":true})).unwrap();
    assert_eq!(action, "sessions.list");
    assert_eq!(input, json!({"includeArchived":true}));
    assert!(!watch);
    assert_eq!(
        tool_action("bots_cards_dismiss", &json!({"id":"m","cardId":"c"}))
            .unwrap()
            .0,
        "bots.cards.dismiss"
    );
    assert_eq!(
        tool_action("bots_diary_read", &json!({"id":"m"}))
            .unwrap()
            .0,
        "bots.diary.read"
    );
    assert_eq!(
        tool_action("projects_list", &json!({})).unwrap().0,
        "projects.list"
    );
    assert!(tool_action("thread_notes_list", &json!({"sessionId":7})).is_err());
    assert!(tool_action(
        "thread_notes_add",
        &json!({"sessionId":7,"text":"Keep it","requestId":"r-2"})
    )
    .is_err());
    assert!(tool_action("nope", &json!({})).is_err());
}

#[derive(Clone)]
struct FakeAccess {
    calls: Arc<Mutex<Vec<(String, Value, String)>>>,
    result: Arc<Mutex<Result<Value, String>>>,
}

impl FakeAccess {
    fn answering(result: Result<Value, String>) -> Self {
        Self {
            calls: Arc::new(Mutex::new(Vec::new())),
            result: Arc::new(Mutex::new(result)),
        }
    }
}

impl AppAccess for FakeAccess {
    fn call(&mut self, action: &str, input: Value, request_id: &str) -> Result<Value, String> {
        self.calls
            .lock()
            .unwrap()
            .push((action.to_owned(), input, request_id.to_owned()));
        self.result.lock().unwrap().clone()
    }

    fn fork(&self) -> Box<dyn AppAccess> {
        Box::new(self.clone())
    }
}

fn mcp_with(access: Box<dyn AppAccess>) -> Mcp {
    Mcp {
        access,
        out: Arc::new(Mutex::new(std::io::stdout())),
    }
}

#[test]
fn mcp_protocol_serves_initialize_tools_and_calls() {
    let fake = FakeAccess::answering(Ok(json!({"sessions":[]})));
    let calls = fake.calls.clone();
    let mut mcp = mcp_with(Box::new(fake));

    let init = mcp
        .reply(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}))
        .unwrap();
    assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(init["result"]["serverInfo"]["name"], MCP_SERVER);
    assert!(init["result"]["instructions"]
        .as_str()
        .unwrap()
        .contains("threads_create"));

    let list = mcp
        .reply(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}))
        .unwrap();
    let tools = list["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 32);
    assert!(tools
        .iter()
        .any(|tool| tool["name"].as_str() == Some("bots_categories_reorder")));
    assert!(!tools
        .iter()
        .any(|tool| tool["name"].as_str() == Some("thread_notes_list")));
    assert!(!tools
        .iter()
        .any(|tool| tool["name"].as_str() == Some("thread_notes_add")));
    assert!(tools
        .iter()
        .any(|tool| tool["name"].as_str() == Some("bots_groups_update")));
    for tool in tools {
        let name = tool["name"].as_str().unwrap();
        assert!(
            !name.is_empty()
                && name.len() <= 64
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
            "tool name {name} must be MCP-spec compliant"
        );
        assert!(tool["description"].as_str().unwrap().len() > 20);
        assert_eq!(tool["inputSchema"]["type"], "object");
    }

    let call = mcp
        .reply(&json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"threads_list","arguments":{"project":"/work"}}}))
        .unwrap();
    assert_eq!(call["result"]["isError"], Value::Null);
    assert_eq!(
        call["result"]["content"][0]["text"],
        json!({"sessions":[]}).to_string()
    );
    let recorded = calls.lock().unwrap();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].0, "sessions.list");
    assert_eq!(recorded[0].1, json!({"project":"/work"}));
    assert!(
        !recorded[0].2.is_empty(),
        "a request ID is always generated"
    );
    drop(recorded);

    // Tool errors come back as isError content, not protocol errors.
    let mut mcp = mcp_with(Box::new(FakeAccess::answering(Err(
        "Session not found".into()
    ))));
    let call = mcp
        .reply(&json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"threads_read","arguments":{"sessionId":7}}}))
        .unwrap();
    assert_eq!(call["result"]["isError"], true);
    assert_eq!(call["result"]["content"][0]["text"], "Session not found");

    // Unknown tools and methods are actionable.
    let call = mcp
        .reply(&json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"nope","arguments":{}}}))
        .unwrap();
    assert_eq!(call["result"]["isError"], true);
    assert!(call["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("Unknown tool"));
    let unknown = mcp
        .reply(&json!({"jsonrpc":"2.0","id":6,"method":"resources/list"}))
        .unwrap();
    assert_eq!(unknown["error"]["code"], -32601);

    // Notifications never get a reply.
    assert!(mcp
        .reply(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
        .is_none());
    assert!(mcp
        .reply(&json!({"jsonrpc":"2.0","id":7,"method":"ping"}))
        .is_some());
}

#[test]
fn client_discovers_the_grant_and_talks_to_the_server() {
    let (_dir, path) = temp_grant();
    let (server, rx) = Server::start(&path).unwrap();
    let endpoint = server.endpoint().to_owned();
    let dispatcher = std::thread::spawn(move || {
        while let Ok(call) = rx.recv_blocking() {
            let result = match call.action.as_str() {
                "ping" => Ok(json!({"app":"native-code"})),
                "sessions.list" => Ok(json!({"sessions":[{"id":1}]})),
                _ => Err("Unknown external action".into()),
            };
            let _ = call.reply.send(result);
        }
    });

    // Ignore any turn capability inherited from the harness running the tests:
    // this test is about discovering an explicit grant.
    let client = Client::discover_with(|_| None, Some(&path)).unwrap();
    assert_eq!(
        client.call("ping", json!({}), "p-1").unwrap(),
        json!({"app":"native-code"})
    );
    assert_eq!(
        client.call("sessions.list", json!({}), "l-1").unwrap(),
        json!({"sessions":[{"id":1}]})
    );
    let error = client.call("nope", json!({}), "n-1").unwrap_err();
    assert_eq!(error, "Unknown external action");

    // A stale grant (nothing listening) produces an actionable error.
    drop(server);
    std::thread::sleep(Duration::from_millis(50));
    let stale = Client::from_grant(Grant {
        endpoint,
        token: "stale".into(),
    });
    let error = stale.call("ping", json!({}), "p-2").unwrap_err();
    assert!(error.contains("Cannot reach the running Native Code app"));
    drop(dispatcher);
}

#[test]
fn a_turn_credential_needs_all_three_keys() {
    use crate::bot::bridge::TurnCredential;
    assert!(TurnCredential::read(|_| None).is_none());
    assert!(
        TurnCredential::read(|key| (key != "NATIVE_CODE_APP_SESSION").then(|| "x".into()))
            .is_none()
    );
    assert!(TurnCredential::read(|_| Some(String::new())).is_none());
    let full = TurnCredential::read(|_| Some("x".into())).unwrap();
    assert_eq!(full.session(), "x");
}

#[test]
fn a_client_inside_a_turn_calls_as_its_session() {
    use crate::bot::bridge::TurnCredential;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = listener.local_addr().unwrap().to_string();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).unwrap();
        let request: Value = serde_json::from_str(&line).unwrap();
        writeln!(
            stream,
            "{}",
            json!({"ok":true,"result":{"echo":request["session"]}})
        )
        .unwrap();
        request
    });
    let values = [
        ("NATIVE_CODE_APP_ENDPOINT", endpoint.as_str()),
        ("NATIVE_CODE_APP_TOKEN", "turn-token"),
        ("NATIVE_CODE_APP_SESSION", "42"),
    ];
    let turn = TurnCredential::read(|key| {
        values
            .iter()
            .find(|(name, _)| *name == key)
            .map(|(_, value)| value.to_string())
    })
    .unwrap();
    let client = Client {
        transport: Transport::Turn(turn),
    };
    assert_eq!(
        client.call("ping", json!({}), "p-1").unwrap(),
        json!({"echo":42})
    );
    let request = server.join().unwrap();
    assert_eq!(request["session"], 42);
    assert_eq!(request["token"], "turn-token");
    assert_eq!(request["request_id"], "p-1");
}

#[test]
fn a_client_inside_a_turn_never_falls_back_to_the_grant() {
    let (_dir, path) = temp_grant();
    let (server, rx) = Server::start(&path).unwrap();
    // A live grant that must not be used, and a turn capability nothing answers.
    let deadline = std::time::Instant::now() + Duration::from_millis(400);
    let dispatcher = std::thread::spawn(move || {
        let mut calls = 0;
        while std::time::Instant::now() < deadline {
            if let Ok(call) = rx.try_recv() {
                calls += 1;
                let _ = call.reply.send(Ok(json!({})));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        calls
    });
    let dead = TcpListener::bind("127.0.0.1:0").unwrap();
    let dead_endpoint = dead.local_addr().unwrap().to_string();
    drop(dead);
    let error = Client::discover_with(
        |key| match key {
            "NATIVE_CODE_APP_ENDPOINT" => Some(dead_endpoint.clone()),
            "NATIVE_CODE_APP_TOKEN" => Some("stale".into()),
            "NATIVE_CODE_APP_SESSION" => Some("7".into()),
            _ => None,
        },
        Some(&path),
    )
    .err()
    .expect("a stale turn capability must not discover the grant");
    assert!(
        error.contains("cannot fall back to the external grant"),
        "{error}"
    );
    assert_eq!(dispatcher.join().unwrap(), 0, "the grant was used");
    drop(server);
}

#[test]
fn a_client_outside_a_turn_keeps_using_the_grant() {
    let (_dir, path) = temp_grant();
    let (server, rx) = Server::start(&path).unwrap();
    let dispatcher = std::thread::spawn(move || {
        while let Ok(call) = rx.recv_blocking() {
            let _ = call.reply.send(Ok(json!({"session": call.session})));
        }
    });
    let client = Client::discover_with(|_| None, Some(&path)).unwrap();
    assert_eq!(
        client.call("ping", json!({}), "p-3").unwrap(),
        json!({"session": EXTERNAL_SESSION})
    );
    drop(server);
    drop(dispatcher);
}

#[test]
fn full_stack_mcp_client_reaches_the_app_over_tcp() {
    let (_dir, path) = temp_grant();
    let (_server, rx) = Server::start(&path).unwrap();
    let dispatcher = std::thread::spawn(move || {
        while let Ok(call) = rx.recv_blocking() {
            assert_eq!(call.session, EXTERNAL_SESSION);
            let result = match call.action.as_str() {
                "ping" => Ok(json!({"app":"native-code"})),
                "sessions.list" => Ok(json!({"cwd":"/work","sessions":[{"id":1,"title":"T"}]})),
                _ => Err("Unknown external action".into()),
            };
            let _ = call.reply.send(result);
        }
    });

    // Ignore any turn capability inherited from the harness running the tests.
    let mut mcp = mcp_with(Box::new(McpClient {
        explicit: Some(path.clone()),
        cached: Some(Client::discover_with(|_| None, Some(&path)).unwrap()),
    }));
    let init = mcp
        .reply(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}))
        .unwrap();
    assert_eq!(init["result"]["serverInfo"]["name"], MCP_SERVER);
    let call = mcp
        .reply(&json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"threads_list","arguments":{}}}))
        .unwrap();
    let text = call["result"]["content"][0]["text"].as_str().unwrap();
    let value: Value = serde_json::from_str(text).unwrap();
    assert_eq!(value["sessions"][0]["title"], "T");
    drop(dispatcher);
}

#[test]
fn grant_candidates_prefer_explicit_paths() {
    let explicit = PathBuf::from("/tmp/explicit-grant.json");
    let candidates = grant_candidates(Some(&explicit));
    assert_eq!(candidates[0], explicit);
    assert!(candidates.iter().any(|p| p.ends_with(GRANT_FILE)));
    let deduped = grant_candidates(None);
    let mut seen = std::collections::HashSet::new();
    assert!(
        deduped.iter().all(|p| seen.insert(p.clone())),
        "candidates are deduplicated"
    );
}

#[test]
fn inbox_tools_reach_the_app_with_only_their_own_fields() {
    assert!(validate("inbox.list", &json!({"kind":"choice","limit":5})).is_ok());
    assert!(validate(
        "inbox.resolve",
        &json!({"id":"provider:1:a","action":"deny"})
    )
    .is_ok());
    assert!(validate(
        "inbox.resolve",
        &json!({"id":"a","action":"deny","force":true})
    )
    .is_err());
    for (tool, action) in [
        ("inbox_list", "inbox.list"),
        ("inbox_resolve", "inbox.resolve"),
    ] {
        assert_eq!(tool_action(tool, &json!({})).unwrap().0, action);
    }
}
