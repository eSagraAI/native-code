mod common;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use common::*;
use nativecode_relay::store::hash_machine_token;
use serde_json::{json, Value};
use std::time::Duration;
use uuid::Uuid;

const ALICE: &str = "alice-access-token";
const BOB: &str = "bob-access-token";

fn app() -> (axum::Router, std::sync::Arc<nativecode_relay::MemoryStore>) {
    test_app(&[(ALICE, "alice"), (BOB, "bob")])
}

#[tokio::test]
async fn health_is_public() {
    let (app, _) = app();
    let reply = send(&app, get("/v1/health")).await;
    assert_eq!(reply.status, 200);
    let body = reply.json();
    assert_eq!(body["ok"], true);
    assert_eq!(body["service"], "nativecode-relay");
    assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
}

#[tokio::test]
async fn me_requires_a_strict_bearer_token() {
    let (app, _) = app();
    let missing = send(&app, get("/v1/me")).await;
    assert_eq!(missing.status, 401);
    assert_eq!(missing.headers.get("www-authenticate").unwrap(), "Bearer");
    assert_eq!(missing.json()["error"], "unauthorized");

    for value in [
        "Bearer ",
        "Bearer",
        "Basic YWxpY2UtYWNjZXNzLXRva2Vu",
        "bearer alice-access-token",
        "Bearer  alice-access-token",
        "Bearer alice-access-token extra",
    ] {
        let reply = send(&app, with_raw_authorization(get("/v1/me"), value)).await;
        assert_eq!(reply.status, 401, "authorization: {value:?}");
        assert_eq!(reply.json()["error"], "unauthorized");
    }

    // Two Authorization headers are rejected.
    let mut two = with_raw_authorization(get("/v1/me"), "Bearer alice-access-token");
    two.headers_mut()
        .append("authorization", "Bearer bob-access-token".parse().unwrap());
    assert_eq!(send(&app, two).await.status, 401);

    // Unknown token (the verifier rejects it).
    assert_eq!(
        send(&app, with_bearer(get("/v1/me"), "not-a-known-token"))
            .await
            .status,
        401
    );

    let ok = send(&app, with_bearer(get("/v1/me"), ALICE)).await;
    assert_eq!(ok.status, 200);
    let body = ok.json();
    assert_eq!(body["sub"], "alice");
    assert_eq!(body["email"], "alice@example.test");
    assert_eq!(body["name"], "User alice");
    assert_eq!(body["picture"], Value::Null);
    assert_eq!(
        body.as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<Vec<_>>()
            .len(),
        4
    );
}

#[tokio::test]
async fn create_machine_returns_the_token_once_and_stores_only_its_hash() {
    let (app, store) = app();
    let reply = send(
        &app,
        with_bearer(post_json("/v1/machines", &machine_body("MacBook")), ALICE),
    )
    .await;
    assert_eq!(reply.status, 201);
    let created = reply.json();
    let id = Uuid::parse_str(created["id"].as_str().unwrap()).unwrap();
    assert_eq!(created["name"], "MacBook");
    assert_eq!(created["public_key"], PUBLIC_KEY);
    assert!(created["created_at"].is_string());

    let token = created["machine_token"].as_str().unwrap();
    assert_eq!(token.len(), 43);
    assert_eq!(URL_SAFE_NO_PAD.decode(token.as_bytes()).unwrap().len(), 32);

    let rows = store.snapshot();
    assert_eq!(rows.len(), 1);
    let stored = &rows[0];
    assert_eq!(stored.id, id);
    assert_eq!(stored.owner_sub, "alice");
    assert_eq!(stored.name, "MacBook");
    assert_eq!(stored.token_hash, hash_machine_token(token));
    assert_ne!(stored.token_hash, token);
    assert_eq!(stored.token_hash.len(), 64);
    assert!(stored
        .token_hash
        .bytes()
        .all(|byte| byte.is_ascii_hexdigit()));
    assert!(stored.last_seen_at.is_none());
    // The raw token appears nowhere in the stored row.
    assert!(!format!("{stored:?}").contains(token));

    // The list never exposes the token or its hash.
    let listed = send(&app, with_bearer(get("/v1/machines"), ALICE)).await;
    assert_eq!(listed.status, 200);
    let body = listed.json();
    let machines = body["machines"].as_array().unwrap();
    assert_eq!(machines.len(), 1);
    let machine = machines[0].as_object().unwrap();
    let mut keys: Vec<&str> = machine.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "arch",
            "created_at",
            "host_version",
            "id",
            "last_seen_at",
            "name",
            "online",
            "platform",
            "public_key"
        ]
    );
    assert_eq!(machine["id"], id.to_string());
    assert_eq!(machine["name"], "MacBook");
    assert_eq!(machine["platform"], "macos");
    assert_eq!(machine["arch"], "arm64");
    assert_eq!(machine["host_version"], "0.9.5");
    assert_eq!(machine["public_key"], PUBLIC_KEY);
    assert_eq!(machine["online"], false);
    assert_eq!(machine["last_seen_at"], Value::Null);
    assert!(!listed.text().contains(token));
    assert!(!listed.text().contains(&stored.token_hash));

    // Tokens are unique per machine.
    let second = send(
        &app,
        with_bearer(post_json("/v1/machines", &machine_body("Linux")), ALICE),
    )
    .await;
    assert_eq!(second.status, 201);
    assert_ne!(second.json()["machine_token"], created["machine_token"]);
}

