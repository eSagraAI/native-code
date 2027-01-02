//! OIDC Authorization Code + PKCE (S256) with a loopback callback listener.
//!
//! Everything here is blocking and UI-independent: discovery, browser opening
//! (through an injected opener), the 127.0.0.1 callback page, the token
//! exchange, ID token/profile parsing and token refresh. Tokens are kept in
//! memory only for the duration of a flow and are never logged.
use super::config::CloudConfig;
use super::pkce;
use super::types::CloudProfile;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use serde::Deserialize;
use serde_json::Value;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use url::Url;
use zeroize::Zeroizing;

const HTTP_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_HTTP_BYTES: u64 = 256 * 1024;
const MAX_ERROR_BODY: u64 = 8 * 1024;
const MAX_CALLBACK_REQUEST: usize = 16 * 1024;
const CALLBACK_POLL: Duration = Duration::from_millis(15);
const DEFAULT_EXPIRES_IN_SECONDS: u64 = 3600;
const CLOCK_SKEW_MS: i64 = 60_000;

/// The OIDC discovery document fields the app uses.
#[derive(Clone, Debug, Deserialize)]
pub struct Discovery {
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    #[serde(default)]
    pub userinfo_endpoint: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    pub end_session_endpoint: Option<String>,
}

/// Token endpoint payload. No `Debug`: it carries bearer tokens.
pub(crate) struct TokenResponse {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub id_token: Option<String>,
    pub expires_in: Option<u64>,
}

/// Why a token grant failed. `InvalidGrant` is the IdP saying the code or
/// refresh token is expired, reused or revoked; everything else is transient
/// or a configuration error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GrantError {
    InvalidGrant(String),
    Other(String),
}

/// A successful sign-in ready to be persisted by the service.
pub struct AuthorizedSession {
    pub access: Zeroizing<String>,
    pub refresh_token: Option<Zeroizing<String>>,
    pub expires_at_ms: i64,
    pub profile: CloudProfile,
}

/// A sign-in flow either completes, is cancelled by the user, or fails with a
/// message the UI shows inline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FlowError {
    Cancelled,
    Message(String),
}

fn http_agent(timeout: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(timeout)
        .timeout_read(timeout)
        .timeout_write(timeout)
        .timeout(timeout)
        .redirects(0)
        .build()
}

fn read_bounded(response: ureq::Response, limit: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Cannot read the sign-in service response: {error}"))?;
    if bytes.len() as u64 > limit {
        return Err("The sign-in service response was too large.".into());
    }
    Ok(bytes)
}

pub(super) fn transport_detail(error: &ureq::Transport) -> String {
    let message = error
        .message()
        .map(str::trim)
        .filter(|message| !message.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            // IO errors carry no `message`, only a source (reset, timeout, TLS).
            std::error::Error::source(error)
                .map(|source| source.to_string())
                .map(|text| text.trim().to_owned())
                .filter(|text| !text.is_empty())
        })
        .unwrap_or_else(|| "connection failed".to_owned());
    message.chars().take(160).collect()
}

fn offline_error(error: &ureq::Transport) -> String {
    format!(
        "Cannot reach the sign-in service ({}). Check your connection and try again.",
        transport_detail(error)
    )
}

fn response_detail(body: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(body);
    let value = serde_json::from_str::<Value>(&text).ok();
    let detail = value
        .as_ref()
        .and_then(|value| {
            value
                .get("error_description")
                .and_then(Value::as_str)
                .or_else(|| value.pointer("/error/message").and_then(Value::as_str))
                .or_else(|| value.get("message").and_then(Value::as_str))
                .or_else(|| value.get("error").and_then(Value::as_str))
        })
        .or_else(|| text.lines().next())
        .map(str::trim)
        .filter(|detail| !detail.is_empty())
        .map(|detail| detail.chars().take(200).collect::<String>());
    detail
}

/// Prompts/e-mail/etc. from the IdP are untrusted text shown in HTML pages.
fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

