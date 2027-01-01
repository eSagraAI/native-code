//! Execution of the connectors tools exposed to models. Every reply is compact
//! JSON and never contains API keys or OAuth tokens.
use super::approval;
use super::service::{is_risky_tool, ConnectorsService};
use super::tool_spec::{documentation_text, TOOL_NAMES};
use super::types::{BackendPreference, ConnectOutcome};
use crate::interact::AskService;
use serde_json::{json, Value};

/// Runs a connectors tool outside any session turn. An action that creates,
/// modifies, sends or deletes data is refused here: there is nobody to ask.
/// Session turns use [`execute_for_session`], which pauses for the user.
pub fn execute(
    tool: &str,
    arguments: &Value,
    service: &ConnectorsService,
) -> Result<String, String> {
    dispatch(tool, arguments, service, None)
}

/// Runs a connectors tool inside the turn of `session`. An action that
/// creates, modifies, sends or deletes data pauses for the user's decision on
/// an in-app approval card; the agent cannot approve it itself.
pub fn execute_for_session(
    tool: &str,
    arguments: &Value,
    service: &ConnectorsService,
    session: i64,
) -> Result<String, String> {
    execute_in_turn(
        tool,
        arguments,
        service,
        session,
        crate::interact::ask_service(),
    )
}

/// [`execute_for_session`] against a given question broker.
pub(crate) fn execute_in_turn(
    tool: &str,
    arguments: &Value,
    service: &ConnectorsService,
    session: i64,
    broker: &AskService,
) -> Result<String, String> {
    dispatch(tool, arguments, service, Some((broker, session)))
}

fn dispatch(
    tool: &str,
    arguments: &Value,
    service: &ConnectorsService,
    turn: Option<(&AskService, i64)>,
) -> Result<String, String> {
    if !TOOL_NAMES.contains(&tool) {
        return Err(format!(
            "Unknown connectors tool {tool}. Call connectors_docs."
        ));
    }
    let arguments = if arguments.is_null() {
        json!({})
    } else if arguments.is_object() {
        arguments.clone()
    } else {
        return Err("Connectors tool arguments must be a JSON object.".into());
    };
    match tool {
        "connectors_docs" => Ok(documentation_text()),
        "connectors_list" => list(&arguments, service),
        "connectors_search" => search(&arguments, service),
        "connectors_execute" => {
            let input = parse_execute(&arguments)?;
            if is_risky_tool(&input.slug) {
                let Some((broker, session)) = turn else {
                    return Err(approval::no_session(&input.slug));
                };
                approval::request(
                    broker,
                    session,
                    &input.slug,
                    &input.arguments,
                    input.account.as_deref(),
                    approval::APPROVAL_WAIT,
                )?;
            }
            execute_action(&input, service)
        }
        "connectors_connect" => connect(&arguments, service),
        "connectors_test" => test(&arguments, service),
        "connectors_set_backend" => set_backend(&arguments, service),
        _ => Err(format!("Unknown connectors tool {tool}")),
    }
}

fn encode(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "{}".into())
}

fn text(arguments: &Value, key: &str, max: usize) -> Result<String, String> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty() && value.chars().count() <= max)
        .map(str::to_owned)
        .ok_or_else(|| format!("Provide {key} (1..{max} characters)."))
}

fn optional_text(arguments: &Value, key: &str, max: usize) -> Result<Option<String>, String> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => text(arguments, key, max).map(Some),
    }
}

