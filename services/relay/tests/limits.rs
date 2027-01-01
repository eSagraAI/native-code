mod common;

use common::*;
use nativecode_relay::store::Store;
use nativecode_relay::Limits;
use std::time::Duration;

const ALICE: &str = "alice-access-token";
const BOB: &str = "bob-access-token";

fn base_limits() -> Limits {
    Limits {
        http_per_ip: 1000,
        machine_mutations_per_account: 1000,
        machine_token_connects: 1000,
        ..Limits::default()
    }
}

fn app_with(limits: Limits) -> (axum::Router, std::sync::Arc<nativecode_relay::MemoryStore>) {
    test_app_with_limits(&[(ALICE, "alice"), (BOB, "bob")], limits)
}

fn retry_after(reply: &Reply) -> u64 {
    reply
        .headers
        .get("retry-after")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse().ok())
        .expect("Retry-After header in whole seconds")
}

fn health_from(ip: &str) -> axum::http::Request<axum::body::Body> {
    with_header(get("/v1/health"), "x-forwarded-for", ip)
}

fn me_with(ip: &str, token: &str) -> axum::http::Request<axum::body::Body> {
    with_header(with_bearer(get("/v1/me"), token), "x-forwarded-for", ip)
}

#[tokio::test]
async fn http_burst_returns_429_with_retry_after_and_recovers() {
    let limits = Limits {
        http_per_ip: 3,
        window: Duration::from_millis(300),
        ..base_limits()
    };
    let (app, _) = app_with(limits);
    let ip = "203.0.113.10";
    for _ in 0..3 {
        assert_eq!(send(&app, health_from(ip)).await.status, 200);
    }
    let limited = send(&app, health_from(ip)).await;
    assert_eq!(limited.status, 429);
    let body = limited.json();
    assert_eq!(body["error"], "rate_limited");
    assert!(body["message"]
        .as_str()
        .is_some_and(|message| !message.is_empty()));
    assert!(retry_after(&limited) >= 1);

    // Still limited while the block is active; another IP is unaffected.
    assert_eq!(send(&app, health_from(ip)).await.status, 429);
    assert_eq!(send(&app, health_from("203.0.113.11")).await.status, 200);

    // The temporary block expires: there is no permanent ban.
    tokio::time::sleep(Duration::from_millis(450)).await;
    assert_eq!(send(&app, health_from(ip)).await.status, 200);
}

#[tokio::test]
async fn noisy_ip_does_not_block_other_ips_or_accounts() {
    let limits = Limits {
        http_per_ip: 2,
        ..base_limits()
    };
    let (app, _) = app_with(limits);
    let noisy = "198.51.100.30";
    assert_eq!(send(&app, health_from(noisy)).await.status, 200);
    assert_eq!(send(&app, health_from(noisy)).await.status, 200);
    assert_eq!(send(&app, health_from(noisy)).await.status, 429);

    // Bob from another IP can still use the API normally.
    assert_eq!(send(&app, me_with("198.51.100.31", BOB)).await.status, 200);
    let created = send(
        &app,
        with_header(
            with_bearer(post_json("/v1/machines", &machine_body("Bob Mac")), BOB),
            "x-forwarded-for",
            "198.51.100.31",
        ),
    )
    .await;
    assert_eq!(created.status, 201);
}

#[tokio::test]
async fn machine_mutation_limit_is_per_account_and_temporary() {
    let limits = Limits {
        machine_mutations_per_account: 2,
        window: Duration::from_millis(300),
        ..base_limits()
    };
    let (app, _) = app_with(limits);
    let ip = "203.0.113.40";
    for name in ["One", "Two"] {
        let reply = send(
            &app,
            with_header(
                with_bearer(post_json("/v1/machines", &machine_body(name)), ALICE),
                "x-forwarded-for",
                ip,
            ),
        )
        .await;
        assert_eq!(reply.status, 201, "machine {name}");
    }
    let limited = send(
        &app,
        with_header(
            with_bearer(post_json("/v1/machines", &machine_body("Three")), ALICE),
            "x-forwarded-for",
            ip,
        ),
    )
    .await;
    assert_eq!(limited.status, 429);
    assert_eq!(limited.json()["error"], "rate_limited");
    assert!(retry_after(&limited) >= 1);

    // Deletes share the mutation bucket for that account.
    let created = send(
        &app,
        with_header(
            with_bearer(post_json("/v1/machines", &machine_body("Bob Mac")), BOB),
            "x-forwarded-for",
            ip,
        ),
    )
    .await;
    assert_eq!(created.status, 201);
    let id = created.json()["id"].as_str().unwrap().to_string();
    let bob_list = send(
        &app,
        with_header(with_bearer(get("/v1/machines"), BOB), "x-forwarded-for", ip),
    )
    .await;
    assert_eq!(bob_list.status, 200);

    // Alice stays limited until the window/backoff passes, then recovers.
    let alice_delete = send(
        &app,
        with_header(
            with_bearer(delete(&format!("/v1/machines/{id}")), ALICE),
            "x-forwarded-for",
            ip,
        ),
    )
    .await;
    assert_eq!(alice_delete.status, 429);
    tokio::time::sleep(Duration::from_millis(450)).await;
    let recovered = send(
        &app,
        with_header(
            with_bearer(post_json("/v1/machines", &machine_body("Four")), ALICE),
            "x-forwarded-for",
            ip,
        ),
    )
    .await;
    assert_eq!(recovered.status, 201);
}