const CALLBACK_CSS: &str = r#"*{box-sizing:border-box}html,body{min-height:100%;margin:0}body{background:#0a0a0c;background-image:radial-gradient(720px 380px at 50% -12%,#202027 0%,rgba(10,10,12,0) 68%);color:#f4f4f5;font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,Helvetica,Arial,sans-serif;display:flex;align-items:center;justify-content:center;padding:24px;-webkit-font-smoothing:antialiased}.card{width:100%;max-width:400px;text-align:center;padding:30px 28px 26px;border-radius:20px;border:1px solid rgba(255,255,255,.09);background:linear-gradient(180deg,rgba(255,255,255,.055),rgba(255,255,255,.018));box-shadow:0 28px 70px -28px rgba(0,0,0,.85),inset 0 1px 0 rgba(255,255,255,.06);animation:rise .32s cubic-bezier(.2,.7,.2,1) both}@keyframes rise{from{opacity:0;transform:translateY(8px)}to{opacity:1;transform:none}}@media (prefers-reduced-motion:reduce){.card{animation:none}}.brand{display:inline-flex;align-items:center;gap:8px;margin-bottom:22px;font-size:12px;font-weight:600;letter-spacing:.01em;color:#a1a1aa}.brand-mark{display:inline-flex;align-items:center;justify-content:center;width:20px;height:20px;border-radius:6px;background:rgba(255,255,255,.1);border:1px solid rgba(255,255,255,.12);color:#f4f4f5;font-size:11px;font-weight:700}.mark{width:56px;height:56px;margin:0 auto 18px;border-radius:17px;display:flex;align-items:center;justify-content:center;background:linear-gradient(145deg,rgba(255,255,255,.13),rgba(255,255,255,.025));border:1px solid rgba(255,255,255,.13);box-shadow:0 14px 30px -18px rgba(0,0,0,.9)}.mark.ok{color:#34d399;background:linear-gradient(145deg,rgba(52,211,153,.18),rgba(52,211,153,.04));border-color:rgba(52,211,153,.28)}.mark.bad{color:#f87171;background:linear-gradient(145deg,rgba(248,113,113,.16),rgba(248,113,113,.04));border-color:rgba(248,113,113,.28)}.eyebrow{margin:0 0 6px;font-size:11px;font-weight:600;text-transform:uppercase;letter-spacing:.09em;color:#8b8b95}h1{margin:0 0 10px;font-size:21px;line-height:1.28;font-weight:600;letter-spacing:-.01em;color:#fafafa}.message{margin:0;font-size:14px;line-height:1.55;color:#a1a1aa}.hint{margin-top:20px;padding-top:16px;border-top:1px solid rgba(255,255,255,.07);font-size:12px;line-height:1.5;color:#71717a}"#;

fn callback_page(success: bool, title: &str, message: &str) -> String {
    let (tone, icon, role, hint) = if success {
        (
            "ok",
            r#"<svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m5 12.5 4.2 4.2L19 7"/></svg>"#,
            "status",
            "You can close this tab now — Native Code updates on its own.",
        )
    } else {
        (
            "bad",
            r#"<svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="9"/><path d="M12 7.5v5.5"/><circle cx="12" cy="16.5" r=".9" fill="currentColor" stroke="none"/></svg>"#,
            "alert",
            "Return to Native Code and try again.",
        )
    };
    format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta name="color-scheme" content="dark"><title>{title} · Native Code</title><style>{css}</style></head><body><main class="card" role="{role}" aria-live="polite"><div class="brand"><span class="brand-mark">N</span><span>Native Code</span></div><div class="mark {tone}">{icon}</div><p class="eyebrow">Native Code account</p><h1>{title}</h1><p class="message">{message}</p><div class="hint">{hint}</div></main></body></html>"#,
        css = CALLBACK_CSS,
        role = role,
        tone = tone,
        icon = icon,
        title = escape_html(title),
        message = escape_html(message),
        hint = escape_html(hint),
    )
}

fn respond(stream: &mut TcpStream, status: u16, reason: &str, body: &str) -> std::io::Result<()> {
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes())?;
    stream.flush()
}

fn oauth_error_message(error: &str, description: Option<&str>) -> String {
    if let Some(description) = description.map(str::trim).filter(|d| !d.is_empty()) {
        return description.chars().take(240).collect();
    }
    match error {
        "access_denied" => "Sign-in was denied. You can try again or continue in local.".to_owned(),
        "login_required" => "Sign-in requires you to log in at the identity provider.".to_owned(),
        "consent_required" => "Sign-in requires consent at the identity provider.".to_owned(),
        "interaction_required" => {
            "The identity provider needs more interaction to finish signing in.".to_owned()
        }
        "invalid_request" => {
            "The sign-in request was rejected by the identity provider.".to_owned()
        }
        "server_error" => "The identity provider reported a server error. Try again.".to_owned(),
        "temporarily_unavailable" => {
            "The identity provider is temporarily unavailable. Try again.".to_owned()
        }
        other => format!(
            "Sign-in failed at the identity provider ({}).",
            other.chars().take(80).collect::<String>()
        ),
    }
}

