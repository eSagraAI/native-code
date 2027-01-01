#![allow(dead_code)]

use async_trait::async_trait;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request, StatusCode};
use axum::Router;
use nativecode_relay::auth::{AuthError, TokenVerifier, User};
use nativecode_relay::router;
use nativecode_relay::{AppState, Limits, MemoryStore};
use serde_json::Value;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use tower::ServiceExt;

/// Fixed, public X25519 test key (32 bytes, base64url) for machine registration.
pub const PUBLIC_KEY: &str = "j0DFrbaPJWJK5bIU6nZ6bslNgp09e14a0bpvPiE4KF8";

pub struct StaticVerifier {
    users: HashMap<String, User>,
}

impl StaticVerifier {
    pub fn new(entries: &[(&str, &str)]) -> Self {
        let users = entries
            .iter()
            .map(|(token, sub)| ((*token).to_string(), test_user(sub)))
            .collect();
        Self { users }
    }
}

#[async_trait]
impl TokenVerifier for StaticVerifier {
    async fn verify_user(&self, token: &str) -> Result<User, AuthError> {
        self.users
            .get(token)
            .cloned()
            .ok_or(AuthError::Invalid("unknown test token"))
    }
}

pub fn test_user(sub: &str) -> User {
    User {
        sub: sub.to_string(),
        email: Some(format!("{sub}@example.test")),
        name: Some(format!("User {sub}")),
        picture: None,
    }
}

pub fn test_app(users: &[(&str, &str)]) -> (Router, Arc<MemoryStore>) {
    test_app_with_limits(users, Limits::default())
}

pub fn test_app_with_limits(users: &[(&str, &str)], limits: Limits) -> (Router, Arc<MemoryStore>) {
    let store = Arc::new(MemoryStore::new());
    let verifier: Arc<dyn TokenVerifier> = Arc::new(StaticVerifier::new(users));
    let state = AppState::with_limits(store.clone(), verifier, limits);
    (router(state), store)
}

pub struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|error| {
            panic!(
                "expected JSON body, got {:?}: {error}",
                String::from_utf8_lossy(&self.body)
            )
        })
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

pub async fn send(app: &Router, request: Request<Body>) -> Reply {
    let response = app.clone().oneshot(request).await.expect("infallible");
    let status = response.status();
    let headers = response.headers().clone();
    let body = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("response body")
        .to_vec();
    Reply {
        status,
        headers,
        body,
    }
}

pub fn get(path: &str) -> Request<Body> {
    Request::builder()
        .method("GET")
        .uri(path)
        .body(Body::empty())
        .unwrap()
}

pub fn delete(path: &str) -> Request<Body> {
    Request::builder()
        .method("DELETE")
        .uri(path)
        .body(Body::empty())
        .unwrap()
}

pub fn with_bearer(mut request: Request<Body>, token: &str) -> Request<Body> {
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {token}").parse().expect("header value"),
    );
    request
}

pub fn with_raw_authorization(mut request: Request<Body>, value: &str) -> Request<Body> {
    request
        .headers_mut()
        .insert("authorization", value.parse().expect("header value"));
    request
}

pub fn with_header(mut request: Request<Body>, name: &str, value: &str) -> Request<Body> {
    let name = axum::http::HeaderName::from_bytes(name.as_bytes()).expect("header name");
    let value = value.parse().expect("header value");
    request.headers_mut().insert(name, value);
    request
}

/// Simulates the TCP peer address as if `into_make_service_with_connect_info`
/// had populated `ConnectInfo<SocketAddr>`.
pub fn with_peer(mut request: Request<Body>, peer: SocketAddr) -> Request<Body> {
    request.extensions_mut().insert(ConnectInfo(peer));
    request
}

pub fn post_json(path: &str, body: &Value) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(path)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

pub fn machine_body(name: &str) -> Value {
    serde_json::json!({
        "name": name,
        "platform": "macos",
        "arch": "arm64",
        "host_version": "0.9.5",
        "public_key": PUBLIC_KEY,
    })
}
