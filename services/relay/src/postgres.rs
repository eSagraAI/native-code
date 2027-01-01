//! Postgres-backed [`Store`] and startup migrations.
use crate::store::{Machine, NewMachine, Store, StoreError};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use deadpool_postgres::{Manager, ManagerConfig, Pool, RecyclingMethod, Runtime};
use tokio_postgres::error::SqlState;
use tokio_postgres::{NoTls, Row};
use uuid::Uuid;

const MIGRATION: &str = include_str!("../migrations/0001_init.sql");
/// Session-level advisory lock key for concurrent startup migrations.
const MIGRATION_LOCK: i64 = 0x004E_4352_454C_4159;

/// Builds a connection pool from `DATABASE_URL`.
///
/// The relay talks plain Postgres on the private network (Docker network or
/// loopback); TLS to the database is not negotiated.
pub async fn connect(database_url: &str) -> Result<Pool, String> {
    let config: tokio_postgres::Config = database_url
        .parse()
        .map_err(|error| format!("invalid DATABASE_URL: {error}"))?;
    let manager = Manager::from_config(
        config,
        NoTls,
        ManagerConfig {
            recycling_method: RecyclingMethod::Fast,
        },
    );
    Pool::builder(manager)
        .max_size(16)
        .runtime(Runtime::Tokio1)
        .build()
        .map_err(|error| format!("could not build Postgres pool: {error}"))
}

/// Applies the idempotent schema migration on startup. Safe when several relay
/// replicas start at the same time (transaction advisory lock).
pub async fn migrate(pool: &Pool) -> Result<(), String> {
    let mut client = pool
        .get()
        .await
        .map_err(|error| format!("Postgres unavailable: {error}"))?;
    let transaction = client
        .transaction()
        .await
        .map_err(|error| format!("Postgres unavailable: {error}"))?;
    transaction
        .batch_execute(&format!("SELECT pg_advisory_xact_lock({MIGRATION_LOCK})"))
        .await
        .map_err(|error| format!("could not lock migrations: {error}"))?;
    transaction
        .batch_execute(MIGRATION)
        .await
        .map_err(|error| format!("migration failed: {error}"))?;
    transaction
        .commit()
        .await
        .map_err(|error| format!("could not commit migration: {error}"))?;
    Ok(())
}

/// Postgres implementation of [`Store`].
pub struct PostgresStore {
    pool: Pool,
}

impl PostgresStore {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub fn pool(&self) -> &Pool {
        &self.pool
    }
}

fn unavailable(error: impl std::fmt::Display) -> StoreError {
    StoreError::Unavailable(error.to_string())
}

const SELECT_COLUMNS: &str = "SELECT id, owner_sub, name, platform, arch, host_version, \
     public_key, token_hash, created_at, last_seen_at FROM machines";

fn machine_from_row(row: &Row) -> Machine {
    Machine {
        id: row.get("id"),
        owner_sub: row.get("owner_sub"),
        name: row.get("name"),
        platform: row.get("platform"),
        arch: row.get("arch"),
        host_version: row.get("host_version"),
        public_key: row.get("public_key"),
        token_hash: row.get("token_hash"),
        created_at: row.get("created_at"),
        last_seen_at: row.get("last_seen_at"),
    }
}

#[async_trait]
impl Store for PostgresStore {
    async fn create_machine(&self, new: NewMachine) -> Result<Machine, StoreError> {
        let client = self.pool.get().await.map_err(unavailable)?;
        let id = Uuid::new_v4();
        let row = client
            .query_one(
                "INSERT INTO machines (id, owner_sub, name, platform, arch, host_version, \
                 public_key, token_hash, created_at, last_seen_at) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, NULL) \
                 RETURNING id, owner_sub, name, platform, arch, host_version, public_key, \
                 token_hash, created_at, last_seen_at",
                &[
                    &id,
                    &new.owner_sub,
                    &new.name,
                    &new.platform,
                    &new.arch,
                    &new.host_version,
                    &new.public_key,
                    &new.token_hash,
                    &new.created_at,
                ],
            )
            .await
            .map_err(|error| {
                if error.code() == Some(&SqlState::UNIQUE_VIOLATION) {
                    StoreError::DuplicateToken
                } else {
                    unavailable(error)
                }
            })?;
        Ok(machine_from_row(&row))
    }

    async fn list_machines(&self, owner_sub: &str) -> Result<Vec<Machine>, StoreError> {
        let client = self.pool.get().await.map_err(unavailable)?;
        let rows = client
            .query(
                &format!("{SELECT_COLUMNS} WHERE owner_sub = $1 ORDER BY created_at ASC, id ASC"),
                &[&owner_sub],
            )
            .await
            .map_err(unavailable)?;
        Ok(rows.iter().map(machine_from_row).collect())
    }

    async fn machine(&self, id: Uuid) -> Result<Option<Machine>, StoreError> {
        let client = self.pool.get().await.map_err(unavailable)?;
        let rows = client
            .query(&format!("{SELECT_COLUMNS} WHERE id = $1"), &[&id])
            .await
            .map_err(unavailable)?;
        Ok(rows.first().map(machine_from_row))
    }

    async fn machine_by_token_hash(&self, token_hash: &str) -> Result<Option<Machine>, StoreError> {
        let client = self.pool.get().await.map_err(unavailable)?;
        let rows = client
            .query(
                &format!("{SELECT_COLUMNS} WHERE token_hash = $1"),
                &[&token_hash],
            )
            .await
            .map_err(unavailable)?;
        Ok(rows.first().map(machine_from_row))
    }

    async fn count_machines(&self, owner_sub: &str) -> Result<usize, StoreError> {
        let client = self.pool.get().await.map_err(unavailable)?;
        let row = client
            .query_one(
                "SELECT COUNT(*) FROM machines WHERE owner_sub = $1",
                &[&owner_sub],
            )
            .await
            .map_err(unavailable)?;
        let count: i64 = row.get(0);
        Ok(count.max(0) as usize)
    }

    async fn delete_machine(&self, id: Uuid, owner_sub: &str) -> Result<bool, StoreError> {
        let client = self.pool.get().await.map_err(unavailable)?;
        let result = client
            .execute(
                "DELETE FROM machines WHERE id = $1 AND owner_sub = $2",
                &[&id, &owner_sub],
            )
            .await
            .map_err(unavailable)?;
        Ok(result > 0)
    }

    async fn touch_machine(&self, id: Uuid, at: DateTime<Utc>) -> Result<(), StoreError> {
        let client = self.pool.get().await.map_err(unavailable)?;
        client
            .execute(
                "UPDATE machines SET last_seen_at = $2 WHERE id = $1",
                &[&id, &at],
            )
            .await
            .map_err(unavailable)?;
        Ok(())
    }
}