#[tokio::test]
async fn create_machine_validates_inputs() {
    let (app, store) = app();

    // Authentication comes before validation.
    let unauthenticated = send(&app, post_json("/v1/machines", &json!({}))).await;
    assert_eq!(unauthenticated.status, 401);
    assert_eq!(store.snapshot().len(), 0);

    let mut missing = machine_body("Box");
    missing.as_object_mut().unwrap().remove("arch");
    let too_long_name = machine_body(&"n".repeat(121));
    let mut too_long_platform = machine_body("Box");
    too_long_platform["platform"] = json!("p".repeat(41));
    let mut too_long_arch = machine_body("Box");
    too_long_arch["arch"] = json!("a".repeat(41));
    let mut too_long_version = machine_body("Box");
    too_long_version["host_version"] = json!("v".repeat(41));
    let cases = [
        (json!({}), "missing fields"),
        (missing, "missing arch"),
        (machine_body(""), "empty name"),
        (machine_body("   "), "blank name"),
        (too_long_name, "name too long"),
        (too_long_platform, "platform too long"),
        (too_long_arch, "arch too long"),
        (too_long_version, "host_version too long"),
        (
            {
                let mut body = machine_body("Box");
                body["public_key"] = json!("not base64!!");
                body
            },
            "bad public key",
        ),
        (
            {
                let mut body = machine_body("Box");
                body["public_key"] = json!(URL_SAFE_NO_PAD.encode([7u8; 31]));
                body
            },
            "short public key",
        ),
        (
            {
                let mut body = machine_body("Box");
                body["public_key"] = json!(format!("{PUBLIC_KEY}="));
                body
            },
            "padded public key",
        ),
        (
            {
                let mut body = machine_body("Box");
                body["name"] = json!(42);
                body
            },
            "wrong field type",
        ),
    ];
    for (body, label) in cases {
        let reply = send(&app, with_bearer(post_json("/v1/machines", &body), ALICE)).await;
        assert_eq!(reply.status, 400, "case: {label}");
        assert_eq!(reply.json()["error"], "invalid_request", "case: {label}");
    }

    // Malformed JSON and a body over the limit.
    let malformed = axum::http::Request::builder()
        .method("POST")
        .uri("/v1/machines")
        .header("authorization", format!("Bearer {ALICE}"))
        .header("content-type", "application/json")
        .body(axum::body::Body::from("{not json"))
        .unwrap();
    assert_eq!(send(&app, malformed).await.status, 400);

    let oversized = json!({
        "name": "Box",
        "platform": "macos",
        "arch": "arm64",
        "host_version": "0.9.5",
        "public_key": PUBLIC_KEY,
        "padding": "x".repeat(70 * 1024),
    });
    let reply = send(
        &app,
        with_bearer(post_json("/v1/machines", &oversized), ALICE),
    )
    .await;
    assert_eq!(reply.status, 413);
    assert_eq!(reply.json()["error"], "payload_too_large");

    assert_eq!(store.snapshot().len(), 0);

    // Boundary values are accepted and the public key is canonicalized.
    let raw_key = URL_SAFE_NO_PAD.encode([0xffu8; 32]);
    let mut boundary = machine_body(&"n".repeat(120));
    boundary["platform"] = json!("p".repeat(40));
    boundary["arch"] = json!("a".repeat(40));
    boundary["host_version"] = json!("v".repeat(40));
    boundary["public_key"] = json!(raw_key);
    let ok = send(
        &app,
        with_bearer(post_json("/v1/machines", &boundary), ALICE),
    )
    .await;
    assert_eq!(ok.status, 201);
    assert_eq!(ok.json()["public_key"], raw_key);
    assert_eq!(store.snapshot().len(), 1);
}

