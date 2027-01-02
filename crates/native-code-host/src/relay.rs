//! Host side of the self-hosted relay: enrollment storage and a WebSocket
//! client that answers E2E tunnel requests with the same RPC handler as the
//! loopback HTTP server. The machine token and decrypted bodies are never
//! logged.
use crate::{
    home::{Home, write_private},
    http::handle_rpc,
    log,
    rpc::Rpc,
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use futures_util::{SinkExt, StreamExt};
use native_code_cloud_protocol::{
    BYE_FRAME, HostFrame, HostKeypair, HostSession, MAX_FRAME_BYTES, PONG_FRAME, Request, Response,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use zeroize::Zeroizing;

/// Default relay base URL; `NATIVE_CODE_RELAY_URL` overrides it.
pub const DEFAULT_RELAY_URL: &str = "https://relay.nativecode.zeryn.pro";
pub const ENV_RELAY_URL: &str = "NATIVE_CODE_RELAY_URL";

/// What `relay enroll` stores in `relay.json`. `machine_token` is a secret and
/// never appears in `Debug` output or logs.
#[derive(Clone, Serialize, Deserialize)]
struct StoredEnrollment {
    #[serde(rename = "machineId")]
    machine_id: String,
    #[serde(rename = "machineToken")]
    machine_token: Zeroizing<String>,
    /// Base64url (unpadded) static X25519 secret.
    #[serde(rename = "secretKey")]
    secret_key: Zeroizing<String>,
    #[serde(rename = "publicKey")]
    public_key: String,
    #[serde(rename = "relayUrl")]
    relay_url: String,
    #[serde(rename = "enrolledAt")]
    enrolled_at: u64,
}

impl std::fmt::Debug for StoredEnrollment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredEnrollment")
            .field("machine_id", &self.machine_id)
            .field("machine_token", &"••••")
            .field("public_key", &self.public_key)
            .field("relay_url", &self.relay_url)
            .finish_non_exhaustive()
    }
}

/// The host's static relay keypair, stored separately from the enrollment so
/// the public key can be registered before the machine token exists.
#[derive(Clone, Serialize, Deserialize)]
struct StoredKey {
    #[serde(rename = "secretKey")]
    secret_key: Zeroizing<String>,
    #[serde(rename = "publicKey")]
    public_key: String,
}

fn key_path(home: &Home) -> std::path::PathBuf {
    home.root.join("relay-key.json")
}

fn read_key(home: &Home) -> Result<Option<HostKeypair>, String> {
    let path = key_path(home);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Cannot read {}: {error}", path.display())),
    };
    let stored: StoredKey = serde_json::from_slice(&bytes).map_err(|_| {
        "The relay key file is invalid; run native-code-host relay key again".to_string()
    })?;
    let raw = URL_SAFE_NO_PAD
        .decode(stored.secret_key.as_bytes())
        .map_err(|_| "The relay key file is invalid".to_string())?;
    let raw: [u8; 32] = raw
        .try_into()
        .map_err(|_| "The relay key file is invalid".to_string())?;
    let pair = HostKeypair::from_secret_bytes(raw);
    if pair.public_key().to_base64url() != stored.public_key {
        return Err(
            "The relay key file is inconsistent; run native-code-host relay key again".into(),
        );
    }
    Ok(Some(pair))
}

fn ensure_key(home: &Home, rotate: bool) -> Result<HostKeypair, String> {
    if !rotate && let Some(pair) = read_key(home)? {
        return Ok(pair);
    }
    let pair = HostKeypair::generate();
    let stored = StoredKey {
        secret_key: Zeroizing::new(URL_SAFE_NO_PAD.encode(*pair.secret_bytes())),
        public_key: pair.public_key().to_base64url(),
    };
    write_private(
        &key_path(home),
        serde_json::to_vec(&stored)
            .map_err(|_| "Cannot encode the relay key".to_string())?
            .as_slice(),
    )?;
    Ok(pair)
}

