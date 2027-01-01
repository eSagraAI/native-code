//! HTTP API and WebSocket entry points.
use crate::auth::{AuthError, TokenVerifier, User};
use crate::limits::{resolve_client_ip, retry_after_seconds, ClientIp, Limits, RateLimits};
use crate::relay::{self, Hubs};
use crate::store::{hash_machine_token, Machine, NewMachine, Store, StoreError};
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get};
use axum::{Json, Router};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use chrono::{DateTime, Utc};
use native_code_cloud_protocol::HostPublicKey;
use native_code_cloud_protocol::MAX_FRAME_BYTES;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

/// Maximum JSON request body accepted by the HTTP API.
const MAX_JSON_BYTES: usize = 64 * 1024;
const MAX_NAME_CHARS: usize = 120;
const MAX_PLATFORM_CHARS: usize = 40;

/// Shared state for every route.
#[derive(Clone)]
pub struct AppState {
    pub store: Arc<dyn Store>,
    pub verifier: Arc<dyn TokenVerifier>,
    pub hubs: Hubs,
    pub limits: RateLimits,
}

impl AppState {
    pub fn new(store: Arc<dyn Store>, verifier: Arc<dyn TokenVerifier>) -> Self {
        Self::with_limits(store, verifier, Limits::default())
    }

    pub fn with_limits(
        store: Arc<dyn Store>,
        verifier: Arc<dyn TokenVerifier>,
        limits: Limits,
    ) -> Self {
        Self {
            store,
            verifier,
            hubs: Hubs::new(),
            limits: RateLimits::new(limits),
        }
    }
}

/// Builds the complete HTTP + WebSocket router.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/v1/health", get(health))
        .route("/v1/me", get(me))
        .route("/v1/machines", get(list_machines).post(create_machine))
        .route("/v1/machines/{id}", delete(delete_machine))
        .route("/v1/relay/machine", get(relay_machine))
        .route("/v1/relay/client", get(relay_client))
        .fallback(fallback)
        .layer(DefaultBodyLimit::max(MAX_JSON_BYTES))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            http_rate_limit,
        ))
        .with_state(state)
}

/// Overall per-IP HTTP rate limit, keyed by the resolved client address.
async fn http_rate_limit(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0.ip());
    let ip = resolve_client_ip(request.headers(), peer);
    match state.limits.check_http(ip) {
        Ok(()) => next.run(request).await,
        Err(retry) => ApiError::rate_limited(retry).into_response(),
    }
}

/// Error body: `{"error":"<code>","message":"<text>"}`.
#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    code: &'static str,
    message: String,
    retry_after: Option<u64>,
}

impl ApiError {
    fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            retry_after: None,
        }
    }

    fn rate_limited(retry_after: Duration) -> Self {
        let seconds = retry_after_seconds(retry_after);
        let mut error = Self::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            format!("Rate limit exceeded. Try again in {seconds} second(s)."),
        );
        error.retry_after = Some(seconds);
        error
    }

    fn machine_limit(limit: usize) -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            "machine_limit",
            format!("Machine limit reached: at most {limit} machine(s) per account"),
        )
    }

    fn invalid(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "invalid_request", message)
    }

    fn unauthorized() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "Missing or invalid bearer token",
        )
    }

    fn forbidden(message: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, "forbidden", message)
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", message)
    }

    fn offline() -> Self {
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "machine_offline",
            "The machine is offline",
        )
    }

    fn too_many_connections() -> Self {
        Self::new(
            StatusCode::TOO_MANY_REQUESTS,
            "too_many_connections",
            "Too many concurrent relay connections",
        )
    }

    fn auth_unavailable() -> Self {
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "auth_unavailable",
            "Could not verify the access token with the identity provider",
        )
    }

    fn internal() -> Self {
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal_error",
            "Internal error",
        )
    }
}

