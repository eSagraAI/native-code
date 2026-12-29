//! The vault data model and the versioned on-disk envelope.
//!
//! The envelope is a JSON document whose header stays in the clear (format,
//! version, key mode, KDF parameters and the wrapped master key) while the
//! payload —the entries with their secret values— is AES-256-GCM ciphertext.
//! The header is bound to the ciphertext as additional authenticated data, so
//! tampering with either half fails the integrity check on open.
use crate::vault::crypto::{self, MasterKey, WrappedKey, KDF_ROUNDS, NONCE_BYTES, SALT_BYTES};
use base64::Engine;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

pub const FORMAT: &str = "native-code-vault";
pub const VERSION: u32 = 1;
pub const FILE_NAME: &str = "vault.ncv";
pub const EXPORT_FORMAT: &str = "native-code-vault-export";

/// How the master key is protected at rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KeyMode {
    /// Windows DPAPI, current-user scope. No passphrase to type.
    Dpapi,
    /// A key in the desktop's keyring: the Secret Service on Linux, the login
    /// keychain on macOS. No passphrase to type.
    Keyring,
    /// PBKDF2-HMAC-SHA256 over the user's master passphrase.
    Passphrase,
}

impl KeyMode {
    /// The mode that opens a vault with the signed-in user's own session.
    pub const SYSTEM: Self = if cfg!(windows) {
        Self::Dpapi
    } else {
        Self::Keyring
    };

    /// Whether the vault opens without typing anything.
    pub fn is_automatic(self) -> bool {
        self != Self::Passphrase
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Dpapi => "dpapi",
            Self::Keyring => "keyring",
            Self::Passphrase => "passphrase",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Dpapi => "Windows DPAPI",
            Self::Keyring => "System keyring",
            Self::Passphrase => "Master passphrase",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "dpapi" => Some(Self::Dpapi),
            "keyring" => Some(Self::Keyring),
            "passphrase" => Some(Self::Passphrase),
            _ => None,
        }
    }
}

/// The kind of secret an entry holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    ApiKey,
    Password,
    Token,
    ConnectionString,
    #[default]
    Custom,
}

impl EntryKind {
    pub const ALL: [Self; 5] = [
        Self::ApiKey,
        Self::Password,
        Self::Token,
        Self::ConnectionString,
        Self::Custom,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::ApiKey => "api_key",
            Self::Password => "password",
            Self::Token => "token",
            Self::ConnectionString => "connection_string",
            Self::Custom => "custom",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ApiKey => "API key",
            Self::Password => "Password",
            Self::Token => "Token",
            Self::ConnectionString => "Connection string",
            Self::Custom => "Custom",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.id() == id)
    }
}

/// Where an entry applies.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    #[default]
    Global,
    Project(String),
}

impl Scope {
    pub fn id(&self) -> &str {
        match self {
            Self::Global => "global",
            Self::Project(_) => "project",
        }
    }

    pub fn project(&self) -> Option<&str> {
        match self {
            Self::Global => None,
            Self::Project(path) => Some(path),
        }
    }
}

fn deserialize_zero_string<'de, D>(deserializer: D) -> Result<Zeroizing<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = String::deserialize(deserializer)?;
    Ok(Zeroizing::new(value))
}

fn serialize_zero_string<S>(value: &Zeroizing<String>, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    serializer.serialize_str(value)
}

/// One secret entry. `value` is zeroized when the entry is dropped and never
/// appears in [`EntryView`] or any tool reply.
#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub kind: EntryKind,
    #[serde(
        serialize_with = "serialize_zero_string",
        deserialize_with = "deserialize_zero_string"
    )]
    pub value: Zeroizing<String>,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub scope: Scope,
    pub created_ms: i64,
    pub updated_ms: i64,
    #[serde(default)]
    pub last_used_ms: Option<i64>,
}

