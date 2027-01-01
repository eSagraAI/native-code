//! End-to-end relay tests against an in-process fake relay and a real host
//! engine: enrollment, E2E handshake, RPC forwarding, pinned-key rejection,
//! offline/close codes and reconnection. No external network.
use futures_util::{SinkExt, StreamExt};
use native_code_cloud_protocol::HostKeypair;
use native_code_core::{
    catalog::Model,
    cloud::{EnrolledRelayMachine, RegisterRelayMachine, RelayMachine},
    provider::{Kind, Request as AgentRequest},
    remote::{
        Connections,
        relay::{RelayAuth, RelayTiming},
    },
};
use native_code_host::{
    engine::{Agents, Emit, Engine},
    home::Home,
    rpc::Rpc,
};
use serde_json::json;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};
use tokio_tungstenite::tungstenite::{
    Message,
    handshake::server::{Request as ServerRequest, Response as ServerResponse},
    protocol::frame::{CloseFrame, coding::CloseCode},
};
use zeroize::Zeroizing;

// ----- Minimal scripted agent ---------------------------------------------

struct NoAgents;

impl Agents for NoAgents {
    fn resolve(&self, _: Kind) -> Option<PathBuf> {
        None
    }
    fn run(
        &self,
        _: AgentRequest,
        _: Arc<AtomicBool>,
        _: Option<mpsc::Receiver<native_code_core::agent::Control>>,
        _: Emit,
    ) -> Result<(), String> {
        Ok(())
    }
    fn compact(&self, _: AgentRequest, _: Arc<AtomicBool>, _: Emit) -> Result<(), String> {
        Ok(())
    }
    fn title(&self, _: Kind, _: &Path, _: &str) -> Option<String> {
        None
    }
    fn models(&self, _: Kind) -> Result<Vec<Model>, String> {
        Ok(Vec::new())
    }
}

// ----- Fake relay ----------------------------------------------------------

#[derive(Clone)]
struct RelayState {
    expected_machine_token: String,
    expected_user_token: String,
    host: Arc<tokio::sync::Mutex<Option<tokio::sync::mpsc::UnboundedSender<Message>>>>,
    client: Arc<tokio::sync::Mutex<Option<tokio::sync::mpsc::UnboundedSender<Message>>>>,
    host_connections: Arc<std::sync::atomic::AtomicUsize>,
    client_connections: Arc<std::sync::atomic::AtomicUsize>,
    /// When set, a client upgrade gets 503 machine_offline.
    offline: Arc<AtomicBool>,
}

