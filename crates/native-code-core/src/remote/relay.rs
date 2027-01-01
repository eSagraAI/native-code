//! Desktop transport over the self-hosted relay: a WebSocket to
//! `/v1/relay/client?machine=<uuid>` carrying the E2E tunnel from
//! `native-code-cloud-protocol`. The relay never sees plaintext RPC bodies.
use crate::cloud::CloudAccounts;
use crate::cloud::{EnrolledRelayMachine, RegisterRelayMachine, RelayMachine};
use futures_util::{SinkExt, StreamExt};
use native_code_cloud_protocol::{
    ClientFrame, ClientSession, HostPublicKey, ProtocolError, Request, Response, BYE_FRAME,
    MAX_FRAME_BYTES, PING_FRAME, PONG_FRAME,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::mpsc as async_mpsc;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Error as WsError;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use zeroize::Zeroizing;

const UNREACHABLE: &str = "Machine is unreachable.";
const NO_ANSWER: &str = "The host request did not complete. Retry to confirm its result.";

/// How a machine is paired through the relay: the relay's machine UUID and the
/// host's pinned X25519 public key (base64url, unpadded). The machine token
/// never reaches the desktop.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RelayBinding {
    pub machine_id: String,
    pub public_key: String,
}

/// Where the relay transport gets the account's user JWT, the API base and
/// the machine registry calls. Implemented by [`crate::cloud::CloudAccounts`];
/// tests inject a fake.
pub trait RelayAuth: Send + Sync {
    fn api_base(&self) -> String;
    fn access_token(&self) -> Result<Option<Zeroizing<String>>, String>;
    fn register_machine(
        &self,
        fields: &RegisterRelayMachine<'_>,
    ) -> Result<EnrolledRelayMachine, String>;
    fn list_machines(&self) -> Result<Vec<RelayMachine>, String>;
    fn delete_machine(&self, id: &str) -> Result<(), String>;
}

impl RelayAuth for crate::cloud::CloudAccounts {
    fn api_base(&self) -> String {
        CloudAccounts::api_base(self).to_owned()
    }

    fn access_token(&self) -> Result<Option<Zeroizing<String>>, String> {
        CloudAccounts::access_token(self)
    }

    fn register_machine(
        &self,
        fields: &RegisterRelayMachine<'_>,
    ) -> Result<EnrolledRelayMachine, String> {
        CloudAccounts::relay_register_machine(self, fields)
    }

    fn list_machines(&self) -> Result<Vec<RelayMachine>, String> {
        CloudAccounts::relay_list_machines(self)
    }

    fn delete_machine(&self, id: &str) -> Result<(), String> {
        CloudAccounts::relay_delete_machine(self, id)
    }
}

/// Tunables for relay connections (tests use short values).
#[derive(Clone, Debug)]
pub struct RelayTiming {
    pub connect: Duration,
    pub welcome: Duration,
    pub ping: Duration,
    pub backoff_base: Duration,
    pub backoff_max: Duration,
}

impl Default for RelayTiming {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(10),
            welcome: Duration::from_secs(10),
            ping: Duration::from_secs(25),
            backoff_base: Duration::from_secs(1),
            backoff_max: Duration::from_secs(30),
        }
    }
}

struct Pending {
    deadline: tokio::time::Instant,
    reply: mpsc::Sender<Result<Value, String>>,
}

enum Command {
    Request {
        body: Vec<u8>,
        timeout: Duration,
        reply: mpsc::Sender<Result<Value, String>>,
    },
    Shutdown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Try again after the backoff (offline, transport hiccup, relay restart).
    Retryable,
    /// Do not reconnect by ourselves: the caller must reset the link.
    Terminal,
    /// The worker was asked to stop.
    Stop,
}

struct End {
    message: String,
    kind: Kind,
}

impl End {
    fn retry(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            kind: Kind::Retryable,
        }
    }

    fn terminal(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            kind: Kind::Terminal,
        }
    }
}

/// One persistent relay connection per machine, owned by a worker thread that
/// multiplexes requests over a single E2E session and reconnects lazily.
pub struct RelayLink {
    commands: Mutex<Option<async_mpsc::UnboundedSender<Command>>>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl std::fmt::Debug for RelayLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RelayLink").finish_non_exhaustive()
    }
}