/// Prints the host's relay public key (generating the keypair on first use).
/// The desktop registers this key with `POST /v1/machines`.
pub fn key_command(home: &Home, rotate: bool) -> Result<Value, String> {
    let pair = ensure_key(home, rotate)?;
    Ok(json!({
        "publicKey": pair.public_key().to_base64url(),
        "algorithm": "x25519",
    }))
}

/// Whether the host has a stored relay enrollment.
pub fn enrolled(home: &Home) -> bool {
    read_enrollment(home).ok().flatten().is_some()
}

/// Default relay URL from the environment or the hosted deployment.
pub fn default_relay_url() -> String {
    std::env::var(ENV_RELAY_URL)
        .ok()
        .map(|value| value.trim().trim_end_matches('/').to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| DEFAULT_RELAY_URL.to_owned())
}

/// Stores the enrollment produced by `POST /v1/machines` on the desktop.
pub fn enroll_command(
    home: &Home,
    machine_id: &str,
    token: &str,
    relay_url: Option<&str>,
) -> Result<Value, String> {
    let machine_id = machine_id.trim();
    if uuid::Uuid::parse_str(machine_id).is_err() {
        return Err("--id must be the machine UUID shown by the desktop".into());
    }
    let token = token.trim();
    if token.len() != 43
        || !token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    {
        return Err("--token is not a valid machine token".into());
    }
    let pair = read_key(home)?.ok_or(
        "No relay key yet. Run `native-code-host relay key`, register that public key in the desktop, then enroll.",
    )?;
    let relay_url = relay_url
        .map(|url| url.trim().trim_end_matches('/').to_owned())
        .filter(|url| !url.is_empty())
        .unwrap_or_else(default_relay_url);
    let parsed = url::Url::parse(&relay_url).map_err(|_| "The relay URL is invalid".to_string())?;
    if !matches!(parsed.scheme(), "https" | "http") {
        return Err("The relay URL must use https or http".into());
    }
    let stored = StoredEnrollment {
        machine_id: machine_id.to_owned(),
        machine_token: Zeroizing::new(token.to_owned()),
        secret_key: Zeroizing::new(URL_SAFE_NO_PAD.encode(*pair.secret_bytes())),
        public_key: pair.public_key().to_base64url(),
        relay_url,
        enrolled_at: native_code_core::time::now_ms(),
    };
    write_private(
        &home.relay(),
        serde_json::to_vec(&stored)
            .map_err(|_| "Cannot encode the relay enrollment".to_string())?
            .as_slice(),
    )?;
    Ok(json!({
        "enrolled": true,
        "machineId": stored.machine_id,
        "publicKey": stored.public_key,
        "relayUrl": stored.relay_url,
    }))
}

/// Removes the enrollment (and the keypair that went with it). The relay keeps
/// the machine row until the desktop deletes it.
pub fn unlink_command(home: &Home) -> Result<Value, String> {
    let existed = match std::fs::remove_file(home.relay()) {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(format!("Cannot remove the relay enrollment: {error}")),
    };
    let _ = std::fs::remove_file(key_path(home));
    Ok(json!({"unlinked": existed}))
}

/// What `relay status` shows: never the token or the secret key.
pub fn status_command(home: &Home) -> Result<Value, String> {
    let Some(enrollment) = read_enrollment(home)? else {
        return Ok(json!({"enrolled": false, "running": false}));
    };
    let running = read_running_relay(home).unwrap_or(false);
    Ok(json!({
        "enrolled": true,
        "running": running,
        "machineId": enrollment.machine_id,
        "publicKey": enrollment.public_key,
        "relayUrl": enrollment.relay_url,
    }))
}

fn read_enrollment(home: &Home) -> Result<Option<StoredEnrollment>, String> {
    let path = home.relay();
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Cannot read {}: {error}", path.display())),
    };
    let stored: StoredEnrollment = serde_json::from_slice(&bytes).map_err(|_| {
        "The relay enrollment file is invalid; enroll the machine again".to_string()
    })?;
    Ok(Some(stored))
}

fn running_marker(home: &Home) -> std::path::PathBuf {
    home.root.join("relay.running")
}

