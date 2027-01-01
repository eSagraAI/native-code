use std::fmt;

/// Why a frame, handshake or key was rejected.
///
/// Messages never contain key material, plaintext or frame contents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProtocolError {
    /// The frame is not valid JSON or does not have the shape its type needs.
    Malformed(&'static str),
    /// The frame carries a protocol version other than [`crate::PROTOCOL_VERSION`].
    UnsupportedVersion(u64),
    /// A frame of a type that is not valid in the current direction or state.
    UnexpectedType(&'static str),
    /// An encrypted frame or key exchange arrived before the handshake finished.
    HandshakeRequired,
    /// A base64url field could not be decoded.
    BadBase64(&'static str),
    /// A base64url field decoded to the wrong length.
    BadLength(&'static str),
    /// A frame, ciphertext, body or header list exceeds its limit.
    TooLarge(&'static str),
    /// A request id that is already in flight arrived again.
    DuplicateId,
    /// A response id does not match a request in flight.
    UnknownId,
    /// The session already holds [`crate::MAX_IN_FLIGHT`] requests.
    TooManyInFlight,
    /// Authentication failed: tampered frame, wrong key, wrong machine id or a
    /// degenerate peer public key.
    Integrity,
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed(what) => write!(f, "malformed frame: {what}"),
            Self::UnsupportedVersion(version) => {
                write!(f, "unsupported protocol version {version}")
            }
            Self::UnexpectedType(kind) => write!(f, "unexpected frame type: {kind}"),
            Self::HandshakeRequired => write!(f, "handshake not complete"),
            Self::BadBase64(field) => write!(f, "invalid base64url in {field}"),
            Self::BadLength(field) => write!(f, "invalid length in {field}"),
            Self::TooLarge(what) => write!(f, "exceeds size limit: {what}"),
            Self::DuplicateId => write!(f, "request id is already in flight"),
            Self::UnknownId => write!(f, "response id is not in flight"),
            Self::TooManyInFlight => write!(f, "too many requests in flight"),
            Self::Integrity => write!(f, "authentication failed"),
        }
    }
}

impl std::error::Error for ProtocolError {}
