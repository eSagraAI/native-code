//! Deterministic cloud-account tests against an in-process mock OIDC server on
//! ephemeral loopback ports. No test reaches the internet or launches a browser.
use super::config::{
    CloudConfig, DEFAULT_API_BASE, DEFAULT_CLIENT_ID, DEFAULT_ISSUER, DEFAULT_REVOKE_TIMEOUT,
    DEFAULT_UI_LOCALES, ENV_API_BASE, ENV_CLIENT_ID, ENV_ISSUER, ENV_REDIRECT_PORT, ENV_UI_LOCALES,
    REDIRECT_PORT, SCOPES,
};
use super::oidc::{self, FlowError, GrantError};
use super::pkce;
use super::service::{BrowserOpener, CloudAccounts, SESSION_EXPIRED};
use super::session::{self, StoredSession, VAULT_ENTRY_NAME};
use super::types::{CloudProfile, CloudStatus};
use crate::vault::{KeyMode, VaultService, FILE_NAME};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

const PASS: &str = "fixture-master-passphrase";
const CLIENT_ID: &str = "native-code-test-client";
const FIXTURE_CODE: &str = "fixture-code";
const FIXTURE_SUB: &str = "fixture-sub-0001";
const FIXTURE_ACCESS: &str = "fixture-access-token-1";
const FIXTURE_REFRESH: &str = "fixture-refresh-token-1";
const REFRESHED_ACCESS: &str = "fixture-access-refreshed";
const ROTATED_REFRESH: &str = "fixture-refresh-rotated";
const FIXTURE_PICTURE: &str = "https://avatars.example.test/ada.png";

fn now_ms() -> i64 {
    crate::time::now_ms() as i64
}

fn fixture_profile() -> CloudProfile {
    CloudProfile {
        sub: FIXTURE_SUB.into(),
        email: "ada@example.test".into(),
        name: "Ada Lovelace".into(),
        picture: Some(FIXTURE_PICTURE.into()),
    }
}

fn test_vault() -> (tempfile::TempDir, Arc<VaultService>) {
    let dir = tempfile::tempdir().unwrap();
    let vault = Arc::new(VaultService::start(dir.path().join("vault")).unwrap());
    vault.initialize(KeyMode::Passphrase, Some(PASS)).unwrap();
    (dir, vault)
}

fn free_loopback_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

