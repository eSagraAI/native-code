//! Blocking HTTP transport for the Composio REST client, isolated behind a
//! small trait so the service is testable with mocks. Replies are bounded and
//! errors never echo request headers or credentials.
use serde_json::Value;
use std::io::Read;
#[cfg(test)]
use std::sync::Mutex;
use std::time::Duration;

const MAX_REPLY: usize = 8 * 1024 * 1024;
const MAX_ERROR_BODY: usize = 4 * 1024;

#[derive(Clone, Debug)]
pub struct HttpRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Value>,
    pub timeout: Duration,
}

#[derive(Clone, Debug)]
pub struct HttpResponse {
    pub status: u16,
    pub body: String,
    /// Lowercased response header names with their values. Kept for protocol
    /// headers such as `mcp-session-id`; never logged.
    pub headers: Vec<(String, String)>,
}

impl HttpResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

pub trait HttpTransport: Send + Sync {
    fn request(&self, request: &HttpRequest) -> Result<HttpResponse, String>;
}

pub struct UreqTransport {
    agent: ureq::Agent,
}

impl Default for UreqTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl UreqTransport {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(15))
            .redirects(0)
            .build();
        Self { agent }
    }
}

impl HttpTransport for UreqTransport {
    fn request(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
        let mut call = self
            .agent
            .request(&request.method, &request.url)
            .timeout(request.timeout);
        let mut has_content_type = false;
        for (key, value) in &request.headers {
            if key.eq_ignore_ascii_case("content-type") {
                has_content_type = true;
            }
            call = call.set(key, value);
        }
        let result = match &request.body {
            Some(value) => {
                if !has_content_type {
                    call = call.set("Content-Type", "application/json");
                }
                call.send_string(&value.to_string())
            }
            None => call.call(),
        };
        match result {
            Ok(response) => {
                let status = response.status();
                let headers = response_headers(&response);
                let mut bytes = Vec::new();
                response
                    .into_reader()
                    .take(MAX_REPLY as u64)
                    .read_to_end(&mut bytes)
                    .map_err(|error| format!("cannot read the server reply: {error}"))?;
                Ok(HttpResponse {
                    status,
                    body: String::from_utf8_lossy(&bytes).into_owned(),
                    headers,
                })
            }
            Err(ureq::Error::Status(status, response)) => {
                let headers = response_headers(&response);
                let mut bytes = Vec::new();
                let _ = response
                    .into_reader()
                    .take(MAX_ERROR_BODY as u64)
                    .read_to_end(&mut bytes);
                Ok(HttpResponse {
                    status,
                    body: String::from_utf8_lossy(&bytes).into_owned(),
                    headers,
                })
            }
            Err(ureq::Error::Transport(error)) => {
                let detail = error.message().unwrap_or("connection failed");
                Err(format!("cannot reach {}: {detail}", host_of(&request.url)))
            }
        }
    }
}

fn response_headers(response: &ureq::Response) -> Vec<(String, String)> {
    response
        .headers_names()
        .into_iter()
        .filter_map(|name| {
            response
                .header(&name)
                .map(|value| (name.to_ascii_lowercase(), value.to_owned()))
        })
        .collect()
}

fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    rest.split('/').next().unwrap_or(rest).to_owned()
}

#[cfg(test)]
pub(crate) struct MockTransport {
    replies: Mutex<Vec<Result<HttpResponse, String>>>,
    requests: Mutex<Vec<HttpRequest>>,
}

#[cfg(test)]
impl MockTransport {
    pub fn new(replies: Vec<Result<HttpResponse, String>>) -> Self {
        Self {
            replies: Mutex::new(replies),
            requests: Mutex::new(Vec::new()),
        }
    }

    pub fn requests(&self) -> Vec<HttpRequest> {
        self.requests.lock().unwrap().clone()
    }
}

#[cfg(test)]
impl HttpTransport for MockTransport {
    fn request(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
        self.requests.lock().unwrap().push(request.clone());
        let mut replies = self.replies.lock().unwrap();
        if replies.is_empty() {
            return Err(format!(
                "unexpected request: {} {}",
                request.method, request.url
            ));
        }
        replies.remove(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_never_includes_paths_or_query() {
        assert_eq!(
            host_of("https://backend.composio.dev/api/v3.1/toolkits?x-api-key=secret"),
            "backend.composio.dev"
        );
        assert_eq!(host_of("http://127.0.0.1:8080"), "127.0.0.1:8080");
    }

    #[test]
    fn ureq_transport_speaks_json_over_loopback_and_preserves_error_status() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            use std::io::Write;
            let mut seen = Vec::new();
            for (status, body) in [
                ("200 OK", "{\"ok\":\"yes\"}"),
                ("401 Unauthorized", "{\"error\":{\"message\":\"x\"}}"),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                let mut request = Vec::new();
                let mut buffer = [0u8; 4096];
                loop {
                    match stream.read(&mut buffer) {
                        Ok(0) => break,
                        Ok(read) => {
                            request.extend_from_slice(&buffer[..read]);
                            let text = String::from_utf8_lossy(&request);
                            if let Some((head, body)) = text.split_once("\r\n\r\n") {
                                let length = head
                                    .lines()
                                    .find_map(|line| {
                                        line.to_ascii_lowercase()
                                            .strip_prefix("content-length:")
                                            .and_then(|value| value.trim().parse::<usize>().ok())
                                    })
                                    .unwrap_or(0);
                                if body.len() >= length {
                                    break;
                                }
                            }
                        }
                        Err(_) => break,
                    }
                }
                seen.push(String::from_utf8_lossy(&request).into_owned());
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).unwrap();
            }
            seen
        });
        let transport = UreqTransport::new();
        let ok = transport
            .request(&HttpRequest {
                method: "POST".into(),
                url: format!("http://{address}/api/v3.1/tools/execute/X?q=1"),
                headers: vec![
                    ("x-api-key".into(), "fixture".into()),
                    ("Content-Type".into(), "application/json".into()),
                ],
                body: Some(serde_json::json!({"arguments": {"a": 1}})),
                timeout: Duration::from_secs(5),
            })
            .unwrap();
        assert_eq!(ok.status, 200);
        assert!(ok.body.contains("\"ok\":\"yes\""));
        let error = transport
            .request(&HttpRequest {
                method: "GET".into(),
                url: format!("http://{address}/api/v3.1/toolkits"),
                headers: vec![],
                body: None,
                timeout: Duration::from_secs(5),
            })
            .unwrap();
        assert_eq!(error.status, 401);
        assert!(error.body.contains("\"message\":\"x\""));
        let seen = server.join().unwrap();
        assert!(seen[0].starts_with("POST /api/v3.1/tools/execute/X?q=1 HTTP/1.1"));
        assert!(seen[0].to_ascii_lowercase().contains("x-api-key: fixture"));
        assert!(seen[0].contains("\"arguments\""));
    }
}