impl std::fmt::Debug for Entry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never format the secret value, not even through Debug.
        f.debug_struct("Entry")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("value", &"••••")
            .field("notes", &self.notes)
            .field("tags", &self.tags)
            .field("scope", &self.scope)
            .field("created_ms", &self.created_ms)
            .field("updated_ms", &self.updated_ms)
            .field("last_used_ms", &self.last_used_ms)
            .finish()
    }
}

impl Entry {
    /// The metadata the UI and the agents may see; never the value.
    pub fn view(&self) -> EntryView {
        EntryView {
            id: self.id.clone(),
            name: self.name.clone(),
            kind: self.kind,
            notes: self.notes.clone(),
            tags: self.tags.clone(),
            scope: self.scope.clone(),
            created_ms: self.created_ms,
            updated_ms: self.updated_ms,
            last_used_ms: self.last_used_ms,
            length: self.value.len(),
        }
    }
}

/// An entry without its secret value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EntryView {
    pub id: String,
    pub name: String,
    pub kind: EntryKind,
    pub notes: String,
    pub tags: Vec<String>,
    pub scope: Scope,
    pub created_ms: i64,
    pub updated_ms: i64,
    pub last_used_ms: Option<i64>,
    /// Value length in bytes; helps the user recognize an entry without
    /// revealing it.
    pub length: usize,
}

/// The decrypted payload: the whole entry set.
#[derive(Clone, Serialize, Deserialize)]
pub struct Payload {
    pub version: u32,
    pub entries: Vec<Entry>,
    pub created_ms: i64,
    pub updated_ms: i64,
}

impl std::fmt::Debug for Payload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Payload")
            .field("version", &self.version)
            .field("entries", &self.entries.len())
            .field("created_ms", &self.created_ms)
            .field("updated_ms", &self.updated_ms)
            .finish()
    }
}

impl Payload {
    pub fn new(now_ms: i64) -> Self {
        Self {
            version: VERSION,
            entries: Vec::new(),
            created_ms: now_ms,
            updated_ms: now_ms,
        }
    }
}

/// KDF parameters for passphrase mode.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KdfParams {
    pub salt: String,
    pub iterations: u32,
}

/// The clear-text header of the envelope. Serialized canonically to build the
/// AAD that binds the header to the ciphertext.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Header {
    pub format: String,
    pub version: u32,
    pub key_mode: KeyMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kdf: Option<KdfParams>,
    pub wrapped_key: WrappedKeySerde,
}

/// Serde shape of [`crypto::WrappedKey`] (base64 fields).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WrappedKeySerde {
    #[serde(default)]
    pub nonce: String,
    pub data: String,
}

impl WrappedKeySerde {
    pub fn from_wrapped(wrapped: &WrappedKey) -> Self {
        Self {
            nonce: base64::engine::general_purpose::STANDARD.encode(&wrapped.nonce),
            data: base64::engine::general_purpose::STANDARD.encode(&wrapped.data),
        }
    }

    pub fn to_wrapped(&self) -> Result<WrappedKey, String> {
        let nonce = base64::engine::general_purpose::STANDARD
            .decode(&self.nonce)
            .map_err(|_| "Integrity check failed: invalid key wrap encoding")?;
        let data = base64::engine::general_purpose::STANDARD
            .decode(&self.data)
            .map_err(|_| "Integrity check failed: invalid key wrap encoding")?;
        Ok(WrappedKey { nonce, data })
    }
}

/// The full on-disk envelope.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Envelope {
    #[serde(flatten)]
    pub header: Header,
    pub payload: PayloadSerde,
}

/// Serde shape of the encrypted payload.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PayloadSerde {
    pub nonce: String,
    pub data: String,
}

impl Envelope {
    /// The AAD that binds the header to the payload ciphertext.
    pub fn header_aad(header: &Header) -> Result<Vec<u8>, String> {
        serde_json::to_vec(header).map_err(|error| error.to_string())
    }