struct FakeRelay {
    port: u16,
    state: RelayState,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl FakeRelay {
    fn start(machine_id: &str, machine_token: &str, user_token: &str) -> Self {
        let state = RelayState {
            expected_machine_token: machine_token.to_owned(),
            expected_user_token: user_token.to_owned(),
            host: Arc::new(tokio::sync::Mutex::new(None)),
            client: Arc::new(tokio::sync::Mutex::new(None)),
            host_connections: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            client_connections: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            offline: Arc::new(AtomicBool::new(false)),
        };
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let (shutdown, mut shutdown_rx) = tokio::sync::oneshot::channel::<()>();
        let server_state = state.clone();
        let thread = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                loop {
                    tokio::select! {
                        _ = &mut shutdown_rx => break,
                        accepted = listener.accept() => {
                            let Ok((stream, _)) = accepted else { break; };
                            let state = server_state.clone();
                            tokio::spawn(async move {
                                let _ = serve_socket(stream, state).await;
                            });
                        }
                    }
                }
            });
        });
        Self {
            port,
            state,
            shutdown: Some(shutdown),
            thread: Some(thread),
        }
    }

    fn api_base(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

impl Drop for FakeRelay {
    fn drop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

async fn serve_socket(stream: tokio::net::TcpStream, state: RelayState) -> Result<(), String> {
    let path = Arc::new(Mutex::new(String::new()));
    let headers = Arc::new(Mutex::new(HashMap::<String, String>::new()));
    let path_cb = path.clone();
    let headers_cb = headers.clone();
    let ws = tokio_tungstenite::accept_hdr_async(
        stream,
        move |request: &ServerRequest, response: ServerResponse| {
            *path_cb.lock().unwrap() = request.uri().path().to_owned();
            for (name, value) in request.headers() {
                headers_cb.lock().unwrap().insert(
                    name.as_str().to_ascii_lowercase(),
                    value.to_str().unwrap_or_default().to_owned(),
                );
            }
            Ok(response)
        },
    )
    .await;
    let ws = match ws {
        Ok(ws) => ws,
        Err(_) => return Err("handshake failed".into()),
    };
    let path = path.lock().unwrap().clone();
    let auth = headers
        .lock()
        .unwrap()
        .get("authorization")
        .cloned()
        .unwrap_or_default();
    let is_host = path == "/v1/relay/machine";
    if is_host {
        if auth != format!("Bearer {}", state.expected_machine_token) {
            // Already upgraded; close with an application error.
            let mut ws = ws;
            let _ = ws
                .close(Some(CloseFrame {
                    code: CloseCode::from(4003),
                    reason: "bad token".into(),
                }))
                .await;
            return Ok(());
        }
        state.host_connections.fetch_add(1, Ordering::SeqCst);
        attach_and_pump(ws, &state, true).await;
        state.host_connections.fetch_sub(1, Ordering::SeqCst);
    } else {
        if auth != format!("Bearer {}", state.expected_user_token) {
            return Err("unauthorized".into());
        }
        if state.offline.load(Ordering::SeqCst) {
            return Err("offline".into());
        }
        if state.host.lock().await.is_none() {
            return Err("offline".into());
        }
        state.client_connections.fetch_add(1, Ordering::SeqCst);
        attach_and_pump(ws, &state, false).await;
    }
    Ok(())
}

async fn attach_and_pump(
    ws: tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
    state: &RelayState,
    is_host: bool,
) {
    let (mut sink, mut stream) = ws.split();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Message>();
    let peer = if is_host {
        state.host.lock().await.replace(tx.clone());
        state.client.lock().await.take()
    } else {
        state.client.lock().await.replace(tx.clone());
        state.host.lock().await.clone()
    };
    let _ = peer;
    let mut closing: Option<u16> = None;
    loop {
        tokio::select! {
            incoming = stream.next() => {
                let Some(Ok(message)) = incoming else { break; };
                match message {
                    Message::Text(text) => {
                        if is_host {
                            if let Some(client) = state.client.lock().await.clone() {
                                let _ = client.send(Message::text(text));
                            }
                        } else if let Some(host) = state.host.lock().await.clone() {
                            let _ = host.send(Message::text(text));
                        }
                    }
                    Message::Close(frame) => {
                        closing = frame.map(|f| u16::from(f.code));
                        break;
                    }
                    Message::Ping(_) | Message::Pong(_) => {}
                    Message::Binary(_) | Message::Frame(_) => {}
                }
            }
            outbound = rx.recv() => {
                match outbound {
                    Some(message) => {
                        if sink.send(message).await.is_err() { break; }
                    }
                    None => break,
                }
            }
        }
    }
    if let Some(code) = closing {
        let _ = sink
            .send(Message::Close(Some(CloseFrame {
                code: CloseCode::from(code),
                reason: "closed".into(),
            })))
            .await;
    }
    if is_host {
        // Host went away: close the paired client with 4004.
        let client = state.client.lock().await.take();
        if let Some(client) = client {
            let _ = client.send(Message::Close(Some(CloseFrame {
                code: CloseCode::from(4004),
                reason: "machine offline".into(),
            })));
        }
        *state.host.lock().await = None;
    } else {
        *state.client.lock().await = None;
    }
}

// ----- Fake account auth ---------------------------------------------------

struct FakeAuth {
    api_base: String,
    token: String,
}

impl RelayAuth for FakeAuth {
    fn api_base(&self) -> String {
        self.api_base.clone()
    }
    fn access_token(&self) -> Result<Option<Zeroizing<String>>, String> {
        Ok(Some(Zeroizing::new(self.token.clone())))
    }
    fn register_machine(
        &self,
        _: &RegisterRelayMachine<'_>,
    ) -> Result<EnrolledRelayMachine, String> {
        Err("not used".into())
    }
    fn list_machines(&self) -> Result<Vec<RelayMachine>, String> {
        Ok(Vec::new())
    }
    fn delete_machine(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
}

// ----- Host fixture --------------------------------------------------------

fn host_fixture(root: &Path) -> (Home, Arc<Engine>, String, String) {
    let home = Home {
        root: root.join("host"),
        bots: root.join("Native Code").join("Bots"),
        executable: PathBuf::from(env!("CARGO_BIN_EXE_native-code-host")),
    };
    std::fs::create_dir_all(&home.root).unwrap();
    let engine = Engine::start(home.clone(), Arc::new(NoAgents)).unwrap();
    let key = native_code_host::relay::key_command(&home, false).unwrap();
    let public_key = key["publicKey"].as_str().unwrap().to_owned();
    let machine_id = "11111111-2222-4333-8444-555555555555".to_owned();
    (home, engine, public_key, machine_id)
}

fn enrolled_host(home: &Home, machine_id: &str, token: &str, relay_url: &str) {
    native_code_host::relay::enroll_command(home, machine_id, token, Some(relay_url)).unwrap();
}

fn short_timing() -> RelayTiming {
    RelayTiming {
        connect: Duration::from_secs(3),
        welcome: Duration::from_secs(3),
        ping: Duration::from_millis(200),
        backoff_base: Duration::from_millis(50),
        backoff_max: Duration::from_millis(200),
    }
}

/// Runs the host relay loop in a thread; returns a stop flag.
fn start_host_relay(home: &Home, rpc: Rpc) -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = stop.clone();
    let home = home.clone();
    std::thread::spawn(move || {
        let _ = native_code_host::relay::serve(&home, rpc, stop_thread);
    });
    stop
}

fn wait_until(timeout: Duration, mut check: impl FnMut() -> bool) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    while std::time::Instant::now() < deadline {
        if check() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    check()
}

const USER_TOKEN: &str = "user-token-for-tests";
const MACHINE_TOKEN: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

fn desktop(relay: &FakeRelay, machine_id: &str, public_key: &str) -> Arc<Connections> {
    let root = std::env::temp_dir().join(format!(
        "native-code-relay-desktop-{}-{}",
        std::process::id(),
        native_code_core::bot::new_id()
    ));
    let connections = Arc::new(Connections::new(root));
    connections.set_relay_timing(short_timing());
    connections.set_relay_auth(Arc::new(FakeAuth {
        api_base: relay.api_base(),
        token: USER_TOKEN.to_owned(),
    }));
    connections
        .relay_save(machine_id, "Test Mac", public_key, None)
        .unwrap();
    connections
}

#[test]
fn relay_handshake_and_rpc_end_to_end() {
    let temp = tempfile::tempdir().unwrap();
    let (home, engine, public_key, machine_id) = host_fixture(temp.path());
    let relay = FakeRelay::start(&machine_id, MACHINE_TOKEN, USER_TOKEN);
    enrolled_host(&home, &machine_id, MACHINE_TOKEN, &relay.api_base());
    let rpc = Rpc::new(engine.clone());
    let stop = start_host_relay(&home, rpc);
    assert!(
        wait_until(Duration::from_secs(5), || {
            relay.state.host_connections.load(Ordering::SeqCst) > 0
        }),
        "host should connect to the relay"
    );
    let connections = desktop(&relay, &machine_id, &public_key);
    let machine = connections.list().unwrap().pop().unwrap();
    // First describe resolves the host's environment id.
    let described = connections
        .request(&machine.id, "environment.describe", json!({}))
        .unwrap();
    assert_eq!(
        described["environmentId"],
        engine.store().environment_id.as_str()
    );
    let stored = connections.list().unwrap().pop().unwrap();
    assert_eq!(stored.environment_id, engine.store().environment_id);
    assert_eq!(stored.relay.unwrap().machine_id, machine_id);
    // Regular RPC over the same tunnel.
    let projects = connections
        .request(&machine.id, "projects.list", json!({}))
        .unwrap();
    assert_eq!(projects, json!([]));
    let audit = connections
        .request(&machine.id, "audit.list", json!({"limit": 5}))
        .unwrap();
    assert!(audit.is_array());
    stop.store(true, Ordering::SeqCst);
    engine.close();
}

#[test]
fn wrong_pinned_key_is_rejected_without_answering() {
    let temp = tempfile::tempdir().unwrap();
    let (home, engine, _public_key, machine_id) = host_fixture(temp.path());
    let relay = FakeRelay::start(&machine_id, MACHINE_TOKEN, USER_TOKEN);
    enrolled_host(&home, &machine_id, MACHINE_TOKEN, &relay.api_base());
    let stop = start_host_relay(&home, Rpc::new(engine.clone()));
    assert!(wait_until(Duration::from_secs(5), || {
        relay.state.host_connections.load(Ordering::SeqCst) > 0
    }));
    let wrong = HostKeypair::generate().public_key().to_base64url();
    let connections = desktop(&relay, &machine_id, &wrong);
    let machine = connections.list().unwrap().pop().unwrap();
    let error = connections
        .request(&machine.id, "environment.describe", json!({}))
        .unwrap_err();
    assert!(
        error.contains("pinned key")
            || error.contains("verification")
            || error.contains("authentication"),
        "unexpected error: {error}"
    );
    stop.store(true, Ordering::SeqCst);
    engine.close();
}

#[test]
fn offline_relay_returns_unreachable_and_recovers_after_reconnect() {
    let temp = tempfile::tempdir().unwrap();
    let (home, engine, public_key, machine_id) = host_fixture(temp.path());
    let relay = FakeRelay::start(&machine_id, MACHINE_TOKEN, USER_TOKEN);
    enrolled_host(&home, &machine_id, MACHINE_TOKEN, &relay.api_base());
    let connections = desktop(&relay, &machine_id, &public_key);
    let machine = connections.list().unwrap().pop().unwrap();
    // No host connected yet: the fake relay reports offline.
    let error = connections
        .request(&machine.id, "environment.describe", json!({}))
        .unwrap_err();
    assert!(
        error.contains("unreachable") || error.contains("offline"),
        "unexpected error: {error}"
    );
    assert!(native_code_core::remote::unreachable(&error));
    // Start the host; the next request must open a fresh connection and work.
    let stop = start_host_relay(&home, Rpc::new(engine.clone()));
    assert!(wait_until(Duration::from_secs(5), || {
        relay.state.host_connections.load(Ordering::SeqCst) > 0
    }));
    // Backoff may still be pending; retry briefly.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let described = loop {
        match connections.request(&machine.id, "environment.describe", json!({})) {
            Ok(value) => break value,
            Err(error) if std::time::Instant::now() < deadline => {
                let _ = error;
                std::thread::sleep(Duration::from_millis(80));
            }
            Err(error) => panic!("host never answered after reconnect: {error}"),
        }
    };
    assert_eq!(
        described["environmentId"],
        engine.store().environment_id.as_str()
    );
    stop.store(true, Ordering::SeqCst);
    engine.close();
}

#[test]
fn host_restart_and_client_reconnect_without_restarting_the_desktop() {
    let temp = tempfile::tempdir().unwrap();
    let (home, engine, public_key, machine_id) = host_fixture(temp.path());
    let relay = FakeRelay::start(&machine_id, MACHINE_TOKEN, USER_TOKEN);
    enrolled_host(&home, &machine_id, MACHINE_TOKEN, &relay.api_base());
    let rpc = Rpc::new(engine.clone());
    let stop = start_host_relay(&home, rpc.clone());
    assert!(wait_until(Duration::from_secs(5), || {
        relay.state.host_connections.load(Ordering::SeqCst) > 0
    }));
    let connections = desktop(&relay, &machine_id, &public_key);
    let machine = connections.list().unwrap().pop().unwrap();
    connections
        .request(&machine.id, "environment.describe", json!({}))
        .unwrap();
    // Host goes away: the next request reports unreachable and drops the link.
    stop.store(true, Ordering::SeqCst);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let error = loop {
        match connections.request(&machine.id, "projects.list", json!({})) {
            Ok(_) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Ok(value) => panic!("host answered after stop: {value}"),
            Err(error) => break error,
        }
    };
    assert!(native_code_core::remote::unreachable(&error), "{error}");
    // The old host loop leaves the relay before a new one starts.
    assert!(wait_until(Duration::from_secs(5), || {
        relay.state.host_connections.load(Ordering::SeqCst) == 0
    }));
    // A new host process (same enrollment) comes back on the relay.
    let stop2 = start_host_relay(&home, rpc);
    assert!(wait_until(Duration::from_secs(5), || {
        relay.state.host_connections.load(Ordering::SeqCst) > 0
    }));
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        match connections.request(&machine.id, "projects.list", json!({})) {
            Ok(value) => {
                assert_eq!(value, json!([]));
                break;
            }
            Err(error) if std::time::Instant::now() < deadline => {
                let _ = error;
                std::thread::sleep(Duration::from_millis(80));
            }
            Err(error) => panic!("host never answered after restart: {error}"),
        }
    }
    stop2.store(true, Ordering::SeqCst);
    engine.close();
}

