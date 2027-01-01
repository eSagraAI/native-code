//! Client for the relay's machine registry API (`/v1/machines`) and the
//! account's access token for relay WebSockets.
//!
//! Everything here is blocking and UI-independent. Tokens are only ever sent
//! in the `Authorization` header and never logged.
use super::config::CloudConfig;
use super::service::CloudAccounts;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::time::Duration;
use zeroize::Zeroizing;

const HTTP_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_HTTP_BYTES: u64 = 512 * 1024;

/// A machine as listed by `GET /v1/machines`.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct RelayMachine {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub arch: String,
    #[serde(default)]
    pub host_version: String,
    #[serde(default)]
    pub public_key: String,
    #[serde(default)]
    pub online: bool,
    #[serde(default)]
    pub last_seen_at: Option<String>,
    #[serde(default)]
    pub created_at: String,
}

/// Result of `POST /v1/machines`. `machine_token` is shown only once.
#[derive(Clone, Deserialize)]
pub struct EnrolledRelayMachine {
    pub id: String,
    pub name: String,
    pub machine_token: String,
    pub public_key: String,
    #[serde(default)]
    pub created_at: String,
}

impl std::fmt::Debug for EnrolledRelayMachine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EnrolledRelayMachine")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("machine_token", &"••••")
            .field("public_key", &self.public_key)
            .finish()
    }
}

/// Fields sent to `POST /v1/machines`.
#[derive(Clone, Debug, Serialize)]
pub struct RegisterRelayMachine<'a> {
    pub name: &'a str,
    pub platform: &'a str,
    pub arch: &'a str,
    pub host_version: &'a str,
    pub public_key: &'a str,
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(HTTP_TIMEOUT)
        .timeout_read(HTTP_TIMEOUT)
        .timeout_write(HTTP_TIMEOUT)
        .timeout(HTTP_TIMEOUT)
        .redirects(0)
        .build()
}

fn api_base(config: &CloudConfig) -> String {
    config.api_base.trim_end_matches('/').to_owned()
}

fn read_bounded(response: ureq::Response) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(MAX_HTTP_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Cannot read the relay response: {error}"))?;
    if bytes.len() as u64 > MAX_HTTP_BYTES {
        return Err("The relay response was too large.".into());
    }
    Ok(bytes)
}

fn status_error(status: u16, body: &[u8]) -> String {
    let parsed: Option<serde_json::Value> = serde_json::from_slice(body).ok();
    let code = parsed
        .as_ref()
        .and_then(|value| value.get("error"))
        .and_then(serde_json::Value::as_str);
    match (status, code) {
        (401, _) | (403, _) => "The account service rejected this session. Sign in again.".into(),
        (503, Some("machine_offline")) => "The machine is offline.".into(),
        (503, Some("auth_unavailable")) => {
            "The account service is temporarily unavailable. Try again shortly.".into()
        }
        (404, _) => "The machine is no longer registered on the relay.".into(),
        (429, _) => "Too many relay connections. Close another connection and try again.".into(),
        _ => format!("The relay returned HTTP {status}."),
    }
}

fn call_json(
    agent: &ureq::Agent,
    method: &str,
    url: &str,
    token: &str,
    body: Option<&serde_json::Value>,
) -> Result<Vec<u8>, String> {
    let authorization = format!("Bearer {token}");
    let request = match method {
        "GET" => agent.get(url),
        "DELETE" => agent.delete(url),
        _ => agent.post(url),
    };
    let request = request
        .set("Accept", "application/json")
        .set("Authorization", authorization.as_str());
    let request = if body.is_some() {
        request.set("Content-Type", "application/json")
    } else {
        request
    };
    let response = match body {
        Some(body) => request.send_string(&body.to_string()),
        None => request.call(),
    };
    let response = match response {
        Ok(response) => response,
        Err(ureq::Error::Status(status, response)) => {
            let mut bytes = Vec::new();
            let _ = response
                .into_reader()
                .take(8 * 1024)
                .read_to_end(&mut bytes);
            return Err(status_error(status, &bytes));
        }
        Err(ureq::Error::Transport(error)) => {
            let detail = error
                .message()
                .map(str::trim)
                .filter(|message| !message.is_empty())
                .unwrap_or("connection failed")
                .chars()
                .take(160)
                .collect::<String>();
            return Err(format!(
                "Cannot reach the relay ({detail}). Check your connection and try again."
            ));
        }
    };
    let status = response.status();
    let bytes = read_bounded(response)?;
    if !(200..300).contains(&status) {
        return Err(status_error(status, &bytes));
    }
    Ok(bytes)
}