/// A live relay loop holds the lock on its marker; a crash releases it even
/// if the file and its PID survive (Windows reuses PIDs quickly).
fn read_running_relay(home: &Home) -> Option<bool> {
    let marker = running_marker(home);
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&marker)
        .ok()?;
    match file.try_lock() {
        Ok(()) => None,
        Err(_) => Some(true),
    }
}

fn enrollment_session(home: &Home) -> Result<Option<(StoredEnrollment, HostKeypair)>, String> {
    let Some(enrollment) = read_enrollment(home)? else {
        return Ok(None);
    };
    let raw = URL_SAFE_NO_PAD
        .decode(enrollment.secret_key.as_bytes())
        .map_err(|_| "The relay enrollment key is invalid; enroll the machine again".to_string())?;
    let raw: [u8; 32] = raw
        .try_into()
        .map_err(|_| "The relay enrollment key is invalid; enroll the machine again".to_string())?;
    let pair = HostKeypair::from_secret_bytes(raw);
    if pair.public_key().to_base64url() != enrollment.public_key {
        return Err(
            "The relay enrollment key does not match its public key; enroll the machine again"
                .into(),
        );
    }
    Ok(Some((enrollment, pair)))
}

fn ws_url(relay_url: &str) -> Result<url::Url, String> {
    let mut url =
        url::Url::parse(relay_url.trim()).map_err(|_| "The relay URL is invalid".to_string())?;
    let scheme = match url.scheme() {
        "https" => "wss",
        "http" => "ws",
        _ => return Err("The relay URL must use https or http".into()),
    };
    url.set_scheme(scheme)
        .map_err(|_| "The relay URL is invalid".to_string())?;
    url.set_path("/v1/relay/machine");
    url.set_query(None);
    Ok(url)
}

/// Runs the relay connection loop until `stop` is set. Returns a user-facing
/// error only when the enrollment is unusable or the relay rejected it
/// permanently; transient failures reconnect with exponential backoff.
pub fn serve(home: &Home, rpc: Rpc, stop: Arc<AtomicBool>) -> Result<(), String> {
    let Some((enrollment, pair)) = enrollment_session(home)? else {
        return Err(
            "No relay enrollment. Run native-code-host relay enroll --id ID --token TOKEN first."
                .into(),
        );
    };
    let marker = crate::home::private_file(&running_marker(home))?;
    marker
        .try_lock()
        .map_err(|_| "A relay loop is already running for this host".to_string())?;
    {
        use std::io::Write;
        let _ = marker.set_len(0);
        let mut writer = &marker;
        let _ = writer.write_all(std::process::id().to_string().as_bytes());
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("Cannot start the relay runtime: {error}"))?;
    let rpc = Arc::new(rpc);
    let result = runtime.block_on(async move { run_loop(&enrollment, &pair, rpc, stop).await });
    drop(marker);
    let _ = std::fs::remove_file(running_marker(home));
    result
}

async fn run_loop(
    enrollment: &StoredEnrollment,
    pair: &HostKeypair,
    rpc: Arc<Rpc>,
    stop: Arc<AtomicBool>,
) -> Result<(), String> {
    let device = rpc.engine.store().relay_device("Relay desktop")?;
    let url = ws_url(&enrollment.relay_url)?;
    let mut failures: u32 = 0;
    let mut retry_after = tokio::time::Instant::now();
    while !stop.load(Ordering::Acquire) {
        if tokio::time::Instant::now() < retry_after {
            tokio::time::sleep(Duration::from_millis(200)).await;
            continue;
        }
        match connect_once(&url, enrollment, pair, &rpc, &device, &stop).await {
            Ok(()) => {
                failures = 0;
            }
            Err(Outcome::Terminal(message)) => return Err(message),
            Err(Outcome::Stopped) => break,
            Err(Outcome::Retry(message)) => {
                failures = failures.saturating_add(1);
                let delay = backoff(failures);
                log::write(&format!(
                    "Relay connection lost ({message}); retrying in {} s",
                    delay.as_secs()
                ));
                retry_after = tokio::time::Instant::now() + delay;
            }
        }
    }
    Ok(())
}