fn wait_until(timeout: Duration, mut check: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if check() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn wait_settled(accounts: &CloudAccounts, timeout: Duration) -> CloudStatus {
    let deadline = Instant::now() + timeout;
    loop {
        let status = accounts.status();
        if !matches!(status, CloudStatus::SigningIn) {
            return status;
        }
        if Instant::now() >= deadline {
            panic!("sign-in did not settle; last status: {status:?}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn seed_session(vault: &VaultService, expires_at_ms: i64, refresh: Option<&str>) {
    let stored = StoredSession::from_tokens(
        "https://issuer.example.test",
        CLIENT_ID,
        Zeroizing::new("fixture-old-access".into()),
        refresh.map(|token| Zeroizing::new(token.into())),
        expires_at_ms,
        fixture_profile(),
    );
    session::save_session(vault, &stored).unwrap();
}

// ----- Mock OIDC provider --------------------------------------------------

#[derive(Clone)]
struct AuthParams {
    state: String,
    nonce: String,
    challenge: String,
    redirect_uri: String,
    scope: String,
    client_id: String,
    ui_locales: Option<String>,
}

#[derive(Clone)]
struct IdTokenShape {
    email: Option<String>,
    name: Option<String>,
    picture: Option<String>,
    nonce: Option<String>,
    aud: Option<String>,
    iss: Option<String>,
    exp_offset_secs: Option<i64>,
    omit_sub: bool,
    omit_id_token: bool,
}

impl Default for IdTokenShape {
    fn default() -> Self {
        Self {
            email: Some("ada@example.test".into()),
            name: Some("Ada Lovelace".into()),
            picture: Some(FIXTURE_PICTURE.into()),
            nonce: None,
            aud: None,
            iss: None,
            exp_offset_secs: None,
            omit_sub: false,
            omit_id_token: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RefreshBehavior {
    Success,
    InvalidGrant,
    ServerError,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RevokeBehavior {
    Success,
    ServerError,
}

#[derive(Clone, Debug)]
struct Recorded {
    #[allow(dead_code)]
    method: String,
    path: String,
    headers: String,
    form: Vec<(String, String)>,
}

#[derive(Default)]
struct FlowState {
    auth: Mutex<Option<AuthParams>>,
    requests: Mutex<Vec<Recorded>>,
    callback_response: Mutex<Option<String>>,
    id_token: Mutex<IdTokenShape>,
    userinfo: Mutex<Option<Value>>,
    me: Mutex<Option<Value>>,
    refresh_outcome: Mutex<Option<RefreshBehavior>>,
    revoke_outcome: Mutex<Option<RevokeBehavior>>,
    revoke_delay: Mutex<Option<Duration>>,
    pkce_valid: Mutex<Option<bool>>,
    token_delay: Mutex<Option<Duration>>,
}

struct MockState {
    base: String,
    client_id: String,
    flow: Arc<FlowState>,
}

struct MockIdp {
    base: String,
    client_id: String,
    flow: Arc<FlowState>,
    shutdown: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl Drop for MockIdp {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl MockIdp {
    fn start(client_id: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let flow = Arc::new(FlowState::default());
        *flow.refresh_outcome.lock().unwrap() = Some(RefreshBehavior::Success);
        *flow.revoke_outcome.lock().unwrap() = Some(RevokeBehavior::Success);
        let state = Arc::new(MockState {
            base: base.clone(),
            client_id: client_id.to_owned(),
            flow: flow.clone(),
        });
        let shutdown = Arc::new(AtomicBool::new(false));
        let worker_shutdown = shutdown.clone();
        let handle = std::thread::spawn(move || {
            while !worker_shutdown.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let Some(request) = read_http_request(&mut stream) else {
                            continue;
                        };
                        let (method, target, headers, body) = request;
                        let (path, _) = target.split_once('?').unwrap_or((target.as_str(), ""));
                        let form: Vec<(String, String)> =
                            url::form_urlencoded::parse(body.as_bytes())
                                .into_owned()
                                .collect();
                        state.flow.requests.lock().unwrap().push(Recorded {
                            method: method.clone(),
                            path: path.to_owned(),
                            headers: headers.clone(),
                            form,
                        });
                        let (status, reason, response_body) =
                            handle_request(&state, &method, path, &headers, &body);
                        let response = format!(
                            "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response_body}",
                            response_body.len()
                        );
                        let _ = stream.write_all(response.as_bytes());
                        let _ = stream.flush();
                    }
                    Err(error) if error.kind() == ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(1)),
                }
            }
        });
        Self {
            base,
            client_id: client_id.to_owned(),
            flow,
            shutdown,
            handle: Some(handle),
        }
    }

    fn config(&self, port: u16) -> CloudConfig {
        CloudConfig {
            issuer: self.base.clone(),
            client_id: self.client_id.clone(),
            api_base: self.base.clone(),
            redirect_host: "127.0.0.1".into(),
            redirect_port: port,
            redirect_path: "/callback".into(),
            scopes: SCOPES.into(),
            ui_locales: DEFAULT_UI_LOCALES.into(),
            sign_in_timeout: Duration::from_secs(5),
            revoke_timeout: DEFAULT_REVOKE_TIMEOUT,
        }
    }

    fn requests(&self) -> Vec<Recorded> {
        self.flow.requests.lock().unwrap().clone()
    }

    fn request_count(&self) -> usize {
        self.flow.requests.lock().unwrap().len()
    }

    fn token_requests(&self) -> Vec<Recorded> {
        self.requests()
            .into_iter()
            .filter(|request| request.path == "/token")
            .collect()
    }

    fn revoke_requests(&self) -> Vec<Recorded> {
        self.requests()
            .into_iter()
            .filter(|request| request.path == "/oauth/v2/revoke")
            .collect()
    }

    fn set_refresh_outcome(&self, outcome: RefreshBehavior) {
        *self.flow.refresh_outcome.lock().unwrap() = Some(outcome);
    }

    fn set_revoke_outcome(&self, outcome: RevokeBehavior) {
        *self.flow.revoke_outcome.lock().unwrap() = Some(outcome);
    }

    fn set_revoke_delay(&self, delay: Duration) {
        *self.flow.revoke_delay.lock().unwrap() = Some(delay);
    }

    fn set_id_token(&self, shape: IdTokenShape) {
        *self.flow.id_token.lock().unwrap() = shape;
    }

    fn set_token_delay(&self, delay: Duration) {
        *self.flow.token_delay.lock().unwrap() = Some(delay);
    }

    fn set_userinfo(&self, body: Value) {
        *self.flow.userinfo.lock().unwrap() = Some(body);
    }

    fn set_me(&self, body: Value) {
        *self.flow.me.lock().unwrap() = Some(body);
    }
}

fn fake_jwt(claims: &Value) -> String {
    let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"RS256","typ":"JWT"}"#);
    let payload = URL_SAFE_NO_PAD.encode(claims.to_string().as_bytes());
    let signature = URL_SAFE_NO_PAD.encode(b"fixture-signature-not-verified");
    format!("{header}.{payload}.{signature}")
}

fn handle_request(
    state: &MockState,
    method: &str,
    path: &str,
    headers: &str,
    body: &str,
) -> (u16, &'static str, String) {
    let form: Vec<(String, String)> = url::form_urlencoded::parse(body.as_bytes())
        .into_owned()
        .collect();
    let get = |key: &str| {
        form.iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    };
    match (method, path) {
        ("GET", "/.well-known/openid-configuration") => (
            200,
            "OK",
            json!({
                "issuer": state.base,
                "authorization_endpoint": format!("{}/authorize", state.base),
                "token_endpoint": format!("{}/token", state.base),
                "userinfo_endpoint": format!("{}/userinfo", state.base),
                "end_session_endpoint": format!("{}/session_end", state.base),
            })
            .to_string(),
        ),
        ("POST", "/token") => {
            if let Some(delay) = *state.flow.token_delay.lock().unwrap() {
                std::thread::sleep(delay);
            }
            match get("grant_type") {
                Some("authorization_code") => {
                    let auth = state.flow.auth.lock().unwrap().clone();
                    let verifier = get("code_verifier").unwrap_or("");
                    let pkce_ok = auth
                        .as_ref()
                        .is_some_and(|auth| pkce::code_challenge(verifier) == auth.challenge);
                    *state.flow.pkce_valid.lock().unwrap() = Some(pkce_ok);
                    let code_ok = get("code") == Some(FIXTURE_CODE);
                    let client_ok = get("client_id") == Some(state.client_id.as_str());
                    let redirect_ok = auth.as_ref().is_some_and(|auth| {
                        get("redirect_uri") == Some(auth.redirect_uri.as_str())
                    });
                    if !(pkce_ok && code_ok && client_ok && redirect_ok) {
                        let mut fields = JsonFields::new();
                        fields.put("error", "invalid_grant");
                        fields.put(
                            "error_description",
                            "invalid authorization code, client, verifier or redirect",
                        );
                        return (400, "Bad Request", fields.finish());
                    }
                    let shape = state.flow.id_token.lock().unwrap().clone();
                    let now_secs = now_ms() / 1000;
                    let mut claims = serde_json::Map::new();
                    claims.insert(
                        "iss".into(),
                        json!(shape.iss.clone().unwrap_or_else(|| state.base.clone())),
                    );
                    claims.insert(
                        "aud".into(),
                        json!(shape.aud.clone().unwrap_or_else(|| state.client_id.clone())),
                    );
                    if !shape.omit_sub {
                        claims.insert("sub".into(), json!(FIXTURE_SUB));
                    }
                    claims.insert(
                        "exp".into(),
                        json!(now_secs + shape.exp_offset_secs.unwrap_or(3600)),
                    );
                    claims.insert("iat".into(), json!(now_secs));
                    if let Some(auth) = &auth {
                        claims.insert(
                            "nonce".into(),
                            json!(shape.nonce.clone().unwrap_or_else(|| auth.nonce.clone())),
                        );
                    }
                    if let Some(email) = &shape.email {
                        claims.insert("email".into(), json!(email));
                    }
                    if let Some(name) = &shape.name {
                        claims.insert("name".into(), json!(name));
                    }
                    if let Some(picture) = &shape.picture {
                        claims.insert("picture".into(), json!(picture));
                    }
                    let id_token = fake_jwt(&Value::Object(claims));
                    let mut response = serde_json::Map::new();
                    response.insert("access_token".into(), json!(FIXTURE_ACCESS));
                    response.insert("refresh_token".into(), json!(FIXTURE_REFRESH));
                    response.insert("expires_in".into(), json!(3600));
                    response.insert("token_type".into(), json!("Bearer"));
                    if !shape.omit_id_token {
                        response.insert("id_token".into(), json!(id_token));
                    }
                    (200, "OK", Value::Object(response).to_string())
                }
                Some("refresh_token") => {
                    let outcome = state
                        .flow
                        .refresh_outcome
                        .lock()
                        .unwrap()
                        .unwrap_or(RefreshBehavior::Success);
                    match outcome {
                    RefreshBehavior::Success => {
                        if get("refresh_token") != Some(FIXTURE_REFRESH)
                            || get("client_id") != Some(state.client_id.as_str())
                        {
                            return (
                                400,
                                "Bad Request",
                                json!({"error": "invalid_grant"}).to_string(),
                            );
                        }
                        (
                            200,
                            "OK",
                            json!({
                                "access_token": REFRESHED_ACCESS,
                                "refresh_token": ROTATED_REFRESH,
                                "expires_in": 3600,
                                "token_type": "Bearer",
                            })
                            .to_string(),
                        )
                    }
                    RefreshBehavior::InvalidGrant => (
                        400,
                        "Bad Request",
                        json!({"error": "invalid_grant", "error_description": "refresh token revoked"}).to_string(),
                    ),
                    RefreshBehavior::ServerError => (
                        500,
                        "Internal Server Error",
                        json!({"error": "server_error"}).to_string(),
                    ),
                }
                }
                _ => (
                    400,
                    "Bad Request",
                    json!({"error": "unsupported_grant_type"}).to_string(),
                ),
            }
        }
        ("POST", "/oauth/v2/revoke") => {
            if let Some(delay) = *state.flow.revoke_delay.lock().unwrap() {
                std::thread::sleep(delay);
            }
            match state
                .flow
                .revoke_outcome
                .lock()
                .unwrap()
                .unwrap_or(RevokeBehavior::Success)
            {
                RevokeBehavior::Success => (200, "OK", json!({}).to_string()),
                RevokeBehavior::ServerError => (
                    500,
                    "Internal Server Error",
                    json!({"error": "server_error"}).to_string(),
                ),
            }
        }
        ("GET", "/userinfo") => match state.flow.userinfo.lock().unwrap().clone() {
            Some(value) => (200, "OK", value.to_string()),
            None => (404, "Not Found", json!({"error": "not_found"}).to_string()),
        },
        ("GET", "/v1/me") => match state.flow.me.lock().unwrap().clone() {
            Some(value) => {
                let authorized = headers.lines().any(|line| {
                    line.to_ascii_lowercase().starts_with("authorization:")
                        && line.contains("Bearer ")
                });
                if authorized {
                    (200, "OK", value.to_string())
                } else {
                    (
                        401,
                        "Unauthorized",
                        json!({"error": "unauthorized"}).to_string(),
                    )
                }
            }
            None => (404, "Not Found", json!({"error": "not_found"}).to_string()),
        },
        _ => (404, "Not Found", json!({"error": "not_found"}).to_string()),
    }
}

/// Tiny JSON object builder to avoid moving String values in literals.
struct JsonFields(serde_json::Map<String, Value>);

impl JsonFields {
    fn new() -> Self {
        Self(serde_json::Map::new())
    }
    fn put(&mut self, key: &str, value: &str) {
        self.0.insert(key.to_owned(), json!(value));
    }
    fn finish(self) -> String {
        Value::Object(self.0).to_string()
    }
}

fn read_http_request(stream: &mut TcpStream) -> Option<(String, String, String, String)> {
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        if let Some(position) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            break position + 4;
        }
        let read = stream.read(&mut chunk).ok()?;
        if read == 0 {
            if buffer.is_empty() {
                return None;
            }
            break buffer.len();
        }
        buffer.extend_from_slice(&chunk[..read]);
        if buffer.len() > 64 * 1024 {
            return None;
        }
    };
    let header_text = String::from_utf8_lossy(&buffer[..header_end.min(buffer.len())]).into_owned();
    let mut lines = header_text.lines();
    let request_line = lines.next()?.to_owned();
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_owned();
    let target = parts.next()?.to_owned();
    let headers = lines.collect::<Vec<_>>().join("\n");
    let content_length = headers
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            if name.eq_ignore_ascii_case("content-length") {
                value.trim().parse::<usize>().ok()
            } else {
                None
            }
        })
        .unwrap_or(0);
    let mut body_bytes = buffer[header_end.min(buffer.len())..].to_vec();
    while body_bytes.len() < content_length {
        let read = stream.read(&mut chunk).ok()?;
        if read == 0 {
            break;
        }
        body_bytes.extend_from_slice(&chunk[..read]);
    }
    body_bytes.truncate(content_length.min(body_bytes.len()));
    let body = String::from_utf8_lossy(&body_bytes).into_owned();
    Some((method, target, headers, body))
}

// ----- Simulated browser ---------------------------------------------------

#[derive(Clone)]
enum Callback {
    Approve,
    Deny {
        error: &'static str,
        description: Option<&'static str>,
    },
    WrongState,
    NoCallback,
}

/// Records the authorization URL parameters like a browser would see them and
/// then hits the loopback redirect URI with the chosen callback query.
fn simulate_browser(flow: Arc<FlowState>, callback: Callback) -> BrowserOpener {
    Arc::new(move |url: &str| {
        let parsed = url::Url::parse(url).map_err(|error| error.to_string())?;
        let params: HashMap<String, String> = parsed.query_pairs().into_owned().collect();
        let auth = AuthParams {
            state: params
                .get("state")
                .cloned()
                .ok_or("authorization URL has no state")?,
            nonce: params
                .get("nonce")
                .cloned()
                .ok_or("authorization URL has no nonce")?,
            challenge: params
                .get("code_challenge")
                .cloned()
                .ok_or("authorization URL has no code_challenge")?,
            redirect_uri: params
                .get("redirect_uri")
                .cloned()
                .ok_or("authorization URL has no redirect_uri")?,
            scope: params
                .get("scope")
                .cloned()
                .ok_or("authorization URL has no scope")?,
            client_id: params
                .get("client_id")
                .cloned()
                .ok_or("authorization URL has no client_id")?,
            ui_locales: params.get("ui_locales").cloned(),
        };
        *flow.auth.lock().unwrap() = Some(auth.clone());
        let callback = callback.clone();
        let callback_flow = flow.clone();
        std::thread::spawn(move || {
            let state = &auth.state;
            let query = match callback {
                Callback::Approve => format!("code={FIXTURE_CODE}&state={state}"),
                Callback::Deny { error, description } => {
                    let mut query = format!("error={error}&state={state}");
                    if let Some(description) = description {
                        query.push_str("&error_description=");
                        query.push_str(
                            &url::form_urlencoded::byte_serialize(description.as_bytes())
                                .collect::<String>(),
                        );
                    }
                    query
                }
                Callback::WrongState => format!("code={FIXTURE_CODE}&state=not-the-state"),
                Callback::NoCallback => return,
            };
            let Ok(target) = url::Url::parse(&auth.redirect_uri) else {
                return;
            };
            let host = target.host_str().unwrap_or("127.0.0.1").to_owned();
            let port = target.port().unwrap_or(80);
            let path = format!("{}?{query}", target.path());
            let Ok(mut stream) = TcpStream::connect((host.as_str(), port)) else {
                return;
            };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let request =
                format!("GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n");
            if stream.write_all(request.as_bytes()).is_err() {
                return;
            }
            let mut response = String::new();
            let _ = stream.read_to_string(&mut response);
            *callback_flow.callback_response.lock().unwrap() = Some(response);
        });
        Ok(())
    })
}

fn never_browser(counter: Arc<std::sync::atomic::AtomicUsize>) -> BrowserOpener {
    Arc::new(move |_url: &str| {
        counter.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
}

// ----- Configuration and PKCE ---------------------------------------------

#[test]
fn config_defaults_and_env_overrides() {
    let defaults = CloudConfig::from_lookup(|_| None);
    assert_eq!(defaults.issuer, DEFAULT_ISSUER);
    assert_eq!(defaults.client_id, DEFAULT_CLIENT_ID);
    assert_eq!(defaults.api_base, DEFAULT_API_BASE);
    assert_eq!(defaults.redirect_port, REDIRECT_PORT);
    assert_eq!(defaults.scopes, SCOPES);
    assert_eq!(defaults.ui_locales, DEFAULT_UI_LOCALES);
    assert_eq!(defaults.ui_locales, "en");
    assert_eq!(defaults.redirect_uri(), "http://127.0.0.1:17843/callback");
    assert_eq!(
        defaults.post_logout_redirect_uri(),
        "http://127.0.0.1:17843/"
    );
    assert_eq!(
        defaults.discovery_url(),
        "https://auth.nativecode.zeryn.pro/.well-known/openid-configuration"
    );
    assert_eq!(defaults.account_url(), "https://auth.nativecode.zeryn.pro");

    let overridden = CloudConfig::from_lookup(|key| match key {
        ENV_ISSUER => Some("https://id.example.test/".into()),
        ENV_CLIENT_ID => Some("client-from-env".into()),
        ENV_API_BASE => Some("https://relay.example.test/".into()),
        ENV_REDIRECT_PORT => Some("19001".into()),
        ENV_UI_LOCALES => Some("es-ES".into()),
        _ => None,
    });
    assert_eq!(overridden.issuer, "https://id.example.test");
    assert_eq!(overridden.client_id, "client-from-env");
    assert_eq!(overridden.api_base, "https://relay.example.test");
    assert_eq!(overridden.redirect_port, 19001);
    assert_eq!(overridden.ui_locales, "es-ES");
    assert_eq!(
        overridden.discovery_url(),
        "https://id.example.test/.well-known/openid-configuration"
    );
    assert_eq!(overridden.redirect_uri(), "http://127.0.0.1:19001/callback");
}

#[test]
fn pkce_challenge_is_s256_of_verifier_and_random_tokens_are_unique() {
    let verifier = pkce::code_verifier();
    assert!((43..=128).contains(&verifier.len()));
    assert!(verifier
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
    let challenge = pkce::code_challenge(&verifier);
    let expected = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    assert_eq!(challenge, expected);
    assert!(!challenge.contains('='));
    assert_ne!(verifier, pkce::code_verifier());
    assert_ne!(pkce::state(), pkce::state());
    assert_ne!(pkce::nonce(), pkce::nonce());
    assert!(pkce::state()
        .chars()
        .all(|c| !c.is_whitespace() && c != '='));
}

#[test]
fn profile_display_and_initials_fall_back_cleanly() {
    let named = fixture_profile();
    assert_eq!(named.display_name(), "Ada Lovelace");
    assert_eq!(named.initials(), "AL");
    let email_only = CloudProfile {
        sub: "sub-1".into(),
        email: "grace@example.test".into(),
        name: String::new(),
        picture: None,
    };
    assert_eq!(email_only.display_name(), "grace@example.test");
    assert_eq!(email_only.initials(), "G");
    let empty = CloudProfile::default();
    assert_eq!(empty.display_name(), "Native Code account");
    assert_eq!(empty.initials(), "N");
    let long = CloudProfile {
        sub: "0123456789abcdefghij".into(),
        ..Default::default()
    };
    assert_eq!(long.short_sub(), "01234567…");
}

#[test]
fn stored_session_debug_redacts_tokens() {
    let stored = StoredSession::from_tokens(
        "https://issuer.example.test",
        CLIENT_ID,
        Zeroizing::new(FIXTURE_ACCESS.into()),
        Some(Zeroizing::new(FIXTURE_REFRESH.into())),
        42,
        fixture_profile(),
    );
    let debug = format!("{stored:?}");
    assert!(!debug.contains(FIXTURE_ACCESS));
    assert!(!debug.contains(FIXTURE_REFRESH));
    assert!(debug.contains("••••"));
}

// ----- Discovery, authorization URL and profile claims ---------------------

#[test]
fn discovery_is_fetched_from_the_issuer_and_yields_the_endpoints() {
    let mock = MockIdp::start(CLIENT_ID);
    let config = mock.config(free_loopback_port());
    let discovery = oidc::discover(&config).unwrap();
    assert_eq!(discovery.issuer, mock.base);
    assert_eq!(
        discovery.authorization_endpoint,
        format!("{}/authorize", mock.base)
    );
    assert_eq!(discovery.token_endpoint, format!("{}/token", mock.base));
    assert_eq!(
        discovery.userinfo_endpoint.as_deref(),
        Some(format!("{}/userinfo", mock.base).as_str())
    );
    let requests = mock.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/.well-known/openid-configuration");
}

#[test]
fn authorization_url_carries_pkce_state_nonce_redirect_and_scope() {
    let mock = MockIdp::start(CLIENT_ID);
    let config = mock.config(19001);
    let discovery = oidc::discover(&config).unwrap();
    let verifier = pkce::code_verifier();
    let challenge = pkce::code_challenge(&verifier);
    let url =
        oidc::authorization_url(&config, &discovery, "state-1", "nonce-1", &challenge).unwrap();
    let parsed = url::Url::parse(&url).unwrap();
    let params: HashMap<String, String> = parsed.query_pairs().into_owned().collect();
    assert_eq!(parsed.path(), "/authorize");
    assert_eq!(params["response_type"], "code");
    assert_eq!(params["client_id"], CLIENT_ID);
    assert_eq!(params["redirect_uri"], "http://127.0.0.1:19001/callback");
    assert_eq!(params["scope"], "openid profile email offline_access");
    assert_eq!(params["state"], "state-1");
    assert_eq!(params["nonce"], "nonce-1");
    assert_eq!(params["code_challenge"], challenge);
    assert_eq!(params["code_challenge_method"], "S256");
    assert_eq!(params["ui_locales"], "en");
}

#[test]
fn authorization_url_omits_empty_ui_locales_and_honors_an_override() {
    let mock = MockIdp::start(CLIENT_ID);
    let mut config = mock.config(19001);
    let discovery = oidc::discover(&config).unwrap();
    config.ui_locales.clear();
    let url =
        oidc::authorization_url(&config, &discovery, "state-1", "nonce-1", "challenge-1").unwrap();
    let params: HashMap<String, String> = url::Url::parse(&url)
        .unwrap()
        .query_pairs()
        .into_owned()
        .collect();
    assert!(!params.contains_key("ui_locales"));

    config.ui_locales = "es-ES en".into();
    let url =
        oidc::authorization_url(&config, &discovery, "state-1", "nonce-1", "challenge-1").unwrap();
    let params: HashMap<String, String> = url::Url::parse(&url)
        .unwrap()
        .query_pairs()
        .into_owned()
        .collect();
    assert_eq!(params["ui_locales"], "es-ES en");
}

// ----- Full sign-in flow ---------------------------------------------------

#[test]
fn sign_in_uses_pkce_state_and_stores_the_session_only_in_the_vault() {
    let (dir, vault) = test_vault();
    let mock = MockIdp::start(CLIENT_ID);
    let port = free_loopback_port();
    let config = mock.config(port);
    let flow = mock.flow.clone();
    let accounts = CloudAccounts::with_opener(
        vault.clone(),
        config,
        simulate_browser(flow.clone(), Callback::Approve),
    );
    assert_eq!(accounts.status(), CloudStatus::SignedOut);
    assert_eq!(
        mock.request_count(),
        0,
        "startup must not touch the network"
    );

    let subscription = accounts.subscribe();
    assert_eq!(subscription.try_recv().unwrap(), CloudStatus::SignedOut);
    accounts.begin_sign_in();
    let status = wait_settled(&accounts, Duration::from_secs(5));
    let CloudStatus::SignedIn(profile, expires_at_ms) = status else {
        panic!("expected signed in, got {status:?}");
    };
    assert_eq!(profile, fixture_profile());
    assert!(expires_at_ms > now_ms());

    let mut seen = Vec::new();
    while let Ok(update) = subscription.try_recv() {
        seen.push(update);
    }
    assert!(
        seen.contains(&CloudStatus::SigningIn),
        "subscription saw {seen:?}"
    );
    assert!(matches!(seen.last(), Some(CloudStatus::SignedIn(..))));

    let auth = flow.auth.lock().unwrap().clone().unwrap();
    assert_eq!(auth.client_id, CLIENT_ID);
    assert_eq!(
        auth.redirect_uri,
        format!("http://127.0.0.1:{port}/callback")
    );
    assert_eq!(auth.scope, "openid profile email offline_access");
    assert_eq!(auth.ui_locales.as_deref(), Some("en"));
    assert!(!auth.state.is_empty());
    assert!(!auth.nonce.is_empty());
    assert!(!auth.challenge.is_empty());

    let requests = mock.requests();
    assert_eq!(requests[0].path, "/.well-known/openid-configuration");
    let token = mock.token_requests();
    assert_eq!(token.len(), 1);
    assert_eq!(token[0].path, "/token");
    let form: HashMap<_, _> = token[0].form.iter().cloned().collect();
    assert_eq!(form["grant_type"], "authorization_code");
    assert_eq!(form["client_id"], CLIENT_ID);
    assert_eq!(form["code"], FIXTURE_CODE);
    assert_eq!(
        form["redirect_uri"],
        format!("http://127.0.0.1:{port}/callback")
    );
    assert_eq!(
        pkce::code_challenge(&form["code_verifier"]),
        auth.challenge,
        "token request verifier must match the authorization challenge"
    );
    assert_eq!(*flow.pkce_valid.lock().unwrap(), Some(true));

    assert!(
        wait_until(Duration::from_millis(500), || flow
            .callback_response
            .lock()
            .unwrap()
            .is_some()),
        "the browser callback page was not served"
    );
    let page = flow.callback_response.lock().unwrap().clone().unwrap();
    assert!(page.starts_with("HTTP/1.1 200 OK"));
    assert!(page.contains("You can close this tab"));
    assert!(page.contains("Return to Native Code"));
    assert!(page.contains("role=\"status\""));
    assert!(page.contains("class=\"mark ok\""));
    assert!(page.contains("Native Code account"));
    assert!(page.contains("You can close this tab now"));

    let entries = vault.list(None, None, None).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, VAULT_ENTRY_NAME);
    let listed = serde_json::to_string(&entries).unwrap();
    assert!(!listed.contains(FIXTURE_ACCESS));
    assert!(!listed.contains(FIXTURE_REFRESH));
    assert!(!listed.contains(FIXTURE_PICTURE));
    let raw = std::fs::read_to_string(dir.path().join("vault").join(FILE_NAME)).unwrap();
    assert!(!raw.contains(FIXTURE_ACCESS));
    assert!(!raw.contains(FIXTURE_REFRESH));

    // A fresh service reads the session from the Vault with no network call.
    let before = mock.request_count();
    let reopened = CloudAccounts::new(vault.clone(), mock.config(free_loopback_port()));
    assert_eq!(
        reopened.status(),
        CloudStatus::SignedIn(profile, expires_at_ms)
    );
    assert_eq!(mock.request_count(), before);
}

#[test]
fn sign_in_without_id_token_falls_back_to_userinfo() {
    let (_dir, vault) = test_vault();
    let mock = MockIdp::start(CLIENT_ID);
    let flow = mock.flow.clone();
    let mut shape = IdTokenShape::default();
    shape.omit_id_token = true;
    mock.set_id_token(shape);
    mock.set_userinfo(json!({
        "sub": FIXTURE_SUB,
        "email": "grace@example.test",
        "preferred_username": "Grace Hopper",
        "picture": FIXTURE_PICTURE,
    }));
    let accounts = CloudAccounts::with_opener(
        vault,
        mock.config(free_loopback_port()),
        simulate_browser(flow.clone(), Callback::Approve),
    );
    accounts.begin_sign_in();
    let status = wait_settled(&accounts, Duration::from_secs(5));
    let CloudStatus::SignedIn(profile, _) = status else {
        panic!("expected signed in, got {status:?}");
    };
    assert_eq!(profile.email, "grace@example.test");
    assert_eq!(profile.name, "Grace Hopper");
    assert_eq!(profile.picture.as_deref(), Some(FIXTURE_PICTURE));
    let userinfo = mock
        .requests()
        .into_iter()
        .find(|request| request.path == "/userinfo")
        .expect("userinfo was requested");
    assert!(userinfo
        .headers
        .to_ascii_lowercase()
        .contains(&format!("bearer {}", FIXTURE_ACCESS).to_ascii_lowercase()));
}

#[test]
fn sign_in_enriches_missing_id_token_fields_from_userinfo() {
    let (_dir, vault) = test_vault();
    let mock = MockIdp::start(CLIENT_ID);
    let flow = mock.flow.clone();
    mock.set_id_token(IdTokenShape {
        email: None,
        name: None,
        picture: None,
        ..Default::default()
    });
    mock.set_userinfo(json!({
        "sub": FIXTURE_SUB,
        "email": "grace@example.test",
        "name": "Grace Hopper",
        "picture": FIXTURE_PICTURE,
    }));
    let accounts = CloudAccounts::with_opener(
        vault,
        mock.config(free_loopback_port()),
        simulate_browser(flow, Callback::Approve),
    );
    accounts.begin_sign_in();
    let status = wait_settled(&accounts, Duration::from_secs(5));
    let CloudStatus::SignedIn(profile, _) = status else {
        panic!("expected signed in, got {status:?}");
    };
    assert_eq!(profile.sub, FIXTURE_SUB);
    assert_eq!(profile.email, "grace@example.test");
    assert_eq!(profile.name, "Grace Hopper");
    assert_eq!(profile.picture.as_deref(), Some(FIXTURE_PICTURE));
    assert!(mock
        .requests()
        .iter()
        .any(|request| request.path == "/userinfo"));
}

#[test]
fn id_token_with_a_wrong_nonce_or_audience_is_rejected() {
    for shape in [
        IdTokenShape {
            nonce: Some("not-the-nonce".into()),
            ..Default::default()
        },
        IdTokenShape {
            aud: Some("some-other-client".into()),
            ..Default::default()
        },
        IdTokenShape {
            omit_sub: true,
            ..Default::default()
        },
        IdTokenShape {
            exp_offset_secs: Some(-3600),
            ..Default::default()
        },
    ] {
        let (_dir, vault) = test_vault();
        let mock = MockIdp::start(CLIENT_ID);
        mock.set_id_token(shape);
        let accounts = CloudAccounts::with_opener(
            vault.clone(),
            mock.config(free_loopback_port()),
            simulate_browser(mock.flow.clone(), Callback::Approve),
        );
        accounts.begin_sign_in();
        let status = wait_settled(&accounts, Duration::from_secs(5));
        let CloudStatus::Error(message) = status else {
            panic!("expected an error, got {status:?}");
        };
        assert!(
            message.contains("ID token") || message.contains("subject"),
            "unexpected message: {message}"
        );
        assert!(vault.list(None, None, None).unwrap().is_empty());
        assert_eq!(mock.token_requests().len(), 1);
    }
}

// ----- Error paths ---------------------------------------------------------

#[test]
fn access_denied_surfaces_an_inline_error_without_exchanging_the_code() {
    let (_dir, vault) = test_vault();
    let mock = MockIdp::start(CLIENT_ID);
    let flow = mock.flow.clone();
    let accounts = CloudAccounts::with_opener(
        vault.clone(),
        mock.config(free_loopback_port()),
        simulate_browser(
            flow.clone(),
            Callback::Deny {
                error: "access_denied",
                description: None,
            },
        ),
    );
    accounts.begin_sign_in();
    let status = wait_settled(&accounts, Duration::from_secs(5));
    let CloudStatus::Error(message) = status else {
        panic!("expected error, got {status:?}");
    };
    assert!(message.contains("denied"), "message: {message}");
    assert!(vault.list(None, None, None).unwrap().is_empty());
    assert!(mock.token_requests().is_empty());
    assert!(wait_until(Duration::from_millis(500), || flow
        .callback_response
        .lock()
        .unwrap()
        .is_some()));
    let page = flow.callback_response.lock().unwrap().clone().unwrap();
    assert!(page.contains("Sign-in was not completed"));
}

#[test]
fn access_denied_description_is_shown_and_escaped() {
    let (_dir, vault) = test_vault();
    let mock = MockIdp::start(CLIENT_ID);
    let flow = mock.flow.clone();
    let accounts = CloudAccounts::with_opener(
        vault,
        mock.config(free_loopback_port()),
        simulate_browser(
            flow.clone(),
            Callback::Deny {
                error: "access_denied",
                description: Some("<b>No access</b>"),
            },
        ),
    );
    accounts.begin_sign_in();
    let status = wait_settled(&accounts, Duration::from_secs(5));
    let CloudStatus::Error(message) = status else {
        panic!("expected error, got {status:?}");
    };
    assert_eq!(message, "<b>No access</b>");
    assert!(wait_until(Duration::from_millis(500), || flow
        .callback_response
        .lock()
        .unwrap()
        .is_some()));
    let page = flow.callback_response.lock().unwrap().clone().unwrap();
    assert!(page.contains("&lt;b&gt;No access&lt;/b&gt;"));
    assert!(!page.contains("<b>No access</b>"));
}

#[test]
fn wrong_state_is_rejected_before_any_token_exchange() {
    let (_dir, vault) = test_vault();
    let mock = MockIdp::start(CLIENT_ID);
    let flow = mock.flow.clone();
    let accounts = CloudAccounts::with_opener(
        vault.clone(),
        mock.config(free_loopback_port()),
        simulate_browser(flow.clone(), Callback::WrongState),
    );
    accounts.begin_sign_in();
    let status = wait_settled(&accounts, Duration::from_secs(5));
    let CloudStatus::Error(message) = status else {
        panic!("expected error, got {status:?}");
    };
    assert!(message.contains("did not match"), "message: {message}");
    assert!(mock.token_requests().is_empty());
    assert!(vault.list(None, None, None).unwrap().is_empty());
    assert!(wait_until(Duration::from_millis(500), || flow
        .callback_response
        .lock()
        .unwrap()
        .is_some()));
    let page = flow.callback_response.lock().unwrap().clone().unwrap();
    assert!(page.contains("400 Bad Request"));
}

#[test]
fn sign_in_times_out_when_no_callback_arrives() {
    let (_dir, vault) = test_vault();
    let mock = MockIdp::start(CLIENT_ID);
    let flow = mock.flow.clone();
    let mut config = mock.config(free_loopback_port());
    config.sign_in_timeout = Duration::from_millis(120);
    let accounts = CloudAccounts::with_opener(
        vault.clone(),
        config,
        simulate_browser(flow, Callback::NoCallback),
    );
    accounts.begin_sign_in();
    let status = wait_settled(&accounts, Duration::from_secs(5));
    let CloudStatus::Error(message) = status else {
        panic!("expected error, got {status:?}");
    };
    assert!(message.contains("timed out"), "message: {message}");
    assert!(mock.token_requests().is_empty());
    assert!(vault.list(None, None, None).unwrap().is_empty());
}

#[test]
fn retry_after_an_error_starts_a_fresh_flow_and_signs_in() {
    let (_dir, vault) = test_vault();
    let mock = MockIdp::start(CLIENT_ID);
    let flow = mock.flow.clone();
    let deny = simulate_browser(
        flow.clone(),
        Callback::Deny {
            error: "access_denied",
            description: None,
        },
    );
    let approve = simulate_browser(flow, Callback::Approve);
    let opens = Arc::new(AtomicUsize::new(0));
    let counter = opens.clone();
    let opener: BrowserOpener = Arc::new(move |url: &str| {
        let attempt = counter.fetch_add(1, Ordering::SeqCst);
        if attempt == 0 {
            deny(url)
        } else {
            approve(url)
        }
    });
    let accounts =
        CloudAccounts::with_opener(vault.clone(), mock.config(free_loopback_port()), opener);
    accounts.begin_sign_in();
    let first = wait_settled(&accounts, Duration::from_secs(5));
    assert!(
        matches!(first, CloudStatus::Error(_)),
        "first attempt must report the denial, got {first:?}"
    );
    assert!(vault.list(None, None, None).unwrap().is_empty());

    accounts.begin_sign_in();
    let second = wait_settled(&accounts, Duration::from_secs(5));
    let CloudStatus::SignedIn(profile, _) = second else {
        panic!("retry should sign in, got {second:?}");
    };
    assert_eq!(profile, fixture_profile());
    assert_eq!(opens.load(Ordering::SeqCst), 2);
    assert_eq!(vault.list(None, None, None).unwrap().len(), 1);
    assert_eq!(mock.token_requests().len(), 1);
}

#[test]
fn unreachable_identity_provider_reports_an_actionable_offline_error() {
    let (_dir, vault) = test_vault();
    let mock = MockIdp::start(CLIENT_ID);
    let closed_port = free_loopback_port();
    let mut config = mock.config(free_loopback_port());
    config.issuer = format!("http://127.0.0.1:{closed_port}");
    let opens = Arc::new(AtomicUsize::new(0));
    let accounts = CloudAccounts::with_opener(vault.clone(), config, never_browser(opens.clone()));
    accounts.begin_sign_in();
    let status = wait_settled(&accounts, Duration::from_secs(5));
    let CloudStatus::Error(message) = status else {
        panic!("expected an offline error, got {status:?}");
    };
    assert!(
        message.contains("Cannot reach the sign-in service"),
        "message: {message}"
    );
    assert!(
        message.contains("Check your connection and try again"),
        "message: {message}"
    );
    assert_eq!(opens.load(Ordering::SeqCst), 0);
    assert!(vault.list(None, None, None).unwrap().is_empty());
}

#[test]
fn cancel_sign_in_returns_to_signed_out_without_exchanging_tokens() {
    let (_dir, vault) = test_vault();
    let mock = MockIdp::start(CLIENT_ID);
    let flow = mock.flow.clone();
    let mut config = mock.config(free_loopback_port());
    config.sign_in_timeout = Duration::from_secs(5);
    let accounts = CloudAccounts::with_opener(
        vault.clone(),
        config,
        simulate_browser(flow.clone(), Callback::NoCallback),
    );
    accounts.begin_sign_in();
    assert!(wait_until(Duration::from_secs(2), || flow
        .auth
        .lock()
        .unwrap()
        .is_some()));
    assert_eq!(accounts.status(), CloudStatus::SigningIn);
    accounts.cancel_sign_in();
    assert_eq!(accounts.status(), CloudStatus::SignedOut);
    std::thread::sleep(Duration::from_millis(80));
    assert_eq!(accounts.status(), CloudStatus::SignedOut);
    assert!(mock.token_requests().is_empty());
    assert!(vault.list(None, None, None).unwrap().is_empty());
}

#[test]
fn second_begin_sign_in_while_signing_in_is_ignored() {
    let (_dir, vault) = test_vault();
    let mock = MockIdp::start(CLIENT_ID);
    let opens = Arc::new(AtomicUsize::new(0));
    let mut config = mock.config(free_loopback_port());
    config.sign_in_timeout = Duration::from_secs(5);
    let accounts = CloudAccounts::with_opener(vault, config, never_browser(opens.clone()));
    accounts.begin_sign_in();
    assert!(
        wait_until(Duration::from_secs(2), || opens.load(Ordering::SeqCst) == 1),
        "the first sign-in should open the browser once"
    );
    assert_eq!(accounts.status(), CloudStatus::SigningIn);
    accounts.begin_sign_in();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        opens.load(Ordering::SeqCst),
        1,
        "a second begin_sign_in while signing in must not start another flow"
    );
    assert_eq!(accounts.status(), CloudStatus::SigningIn);
    accounts.cancel_sign_in();
    assert_eq!(accounts.status(), CloudStatus::SignedOut);
}

#[test]
fn concurrent_begin_sign_in_starts_a_single_flow() {
    let (_dir, vault) = test_vault();
    let mock = MockIdp::start(CLIENT_ID);
    let opens = Arc::new(AtomicUsize::new(0));
    let mut config = mock.config(free_loopback_port());
    config.sign_in_timeout = Duration::from_secs(5);
    let accounts = CloudAccounts::with_opener(vault, config, never_browser(opens.clone()));
    let barrier = Arc::new(std::sync::Barrier::new(4));
    let mut handles = Vec::new();
    for _ in 0..4 {
        let accounts = accounts.clone();
        let barrier = barrier.clone();
        handles.push(std::thread::spawn(move || {
            barrier.wait();
            accounts.begin_sign_in();
        }));
    }
    for handle in handles {
        handle.join().unwrap();
    }
    assert!(
        wait_until(Duration::from_secs(2), || opens.load(Ordering::SeqCst) == 1),
        "exactly one flow should open the browser"
    );
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(opens.load(Ordering::SeqCst), 1);
    assert_eq!(accounts.status(), CloudStatus::SigningIn);
    accounts.cancel_sign_in();
    assert_eq!(accounts.status(), CloudStatus::SignedOut);
}
#[test]
fn cancel_during_token_exchange_does_not_store_or_override_state() {
    let (_dir, vault) = test_vault();
    let mock = MockIdp::start(CLIENT_ID);
    mock.set_token_delay(Duration::from_millis(150));
    let accounts = CloudAccounts::with_opener(
        vault.clone(),
        mock.config(free_loopback_port()),
        simulate_browser(mock.flow.clone(), Callback::Approve),
    );
    accounts.begin_sign_in();
    assert!(
        wait_until(Duration::from_secs(2), || !mock.token_requests().is_empty()),
        "the token exchange should be in flight"
    );
    assert_eq!(accounts.status(), CloudStatus::SigningIn);
    accounts.cancel_sign_in();
    assert_eq!(accounts.status(), CloudStatus::SignedOut);
    std::thread::sleep(Duration::from_millis(250));
    assert_eq!(accounts.status(), CloudStatus::SignedOut);
    assert!(
        vault.list(None, None, None).unwrap().is_empty(),
        "a cancelled sign-in must not persist a session after the token response"
    );
}

#[test]
fn sign_out_during_refresh_is_not_resurrected_by_the_late_response() {
    let (_dir, vault) = test_vault();
    let mock = MockIdp::start(CLIENT_ID);
    mock.set_token_delay(Duration::from_millis(150));
    seed_session(&vault, now_ms() + 30_000, Some(FIXTURE_REFRESH));
    let accounts = CloudAccounts::new(vault.clone(), mock.config(free_loopback_port()));
    let worker = accounts.clone();
    let handle = std::thread::spawn(move || worker.refresh_if_needed());
    assert!(wait_until(Duration::from_secs(2), || !mock
        .token_requests()
        .is_empty()));
    accounts.sign_out().unwrap();
    let _ = handle.join().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(accounts.status(), CloudStatus::SignedOut);
    assert!(
        vault.list(None, None, None).unwrap().is_empty(),
        "a late refresh must not recreate the signed-out session"
    );
}

#[test]
fn missing_client_id_fails_clearly_without_network_or_browser() {
    let (_dir, vault) = test_vault();
    let mock = MockIdp::start(CLIENT_ID);
    let mut config = mock.config(free_loopback_port());
    config.client_id = String::new();
    let opens = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let accounts = CloudAccounts::with_opener(vault, config, never_browser(opens.clone()));
    accounts.begin_sign_in();
    let CloudStatus::Error(message) = accounts.status() else {
        panic!("expected configuration error");
    };
    assert!(
        message.contains("missing OIDC client ID"),
        "message: {message}"
    );
    assert_eq!(opens.load(Ordering::SeqCst), 0);
    assert_eq!(mock.request_count(), 0);
}

// ----- Vault locked / reload ----------------------------------------------

#[test]
fn locked_vault_reports_a_clear_error_and_retries_when_unlocked() {
    let (_dir, vault) = test_vault();
    let mock = MockIdp::start(CLIENT_ID);
    seed_session(&vault, now_ms() + 3_600_000, Some(FIXTURE_REFRESH));
    vault.lock();

    let opens = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let accounts = CloudAccounts::with_opener(
        vault.clone(),
        mock.config(free_loopback_port()),
        never_browser(opens.clone()),
    );
    let CloudStatus::Error(message) = accounts.status() else {
        panic!("expected a locked-vault error, got {:?}", accounts.status());
    };
    assert!(
        message.to_lowercase().contains("vault"),
        "message should name the Vault: {message}"
    );
    accounts.begin_sign_in();
    let CloudStatus::Error(message) = accounts.status() else {
        panic!("expected a locked-vault error on sign-in");
    };
    assert!(message.contains("Vault is locked"), "message: {message}");
    assert_eq!(opens.load(Ordering::SeqCst), 0);
    assert_eq!(mock.request_count(), 0);

    vault.unlock(Some(PASS)).unwrap();
    accounts.reload();
    let CloudStatus::SignedIn(profile, expires_at_ms) = accounts.status() else {
        panic!(
            "expected signed in after unlock, got {:?}",
            accounts.status()
        );
    };
    assert_eq!(profile, fixture_profile());
    assert!(expires_at_ms > now_ms());
    assert_eq!(mock.request_count(), 0, "reloading must be local only");

    accounts.sign_out().unwrap();
    assert_eq!(accounts.status(), CloudStatus::SignedOut);
    assert!(vault.list(None, None, None).unwrap().is_empty());
}

#[test]
fn signing_out_removes_the_vault_entry_and_clears_state() {
    let (_dir, vault) = test_vault();
    let mock = MockIdp::start(CLIENT_ID);
    let accounts = CloudAccounts::with_opener(
        vault.clone(),
        mock.config(free_loopback_port()),
        simulate_browser(mock.flow.clone(), Callback::Approve),
    );
    accounts.begin_sign_in();
    assert!(matches!(
        wait_settled(&accounts, Duration::from_secs(5)),
        CloudStatus::SignedIn(..)
    ));
    let before = mock.request_count();
    accounts.sign_out().unwrap();
    assert_eq!(accounts.status(), CloudStatus::SignedOut);
    assert!(vault.list(None, None, None).unwrap().is_empty());
    assert_eq!(accounts.refresh_if_needed().unwrap(), false);
    assert!(
        wait_until(Duration::from_secs(2), || mock.revoke_requests().len() == 1),
        "the background revocation request must be sent"
    );
    assert_eq!(
        mock.request_count(),
        before + 1,
        "sign-out makes only the best-effort revocation request"
    );
    let revokes = mock.revoke_requests();
    assert_eq!(revokes.len(), 1);
    assert_eq!(revokes[0].method, "POST");
    assert_eq!(revokes[0].path, "/oauth/v2/revoke");
    let form: HashMap<_, _> = revokes[0].form.iter().cloned().collect();
    assert_eq!(form["token"], FIXTURE_REFRESH);
    assert_eq!(form["token_type_hint"], "refresh_token");
    assert_eq!(form["client_id"], CLIENT_ID);
    assert_eq!(
        CloudAccounts::new(vault.clone(), mock.config(free_loopback_port())).status(),
        CloudStatus::SignedOut
    );
    // Signing out again is a no-op.
    accounts.sign_out().unwrap();
    assert_eq!(accounts.status(), CloudStatus::SignedOut);
}

#[test]
fn sign_out_returns_immediately_and_revokes_in_the_background() {
    let (_dir, vault) = test_vault();
    let mock = MockIdp::start(CLIENT_ID);
    seed_session(&vault, now_ms() + 3_600_000, Some(FIXTURE_REFRESH));
    mock.set_revoke_delay(Duration::from_millis(400));
    let accounts = CloudAccounts::new(vault.clone(), mock.config(free_loopback_port()));
    let started = Instant::now();
    accounts.sign_out().unwrap();
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_millis(200),
        "sign-out must not wait on the revocation request: {elapsed:?}"
    );
    // The local session is gone immediately, even while the revoke is in flight.
    assert_eq!(accounts.status(), CloudStatus::SignedOut);
    assert!(session::load_session(&vault).unwrap().is_none());
    assert!(wait_until(Duration::from_secs(2), || mock
        .revoke_requests()
        .len()
        == 1));
    let revokes = mock.revoke_requests();
    assert_eq!(revokes.len(), 1);
    assert_eq!(revokes[0].method, "POST");
    assert_eq!(revokes[0].path, "/oauth/v2/revoke");
    let form: HashMap<_, _> = revokes[0].form.iter().cloned().collect();
    assert_eq!(form["token"], FIXTURE_REFRESH);
    assert_eq!(form["token_type_hint"], "refresh_token");
    assert_eq!(form["client_id"], CLIENT_ID);
}

#[test]
fn sign_out_completes_when_revocation_fails_and_never_leaks_the_token() {
    let (_dir, vault) = test_vault();
    let mock = MockIdp::start(CLIENT_ID);
    seed_session(&vault, now_ms() + 3_600_000, Some(FIXTURE_REFRESH));
    mock.set_revoke_outcome(RevokeBehavior::ServerError);
    let accounts = CloudAccounts::new(vault.clone(), mock.config(free_loopback_port()));
    accounts.sign_out().unwrap();
    assert_eq!(accounts.status(), CloudStatus::SignedOut);
    assert!(vault.list(None, None, None).unwrap().is_empty());
    assert!(wait_until(Duration::from_secs(2), || mock
        .revoke_requests()
        .len()
        == 1));

    let error = oidc::revoke_refresh_token(&mock.config(free_loopback_port()), FIXTURE_REFRESH)
        .unwrap_err();
    assert!(error.contains("HTTP 500"), "error: {error}");
    assert!(!error.contains(FIXTURE_REFRESH));
    let status_debug = format!("{:?}", accounts.status());
    assert!(!status_debug.contains(FIXTURE_REFRESH));
    let stored = StoredSession::from_tokens(
        "https://issuer.example.test",
        CLIENT_ID,
        Zeroizing::new("fixture-access-secret".into()),
        Some(Zeroizing::new(FIXTURE_REFRESH.into())),
        now_ms(),
        fixture_profile(),
    );
    let stored_debug = format!("{stored:?}");
    assert!(!stored_debug.contains(FIXTURE_REFRESH));
    assert!(!stored_debug.contains("fixture-access-secret"));
}

#[test]
fn sign_out_completes_when_revocation_times_out() {
    let (_dir, vault) = test_vault();
    let mock = MockIdp::start(CLIENT_ID);
    seed_session(&vault, now_ms() + 3_600_000, Some(FIXTURE_REFRESH));
    mock.set_revoke_delay(Duration::from_millis(600));
    let mut config = mock.config(free_loopback_port());
    config.revoke_timeout = Duration::from_millis(150);
    let accounts = CloudAccounts::new(vault.clone(), config);
    let started = Instant::now();
    accounts.sign_out().unwrap();
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_millis(200),
        "sign-out must not wait for the revocation timeout: {elapsed:?}"
    );
    assert_eq!(accounts.status(), CloudStatus::SignedOut);
    assert!(vault.list(None, None, None).unwrap().is_empty());
    assert!(wait_until(Duration::from_secs(2), || mock
        .revoke_requests()
        .len()
        == 1));
    // Let the background revoke hit its short timeout; sign-out state is unaffected.
    std::thread::sleep(Duration::from_millis(250));
    assert_eq!(accounts.status(), CloudStatus::SignedOut);
}