#[derive(Serialize)]
struct ErrorBody {
    error: &'static str,
    message: String,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = self.status;
        let retry_after = self.retry_after;
        let mut response = (
            status,
            Json(ErrorBody {
                error: self.code,
                message: self.message,
            }),
        )
            .into_response();
        if status == StatusCode::UNAUTHORIZED {
            response
                .headers_mut()
                .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }
        if let Some(seconds) = retry_after {
            if let Ok(value) = HeaderValue::from_str(&seconds.to_string()) {
                response.headers_mut().insert(header::RETRY_AFTER, value);
            }
        }
        response
    }
}

fn store_failed(error: StoreError) -> ApiError {
    log::error!("store operation failed: {error}");
    ApiError::internal()
}

/// Strict `Authorization: Bearer <token>` extraction: one header, exact scheme.
fn bearer_token(headers: &HeaderMap) -> Result<&str, ApiError> {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let value = values.next().ok_or_else(ApiError::unauthorized)?;
    if values.next().is_some() {
        return Err(ApiError::unauthorized());
    }
    let text = value.to_str().map_err(|_| ApiError::unauthorized())?;
    let token = text
        .strip_prefix("Bearer ")
        .ok_or_else(ApiError::unauthorized)?;
    if token.is_empty()
        || token
            .bytes()
            .any(|byte| byte.is_ascii_control() || byte.is_ascii_whitespace())
    {
        return Err(ApiError::unauthorized());
    }
    Ok(token)
}

async fn authenticate_user(state: &AppState, headers: &HeaderMap) -> Result<User, ApiError> {
    let token = bearer_token(headers)?;
    state
        .verifier
        .verify_user(token)
        .await
        .map_err(|error| match error {
            AuthError::Invalid(reason) => {
                log::debug!("rejected access token: {reason}");
                ApiError::unauthorized()
            }
            AuthError::Unavailable => ApiError::auth_unavailable(),
        })
}

/// User authentication with the per-IP auth-failure backoff used by
/// `/v1/me` and `/v1/relay/client`. Success resets the IP's failures.
async fn authenticate_with_backoff(
    state: &AppState,
    headers: &HeaderMap,
    ip: IpAddr,
) -> Result<User, ApiError> {
    if let Some(retry) = state.limits.auth_blocked(ip) {
        return Err(ApiError::rate_limited(retry));
    }
    match authenticate_user(state, headers).await {
        Ok(user) => {
            state.limits.record_auth_success(ip);
            Ok(user)
        }
        Err(error) if error.status == StatusCode::UNAUTHORIZED => {
            if let Some(retry) = state.limits.record_auth_failure(ip) {
                Err(ApiError::rate_limited(retry))
            } else {
                Err(error)
            }
        }
        Err(error) => Err(error),
    }
}

fn check_machine_mutation(state: &AppState, owner_sub: &str) -> Result<(), ApiError> {
    state
        .limits
        .check_machine_mutation(owner_sub)
        .map_err(ApiError::rate_limited)
}

fn check_connection_cap(state: &AppState, owner_sub: &str) -> Result<(), ApiError> {
    let (user, total) = state.hubs.connection_count(owner_sub);
    if user >= relay::MAX_CONNECTIONS_PER_USER || total >= relay::MAX_CONNECTIONS_TOTAL {
        return Err(ApiError::too_many_connections());
    }
    Ok(())
}

fn json_body<T: DeserializeOwned>(payload: Result<Json<T>, JsonRejection>) -> Result<T, ApiError> {
    match payload {
        Ok(Json(value)) => Ok(value),
        Err(rejection) => {
            let status = rejection.status();
            if status == StatusCode::PAYLOAD_TOO_LARGE {
                Err(ApiError::new(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "payload_too_large",
                    "Request body is too large",
                ))
            } else {
                Err(ApiError::invalid("Invalid JSON body"))
            }
        }
    }
}