    /// Validates the format and version, returning an actionable error for
    /// files this build cannot read. Both vault files and encrypted exports
    /// share the envelope shape.
    pub fn check_supported(&self) -> Result<(), String> {
        if self.header.format != FORMAT && self.header.format != EXPORT_FORMAT {
            return Err(format!(
                "This is not a Native Code vault file (format {:?}).",
                self.header.format
            ));
        }
        if self.header.version > VERSION {
            return Err(format!(
                "This vault file is version {} but this build supports up to version {}. Update Native Code to open it.",
                self.header.version, VERSION
            ));
        }
        Ok(())
    }

    pub fn salt(&self) -> Result<[u8; SALT_BYTES], String> {
        let kdf = self
            .header
            .kdf
            .as_ref()
            .ok_or("Integrity check failed: missing KDF parameters")?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&kdf.salt)
            .map_err(|_| "Integrity check failed: invalid salt encoding")?;
        bytes
            .as_slice()
            .try_into()
            .map_err(|_| "Integrity check failed: invalid salt length".to_owned())
    }

    pub fn iterations(&self) -> u32 {
        self.header
            .kdf
            .as_ref()
            .map(|kdf| kdf.iterations)
            .unwrap_or(KDF_ROUNDS)
    }

    pub fn payload_nonce(&self) -> Result<[u8; NONCE_BYTES], String> {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&self.payload.nonce)
            .map_err(|_| "Integrity check failed: invalid nonce encoding")?;
        bytes
            .as_slice()
            .try_into()
            .map_err(|_| "Integrity check failed: invalid nonce length".to_owned())
    }

    pub fn payload_data(&self) -> Result<Vec<u8>, String> {
        base64::engine::general_purpose::STANDARD
            .decode(&self.payload.data)
            .map_err(|_| "Integrity check failed: invalid payload encoding".to_owned())
    }
}

/// Builds a fresh envelope around `payload`, wrapping a new master key with
/// the chosen mode. `header_aad` covers everything except the payload.
pub fn seal_payload(
    header: &Header,
    master: &MasterKey,
    payload: &Payload,
) -> Result<Envelope, String> {
    let aad = Envelope::header_aad(header)?;
    let plaintext = serde_json::to_vec(payload).map_err(|error| error.to_string())?;
    let mut plaintext = Zeroizing::new(plaintext);
    let nonce = crypto::random_nonce();
    let sealed = crypto::seal(master.expose(), &nonce, &plaintext, &aad)?;
    crypto::wipe(&mut plaintext);
    Ok(Envelope {
        header: header.clone(),
        payload: PayloadSerde {
            nonce: base64::engine::general_purpose::STANDARD.encode(nonce),
            data: base64::engine::general_purpose::STANDARD.encode(sealed.as_slice()),
        },
    })
}

/// Opens the payload, verifying the GCM tag over ciphertext + header AAD.
pub fn open_payload(envelope: &Envelope, master: &MasterKey) -> Result<Payload, String> {
    envelope.check_supported()?;
    let aad = Envelope::header_aad(&envelope.header)?;
    let nonce = envelope.payload_nonce()?;
    let data = envelope.payload_data()?;
    let plain = crypto::open(master.expose(), &nonce, &data, &aad).map_err(|_| {
        "The vault file failed its integrity check (AES-GCM tag mismatch). It may have been modified or corrupted; restore it from a backup or an encrypted export.".to_owned()
    })?;
    let payload: Payload = serde_json::from_slice(&plain).map_err(|_| {
        "The vault payload is not valid after decryption; the file may be corrupted. Restore it from a backup or an encrypted export.".to_owned()
    })?;
    if payload.version > VERSION {
        return Err(format!(
            "This vault payload is version {} but this build supports up to version {}. Update Native Code to open it.",
            payload.version, VERSION
        ));
    }
    Ok(payload)
}