#[test]
fn sign_out_without_a_refresh_token_makes_no_network_request() {
    let (_dir, vault) = test_vault();
    let mock = MockIdp::start(CLIENT_ID);
    seed_session(&vault, now_ms() + 3_600_000, None);
    let accounts = CloudAccounts::new(vault.clone(), mock.config(free_loopback_port()));
    accounts.sign_out().unwrap();
    assert_eq!(mock.request_count(), 0);
    assert_eq!(accounts.status(), CloudStatus::SignedOut);
    assert!(vault.list(None, None, None).unwrap().is_empty());
}

#[test]
fn sign_out_reports_a_locked_vault_instead_of_claiming_success() {
    let (_dir, vault) = test_vault();
    let mock = MockIdp::start(CLIENT_ID);
    seed_session(&vault, now_ms() + 3_600_000, Some(FIXTURE_REFRESH));
    vault.lock();
    let accounts = CloudAccounts::new(vault.clone(), mock.config(free_loopback_port()));
    let error = accounts.sign_out().unwrap_err();
    assert!(error.contains("Cannot sign out"), "error: {error}");
    assert!(matches!(accounts.status(), CloudStatus::Error(_)));
    vault.unlock(Some(PASS)).unwrap();
    // The entry is still in the Vault, so nothing was silently discarded.
    assert!(session::load_session(&vault).unwrap().is_some());
    accounts.sign_out().unwrap();
    assert_eq!(accounts.status(), CloudStatus::SignedOut);
    assert!(vault.list(None, None, None).unwrap().is_empty());
}