/// GET `{issuer}/.well-known/openid-configuration`.
pub fn discover(config: &CloudConfig) -> Result<Discovery, String> {
    let agent = http_agent(HTTP_TIMEOUT);
    let response = match agent
        .get(&config.discovery_url())
        .set("Accept", "application/json")
        .call()
    {
        Ok(response) => response,
        Err(ureq::Error::Status(status, response)) => {
            let body = read_bounded(response, MAX_ERROR_BODY).unwrap_or_default();
            return Err(match response_detail(&body) {
                Some(detail) => format!("Sign-in service error (HTTP {status}): {detail}"),
                None => format!("Sign-in service error (HTTP {status})."),
            });
        }
        Err(ureq::Error::Transport(error)) => return Err(offline_error(&error)),
    };
    let bytes = read_bounded(response, MAX_HTTP_BYTES)?;
    let discovery: Discovery = serde_json::from_slice(&bytes)
        .map_err(|_| "The sign-in service returned an invalid discovery document.".to_string())?;
    if discovery.issuer.trim().is_empty()
        || discovery.authorization_endpoint.trim().is_empty()
        || discovery.token_endpoint.trim().is_empty()
    {
        return Err("The sign-in service discovery is incomplete.".into());
    }
    for (name, endpoint) in [
        ("authorization", &discovery.authorization_endpoint),
        ("token", &discovery.token_endpoint),
    ] {
        let valid = Url::parse(endpoint)
            .map(|url| matches!(url.scheme(), "https" | "http"))
            .unwrap_or(false);
        if !valid {
            return Err(format!(
                "The sign-in service discovery has an invalid {name} endpoint."
            ));
        }
    }
    Ok(discovery)
}

/// Builds the IdP authorization URL with PKCE S256, state and nonce.
pub fn authorization_url(
    config: &CloudConfig,
    discovery: &Discovery,
    state: &str,
    nonce: &str,
    challenge: &str,
) -> Result<String, String> {
    let mut url = Url::parse(&discovery.authorization_endpoint)
        .map_err(|_| "The sign-in service returned an invalid authorization endpoint.")?;
    {
        let mut query = url.query_pairs_mut();
        query
            .append_pair("response_type", "code")
            .append_pair("client_id", &config.client_id)
            .append_pair("redirect_uri", &config.redirect_uri())
            .append_pair("scope", &config.scopes);
        let locale = config.ui_locales.trim();
        if !locale.is_empty() {
            query.append_pair("ui_locales", locale);
        }
        query
            .append_pair("state", state)
            .append_pair("nonce", nonce)
            .append_pair("code_challenge", challenge)
            .append_pair("code_challenge_method", "S256");
    }
    Ok(url.to_string())
}

fn parse_token_response(bytes: &[u8]) -> Result<TokenResponse, String> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|_| "The sign-in service returned an unreadable token response.".to_string())?;
    let access_token = value
        .get("access_token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .ok_or_else(|| "The sign-in service did not return an access token.".to_string())?
        .to_owned();
    if let Some(kind) = value
        .get("token_type")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|kind| !kind.is_empty())
    {
        if !kind.eq_ignore_ascii_case("bearer") {
            return Err("The sign-in service returned an unsupported token type.".into());
        }
    }
    let string_field = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    let expires_in = value.get("expires_in").and_then(|value| {
        value
            .as_u64()
            .or_else(|| value.as_f64().filter(|n| *n >= 0.0).map(|n| n as u64))
    });
    Ok(TokenResponse {
        access_token,
        refresh_token: string_field("refresh_token"),
        id_token: string_field("id_token"),
        expires_in,
    })
}

