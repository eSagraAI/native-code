//! Composio REST v3.1 client (https://backend.composio.dev/api/v3.1).
//!
//! Endpoints used (documented at https://docs.composio.dev/reference):
//! - `GET /toolkits?limit=1` — validate the project API key.
//! - `GET /toolkits?limit=1000&cursor=...` — paginated full toolkit catalog.
//! - `GET /connected_accounts?user_ids=...` — list the user's connections.
//! - `DELETE /connected_accounts/{nanoid}` — disconnect an app.
//! - `POST /tool_router/session` then `POST /tool_router/session/{id}/link` —
//!   create a Connect Link for the OAuth flow (Composio's current manual auth
//!   flow; it auto-creates the managed auth config when available). The link
//!   accepts an optional `alias` label for multi-account connections.
//! - `GET /tools?query=...&toolkit_slug=...&limit=...` — bounded tool search.
//! - `POST /tools/execute/{tool_slug}` — execute one tool with
//!   `version: "latest"` and an optional `connected_account_id`.
use super::catalog::{self, RemoteApp};
use super::http::{HttpRequest, HttpTransport};
use super::types::{
    ActionParameter, ActionSummary, ConnectedAccount, COMPOSIO_DEFAULT_BASE, USER_ID,
};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;
use zeroize::Zeroizing;

const SEARCH_TIMEOUT: Duration = Duration::from_secs(30);
const EXECUTE_TIMEOUT: Duration = Duration::from_secs(120);
const API_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_ERROR_CHARS: usize = 500;
const TOOLKITS_PAGE_LIMIT: &str = "1000";
const MAX_TOOLKIT_PAGES: usize = 20;

#[derive(Clone, Debug, PartialEq)]
pub struct ConnectLink {
    pub redirect_url: String,
    pub connected_account_id: String,
    pub session_id: String,
}

pub struct ComposioClient {
    api_key: Zeroizing<String>,
    transport: Arc<dyn HttpTransport>,
    base_url: String,
}

