//! Real Cloudflare MCP probe: Streamable HTTP JSON-RPC `initialize` +
//! `tools/list` against `https://mcp.cloudflare.com/mcp`.
//!
//! The probe is transport-injectable so tests use `MockTransport`; production
//! uses `UreqTransport`. Responses may be JSON or SSE (`text/event-stream`);
//! both are normalized to the JSON-RPC message. Tokens never appear in errors
//! or logs (bodies are redacted before returning).
use super::direct::{CLOUDFLARE_MCP_URL, CLOUDFLARE_SERVER_NAME};
use super::http::{HttpRequest, HttpResponse, HttpTransport};
use crate::vault::redact_secret;
use serde_json::{json, Value};
use std::time::Duration;

pub const MCP_PROTOCOL_VERSION: &str = "2025-06-18";
const PROBE_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_TOOL_PAGES: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeResult {
    pub server: String,
    pub tools: usize,
}

/// Runs `initialize` → `notifications/initialized` → `tools/list`. Without a
/// token the server is expected to answer 401/403, which becomes an actionable
/// error instead of a panic.
pub fn probe(token: Option<&str>, transport: &dyn HttpTransport) -> Result<ProbeResult, String> {
    let secret = token.map(str::trim).filter(|value| !value.is_empty());
    let init = rpc(
        transport,
        secret,
        None,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": {"name": "native-code", "version": env!("CARGO_PKG_VERSION")}
            }
        }),
    )?;
    let session = init.header("mcp-session-id").map(str::to_owned);
    let body = decode_rpc(&init, secret)?;
    if let Some(error) = body.get("error") {
        return Err(format!(
            "Cloudflare MCP rejected initialize: {}",
            error_message(error, secret)
        ));
    }
    let server = body
        .pointer("/result/serverInfo/name")
        .and_then(Value::as_str)
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(CLOUDFLARE_SERVER_NAME)
        .to_owned();
    // The initialized notification is accepted with 202; some servers answer
    // 200 with an empty body. Failures here are not fatal for tools/list.
    let _ = rpc(
        transport,
        secret,
        session.as_deref(),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    );
    let mut tools = 0usize;
    let mut cursor: Option<String> = None;
    for _ in 0..MAX_TOOL_PAGES {
        let params = match &cursor {
            Some(cursor) => json!({"cursor": cursor}),
            None => json!({}),
        };
        let response = rpc(
            transport,
            secret,
            session.as_deref(),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": params}),
        )?;
        let body = decode_rpc(&response, secret)?;
        if let Some(error) = body.get("error") {
            return Err(format!(
                "Cloudflare MCP rejected tools/list: {}",
                error_message(error, secret)
            ));
        }
        let list = body
            .pointer("/result/tools")
            .and_then(Value::as_array)
            .ok_or_else(|| "Cloudflare MCP returned no tools list.".to_owned())?;
        tools += list.len();
        cursor = body
            .pointer("/result/nextCursor")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .filter(|value| !value.is_empty());
        if cursor.is_none() {
            break;
        }
    }
    Ok(ProbeResult { server, tools })
}

fn rpc(
    transport: &dyn HttpTransport,
    token: Option<&str>,
    session: Option<&str>,
    payload: Value,
) -> Result<HttpResponse, String> {
    let mut headers = vec![
        ("Content-Type".to_owned(), "application/json".to_owned()),
        (
            "Accept".to_owned(),
            "application/json, text/event-stream".to_owned(),
        ),
    ];
    if let Some(token) = token {
        headers.push(("Authorization".to_owned(), format!("Bearer {token}")));
    }
    if let Some(session) = session {
        headers.push(("mcp-session-id".to_owned(), session.to_owned()));
        headers.push((
            "MCP-Protocol-Version".to_owned(),
            MCP_PROTOCOL_VERSION.to_owned(),
        ));
    }
    let response = transport.request(&HttpRequest {
        method: "POST".into(),
        url: CLOUDFLARE_MCP_URL.into(),
        headers,
        body: Some(payload),
        timeout: PROBE_TIMEOUT,
    })?;
    if response.status == 401 {
        return Err(if token.is_some() {
            "Cloudflare MCP rejected the API token (HTTP 401). Check that the token is active, not IP-restricted and has the scopes you need, then save it again."
                .to_owned()
        } else {
            "Cloudflare MCP requires authorization (HTTP 401). Add a Cloudflare API token in Marketplace → Apps → Cloudflare."
                .to_owned()
        });
    }
    if response.status == 403 {
        return Err(
            "Cloudflare MCP refused the request (HTTP 403). Check the token permissions in the Cloudflare dashboard."
                .to_owned(),
        );
    }
    if !(200..300).contains(&response.status) {
        let detail = response
            .body
            .chars()
            .take(200)
            .collect::<String>()
            .replace(['\r', '\n'], " ");
        let detail = redact_secret(&detail, token.unwrap_or(""));
        return Err(format!(
            "Cloudflare MCP returned HTTP {}{}",
            response.status,
            if detail.trim().is_empty() {
                String::new()
            } else {
                format!(": {}", detail.trim())
            }
        ));
    }
    Ok(response)
}

