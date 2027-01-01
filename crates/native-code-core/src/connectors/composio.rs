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
    ActionParameter, ActionSummary, ConnectedAccount, TriggerConfigField, TriggerTypeView,
    COMPOSIO_DEFAULT_BASE, USER_ID,
};
use crate::app_events::TriggerEvent;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TriggerInstanceInfo {
    pub trigger_id: String,
    pub delivery_type: String,
    pub fallback_reason: String,
    pub polling_interval: Option<u32>,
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

    fn send(
        &self,
        method: &str,
        path: &str,
        query: &[(&str, &str)],
        body: Option<Value>,
        timeout: Duration,
    ) -> Result<(u16, String), String> {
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
        Ok((response.status, response.body))
    }

    fn request(
        &self,
        method: &str,
        path: &str,
        query: &[(&str, &str)],
        body: Option<Value>,
        timeout: Duration,
    ) -> Result<Value, String> {
        let (status, body) = self.send(method, path, query, body, timeout)?;
        if (200..300).contains(&status) {
            if body.trim().is_empty() {
                return Ok(json!({}));
            }
            serde_json::from_str(&body)
                .map_err(|_| "Composio returned a response that was not valid JSON.".to_owned())
        } else {
            Err(self.scrub(error_from_response(status, &body)))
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

    /// Lists trigger types for one toolkit (`GET /triggers_types`), paginated
    /// with the documented maximum of 50 per page.
    pub fn list_trigger_types(&self, toolkit: &str) -> Result<Vec<TriggerTypeView>, String> {
        let toolkit = validate_toolkit(toolkit)?;
        let mut triggers = Vec::new();
        let mut seen = HashSet::new();
        let mut cursor: Option<String> = None;
        for page in 0..20 {
            let mut query = vec![("toolkit_slugs", toolkit), ("limit", "50")];
            if let Some(cursor) = cursor.as_deref() {
                query.push(("cursor", cursor));
            }
            let value = self.request("GET", "/triggers_types", &query, None, API_TIMEOUT)?;
            let items = value
                .get("items")
                .and_then(Value::as_array)
                .ok_or_else(|| "Composio returned no trigger types list.".to_owned())?;
            for item in items {
                let Some(raw_slug) = item.get("slug").and_then(Value::as_str) else {
                    continue;
                };
                let slug = raw_slug.trim().to_ascii_uppercase();
                if !valid_trigger_slug(&slug) || !seen.insert(slug.clone()) {
                    continue;
                }
                let name = item
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .unwrap_or(&slug)
                    .to_owned();
                let description = truncate(
                    item.get("description")
                        .and_then(Value::as_str)
                        .unwrap_or(""),
                    320,
                );
                let trigger_toolkit = item
                    .get("toolkit")
                    .and_then(|toolkit| toolkit.get("slug"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|slug| !slug.is_empty())
                    .unwrap_or(toolkit)
                    .to_owned();
                let mut types: Vec<String> = item
                    .get("types")
                    .and_then(Value::as_array)
                    .map(|values| {
                        values
                            .iter()
                            .filter_map(Value::as_str)
                            .filter(|kind| matches!(*kind, "webhook" | "poll"))
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
                if types.is_empty() {
                    if let Some(kind) = item.get("type").and_then(Value::as_str) {
                        if matches!(kind, "webhook" | "poll") {
                            types.push(kind.to_owned());
                        }
                    }
                }
                let requires_webhook_endpoint_setup = item
                    .get("requires_webhook_endpoint_setup")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let config = item.get("config");
                let required: Vec<&str> = config
                    .and_then(|config| config.get("required"))
                    .and_then(Value::as_array)
                    .map(|values| values.iter().filter_map(Value::as_str).collect())
                    .unwrap_or_default();
                let mut config_fields = Vec::new();
                if let Some(properties) = config
                    .and_then(|config| config.get("properties"))
                    .and_then(Value::as_object)
                {
                    for (name, property) in properties.iter().take(30) {
                        let kind = match property.get("type") {
                            Some(Value::String(kind)) => kind.clone(),
                            Some(Value::Array(kinds)) => kinds
                                .iter()
                                .filter_map(Value::as_str)
                                .collect::<Vec<_>>()
                                .join("|"),
                            _ => "any".into(),
                        };
                        config_fields.push(TriggerConfigField {
                            name: name.clone(),
                            kind,
                            required: required.contains(&name.as_str()),
                            description: truncate(
                                property
                                    .get("description")
                                    .and_then(Value::as_str)
                                    .unwrap_or(""),
                                160,
                            ),
                        });
                    }
                }
                triggers.push(TriggerTypeView {
                    slug,
                    name,
                    description,
                    toolkit: trigger_toolkit,
                    types,
                    requires_webhook_endpoint_setup,
                    config_fields,
                });
            }
            let next = value
                .get("next_cursor")
                .and_then(Value::as_str)
                .filter(|cursor| !cursor.trim().is_empty())
                .map(str::to_owned);
            let Some(next) = next else {
                return Ok(triggers);
            };
            if Some(next.as_str()) == cursor.as_deref() {
                return Err("Composio repeated a trigger types pagination cursor.".into());
            }
            if page + 1 == 20 {
                return Err("Composio trigger types exceeded 20 pages.".into());
            }
            cursor = Some(next);
        }
        Err("Composio trigger types pagination did not finish.".into())
    }

    /// Creates or updates a trigger instance idempotently for the pinned
    /// connected account.
    pub fn upsert_trigger(
        &self,
        trigger_slug: &str,
        trigger_config: &Value,
        connected_account_id: Option<&str>,
    ) -> Result<TriggerInstanceInfo, String> {
        let slug = validate_trigger_slug(trigger_slug)?;
        if !trigger_config.is_object() && !trigger_config.is_null() {
            return Err("Trigger config must be a JSON object.".into());
        }
        let mut body = json!({
            "user_id": USER_ID,
            "trigger_config": if trigger_config.is_null() { json!({}) } else { trigger_config.clone() },
            "toolkit_versions": "latest",
        });
        if let Some(account) = connected_account_id.filter(|id| valid_account_id(id)) {
            body["connected_account_id"] = json!(account);
        }
        let path = format!("/trigger_instances/{}/upsert", encode_segment(&slug));
        let (status, text) = self.send("POST", &path, &[], Some(body), API_TIMEOUT)?;
        if !(200..300).contains(&status) {
            return Err(self.scrub(error_from_response(status, &text)));
        }
        let value: Value = serde_json::from_str(&text)
            .map_err(|_| "Composio returned a response that was not valid JSON.".to_owned())?;
        let trigger_id = value
            .get("trigger_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| valid_trigger_instance_id(id))
            .ok_or_else(|| "Composio did not return a valid trigger instance id.".to_owned())?
            .to_owned();
        let delivery_type = match value.get("type").and_then(Value::as_str) {
            Some(kind @ ("webhook" | "poll")) => kind.to_owned(),
            _ => "webhook".to_owned(),
        };
        let fallback_reason = truncate(
            value
                .get("fallback_reason")
                .and_then(Value::as_str)
                .unwrap_or(""),
            320,
        );
        let polling_interval = value
            .get("polling_interval")
            .and_then(Value::as_u64)
            .map(|minutes| minutes.min(u64::from(u32::MAX)) as u32);
        Ok(TriggerInstanceInfo {
            trigger_id,
            delivery_type,
            fallback_reason,
            polling_interval,
        })
    }

    /// Enables or disables a trigger instance. HTTP 409 (already in the
    /// requested state) is treated as success so reconciliation is idempotent.
    pub fn set_trigger_status(&self, trigger_id: &str, enabled: bool) -> Result<(), String> {
        let trigger_id = validate_trigger_instance_id(trigger_id)?;
        let body = json!({
            "status": if enabled { "enable" } else { "disable" },
            "user_id": USER_ID,
        });
        let path = format!("/trigger_instances/manage/{}", encode_segment(trigger_id));
        let (status, text) = self.send("PATCH", &path, &[], Some(body), API_TIMEOUT)?;
        if (200..300).contains(&status) || status == 409 {
            return Ok(());
        }
        Err(self.scrub(error_from_response(status, &text)))
    }

    /// Deletes a trigger instance, treating already-deleted responses
    /// (404/409/410) as success.
    pub fn delete_trigger(&self, trigger_id: &str) -> Result<(), String> {
        let trigger_id = validate_trigger_instance_id(trigger_id)?;
        let path = format!("/trigger_instances/manage/{}", encode_segment(trigger_id));
        let (status, text) = self.send("DELETE", &path, &[], None, API_TIMEOUT)?;
        if (200..300).contains(&status) || matches!(status, 404 | 409 | 410) {
            return Ok(());
        }
        Err(self.scrub(error_from_response(status, &text)))
    }

    /// Polls Composio's trigger log endpoint (the same `x-internal` endpoint
    /// used by the official CLI's `composio dev logs triggers`) as the
    /// delivery fallback when no public webhook URL is available.
    pub fn list_trigger_logs(
        &self,
        trigger_id: &str,
        from_ms: i64,
        to_ms: i64,
        limit: usize,
    ) -> Result<Vec<TriggerEvent>, String> {
        let trigger_id = validate_trigger_instance_id(trigger_id)?;
        let limit = limit.clamp(1, 100);
        let mut events = Vec::new();
        let mut seen = HashSet::new();
        let mut cursor: Option<String> = None;
        for page in 0..4 {
            let mut body = json!({
                "from": from_ms.max(0),
                "to": to_ms.max(0),
                "limit": limit,
                "include_payload": true,
                "search_params": [
                    {"field": "trigger_id", "operation": "==", "value": trigger_id}
                ],
            });
            if let Some(cursor) = cursor.as_deref() {
                body["cursor"] = json!(cursor);
            }
            let value = self.request(
                "POST",
                "/internal/trigger/logs",
                &[],
                Some(body),
                API_TIMEOUT,
            )?;
            let items = value
                .get("data")
                .and_then(Value::as_array)
                .ok_or_else(|| "Composio returned no trigger logs list.".to_owned())?;
            for item in items {
                if let Some(event) = parse_trigger_log(item, trigger_id, to_ms) {
                    if seen.insert(event.delivery_id.clone()) {
                        events.push(event);
                    }
                }
            }
            let next = value
                .get("nextCursor")
                .or_else(|| value.get("next_cursor"))
                .and_then(Value::as_str)
                .filter(|cursor| !cursor.trim().is_empty())
                .map(str::to_owned);
            let Some(next) = next else {
                break;
            };
            if Some(next.as_str()) == cursor.as_deref() || page == 3 {
                break;
            }
            cursor = Some(next);
        }
        Ok(events)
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

fn valid_trigger_slug(slug: &str) -> bool {
    let slug = slug.trim();
    !slug.is_empty()
        && slug.len() <= 200
        && slug
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

fn validate_trigger_slug(slug: &str) -> Result<String, String> {
    let normalized = slug.trim().to_ascii_uppercase();
    if !valid_trigger_slug(&normalized) {
        return Err(
            "Trigger slug must be a Composio trigger type slug such as GITHUB_COMMIT_EVENT.".into(),
        );
    }
    Ok(normalized)
}

fn valid_trigger_instance_id(id: &str) -> bool {
    let id = id.trim();
    !id.is_empty()
        && id.len() <= 120
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn validate_trigger_instance_id(id: &str) -> Result<&str, String> {
    let id = id.trim();
    if !valid_trigger_instance_id(id) {
        return Err("Invalid Composio trigger instance id.".into());
    }
    Ok(id)
}

fn parse_maybe_json(value: Option<&Value>) -> Option<Value> {
    match value? {
        Value::Null => None,
        Value::String(text) => {
            let trimmed = text.trim();
            if (trimmed.starts_with('{') && trimmed.ends_with('}'))
                || (trimmed.starts_with('[') && trimmed.ends_with(']'))
            {
                serde_json::from_str::<Value>(trimmed).ok()
            } else {
                Some(Value::String(text.clone()))
            }
        }
        other => Some(other.clone()),
    }
}

fn extract_event_data(payload: Value) -> Value {
    match payload {
        Value::Object(map) => {
            let is_envelope = map.contains_key("data")
                && (map.get("type").and_then(Value::as_str) == Some("composio.trigger.message")
                    || map.contains_key("metadata"));
            if is_envelope {
                map.get("data").cloned().unwrap_or(Value::Null)
            } else {
                Value::Object(map)
            }
        }
        other => other,
    }
}

fn log_field<'a>(item: &'a Value, meta: Option<&'a Value>, names: &[&str]) -> Option<&'a str> {
    for name in names {
        if let Some(value) = item.get(*name).and_then(Value::as_str) {
            let value = value.trim();
            if !value.is_empty() {
                return Some(value);
            }
        }
    }
    if let Some(meta) = meta {
        for name in names {
            if let Some(value) = meta.get(*name).and_then(Value::as_str) {
                let value = value.trim();
                if !value.is_empty() {
                    return Some(value);
                }
            }
        }
    }
    None
}

fn parse_timestamp_ms(value: Option<&Value>, fallback: i64) -> i64 {
    let Some(value) = value else {
        return fallback;
    };
    match value {
        Value::Number(number) => {
            let raw = number.as_i64().unwrap_or(fallback);
            if raw > 0 && raw < 10_000_000_000 {
                raw.saturating_mul(1_000)
            } else {
                raw
            }
        }
        Value::String(text) => {
            let text = text.trim();
            if let Ok(date) = chrono::DateTime::parse_from_rfc3339(text) {
                return date.timestamp_millis();
            }
            if let Ok(number) = text.parse::<i64>() {
                return if number > 0 && number < 10_000_000_000 {
                    number.saturating_mul(1_000)
                } else {
                    number
                };
            }
            fallback
        }
        _ => fallback,
    }
}

fn parse_trigger_log(
    item: &Value,
    requested_trigger_id: &str,
    fallback_time: i64,
) -> Option<TriggerEvent> {
    let meta = item.get("meta");
    let created = item.get("createdAt").or_else(|| item.get("created_at"));
    let created = created
        .or_else(|| meta.and_then(|meta| meta.get("createdAt").or_else(|| meta.get("created_at"))));
    let occurred_at = parse_timestamp_ms(created, fallback_time);
    let status = log_field(item, meta, &["status"]).unwrap_or("success");
    let failed = status.eq_ignore_ascii_case("error")
        || status.eq_ignore_ascii_case("failed")
        || status.eq_ignore_ascii_case("failure");
    let client_error = log_field(
        item,
        meta,
        &["triggerClientError", "trigger_client_error", "error"],
    );
    let error = client_error.unwrap_or("").to_owned();
    let payload = meta
        .and_then(|meta| {
            parse_maybe_json(
                meta.get("triggerClientPayload")
                    .or_else(|| meta.get("trigger_client_payload"))
                    .or_else(|| meta.get("triggerProviderPayload"))
                    .or_else(|| meta.get("trigger_provider_payload")),
            )
        })
        .or_else(|| parse_maybe_json(item.get("payloadReceived")))
        .or_else(|| parse_maybe_json(item.get("payload")))
        .unwrap_or_else(|| json!({}));
    let data = extract_event_data(payload);
    let log_id = log_field(item, meta, &["id", "logId", "log_id"])
        .map(str::to_owned)
        .unwrap_or_else(|| {
            let raw = serde_json::to_string(item).unwrap_or_default();
            let digest = Sha256::digest(raw.as_bytes());
            let mut out = String::new();
            for byte in <[u8; 32]>::from(digest) {
                out.push_str(&format!("{byte:02x}"));
            }
            out.chars().take(32).collect()
        });
    let connected_account_id = log_field(
        item,
        meta,
        &[
            "connectedAccountId",
            "connected_account_id",
            "connectionId",
            "connection_id",
        ],
    )
    .unwrap_or("")
    .to_owned();
    let toolkit = log_field(
        item,
        meta,
        &["appName", "app_name", "toolkit", "toolkit_key"],
    )
    .unwrap_or("")
    .to_owned();
    let trigger_slug = log_field(item, meta, &["triggerName", "trigger_name"])
        .unwrap_or("")
        .to_owned();
    Some(TriggerEvent {
        delivery_id: log_id,
        trigger_id: requested_trigger_id.to_owned(),
        trigger_slug,
        toolkit,
        connected_account_id,
        occurred_at,
        data,
        failed,
        error,
    })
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
            headers: Vec::new(),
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
            headers: Vec::new(),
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

    #[test]
    fn trigger_types_paginate_and_normalize_config_schema() {
        let (client, transport) = make_client(vec![
            ok(json!({
                "items": [{
                    "slug": "github_commit_event",
                    "name": "Commit event",
                    "description": "A new commit was pushed",
                    "type": "webhook",
                    "types": ["webhook"],
                    "toolkit": {"slug": "github"},
                    "config": {
                        "type": "object",
                        "required": ["owner", "repo"],
                        "properties": {
                            "owner": {"type": "string", "description": "Repository owner"},
                            "repo": {"type": "string", "description": "Repository name"}
                        }
                    },
                    "requires_webhook_endpoint_setup": false
                }],
                "next_cursor": "page-2"
            })),
            ok(json!({
                "items": [{
                    "slug": "GITHUB_PR_EVENT",
                    "name": "PR event",
                    "description": "Pull request activity",
                    "types": ["poll", "webhook"],
                    "toolkit": {"slug": "github"},
                    "config": {"properties": {}},
                    "requires_webhook_endpoint_setup": true
                }],
                "next_cursor": null
            })),
        ]);
        let triggers = client.list_trigger_types("github").unwrap();
        assert_eq!(triggers.len(), 2);
        assert_eq!(triggers[0].slug, "GITHUB_COMMIT_EVENT");
        assert_eq!(triggers[0].required_fields(), vec!["owner", "repo"]);
        assert_eq!(triggers[0].config_fields.len(), 2);
        assert!(triggers[1].requires_webhook_endpoint_setup);
        assert_eq!(triggers[1].delivery_label(), "Polling");
        let requests = transport.requests();
        assert_eq!(requests.len(), 2);
        assert!(requests[0]
            .url
            .contains("/triggers_types?toolkit_slugs=github"));
        assert!(requests[0].url.contains("limit=50"));
        assert!(requests[1].url.contains("cursor=page-2"));
    }

    #[test]
    fn upsert_status_and_delete_trigger_are_idempotent() {
        let (client, transport) = make_client(vec![
            ok(json!({
                "trigger_id": "ti_abc123",
                "type": "poll",
                "fallback_reason": "No webhook endpoint",
                "polling_interval": 2
            })),
            Ok(HttpResponse {
                status: 409,
                body: "{}".into(),
                headers: Vec::new(),
            }),
            ok(json!({"status": "success"})),
            Ok(HttpResponse {
                status: 410,
                body: "{}".into(),
                headers: Vec::new(),
            }),
        ]);
        let info = client
            .upsert_trigger(
                "github_commit_event",
                &json!({"owner": "acme", "repo": "app"}),
                Some("ca_work"),
            )
            .unwrap();
        assert_eq!(info.trigger_id, "ti_abc123");
        assert_eq!(info.delivery_type, "poll");
        assert_eq!(info.fallback_reason, "No webhook endpoint");
        assert_eq!(info.polling_interval, Some(2));
        let requests = transport.requests();
        assert_eq!(requests[0].method, "POST");
        assert_eq!(
            requests[0].url,
            "https://backend.composio.dev/api/v3.1/trigger_instances/GITHUB_COMMIT_EVENT/upsert"
        );
        let body = requests[0].body.as_ref().unwrap();
        assert_eq!(body["user_id"], USER_ID);
        assert_eq!(body["connected_account_id"], "ca_work");
        assert_eq!(body["trigger_config"]["owner"], "acme");
        assert_eq!(body["toolkit_versions"], "latest");

        // 409 means already disabled/enabled; reconcile treats it as success.
        client.set_trigger_status("ti_abc123", false).unwrap();
        let requests = transport.requests();
        assert_eq!(requests[1].method, "PATCH");
        assert_eq!(
            requests[1].url,
            "https://backend.composio.dev/api/v3.1/trigger_instances/manage/ti_abc123"
        );
        assert_eq!(requests[1].body.as_ref().unwrap()["status"], "disable");
        client.set_trigger_status("ti_abc123", true).unwrap();
        let requests = transport.requests();
        assert_eq!(requests[2].body.as_ref().unwrap()["status"], "enable");
        // 410 means already gone; cleanup is idempotent.
        client.delete_trigger("ti_abc123").unwrap();
        let requests = transport.requests();
        assert_eq!(requests[3].method, "DELETE");
        assert!(client
            .upsert_trigger("bad slug!", &json!({}), None)
            .is_err());
        assert!(client.set_trigger_status("bad/id", true).is_err());
    }

    #[test]
    fn trigger_logs_parse_v3_payloads_and_failures() {
        let (client, transport) = make_client(vec![ok(json!({
            "data": [
                {
                    "id": "log_1",
                    "connectionId": "ca_1",
                    "appName": "github",
                    "createdAt": "2026-01-15T10:30:00Z",
                    "status": "success",
                    "meta": {
                        "triggerName": "GITHUB_COMMIT_EVENT",
                        "triggerClientPayload": "{\"type\":\"composio.trigger.message\",\"metadata\":{\"trigger_slug\":\"GITHUB_COMMIT_EVENT\"},\"data\":{\"action\":\"opened\",\"number\":7}}"
                    }
                },
                {
                    "id": "log_2",
                    "connectionId": "ca_1",
                    "appName": "github",
                    "createdAt": 1768473000000i64,
                    "status": "error",
                    "meta": {
                        "triggerName": "GITHUB_COMMIT_EVENT",
                        "triggerClientError": "provider rejected",
                        "triggerProviderPayload": "{\"action\":\"closed\"}"
                    }
                }
            ],
            "nextCursor": null
        }))]);
        let events = client
            .list_trigger_logs("ti_abc123", 1_000, 2_000, 50)
            .unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].delivery_id, "log_1");
        assert_eq!(events[0].trigger_id, "ti_abc123");
        assert_eq!(events[0].trigger_slug, "GITHUB_COMMIT_EVENT");
        assert_eq!(events[0].connected_account_id, "ca_1");
        assert_eq!(events[0].data["action"], "opened");
        assert_eq!(events[0].occurred_at, 1_768_473_000_000);
        assert!(!events[0].failed);
        assert!(events[1].failed);
        assert_eq!(events[1].error, "provider rejected");
        assert_eq!(events[1].data["action"], "closed");
        let request = &transport.requests()[0];
        assert_eq!(request.method, "POST");
        assert!(request.url.ends_with("/internal/trigger/logs"));
        let body = request.body.as_ref().unwrap();
        assert_eq!(body["include_payload"], true);
        assert_eq!(body["search_params"][0]["field"], "trigger_id");
        assert_eq!(body["search_params"][0]["value"], "ti_abc123");
    }
}
