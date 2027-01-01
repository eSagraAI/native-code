//! Vault persistence for the account session.
//!
//! The only durable copy of the access/refresh tokens and the profile is the
//! Vault entry named [`VAULT_ENTRY_NAME`], encrypted by the Vault's own master
//! key (DPAPI, keyring or master passphrase). There is no plaintext session
//! file. When the Vault is locked the load/save/delete calls fail with the
//! Vault's message and the service surfaces it inline.
use super::types::CloudProfile;
use crate::vault::{EntryInput, EntryKind, EntryView, Scope, VaultService};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use zeroize::Zeroizing;

pub const VAULT_ENTRY_NAME: &str = "Native Code account";
pub const VAULT_ENTRY_TAG: &str = "native-code-account";
pub const SESSION_VERSION: u32 = 1;
/// Refresh this long before the access token expires.
pub const REFRESH_SKEW_MS: i64 = 120_000;

fn serialize_zero_string<S: Serializer>(
    value: &Zeroizing<String>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(value)
}

fn deserialize_zero_string<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Zeroizing<String>, D::Error> {
    let value = String::deserialize(deserializer)?;
    Ok(Zeroizing::new(value))
}

fn serialize_option_zero<S: Serializer>(
    value: &Option<Zeroizing<String>>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match value {
        Some(value) => serializer.serialize_some(value.as_str()),
        None => serializer.serialize_none(),
    }
}

fn deserialize_option_zero<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Zeroizing<String>>, D::Error> {
    let value = Option::<String>::deserialize(deserializer)?;
    Ok(value.map(Zeroizing::new))
}

/// What the Vault entry stores, serialized as JSON inside its encrypted value.
#[derive(Clone, Serialize, Deserialize)]
pub struct StoredSession {
    pub version: u32,
    pub issuer: String,
    pub client_id: String,
    #[serde(
        rename = "access_token",
        serialize_with = "serialize_zero_string",
        deserialize_with = "deserialize_zero_string"
    )]
    pub access: Zeroizing<String>,
    #[serde(
        default,
        serialize_with = "serialize_option_zero",
        deserialize_with = "deserialize_option_zero"
    )]
    pub refresh_token: Option<Zeroizing<String>>,
    pub expires_at_ms: i64,
    pub profile: CloudProfile,
}

impl std::fmt::Debug for StoredSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredSession")
            .field("version", &self.version)
            .field("issuer", &self.issuer)
            .field("client_id", &self.client_id)
            .field("access_token", &"••••")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "••••"),
            )
            .field("expires_at_ms", &self.expires_at_ms)
            .field("profile", &self.profile)
            .finish()
    }
}

impl StoredSession {
    /// Whether the access token is expired or close enough to refresh now.
    pub fn needs_refresh(&self, now_ms: i64) -> bool {
        self.refresh_token.is_some() && self.expires_at_ms <= now_ms.saturating_add(REFRESH_SKEW_MS)
    }

    pub fn from_tokens(
        issuer: &str,
        client_id: &str,
        access: Zeroizing<String>,
        refresh_token: Option<Zeroizing<String>>,
        expires_at_ms: i64,
        profile: CloudProfile,
    ) -> Self {
        Self {
            version: SESSION_VERSION,
            issuer: issuer.to_owned(),
            client_id: client_id.to_owned(),
            access,
            refresh_token,
            expires_at_ms,
            profile,
        }
    }
}

/// Finds the reserved account entry by tag first (survives a user rename) and
/// by name second.
pub fn find_entry(service: &VaultService) -> Result<Option<EntryView>, String> {
    let entries = service.list(None, None, None)?;
    if let Some(entry) = entries
        .iter()
        .find(|entry| entry.tags.iter().any(|tag| tag == VAULT_ENTRY_TAG))
    {
        return Ok(Some(entry.clone()));
    }
    Ok(entries
        .into_iter()
        .find(|entry| entry.name == VAULT_ENTRY_NAME))
}

/// Reads and parses the stored session. `Ok(None)` means no account is stored;
/// an unreadable entry is an error so the user knows to sign in again.
pub fn load_session(service: &VaultService) -> Result<Option<StoredSession>, String> {
    let Some(entry) = find_entry(service)? else {
        return Ok(None);
    };
    let raw = service.peek(&entry.id)?;
    if raw.trim().is_empty() {
        return Ok(None);
    }
    let session: StoredSession = serde_json::from_str(&raw)
        .map_err(|_| "The stored account session is unreadable. Sign in again.".to_string())?;
    if session.version != SESSION_VERSION {
        return Err(
            "The stored account session uses an unsupported version. Sign in again.".into(),
        );
    }
    Ok(Some(session))
}

/// Writes or replaces the reserved Vault entry. The serialized token bundle is
/// moved into the Vault input so only the encrypted payload keeps it at rest.
pub fn save_session(service: &VaultService, session: &StoredSession) -> Result<(), String> {
    let mut json = Zeroizing::new(
        serde_json::to_string(session)
            .map_err(|_| "Cannot encode the account session.".to_string())?,
    );
    let existing = find_entry(service)?;
    let input = EntryInput {
        name: VAULT_ENTRY_NAME.into(),
        kind: EntryKind::Token,
        value: Some(std::mem::take(&mut *json)),
        notes: "Native Code account session. Sign-in tokens are encrypted by the Vault.".into(),
        tags: vec![VAULT_ENTRY_TAG.into()],
        scope: Scope::Global,
    };
    match existing {
        Some(entry) => {
            service.update_entry(&entry.id, input)?;
        }
        None => {
            service.add_entry(input)?;
        }
    }
    Ok(())
}

/// Removes the stored session; returns whether an entry existed.
pub fn delete_session(service: &VaultService) -> Result<bool, String> {
    match find_entry(service)? {
        Some(entry) => {
            service.delete_entry(&entry.id)?;
            Ok(true)
        }
        None => Ok(false),
    }
}
