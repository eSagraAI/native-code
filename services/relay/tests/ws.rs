mod common;

use axum::Router;
use chrono::Utc;
use common::*;
use futures_util::{SinkExt, StreamExt};
use native_code_cloud_protocol::{
    ClientFrame, ClientSession, HostFrame, HostKeypair, HostSession, Request, Response,
};
use nativecode_relay::store::{hash_machine_token, NewMachine, Store};
use nativecode_relay::{router, AppState, Limits, MemoryStore};
use serde_json::Value;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};
use uuid::Uuid;

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

const ALICE: &str = "alice-access-token";
const BOB: &str = "bob-access-token";
const HOST_TOKEN: &str = "host-machine-token-for-tests";

fn state_for(store: Arc<MemoryStore>) -> AppState {
    state_with_limits(store, Limits::default())
}

fn state_with_limits(store: Arc<MemoryStore>, limits: Limits) -> AppState {
    AppState::with_limits(
        store,
        Arc::new(StaticVerifier::new(&[(ALICE, "alice"), (BOB, "bob")])),
        limits,
    )
}

async fn add_machine(store: &MemoryStore, owner_sub: &str, name: &str, token: &str) -> Uuid {
    store
        .create_machine(NewMachine {
            owner_sub: owner_sub.to_string(),
            name: name.to_string(),
            platform: "macos".to_string(),
            arch: "arm64".to_string(),
            host_version: "0.9.5".to_string(),
            public_key: PUBLIC_KEY.to_string(),
            token_hash: hash_machine_token(token),
            created_at: Utc::now(),
        })
        .await
        .expect("create machine")
        .id
}

struct Server {
    addr: SocketAddr,
    app: Router,
    handle: tokio::task::JoinHandle<()>,
}

impl Server {
    async fn start(state: AppState) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = router(state);
        let serving = app
            .clone()
            .into_make_service_with_connect_info::<SocketAddr>();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, serving).await;
        });
        Self { addr, app, handle }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

async fn connect(
    server: &Server,
    path: &str,
    token: Option<&str>,
) -> Result<Ws, tungstenite::Error> {
    let url = format!("ws://{}{path}", server.addr);
    let mut request = url.as_str().into_client_request().unwrap();
    if let Some(token) = token {
        request.headers_mut().insert(
            "authorization",
            format!("Bearer {token}").parse().expect("header value"),
        );
    }
    connect_async(request).await.map(|(socket, _)| socket)
}

fn http_status(error: tungstenite::Error) -> u16 {
    match error {
        tungstenite::Error::Http(response) => response.status().as_u16(),
        other => panic!("expected HTTP error, got {other:?}"),
    }
}