#[tokio::test]
async fn auth_failures_only_block_the_offending_ip() {
    let limits = Limits {
        auth_failure_threshold: 2,
        auth_backoff_base: Duration::from_secs(1),
        max_backoff: Duration::from_secs(4),
        ..base_limits()
    };
    let (app, _) = app_with(limits);
    let noisy = "198.51.100.44";
    assert_eq!(send(&app, me_with(noisy, "bad-token")).await.status, 401);
    let second = send(&app, me_with(noisy, "bad-token")).await;
    assert_eq!(second.status, 429);
    assert_eq!(second.json()["error"], "rate_limited");
    assert!(retry_after(&second) >= 1);

    // Even a valid session is temporarily refused from the noisy IP...
    assert_eq!(send(&app, me_with(noisy, ALICE)).await.status, 429);
    // ...but the same accounts work from another IP.
    assert_eq!(
        send(&app, me_with("198.51.100.45", ALICE)).await.status,
        200
    );
    assert_eq!(send(&app, me_with("198.51.100.45", BOB)).await.status, 200);
}

#[tokio::test]
async fn auth_failure_backoff_escalates_and_resets_on_success() {
    let limits = Limits {
        auth_failure_threshold: 2,
        auth_backoff_base: Duration::from_secs(1),
        max_backoff: Duration::from_secs(4),
        window: Duration::from_secs(2),
        ..base_limits()
    };
    let (app, _) = app_with(limits);
    let ip = "198.51.100.50";

    // First failure is a plain 401; the threshold-crossing failure starts the
    // first temporary block (1 s).
    assert_eq!(send(&app, me_with(ip, "bad-token")).await.status, 401);
    let first_block = send(&app, me_with(ip, "bad-token")).await;
    assert_eq!(first_block.status, 429);
    assert_eq!(retry_after(&first_block), 1);
    assert_eq!(send(&app, me_with(ip, ALICE)).await.status, 429);

    // After the block expires, another threshold cycle doubles the backoff.
    tokio::time::sleep(Duration::from_millis(1150)).await;
    assert_eq!(send(&app, me_with(ip, "bad-token")).await.status, 401);
    let second_block = send(&app, me_with(ip, "bad-token")).await;
    assert_eq!(second_block.status, 429);
    let second_retry = retry_after(&second_block);
    assert_eq!(second_retry, 2, "backoff should double on repeat");
    assert!(second_retry > retry_after(&first_block));

    // A successful authentication after the block resets the escalation.
    tokio::time::sleep(Duration::from_millis(2150)).await;
    assert_eq!(send(&app, me_with(ip, ALICE)).await.status, 200);
    assert_eq!(send(&app, me_with(ip, "bad-token")).await.status, 401);
    let reset_block = send(&app, me_with(ip, "bad-token")).await;
    assert_eq!(reset_block.status, 429);
    assert_eq!(retry_after(&reset_block), 1);
}

#[tokio::test]
async fn relay_machine_token_limit_is_per_token_hash() {
    let limits = Limits {
        machine_token_connects: 2,
        ..base_limits()
    };
    let (app, _) = app_with(limits);
    let first = send(
        &app,
        with_bearer(post_json("/v1/machines", &machine_body("One")), ALICE),
    )
    .await
    .json();
    let second = send(
        &app,
        with_bearer(post_json("/v1/machines", &machine_body("Two")), ALICE),
    )
    .await
    .json();
    let token_one = first["machine_token"].as_str().unwrap().to_string();
    let token_two = second["machine_token"].as_str().unwrap().to_string();

    for _ in 0..2 {
        let reply = send(&app, with_bearer(get("/v1/relay/machine"), &token_one)).await;
        assert_eq!(reply.status, 426);
    }
    let limited = send(&app, with_bearer(get("/v1/relay/machine"), &token_one)).await;
    assert_eq!(limited.status, 429);
    assert_eq!(limited.json()["error"], "rate_limited");
    assert!(retry_after(&limited) >= 1);

    // Another machine token is a different bucket and still authenticates.
    let other = send(&app, with_bearer(get("/v1/relay/machine"), &token_two)).await;
    assert_eq!(other.status, 426);
}

#[tokio::test]
async fn max_machines_limit_returns_403_machine_limit_and_delete_frees_a_slot() {
    let limits = Limits {
        max_machines_per_account: 2,
        ..base_limits()
    };
    let (app, store) = app_with(limits);
    let first = send(
        &app,
        with_bearer(post_json("/v1/machines", &machine_body("One")), ALICE),
    )
    .await;
    assert_eq!(first.status, 201);
    let second = send(
        &app,
        with_bearer(post_json("/v1/machines", &machine_body("Two")), ALICE),
    )
    .await;
    assert_eq!(second.status, 201);

    let blocked = send(
        &app,
        with_bearer(post_json("/v1/machines", &machine_body("Three")), ALICE),
    )
    .await;
    assert_eq!(blocked.status, 403);
    let body = blocked.json();
    assert_eq!(body["error"], "machine_limit");
    assert!(body["message"].as_str().is_some_and(|m| !m.is_empty()));
    assert!(body.get("machine_token").is_none());
    assert_eq!(store.count_machines("alice").await.unwrap(), 2);

    // The limit is per account: Bob can still register.
    let bob = send(
        &app,
        with_bearer(post_json("/v1/machines", &machine_body("Bob Mac")), BOB),
    )
    .await;
    assert_eq!(bob.status, 201);

    // Deleting one of Alice's machines frees a slot.
    let id = first.json()["id"].as_str().unwrap().to_string();
    let deleted = send(
        &app,
        with_bearer(delete(&format!("/v1/machines/{id}")), ALICE),
    )
    .await;
    assert_eq!(deleted.status, 204);
    assert_eq!(store.count_machines("alice").await.unwrap(), 1);
    let again = send(
        &app,
        with_bearer(post_json("/v1/machines", &machine_body("Again")), ALICE),
    )
    .await;
    assert_eq!(again.status, 201);
    assert_eq!(store.count_machines("alice").await.unwrap(), 2);
}