// ----- Refresh -------------------------------------------------------------

#[test]
fn refresh_if_needed_refreshes_near_expiry_persists_and_rotates_tokens() {
    let (_dir, vault) = test_vault();
    let mock = MockIdp::start(CLIENT_ID);
    let old_expiry = now_ms() + 30_000;
    seed_session(&vault, old_expiry, Some(FIXTURE_REFRESH));
    let accounts = CloudAccounts::new(vault.clone(), mock.config(free_loopback_port()));
    let CloudStatus::SignedIn(profile, expires_at_ms) = accounts.status() else {
        panic!("expected signed in");
    };
    assert_eq!(expires_at_ms, old_expiry);

    assert!(accounts.needs_refresh());
    assert_eq!(accounts.refresh_if_needed().unwrap(), true);

    let CloudStatus::SignedIn(profile_after, expires_after) = accounts.status() else {
        panic!("expected still signed in, got {:?}", accounts.status());
    };
    assert_eq!(profile_after, profile);
    assert!(expires_after > old_expiry);

    let token = mock.token_requests();
    assert_eq!(token.len(), 1);
    let form: HashMap<_, _> = token[0].form.iter().cloned().collect();
    assert_eq!(form["grant_type"], "refresh_token");
    assert_eq!(form["refresh_token"], FIXTURE_REFRESH);
    assert_eq!(form["client_id"], CLIENT_ID);

    let stored = session::load_session(&vault).unwrap().unwrap();
    assert_eq!(stored.access.as_str(), REFRESHED_ACCESS);
    assert_eq!(
        stored.refresh_token.as_ref().map(|token| token.as_str()),
        Some(ROTATED_REFRESH)
    );
    assert_eq!(stored.expires_at_ms, expires_after);
    assert_eq!(stored.profile, profile);

    // Fresh token: no further network call.
    let count = mock.request_count();
    assert!(!accounts.needs_refresh());
    assert_eq!(accounts.refresh_if_needed().unwrap(), false);
    assert_eq!(mock.request_count(), count);
}