async fn wait_machine(app: &Router, token: &str, id: Uuid, online: bool) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        let reply = send(app, with_bearer(get("/v1/machines"), token)).await;
        let body = reply.json();
        if let Some(machine) = body["machines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|machine| machine["id"] == id.to_string())
        {
            let seen = !machine["last_seen_at"].is_null();
            if machine["online"] == online && (!online || seen) {
                return machine.clone();
            }
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("machine {id} did not reach online={online}: {body}");
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn next_message(ws: &mut Ws) -> Message {
    match tokio::time::timeout(Duration::from_secs(5), ws.next()).await {
        Ok(Some(Ok(message))) => message,
        Ok(Some(Err(error))) => panic!("websocket error: {error}"),
        Ok(None) => panic!("websocket stream ended"),
        Err(_) => panic!("timed out waiting for a websocket message"),
    }
}

async fn recv_text(ws: &mut Ws) -> String {
    loop {
        match next_message(ws).await {
            Message::Text(text) => return text.to_string(),
            Message::Ping(_) | Message::Pong(_) => {}
            other => panic!("expected text frame, got {other:?}"),
        }
    }
}

async fn recv_binary(ws: &mut Ws) -> Vec<u8> {
    loop {
        match next_message(ws).await {
            Message::Binary(bytes) => return bytes.to_vec(),
            Message::Ping(_) | Message::Pong(_) => {}
            other => panic!("expected binary frame, got {other:?}"),
        }
    }
}

async fn recv_close(ws: &mut Ws) -> (u16, String) {
    loop {
        match next_message(ws).await {
            Message::Close(Some(frame)) => {
                return (u16::from(frame.code), frame.reason.to_string());
            }
            Message::Close(None) => return (1005, String::new()),
            Message::Ping(_) | Message::Pong(_) => {}
            Message::Text(_) | Message::Binary(_) => continue,
            other => panic!("unexpected message while waiting for close: {other:?}"),
        }
    }
}

async fn send_text(ws: &mut Ws, text: &str) {
    ws.send(Message::text(text.to_string()))
        .await
        .expect("send text");
}

async fn send_binary(ws: &mut Ws, bytes: &[u8]) {
    ws.send(Message::Binary(bytes.to_vec().into()))
        .await
        .expect("send binary");
}

fn client_path(machine: Uuid) -> String {
    format!("/v1/relay/client?machine={machine}")
}

#[tokio::test]
async fn host_and_desktop_exchange_e2e_frames_and_opaque_frames() {
    let store = Arc::new(MemoryStore::new());
    let machine = add_machine(&store, "alice", "MacBook", HOST_TOKEN).await;
    let server = Server::start(state_for(store.clone())).await;

    let mut host = connect(&server, "/v1/relay/machine", Some(HOST_TOKEN))
        .await
        .unwrap();
    let listed = wait_machine(&server.app, ALICE, machine, true).await;
    assert!(listed["last_seen_at"].is_string());

    let machine_id = machine.to_string();
    let mut desktop = connect(&server, &client_path(machine), Some(ALICE))
        .await
        .unwrap();

    // Full end-to-end tunnel negotiated through the opaque relay.
    let keys = HostKeypair::generate();
    let pinned = keys.public_key();
    let (hello, mut client_session) = ClientSession::start(&pinned, &machine_id).unwrap();
    send_text(&mut desktop, &hello).await;
    let received_hello = recv_text(&mut host).await;
    assert_eq!(received_hello, hello);

    let (welcome, mut host_session) =
        HostSession::accept(&keys, &machine_id, &received_hello).unwrap();
    send_text(&mut host, &welcome).await;
    let received_welcome = recv_text(&mut desktop).await;
    assert_eq!(received_welcome, welcome);
    assert_eq!(
        client_session.open_frame(&received_welcome).unwrap(),
        ClientFrame::Welcome
    );

    let request = Request::post("/rpc", br#"{"method":"describe"}"#.to_vec());
    let outgoing = client_session.seal_request(&request).unwrap();
    send_text(&mut desktop, &outgoing.frame).await;
    let forwarded = recv_text(&mut host).await;
    assert_eq!(forwarded, outgoing.frame);

    let HostFrame::Request {
        id,
        request: opened,
    } = host_session.open_frame(&forwarded).unwrap()
    else {
        panic!("expected a request");
    };
    assert_eq!(id, outgoing.id);
    assert_eq!(opened.method, "POST");
    assert_eq!(opened.path, "/rpc");
    assert_eq!(opened.body, br#"{"method":"describe"}"#);

    let reply = host_session
        .seal_response(
            &id,
            &Response::new(
                200,
                vec![("content-type".into(), "application/json".into())],
                br#"{"ok":true}"#.to_vec(),
            ),
        )
        .unwrap();
    send_text(&mut host, &reply).await;
    let forwarded = recv_text(&mut desktop).await;
    assert_eq!(forwarded, reply);

    let ClientFrame::Response {
        id: response_id,
        response,
    } = client_session.open_frame(&forwarded).unwrap()
    else {
        panic!("expected a response");
    };
    assert_eq!(response_id, outgoing.id);
    assert_eq!(response.status, 200);
    assert_eq!(
        response.headers,
        vec![("content-type".to_string(), "application/json".to_string())]
    );
    assert_eq!(response.body, br#"{"ok":true}"#);

    // Frames the relay must forward untouched without parsing them.
    send_text(&mut desktop, "opaque text frame").await;
    assert_eq!(recv_text(&mut host).await, "opaque text frame");
    send_binary(&mut desktop, &[0, 1, 2, 255]).await;
    assert_eq!(recv_binary(&mut host).await, vec![0, 1, 2, 255]);
    send_binary(&mut host, &[9, 8, 7]).await;
    assert_eq!(recv_binary(&mut desktop).await, vec![9, 8, 7]);
    send_text(&mut host, "raw text from host").await;
    assert_eq!(recv_text(&mut desktop).await, "raw text from host");

    // The desktop closes; the host socket stays open for the next client.
    desktop.close(None).await.unwrap();
    drop(desktop);
    let mut desktop2 = connect(&server, &client_path(machine), Some(ALICE))
        .await
        .unwrap();
    send_text(&mut desktop2, "hello from the next desktop").await;
    assert_eq!(recv_text(&mut host).await, "hello from the next desktop");

    drop(desktop2);
    drop(host);
    wait_machine(&server.app, ALICE, machine, false).await;
}

#[tokio::test]
async fn second_client_replaces_first_and_host_stays_open() {
    let store = Arc::new(MemoryStore::new());
    let machine = add_machine(&store, "alice", "MacBook", HOST_TOKEN).await;
    let server = Server::start(state_for(store.clone())).await;

    let mut host = connect(&server, "/v1/relay/machine", Some(HOST_TOKEN))
        .await
        .unwrap();
    wait_machine(&server.app, ALICE, machine, true).await;

    let mut first = connect(&server, &client_path(machine), Some(ALICE))
        .await
        .unwrap();
    send_text(&mut first, "from first").await;
    assert_eq!(recv_text(&mut host).await, "from first");

    let mut second = connect(&server, &client_path(machine), Some(ALICE))
        .await
        .unwrap();
    let (code, reason) = recv_close(&mut first).await;
    assert_eq!(code, 4001);
    assert!(reason.contains("replaced"), "reason: {reason:?}");

    // The host remained connected and is now paired with the second client.
    send_text(&mut second, "from second").await;
    assert_eq!(recv_text(&mut host).await, "from second");
    send_text(&mut host, "to second").await;
    assert_eq!(recv_text(&mut second).await, "to second");

    // Closing the second client still leaves the host waiting for another.
    second.close(None).await.unwrap();
    drop(second);
    let mut third = connect(&server, &client_path(machine), Some(ALICE))
        .await
        .unwrap();
    send_text(&mut third, "from third").await;
    assert_eq!(recv_text(&mut host).await, "from third");

    drop(third);
    drop(host);
    wait_machine(&server.app, ALICE, machine, false).await;
}

#[tokio::test]
async fn machine_disconnect_closes_client_and_marks_offline() {
    let store = Arc::new(MemoryStore::new());
    let machine = add_machine(&store, "alice", "MacBook", HOST_TOKEN).await;
    let server = Server::start(state_for(store.clone())).await;

    let mut host = connect(&server, "/v1/relay/machine", Some(HOST_TOKEN))
        .await
        .unwrap();
    wait_machine(&server.app, ALICE, machine, true).await;
    let mut desktop = connect(&server, &client_path(machine), Some(ALICE))
        .await
        .unwrap();
    send_text(&mut desktop, "ping host").await;
    assert_eq!(recv_text(&mut host).await, "ping host");

    // The host socket drops: the client is closed with 4004 and the machine
    // goes offline.
    host.close(None).await.unwrap();
    drop(host);
    let (code, reason) = recv_close(&mut desktop).await;
    assert_eq!(code, 4004);
    assert!(reason.contains("offline"), "reason: {reason:?}");
    let listed = wait_machine(&server.app, ALICE, machine, false).await;
    assert!(listed["last_seen_at"].is_string());

    // An offline machine rejects the desktop before the upgrade.
    let error = connect(&server, &client_path(machine), Some(ALICE))
        .await
        .unwrap_err();
    assert_eq!(http_status(error), 503);
    let _ = desktop;

    // Reconnecting the host with the same token works and the bridge resumes.
    let mut host2 = connect(&server, "/v1/relay/machine", Some(HOST_TOKEN))
        .await
        .unwrap();
    wait_machine(&server.app, ALICE, machine, true).await;
    let mut desktop2 = connect(&server, &client_path(machine), Some(ALICE))
        .await
        .unwrap();
    send_text(&mut desktop2, "back again").await;
    assert_eq!(recv_text(&mut host2).await, "back again");
    drop(desktop2);
    drop(host2);
}

#[tokio::test]
async fn deleting_machine_closes_both_sockets_and_revokes_host_token() {
    let store = Arc::new(MemoryStore::new());
    let machine = add_machine(&store, "alice", "MacBook", HOST_TOKEN).await;
    let server = Server::start(state_for(store.clone())).await;

    let mut host = connect(&server, "/v1/relay/machine", Some(HOST_TOKEN))
        .await
        .unwrap();
    wait_machine(&server.app, ALICE, machine, true).await;
    let mut desktop = connect(&server, &client_path(machine), Some(ALICE))
        .await
        .unwrap();
    send_text(&mut desktop, "before delete").await;
    assert_eq!(recv_text(&mut host).await, "before delete");

    let response = send(
        &server.app,
        with_bearer(delete(&format!("/v1/machines/{machine}")), ALICE),
    )
    .await;
    assert_eq!(response.status, 204);

    let (host_code, host_reason) = recv_close(&mut host).await;
    let (client_code, client_reason) = recv_close(&mut desktop).await;
    assert_eq!(host_code, 4003);
    assert_eq!(client_code, 4003);
    assert!(host_reason.contains("deleted"));
    assert!(client_reason.contains("deleted"));

    let list = send(&server.app, with_bearer(get("/v1/machines"), ALICE)).await;
    assert_eq!(list.json()["machines"].as_array().unwrap().len(), 0);

    // The deleted machine's token no longer authenticates the host endpoint.
    let revoked = connect(&server, "/v1/relay/machine", Some(HOST_TOKEN))
        .await
        .unwrap_err();
    assert_eq!(http_status(revoked), 401);
    let gone = connect(&server, &client_path(machine), Some(ALICE))
        .await
        .unwrap_err();
    assert_eq!(http_status(gone), 404);
    let _ = store.list_machines("alice").await.unwrap();
}

#[tokio::test]
async fn websocket_endpoints_authenticate_and_check_ownership() {
    let store = Arc::new(MemoryStore::new());
    let machine = add_machine(&store, "alice", "MacBook", HOST_TOKEN).await;
    let server = Server::start(state_for(store.clone())).await;

    assert_eq!(
        http_status(
            connect(&server, "/v1/relay/machine", None)
                .await
                .unwrap_err()
        ),
        401
    );
    assert_eq!(
        http_status(
            connect(&server, "/v1/relay/machine", Some("wrong-host-token"))
                .await
                .unwrap_err()
        ),
        401
    );
    assert_eq!(
        http_status(
            connect(&server, "/v1/relay/machine", Some("Basic dXNlcjpwYXNz"))
                .await
                .unwrap_err()
        ),
        401
    );
    assert_eq!(
        http_status(
            connect(&server, &client_path(machine), Some(ALICE))
                .await
                .unwrap_err()
        ),
        503
    );
    assert_eq!(
        http_status(
            connect(&server, &client_path(machine), Some(BOB))
                .await
                .unwrap_err()
        ),
        403
    );
    assert_eq!(
        http_status(
            connect(&server, &client_path(Uuid::new_v4()), Some(ALICE))
                .await
                .unwrap_err()
        ),
        404
    );
    assert_eq!(
        http_status(
            connect(&server, &client_path(machine), None)
                .await
                .unwrap_err()
        ),
        401
    );
    assert_eq!(
        http_status(
            connect(&server, "/v1/relay/client?machine=nope", Some(ALICE))
                .await
                .unwrap_err()
        ),
        400
    );
    assert_eq!(
        http_status(
            connect(&server, "/v1/relay/client", Some(ALICE))
                .await
                .unwrap_err()
        ),
        400
    );

    // Even when the host is online, another account cannot pair with it.
    let mut host = connect(&server, "/v1/relay/machine", Some(HOST_TOKEN))
        .await
        .unwrap();
    wait_machine(&server.app, ALICE, machine, true).await;
    assert_eq!(
        http_status(
            connect(&server, &client_path(machine), Some(BOB))
                .await
                .unwrap_err()
        ),
        403
    );
    let mut desktop = connect(&server, &client_path(machine), Some(ALICE))
        .await
        .unwrap();
    send_text(&mut desktop, "alice only").await;
    assert_eq!(recv_text(&mut host).await, "alice only");
    drop(desktop);
    drop(host);
}

#[tokio::test]
async fn frame_rate_socket_quota_closes_offender_with_1008_and_reconnect_resets_socket_bucket() {
    let store = Arc::new(MemoryStore::new());
    let machine = add_machine(&store, "alice", "MacBook", HOST_TOKEN).await;
    let limits = Limits {
        frames_per_socket: 3,
        frames_per_account: 100,
        ..Limits::default()
    };
    let server = Server::start(state_with_limits(store.clone(), limits)).await;
    let mut host = connect(&server, "/v1/relay/machine", Some(HOST_TOKEN))
        .await
        .unwrap();
    wait_machine(&server.app, ALICE, machine, true).await;
    let mut desktop = connect(&server, &client_path(machine), Some(ALICE))
        .await
        .unwrap();

    // Protocol/control pings are not forwarded data frames and do not count.
    for _ in 0..3 {
        desktop
            .send(Message::Ping(Vec::new().into()))
            .await
            .unwrap();
    }

    for index in 0..3 {
        let text = format!("data-{index}");
        send_text(&mut desktop, &text).await;
        assert_eq!(recv_text(&mut host).await, text);
    }
    let _ = desktop.send(Message::text("over-quota".to_string())).await;
    let (code, reason) = recv_close(&mut desktop).await;
    assert_eq!(code, 1008);
    assert!(reason.contains("rate"), "reason: {reason:?}");

    // The offending socket closed, the host stays open and a reconnected
    // desktop gets a fresh per-socket bucket (account quota still has room).
    let mut desktop2 = connect(&server, &client_path(machine), Some(ALICE))
        .await
        .unwrap();
    send_text(&mut desktop2, "after-reconnect").await;
    assert_eq!(recv_text(&mut host).await, "after-reconnect");
    drop(desktop2);
    drop(host);
}

#[tokio::test]
async fn frame_rate_account_quota_persists_across_reconnects_and_recovers() {
    let store = Arc::new(MemoryStore::new());
    let machine = add_machine(&store, "alice", "MacBook", HOST_TOKEN).await;
    let limits = Limits {
        frames_per_socket: 100,
        frames_per_account: 3,
        window: Duration::from_millis(300),
        ..Limits::default()
    };
    let server = Server::start(state_with_limits(store.clone(), limits)).await;
    let mut host = connect(&server, "/v1/relay/machine", Some(HOST_TOKEN))
        .await
        .unwrap();
    wait_machine(&server.app, ALICE, machine, true).await;
    let mut desktop = connect(&server, &client_path(machine), Some(ALICE))
        .await
        .unwrap();
    for index in 0..3 {
        let text = format!("data-{index}");
        send_text(&mut desktop, &text).await;
        assert_eq!(recv_text(&mut host).await, text);
    }
    let _ = desktop.send(Message::text("over-quota".to_string())).await;
    let (code, reason) = recv_close(&mut desktop).await;
    assert_eq!(code, 1008);
    assert!(reason.contains("rate"), "reason: {reason:?}");

    // Reconnecting cannot bypass the account quota: the shared bucket is full.
    let mut desktop2 = connect(&server, &client_path(machine), Some(ALICE))
        .await
        .unwrap();
    let _ = desktop2
        .send(Message::text("still-over-quota".to_string()))
        .await;
    let (code, reason) = recv_close(&mut desktop2).await;
    assert_eq!(code, 1008);
    assert!(reason.contains("rate"), "reason: {reason:?}");
    wait_machine(&server.app, ALICE, machine, true).await;

    // The quota is temporary: after the window frames flow again.
    tokio::time::sleep(Duration::from_millis(400)).await;
    let mut desktop3 = connect(&server, &client_path(machine), Some(ALICE))
        .await
        .unwrap();
    send_text(&mut desktop3, "recovered").await;
    assert_eq!(recv_text(&mut host).await, "recovered");
    drop(desktop3);
    drop(host);
}

#[tokio::test]
async fn host_frame_quota_violation_closes_host_with_1008_and_drops_pairing() {
    let store = Arc::new(MemoryStore::new());
    let machine = add_machine(&store, "alice", "MacBook", HOST_TOKEN).await;
    let limits = Limits {
        frames_per_socket: 2,
        frames_per_account: 100,
        ..Limits::default()
    };
    let server = Server::start(state_with_limits(store.clone(), limits)).await;
    let mut host = connect(&server, "/v1/relay/machine", Some(HOST_TOKEN))
        .await
        .unwrap();
    wait_machine(&server.app, ALICE, machine, true).await;
    let mut desktop = connect(&server, &client_path(machine), Some(ALICE))
        .await
        .unwrap();
    for index in 0..2 {
        let text = format!("host-{index}");
        send_text(&mut host, &text).await;
        assert_eq!(recv_text(&mut desktop).await, text);
    }
    let _ = host.send(Message::text("over-quota".to_string())).await;
    let (host_code, host_reason) = recv_close(&mut host).await;
    assert_eq!(host_code, 1008);
    assert!(host_reason.contains("rate"), "reason: {host_reason:?}");
    // The paired desktop is closed with 4004 like a slow-peer overflow.
    let (client_code, client_reason) = recv_close(&mut desktop).await;
    assert_eq!(client_code, 4004);
    assert!(
        client_reason.contains("offline"),
        "reason: {client_reason:?}"
    );
    wait_machine(&server.app, ALICE, machine, false).await;
}

#[tokio::test]
async fn realistic_chunked_traffic_and_concurrent_rpc_fit_default_limits() {
    let store = Arc::new(MemoryStore::new());
    let machine = add_machine(&store, "alice", "MacBook", HOST_TOKEN).await;
    let server = Server::start(state_for(store.clone())).await;
    let mut host = connect(&server, "/v1/relay/machine", Some(HOST_TOKEN))
        .await
        .unwrap();
    wait_machine(&server.app, ALICE, machine, true).await;
    let mut desktop = connect(&server, &client_path(machine), Some(ALICE))
        .await
        .unwrap();

    let keys = HostKeypair::generate();
    let pinned = keys.public_key();
    let machine_id = machine.to_string();
    let (hello, mut client_session) = ClientSession::start(&pinned, &machine_id).unwrap();
    send_text(&mut desktop, &hello).await;
    let received_hello = recv_text(&mut host).await;
    let (welcome, mut host_session) =
        HostSession::accept(&keys, &machine_id, &received_hello).unwrap();
    send_text(&mut host, &welcome).await;
    let received_welcome = recv_text(&mut desktop).await;
    assert!(matches!(
        client_session.open_frame(&received_welcome).unwrap(),
        ClientFrame::Welcome
    ));

    // Chunked attachment-like upload: many binary data frames desktop -> host.
    let chunk = vec![0x5au8; 4096];
    for _ in 0..128 {
        send_binary(&mut desktop, &chunk).await;
        assert_eq!(recv_binary(&mut host).await.len(), chunk.len());
    }

    // Concurrent RPC: 4 sealed requests in flight per round, matching the
    // documented 4-frame outbound queue, for 16 total requests.
    for round in 0..4 {
        let mut sent = Vec::new();
        for slot in 0..4 {
            let index = round * 4 + slot;
            let request = Request::post("/rpc", format!(r#"{{"index":{index}}}"#).into_bytes());
            let outgoing = client_session.seal_request(&request).unwrap();
            send_text(&mut desktop, &outgoing.frame).await;
            sent.push(outgoing);
        }
        let mut ids = Vec::new();
        for outgoing in &sent {
            let forwarded = recv_text(&mut host).await;
            assert_eq!(forwarded, outgoing.frame);
            let HostFrame::Request { id, request } = host_session.open_frame(&forwarded).unwrap()
            else {
                panic!("expected a request");
            };
            assert_eq!(request.path, "/rpc");
            ids.push(id);
        }
        for id in &ids {
            let reply = host_session
                .seal_response(
                    id,
                    &Response::new(200, Vec::new(), br#"{"ok":true}"#.to_vec()),
                )
                .unwrap();
            send_text(&mut host, &reply).await;
        }
        for _ in &ids {
            let forwarded = recv_text(&mut desktop).await;
            let ClientFrame::Response { response, .. } =
                client_session.open_frame(&forwarded).unwrap()
            else {
                panic!("expected a response");
            };
            assert_eq!(response.status, 200);
            assert_eq!(response.body, br#"{"ok":true}"#);
        }
    }
    drop(desktop);
    drop(host);
}
