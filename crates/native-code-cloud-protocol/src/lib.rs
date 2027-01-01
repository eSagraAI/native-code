//! End-to-end tunnel protocol for Native Code's self-hosted relay.
//!
//! The relay carries a pair of WebSocket connections (one desktop client, one
//! host) and forwards their text/binary frames without reading them. All
//! confidentiality and authentication live in this crate: a 1:1 tunnel between
//! the desktop and a paired host, anchored on the host's X25519 static keypair
//! generated when the machine is registered. The desktop pins that public key
//! out of band (for example, in the machine list stored locally).
//!
//! # Wire format (version 1)
//!
//! Every WebSocket text frame is a JSON object with `v` (protocol version,
//! must be `1`) and `type`. The relay never parses these frames, but it does
//! enforce the WebSocket message size limit ([`MAX_FRAME_BYTES`]).
//!
//! 1. **Handshake.**
//!    - Desktop: `{"v":1,"type":"hello","eph":"<base64url 32-byte X25519 ephemeral public key>"}`.
//!    - Both sides derive `shared = X25519(ephemeral, static)` and
//!      `key = HKDF-SHA256(salt = machine_id UTF-8 bytes, ikm = shared,
//!      info = "native-code-relay-v1", 32 bytes)`.
//!    - Host: `{"v":1,"type":"welcome","proof":"<base64url AES-256-GCM(key, nonce = 0, AAD = "welcome", plaintext = machine_id)>"}`.
//!    - Desktop decrypts `proof` and compares it in constant time with its own
//!      `machine_id`. Only a host holding the static secret that matches the
//!      pinned public key can produce a valid proof.
//! 2. **Requests and responses.** After the handshake both sides exchange
//!    encrypted frames:
//!    - Request (desktop → host):
//!      `{"v":1,"type":"req","id":"<uuid>","n":"<base64url 12-byte nonce>","b":"<base64url ciphertext>"}`
//!      whose plaintext is `{"method":"POST","path":"/rpc","headers":[["x","y"]],"body":"<base64url>"}`.
//!    - Response (host → desktop): same envelope with `"type":"res"`, whose
//!      plaintext is `{"status":200,"headers":[["x","y"]],"body":"<base64url>"}`.
//!    - The AAD of each encrypted frame is `"req|" + id` or `"res|" + id`, so
//!      neither the id nor the direction can be changed without breaking the
//!      authentication tag.
//! 3. **Control frames.** `{"v":1,"type":"ping"}`, `"pong"` and `"bye"` are
//!    unencrypted but only valid after the handshake; a control frame received
//!    before the handshake completes is ignored. Because they are not
//!    authenticated, callers must treat them as liveness hints only, never as
//!    a reason to trust data or act on a request.
//!
//! # Limits
//!
//! - Serialized WebSocket text frame, decoded ciphertext and plaintext frame:
//!   at most [`MAX_FRAME_BYTES`] (20 MiB). The relay applies the same limit to
//!   its WebSocket messages.
//! - Decoded request/response body: at most [`MAX_PLAINTEXT_BODY`] (16 MiB).
//! - Nonce: exactly [`NONCE_BYTES`] (12) bytes of randomness per frame.
//! - In-flight request ids: at most [`MAX_IN_FLIGHT`] per session. Duplicate
//!   ids in flight are rejected on both sides.
//!
//! # Example
//!
//! ```
//! use native_code_cloud_protocol::{
//!     ClientFrame, ClientSession, HostFrame, HostKeypair, HostSession, Request, Response,
//! };
//!
//! let machine_id = "11111111-2222-4333-8444-555555555555";
//! let host_keys = HostKeypair::generate();
//! let pinned = host_keys.public_key();
//!
//! // Desktop starts the handshake.
//! let (hello, mut client) = ClientSession::start(&pinned, machine_id).unwrap();
//! // Host answers with the proof.
//! let (welcome, mut host) = HostSession::accept(&host_keys, machine_id, &hello).unwrap();
//! // Desktop verifies it before sending anything else.
//! assert_eq!(client.open_frame(&welcome).unwrap(), ClientFrame::Welcome);
//!
//! // A request travels sealed, the relay only sees the encrypted frame.
//! let outgoing = client
//!     .seal_request(&Request::post("/rpc", b"{\"method\":\"sessions.list\"}"))
//!     .unwrap();
//! let HostFrame::Request { id, request } = host.open_frame(&outgoing.frame).unwrap() else {
//!     panic!("expected a request");
//! };
//! assert_eq!(id, outgoing.id);
//! assert_eq!(request.path, "/rpc");
//! let reply = host
//!     .seal_response(&id, &Response::new(200, vec![("content-type".into(), "application/json".into())], b"{\"ok\":true}"))
//!     .unwrap();
//! let ClientFrame::Response { response, .. } = client.open_frame(&reply).unwrap() else {
//!     panic!("expected a response");
//! };
//! assert_eq!(response.status, 200);
//! assert_eq!(response.body, b"{\"ok\":true}");
//! ```
//!
//! Secrets (the host static secret, the ephemeral secret, the derived session
//! key and decrypted plaintext buffers) are zeroized when dropped.

mod error;
mod keys;
mod message;
mod session;
#[cfg(test)]
mod tests;

pub use error::ProtocolError;
pub use keys::{HostKeypair, HostPublicKey, KEY_BYTES};
pub use message::{
    Control, Request, Response, BYE_FRAME, MAX_HEADERS, MAX_HEADER_BYTES, MAX_METHOD_BYTES,
    MAX_PATH_BYTES, PING_FRAME, PONG_FRAME,
};
pub use session::{
    ClientFrame, ClientSession, HostFrame, HostSession, Outgoing, CLIENT_CLOSE_MACHINE_OFFLINE,
    CLIENT_CLOSE_REPLACED, PROTOCOL_VERSION, WELCOME_AAD,
};

/// Maximum serialized frame size, decoded ciphertext size and relay WebSocket
/// message size: 20 MiB.
pub const MAX_FRAME_BYTES: usize = 20 * 1024 * 1024;
/// Maximum decoded request/response body size: 16 MiB.
pub const MAX_PLAINTEXT_BODY: usize = 16 * 1024 * 1024;
/// AES-256-GCM nonce length in bytes.
pub const NONCE_BYTES: usize = 12;
/// AES-256-GCM authentication tag length in bytes.
pub const TAG_BYTES: usize = 16;
/// HKDF info string for the v1 session key.
pub const HKDF_INFO: &[u8] = b"native-code-relay-v1";
/// Maximum number of requests a session may keep in flight at once.
pub const MAX_IN_FLIGHT: usize = 1024;
/// Maximum length, in bytes, of a machine id (the HKDF salt and proof
/// plaintext).
pub const MAX_MACHINE_ID_BYTES: usize = 128;