impl RelayLink {
    pub fn start(
        api_base: String,
        machine_id: String,
        public_key: String,
        auth: Arc<dyn RelayAuth>,
        timing: RelayTiming,
    ) -> Arc<Self> {
        let (sender, receiver) = async_mpsc::unbounded_channel();
        let link = Arc::new(Self {
            commands: Mutex::new(Some(sender)),
            thread: Mutex::new(None),
        });
        let worker = Worker {
            api_base,
            machine_id,
            public_key,
            auth,
            timing,
        };
        if let Ok(handle) = std::thread::Builder::new()
            .name("nc-relay-client".into())
            .spawn(move || worker.run(receiver))
        {
            *link.thread.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
        }
        link
    }

    /// Sends one JSON RPC request body and waits for the host's `result`.
    pub fn request(&self, body: Vec<u8>, timeout: Duration) -> Result<Value, String> {
        let (reply, receiver) = mpsc::channel();
        let sender = self
            .commands
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or_else(|| format!("{UNREACHABLE} The relay connection is closed."))?;
        sender
            .send(Command::Request {
                body,
                timeout,
                reply,
            })
            .map_err(|_| format!("{UNREACHABLE} The relay connection is closed."))?;
        receiver
            .recv_timeout(timeout + Duration::from_secs(5))
            .map_err(|_| NO_ANSWER.to_string())?
    }

    pub fn shutdown(&self) {
        if let Some(sender) = self
            .commands
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = sender.send(Command::Shutdown);
        }
    }
}

impl Drop for RelayLink {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct Worker {
    api_base: String,
    machine_id: String,
    public_key: String,
    auth: Arc<dyn RelayAuth>,
    timing: RelayTiming,
}

type WsStream = WebSocketStream<MaybeTlsStream<TcpStream>>;

fn ws_url(api_base: &str, machine_id: &str) -> Result<url::Url, String> {
    let mut url =
        url::Url::parse(api_base.trim()).map_err(|_| "The relay URL is invalid.".to_string())?;
    let scheme = match url.scheme() {
        "https" => "wss",
        "http" => "ws",
        _ => return Err("The relay URL must use https or http.".into()),
    };
    url.set_scheme(scheme)
        .map_err(|_| "The relay URL is invalid.".to_string())?;
    url.set_path("/v1/relay/client");
    url.set_query(Some(&format!("machine={machine_id}")));
    Ok(url)
}

fn status_end(status: u16, body: &[u8]) -> End {
    let code = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|value| {
            value
                .get("error")
                .and_then(Value::as_str)
                .map(str::to_owned)
        });
    match (status, code.as_deref()) {
        (503, Some("machine_offline")) => {
            End::retry(format!("{UNREACHABLE} The machine is offline."))
        }
        (503, Some("auth_unavailable")) => {
            End::retry("The relay is temporarily unavailable. Try again shortly.")
        }
        (401, _) => End::retry("The account service rejected this session. Sign in again."),
        (403, _) => End::terminal("This account does not own this machine."),
        (404, _) => End::terminal("The machine is no longer registered on the relay."),
        (429, _) => End::retry("Too many relay connections. Close another window and try again."),
        _ => End::retry(format!(
            "The relay rejected the connection (HTTP {status})."
        )),
    }
}

fn connect_end(error: WsError) -> End {
    if let WsError::Http(response) = &error {
        let status = response.status().as_u16();
        let body = response.body().as_deref().unwrap_or_default();
        return status_end(status, body);
    }
    End::retry(format!("{UNREACHABLE} Cannot reach the relay."))
}

fn close_end(code: u16) -> End {
    match code {
        4001 => End::terminal("Another Native Code window connected to this machine."),
        4004 => End::retry(format!("{UNREACHABLE} The machine is offline.")),
        4003 => End::terminal(
            "This machine was removed from the relay. Register it again to reconnect.",
        ),
        1009 => End::terminal("The relay rejected a frame that was too large."),
        1013 => End::retry(format!("{UNREACHABLE} The relay is busy. Try again.")),
        1001 => End::retry(format!("{UNREACHABLE} The relay restarted the connection.")),
        _ => End::retry(format!("{UNREACHABLE} The relay closed the connection.")),
    }
}

fn protocol_end(error: ProtocolError) -> End {
    match error {
        ProtocolError::Integrity => {
            End::terminal("The machine failed verification: its pinned key does not match.")
        }
        other => End::retry(format!("{UNREACHABLE} The tunnel failed: {other}")),
    }
}