/// Unwraps the master key from the header with the given mode credentials.
pub fn unwrap_master(envelope: &Envelope, passphrase: Option<&str>) -> Result<MasterKey, String> {
    let wrapped = envelope.header.wrapped_key.to_wrapped()?;
    let aad = wrap_aad(&envelope.header)?;
    match envelope.header.key_mode {
        KeyMode::Dpapi => crypto::unwrap_with_dpapi(&wrapped),
        KeyMode::Keyring => crypto::unwrap_with_keyring(&wrapped, &aad),
        KeyMode::Passphrase => {
            let passphrase = passphrase
                .ok_or("This vault is protected with a master passphrase; enter it to unlock.")?;
            let salt = envelope.salt()?;
            crypto::unwrap_with_passphrase(
                &wrapped,
                passphrase,
                &salt,
                envelope.iterations(),
                &aad,
            )
            .map_err(|_| {
                "Incorrect master passphrase, or the vault file was modified. Check the passphrase and try again.".to_owned()
            })
        }
    }
}

/// The AAD used when wrapping/unwrapping the master key itself.
pub fn wrap_aad(header: &Header) -> Result<Vec<u8>, String> {
    #[derive(Serialize)]
    struct WrapAad<'a> {
        format: &'a str,
        version: u32,
        key_mode: KeyMode,
        kdf: &'a Option<KdfParams>,
    }
    serde_json::to_vec(&WrapAad {
        format: &header.format,
        version: header.version,
        key_mode: header.key_mode,
        kdf: &header.kdf,
    })
    .map_err(|error| error.to_string())
}

/// Builds the header for a new vault, wrapping a fresh master key.
pub fn new_header(
    mode: KeyMode,
    master: &MasterKey,
    passphrase: Option<&str>,
) -> Result<Header, String> {
    let mut header = Header {
        format: FORMAT.into(),
        version: VERSION,
        key_mode: mode,
        kdf: None,
        wrapped_key: WrappedKeySerde {
            nonce: String::new(),
            data: String::new(),
        },
    };
    let wrapped = match mode {
        KeyMode::Dpapi => crypto::wrap_with_dpapi(master)?,
        KeyMode::Keyring => crypto::wrap_with_keyring(master, &wrap_aad(&header)?)?,
        KeyMode::Passphrase => {
            let passphrase =
                passphrase.ok_or("Choose a master passphrase to protect this vault.")?;
            let salt = crypto::random_salt();
            header.kdf = Some(KdfParams {
                salt: base64::engine::general_purpose::STANDARD.encode(salt),
                iterations: KDF_ROUNDS,
            });
            let aad = wrap_aad(&header)?;
            crypto::wrap_with_passphrase(master, passphrase, &salt, KDF_ROUNDS, &aad)?
        }
    };
    header.wrapped_key = WrappedKeySerde::from_wrapped(&wrapped);
    Ok(header)
}

