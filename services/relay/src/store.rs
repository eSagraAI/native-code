use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fmt;
use std::sync::RwLock;
use uuid::Uuid;

/// A registered host machine as stored by the relay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    pub id: Uuid,
    pub owner_sub: String,
    pub name: String,
    pub platform: String,
    pub arch: String,
    pub host_version: String,
    /// Canonical base64url X25519 host static public key (pinned by desktops).
    pub public_key: String,
    /// SHA-256 (lowercase hex) of the machine token. The raw token is never stored.
    pub token_hash: String,
    pub created_at: DateTime<Utc>,
    pub last_seen_at: Option<DateTime<Utc>>,
}

/// Input for registering a machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewMachine {
    pub owner_sub: String,
    pub name: String,
    pub platform: String,
    pub arch: String,
    pub host_version: String,
    pub public_key: String,
    pub token_hash: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    /// The token hash is already registered (practically impossible with 256-bit tokens).
    DuplicateToken,
    /// The backing database could not be reached or failed.
    Unavailable(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateToken => f.write_str("machine token hash already exists"),
            Self::Unavailable(message) => write!(f, "store unavailable: {message}"),
        }
    }
}

impl std::error::Error for StoreError {}

/// Persistence for machines. Both implementations behave the same.
#[async_trait]
pub trait Store: Send + Sync + 'static {
    /// Registers a machine with a new random UUID and returns the stored row.
    async fn create_machine(&self, machine: NewMachine) -> Result<Machine, StoreError>;

    /// Lists a user's machines sorted by `created_at`, then `id`.
    async fn list_machines(&self, owner_sub: &str) -> Result<Vec<Machine>, StoreError>;

    /// Looks a machine up by id, regardless of owner.
    async fn machine(&self, id: Uuid) -> Result<Option<Machine>, StoreError>;

    /// Looks a machine up by the SHA-256 hash of its machine token.
    async fn machine_by_token_hash(&self, token_hash: &str) -> Result<Option<Machine>, StoreError>;

    /// Counts the machines registered by `owner_sub`.
    async fn count_machines(&self, owner_sub: &str) -> Result<usize, StoreError>;

    /// Deletes a machine only when it belongs to `owner_sub`; returns whether a row was deleted.
    async fn delete_machine(&self, id: Uuid, owner_sub: &str) -> Result<bool, StoreError>;

    /// Updates `last_seen_at`; a missing machine is a no-op.
    async fn touch_machine(&self, id: Uuid, at: DateTime<Utc>) -> Result<(), StoreError>;
}

/// SHA-256 of the UTF-8 machine token as lowercase hex.
pub fn hash_machine_token(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// In-memory store used by the offline test suite; same semantics as Postgres.
#[derive(Default)]
pub struct MemoryStore {
    machines: RwLock<HashMap<Uuid, Machine>>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// A snapshot of every stored row, for tests that inspect hashes.
    pub fn snapshot(&self) -> Vec<Machine> {
        let machines = self.machines.read().unwrap_or_else(|e| e.into_inner());
        let mut rows: Vec<Machine> = machines.values().cloned().collect();
        rows.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)));
        rows
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, HashMap<Uuid, Machine>> {
        self.machines.read().unwrap_or_else(|e| e.into_inner())
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, HashMap<Uuid, Machine>> {
        self.machines.write().unwrap_or_else(|e| e.into_inner())
    }
}

#[async_trait]
impl Store for MemoryStore {
    async fn create_machine(&self, new: NewMachine) -> Result<Machine, StoreError> {
        let mut machines = self.write();
        if machines
            .values()
            .any(|machine| machine.token_hash == new.token_hash)
        {
            return Err(StoreError::DuplicateToken);
        }
        let machine = Machine {
            id: Uuid::new_v4(),
            owner_sub: new.owner_sub,
            name: new.name,
            platform: new.platform,
            arch: new.arch,
            host_version: new.host_version,
            public_key: new.public_key,
            token_hash: new.token_hash,
            created_at: new.created_at,
            last_seen_at: None,
        };
        machines.insert(machine.id, machine.clone());
        Ok(machine)
    }

    async fn list_machines(&self, owner_sub: &str) -> Result<Vec<Machine>, StoreError> {
        let machines = self.read();
        let mut rows: Vec<Machine> = machines
            .values()
            .filter(|machine| machine.owner_sub == owner_sub)
            .cloned()
            .collect();
        rows.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)));
        Ok(rows)
    }

    async fn machine(&self, id: Uuid) -> Result<Option<Machine>, StoreError> {
        Ok(self.read().get(&id).cloned())
    }

    async fn machine_by_token_hash(&self, token_hash: &str) -> Result<Option<Machine>, StoreError> {
        Ok(self
            .read()
            .values()
            .find(|machine| machine.token_hash == token_hash)
            .cloned())
    }

    async fn count_machines(&self, owner_sub: &str) -> Result<usize, StoreError> {
        Ok(self
            .read()
            .values()
            .filter(|machine| machine.owner_sub == owner_sub)
            .count())
    }

    async fn delete_machine(&self, id: Uuid, owner_sub: &str) -> Result<bool, StoreError> {
        let mut machines = self.write();
        let owned = machines
            .get(&id)
            .is_some_and(|machine| machine.owner_sub == owner_sub);
        if !owned {
            return Ok(false);
        }
        machines.remove(&id);
        Ok(true)
    }

    async fn touch_machine(&self, id: Uuid, at: DateTime<Utc>) -> Result<(), StoreError> {
        if let Some(machine) = self.write().get_mut(&id) {
            machine.last_seen_at = Some(at);
        }
        Ok(())
    }
}