#[test]
fn refresh_is_never_attempted_when_signed_out() {
    let (_dir, vault) = test_vault();
    let mock = MockIdp::start(CLIENT_ID);
    let accounts = CloudAccounts::new(vault, mock.config(free_loopback_port()));
    assert_eq!(accounts.status(), CloudStatus::SignedOut);
    assert!(!accounts.needs_refresh());
    assert_eq!(accounts.refresh_if_needed().unwrap(), false);
    assert_eq!(mock.request_count(), 0);
}

#[test]
fn refresh_invalid_grant_signs_out_and_reports_session_expired() {
    let (_dir, vault) = test_vault();
    let mock = MockIdp::start(CLIENT_ID);
    mock.set_refresh_outcome(RefreshBehavior::InvalidGrant);
    seed_session(&vault, now_ms() - 5_000, Some(FIXTURE_REFRESH));
    let accounts = CloudAccounts::new(vault.clone(), mock.config(free_loopback_port()));
    let error = accounts.refresh_if_needed().unwrap_err();
    assert_eq!(error, SESSION_EXPIRED);
    assert!(error.contains("Session expired — sign in again"));
    let CloudStatus::Error(message) = accounts.status() else {
        panic!("expected error, got {:?}", accounts.status());
    };
    assert_eq!(message, SESSION_EXPIRED);
    assert!(vault.list(None, None, None).unwrap().is_empty());
    assert_eq!(mock.token_requests().len(), 1);
}