fn parse_response(response: &Response) -> Result<Value, String> {
    let value: Value =
        serde_json::from_slice(&response.body).map_err(|_| "Invalid host response")?;
    if let Some(error) = value.get("error").and_then(Value::as_str) {
        return Err(format!("Host rejected request: {error}"));
    }
    if response.status != 200 {
        return Err(format!("Host returned HTTP {}", response.status));
    }
    value
        .get("result")
        .cloned()
        .ok_or_else(|| "Invalid host response".into())
}

fn backoff(timing: &RelayTiming, failures: u32) -> Duration {
    let exponent = failures.saturating_sub(1).min(10);
    timing
        .backoff_base
        .saturating_mul(1u32 << exponent)
        .min(timing.backoff_max)
}

impl Worker {
    fn run(self, mut receiver: async_mpsc::UnboundedReceiver<Command>) {
        let runtime = match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(runtime) => runtime,
            Err(_) => {
                let message = format!("{UNREACHABLE} The relay transport could not start.");
                while let Ok(command) = receiver.try_recv() {
                    if let Command::Request { reply, .. } = command {
                        let _ = reply.send(Err(message.clone()));
                    }
                }
                return;
            }
        };
        runtime.block_on(async move {
            let mut failures: u32 = 0;
            let mut retry_after = tokio::time::Instant::now();
            let mut last_error = format!("{UNREACHABLE} The relay connection is not ready.");
            let mut dead: Option<String> = None;
            loop {
                let Some(command) = receiver.recv().await else {
                    break;
                };
                let Command::Request {
                    body,
                    timeout,
                    reply,
                } = command
                else {
                    break;
                };
                if let Some(error) = &dead {
                    let _ = reply.send(Err(error.clone()));
                    continue;
                }
                if tokio::time::Instant::now() < retry_after {
                    let _ = reply.send(Err(last_error.clone()));
                    continue;
                }
                let (ws, mut session, ping) = match self.connect().await {
                    Ok(connected) => {
                        failures = 0;
                        connected
                    }
                    Err(end) => {
                        let _ = reply.send(Err(end.message.clone()));
                        last_error = end.message;
                        match end.kind {
                            Kind::Retryable => {
                                failures = failures.saturating_add(1);
                                retry_after =
                                    tokio::time::Instant::now() + backoff(&self.timing, failures);
                            }
                            Kind::Terminal => dead = Some(last_error.clone()),
                            Kind::Stop => break,
                        }
                        continue;
                    }
                };
                let end = self
                    .connected(
                        ws,
                        &mut session,
                        ping,
                        vec![(body, timeout, reply)],
                        &mut receiver,
                    )
                    .await;
                match end.kind {
                    Kind::Stop => break,
                    Kind::Terminal => dead = Some(end.message),
                    Kind::Retryable => {
                        last_error = end.message;
                        failures = failures.saturating_add(1);
                        retry_after = tokio::time::Instant::now() + backoff(&self.timing, failures);
                    }
                }
            }
        });
    }

    async fn connect(&self) -> Result<(WsStream, ClientSession, tokio::time::Interval), End> {
        let token = match self.auth.access_token() {
            Ok(Some(token)) => token,
            Ok(None) => {
                return Err(End::retry(
                    "Machine is unreachable. Sign in to Settings → Account to use the relay.",
                ));
            }
            Err(error) => return Err(End::retry(error)),
        };
        let pinned = HostPublicKey::from_base64url(&self.public_key).map_err(|_| {
            End::terminal("The machine's pinned key is invalid. Register it again.")
        })?;
        let (hello, mut session) =
            ClientSession::start(&pinned, &self.machine_id).map_err(protocol_end)?;
        let url = ws_url(&self.api_base, &self.machine_id).map_err(End::terminal)?;
        let mut request = {
            use tokio_tungstenite::tungstenite::client::IntoClientRequest;
            url.as_str()
                .into_client_request()
                .map_err(|_| End::terminal("The relay URL is invalid."))?
        };
        let authorization = format!("Bearer {}", token.as_str());
        request.headers_mut().insert(
            "Authorization",
            authorization
                .parse()
                .map_err(|_| End::retry("The account token is invalid. Sign in again."))?,
        );
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_FRAME_BYTES))
            .max_frame_size(Some(MAX_FRAME_BYTES));
        let connector = if url.scheme() == "wss" {
            let tls = native_tls::TlsConnector::builder()
                .build()
                .map_err(|_| End::terminal("The system TLS stack is unavailable."))?;
            Some(tokio_tungstenite::Connector::NativeTls(tls))
        } else {
            None
        };
        let connected = tokio::time::timeout(
            self.timing.connect,
            tokio_tungstenite::connect_async_tls_with_config(
                request,
                Some(config),
                true,
                connector,
            ),
        )
        .await;
        let (mut ws, _) = match connected {
            Ok(Ok(connected)) => connected,
            Ok(Err(error)) => return Err(connect_end(error)),
            Err(_) => return Err(End::retry(format!("{UNREACHABLE} Cannot reach the relay."))),
        };
        if let Err(error) = ws.send(WsMessage::text(hello)).await {
            return Err(connect_end(error));
        }
        let deadline = tokio::time::Instant::now() + self.timing.welcome;
        loop {
            let next = tokio::time::timeout_at(deadline, ws.next()).await;
            let message = match next {
                Ok(Some(Ok(message))) => message,
                Ok(Some(Err(error))) => return Err(connect_end(error)),
                Ok(None) => {
                    return Err(End::retry(format!(
                        "{UNREACHABLE} The relay closed the connection."
                    )));
                }
                Err(_) => {
                    return Err(End::retry(format!(
                        "{UNREACHABLE} The machine did not answer the handshake."
                    )));
                }
            };
            match message {
                WsMessage::Text(text) => match session.open_frame(text.as_str()) {
                    Ok(ClientFrame::Welcome) => break,
                    Ok(ClientFrame::Ignored) => continue,
                    Ok(_) => {
                        return Err(End::retry(format!(
                            "{UNREACHABLE} Unexpected frame during handshake."
                        )));
                    }
                    Err(error) => return Err(protocol_end(error)),
                },
                WsMessage::Close(frame) => {
                    let code = frame.map_or(1006, |frame| u16::from(frame.code));
                    return Err(close_end(code));
                }
                _ => continue,
            }
        }
        let mut ping = tokio::time::interval(self.timing.ping);
        ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        ping.tick().await;
        Ok((ws, session, ping))
    }

    async fn connected(
        &self,
        ws: WsStream,
        session: &mut ClientSession,
        mut ping: tokio::time::Interval,
        initial: Vec<(Vec<u8>, Duration, mpsc::Sender<Result<Value, String>>)>,
        receiver: &mut async_mpsc::UnboundedReceiver<Command>,
    ) -> End {
        let (mut sink, mut stream) = ws.split();
        let mut pending: HashMap<String, Pending> = HashMap::new();
        for (body, timeout, reply) in initial {
            if let Err(message) =
                send_request(session, &mut sink, &mut pending, body, timeout, reply).await
            {
                let end = End::retry(message);
                fail_pending(&mut pending, &end.message);
                return end;
            }
        }
        loop {
            let next_deadline = pending.values().map(|pending| pending.deadline).min();
            enum Event {
                Command(Option<Command>),
                Message(Option<Result<WsMessage, WsError>>),
                Deadline,
                Ping,
            }
            let event = tokio::select! {
                command = receiver.recv() => Event::Command(command),
                message = stream.next() => Event::Message(message),
                _ = async {
                    match next_deadline {
                        Some(deadline) => tokio::time::sleep_until(deadline).await,
                        None => std::future::pending::<()>().await,
                    }
                } => Event::Deadline,
                _ = ping.tick() => Event::Ping,
            };
            match event {
                Event::Command(None) | Event::Command(Some(Command::Shutdown)) => {
                    let _ = sink.send(WsMessage::text(BYE_FRAME)).await;
                    let end = End {
                        message: format!("{UNREACHABLE} The relay connection is closed."),
                        kind: Kind::Stop,
                    };
                    fail_pending(&mut pending, &end.message);
                    return end;
                }
                Event::Command(Some(Command::Request {
                    body,
                    timeout,
                    reply,
                })) => {
                    if let Err(message) =
                        send_request(session, &mut sink, &mut pending, body, timeout, reply).await
                    {
                        let end = End::retry(message);
                        fail_pending(&mut pending, &end.message);
                        return end;
                    }
                }
                Event::Message(None) => {
                    let end = End::retry(format!("{UNREACHABLE} The relay connection dropped."));
                    fail_pending(&mut pending, &end.message);
                    return end;
                }
                Event::Message(Some(Err(error))) => {
                    let end = match error {
                        WsError::ConnectionClosed => {
                            End::retry(format!("{UNREACHABLE} The relay connection closed."))
                        }
                        other => match connect_end(other) {
                            End {
                                kind: Kind::Terminal,
                                ..
                            } => End::retry(format!("{UNREACHABLE} The relay connection failed.")),
                            end => end,
                        },
                    };
                    fail_pending(&mut pending, &end.message);
                    return end;
                }
                Event::Message(Some(Ok(message))) => match message {
                    WsMessage::Text(text) => match session.open_frame(text.as_str()) {
                        Ok(ClientFrame::Response { id, response }) => {
                            if let Some(pending) = pending.remove(&id) {
                                let _ = pending.reply.send(parse_response(&response));
                            }
                        }
                        Ok(ClientFrame::Ping) => {
                            let _ = sink.send(WsMessage::text(PONG_FRAME)).await;
                        }
                        Ok(ClientFrame::Pong)
                        | Ok(ClientFrame::Welcome)
                        | Ok(ClientFrame::Ignored) => {}
                        Ok(ClientFrame::Bye) => {
                            let end =
                                End::retry(format!("{UNREACHABLE} The machine closed the tunnel."));
                            fail_pending(&mut pending, &end.message);
                            return end;
                        }
                        Err(error) => {
                            let end = protocol_end(error);
                            fail_pending(&mut pending, &end.message);
                            return end;
                        }
                    },
                    WsMessage::Close(frame) => {
                        let code = frame.map_or(1006, |frame| u16::from(frame.code));
                        let end = close_end(code);
                        fail_pending(&mut pending, &end.message);
                        return end;
                    }
                    WsMessage::Ping(_) | WsMessage::Pong(_) | WsMessage::Binary(_) => {}
                    WsMessage::Frame(_) => {}
                },
                Event::Deadline => {
                    let now = tokio::time::Instant::now();
                    let expired: Vec<String> = pending
                        .iter()
                        .filter(|(_, pending)| pending.deadline <= now)
                        .map(|(id, _)| id.clone())
                        .collect();
                    for id in expired {
                        if let Some(pending) = pending.remove(&id) {
                            let _ = pending.reply.send(Err(NO_ANSWER.to_string()));
                        }
                    }
                }
                Event::Ping => {
                    if sink.send(WsMessage::text(PING_FRAME)).await.is_err() {
                        let end =
                            End::retry(format!("{UNREACHABLE} The relay connection dropped."));
                        fail_pending(&mut pending, &end.message);
                        return end;
                    }
                }
            }
        }
    }
}