async fn health() -> Json<serde_json::Value> {
    Json(json!({
        "ok": true,
        "service": "nativecode-relay",
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

async fn me(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
) -> Result<Json<User>, ApiError> {
    let user = authenticate_with_backoff(&state, &headers, ip).await?;
    Ok(Json(user))
}

#[derive(Deserialize)]
struct CreateMachineRequest {
    name: String,
    platform: String,
    arch: String,
    host_version: String,
    public_key: String,
}

#[derive(Serialize)]
struct CreatedMachine {
    id: Uuid,
    name: String,
    machine_token: String,
    public_key: String,
    created_at: DateTime<Utc>,
}

fn validate_machine_fields(request: &CreateMachineRequest) -> Result<(), ApiError> {
    if request.name.trim().is_empty() {
        return Err(ApiError::invalid("name is required"));
    }
    if request.name.chars().count() > MAX_NAME_CHARS {
        return Err(ApiError::invalid("name must be at most 120 characters"));
    }
    if request.platform.chars().count() > MAX_PLATFORM_CHARS {
        return Err(ApiError::invalid("platform must be at most 40 characters"));
    }
    if request.arch.chars().count() > MAX_PLATFORM_CHARS {
        return Err(ApiError::invalid("arch must be at most 40 characters"));
    }
    if request.host_version.chars().count() > MAX_PLATFORM_CHARS {
        return Err(ApiError::invalid(
            "host_version must be at most 40 characters",
        ));
    }
    Ok(())
}

fn canonical_public_key(raw: &str) -> Result<String, ApiError> {
    HostPublicKey::from_base64url(raw)
        .map(|key| key.to_base64url())
        .map_err(|_| {
            ApiError::invalid("public_key must be a canonical base64url-encoded 32-byte X25519 key")
        })
}

fn generate_machine_token() -> String {
    let bytes: [u8; 32] = rand::random();
    URL_SAFE_NO_PAD.encode(bytes)
}

async fn create_machine(
    State(state): State<AppState>,
    headers: HeaderMap,
    payload: Result<Json<CreateMachineRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<CreatedMachine>), ApiError> {
    let user = authenticate_user(&state, &headers).await?;
    check_machine_mutation(&state, &user.sub)?;
    let body = json_body(payload)?;
    let public_key = canonical_public_key(&body.public_key)?;
    validate_machine_fields(&body)?;
    let max_machines = state.limits.limits().max_machines_per_account;
    if state
        .store
        .count_machines(&user.sub)
        .await
        .map_err(store_failed)?
        >= max_machines
    {
        return Err(ApiError::machine_limit(max_machines));
    }

    let machine_token = generate_machine_token();
    let token_hash = hash_machine_token(&machine_token);
    let new_machine = NewMachine {
        owner_sub: user.sub,
        name: body.name,
        platform: body.platform,
        arch: body.arch,
        host_version: body.host_version,
        public_key,
        token_hash,
        created_at: Utc::now(),
    };
    let machine = state
        .store
        .create_machine(new_machine)
        .await
        .map_err(store_failed)?;
    Ok((
        StatusCode::CREATED,
        Json(CreatedMachine {
            id: machine.id,
            name: machine.name,
            machine_token,
            public_key: machine.public_key,
            created_at: machine.created_at,
        }),
    ))
}

#[derive(Serialize)]
struct MachineView {
    id: Uuid,
    name: String,
    platform: String,
    arch: String,
    host_version: String,
    public_key: String,
    online: bool,
    last_seen_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
}

#[derive(Serialize)]
struct MachineList {
    machines: Vec<MachineView>,
}

fn machine_view(machine: Machine, online: bool) -> MachineView {
    MachineView {
        id: machine.id,
        name: machine.name,
        platform: machine.platform,
        arch: machine.arch,
        host_version: machine.host_version,
        public_key: machine.public_key,
        online,
        last_seen_at: machine.last_seen_at,
        created_at: machine.created_at,
    }
}

async fn list_machines(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<MachineList>, ApiError> {
    let user = authenticate_user(&state, &headers).await?;
    let machines = state
        .store
        .list_machines(&user.sub)
        .await
        .map_err(store_failed)?;
    let views = machines
        .into_iter()
        .map(|machine| {
            let online = state.hubs.is_online(machine.id);
            machine_view(machine, online)
        })
        .collect();
    Ok(Json(MachineList { machines: views }))
}

async fn delete_machine(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let user = authenticate_user(&state, &headers).await?;
    check_machine_mutation(&state, &user.sub)?;
    let id = Uuid::parse_str(&id).map_err(|_| ApiError::invalid("invalid machine id"))?;
    let deleted = state
        .store
        .delete_machine(id, &user.sub)
        .await
        .map_err(store_failed)?;
    if !deleted {
        return Err(ApiError::not_found("machine not found"));
    }
    state
        .hubs
        .close_machine(id, relay::CLOSE_MACHINE_DELETED, "machine deleted");
    Ok(StatusCode::NO_CONTENT)
}

/// WebSocket upgrade limits shared by both relay endpoints.
fn upgrade(ws: WebSocketUpgrade) -> WebSocketUpgrade {
    ws.max_message_size(MAX_FRAME_BYTES)
        .max_frame_size(MAX_FRAME_BYTES)
}

/// `GET /v1/relay/machine`: host socket authenticated by its machine token.
async fn relay_machine(
    State(state): State<AppState>,
    headers: HeaderMap,
    ws: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Result<Response, ApiError> {
    let token = bearer_token(&headers)?;
    let token_hash = hash_machine_token(token);
    state
        .limits
        .check_machine_token(&token_hash)
        .map_err(ApiError::rate_limited)?;
    let machine = state
        .store
        .machine_by_token_hash(&token_hash)
        .await
        .map_err(store_failed)?
        .ok_or_else(ApiError::unauthorized)?;
    check_connection_cap(&state, &machine.owner_sub)?;
    let Ok(ws) = ws else {
        return Ok(ApiError::new(
            StatusCode::UPGRADE_REQUIRED,
            "upgrade_required",
            "A WebSocket upgrade is required for this endpoint",
        )
        .into_response());
    };
    Ok(upgrade(ws).on_upgrade(move |socket| async move {
        relay::serve_machine(state, machine.id, machine.owner_sub, socket).await;
    }))
}

#[derive(Deserialize)]
struct ClientQuery {
    machine: Option<String>,
}

fn client_query(
    query: Result<Query<ClientQuery>, QueryRejection>,
) -> Result<ClientQuery, ApiError> {
    query
        .map(|Query(query)| query)
        .map_err(|_| ApiError::invalid("invalid query string"))
}

/// `GET /v1/relay/client?machine={id}`: desktop socket authenticated by user JWT.
async fn relay_client(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    query: Result<Query<ClientQuery>, QueryRejection>,
    ws: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Result<Response, ApiError> {
    let user = authenticate_with_backoff(&state, &headers, ip).await?;
    let query = client_query(query)?;
    let raw_id = query
        .machine
        .ok_or_else(|| ApiError::invalid("machine query parameter is required"))?;
    let machine_id =
        Uuid::parse_str(&raw_id).map_err(|_| ApiError::invalid("machine must be a UUID"))?;
    let machine = state
        .store
        .machine(machine_id)
        .await
        .map_err(store_failed)?
        .ok_or_else(|| ApiError::not_found("machine not found"))?;
    if machine.owner_sub != user.sub {
        return Err(ApiError::forbidden("machine belongs to another account"));
    }
    if !state.hubs.is_online(machine_id) {
        return Err(ApiError::offline());
    }
    check_connection_cap(&state, &user.sub)?;
    let Ok(ws) = ws else {
        return Ok(ApiError::new(
            StatusCode::UPGRADE_REQUIRED,
            "upgrade_required",
            "A WebSocket upgrade is required for this endpoint",
        )
        .into_response());
    };
    Ok(upgrade(ws).on_upgrade(move |socket| async move {
        relay::serve_client(state, machine_id, user.sub, socket).await;
    }))
}

async fn fallback() -> ApiError {
    ApiError::not_found("endpoint not found")
}
