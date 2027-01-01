use crate::error::ProtocolError;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use std::fmt;
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

/// Length of an X25519 key or shared secret in bytes.
pub const KEY_BYTES: usize = 32;

/// The host's static X25519 keypair, generated when the machine is registered.
///
/// The public key is pinned by the desktop; the secret never leaves the host
/// (the relay only ever sees the public key, and only the host can answer a
/// `hello` with a valid `welcome` proof). The secret is zeroized on drop.
pub struct HostKeypair {
    secret: StaticSecret,
    public: HostPublicKey,
}

impl HostKeypair {
    /// Generates a fresh static keypair from the operating system's CSPRNG.
    pub fn generate() -> Self {
        Self::from_secret_bytes(rand::random::<[u8; KEY_BYTES]>())
    }

    /// Rebuilds the keypair from a persisted static secret.
    ///
    /// X25519 clamps the scalar on use, so any 32 bytes are a valid secret.
    pub fn from_secret_bytes(secret: [u8; KEY_BYTES]) -> Self {
        let secret = StaticSecret::from(secret);
        let public = HostPublicKey(PublicKey::from(&secret).to_bytes());
        Self { secret, public }
    }

    /// The public key the desktop pins locally.
    pub fn public_key(&self) -> HostPublicKey {
        self.public
    }

    /// The static secret bytes, for persisting them in the host's own storage.
    pub fn secret_bytes(&self) -> Zeroizing<[u8; KEY_BYTES]> {
        Zeroizing::new(self.secret.to_bytes())
    }

    pub(crate) fn shared_secret(
        &self,
        peer: &[u8; KEY_BYTES],
    ) -> Result<Zeroizing<[u8; KEY_BYTES]>, ProtocolError> {
        shared_secret(&self.secret, peer)
    }
}

impl fmt::Debug for HostKeypair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostKeypair")
            .field("public", &self.public)
            .finish_non_exhaustive()
    }
}

/// A host's static X25519 public key (public data, safe to log and store).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct HostPublicKey([u8; KEY_BYTES]);

impl HostPublicKey {
    /// Wraps raw public key bytes.
    pub fn from_bytes(bytes: [u8; KEY_BYTES]) -> Self {
        Self(bytes)
    }

    /// Raw public key bytes.
    pub fn as_bytes(&self) -> &[u8; KEY_BYTES] {
        &self.0
    }

    /// The canonical base64url (unpadded) encoding stored on the relay.
    pub fn to_base64url(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.0)
    }

    /// Decodes a canonical unpadded base64url 32-byte public key.
    pub fn from_base64url(text: &str) -> Result<Self, ProtocolError> {
        let bytes = decode_base64url(text, "public key")?;
        let bytes: [u8; KEY_BYTES] = bytes
            .try_into()
            .map_err(|_| ProtocolError::BadLength("public key"))?;
        Ok(Self(bytes))
    }
}

impl fmt::Debug for HostPublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_base64url())
    }
}

impl fmt::Display for HostPublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_base64url())
    }
}

pub(crate) fn decode_base64url(text: &str, field: &'static str) -> Result<Vec<u8>, ProtocolError> {
    URL_SAFE_NO_PAD
        .decode(text.as_bytes())
        .map_err(|_| ProtocolError::BadBase64(field))
}

pub(crate) fn shared_secret(
    secret: &StaticSecret,
    peer: &[u8; KEY_BYTES],
) -> Result<Zeroizing<[u8; KEY_BYTES]>, ProtocolError> {
    let shared = Zeroizing::new(secret.diffie_hellman(&PublicKey::from(*peer)).to_bytes());
    // An all-zero shared secret means the peer sent a low-order point; no key
    // material was actually exchanged.
    if shared.iter().all(|byte| *byte == 0) {
        return Err(ProtocolError::Integrity);
    }
    Ok(shared)
}