async fn send_request<S>(
    session: &mut ClientSession,
    sink: &mut S,
    pending: &mut HashMap<String, Pending>,
    body: Vec<u8>,
    timeout: Duration,
    reply: mpsc::Sender<Result<Value, String>>,
) -> Result<(), String>
where
    S: futures_util::Sink<WsMessage, Error = WsError> + Unpin,
{
    let outgoing = match session.seal_request(&Request::post("/rpc", body)) {
        Ok(outgoing) => outgoing,
        Err(error) => {
            let _ = reply.send(Err(format!("Host rejected request: {error}")));
            return Ok(());
        }
    };
    if let Err(error) = sink.send(WsMessage::text(outgoing.frame)).await {
        let _ = reply.send(Err(error.to_string()));
        return Err(format!("{UNREACHABLE} The relay connection dropped."));
    }
    pending.insert(
        outgoing.id,
        Pending {
            deadline: tokio::time::Instant::now() + timeout,
            reply,
        },
    );
    Ok(())
}

fn fail_pending(pending: &mut HashMap<String, Pending>, message: &str) {
    for (_, pending) in pending.drain() {
        let _ = pending.reply.send(Err(message.to_string()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relay_urls_map_https_to_wss_and_carry_the_machine_query() {
        let url = ws_url("https://relay.example.test", "machine-1").unwrap();
        assert_eq!(
            url.as_str(),
            "wss://relay.example.test/v1/relay/client?machine=machine-1"
        );
        let url = ws_url("http://127.0.0.1:8080/", "machine-2").unwrap();
        assert_eq!(
            url.as_str(),
            "ws://127.0.0.1:8080/v1/relay/client?machine=machine-2"
        );
        assert!(ws_url("ftp://relay.example.test", "m").is_err());
        assert!(ws_url("not a url", "m").is_err());
    }

    #[test]
    fn relay_close_codes_map_to_actionable_messages() {
        assert_eq!(close_end(4004).kind, Kind::Retryable);
        assert!(close_end(4004).message.contains("offline"));
        assert!(unreachable_error(&close_end(4004).message));
        assert_eq!(close_end(4003).kind, Kind::Terminal);
        assert_eq!(close_end(4001).kind, Kind::Terminal);
        assert!(close_end(4001)
            .message
            .contains("Another Native Code window"));
        assert_eq!(close_end(1013).kind, Kind::Retryable);
        assert_eq!(close_end(1001).kind, Kind::Retryable);
        assert_eq!(close_end(1009).kind, Kind::Terminal);
        assert_eq!(close_end(1006).kind, Kind::Retryable);
    }

    #[test]
    fn relay_http_errors_are_classified_for_the_account_and_machine() {
        let offline = status_end(503, br#"{"error":"machine_offline","message":"x"}"#);
        assert_eq!(offline.kind, Kind::Retryable);
        assert!(unreachable_error(&offline.message));
        let unauthorized = status_end(401, br#"{"error":"unauthorized"}"#);
        assert_eq!(unauthorized.kind, Kind::Retryable);
        assert!(unauthorized.message.contains("Sign in again"));
        let forbidden = status_end(403, br#"{"error":"forbidden"}"#);
        assert_eq!(forbidden.kind, Kind::Terminal);
        let missing = status_end(404, br#"{"error":"not_found"}"#);
        assert_eq!(missing.kind, Kind::Terminal);
        assert!(missing.message.contains("no longer registered"));
        let busy = status_end(429, br#"{"error":"too_many_connections"}"#);
        assert_eq!(busy.kind, Kind::Retryable);
        let auth_down = status_end(503, br#"{"error":"auth_unavailable"}"#);
        assert_eq!(auth_down.kind, Kind::Retryable);
        assert!(auth_down.message.contains("temporarily unavailable"));
    }

    #[test]
    fn relay_pinned_key_mismatch_is_terminal() {
        let end = protocol_end(ProtocolError::Integrity);
        assert_eq!(end.kind, Kind::Terminal);
        assert!(end.message.contains("pinned key"));
        let end = protocol_end(ProtocolError::Malformed("frame"));
        assert_eq!(end.kind, Kind::Retryable);
    }

    #[test]
    fn relay_backoff_is_exponential_and_capped() {
        let timing = RelayTiming {
            backoff_base: Duration::from_secs(1),
            backoff_max: Duration::from_secs(10),
            ..RelayTiming::default()
        };
        assert_eq!(backoff(&timing, 1), Duration::from_secs(1));
        assert_eq!(backoff(&timing, 2), Duration::from_secs(2));
        assert_eq!(backoff(&timing, 3), Duration::from_secs(4));
        assert_eq!(backoff(&timing, 4), Duration::from_secs(8));
        assert_eq!(backoff(&timing, 5), Duration::from_secs(10));
        assert_eq!(backoff(&timing, 40), Duration::from_secs(10));
    }

    #[test]
    fn relay_host_responses_map_to_results_and_errors() {
        let ok = Response::new(200, Vec::new(), br#"{"result":{"ok":true}}"#.to_vec());
        assert_eq!(parse_response(&ok).unwrap(), serde_json::json!({"ok":true}));
        let rejected = Response::new(400, Vec::new(), br#"{"error":"Invalid request"}"#.to_vec());
        assert_eq!(
            parse_response(&rejected).unwrap_err(),
            "Host rejected request: Invalid request"
        );
        let status = Response::new(500, Vec::new(), b"{}".to_vec());
        assert_eq!(
            parse_response(&status).unwrap_err(),
            "Host returned HTTP 500"
        );
        let garbage = Response::new(200, Vec::new(), b"not json".to_vec());
        assert_eq!(
            parse_response(&garbage).unwrap_err(),
            "Invalid host response"
        );
        let empty = Response::new(200, Vec::new(), b"{}".to_vec());
        assert_eq!(parse_response(&empty).unwrap_err(), "Invalid host response");
    }

    fn unreachable_error(message: &str) -> bool {
        message.starts_with("Machine is unreachable.")
    }
}
