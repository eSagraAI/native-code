//! The blocking HTTP client the adapters share. One agent per service, bounded
//! replies, and errors that say what happened without echoing credentials.
use super::types::{ProviderId, SandboxError};
use serde_json::Value;
use std::{
    io::{Read, Write},
    time::Duration,
};

/// The largest reply the service reads from a provider. File reads use their
/// own, smaller cap; anything past this is reported as truncated upstream.
const MAX_REPLY: usize = 8 * 1024 * 1024;
const MAX_ERROR_BODY: usize = 4 * 1024;

pub enum Body<'a> {
    Json(&'a Value),
    Bytes(&'a [u8]),
    Empty,
}

pub struct Http {
    agent: ureq::Agent,
}

impl Default for Http {
    fn default() -> Self {
        Self::new()
    }
}

impl Http {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(15))
            .timeout_read(Duration::from_secs(60))
            .timeout_write(Duration::from_secs(60))
            .redirects(0)
            .build();
        Self { agent }
    }

    /// Sends one request. `headers` carry the provider's auth and content type;
    /// a JSON body sets `application/json` itself when the caller did not.
    pub fn send(
        &self,
        provider: ProviderId,
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: Body<'_>,
        timeout: Duration,
    ) -> Result<Vec<u8>, SandboxError> {
        let mut request = self.agent.request(method, url).timeout(timeout);
        let mut has_content_type = false;
        for (key, value) in headers {
            if key.eq_ignore_ascii_case("content-type") {
                has_content_type = true;
            }
            request = request.set(key, value);
        }
        if !has_content_type && !matches!(body, Body::Empty) {
            request = request.set("Content-Type", "application/json");
        }
        let result = match body {
            Body::Json(value) => request.send_string(&value.to_string()),
            Body::Bytes(bytes) => request.send_bytes(bytes),
            Body::Empty => request.call(),
        };
        match result {
            Ok(response) => read(response, provider),
            Err(ureq::Error::Status(status, response)) => {
                let body = read_limited(response, MAX_ERROR_BODY);
                Err(error_from_body(provider, status, &body))
            }
            Err(ureq::Error::Transport(error)) => {
                let detail = error.message().unwrap_or("connection failed").to_owned();
                Err(SandboxError::unreachable(
                    provider,
                    format!("cannot reach {}: {detail}", host_of(url)),
                ))
            }
        }
    }

    /// Sends a request whose reply is streamed straight into theme-independent
    /// bytes (a file download), capped at `limit` bytes.
    pub fn download(
        &self,
        provider: ProviderId,
        url: &str,
        headers: &[(String, String)],
        method: &str,
        limit: usize,
        timeout: Duration,
    ) -> Result<(Vec<u8>, bool), SandboxError> {
        let mut request = self.agent.request(method, url).timeout(timeout);
        for (key, value) in headers {
            request = request.set(key, value);
        }
        let result = match method {
            "POST" => request.send_string("{}"),
            _ => request.call(),
        };
        let response = match result {
            Ok(response) => response,
            Err(ureq::Error::Status(status, response)) => {
                let body = read_limited(response, MAX_ERROR_BODY);
                return Err(error_from_body(provider, status, &body));
            }
            Err(ureq::Error::Transport(error)) => {
                let detail = error.message().unwrap_or("connection failed").to_owned();
                return Err(SandboxError::unreachable(
                    provider,
                    format!("cannot reach {}: {detail}", host_of(url)),
                ));
            }
        };
        let mut bytes = Vec::new();
        response
            .into_reader()
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| {
                SandboxError::new(provider, format!("cannot read the reply: {error}"))
            })?;
        let truncated = bytes.len() > limit;
        bytes.truncate(limit);
        Ok((bytes, truncated))
    }

    /// A multipart upload with one file part, as Daytona and E2B expect.
    #[allow(clippy::too_many_arguments)]
    pub fn upload(
        &self,
        provider: ProviderId,
        url: &str,
        headers: &[(String, String)],
        field: &str,
        filename: &str,
        bytes: &[u8],
        timeout: Duration,
    ) -> Result<Vec<u8>, SandboxError> {
        let boundary = format!("native-code-{:016x}", rand::random::<u64>());
        let mut body = Vec::new();
        let _ = write!(
            body,
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"; filename=\"{filename}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
        );
        body.extend_from_slice(bytes);
        let _ = write!(body, "\r\n--{boundary}--\r\n");
        let mut request = self.agent.request("POST", url).timeout(timeout).set(
            "Content-Type",
            &format!("multipart/form-data; boundary={boundary}"),
        );
        for (key, value) in headers {
            request = request.set(key, value);
        }
        match request.send_bytes(&body) {
            Ok(response) => read(response, provider),
            Err(ureq::Error::Status(status, response)) => {
                let body = read_limited(response, MAX_ERROR_BODY);
                Err(error_from_body(provider, status, &body))
            }
            Err(ureq::Error::Transport(error)) => {
                let detail = error.message().unwrap_or("connection failed").to_owned();
                Err(SandboxError::unreachable(
                    provider,
                    format!("cannot reach {}: {detail}", host_of(url)),
                ))
            }
        }
    }
}