/// Re-wraps the existing master key with a new passphrase (passphrase change).
pub fn rewrap_passphrase(
    header: &Header,
    master: &MasterKey,
    new_passphrase: &str,
) -> Result<Header, String> {
    if header.key_mode != KeyMode::Passphrase {
        return Err("This vault is not protected with a passphrase.".into());
    }
    let salt = crypto::random_salt();
    let mut next = header.clone();
    next.kdf = Some(KdfParams {
        salt: base64::engine::general_purpose::STANDARD.encode(salt),
        iterations: KDF_ROUNDS,
    });
    let aad = wrap_aad(&next)?;
    let wrapped = crypto::wrap_with_passphrase(master, new_passphrase, &salt, KDF_ROUNDS, &aad)?;
    next.wrapped_key = WrappedKeySerde::from_wrapped(&wrapped);
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_payload() -> Payload {
        let mut payload = Payload::new(1_000);
        payload.entries.push(Entry {
            id: "e1".into(),
            name: "OpenAI".into(),
            kind: EntryKind::ApiKey,
            value: Zeroizing::new("example-key-0006".into()),
            notes: "prod".into(),
            tags: vec!["ai".into()],
            scope: Scope::Global,
            created_ms: 1_000,
            updated_ms: 1_000,
            last_used_ms: None,
        });
        payload
    }

    #[test]
    fn passphrase_envelope_round_trip() {
        let master = MasterKey::generate();
        let header = new_header(KeyMode::Passphrase, &master, Some("master pass 123")).unwrap();
        let payload = sample_payload();
        let envelope = seal_payload(&header, &master, &payload).unwrap();
        let text = serde_json::to_string(&envelope).unwrap();
        // The secret must not appear anywhere in the file.
        assert!(!text.contains("example-key-0006"));
        let parsed: Envelope = serde_json::from_str(&text).unwrap();
        let unwrapped = unwrap_master(&parsed, Some("master pass 123")).unwrap();
        assert_eq!(unwrapped.expose(), master.expose());
        let opened = open_payload(&parsed, &unwrapped).unwrap();
        assert_eq!(opened.entries.len(), 1);
        assert_eq!(opened.entries[0].value.as_str(), "example-key-0006");
        // Wrong passphrase fails with an actionable message.
        let error = unwrap_master(&parsed, Some("nope nope nope"))
            .err()
            .expect("wrong passphrase must fail");
        assert!(error.contains("Incorrect master passphrase"));
    }

    #[test]
    fn header_tampering_is_detected() {
        let master = MasterKey::generate();
        let header = new_header(KeyMode::Passphrase, &master, Some("master pass 123")).unwrap();
        let envelope = seal_payload(&header, &master, &sample_payload()).unwrap();
        let mut tampered = envelope.clone();
        tampered.header.version = 99;
        // Version check fires first with an actionable update message.
        let error = open_payload(&tampered, &master).unwrap_err();
        assert!(error.contains("Update Native Code"));
        // Flip the key mode: the AAD no longer matches the ciphertext.
        let mut tampered = envelope.clone();
        tampered.header.key_mode = KeyMode::Dpapi;
        assert!(open_payload(&tampered, &master).is_err());
        // Corrupt the payload ciphertext.
        let mut tampered = envelope.clone();
        let mut data = tampered.payload_data().unwrap();
        data[0] ^= 0xff;
        tampered.payload.data = base64::engine::general_purpose::STANDARD.encode(data);
        let error = open_payload(&tampered, &master).unwrap_err();
        assert!(error.contains("integrity check"));
    }

    #[test]
    fn views_never_contain_the_value() {
        let payload = sample_payload();
        let view = payload.entries[0].view();
        let json = serde_json::to_string(&view).unwrap();
        assert!(!json.contains("example-key-0006"));
        assert_eq!(view.length, "example-key-0006".len());
    }

    #[test]
    fn rewrap_passphrase_keeps_the_master_key() {
        let master = MasterKey::generate();
        let header = new_header(KeyMode::Passphrase, &master, Some("old pass phrase")).unwrap();
        let next = rewrap_passphrase(&header, &master, "new pass phrase").unwrap();
        let envelope = seal_payload(&next, &master, &sample_payload()).unwrap();
        assert!(unwrap_master(&envelope, Some("old pass phrase")).is_err());
        let unwrapped = unwrap_master(&envelope, Some("new pass phrase")).unwrap();
        assert_eq!(unwrapped.expose(), master.expose());
    }

    #[test]
    fn unsupported_versions_are_rejected_with_guidance() {
        let master = MasterKey::generate();
        let header = new_header(KeyMode::Passphrase, &master, Some("master pass 123")).unwrap();
        let mut envelope = seal_payload(&header, &master, &sample_payload()).unwrap();
        envelope.header.version = VERSION + 1;
        let error = open_payload(&envelope, &master).unwrap_err();
        assert!(error.contains("Update Native Code"));
        envelope.header.format = "other-app".into();
        let error = open_payload(&envelope, &master).unwrap_err();
        assert!(error.contains("not a Native Code vault"));
    }
}