#[tokio::test]
async fn machines_are_isolated_by_owner() {
    let (app, store) = app();
    let created = send(
        &app,
        with_bearer(post_json("/v1/machines", &machine_body("Alice Mac")), ALICE),
    )
    .await
    .json();
    let id = created["id"].as_str().unwrap();

    // Bob sees nothing and cannot delete Alice's machine.
    let bob_list = send(&app, with_bearer(get("/v1/machines"), BOB)).await;
    assert_eq!(bob_list.status, 200);
    assert_eq!(bob_list.json()["machines"].as_array().unwrap().len(), 0);
    let bob_delete = send(
        &app,
        with_bearer(delete(&format!("/v1/machines/{id}")), BOB),
    )
    .await;
    assert_eq!(bob_delete.status, 404);
    assert_eq!(bob_delete.json()["error"], "not_found");
    assert_eq!(store.snapshot().len(), 1);

    // Alice cannot delete with a malformed id.
    let bad_id = send(&app, with_bearer(delete("/v1/machines/not-a-uuid"), ALICE)).await;
    assert_eq!(bad_id.status, 400);
    assert_eq!(bad_id.json()["error"], "invalid_request");

    // DELETE requires auth.
    assert_eq!(
        send(&app, delete(&format!("/v1/machines/{id}")))
            .await
            .status,
        401
    );
    assert_eq!(
        send(&app, with_bearer(get("/v1/machines"), "unknown-token"))
            .await
            .status,
        401
    );

    // Alice deletes her machine once; the second delete is a 404.
    let deleted = send(
        &app,
        with_bearer(delete(&format!("/v1/machines/{id}")), ALICE),
    )
    .await;
    assert_eq!(deleted.status, 204);
    assert!(deleted.body.is_empty());
    assert_eq!(store.snapshot().len(), 0);

    let again = send(
        &app,
        with_bearer(delete(&format!("/v1/machines/{id}")), ALICE),
    )
    .await;
    assert_eq!(again.status, 404);

    let list = send(&app, with_bearer(get("/v1/machines"), ALICE)).await;
    assert_eq!(list.json()["machines"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn machines_list_in_creation_order() {
    let (app, _) = app();
    for name in ["first", "second", "third"] {
        let reply = send(
            &app,
            with_bearer(post_json("/v1/machines", &machine_body(name)), ALICE),
        )
        .await;
        assert_eq!(reply.status, 201);
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    let list = send(&app, with_bearer(get("/v1/machines"), ALICE))
        .await
        .json();
    let names: Vec<&str> = list["machines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|machine| machine["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["first", "second", "third"]);
}

#[tokio::test]
async fn unknown_routes_return_json_errors() {
    let (app, _) = app();
    let reply = send(&app, get("/v1/nope")).await;
    assert_eq!(reply.status, 404);
    assert_eq!(reply.json()["error"], "not_found");
}

#[tokio::test]
async fn relay_endpoints_check_auth_and_state_before_upgrade() {
    let (app, _) = app();

    // Host socket: missing, malformed or unknown machine token is 401 even
    // for a plain GET without WebSocket headers.
    for request in [
        get("/v1/relay/machine"),
        with_bearer(get("/v1/relay/machine"), "unknown-machine-token"),
        with_raw_authorization(get("/v1/relay/machine"), "Basic dXNlcjpwYXNz"),
        with_raw_authorization(get("/v1/relay/machine"), "Bearer "),
    ] {
        let reply = send(&app, request).await;
        assert_eq!(reply.status, 401);
        assert_eq!(reply.json()["error"], "unauthorized");
    }

    // Register a machine to get a valid machine token.
    let created = send(
        &app,
        with_bearer(post_json("/v1/machines", &machine_body("Alice Mac")), ALICE),
    )
    .await
    .json();
    let id = created["id"].as_str().unwrap();
    let machine_token = created["machine_token"].as_str().unwrap();

    // Valid machine token without an upgrade: auth passed, upgrade required.
    let needs_upgrade = send(&app, with_bearer(get("/v1/relay/machine"), machine_token)).await;
    assert_eq!(needs_upgrade.status, 426);
    assert_eq!(needs_upgrade.json()["error"], "upgrade_required");

    // Desktop socket: authentication first.
    assert_eq!(
        send(&app, get(&format!("/v1/relay/client?machine={id}")))
            .await
            .status,
        401
    );
    assert_eq!(
        send(
            &app,
            with_bearer(get(&format!("/v1/relay/client?machine={id}")), "unknown"),
        )
        .await
        .status,
        401
    );

    // Query validation.
    let missing_query = send(&app, with_bearer(get("/v1/relay/client"), ALICE)).await;
    assert_eq!(missing_query.status, 400);
    assert_eq!(missing_query.json()["error"], "invalid_request");
    let bad_uuid = send(
        &app,
        with_bearer(get("/v1/relay/client?machine=not-a-uuid"), ALICE),
    )
    .await;
    assert_eq!(bad_uuid.status, 400);

    // Unknown machine -> 404; another owner's machine -> 403.
    let unknown = send(
        &app,
        with_bearer(
            get(&format!("/v1/relay/client?machine={}", Uuid::new_v4())),
            ALICE,
        ),
    )
    .await;
    assert_eq!(unknown.status, 404);
    assert_eq!(unknown.json()["error"], "not_found");
    let other_owner = send(
        &app,
        with_bearer(get(&format!("/v1/relay/client?machine={id}")), BOB),
    )
    .await;
    assert_eq!(other_owner.status, 403);
    assert_eq!(other_owner.json()["error"], "forbidden");

    // Owned machine, host offline -> 503 before upgrade.
    let offline = send(
        &app,
        with_bearer(get(&format!("/v1/relay/client?machine={id}")), ALICE),
    )
    .await;
    assert_eq!(offline.status, 503);
    assert_eq!(offline.json()["error"], "machine_offline");
}