#[test]
fn refresh_transient_failure_keeps_the_session_signed_in() {
    let (_dir, vault) = test_vault();
    let mock = MockIdp::start(CLIENT_ID);
    mock.set_refresh_outcome(RefreshBehavior::ServerError);
    let expiry = now_ms() - 5_000;
    seed_session(&vault, expiry, Some(FIXTURE_REFRESH));
    let accounts = CloudAccounts::new(vault.clone(), mock.config(free_loopback_port()));
    let error = accounts.refresh_if_needed().unwrap_err();
    assert!(
        error.contains("HTTP 500") || error.contains("Sign-in failed"),
        "error: {error}"
    );
    assert_eq!(
        accounts.status(),
        CloudStatus::SignedIn(fixture_profile(), expiry)
    );
    let stored = session::load_session(&vault).unwrap().unwrap();
    assert_eq!(stored.access.as_str(), "fixture-old-access");
    assert_eq!(
        stored.refresh_token.as_ref().map(|token| token.as_str()),
        Some(FIXTURE_REFRESH)
    );
}

#[test]
fn reload_schedules_a_background_refresh_only_for_a_near_expiry_session() {
    let (_dir, vault) = test_vault();
    let mock = MockIdp::start(CLIENT_ID);
    seed_session(&vault, now_ms() + 30_000, Some(FIXTURE_REFRESH));
    let accounts = CloudAccounts::new(vault.clone(), mock.config(free_loopback_port()));
    assert_eq!(
        accounts.status(),
        CloudStatus::SignedIn(
            fixture_profile(),
            session::load_session(&vault)
                .unwrap()
                .unwrap()
                .expires_at_ms
        )
    );
    accounts.reload();
    assert!(
        wait_until(Duration::from_secs(3), || accounts.status()
            == CloudStatus::SignedIn(
                fixture_profile(),
                session::load_session(&vault)
                    .unwrap()
                    .unwrap()
                    .expires_at_ms
            )
            && session::load_session(&vault)
                .unwrap()
                .unwrap()
                .access
                .as_str()
                == REFRESHED_ACCESS),
        "background refresh did not land; status {:?}",
        accounts.status()
    );
    assert_eq!(mock.token_requests().len(), 1);

    // A fresh session does not trigger any network work on reload.
    let (_dir2, vault2) = test_vault();
    seed_session(&vault2, now_ms() + 3_600_000, Some(FIXTURE_REFRESH));
    let fresh = CloudAccounts::new(vault2, mock.config(free_loopback_port()));
    let before = mock.request_count();
    fresh.reload();
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(mock.request_count(), before);
}