fn backoff(failures: u32) -> Duration {
    let exponent = failures.saturating_sub(1).min(5);
    (Duration::from_secs(1) * (1u32 << exponent)).min(Duration::from_secs(30))
}

enum Outcome {
    Retry(String),
    Terminal(String),
    Stopped,
}

async fn connect_once(
    url: &url::Url,
    enrollment: &StoredEnrollment,
    pair: &HostKeypair,
    rpc: &Arc<Rpc>,
    device: &str,
    stop: &Arc<AtomicBool>,
) -> Result<(), Outcome> {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let mut request = url
        .as_str()
        .into_client_request()
        .map_err(|_| Outcome::Terminal("The relay URL is invalid".into()))?;
    let authorization = format!("Bearer {}", enrollment.machine_token.as_str());
    request.headers_mut().insert(
        "Authorization",
        authorization
            .parse()
            .map_err(|_| Outcome::Terminal("The machine token is invalid".into()))?,
    );
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_FRAME_BYTES))
        .max_frame_size(Some(MAX_FRAME_BYTES));
    let connector = if url.scheme() == "wss" {
        let tls = native_tls::TlsConnector::builder()
            .build()
            .map_err(|_| Outcome::Terminal("The system TLS stack is unavailable".into()))?;
        Some(tokio_tungstenite::Connector::NativeTls(tls))
    } else {
        None
    };
    let connected = tokio::time::timeout(
        Duration::from_secs(15),
        tokio_tungstenite::connect_async_tls_with_config(request, Some(config), true, connector),
    )
    .await;
    let (mut ws, _) = match connected {
        Ok(Ok(connected)) => connected,
        Ok(Err(error)) => return Err(connect_outcome(error)),
        Err(_) => return Err(Outcome::Retry("cannot reach the relay".into())),
    };
    log::write(&format!(
        "Connected to the relay for machine {}",
        enrollment.machine_id
    ));
    let (responses_tx, mut responses_rx) = mpsc::unbounded_channel::<(String, Response)>();
    let mut session: Option<HostSession> = None;
    let mut ping = tokio::time::interval(Duration::from_secs(25));
    ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    ping.tick().await;
    loop {
        if stop.load(Ordering::Acquire) {
            if session.is_some() {
                let _ = ws.send(Message::text(BYE_FRAME)).await;
            }
            let _ = ws.close(None).await;
            return Err(Outcome::Stopped);
        }
        tokio::select! {
            _ = async {
                while !stop.load(Ordering::Acquire) {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            } => {
                if session.is_some() {
                    let _ = ws.send(Message::text(BYE_FRAME)).await;
                }
                let _ = ws.close(None).await;
                return Err(Outcome::Stopped);
            }
            incoming = ws.next() => {
                let Some(message) = incoming else {
                    return Err(Outcome::Retry("the relay closed the connection".into()));
                };
                let message = match message {
                    Ok(message) => message,
                    Err(error) => return Err(connect_outcome(error)),
                };
                match message {
                    Message::Text(text) => {
                        handle_text(
                            text.as_str(),
                            pair,
                            &enrollment.machine_id,
                            rpc,
                            device,
                            &responses_tx,
                            &mut session,
                            &mut ws,
                        ).await?;
                    }
                    Message::Ping(payload) => {
                        if ws.send(Message::Pong(payload)).await.is_err() {
                            return Err(Outcome::Retry("the relay connection dropped".into()));
                        }
                    }
                    Message::Pong(_) | Message::Binary(_) | Message::Frame(_) => {}
                    Message::Close(frame) => {
                        let code = frame.map_or(1006, |frame| u16::from(frame.code));
                        return Err(close_outcome(code));
                    }
                }
            }
            Some((id, response)) = responses_rx.recv() => {
                let Some(active) = session.as_mut() else {
                    continue;
                };
                match active.seal_response(&id, &response) {
                    Ok(frame) => {
                        if ws.send(Message::text(frame)).await.is_err() {
                            return Err(Outcome::Retry("the relay connection dropped".into()));
                        }
                    }
                    Err(_) => {
                        // The request was retired by a reconnect or a protocol error.
                    }
                }
            }
            _ = ping.tick() => {
                if ws.send(Message::Ping(Default::default())).await.is_err() {
                    return Err(Outcome::Retry("the relay connection dropped".into()));
                }
            }
        }
    }
}