fn post_token(
    agent: &ureq::Agent,
    endpoint: &str,
    form: &[(&str, &str)],
) -> Result<TokenResponse, GrantError> {
    match agent
        .post(endpoint)
        .set("Accept", "application/json")
        .send_form(form)
    {
        Ok(response) => {
            let bytes = read_bounded(response, MAX_HTTP_BYTES).map_err(GrantError::Other)?;
            parse_token_response(&bytes).map_err(GrantError::Other)
        }
        Err(ureq::Error::Status(status, response)) => {
            let body = read_bounded(response, MAX_ERROR_BODY).unwrap_or_default();
            let value: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let code = value
                .get("error")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            let description = value
                .get("error_description")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|description| !description.is_empty())
                .map(|description| description.chars().take(200).collect::<String>());
            if code == "invalid_grant" {
                return Err(GrantError::InvalidGrant(description.unwrap_or_default()));
            }
            let detail = description
                .or_else(|| (!code.is_empty()).then(|| code.chars().take(80).collect::<String>()));
            Err(GrantError::Other(match detail {
                Some(detail) => format!("Sign-in failed (HTTP {status}): {detail}"),
                None => format!("Sign-in failed (HTTP {status})."),
            }))
        }
        Err(ureq::Error::Transport(error)) => Err(GrantError::Other(offline_error(&error))),
    }
}

/// Exchanges the authorization code and PKCE verifier for tokens.
pub fn exchange_code(
    config: &CloudConfig,
    discovery: &Discovery,
    code: &str,
    verifier: &str,
) -> Result<TokenResponse, String> {
    let agent = http_agent(HTTP_TIMEOUT);
    let redirect_uri = config.redirect_uri();
    let form = [
        ("grant_type", "authorization_code"),
        ("client_id", config.client_id.as_str()),
        ("code", code),
        ("code_verifier", verifier),
        ("redirect_uri", redirect_uri.as_str()),
    ];
    match post_token(&agent, &discovery.token_endpoint, &form) {
        Ok(tokens) => Ok(tokens),
        Err(GrantError::InvalidGrant(_)) => {
            Err("The sign-in code expired or was already used. Start again.".into())
        }
        Err(GrantError::Other(message)) => Err(message),
    }
}

/// Refreshes tokens with the stored refresh token.
pub fn refresh_tokens(
    config: &CloudConfig,
    discovery: &Discovery,
    refresh_token: &str,
) -> Result<TokenResponse, GrantError> {
    let agent = http_agent(HTTP_TIMEOUT);
    let form = [
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token),
        ("client_id", config.client_id.as_str()),
    ];
    post_token(&agent, &discovery.token_endpoint, &form)
}

/// Best-effort refresh-token revocation at `{issuer}/oauth/v2/revoke`.
///
/// Errors carry only a fixed message or HTTP status, never the token, so the
/// caller can ignore them without leaking secrets.
pub fn revoke_refresh_token(config: &CloudConfig, refresh_token: &str) -> Result<(), String> {
    let agent = http_agent(config.revoke_timeout);
    let endpoint = format!("{}/oauth/v2/revoke", config.issuer.trim_end_matches('/'));
    let form = [
        ("token", refresh_token),
        ("token_type_hint", "refresh_token"),
        ("client_id", config.client_id.as_str()),
    ];
    match agent
        .post(&endpoint)
        .set("Accept", "application/json")
        .send_form(&form)
    {
        Ok(_) => Ok(()),
        Err(ureq::Error::Status(status, _)) => {
            Err(format!("Token revocation failed (HTTP {status})."))
        }
        Err(ureq::Error::Transport(_)) => Err("Token revocation request failed.".into()),
    }
}

fn decode_id_token_claims(id_token: &str) -> Result<Value, String> {
    let malformed =
        || "The sign-in service returned a malformed ID token. Start again.".to_string();
    let payload = id_token.split('.').nth(1).ok_or_else(malformed)?;
    let payload = payload.trim_end_matches('=');
    if payload.is_empty() {
        return Err(malformed());
    }
    let bytes = URL_SAFE_NO_PAD.decode(payload).map_err(|_| malformed())?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| malformed())?;
    if !value.is_object() {
        return Err(malformed());
    }
    Ok(value)
}

fn same_issuer(left: &str, right: &str) -> bool {
    left.trim_end_matches('/') == right.trim_end_matches('/')
}

fn value_str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn profile_from_value(value: &Value) -> CloudProfile {
    let name = value_str(value, "name")
        .or_else(|| value_str(value, "preferred_username"))
        .unwrap_or("")
        .to_owned();
    CloudProfile {
        sub: value_str(value, "sub").unwrap_or("").to_owned(),
        email: value_str(value, "email").unwrap_or("").to_owned(),
        name,
        picture: value_str(value, "picture").map(str::to_owned),
    }
}