// ----- Optional relay /v1/me -----------------------------------------------

#[test]
fn me_calls_the_relay_with_the_bearer_token_and_updates_the_profile() {
    let (_dir, vault) = test_vault();
    let mock = MockIdp::start(CLIENT_ID);
    seed_session(&vault, now_ms() + 3_600_000, Some(FIXTURE_REFRESH));
    mock.set_me(json!({
        "sub": FIXTURE_SUB,
        "email": "ada@example.test",
        "name": "Ada Byron",
        "picture": FIXTURE_PICTURE,
    }));
    let accounts = CloudAccounts::new(vault.clone(), mock.config(free_loopback_port()));
    let profile = accounts.me().unwrap();
    assert_eq!(profile.name, "Ada Byron");
    let me_request = mock
        .requests()
        .into_iter()
        .find(|request| request.path == "/v1/me")
        .expect("/v1/me was requested");
    assert!(me_request
        .headers
        .to_ascii_lowercase()
        .contains(&format!("bearer {}", "fixture-old-access").to_ascii_lowercase()));
    let CloudStatus::SignedIn(current, _) = accounts.status() else {
        panic!("expected signed in");
    };
    assert_eq!(current.name, "Ada Byron");
    assert_eq!(
        session::load_session(&vault).unwrap().unwrap().profile.name,
        "Ada Byron"
    );

    // Signed out: clear error and no network.
    let (_dir2, empty) = test_vault();
    let signed_out = CloudAccounts::new(empty, mock.config(free_loopback_port()));
    let before = mock.request_count();
    assert_eq!(signed_out.me().unwrap_err(), "Not signed in.");
    assert_eq!(mock.request_count(), before);
}

#[test]
fn refresh_grant_error_is_classified() {
    let mock = MockIdp::start(CLIENT_ID);
    let config = mock.config(free_loopback_port());
    let discovery = oidc::discover(&config).unwrap();
    // Unknown refresh token is accepted only as the fixture one.
    let result = oidc::refresh_tokens(&config, &discovery, "other-token");
    assert!(matches!(result, Err(GrantError::InvalidGrant(_))));
    mock.set_refresh_outcome(RefreshBehavior::ServerError);
    let result = oidc::refresh_tokens(&config, &discovery, FIXTURE_REFRESH);
    assert!(matches!(result, Err(GrantError::Other(_))));
    let flow_err = FlowError::Message("x".into());
    assert_eq!(flow_err, FlowError::Message("x".into()));
}