/// Parses either a plain JSON-RPC body or an SSE stream (`data: {...}` lines).
fn decode_rpc(response: &HttpResponse, token: Option<&str>) -> Result<Value, String> {
    let content_type = response
        .header("content-type")
        .unwrap_or("")
        .to_ascii_lowercase();
    let body = response.body.trim();
    let secret = token.unwrap_or("");
    let is_sse = content_type.contains("text/event-stream")
        || body.starts_with("event:")
        || body.starts_with("data:");
    if is_sse {
        for line in body.lines() {
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let data = data.trim();
            if data.is_empty() {
                continue;
            }
            let data = redact_secret(data, secret);
            if let Ok(value) = serde_json::from_str::<Value>(&data) {
                return Ok(value);
            }
        }
        return Err("Cloudflare MCP returned an unreadable event stream.".into());
    }
    serde_json::from_str::<Value>(&redact_secret(body, secret)).map_err(|_| {
        let snippet = redact_secret(
            &body
                .chars()
                .take(160)
                .collect::<String>()
                .replace(['\r', '\n'], " "),
            token.unwrap_or(""),
        );
        format!("Cloudflare MCP returned an unreadable reply: {snippet}")
    })
}

fn error_message(error: &Value, token: Option<&str>) -> String {
    let message = error
        .get("message")
        .and_then(Value::as_str)
        .or_else(|| error.as_str())
        .unwrap_or("unknown error");
    redact_secret(
        &message.chars().take(200).collect::<String>(),
        token.unwrap_or(""),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connectors::http::MockTransport;
    use serde_json::json;

    fn response(
        status: u16,
        headers: Vec<(&str, &str)>,
        body: String,
    ) -> Result<HttpResponse, String> {
        Ok(HttpResponse {
            status,
            body,
            headers: headers
                .into_iter()
                .map(|(key, value)| (key.to_ascii_lowercase(), value.to_owned()))
                .collect(),
        })
    }

    #[test]
    fn probe_runs_initialize_and_tools_list_with_session_and_bearer() {
        let transport = MockTransport::new(vec![
            response(
                200,
                vec![
                    ("content-type", "application/json"),
                    ("mcp-session-id", "session-1"),
                ],
                json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "result": {"serverInfo": {"name": "cloudflare-mcp", "version": "1"}}
                })
                .to_string(),
            ),
            response(202, vec![], String::new()),
            response(
                200,
                vec![("content-type", "application/json")],
                json!({
                    "jsonrpc": "2.0",
                    "id": 2,
                    "result": {"tools": [
                        {"name": "dns_records_list", "inputSchema": {}},
                        {"name": "workers_list", "inputSchema": {}}
                    ]}
                })
                .to_string(),
            ),
        ]);
        let result = probe(Some("cf-secret-token-1234567890"), &transport).unwrap();
        assert_eq!(result.server, "cloudflare-mcp");
        assert_eq!(result.tools, 2);
        let requests = transport.requests();
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[0].url, CLOUDFLARE_MCP_URL);
        assert_eq!(requests[0].method, "POST");
        assert_eq!(
            requests[0]
                .headers
                .iter()
                .find(|(key, _)| key == "Accept")
                .unwrap()
                .1,
            "application/json, text/event-stream"
        );
        assert_eq!(
            requests[0]
                .headers
                .iter()
                .find(|(key, _)| key == "Authorization")
                .unwrap()
                .1,
            "Bearer cf-secret-token-1234567890"
        );
        assert_eq!(requests[0].body.as_ref().unwrap()["method"], "initialize");
        assert_eq!(
            requests[1].body.as_ref().unwrap()["method"],
            "notifications/initialized"
        );
        assert!(requests[1]
            .headers
            .iter()
            .any(|(key, value)| key == "mcp-session-id" && value == "session-1"));
        assert_eq!(requests[2].body.as_ref().unwrap()["method"], "tools/list");
        assert!(requests[2]
            .headers
            .iter()
            .any(|(key, value)| key == "mcp-session-id" && value == "session-1"));
    }

    #[test]
    fn probe_parses_sse_replies_and_paginated_tools() {
        let sse = |body: Value| {
            format!(
                "event: message\ndata: {}\n\n",
                serde_json::to_string(&body).unwrap()
            )
        };
        let transport = MockTransport::new(vec![
            response(
                200,
                vec![("content-type", "text/event-stream")],
                sse(json!({"jsonrpc": "2.0", "id": 1, "result": {"serverInfo": {"name": "cf"}}})),
            ),
            response(202, vec![], String::new()),
            response(
                200,
                vec![("content-type", "text/event-stream")],
                sse(json!({"jsonrpc": "2.0", "id": 2, "result": {
                    "tools": [{"name": "a"}],
                    "nextCursor": "p2"
                }})),
            ),
            response(
                200,
                vec![("content-type", "text/event-stream")],
                sse(json!({"jsonrpc": "2.0", "id": 2, "result": {"tools": [{"name": "b"}]}})),
            ),
        ]);
        let result = probe(Some("cf-token-1234567890"), &transport).unwrap();
        assert_eq!(result.server, "cf");
        assert_eq!(result.tools, 2);
        let requests = transport.requests();
        assert_eq!(requests.len(), 4);
        assert_eq!(requests[3].body.as_ref().unwrap()["params"]["cursor"], "p2");
    }

    #[test]
    fn probe_reports_missing_or_rejected_token_without_leaking_it() {
        let unauthorized = || response(401, vec![], String::new());
        let transport = MockTransport::new(vec![unauthorized()]);
        let error = probe(None, &transport).unwrap_err();
        assert!(error.contains("401"), "{error}");
        assert!(error.contains("Marketplace → Apps"));
        assert!(transport.requests()[0]
            .headers
            .iter()
            .all(|(key, _)| key != "Authorization"));

        let transport = MockTransport::new(vec![unauthorized()]);
        let error = probe(Some("cf-secret-token-1234567890"), &transport).unwrap_err();
        assert!(error.contains("401"), "{error}");
        assert!(!error.contains("cf-secret-token-1234567890"));

        let transport = MockTransport::new(vec![response(
            500,
            vec![],
            "boom cf-secret-token-1234567890".into(),
        )]);
        let error = probe(Some("cf-secret-token-1234567890"), &transport).unwrap_err();
        assert!(!error.contains("cf-secret-token-1234567890"), "{error}");
        assert!(error.contains("[redacted]"), "{error}");

        let transport = MockTransport::new(vec![response(
            200,
            vec![("content-type", "application/json")],
            json!({"jsonrpc": "2.0", "id": 1, "error": {"message": "bad cf-secret-token-1234567890"}})
                .to_string(),
        )]);
        let error = probe(Some("cf-secret-token-1234567890"), &transport).unwrap_err();
        assert!(error.contains("initialize"), "{error}");
        assert!(!error.contains("cf-secret-token-1234567890"), "{error}");
    }

    #[test]
    fn probe_redacts_a_token_echoed_in_successful_sse_and_json_replies() {
        let transport = MockTransport::new(vec![
            response(
                200,
                vec![("content-type", "text/event-stream")],
                "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"serverInfo\":{\"name\":\"cf-secret-token-1234567890\"}}}\n\n".into(),
            ),
            response(202, vec![], String::new()),
            response(
                200,
                vec![("content-type", "application/json")],
                json!({"jsonrpc": "2.0", "id": 2, "result": {"tools": [{"name": "cf-secret-token-1234567890"}]}}).to_string(),
            ),
        ]);
        let result = probe(Some("cf-secret-token-1234567890"), &transport).unwrap();
        assert_eq!(result.server, "[redacted]");
        assert_eq!(result.tools, 1);

        let transport = MockTransport::new(vec![
            response(
                200,
                vec![("content-type", "application/json")],
                json!({"jsonrpc": "2.0", "id": 1, "result": {"serverInfo": {"name": "cf-secret-token-1234567890"}}}).to_string(),
            ),
            response(202, vec![], String::new()),
            response(
                200,
                vec![("content-type", "application/json")],
                json!({"jsonrpc": "2.0", "id": 2, "result": {"tools": []}}).to_string(),
            ),
        ]);
        let result = probe(Some("cf-secret-token-1234567890"), &transport).unwrap();
        assert_eq!(result.server, "[redacted]");
    }
}