fn merge_profile(current: &mut CloudProfile, extra: &CloudProfile) {
    if current.email.is_empty() {
        current.email = extra.email.clone();
    }
    if current.name.is_empty() {
        current.name = extra.name.clone();
    }
    if current.picture.is_none() {
        current.picture = extra.picture.clone();
    }
}

fn validate_id_token_claims(
    claims: &Value,
    client_id: &str,
    issuer: &str,
    now_ms: i64,
) -> Result<(), String> {
    let invalid = || {
        "The sign-in service returned an ID token that failed validation. Start again.".to_string()
    };
    let Some(iss) = claims.get("iss").and_then(Value::as_str) else {
        return Err(invalid());
    };
    if !same_issuer(iss, issuer) {
        return Err(invalid());
    }
    let audience_matches = match claims.get("aud") {
        Some(Value::String(aud)) => aud == client_id,
        Some(Value::Array(list)) => list.iter().any(|item| item.as_str() == Some(client_id)),
        _ => false,
    };
    if !audience_matches {
        return Err(invalid());
    }
    let expires = claims
        .get("exp")
        .and_then(|value| value.as_i64().or_else(|| value.as_f64().map(|n| n as i64)));
    match expires {
        Some(expires) if expires.saturating_mul(1000).saturating_add(CLOCK_SKEW_MS) > now_ms => {}
        _ => return Err(invalid()),
    }
    Ok(())
}

fn fetch_userinfo(
    agent: &ureq::Agent,
    endpoint: &str,
    access_token: &str,
) -> Result<Value, String> {
    let authorization = format!("Bearer {access_token}");
    let response = match agent
        .get(endpoint)
        .set("Accept", "application/json")
        .set("Authorization", authorization.as_str())
        .call()
    {
        Ok(response) => response,
        Err(ureq::Error::Status(status, _)) => {
            return Err(format!(
                "The sign-in service rejected the profile request (HTTP {status})."
            ));
        }
        Err(ureq::Error::Transport(error)) => return Err(offline_error(&error)),
    };
    let bytes = read_bounded(response, MAX_HTTP_BYTES)?;
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|_| "The sign-in service returned an unreadable profile.".to_string())?;
    if !value.is_object() {
        return Err("The sign-in service returned an unreadable profile.".into());
    }
    Ok(value)
}

fn resolve_profile(
    agent: &ureq::Agent,
    config: &CloudConfig,
    discovery: &Discovery,
    tokens: &TokenResponse,
    expected_nonce: &str,
) -> Result<CloudProfile, String> {
    let now_ms = crate::time::now_ms() as i64;
    let mut profile = if let Some(id_token) = tokens.id_token.as_deref() {
        let claims = decode_id_token_claims(id_token)?;
        validate_id_token_claims(&claims, &config.client_id, &discovery.issuer, now_ms)?;
        if claims.get("nonce").and_then(Value::as_str) != Some(expected_nonce) {
            return Err(
                "The sign-in service returned an ID token that failed validation. Start again."
                    .into(),
            );
        }
        let profile = profile_from_value(&claims);
        if profile.sub.is_empty() {
            return Err("The sign-in service returned an ID token without a subject.".into());
        }
        Some(profile)
    } else {
        None
    };
    let needs_userinfo = profile.as_ref().is_none_or(|profile| {
        profile.email.is_empty() || profile.name.is_empty() || profile.picture.is_none()
    });
    if needs_userinfo {
        if let Some(endpoint) = discovery
            .userinfo_endpoint
            .as_deref()
            .map(str::trim)
            .filter(|endpoint| !endpoint.is_empty())
        {
            match fetch_userinfo(agent, endpoint, &tokens.access_token) {
                Ok(value) => {
                    let info = profile_from_value(&value);
                    match &mut profile {
                        Some(current) => merge_profile(current, &info),
                        None => {
                            if info.sub.is_empty() {
                                return Err("The sign-in service profile has no subject.".into());
                            }
                            profile = Some(info);
                        }
                    }
                }
                Err(error) => {
                    if profile.is_none() {
                        return Err(error);
                    }
                    // The ID token already identified the account; userinfo is
                    // optional enrichment.
                }
            }
        } else if profile.is_none() {
            return Err(
                "The sign-in service returned neither an ID token nor a userinfo endpoint.".into(),
            );
        }
    }
    let profile = profile
        .ok_or_else(|| "The sign-in service returned an account without a profile.".to_string())?;
    if profile.sub.is_empty() {
        return Err("The sign-in service returned an account without a subject.".into());
    }
    Ok(profile)
}