pub fn list_machines(api_base: &str, access_token: &str) -> Result<Vec<RelayMachine>, String> {
    let url = format!("{}/v1/machines", api_base.trim_end_matches('/'));
    let bytes = call_json(&agent(), "GET", &url, access_token, None)?;
    #[derive(Deserialize)]
    struct Listed {
        #[serde(default)]
        machines: Vec<RelayMachine>,
    }
    let listed: Listed = serde_json::from_slice(&bytes)
        .map_err(|_| "The relay returned an unreadable machine list.".to_string())?;
    Ok(listed.machines)
}

pub fn register_machine(
    api_base: &str,
    access_token: &str,
    fields: &RegisterRelayMachine<'_>,
) -> Result<EnrolledRelayMachine, String> {
    let url = format!("{}/v1/machines", api_base.trim_end_matches('/'));
    let body = serde_json::to_value(fields).map_err(|_| "Invalid machine registration")?;
    let bytes = call_json(&agent(), "POST", &url, access_token, Some(&body))?;
    serde_json::from_slice(&bytes)
        .map_err(|_| "The relay returned an unreadable registration.".to_string())
}

pub fn delete_machine(api_base: &str, access_token: &str, id: &str) -> Result<(), String> {
    let url = format!(
        "{}/v1/machines/{}",
        api_base.trim_end_matches('/'),
        id.trim()
    );
    call_json(&agent(), "DELETE", &url, access_token, None).map(|_| ())
}

impl CloudAccounts {
    fn relay_token(&self) -> Result<(String, Zeroizing<String>), String> {
        let token = self.access_token()?.ok_or_else(|| {
            "Not signed in. Sign in to Settings → Account to use the relay.".to_string()
        })?;
        Ok((api_base(self.config()), token))
    }

    pub fn relay_list_machines(&self) -> Result<Vec<RelayMachine>, String> {
        let (base, token) = self.relay_token()?;
        list_machines(&base, token.as_str())
    }

    pub fn relay_register_machine(
        &self,
        fields: &RegisterRelayMachine<'_>,
    ) -> Result<EnrolledRelayMachine, String> {
        let (base, token) = self.relay_token()?;
        register_machine(&base, token.as_str(), fields)
    }

    pub fn relay_delete_machine(&self, id: &str) -> Result<(), String> {
        let (base, token) = self.relay_token()?;
        delete_machine(&base, token.as_str(), id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    struct Reply {
        status: u16,
        body: &'static str,
    }

    fn mock_relay(
        replies: Vec<Reply>,
    ) -> (String, Arc<Mutex<Vec<String>>>, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_thread = seen.clone();
        let handle = std::thread::spawn(move || {
            for reply in replies {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                reader.read_line(&mut request_line).unwrap();
                let mut headers = String::new();
                let mut length = 0usize;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':') {
                        if name.eq_ignore_ascii_case("content-length") {
                            length = value.trim().parse().unwrap_or(0);
                        }
                    }
                    headers.push_str(&line);
                }
                let mut body = vec![0u8; length];
                if length > 0 {
                    use std::io::Read;
                    reader.read_exact(&mut body).unwrap();
                }
                seen_thread.lock().unwrap().push(format!(
                    "{}{}{}",
                    request_line,
                    headers,
                    String::from_utf8_lossy(&body)
                ));
                let reason = match reply.status {
                    200 => "OK",
                    201 => "Created",
                    204 => "No Content",
                    401 => "Unauthorized",
                    503 => "Service Unavailable",
                    _ => "Error",
                };
                let payload = reply.body;
                write!(
                    stream,
                    "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    reply.status,
                    reason,
                    payload.len(),
                    payload
                )
                .unwrap();
            }
        });
        (base, seen, handle)
    }