fn read(response: ureq::Response, provider: ProviderId) -> Result<Vec<u8>, SandboxError> {
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(MAX_REPLY as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| SandboxError::new(provider, format!("cannot read the reply: {error}")))?;
    Ok(bytes)
}

fn read_limited(response: ureq::Response, limit: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    let _ = response
        .into_reader()
        .take(limit as u64)
        .read_to_end(&mut bytes);
    bytes
}

/// Reads `message`, `error`, `error.message`, `detail` or the raw text, keeps
/// the provider's error code (top-level or nested under `error`) and prefers a
/// provider-supplied `hint` over the generic one.
fn error_from_body(provider: ProviderId, status: u16, body: &[u8]) -> SandboxError {
    let text = String::from_utf8_lossy(body);
    let parsed: Option<Value> = serde_json::from_slice(body).ok();
    let (message, code, hint) = match parsed.as_ref() {
        Some(Value::Object(map)) => {
            let nested = map.get("error").filter(|error| error.is_object());
            let code = map
                .get("code")
                .and_then(Value::as_str)
                .or_else(|| {
                    nested
                        .and_then(|error| error.get("code"))
                        .and_then(Value::as_str)
                })
                .or_else(|| {
                    ["error_code", "errorCode", "error"]
                        .iter()
                        .find_map(|key| map.get(*key).and_then(Value::as_str))
                })
                .map(str::to_owned)
                .filter(|code| !code.is_empty() && code.len() <= 120);
            let message = ["message", "error_description", "detail"]
                .iter()
                .find_map(|key| map.get(*key).and_then(Value::as_str))
                .or_else(|| {
                    nested
                        .and_then(|error| error.get("message"))
                        .and_then(Value::as_str)
                })
                .map(str::to_owned)
                .or_else(|| code.clone())
                .unwrap_or_else(|| text.trim().chars().take(300).collect());
            let hint = map
                .get("hint")
                .and_then(Value::as_str)
                .or_else(|| {
                    nested
                        .and_then(|error| error.get("hint"))
                        .and_then(Value::as_str)
                })
                .map(str::to_owned)
                .filter(|hint| !hint.trim().is_empty() && hint.len() <= 500);
            (message, code, hint)
        }
        _ => (
            text.trim().chars().take(300).collect::<String>(),
            None,
            None,
        ),
    };
    let message = if message.trim().is_empty() {
        format!("request failed with HTTP {status}")
    } else {
        message
    };
    let error = SandboxError::http(provider, status, message).code(code);
    match hint {
        Some(hint) => error.hint(hint),
        None => error,
    }
}

/// The host of a URL, without its path or query, for error messages.
fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    rest.split('/').next().unwrap_or(rest).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_is_reported_without_paths_or_query_secrets() {
        assert_eq!(
            host_of("https://api.e2b.app/sandboxes?token=secret"),
            "api.e2b.app"
        );
        assert_eq!(host_of("http://127.0.0.1:8080"), "127.0.0.1:8080");
    }

    #[test]
    fn error_bodies_yield_codes_and_messages() {
        let error = error_from_body(
            ProviderId::E2b,
            409,
            br#"{"code":"sandbox_not_running","message":"sandbox is paused"}"#,
        );
        assert_eq!(error.status, Some(409));
        assert_eq!(error.code.as_deref(), Some("sandbox_not_running"));
        assert!(error.to_string().contains("sandbox is paused"));
        assert!(error.to_string().contains("409"));

        let nested = error_from_body(
            ProviderId::Agent37,
            400,
            br#"{"error":{"message":"invalid template"}}"#,
        );
        assert!(nested.to_string().contains("invalid template"));

        let envelope = error_from_body(
            ProviderId::Instabox,
            403,
            br#"{"error":{"code":"template_not_allowed","message":"plan cannot create it","hint":"use a plan template"}}"#,
        );
        assert_eq!(envelope.code.as_deref(), Some("template_not_allowed"));
        assert_eq!(envelope.hint.as_deref(), Some("use a plan template"));
        assert!(envelope.to_string().contains("plan cannot create it"));

        let plain = error_from_body(ProviderId::Boat, 502, b"bad gateway");
        assert!(plain.to_string().contains("bad gateway"));
    }
}