fn connect_outcome(error: tokio_tungstenite::tungstenite::Error) -> Outcome {
    use tokio_tungstenite::tungstenite::Error as WsError;
    if let WsError::Http(response) = &error {
        let status = response.status().as_u16();
        return match status {
            401 => Outcome::Terminal(
                "The relay rejected the machine token. Enroll the machine again.".into(),
            ),
            403 | 404 => {
                Outcome::Terminal("The machine is no longer registered on the relay.".into())
            }
            429 => Outcome::Retry("too many relay connections".into()),
            503 => Outcome::Retry("the relay is unavailable".into()),
            other => Outcome::Retry(format!("the relay returned HTTP {other}")),
        };
    }
    Outcome::Retry("cannot reach the relay".into())
}

fn close_outcome(code: u16) -> Outcome {
    match code {
        4002 => Outcome::Terminal(
            "Another host connected with the same machine token; this host stopped serving the relay.".into(),
        ),
        4003 => Outcome::Terminal("This machine was removed from the relay.".into()),
        1009 => Outcome::Retry("a frame was too large".into()),
        1013 => Outcome::Retry("the relay is busy".into()),
        1001 => Outcome::Retry("the relay restarted".into()),
        _ => Outcome::Retry("the relay closed the connection".into()),
    }
}

async fn handle_text<S>(
    text: &str,
    pair: &HostKeypair,
    machine_id: &str,
    rpc: &Arc<Rpc>,
    device: &str,
    responses: &mpsc::UnboundedSender<(String, Response)>,
    session: &mut Option<HostSession>,
    ws: &mut tokio_tungstenite::WebSocketStream<S>,
) -> Result<(), Outcome>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    // A new desktop connection starts a new E2E session with a fresh `hello`,
    // even if the previous client went away without a protocol `bye`.
    if is_hello(text) {
        let (welcome, accepted) = HostSession::accept(pair, machine_id, text)
            .map_err(|_| Outcome::Retry("a malformed handshake arrived".into()))?;
        *session = Some(accepted);
        if ws.send(Message::text(welcome)).await.is_err() {
            return Err(Outcome::Retry("the relay connection dropped".into()));
        }
        return Ok(());
    }
    let Some(active) = session.as_mut() else {
        // Control frames before the handshake are ignored by the protocol.
        return Ok(());
    };
    match active.open_frame(text) {
        Ok(HostFrame::Request { id, request }) => {
            let rpc = rpc.clone();
            let device = device.to_owned();
            let responses = responses.clone();
            tokio::task::spawn_blocking(move || {
                let response = answer(&rpc, &device, &request);
                let _ = responses.send((id, response));
            });
            Ok(())
        }
        Ok(HostFrame::Ping) => {
            if ws.send(Message::text(PONG_FRAME)).await.is_err() {
                return Err(Outcome::Retry("the relay connection dropped".into()));
            }
            Ok(())
        }
        Ok(HostFrame::Pong) => Ok(()),
        Ok(HostFrame::Bye) => {
            *session = None;
            Ok(())
        }
        Err(_) => Err(Outcome::Retry("the tunnel failed authentication".into())),
    }
}

fn is_hello(text: &str) -> bool {
    serde_json::from_str::<Value>(text)
        .ok()
        .and_then(|value| value.get("type").and_then(Value::as_str).map(str::to_owned))
        .is_some_and(|kind| kind == "hello")
}

fn answer(rpc: &Rpc, device: &str, request: &Request) -> Response {
    if request.method != "POST" {
        return json_response(405, json!({"error":"Method not allowed"}));
    }
    if request.path != "/rpc" {
        return json_response(404, json!({"error":"Unsupported request origin or route"}));
    }
    let body: Value = match serde_json::from_slice(&request.body) {
        Ok(body) => body,
        Err(_) => return json_response(400, json!({"error":"Invalid request"})),
    };
    let (status, reply) = handle_rpc(rpc, device, &body);
    json_response(status, reply)
}