#[test]
fn concurrent_requests_share_one_tunnel_and_match_their_ids() {
    let temp = tempfile::tempdir().unwrap();
    let (home, engine, public_key, machine_id) = host_fixture(temp.path());
    let relay = FakeRelay::start(&machine_id, MACHINE_TOKEN, USER_TOKEN);
    enrolled_host(&home, &machine_id, MACHINE_TOKEN, &relay.api_base());
    let stop = start_host_relay(&home, Rpc::new(engine.clone()));
    assert!(wait_until(Duration::from_secs(5), || {
        relay.state.host_connections.load(Ordering::SeqCst) > 0
    }));
    let connections = desktop(&relay, &machine_id, &public_key);
    let machine = connections.list().unwrap().pop().unwrap();
    connections
        .request(&machine.id, "environment.describe", json!({}))
        .unwrap();
    let workers: Vec<_> = (0..8)
        .map(|_| {
            let connections = connections.clone();
            let id = machine.id.clone();
            std::thread::spawn(move || {
                for _ in 0..5 {
                    let described = connections
                        .request(&id, "environment.describe", json!({}))
                        .unwrap();
                    assert!(described["environmentId"].is_string());
                    let projects = connections
                        .request(&id, "projects.list", json!({}))
                        .unwrap();
                    assert_eq!(projects, json!([]));
                }
            })
        })
        .collect();
    for worker in workers {
        worker.join().unwrap();
    }
    // Only one client socket was needed for all concurrent calls.
    assert_eq!(relay.state.client_connections.load(Ordering::SeqCst), 1);
    stop.store(true, Ordering::SeqCst);
    engine.close();
}