fn list(arguments: &Value, service: &ConnectorsService) -> Result<String, String> {
    let query = optional_text(arguments, "query", 120)?.map(|value| value.to_lowercase());
    let category = optional_text(arguments, "category", 40)?;
    let has_filter = query.is_some() || category.is_some();
    let limit = arguments
        .get("limit")
        .and_then(Value::as_u64)
        .map(|limit| limit.clamp(1, 100) as usize)
        .unwrap_or(if has_filter { 30 } else { 100 });
    let snapshot = service.snapshot_with_catalog_refresh();
    let mut matched: Vec<&crate::connectors::AppView> = snapshot
        .apps
        .iter()
        .filter(|app| has_filter || app.featured)
        .filter(|app| {
            category
                .as_deref()
                .is_none_or(|category| app.category.eq_ignore_ascii_case(category))
        })
        .filter(|app| {
            query.as_deref().is_none_or(|query| {
                app.id.to_lowercase().contains(query)
                    || app.name.to_lowercase().contains(query)
                    || app.description.to_lowercase().contains(query)
                    || app.category.eq_ignore_ascii_case(query)
                    || app.category_label.to_lowercase().contains(query)
                    || app.composio_slug.to_lowercase().contains(query)
            })
        })
        .collect();
    let total_matched = matched.len();
    let truncated = total_matched > limit;
    matched.truncate(limit);
    let apps: Vec<Value> = matched
        .into_iter()
        .map(|app| {
            json!({
                "id": app.id,
                "name": app.name,
                "category": app.category,
                "featured": app.featured,
                "backend": app.effective_backend.map(|backend| backend.id()),
                "preference": app.preference.id(),
                "connected": app.connected,
                "status": app.status_label(),
                "direct_supported": app.direct_supported,
                "direct_ready": app.direct_ready,
                "fallback": app.fallback,
                "account": app.composio_account,
                "account_id": app.composio_account_id,
                "accounts": app.composio_accounts,
            })
        })
        .collect();
    Ok(encode(&json!({
        "apps": apps,
        "count": apps.len(),
        "total_matched": total_matched,
        "truncated": truncated,
        "catalog": {
            "remote_apps": snapshot.catalog_remote_apps,
            "fetched_at_ms": snapshot.catalog_fetched_at_ms,
            "stale": snapshot.catalog_stale,
            "error": snapshot.catalog_error,
        },
        "direct": snapshot.direct,
        "composio": {
            "key_saved": snapshot.composio_key_saved,
            "ready": snapshot.composio_ready,
            "error": snapshot.composio_error,
        },
        "user_id": snapshot.user_id,
    })))
}

fn search(arguments: &Value, service: &ConnectorsService) -> Result<String, String> {
    let query = text(arguments, "query", 500)?;
    let app = optional_text(arguments, "app", 80)?;
    let limit = arguments
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(8)
        .clamp(1, 20) as usize;
    let result = service.search_actions(&query, app.as_deref(), limit)?;
    Ok(encode(
        &serde_json::to_value(result).map_err(|error| error.to_string())?,
    ))
}

/// What one `connectors_execute` call carries. `confirm` is accepted for
/// compatibility and ignored: the user approves on the card, not the agent.
struct ExecuteInput {
    slug: String,
    arguments: Value,
    account: Option<String>,
}

fn parse_execute(arguments: &Value) -> Result<ExecuteInput, String> {
    let slug = text(arguments, "tool_slug", 120)?
        .trim()
        .to_ascii_uppercase();
    let account = optional_text(arguments, "account", 120)?;
    let arguments = match arguments.get("arguments") {
        None | Some(Value::Null) => json!({}),
        Some(value) if value.is_object() => value.clone(),
        Some(_) => return Err("arguments must be a JSON object.".into()),
    };
    Ok(ExecuteInput {
        slug,
        arguments,
        account,
    })
}

fn execute_action(input: &ExecuteInput, service: &ConnectorsService) -> Result<String, String> {
    let result = service.execute_action(&input.slug, &input.arguments, input.account.as_deref())?;
    Ok(encode(&result))
}

fn connect(arguments: &Value, service: &ConnectorsService) -> Result<String, String> {
    let app = text(arguments, "app", 80)?;
    let alias = match optional_text(arguments, "alias", 80)? {
        Some(alias) => Some(alias),
        None => optional_text(arguments, "label", 80)?,
    };
    match service.connect_with_alias(&app, alias.as_deref())? {
        ConnectOutcome::Direct { app, detail } => Ok(encode(&json!({
            "app": app,
            "backend": "direct",
            "connected": true,
            "detail": detail,
        }))),
        ConnectOutcome::OAuth {
            app,
            redirect_url,
            connected_account_id,
            ..
        } => {
            let opened = service.open_connect_url(&redirect_url);
            let mut reply = json!({
                "app": app,
                "backend": "composio",
                "alias": alias,
                "redirect_url": redirect_url,
                "connected_account_id": connected_account_id,
                "browser_opened": opened.is_ok(),
                "note": "Complete the sign-in in the browser, then call connectors_test or connectors_list to confirm the connection. With multiple accounts, select one by label or id in connectors_execute.",
            });
            if let Err(error) = opened {
                reply["open_error"] = json!(error);
                reply["note"] = json!(
                    "Open redirect_url in the browser, complete the sign-in, then call connectors_test."
                );
            }
            Ok(encode(&reply))
        }
    }
}