fn json_response(status: u16, value: Value) -> Response {
    Response::new(
        status,
        vec![
            ("Content-Type".into(), "application/json".into()),
            ("Cache-Control".into(), "no-store".into()),
            ("X-Content-Type-Options".into(), "nosniff".into()),
        ],
        value.to_string().into_bytes(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_home(dir: &std::path::Path) -> Home {
        Home {
            root: dir.join("host"),
            bots: dir.join("Bots"),
            executable: std::path::PathBuf::from("native-code-host"),
        }
    }

    #[test]
    fn running_marker_is_a_lock_not_a_pid_probe() {
        let dir = tempfile::tempdir().unwrap();
        let home = test_home(dir.path());
        crate::home::private_dir(&home.root).unwrap();
        assert_eq!(read_running_relay(&home), None);
        let marker = crate::home::private_file(&running_marker(&home)).unwrap();
        marker.try_lock().unwrap();
        assert_eq!(read_running_relay(&home), Some(true));
        drop(marker);
        assert_eq!(read_running_relay(&home), None);
    }

    #[test]
    fn enrollment_stores_secrets_privately_and_status_never_shows_them() {
        let dir = tempfile::tempdir().unwrap();
        let home = test_home(dir.path());
        crate::home::private_dir(&home.root).unwrap();
        let key = key_command(&home, false).unwrap();
        let public = key["publicKey"].as_str().unwrap().to_owned();
        assert_eq!(public.len(), 43);
        // Re-running without --rotate keeps the same key.
        assert_eq!(
            key_command(&home, false).unwrap()["publicKey"]
                .as_str()
                .unwrap(),
            public
        );
        let machine_id = "11111111-2222-4333-8444-555555555555";
        let token = "A".repeat(43);
        let enrolled = enroll_command(
            &home,
            machine_id,
            &token,
            Some("https://relay.example.test"),
        )
        .unwrap();
        assert_eq!(enrolled["machineId"], machine_id);
        assert_eq!(enrolled["publicKey"], public);
        assert_eq!(enrolled["relayUrl"], "https://relay.example.test");
        let status = status_command(&home).unwrap();
        assert_eq!(status["enrolled"], true);
        assert_eq!(status["machineId"], machine_id);
        assert_eq!(status["relayUrl"], "https://relay.example.test");
        let status_text = status.to_string();
        assert!(!status_text.contains(&token));
        let file_text = std::fs::read_to_string(home.relay()).unwrap();
        assert!(file_text.contains(&token));
        let stored: StoredEnrollment = serde_json::from_str(&file_text).unwrap();
        let debug = format!("{stored:?}");
        assert!(!debug.contains(&token));
        assert!(debug.contains("••••"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(home.relay())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
            let key_mode = std::fs::metadata(key_path(&home))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(key_mode, 0o600);
        }
        // Rotating the key changes it for future registrations; an existing
        // enrollment keeps the keypair it was created with.
        let rotated = key_command(&home, true).unwrap()["publicKey"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_ne!(rotated, public);
        let (_, enrolled_pair) = enrollment_session(&home).unwrap().unwrap();
        assert_eq!(enrolled_pair.public_key().to_base64url(), public);
        let unlinked = unlink_command(&home).unwrap();
        assert_eq!(unlinked["unlinked"], true);
        assert_eq!(status_command(&home).unwrap()["enrolled"], false);
        assert_eq!(unlink_command(&home).unwrap()["unlinked"], false);
    }

    #[test]
    fn enrollment_rejects_invalid_ids_and_tokens_before_writing() {
        let dir = tempfile::tempdir().unwrap();
        let home = test_home(dir.path());
        crate::home::private_dir(&home.root).unwrap();
        key_command(&home, false).unwrap();
        let id = "11111111-2222-4333-8444-555555555555";
        let token = "A".repeat(43);
        assert!(enroll_command(&home, "not-a-uuid", &token, None).is_err());
        assert!(enroll_command(&home, id, "short", None).is_err());
        assert!(enroll_command(&home, id, &"A".repeat(44), None).is_err());
        assert!(enroll_command(&home, id, &"!".repeat(43), None).is_err());
        assert!(enroll_command(&home, id, &token, Some("ftp://relay.example.test")).is_err());
        assert!(!home.relay().exists());
    }

    #[test]
    fn enrollment_requires_a_generated_key_first() {
        let dir = tempfile::tempdir().unwrap();
        let home = test_home(dir.path());
        crate::home::private_dir(&home.root).unwrap();
        let id = "11111111-2222-4333-8444-555555555555";
        let token = "A".repeat(43);
        let error = enroll_command(&home, id, &token, None).unwrap_err();
        assert!(error.contains("relay key"), "{error}");
        assert!(!home.relay().exists());
    }

    #[test]
    fn relay_url_uses_ws_scheme_and_machine_path() {
        assert_eq!(
            ws_url("https://relay.nativecode.zeryn.pro")
                .unwrap()
                .as_str(),
            "wss://relay.nativecode.zeryn.pro/v1/relay/machine"
        );
        assert_eq!(
            ws_url("http://127.0.0.1:8080").unwrap().as_str(),
            "ws://127.0.0.1:8080/v1/relay/machine"
        );
        assert!(ws_url("ftp://relay.example.test").is_err());
    }

    #[test]
    fn relay_rpc_answers_use_the_same_validation_as_http() {
        let dir = tempfile::tempdir().unwrap();
        let home = test_home(dir.path());
        crate::home::private_dir(&home.root).unwrap();
        let engine =
            crate::engine::Engine::start(home, Arc::new(crate::engine::Installed)).unwrap();
        let rpc = Rpc::new(engine.clone());
        let device = engine.store().relay_device("Relay desktop").unwrap();
        // Same device id on repeated calls.
        assert_eq!(engine.store().relay_device("Other").unwrap(), device);
        // Wrong protocol version.
        let response = answer(
            &rpc,
            &device,
            &Request::post(
                "/rpc",
                br#"{"version":2,"method":"projects.list","params":{}}"#.to_vec(),
            ),
        );
        assert_eq!(response.status, 400);
        let value: Value = serde_json::from_slice(&response.body).unwrap();
        assert!(
            value["error"]
                .as_str()
                .unwrap()
                .contains("Incompatible protocol")
        );
        // Wrong environment id for a non-describe method.
        let response = answer(
            &rpc,
            &device,
            &Request::post(
                "/rpc",
                br#"{"version":1,"environmentId":"other","method":"projects.list","params":{}}"#
                    .to_vec(),
            ),
        );
        assert_eq!(response.status, 400);
        // A valid call.
        let response = answer(
            &rpc,
            &device,
            &Request::post(
                "/rpc",
                serde_json::to_vec(&json!({
                    "version": 1,
                    "environmentId": engine.store().environment_id,
                    "method": "projects.list",
                    "params": {},
                }))
                .unwrap(),
            ),
        );
        assert_eq!(response.status, 200);
        let value: Value = serde_json::from_slice(&response.body).unwrap();
        assert_eq!(value["result"], json!([]));
        // Only POST /rpc is accepted over the tunnel.
        assert_eq!(answer(&rpc, &device, &Request::get("/pair")).status, 405);
        assert_eq!(
            answer(&rpc, &device, &Request::post("/pair", b"{}".to_vec())).status,
            404
        );
        engine.close();
    }

    #[test]
    fn revoked_relay_device_stays_revoked() {
        let dir = tempfile::tempdir().unwrap();
        let home = test_home(dir.path());
        crate::home::private_dir(&home.root).unwrap();
        let engine =
            crate::engine::Engine::start(home, Arc::new(crate::engine::Installed)).unwrap();
        let device = engine.store().relay_device("Relay desktop").unwrap();
        assert!(engine.store().revoke_device(&device).unwrap());
        // A revoked relay device stays revoked: the relay loop refuses to
        // recreate it and tells the user to enroll again.
        let error = engine.store().relay_device("Relay desktop").unwrap_err();
        assert!(error.contains("revoked"), "{error}");
        assert!(!engine.store().device_exists(&device).unwrap());
        engine.close();
    }
}
