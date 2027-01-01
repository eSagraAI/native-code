//! Optional Postgres integration test, gated by `DATABASE_URL`.
//!
//! Run against a disposable container, for example:
//!
//! ```text
//! docker run --rm -d --name nc-relay-pg -p 55432:5432 \
//!   -e POSTGRES_USER=relay -e POSTGRES_PASSWORD=relay -e POSTGRES_DB=relay \
//!   postgres:17-alpine
//! DATABASE_URL=postgres://relay:relay@127.0.0.1:55432/relay \
//!   cargo test --test postgres -- --nocapture
//! docker stop nc-relay-pg
//! ```
//!
//! Without `DATABASE_URL` the test prints a skip note and passes, so the default
//! offline suite does not need Docker.
mod common;

use chrono::Utc;
use common::PUBLIC_KEY;
use nativecode_relay::postgres::{self, PostgresStore};
use nativecode_relay::store::{hash_machine_token, NewMachine, Store, StoreError};
use uuid::Uuid;

#[tokio::test]
async fn postgres_migration_and_crud() {
    let Ok(database_url) = std::env::var("DATABASE_URL") else {
        eprintln!("skipping Postgres integration test: DATABASE_URL is not set");
        return;
    };
    let pool = postgres::connect(&database_url)
        .await
        .expect("connect to Postgres");
    // Migrations are idempotent and safe to apply twice.
    postgres::migrate(&pool).await.expect("first migration");
    postgres::migrate(&pool).await.expect("second migration");
    let store = PostgresStore::new(pool.clone());

    let owner = format!("pg-test-{}", Uuid::new_v4());
    let other_owner = format!("pg-test-other-{}", Uuid::new_v4());
    let token_a = format!("token-a-{}", Uuid::new_v4());
    let token_b = format!("token-b-{}", Uuid::new_v4());

    let machine_a = store
        .create_machine(NewMachine {
            owner_sub: owner.clone(),
            name: "First".into(),
            platform: "linux".into(),
            arch: "x64".into(),
            host_version: "0.9.5".into(),
            public_key: PUBLIC_KEY.into(),
            token_hash: hash_machine_token(&token_a),
            created_at: Utc::now(),
        })
        .await
        .expect("create first machine");
    assert_eq!(machine_a.owner_sub, owner);
    assert!(machine_a.last_seen_at.is_none());
    assert_ne!(machine_a.token_hash, token_a);

    // Token hashes are unique.
    let duplicate = store
        .create_machine(NewMachine {
            owner_sub: other_owner.clone(),
            name: "Duplicate".into(),
            platform: "linux".into(),
            arch: "x64".into(),
            host_version: "0.9.5".into(),
            public_key: PUBLIC_KEY.into(),
            token_hash: hash_machine_token(&token_a),
            created_at: Utc::now(),
        })
        .await
        .unwrap_err();
    assert_eq!(duplicate, StoreError::DuplicateToken);

    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let machine_b = store
        .create_machine(NewMachine {
            owner_sub: owner.clone(),
            name: "Second".into(),
            platform: "macos".into(),
            arch: "arm64".into(),
            host_version: "0.9.5".into(),
            public_key: PUBLIC_KEY.into(),
            token_hash: hash_machine_token(&token_b),
            created_at: Utc::now(),
        })
        .await
        .expect("create second machine");

    let owned = store.list_machines(&owner).await.expect("list");
    let owned_ids: Vec<Uuid> = owned.iter().map(|machine| machine.id).collect();
    assert_eq!(owned_ids, vec![machine_a.id, machine_b.id]);
    assert_eq!(store.count_machines(&owner).await.expect("count"), 2);
    assert_eq!(
        store
            .count_machines(&other_owner)
            .await
            .expect("count other"),
        0
    );
    assert!(store
        .list_machines(&other_owner)
        .await
        .expect("list other")
        .is_empty());

    let by_id = store
        .machine(machine_a.id)
        .await
        .expect("lookup id")
        .expect("machine exists");
    assert_eq!(by_id, machine_a);

    let by_token = store
        .machine_by_token_hash(&hash_machine_token(&token_a))
        .await
        .expect("lookup token")
        .expect("machine exists");
    assert_eq!(by_token.id, machine_a.id);

    let seen_at = Utc::now();
    store
        .touch_machine(machine_a.id, seen_at)
        .await
        .expect("touch");
    let touched = store
        .machine(machine_a.id)
        .await
        .expect("lookup")
        .expect("machine exists");
    // Postgres timestamptz stores microseconds, so compare at that precision.
    assert_eq!(
        touched.last_seen_at.map(|at| at.timestamp_micros()),
        Some(seen_at.timestamp_micros())
    );

    // Another owner cannot delete; the owner can.
    assert!(!store
        .delete_machine(machine_a.id, &other_owner)
        .await
        .expect("delete other"));
    assert!(store
        .delete_machine(machine_a.id, &owner)
        .await
        .expect("delete owner"));
    assert!(store
        .machine(machine_a.id)
        .await
        .expect("lookup deleted")
        .is_none());
    assert!(!store
        .delete_machine(machine_a.id, &owner)
        .await
        .expect("delete twice"));
    // Touching a missing machine is a no-op.
    store
        .touch_machine(machine_a.id, Utc::now())
        .await
        .expect("touch missing");

    assert_eq!(store.count_machines(&owner).await.expect("count"), 1);

    // Cleanup the remaining row created by this test.
    store
        .delete_machine(machine_b.id, &owner)
        .await
        .expect("cleanup");
    assert_eq!(store.count_machines(&owner).await.expect("count"), 0);
}