fn test(arguments: &Value, service: &ConnectorsService) -> Result<String, String> {
    if let Some(app) = optional_text(arguments, "app", 80)? {
        let detail = service.test(&app)?;
        return Ok(encode(&json!({"app": app, "ok": true, "detail": detail})));
    }
    let direct = service.direct_status();
    let composio = match service.composio_test() {
        Ok(detail) => json!({"ok": true, "detail": detail}),
        Err(error) => json!({"ok": false, "error": error}),
    };
    let cloudflare = if direct.cloudflare_ready {
        match service.cloudflare_test() {
            Ok(detail) => json!({"ok": true, "detail": detail}),
            Err(error) => json!({"ok": false, "error": error}),
        }
    } else {
        json!({"ok": false, "error": direct.cloudflare_hint})
    };
    Ok(encode(&json!({
        "ok": composio["ok"] == true || direct.github_ready || direct.google_ready || direct.cloudflare_ready,
        "composio": composio,
        "direct": direct,
        "cloudflare": cloudflare,
    })))
}

fn set_backend(arguments: &Value, service: &ConnectorsService) -> Result<String, String> {
    let app = text(arguments, "app", 80)?;
    let backend = text(arguments, "backend", 20)?;
    let preference = BackendPreference::from_id(&backend)
        .ok_or_else(|| "backend must be auto, direct or composio.".to_owned())?;
    service.set_preference(&app, preference)?;
    Ok(encode(&json!({
        "app": app,
        "preference": preference.id(),
        "detail": "Backend preference saved. Call connectors_list to see the effective backend and status.",
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connectors::direct::DetectInput;
    use crate::connectors::http::{HttpResponse, MockTransport};
    use crate::connectors::types::COMPOSIO_API_KEY_ENTRY;
    use crate::vault::{KeyMode, VaultService};
    use std::collections::HashMap;
    use std::sync::Arc;

    fn make_service(
        dir: &std::path::Path,
        replies: Vec<Result<HttpResponse, String>>,
        env: HashMap<String, String>,
    ) -> Arc<ConnectorsService> {
        let vault = Arc::new(VaultService::start(dir.join("vault")).unwrap());
        vault
            .initialize(KeyMode::Passphrase, Some("fixture-passphrase"))
            .unwrap();
        let transport = Arc::new(MockTransport::new(replies));
        Arc::new(
            ConnectorsService::start_with(
                dir.join("connectors"),
                transport,
                Some(vault),
                DetectInput {
                    env,
                    home: dir.to_path_buf(),
                    gh_bin: None,
                    uvx_bin: None,
                    gcloud_bin: None,
                },
                Some("https://backend.composio.dev/api/v3.1".into()),
            )
            .unwrap(),
        )
    }

    fn ok(body: Value) -> Result<HttpResponse, String> {
        Ok(HttpResponse {
            status: 200,
            body: body.to_string(),
            headers: Vec::new(),
        })
    }

    #[test]
    fn list_search_connect_and_execute_flow() {
        let dir = tempfile::tempdir().unwrap();
        let mut env = HashMap::new();
        env.insert("GITHUB_TOKEN".into(), "ghp_secret_fixture".into());
        let service = make_service(
            dir.path(),
            vec![
                // list snapshot: remote catalog refresh, then connected accounts
                ok(json!({
                    "items": [{
                        "slug": "twilio",
                        "name": "Twilio",
                        "meta": {
                            "description": "Send SMS messages",
                            "categories": [{"id": "phone-&-sms"}]
                        }
                    }],
                    "next_cursor": null
                })),
                ok(json!({"items": [
                    {"id": "ca_slack", "toolkit": {"slug": "slack"}, "status": "ACTIVE", "alias": "team"},
                    {"id": "ca_slack_work", "toolkit": {"slug": "slack"}, "status": "ACTIVE", "alias": "Trabajo"}
                ]})),
                // search tools
                ok(
                    json!({"items": [{"slug": "SLACK_POST_MESSAGE", "name": "Post message", "toolkit": {"slug": "slack"}, "description": "Send a message", "input_parameters": {"required": ["channel"], "properties": {"channel": {"type": "string"}}}}]}),
                ),
                // connect session + link
                ok(json!({"session_id": "trs_1"})),
                ok(
                    json!({"redirect_url": "https://connect.composio.dev/link/ln_1", "connected_account_id": "ca_new"}),
                ),
                // execute: accounts lookup + execute
                ok(
                    json!({"items": [{"id": "ca_slack", "toolkit": {"slug": "slack"}, "status": "ACTIVE", "alias": "team"}]}),
                ),
                ok(json!({"successful": true, "data": {"ts": "1.2"}, "error": null})),
            ],
            env,
        );
        service.save_composio_key("comp-key-fixture").unwrap();

        let listed = execute("connectors_list", &json!({}), &service).unwrap();
        assert!(listed.contains("\"id\":\"github\""));
        assert!(listed.contains("\"id\":\"slack\""));
        assert!(listed.contains("direct"));
        assert!(listed.contains("\"remote_apps\":1"));
        assert!(listed.contains("\"accounts\":[{"));
        assert!(listed.contains("\"alias\":\"Trabajo\""));
        assert!(!listed.contains("ghp_secret_fixture"));

        let search = execute(
            "connectors_search",
            &json!({"query": "post message", "app": "slack"}),
            &service,
        )
        .unwrap();
        assert!(search.contains("SLACK_POST_MESSAGE"));

        let connect = execute(
            "connectors_connect",
            &json!({"app": "slack", "alias": "Personal"}),
            &service,
        )
        .unwrap();
        assert!(connect.contains("https://connect.composio.dev/link/ln_1"));
        assert!(connect.contains("\"browser_opened\":true"));
        assert!(connect.contains("\"alias\":\"Personal\""));

        // A write is refused without a session turn, whatever `confirm` says.
        let refused = execute(
            "connectors_execute",
            &json!({
                "tool_slug": "SLACK_POST_MESSAGE",
                "arguments": {"channel": "C1"},
                "confirm": true
            }),
            &service,
        )
        .unwrap_err();
        assert!(
            refused.starts_with("NOT EXECUTED: SLACK_POST_MESSAGE"),
            "{refused}"
        );
        // Inside a session turn it waits for the user's Allow once.
        let broker = approval::testing::private_broker();
        let worker = {
            let service = Arc::clone(&service);
            std::thread::spawn(move || {
                execute_in_turn(
                    "connectors_execute",
                    &json!({
                        "tool_slug": "SLACK_POST_MESSAGE",
                        "arguments": {"channel": "C1"},
                        "account": "team"
                    }),
                    &service,
                    51,
                    broker,
                )
            })
        };
        let card = approval::testing::pending_approval(broker, 51).expect("no approval card");
        assert_eq!(card.title, "Allow Slack: post message?");
        broker
            .resolve_request(
                &card.id,
                crate::interact::AskDecision::Answer {
                    answers: vec![vec![approval::ALLOW.to_owned()]],
                },
            )
            .unwrap();
        let executed = worker.join().unwrap().unwrap();
        assert!(executed.contains("1.2"));
        assert!(!executed.contains("comp-key-fixture"));

        let direct_hint = execute(
            "connectors_search",
            &json!({"query": "issues", "app": "github"}),
            &service,
        )
        .unwrap();
        assert!(direct_hint.contains("\"backend\":\"direct\""));
        assert!(direct_hint.contains("search_repositories"));

        let test = execute("connectors_test", &json!({}), &service).unwrap();
        assert!(test.contains("\"githubReady\":true"));

        let backend = execute(
            "connectors_set_backend",
            &json!({"app": "github", "backend": "composio"}),
            &service,
        )
        .unwrap();
        assert!(backend.contains("\"preference\":\"composio\""));
    }

    #[test]
    fn rejects_bad_arguments_and_unknown_tools() {
        let dir = tempfile::tempdir().unwrap();
        let service = make_service(dir.path(), vec![], HashMap::new());
        assert!(execute("nope", &json!({}), &service).is_err());
        assert!(execute("connectors_search", &json!({}), &service).is_err());
        assert!(execute("connectors_execute", &json!({"tool_slug": "X"}), &service).is_err());
        assert!(execute(
            "connectors_set_backend",
            &json!({"app": "github", "backend": "nope"}),
            &service
        )
        .is_err());
        let docs = execute("connectors_docs", &json!({}), &service).unwrap();
        assert!(docs.contains("connectors_docs"));
        // Vault entry name is exported for callers that need it.
        assert_eq!(COMPOSIO_API_KEY_ENTRY, "Composio API key");
    }
}
