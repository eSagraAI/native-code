//! End-to-end connector tests against an isolated temporary directory, an
//! injected mock Composio transport and a passphrase Vault. No network, no real
//! credentials, no browser.
use super::direct::DetectInput;
use super::http::{HttpResponse, MockTransport};
use super::service::ConnectorsService;
use super::types::{Backend, BackendPreference, ConnectOutcome, COMPOSIO_API_KEY_ENTRY};
use crate::vault::{KeyMode, VaultService};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;

fn ok(body: Value) -> Result<HttpResponse, String> {
    Ok(HttpResponse {
        status: 200,
        body: body.to_string(),
        headers: Vec::new(),
    })
}

#[test]
fn composio_and_direct_backends_work_end_to_end_through_tools() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Arc::new(VaultService::start(dir.path().join("vault")).unwrap());
    vault
        .initialize(KeyMode::Passphrase, Some("fixture-passphrase"))
        .unwrap();
    let mut env = HashMap::new();
    env.insert("GITHUB_TOKEN".into(), "ghp_fixture_token".into());
    let transport = Arc::new(MockTransport::new(vec![
        // catalog refresh then snapshot accounts
        ok(json!({
            "items": [{
                "slug": "twilio",
                "name": "Twilio",
                "meta": {
                    "description": "Send SMS",
                    "categories": [{"id": "phone-&-sms"}]
                }
            }],
            "next_cursor": null
        })),
        ok(json!({"items": [
            {"id": "ca_slack", "toolkit": {"slug": "slack"}, "status": "ACTIVE", "alias": "team"},
            {"id": "ca_notion", "toolkit": {"slug": "notion"}, "status": "EXPIRED"}
        ]})),
        // search
        ok(
            json!({"items": [{"slug": "SLACK_SEND_MESSAGE", "name": "Send message", "toolkit": {"slug": "slack"}, "description": "Send a Slack message", "input_parameters": {"required": ["channel"], "properties": {"channel": {"type": "string"}}}}]}),
        ),
        // execute accounts + execute
        ok(
            json!({"items": [{"id": "ca_slack", "toolkit": {"slug": "slack"}, "status": "ACTIVE"}]}),
        ),
        ok(json!({"successful": true, "data": {"ok": true}, "error": null})),
        // test connection
        ok(
            json!({"items": [{"id": "ca_slack", "toolkit": {"slug": "slack"}, "status": "ACTIVE", "alias": "team"}]}),
        ),
    ]));
    let service = Arc::new(
        ConnectorsService::start_with(
            dir.path().join("connectors"),
            transport.clone(),
            Some(vault.clone()),
            DetectInput {
                env,
                home: dir.path().to_path_buf(),
                gh_bin: None,
                uvx_bin: None,
                gcloud_bin: None,
            },
            Some("https://backend.composio.dev/api/v3.1".into()),
        )
        .unwrap(),
    );
    service.save_composio_key("comp-secret-fixture").unwrap();
    // Vault metadata never includes the value.
    let views = vault.list(None, None, None).unwrap();
    let entry = views
        .iter()
        .find(|entry| entry.name == COMPOSIO_API_KEY_ENTRY)
        .unwrap();
    assert!(!serde_json::to_string(entry)
        .unwrap()
        .contains("comp-secret-fixture"));

    // Direct detection injects GitHub without exposing the token.
    let servers = service.direct_servers();
    let encoded = serde_json::to_string(&servers).unwrap();
    assert!(encoded.contains("github"));
    assert!(!encoded.contains("ghp_fixture_token"));
    let detection = service.direct_detection();
    let env_additions = detection.environment_for(&servers);
    assert_eq!(
        env_additions
            .get(super::GITHUB_TOKEN_ENV)
            .map(String::as_str),
        Some("ghp_fixture_token")
    );

    // Tools flow.
    let listed = super::execute_tool("connectors_list", &json!({}), &service).unwrap();
    let listed: Value = serde_json::from_str(&listed).unwrap();
    let slack = listed["apps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|app| app["id"] == "slack")
        .unwrap();
    assert_eq!(slack["connected"], true);
    assert_eq!(slack["backend"], "composio");
    let github = listed["apps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|app| app["id"] == "github")
        .unwrap();
    assert_eq!(github["backend"], "direct");
    assert_eq!(github["connected"], true);
    assert!(!listed.to_string().contains("comp-secret-fixture"));
    assert!(!listed.to_string().contains("ghp_fixture_token"));

    let searched = super::execute_tool(
        "connectors_search",
        &json!({"query": "send message", "app": "slack"}),
        &service,
    )
    .unwrap();
    assert!(searched.contains("SLACK_SEND_MESSAGE"));

    // A write never runs on the agent's word: outside a session turn it is
    // refused, flag or not.
    let refused = super::execute_tool(
        "connectors_execute",
        &json!({"tool_slug": "SLACK_SEND_MESSAGE", "arguments": {"channel": "C1"}, "confirm": true}),
        &service,
    )
    .unwrap_err();
    assert!(
        refused.starts_with("NOT EXECUTED: SLACK_SEND_MESSAGE"),
        "{refused}"
    );
    // Inside a session turn it waits for the user's Allow once, then runs once.
    let broker = super::approval::testing::private_broker();
    let worker = {
        let service = Arc::clone(&service);
        std::thread::spawn(move || {
            super::tools::execute_in_turn(
                "connectors_execute",
                &json!({"tool_slug": "SLACK_SEND_MESSAGE", "arguments": {"channel": "C1"}, "confirm": true}),
                &service,
                61,
                broker,
            )
        })
    };
    let card = super::approval::testing::pending_approval(broker, 61).expect("no approval card");
    broker
        .resolve_request(
            &card.id,
            crate::interact::AskDecision::Answer {
                answers: vec![vec![super::approval::ALLOW.to_owned()]],
            },
        )
        .unwrap();
    let executed = worker.join().unwrap().unwrap();
    assert!(executed.contains("\"ok\":true"));
    assert!(!executed.contains("comp-secret-fixture"));

    let tested =
        super::execute_tool("connectors_test", &json!({"app": "slack"}), &service).unwrap();
    assert!(tested.contains("Connected via Composio"));

    // Backend preference persists across a restart of the service.
    service
        .set_preference("github", BackendPreference::Composio)
        .unwrap();
    let restarted = ConnectorsService::start_with(
        dir.path().join("connectors"),
        Arc::new(MockTransport::new(vec![])),
        Some(vault),
        DetectInput {
            env: HashMap::new(),
            home: dir.path().to_path_buf(),
            gh_bin: None,
            uvx_bin: None,
            gcloud_bin: None,
        },
        None,
    )
    .unwrap();
    assert_eq!(restarted.preference("github"), BackendPreference::Composio);
    let snapshot = restarted.snapshot();
    let github = snapshot.apps.iter().find(|app| app.id == "github").unwrap();
    assert_eq!(github.effective_backend, Some(Backend::Composio));

    // Direct connect is reported as already connected without a browser.
    let direct_service = ConnectorsService::start_with(
        dir.path().join("direct"),
        Arc::new(MockTransport::new(vec![])),
        None,
        DetectInput {
            env: [("GITHUB_TOKEN".to_owned(), "ghp_x".to_owned())]
                .into_iter()
                .collect(),
            home: dir.path().to_path_buf(),
            gh_bin: None,
            uvx_bin: None,
            gcloud_bin: None,
        },
        None,
    )
    .unwrap();
    match direct_service.connect("github").unwrap() {
        ConnectOutcome::Direct { app, .. } => assert_eq!(app, "github"),
        other => panic!("expected direct outcome, got {other:?}"),
    }
}