#[test]
fn relay_status_and_unlink_cli_surface() {
    let temp = tempfile::tempdir().unwrap();
    let home = Home {
        root: temp.path().join("host"),
        bots: temp.path().join("Bots"),
        executable: PathBuf::from(env!("CARGO_BIN_EXE_native-code-host")),
    };
    native_code_host::home::private_dir(&home.root).unwrap();
    let key = native_code_host::relay::key_command(&home, false).unwrap();
    let public_key = key["publicKey"].as_str().unwrap().to_owned();
    let machine_id = "11111111-2222-4333-8444-555555555555";
    let token = "A".repeat(43);
    let enrolled = native_code_host::relay::enroll_command(
        &home,
        machine_id,
        &token,
        Some("https://relay.example.test"),
    )
    .unwrap();
    assert_eq!(enrolled["publicKey"], public_key);
    let status = native_code_host::relay::status_command(&home).unwrap();
    assert_eq!(status["enrolled"], true);
    assert_eq!(status["running"], false);
    assert!(!status.to_string().contains(&token));
    let unlinked = native_code_host::relay::unlink_command(&home).unwrap();
    assert_eq!(unlinked["unlinked"], true);
    assert_eq!(
        native_code_host::relay::status_command(&home).unwrap()["enrolled"],
        false
    );
}