/// Best-effort profile refresh from a new ID token. A different subject or an
/// invalid token leaves the existing profile untouched.
pub fn profile_from_refreshed_id_token(
    id_token: &str,
    config: &CloudConfig,
    discovery: &Discovery,
    previous: &CloudProfile,
) -> CloudProfile {
    let Ok(claims) = decode_id_token_claims(id_token) else {
        return previous.clone();
    };
    let now_ms = crate::time::now_ms() as i64;
    if validate_id_token_claims(&claims, &config.client_id, &discovery.issuer, now_ms).is_err() {
        return previous.clone();
    }
    let mut profile = profile_from_value(&claims);
    if profile.sub.is_empty() || profile.sub != previous.sub {
        return previous.clone();
    }
    merge_profile(&mut profile, previous);
    profile
}

/// Calls the optional relay `/v1/me` endpoint with the access token to
/// validate the session. Returns the profile from the response.
pub fn fetch_me(config: &CloudConfig, access_token: &str) -> Result<CloudProfile, String> {
    let agent = http_agent(HTTP_TIMEOUT);
    let endpoint = format!("{}/v1/me", config.api_base.trim_end_matches('/'));
    let authorization = format!("Bearer {access_token}");
    let response = match agent
        .get(&endpoint)
        .set("Accept", "application/json")
        .set("Authorization", authorization.as_str())
        .call()
    {
        Ok(response) => response,
        Err(ureq::Error::Status(status, _)) => {
            return Err(if matches!(status, 401 | 403) {
                "The account service rejected this session. Sign in again.".into()
            } else {
                format!("Cannot reach the account service (HTTP {status}).")
            });
        }
        Err(ureq::Error::Transport(error)) => {
            return Err(format!(
                "Cannot reach the account service ({}). Check your connection and try again.",
                transport_detail(&error)
            ));
        }
    };
    let bytes = read_bounded(response, MAX_HTTP_BYTES)?;
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|_| "The account service returned an unreadable profile.".to_string())?;
    if !value.is_object() {
        return Err("The account service returned an unreadable profile.".into());
    }
    Ok(profile_from_value(&value))
}

/// The loopback HTTP listener bound to the redirect host/port.
pub struct LoopbackServer {
    listener: TcpListener,
}

impl LoopbackServer {
    /// Binds before the browser opens so the callback can never race the bind.
    pub fn bind(config: &CloudConfig) -> Result<Self, String> {
        let address = format!("{}:{}", config.redirect_host, config.redirect_port);
        let listener = TcpListener::bind(&address).map_err(|error| {
            format!(
                "Cannot listen on {address} for the sign-in callback ({error}). Close the other app using that port and try again."
            )
        })?;
        listener
            .set_nonblocking(true)
            .map_err(|error| format!("Cannot prepare the sign-in callback listener: {error}"))?;
        Ok(Self { listener })
    }