impl ComposioClient {
    pub fn new(
        api_key: Zeroizing<String>,
        transport: Arc<dyn HttpTransport>,
        base_url: Option<String>,
    ) -> Self {
        let base = base_url
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| COMPOSIO_DEFAULT_BASE.to_owned());
        Self {
            api_key,
            transport,
            base_url: base.trim_end_matches('/').to_owned(),
        }
    }

    fn scrub(&self, text: String) -> String {
        let key = self.api_key.as_str();
        if key.is_empty() {
            text
        } else {
            crate::vault::redact_secret(&text, key)
        }
    }

    fn request(
        &self,
        method: &str,
        path: &str,
        query: &[(&str, &str)],
        body: Option<Value>,
        timeout: Duration,
    ) -> Result<Value, String> {
        let mut url = url::Url::parse(&format!("{}{}", self.base_url, path)).map_err(|_| {
            "Invalid Composio base URL. Check NATIVE_CODE_COMPOSIO_BASE_URL.".to_owned()
        })?;
        if !query.is_empty() {
            let mut pairs = url.query_pairs_mut();
            for (key, value) in query {
                pairs.append_pair(key, value);
            }
        }
        let request = HttpRequest {
            method: method.to_owned(),
            url: url.to_string(),
            headers: vec![
                ("x-api-key".into(), self.api_key.as_str().to_owned()),
                ("Accept".into(), "application/json".into()),
            ],
            body,
            timeout,
        };
        let response = self
            .transport
            .request(&request)
            .map_err(|error| self.scrub(error))?;
        if (200..300).contains(&response.status) {
            if response.body.trim().is_empty() {
                return Ok(json!({}));
            }
            serde_json::from_str(&response.body)
                .map_err(|_| "Composio returned a response that was not valid JSON.".to_owned())
        } else {
            Err(self.scrub(error_from_response(response.status, &response.body)))
        }
    }

    pub fn test_key(&self) -> Result<String, String> {
        let value = self.request("GET", "/toolkits", &[("limit", "1")], None, API_TIMEOUT)?;
        let count = value
            .get("total_items")
            .and_then(Value::as_u64)
            .map(|count| format!(" ({count} toolkits available)"))
            .unwrap_or_default();
        Ok(format!("Composio API key is valid{count}."))
    }

    /// Fetches every toolkit page from `GET /toolkits` (max 1000 per page),
    /// normalizing the metadata for the cached combined catalog.
    pub fn list_toolkits(&self) -> Result<Vec<RemoteApp>, String> {
        let mut apps = Vec::new();
        let mut seen = HashSet::new();
        let mut cursor: Option<String> = None;
        for page in 0..MAX_TOOLKIT_PAGES {
            let mut query = vec![("limit", TOOLKITS_PAGE_LIMIT)];
            if let Some(cursor) = cursor.as_deref() {
                query.push(("cursor", cursor));
            }
            let value = self.request("GET", "/toolkits", &query, None, API_TIMEOUT)?;
            let items = value
                .get("items")
                .and_then(Value::as_array)
                .ok_or_else(|| "Composio returned no toolkits list.".to_owned())?;
            for item in items {
                let Some(slug) = item.get("slug").and_then(Value::as_str) else {
                    continue;
                };
                if !seen.insert(slug.to_owned()) {
                    continue;
                }
                let name = item.get("name").and_then(Value::as_str).unwrap_or(slug);
                let meta = item.get("meta");
                let description = meta
                    .and_then(|meta| meta.get("description"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let categories: Vec<String> = meta
                    .and_then(|meta| meta.get("categories"))
                    .and_then(Value::as_array)
                    .map(|categories| {
                        categories
                            .iter()
                            .filter_map(|category| {
                                category
                                    .get("id")
                                    .and_then(Value::as_str)
                                    .or_else(|| category.get("name").and_then(Value::as_str))
                            })
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
                let logo = meta
                    .and_then(|meta| meta.get("logo"))
                    .and_then(Value::as_str);
                let tools_count = meta
                    .and_then(|meta| meta.get("tools_count"))
                    .and_then(Value::as_u64)
                    .map(|count| count.min(u64::from(u32::MAX)) as u32)
                    .unwrap_or(0);
                if let Some(app) = catalog::normalize_remote_toolkit(
                    slug,
                    name,
                    description,
                    &categories,
                    logo,
                    tools_count,
                ) {
                    apps.push(app);
                }
            }
            let next = value
                .get("next_cursor")
                .and_then(Value::as_str)
                .filter(|cursor| !cursor.trim().is_empty())
                .map(str::to_owned);
            let Some(next) = next else {
                return finish_toolkits(apps);
            };
            if Some(next.as_str()) == cursor.as_deref() {
                return Err("Composio repeated a toolkit pagination cursor.".into());
            }
            if page + 1 == MAX_TOOLKIT_PAGES {
                return Err(format!(
                    "Composio toolkit catalog exceeded {MAX_TOOLKIT_PAGES} pages."
                ));
            }
            cursor = Some(next);
        }
        Err("Composio toolkit pagination did not finish.".into())
    }

    pub fn list_connected_accounts(&self) -> Result<Vec<ConnectedAccount>, String> {
        let mut accounts = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..5 {
            let mut query = vec![("user_ids", USER_ID), ("limit", "100")];
            if let Some(cursor) = &cursor {
                query.push(("cursor", cursor.as_str()));
            }
            let value = self.request("GET", "/connected_accounts", &query, None, API_TIMEOUT)?;
            let items = value
                .get("items")
                .and_then(Value::as_array)
                .ok_or_else(|| "Composio returned no connected accounts list.".to_owned())?;
            for item in items {
                let Some(id) = item.get("id").and_then(Value::as_str) else {
                    continue;
                };
                let Some(toolkit) = item
                    .get("toolkit")
                    .and_then(|toolkit| toolkit.get("slug"))
                    .and_then(Value::as_str)
                else {
                    continue;
                };
                let display_name = trimmed_field(
                    item.get("state")
                        .and_then(|state| state.get("val"))
                        .and_then(|val| val.get("displayName"))
                        .or_else(|| item.get("data").and_then(|data| data.get("displayName"))),
                );
                accounts.push(ConnectedAccount {
                    id: id.to_owned(),
                    toolkit: toolkit.to_owned(),
                    status: item
                        .get("status")
                        .and_then(Value::as_str)
                        .unwrap_or("UNKNOWN")
                        .to_owned(),
                    alias: trimmed_field(item.get("alias")),
                    display_name,
                    word_id: trimmed_field(item.get("word_id")),
                    disabled: item.get("is_disabled").and_then(Value::as_bool) == Some(true),
                });
            }
            cursor = value
                .get("next_cursor")
                .and_then(Value::as_str)
                .filter(|cursor| !cursor.is_empty())
                .map(str::to_owned);
            if cursor.is_none() {
                break;
            }
        }
        Ok(accounts)
    }

    /// Starts the manual OAuth flow through a tool-router session and its
    /// Connect Link. Returns the hosted URL to open in the user's browser.
    /// `alias` labels the new account (e.g. "Personal", "Work") for
    /// multi-account toolkits.
    pub fn connect(&self, toolkit: &str, alias: Option<&str>) -> Result<ConnectLink, String> {
        let toolkit = validate_toolkit(toolkit)?;
        let alias = validate_alias(alias)?;
        let session = self.request(
            "POST",
            "/tool_router/session",
            &[],
            Some(json!({
                "user_id": USER_ID,
                "toolkits": {"enable": [toolkit]},
                "manage_connections": {"enable": false},
                "workbench": {"enable": false},
                "search": {"enable": false},
                "execute": {"enable_multi_execute": false}
            })),
            API_TIMEOUT,
        )?;
        let session_id = session
            .get("session_id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| "Composio did not return a session id for the connection.".to_owned())?
            .to_owned();
        let mut link_body = json!({"toolkit": toolkit});
        if let Some(alias) = alias {
            link_body["alias"] = json!(alias);
        }
        let link = self.request(
            "POST",
            &format!("/tool_router/session/{}/link", encode_segment(&session_id)),
            &[],
            Some(link_body),
            API_TIMEOUT,
        )?;
        let redirect_url = link
            .get("redirect_url")
            .and_then(Value::as_str)
            .filter(|url| url.starts_with("https://"))
            .ok_or_else(|| "Composio did not return a secure Connect Link.".to_owned())?
            .to_owned();
        let connected_account_id = link
            .get("connected_account_id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .unwrap_or("")
            .to_owned();
        Ok(ConnectLink {
            redirect_url,
            connected_account_id,
            session_id,
        })
    }

    pub fn disconnect(&self, toolkit: &str) -> Result<usize, String> {
        let toolkit = validate_toolkit(toolkit)?;
        let accounts = self.list_connected_accounts()?;
        let mut removed = 0;
        for account in accounts
            .iter()
            .filter(|account| account.toolkit.eq_ignore_ascii_case(toolkit))
        {
            if !valid_account_id(&account.id) {
                return Err("Composio returned an invalid connected account id.".into());
            }
            self.request(
                "DELETE",
                &format!("/connected_accounts/{}", account.id),
                &[],
                None,
                API_TIMEOUT,
            )?;
            removed += 1;
        }
        Ok(removed)
    }

    pub fn test_connection(&self, toolkit: &str) -> Result<String, String> {
        let toolkit = validate_toolkit(toolkit)?;
        let accounts = self.list_connected_accounts()?;
        let matching: Vec<_> = accounts
            .iter()
            .filter(|account| account.toolkit.eq_ignore_ascii_case(toolkit))
            .collect();
        if let Some(active) = matching.iter().find(|account| account.is_active()) {
            return Ok(format!("Connected via Composio as {}.", active.label()));
        }
        if matching
            .iter()
            .any(|account| account.status.eq_ignore_ascii_case("INITIATED"))
        {
            return Err(
                "The Composio connection is pending. Finish the sign-in in the browser, then test again."
                    .into(),
            );
        }
        Err(format!(
            "{toolkit} is not connected in Composio. Connect it in Settings → Connectors."
        ))
    }

    pub fn search_tools(
        &self,
        query: &str,
        toolkit: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ActionSummary>, String> {
        let query = query.trim();
        if query.is_empty() {
            return Err("Provide a search query describing the action you need.".into());
        }
        if query.chars().count() > 500 {
            return Err("Search query is limited to 500 characters.".into());
        }
        let limit = limit.clamp(1, 20).to_string();
        let mut params: Vec<(&str, &str)> = vec![("query", query), ("limit", limit.as_str())];
        let toolkit = match toolkit {
            Some(slug) => {
                let slug = validate_toolkit(slug)?;
                params.push(("toolkit_slug", slug));
                Some(slug)
            }
            None => None,
        };
        let value = self.request("GET", "/tools", &params, None, SEARCH_TIMEOUT)?;
        let items = value
            .get("items")
            .and_then(Value::as_array)
            .ok_or_else(|| "Composio returned no tools list.".to_owned())?;
        let mut actions = Vec::new();
        for item in items {
            let Some(slug) = item.get("slug").and_then(Value::as_str) else {
                continue;
            };
            let toolkit_slug = item
                .get("toolkit")
                .and_then(|toolkit| toolkit.get("slug"))
                .and_then(Value::as_str)
                .or(toolkit)
                .unwrap_or("")
                .to_owned();
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(slug)
                .to_owned();
            let description = truncate(
                item.get("description")
                    .and_then(Value::as_str)
                    .unwrap_or(""),
                320,
            );
            let tags = item
                .get("tags")
                .and_then(Value::as_array)
                .map(|tags| {
                    tags.iter()
                        .filter_map(Value::as_str)
                        .take(8)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            let schema = item.get("input_parameters");
            let required: Vec<String> = schema
                .and_then(|schema| schema.get("required"))
                .and_then(Value::as_array)
                .map(|values| {
                    values
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            let mut parameters = Vec::new();
            if let Some(properties) = schema
                .and_then(|schema| schema.get("properties"))
                .and_then(Value::as_object)
            {
                for (name, property) in properties.iter().take(24) {
                    let kind = match property.get("type") {
                        Some(Value::String(kind)) => kind.clone(),
                        Some(Value::Array(kinds)) => kinds
                            .iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join("|"),
                        _ => "any".into(),
                    };
                    parameters.push(ActionParameter {
                        name: name.clone(),
                        kind,
                        required: required.contains(name),
                        description: truncate(
                            property
                                .get("description")
                                .and_then(Value::as_str)
                                .unwrap_or(""),
                            120,
                        ),
                    });
                }
            }
            actions.push(ActionSummary {
                slug: slug.to_owned(),
                name,
                toolkit: toolkit_slug,
                description,
                required,
                parameters,
                tags,
            });
        }
        Ok(actions)
    }

    pub fn execute_tool(
        &self,
        tool_slug: &str,
        arguments: &Value,
        connected_account_id: Option<&str>,
    ) -> Result<Value, String> {
        let slug = validate_tool_slug(tool_slug)?;
        if !arguments.is_object() && !arguments.is_null() {
            return Err("Tool arguments must be a JSON object.".into());
        }
        let mut body = json!({
            "user_id": USER_ID,
            "arguments": if arguments.is_null() { json!({}) } else { arguments.clone() },
            "version": "latest",
        });
        if let Some(account) = connected_account_id.filter(|id| valid_account_id(id)) {
            body["connected_account_id"] = json!(account);
        }
        let value = self.request(
            "POST",
            &format!("/tools/execute/{}", encode_segment(slug)),
            &[],
            Some(body),
            EXECUTE_TIMEOUT,
        )?;
        let successful = value
            .get("successful")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let error = value
            .get("error")
            .and_then(Value::as_str)
            .filter(|error| !error.trim().is_empty());
        if !successful || error.is_some() {
            let message = error.unwrap_or("Composio reported a failed tool execution.");
            return Err(self.scrub(format!("Composio tool {slug} failed: {message}")));
        }
        Ok(json!({
            "successful": true,
            "data": value.get("data").cloned().unwrap_or(Value::Null),
            "log_id": value.get("log_id").cloned().unwrap_or(Value::Null),
        }))
    }
}

fn finish_toolkits(apps: Vec<RemoteApp>) -> Result<Vec<RemoteApp>, String> {
    if apps.is_empty() {
        return Err("Composio returned an empty toolkit catalog.".into());
    }
    Ok(apps)
}

fn trimmed_field(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

fn validate_alias(alias: Option<&str>) -> Result<Option<String>, String> {
    let Some(alias) = alias else {
        return Ok(None);
    };
    let alias = alias.trim();
    if alias.is_empty() {
        return Ok(None);
    }
    if alias.chars().count() > 80 || alias.chars().any(|c| c.is_control()) {
        return Err("Account label must be 1..80 characters without control characters.".into());
    }
    Ok(Some(alias.to_owned()))
}

fn truncate(text: &str, max: usize) -> String {
    let mut out: String = text.chars().take(max).collect();
    if text.chars().count() > max {
        out.push('…');
    }
    out.trim().to_owned()
}

fn validate_toolkit(toolkit: &str) -> Result<&str, String> {
    let toolkit = toolkit.trim();
    if toolkit.is_empty()
        || toolkit.len() > 80
        || !toolkit
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    {
        return Err(format!("Invalid Composio toolkit slug {toolkit:?}."));
    }
    Ok(toolkit)
}

fn validate_tool_slug(slug: &str) -> Result<&str, String> {
    let slug = slug.trim();
    if slug.is_empty()
        || slug.len() > 120
        || !slug
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    {
        return Err(
            "Tool slug must be a Composio tool slug such as GITHUB_CREATE_AN_ISSUE.".into(),
        );
    }
    Ok(slug)
}

pub(super) fn valid_account_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 120
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn encode_segment(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

fn error_from_response(status: u16, body: &str) -> String {
    let parsed: Option<Value> = serde_json::from_str(body).ok();
    let error = parsed.as_ref().and_then(|value| value.get("error"));
    let message = error
        .and_then(|error| {
            error
                .get("message")
                .and_then(Value::as_str)
                .or_else(|| error.as_str())
        })
        .or_else(|| {
            parsed
                .as_ref()
                .and_then(|value| value.get("message"))
                .and_then(Value::as_str)
        })
        .unwrap_or_else(|| body.trim())
        .trim();
    let message = truncate(message, MAX_ERROR_CHARS);
    let suggested_fix = error
        .and_then(|error| error.get("suggested_fix"))
        .and_then(Value::as_str)
        .map(|fix| truncate(fix, 240))
        .filter(|fix| !fix.is_empty());
    let mut text = match status {
        401 | 403 => format!(
            "Composio rejected the API key or lacks permission (HTTP {status}). Update the Composio API key in Settings → Connectors."
        ),
        404 => format!("Composio could not find that resource (HTTP 404): {message}"),
        408 => "Composio timed out the request (HTTP 408). Retry in a moment.".to_owned(),
        429 => "Composio rate limit reached (HTTP 429). Wait a moment and retry.".to_owned(),
        500..=599 => format!("Composio is unavailable right now (HTTP {status}): {message}"),
        _ => format!("Composio rejected the request (HTTP {status}): {message}"),
    };
    if let Some(fix) = suggested_fix {
        text.push_str(&format!(" Hint: {fix}"));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connectors::http::{HttpResponse, MockTransport};

    fn make_client(
        replies: Vec<Result<HttpResponse, String>>,
    ) -> (ComposioClient, Arc<MockTransport>) {
        let transport = Arc::new(MockTransport::new(replies));
        let client = ComposioClient::new(
            Zeroizing::new("test-api-key".into()),
            transport.clone(),
            Some("https://backend.composio.dev/api/v3.1/".into()),
        );
        (client, transport)
    }

    fn ok(body: Value) -> Result<HttpResponse, String> {
        Ok(HttpResponse {
            status: 200,
            body: body.to_string(),
        })
    }

    #[test]
    fn test_key_sends_api_key_header_and_reports_counts() {
        let (client, transport) = make_client(vec![ok(json!({"total_items": 42}))]);
        let message = client.test_key().unwrap();
        assert!(message.contains("42"));
        let requests = transport.requests();
        assert_eq!(requests[0].method, "GET");
        assert_eq!(
            requests[0].url,
            "https://backend.composio.dev/api/v3.1/toolkits?limit=1"
        );
        assert!(requests[0]
            .headers
            .iter()
            .any(|(key, value)| key == "x-api-key" && value == "test-api-key"));
    }

    #[test]
    fn maps_auth_errors_to_actionable_messages_and_scrubs_key() {
        let (client, _) = make_client(vec![Ok(HttpResponse {
            status: 401,
            body:
                json!({"error": {"message": "bad key test-api-key", "suggested_fix": "rotate it"}})
                    .to_string(),
        })]);
        let error = client.test_key().unwrap_err();
        assert!(error.contains("Settings → Connectors"));
        assert!(!error.contains("test-api-key"));
        assert!(error.contains("rotate it"));
    }

    #[test]
    fn list_toolkits_paginates_and_normalizes_metadata() {
        let (client, transport) = make_client(vec![
            ok(json!({
                "items": [
                    {
                        "slug": "twilio",
                        "name": "Twilio",
                        "meta": {
                            "description": "Send SMS and voice messages.",
                            "logo": "https://logos.composio.dev/api/twilio",
                            "categories": [{"id": "phone-&-sms", "name": "phone & sms"}],
                            "tools_count": 42
                        }
                    },
                    {
                        "slug": "github",
                        "name": "GitHub",
                        "meta": {
                            "description": "Repositories and issues.",
                            "categories": [{"id": "developer-tools", "name": "developer tools"}],
                            "tools_count": 99
                        }
                    },
                    {"slug": "Bad-Slug", "name": "ignored"}
                ],
                "next_cursor": "page-2",
                "total_items": 3
            })),
            ok(json!({
                "items": [
                    {
                        "slug": "github",
                        "name": "GitHub duplicate",
                        "meta": {"description": "duplicate"}
                    },
                    {
                        "slug": "ai_helper",
                        "name": "AI Helper",
                        "meta": {
                            "description": "assistant",
                            "logo": "javascript:alert(1)",
                            "categories": [{"id": "artificial-intelligence"}]
                        }
                    }
                ],
                "next_cursor": null,
                "total_items": 4
            })),
        ]);
        let apps = client.list_toolkits().unwrap();
        let slugs: Vec<&str> = apps.iter().map(|app| app.slug.as_str()).collect();
        assert_eq!(slugs, vec!["twilio", "github", "ai_helper"]);
        let twilio = &apps[0];
        assert_eq!(twilio.name, "Twilio");
        assert_eq!(twilio.category, "communication");
        assert_eq!(twilio.tools_count, 42);
        assert_eq!(
            twilio.logo_url.as_deref(),
            Some("https://logos.composio.dev/api/twilio")
        );
        assert_eq!(apps[2].category, "other");
        assert!(apps[2].logo_url.is_none());
        let requests = transport.requests();
        assert_eq!(requests.len(), 2);
        assert_eq!(
            requests[0].url,
            "https://backend.composio.dev/api/v3.1/toolkits?limit=1000"
        );
        assert_eq!(
            requests[1].url,
            "https://backend.composio.dev/api/v3.1/toolkits?limit=1000&cursor=page-2"
        );
        // An empty catalog is an error instead of silently clearing the cache.
        let (client, _) = make_client(vec![ok(json!({"items": []}))]);
        assert!(client.list_toolkits().is_err());
        // A repeated cursor is rejected.
        let (client, _) = make_client(vec![
            ok(json!({"items": [{"slug": "a", "name": "A", "meta": {}}], "next_cursor": "same"})),
            ok(json!({"items": [{"slug": "b", "name": "B", "meta": {}}], "next_cursor": "same"})),
        ]);
        assert!(client.list_toolkits().unwrap_err().contains("cursor"));
    }

    #[test]
    fn connect_creates_session_and_link_and_parses_redirect() {
        let (client, transport) = make_client(vec![
            ok(json!({"session_id": "trs_123"})),
            ok(json!({
                "redirect_url": "https://connect.composio.dev/link/ln_abc",
                "connected_account_id": "ca_123"
            })),
        ]);
        let link = client.connect("gmail", Some("  Trabajo  ")).unwrap();
        assert_eq!(
            link.redirect_url,
            "https://connect.composio.dev/link/ln_abc"
        );
        assert_eq!(link.connected_account_id, "ca_123");
        assert_eq!(link.session_id, "trs_123");
        let requests = transport.requests();
        assert_eq!(requests[0].method, "POST");
        assert_eq!(
            requests[0].url,
            "https://backend.composio.dev/api/v3.1/tool_router/session"
        );
        let session_body = requests[0].body.as_ref().unwrap();
        assert_eq!(session_body["user_id"], USER_ID);
        assert_eq!(session_body["toolkits"]["enable"][0], "gmail");
        assert_eq!(session_body["manage_connections"]["enable"], false);
        assert_eq!(requests[1].method, "POST");
        assert_eq!(
            requests[1].url,
            "https://backend.composio.dev/api/v3.1/tool_router/session/trs_123/link"
        );
        assert_eq!(requests[1].body.as_ref().unwrap()["toolkit"], "gmail");
        assert_eq!(requests[1].body.as_ref().unwrap()["alias"], "Trabajo");
        // Unsafe redirect URLs and overlong labels are rejected.
        let (client, transport) = make_client(vec![
            ok(json!({"session_id": "trs_1"})),
            ok(json!({"redirect_url": "javascript:alert(1)", "connected_account_id": "ca"})),
        ]);
        assert!(client.connect("gmail", None).is_err());
        assert!(client.connect("gmail", Some(&"x".repeat(81))).is_err());
        assert_eq!(transport.requests().len(), 2);
    }

    #[test]
    fn lists_connected_accounts_without_serializing_state_secrets() {
        let (client, transport) = make_client(vec![ok(json!({
            "items": [
                {
                    "id": "ca_1",
                    "toolkit": {"slug": "github"},
                    "status": "ACTIVE",
                    "alias": "work",
                    "is_disabled": false,
                    "state": {"val": {"displayName": "Octo", "access_token": "never-leak"}}
                },
                {
                    "id": "ca_2",
                    "toolkit": {"slug": "slack"},
                    "status": "EXPIRED",
                    "is_disabled": true
                }
            ],
            "next_cursor": null
        }))]);
        let accounts = client.list_connected_accounts().unwrap();
        assert_eq!(accounts.len(), 2);
        assert!(accounts[0].is_active());
        assert_eq!(accounts[0].label(), "work");
        assert_eq!(accounts[0].display_name.as_deref(), Some("Octo"));
        assert!(!accounts[1].is_active());
        assert_eq!(accounts[1].label(), "ca_2");
        assert!(accounts[0].matches("WORK"));
        assert!(accounts[0].matches("octo"));
        assert!(accounts[0].matches("ca_1"));
        assert!(!accounts[0].matches("other"));
        let encoded = serde_json::to_string(&accounts).unwrap();
        assert!(!encoded.contains("never-leak"));
        assert_eq!(
            transport.requests()[0].url,
            "https://backend.composio.dev/api/v3.1/connected_accounts?user_ids=native-code-desktop&limit=100"
        );
    }

    #[test]
    fn disconnect_deletes_every_matching_account() {
        let (client, transport) = make_client(vec![
            ok(json!({
                "items": [
                    {"id": "ca_1", "toolkit": {"slug": "github"}, "status": "ACTIVE"},
                    {"id": "ca_2", "toolkit": {"slug": "github"}, "status": "EXPIRED"},
                    {"id": "ca_3", "toolkit": {"slug": "slack"}, "status": "ACTIVE"}
                ]
            })),
            ok(json!({"deleted": true})),
            ok(json!({"deleted": true})),
        ]);
        assert_eq!(client.disconnect("github").unwrap(), 2);
        let requests = transport.requests();
        assert_eq!(requests[1].method, "DELETE");
        assert_eq!(
            requests[1].url,
            "https://backend.composio.dev/api/v3.1/connected_accounts/ca_1"
        );
        assert_eq!(
            requests[2].url,
            "https://backend.composio.dev/api/v3.1/connected_accounts/ca_2"
        );
    }

    #[test]
    fn search_returns_compact_actions_with_required_and_property_summary() {
        let (client, transport) = make_client(vec![ok(json!({
        "items": [{
            "slug": "GITHUB_CREATE_AN_ISSUE",
            "name": "Create an issue",
            "toolkit": {"slug": "github"},
            "description": "Creates an issue in a repository.",
            "tags": ["write", "issues"],
            "input_parameters": {
                "type": "object",
                "required": ["owner", "repo", "title"],
                "properties": {
                    "owner": {"type": "string", "description": "Repository owner"},
                    "repo": {"type": "string", "description": "Repository name"},
                    "title": {"type": "string", "description": "Issue title"},
                    "labels": {"type": "array", "description": "Labels"}
                }
            }
        }]}))]);
        let actions = client
            .search_tools("create issue", Some("github"), 8)
            .unwrap();
        assert_eq!(actions.len(), 1);
        let action = &actions[0];
        assert_eq!(action.slug, "GITHUB_CREATE_AN_ISSUE");
        assert_eq!(action.toolkit, "github");
        assert_eq!(action.required, vec!["owner", "repo", "title"]);
        assert_eq!(action.parameters.len(), 4);
        assert!(action
            .parameters
            .iter()
            .any(|p| p.name == "owner" && p.required));
        let url = &transport.requests()[0].url;
        assert!(url.contains("query=create+issue") || url.contains("query=create%20issue"));
        assert!(url.contains("toolkit_slug=github"));
        assert!(url.contains("limit=8"));
        assert!(client.search_tools("  ", None, 8).is_err());
    }

    #[test]
    fn execute_uses_user_id_version_and_maps_failures() {
        let (client, transport) = make_client(vec![ok(json!({
            "successful": true,
            "data": {"number": 7},
            "error": null,
            "log_id": "log_1"
        }))]);
        let value = client
            .execute_tool(
                "GITHUB_CREATE_AN_ISSUE",
                &json!({"title": "Hi"}),
                Some("ca_1"),
            )
            .unwrap();
        assert_eq!(value["data"]["number"], 7);
        let request = &transport.requests()[0];
        assert_eq!(
            request.url,
            "https://backend.composio.dev/api/v3.1/tools/execute/GITHUB_CREATE_AN_ISSUE"
        );
        let body = request.body.as_ref().unwrap();
        assert_eq!(body["user_id"], USER_ID);
        assert_eq!(body["version"], "latest");
        assert_eq!(body["connected_account_id"], "ca_1");
        assert_eq!(body["arguments"]["title"], "Hi");

        let (client, _) = make_client(vec![ok(json!({
            "successful": false,
            "data": {},
            "error": "missing scope"
        }))]);
        let error = client
            .execute_tool("GITHUB_CREATE_AN_ISSUE", &json!({}), None)
            .unwrap_err();
        assert!(error.contains("missing scope"));
        assert!(client
            .execute_tool("github_create_issue", &json!({}), None)
            .is_err());
    }
}