    #[test]
    fn list_machines_sends_the_user_jwt_and_parses_presence() {
        let (base, seen, server) = mock_relay(vec![Reply {
            status: 200,
            body: r#"{"machines":[{"id":"11111111-2222-4333-8444-555555555555","name":"Mac","platform":"macos","arch":"aarch64","host_version":"0.9.5","public_key":"k","online":true,"last_seen_at":"2027-01-01T00:00:00Z","created_at":"2027-01-01T00:00:00Z"}]}"#,
        }]);
        let machines = list_machines(&base, "jwt-123").unwrap();
        assert_eq!(machines.len(), 1);
        assert!(machines[0].online);
        assert_eq!(
            machines[0].last_seen_at.as_deref(),
            Some("2027-01-01T00:00:00Z")
        );
        let requests = seen.lock().unwrap();
        assert!(requests[0].starts_with("GET /v1/machines HTTP/1.1"));
        assert!(requests[0].contains("Authorization: Bearer jwt-123"));
        server.join().unwrap();
    }

    #[test]
    fn register_machine_posts_fields_and_returns_the_one_time_token() {
        let (base, seen, server) = mock_relay(vec![Reply {
            status: 201,
            body: r#"{"id":"11111111-2222-4333-8444-555555555555","name":"Mac","machine_token":"AAAA","public_key":"key","created_at":"2027-01-01T00:00:00Z"}"#,
        }]);
        let enrolled = register_machine(
            &base,
            "jwt-123",
            &RegisterRelayMachine {
                name: "Mac",
                platform: "macos",
                arch: "aarch64",
                host_version: "0.9.5",
                public_key: "key",
            },
        )
        .unwrap();
        assert_eq!(enrolled.id, "11111111-2222-4333-8444-555555555555");
        assert_eq!(enrolled.machine_token, "AAAA");
        let debug = format!("{enrolled:?}");
        assert!(!debug.contains("AAAA"));
        let requests = seen.lock().unwrap();
        assert!(requests[0].starts_with("POST /v1/machines HTTP/1.1"));
        assert!(requests[0].contains("Authorization: Bearer jwt-123"));
        assert!(requests[0].contains("\"public_key\":\"key\""));
        assert!(requests[0].contains("\"host_version\":\"0.9.5\""));
        server.join().unwrap();
    }

    #[test]
    fn delete_machine_calls_the_machine_route_and_maps_errors() {
        let (base, seen, server) = mock_relay(vec![
            Reply {
                status: 204,
                body: "",
            },
            Reply {
                status: 401,
                body: r#"{"error":"unauthorized","message":"x"}"#,
            },
            Reply {
                status: 503,
                body: r#"{"error":"machine_offline","message":"x"}"#,
            },
        ]);
        delete_machine(&base, "jwt-123", "11111111-2222-4333-8444-555555555555").unwrap();
        let unauthorized = delete_machine(&base, "jwt-123", "id").unwrap_err();
        assert!(unauthorized.contains("Sign in again"), "{unauthorized}");
        let offline = delete_machine(&base, "jwt-123", "id").unwrap_err();
        assert!(offline.contains("offline"), "{offline}");
        let requests = seen.lock().unwrap();
        assert!(requests[0]
            .starts_with("DELETE /v1/machines/11111111-2222-4333-8444-555555555555 HTTP/1.1"));
        server.join().unwrap();
    }

    #[test]
    fn transport_failure_reports_a_clear_message() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let error = list_machines(&base, "jwt").unwrap_err();
        assert!(error.contains("Cannot reach the relay"), "{error}");
    }
}