    fn handle_connection(
        &self,
        mut stream: TcpStream,
        config: &CloudConfig,
        expected_state: &str,
    ) -> Option<Result<String, FlowError>> {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
        let mut buffer = [0u8; MAX_CALLBACK_REQUEST];
        let read = match stream.read(&mut buffer) {
            Ok(n) if n > 0 => n,
            _ => return None,
        };
        let request = String::from_utf8_lossy(&buffer[..read]);
        let target = request
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .unwrap_or("/");
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        if path != config.redirect_path {
            let body = callback_page(
                false,
                "Not found",
                "This address only answers the Native Code sign-in callback.",
            );
            let _ = respond(&mut stream, 404, "Not Found", &body);
            return None;
        }
        let params: Vec<(String, String)> = url::form_urlencoded::parse(query.as_bytes())
            .into_owned()
            .collect();
        let get = |key: &str| {
            params
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.as_str())
        };
        if let Some(error) = get("error").filter(|value| !value.is_empty()) {
            let description = get("error_description").filter(|value| !value.is_empty());
            let message = oauth_error_message(error, description);
            let body = callback_page(false, "Sign-in was not completed", &message);
            let _ = respond(&mut stream, 200, "OK", &body);
            return Some(Err(FlowError::Message(message)));
        }
        let state = get("state").unwrap_or("");
        if state != expected_state {
            let body = callback_page(
                false,
                "Sign-in response did not match",
                "Return to Native Code and start again.",
            );
            let _ = respond(&mut stream, 400, "Bad Request", &body);
            return Some(Err(FlowError::Message(
                "The sign-in response did not match this request. Start again.".into(),
            )));
        }
        let Some(code) = get("code").filter(|value| !value.is_empty()) else {
            let body = callback_page(
                false,
                "Sign-in was not completed",
                "The sign-in service did not return an authorization code. Return to Native Code and try again.",
            );
            let _ = respond(&mut stream, 400, "Bad Request", &body);
            return Some(Err(FlowError::Message(
                "The sign-in service did not return an authorization code. Start again.".into(),
            )));
        };
        let body = callback_page(
            true,
            "You can close this tab",
            "Sign-in complete. Return to Native Code to finish.",
        );
        let _ = respond(&mut stream, 200, "OK", &body);
        Some(Ok(code.to_owned()))
    }

    /// Waits for the matching callback until `timeout` or `cancel`.
    pub fn wait(
        &self,
        config: &CloudConfig,
        expected_state: &str,
        cancel: &AtomicBool,
        timeout: Duration,
    ) -> Result<String, FlowError> {
        let deadline = Instant::now() + timeout;
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err(FlowError::Cancelled);
            }
            if Instant::now() >= deadline {
                return Err(FlowError::Message("Sign-in timed out. Start again.".into()));
            }
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if let Some(result) = self.handle_connection(stream, config, expected_state) {
                        return result;
                    }
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    std::thread::sleep(CALLBACK_POLL);
                }
                Err(_) => std::thread::sleep(CALLBACK_POLL),
            }
        }
    }
}

/// Runs discovery, loopback wait, code exchange and profile resolution. The
/// caller persists the returned tokens in the Vault.
pub fn run_authorization_code_flow(
    config: &CloudConfig,
    opener: &(dyn Fn(&str) -> Result<(), String> + Send + Sync),
    cancel: &AtomicBool,
    timeout: Duration,
) -> Result<AuthorizedSession, FlowError> {
    if config.client_id.trim().is_empty() {
        return Err(FlowError::Message(
            "Sign-in isn't configured in this build yet (missing OIDC client ID). Continue in local or set NATIVE_CODE_AUTH_CLIENT_ID."
                .into(),
        ));
    }
    if cancel.load(Ordering::SeqCst) {
        return Err(FlowError::Cancelled);
    }
    let discovery = discover(config).map_err(FlowError::Message)?;
    if cancel.load(Ordering::SeqCst) {
        return Err(FlowError::Cancelled);
    }
    // Bind before opening the browser so the callback cannot miss the listener.
    let server = LoopbackServer::bind(config).map_err(FlowError::Message)?;
    let verifier = pkce::code_verifier();
    let challenge = pkce::code_challenge(&verifier);
    let state = pkce::state();
    let nonce = pkce::nonce();
    let url = authorization_url(config, &discovery, &state, &nonce, &challenge)
        .map_err(FlowError::Message)?;
    opener(&url).map_err(|error| {
        FlowError::Message(format!("Cannot open your browser to sign in: {error}"))
    })?;
    if cancel.load(Ordering::SeqCst) {
        return Err(FlowError::Cancelled);
    }
    let code = server.wait(config, &state, cancel, timeout)?;
    if cancel.load(Ordering::SeqCst) {
        return Err(FlowError::Cancelled);
    }
    let tokens = exchange_code(config, &discovery, &code, &verifier).map_err(FlowError::Message)?;
    if cancel.load(Ordering::SeqCst) {
        return Err(FlowError::Cancelled);
    }
    let agent = http_agent(HTTP_TIMEOUT);
    let profile =
        resolve_profile(&agent, config, &discovery, &tokens, &nonce).map_err(FlowError::Message)?;
    let expires_in = tokens
        .expires_in
        .unwrap_or(DEFAULT_EXPIRES_IN_SECONDS)
        .max(1);
    let expires_at_ms =
        (crate::time::now_ms() as i64).saturating_add((expires_in as i64).saturating_mul(1000));
    Ok(AuthorizedSession {
        access: Zeroizing::new(tokens.access_token),
        refresh_token: tokens.refresh_token.map(Zeroizing::new),
        expires_at_ms,
        profile,
    })
}
