use crate::error::ProtocolError;
use crate::keys::{decode_base64url, shared_secret, HostKeypair, HostPublicKey, KEY_BYTES};
use crate::message::{Control, Request, Response, WireRequest, WireResponse};
use crate::{
    HKDF_INFO, MAX_FRAME_BYTES, MAX_IN_FLIGHT, MAX_MACHINE_ID_BYTES, NONCE_BYTES, TAG_BYTES,
};
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::collections::HashSet;
use std::fmt;
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

/// Version of the tunnel protocol. Every frame carries `"v":1`.
pub const PROTOCOL_VERSION: u64 = 1;
/// AAD used by the `welcome` proof (AES-256-GCM with the all-zero nonce).
pub const WELCOME_AAD: &[u8] = b"welcome";

/// WebSocket close code the relay uses when a newer desktop client replaces
/// the active one for a machine.
pub const CLIENT_CLOSE_REPLACED: u16 = 4001;
/// WebSocket close code the relay uses when the desktop client's machine goes
/// offline (the host socket dropped).
pub const CLIENT_CLOSE_MACHINE_OFFLINE: u16 = 4004;

const REQUEST_KIND: &str = "req";
const RESPONSE_KIND: &str = "res";
const MAX_ID_BYTES: usize = 128;

#[derive(Serialize)]
struct OutFrame<'a> {
    v: u64,
    #[serde(rename = "type")]
    kind: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    eph: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    proof: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    n: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    b: Option<&'a str>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFrame {
    v: u64,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    eph: Option<String>,
    #[serde(default)]
    proof: Option<String>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    n: Option<String>,
    #[serde(default)]
    b: Option<String>,
}

struct FrameBody {
    id: String,
    nonce: [u8; NONCE_BYTES],
    ciphertext: Vec<u8>,
}

enum Parsed {
    Hello([u8; KEY_BYTES]),
    Welcome(Zeroizing<Vec<u8>>),
    Request(FrameBody),
    Response(FrameBody),
    Control(Control),
}

fn encode_frame(
    kind: &'static str,
    eph: Option<&str>,
    proof: Option<&str>,
    id: Option<&str>,
    n: Option<&str>,
    b: Option<&str>,
) -> Result<String, ProtocolError> {
    let frame = OutFrame {
        v: PROTOCOL_VERSION,
        kind,
        eph,
        proof,
        id,
        n,
        b,
    };
    let text = serde_json::to_string(&frame).map_err(|_| ProtocolError::Malformed("frame"))?;
    if text.len() > MAX_FRAME_BYTES {
        return Err(ProtocolError::TooLarge("frame"));
    }
    Ok(text)
}

fn parse_frame(frame: &str) -> Result<Parsed, ProtocolError> {
    if frame.len() > MAX_FRAME_BYTES {
        return Err(ProtocolError::TooLarge("frame"));
    }
    let raw: RawFrame = serde_json::from_str(frame)
        .map_err(|_| ProtocolError::Malformed("frame is not valid JSON"))?;
    if raw.v != PROTOCOL_VERSION {
        return Err(ProtocolError::UnsupportedVersion(raw.v));
    }
    match raw.kind.as_str() {
        "hello" => {
            if raw.proof.is_some() || raw.id.is_some() || raw.n.is_some() || raw.b.is_some() {
                return Err(ProtocolError::Malformed("hello has unexpected fields"));
            }
            let eph = raw
                .eph
                .ok_or(ProtocolError::Malformed("hello without eph"))?;
            let bytes = decode_base64url(&eph, "eph")?;
            let bytes: [u8; KEY_BYTES] = bytes
                .try_into()
                .map_err(|_| ProtocolError::BadLength("eph"))?;
            Ok(Parsed::Hello(bytes))
        }
        "welcome" => {
            if raw.eph.is_some() || raw.id.is_some() || raw.n.is_some() || raw.b.is_some() {
                return Err(ProtocolError::Malformed("welcome has unexpected fields"));
            }
            let proof = raw
                .proof
                .ok_or(ProtocolError::Malformed("welcome without proof"))?;
            let proof = Zeroizing::new(decode_base64url(&proof, "proof")?);
            if proof.len() < TAG_BYTES + 1 || proof.len() > MAX_MACHINE_ID_BYTES + TAG_BYTES {
                return Err(ProtocolError::BadLength("proof"));
            }
            Ok(Parsed::Welcome(proof))
        }
        "req" | "res" => {
            if raw.eph.is_some() || raw.proof.is_some() {
                return Err(ProtocolError::Malformed(
                    "encrypted frame has handshake fields",
                ));
            }
            let kind = raw.kind.as_str();
            let id = raw
                .id
                .ok_or(ProtocolError::Malformed("encrypted frame without id"))?;
            validate_id(&id)?;
            let n = raw
                .n
                .ok_or(ProtocolError::Malformed("encrypted frame without nonce"))?;
            let nonce: [u8; NONCE_BYTES] = decode_base64url(&n, "nonce")?
                .try_into()
                .map_err(|_| ProtocolError::BadLength("nonce"))?;
            let b = raw.b.ok_or(ProtocolError::Malformed(
                "encrypted frame without ciphertext",
            ))?;
            let ciphertext = decode_base64url(&b, "ciphertext")?;
            if ciphertext.len() < TAG_BYTES {
                return Err(ProtocolError::BadLength("ciphertext"));
            }
            if ciphertext.len() > MAX_FRAME_BYTES {
                return Err(ProtocolError::TooLarge("ciphertext"));
            }
            let body = FrameBody {
                id,
                nonce,
                ciphertext,
            };
            if kind == REQUEST_KIND {
                Ok(Parsed::Request(body))
            } else {
                Ok(Parsed::Response(body))
            }
        }
        "ping" | "pong" | "bye" => {
            if raw.eph.is_some()
                || raw.proof.is_some()
                || raw.id.is_some()
                || raw.n.is_some()
                || raw.b.is_some()
            {
                return Err(ProtocolError::Malformed(
                    "control frame has unexpected fields",
                ));
            }
            let control = match raw.kind.as_str() {
                "ping" => Control::Ping,
                "pong" => Control::Pong,
                _ => Control::Bye,
            };
            Ok(Parsed::Control(control))
        }
        _ => Err(ProtocolError::UnexpectedType("unknown")),
    }
}

fn validate_id(id: &str) -> Result<(), ProtocolError> {
    if id.is_empty() || id.len() > MAX_ID_BYTES || !id.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(ProtocolError::Malformed("frame id"));
    }
    Ok(())
}

fn validate_machine_id(machine_id: &str) -> Result<(), ProtocolError> {
    if machine_id.is_empty() || machine_id.len() > MAX_MACHINE_ID_BYTES {
        return Err(ProtocolError::BadLength("machine id"));
    }
    Ok(())
}

fn derive_key(shared: &[u8; KEY_BYTES], machine_id: &str) -> Zeroizing<[u8; KEY_BYTES]> {
    let hkdf = Hkdf::<Sha256>::new(Some(machine_id.as_bytes()), shared);
    let mut key = Zeroizing::new([0u8; KEY_BYTES]);
    hkdf.expand(HKDF_INFO, &mut key[..])
        .expect("32 bytes is a valid HKDF-SHA256 output length");
    key
}

fn cipher(key: &[u8; KEY_BYTES]) -> Result<Aes256Gcm, ProtocolError> {
    Aes256Gcm::new_from_slice(key).map_err(|_| ProtocolError::Integrity)
}

fn direction_aad(kind: &'static str, id: &str) -> Vec<u8> {
    let mut aad = Vec::with_capacity(kind.len() + 1 + id.len());
    aad.extend_from_slice(kind.as_bytes());
    aad.push(b'|');
    aad.extend_from_slice(id.as_bytes());
    aad
}

fn seal_welcome(key: &[u8; KEY_BYTES], machine_id: &str) -> Result<String, ProtocolError> {
    let cipher = cipher(key)?;
    let zero_nonce = [0u8; NONCE_BYTES];
    let nonce =
        Nonce::try_from(zero_nonce.as_slice()).map_err(|_| ProtocolError::BadLength("nonce"))?;
    let proof = cipher
        .encrypt(
            &nonce,
            Payload {
                msg: machine_id.as_bytes(),
                aad: WELCOME_AAD,
            },
        )
        .map_err(|_| ProtocolError::Integrity)?;
    let proof = Zeroizing::new(URL_SAFE_NO_PAD.encode(&proof));
    encode_frame("welcome", None, Some(&proof), None, None, None)
}

fn open_welcome(
    key: &[u8; KEY_BYTES],
    machine_id: &str,
    proof: &[u8],
) -> Result<(), ProtocolError> {
    if proof.len() != machine_id.len() + TAG_BYTES {
        return Err(ProtocolError::Integrity);
    }
    let cipher = cipher(key)?;
    let zero_nonce = [0u8; NONCE_BYTES];
    let nonce =
        Nonce::try_from(zero_nonce.as_slice()).map_err(|_| ProtocolError::BadLength("nonce"))?;
    let plaintext = Zeroizing::new(
        cipher
            .decrypt(
                &nonce,
                Payload {
                    msg: proof,
                    aad: WELCOME_AAD,
                },
            )
            .map_err(|_| ProtocolError::Integrity)?,
    );
    if constant_time_eq(&plaintext, machine_id.as_bytes()) {
        Ok(())
    } else {
        Err(ProtocolError::Integrity)
    }
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (a, b) in left.iter().zip(right) {
        difference |= a ^ b;
    }
    difference == 0
}

fn seal_body<T: Serialize>(
    key: &[u8; KEY_BYTES],
    kind: &'static str,
    id: &str,
    message: &T,
) -> Result<String, ProtocolError> {
    let plaintext = Zeroizing::new(
        serde_json::to_string(message).map_err(|_| ProtocolError::Malformed("message"))?,
    );
    if plaintext.len() > MAX_FRAME_BYTES {
        return Err(ProtocolError::TooLarge("plaintext frame"));
    }
    let nonce_bytes: [u8; NONCE_BYTES] = rand::random();
    let cipher = cipher(key)?;
    let nonce =
        Nonce::try_from(nonce_bytes.as_slice()).map_err(|_| ProtocolError::BadLength("nonce"))?;
    let aad = direction_aad(kind, id);
    let ciphertext = Zeroizing::new(
        cipher
            .encrypt(
                &nonce,
                Payload {
                    msg: plaintext.as_bytes(),
                    aad: &aad,
                },
            )
            .map_err(|_| ProtocolError::Integrity)?,
    );
    if ciphertext.len() > MAX_FRAME_BYTES {
        return Err(ProtocolError::TooLarge("ciphertext"));
    }
    let encoded_nonce = Zeroizing::new(URL_SAFE_NO_PAD.encode(nonce_bytes));
    let encoded_ciphertext = Zeroizing::new(URL_SAFE_NO_PAD.encode(&ciphertext));
    encode_frame(
        kind,
        None,
        None,
        Some(id),
        Some(&encoded_nonce),
        Some(&encoded_ciphertext),
    )
}

fn open_body(
    key: &[u8; KEY_BYTES],
    kind: &'static str,
    id: &str,
    nonce_bytes: &[u8; NONCE_BYTES],
    ciphertext: &[u8],
) -> Result<Zeroizing<Vec<u8>>, ProtocolError> {
    if ciphertext.len() > MAX_FRAME_BYTES {
        return Err(ProtocolError::TooLarge("ciphertext"));
    }
    let cipher = cipher(key)?;
    let nonce =
        Nonce::try_from(nonce_bytes.as_slice()).map_err(|_| ProtocolError::BadLength("nonce"))?;
    let aad = direction_aad(kind, id);
    let plaintext = cipher
        .decrypt(
            &nonce,
            Payload {
                msg: ciphertext,
                aad: &aad,
            },
        )
        .map_err(|_| ProtocolError::Integrity)?;
    if plaintext.len() > MAX_FRAME_BYTES {
        return Err(ProtocolError::TooLarge("plaintext frame"));
    }
    Ok(Zeroizing::new(plaintext))
}

fn random_uuid() -> String {
    let mut bytes: [u8; 16] = rand::random();
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex = |slice: &[u8]| -> String {
        let mut out = String::with_capacity(slice.len() * 2);
        for byte in slice {
            use std::fmt::Write as _;
            let _ = write!(out, "{byte:02x}");
        }
        out
    };
    format!(
        "{}-{}-{}-{}-{}",
        hex(&bytes[0..4]),
        hex(&bytes[4..6]),
        hex(&bytes[6..8]),
        hex(&bytes[8..10]),
        hex(&bytes[10..16])
    )
}

/// A sealed request ready to be sent through the relay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outgoing {
    /// The request id; the matching response carries the same id.
    pub id: String,
    /// The encrypted JSON text frame to put in a WebSocket text message.
    pub frame: String,
}

/// A frame received by the desktop client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientFrame {
    /// The host proved it holds the static secret for the pinned public key.
    Welcome,
    /// A response to the request with this id.
    Response {
        /// Id of the request this answers.
        id: String,
        /// The host's response.
        response: Response,
    },
    /// Host liveness probe.
    Ping,
    /// Answer to a client ping.
    Pong,
    /// The host closed the tunnel gracefully.
    Bye,
    /// A control frame received before the handshake finished; ignored.
    Ignored,
}

/// A frame received by the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostFrame {
    /// A request from the desktop; answer it with [`HostSession::seal_response`].
    Request {
        /// Id to pass back to `seal_response`.
        id: String,
        /// The request to forward to the host's local RPC server.
        request: Request,
    },
    /// Desktop liveness probe.
    Ping,
    /// Answer to a host ping.
    Pong,
    /// The desktop closed the tunnel gracefully.
    Bye,
}

/// Desktop side of the end-to-end tunnel.
pub struct ClientSession {
    key: Zeroizing<[u8; KEY_BYTES]>,
    machine_id: String,
    ready: bool,
    in_flight: HashSet<String>,
}

impl fmt::Debug for ClientSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientSession")
            .field("ready", &self.ready)
            .field("in_flight", &self.in_flight.len())
            .finish_non_exhaustive()
    }
}

impl ClientSession {
    /// Starts the handshake with a fresh ephemeral X25519 key.
    ///
    /// Uses the pinned host public key and the machine id (the UUID string
    /// registered on the relay). Returns the `hello` text frame to send first
    /// and the session, which is not ready until [`ClientSession::open_frame`]
    /// accepts the host's `welcome`.
    pub fn start(
        pinned: &HostPublicKey,
        machine_id: &str,
    ) -> Result<(String, ClientSession), ProtocolError> {
        let ephemeral: [u8; KEY_BYTES] = rand::random();
        Self::start_with_ephemeral(pinned, machine_id, ephemeral)
    }

    /// Like [`ClientSession::start`] but with a caller-provided ephemeral
    /// secret. Meant for fixed test vectors and deterministic tests; the secret
    /// is zeroized when the ephemeral key is dropped.
    pub fn start_with_ephemeral(
        pinned: &HostPublicKey,
        machine_id: &str,
        ephemeral_secret: [u8; KEY_BYTES],
    ) -> Result<(String, ClientSession), ProtocolError> {
        validate_machine_id(machine_id)?;
        let ephemeral = StaticSecret::from(ephemeral_secret);
        let ephemeral_public = PublicKey::from(&ephemeral).to_bytes();
        let shared = shared_secret(&ephemeral, pinned.as_bytes())?;
        let key = derive_key(&shared, machine_id);
        let encoded_eph = Zeroizing::new(URL_SAFE_NO_PAD.encode(ephemeral_public));
        let hello = encode_frame("hello", Some(&encoded_eph), None, None, None, None)?;
        Ok((
            hello,
            ClientSession {
                key,
                machine_id: machine_id.to_owned(),
                ready: false,
                in_flight: HashSet::new(),
            },
        ))
    }

    /// Whether the `welcome` proof was verified and encrypted frames are allowed.
    pub fn is_ready(&self) -> bool {
        self.ready
    }

    /// Number of requests waiting for a response.
    pub fn in_flight(&self) -> usize {
        self.in_flight.len()
    }

    /// Seals a request into an encrypted `req` frame with a fresh id and nonce.
    ///
    /// Fails with [`ProtocolError::HandshakeRequired`] until the `welcome` was
    /// verified.
    pub fn seal_request(&mut self, request: &Request) -> Result<Outgoing, ProtocolError> {
        if !self.ready {
            return Err(ProtocolError::HandshakeRequired);
        }
        if self.in_flight.len() >= MAX_IN_FLIGHT {
            return Err(ProtocolError::TooManyInFlight);
        }
        let wire = request.to_wire()?;
        let id = loop {
            let candidate = random_uuid();
            if !self.in_flight.contains(&candidate) {
                break candidate;
            }
        };
        let frame = seal_body(&self.key, REQUEST_KIND, &id, &wire)?;
        self.in_flight.insert(id.clone());
        Ok(Outgoing { id, frame })
    }

    /// Parses and authenticates a frame from the host.
    ///
    /// Before the handshake completes only `welcome` (which verifies the host's
    /// static key against the pinned public key and the machine id) and control
    /// frames (returned as [`ClientFrame::Ignored`]) are accepted.
    pub fn open_frame(&mut self, frame: &str) -> Result<ClientFrame, ProtocolError> {
        match parse_frame(frame)? {
            Parsed::Hello(_) => Err(ProtocolError::UnexpectedType("hello")),
            Parsed::Welcome(proof) => {
                if self.ready {
                    return Err(ProtocolError::UnexpectedType("welcome"));
                }
                open_welcome(&self.key, &self.machine_id, &proof)?;
                self.ready = true;
                Ok(ClientFrame::Welcome)
            }
            Parsed::Response(body) => {
                if !self.ready {
                    return Err(ProtocolError::HandshakeRequired);
                }
                if !self.in_flight.contains(&body.id) {
                    return Err(ProtocolError::UnknownId);
                }
                let plaintext = open_body(
                    &self.key,
                    RESPONSE_KIND,
                    &body.id,
                    &body.nonce,
                    &body.ciphertext,
                )?;
                let wire: WireResponse = serde_json::from_slice(&plaintext)
                    .map_err(|_| ProtocolError::Malformed("response plaintext"))?;
                let response = Response::from_wire(wire)?;
                self.in_flight.remove(&body.id);
                Ok(ClientFrame::Response {
                    id: body.id,
                    response,
                })
            }
            Parsed::Request(_) => Err(ProtocolError::UnexpectedType("req")),
            Parsed::Control(control) => {
                if !self.ready {
                    return Ok(ClientFrame::Ignored);
                }
                Ok(match control {
                    Control::Ping => ClientFrame::Ping,
                    Control::Pong => ClientFrame::Pong,
                    Control::Bye => ClientFrame::Bye,
                })
            }
        }
    }
}

/// Host side of the end-to-end tunnel.
pub struct HostSession {
    key: Zeroizing<[u8; KEY_BYTES]>,
    in_flight: HashSet<String>,
}

impl fmt::Debug for HostSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostSession")
            .field("in_flight", &self.in_flight.len())
            .finish_non_exhaustive()
    }
}

impl HostSession {
    /// Accepts the desktop's `hello` frame using the host's static keypair.
    ///
    /// Derives the session key and returns the `welcome` proof frame to send
    /// back together with the ready session. The session is only valid for the
    /// given `machine_id` (the relay's UUID string for this machine).
    pub fn accept(
        keypair: &HostKeypair,
        machine_id: &str,
        hello: &str,
    ) -> Result<(String, HostSession), ProtocolError> {
        validate_machine_id(machine_id)?;
        let Parsed::Hello(ephemeral) = parse_frame(hello)? else {
            return Err(ProtocolError::UnexpectedType("hello"));
        };
        let shared = keypair.shared_secret(&ephemeral)?;
        let key = derive_key(&shared, machine_id);
        let welcome = seal_welcome(&key, machine_id)?;
        Ok((
            welcome,
            HostSession {
                key,
                in_flight: HashSet::new(),
            },
        ))
    }

    /// Number of requests waiting for a response.
    pub fn in_flight(&self) -> usize {
        self.in_flight.len()
    }

    /// Parses and authenticates a frame from the desktop.
    ///
    /// Requests are inserted into the in-flight table before they are returned;
    /// duplicate ids in flight and responses in the wrong direction are rejected.
    pub fn open_frame(&mut self, frame: &str) -> Result<HostFrame, ProtocolError> {
        match parse_frame(frame)? {
            Parsed::Request(body) => {
                if self.in_flight.contains(&body.id) {
                    return Err(ProtocolError::DuplicateId);
                }
                if self.in_flight.len() >= MAX_IN_FLIGHT {
                    return Err(ProtocolError::TooManyInFlight);
                }
                let plaintext = open_body(
                    &self.key,
                    REQUEST_KIND,
                    &body.id,
                    &body.nonce,
                    &body.ciphertext,
                )?;
                let wire: WireRequest = serde_json::from_slice(&plaintext)
                    .map_err(|_| ProtocolError::Malformed("request plaintext"))?;
                let request = Request::from_wire(wire)?;
                self.in_flight.insert(body.id.clone());
                Ok(HostFrame::Request {
                    id: body.id,
                    request,
                })
            }
            Parsed::Response(_) => Err(ProtocolError::UnexpectedType("res")),
            Parsed::Hello(_) => Err(ProtocolError::UnexpectedType("hello")),
            Parsed::Welcome(_) => Err(ProtocolError::UnexpectedType("welcome")),
            Parsed::Control(control) => Ok(match control {
                Control::Ping => HostFrame::Ping,
                Control::Pong => HostFrame::Pong,
                Control::Bye => HostFrame::Bye,
            }),
        }
    }

    /// Seals a response to the in-flight request `id` into an encrypted `res`
    /// frame with a fresh nonce. The id is retired once the frame is sealed.
    pub fn seal_response(
        &mut self,
        id: &str,
        response: &Response,
    ) -> Result<String, ProtocolError> {
        validate_id(id)?;
        if !self.in_flight.contains(id) {
            return Err(ProtocolError::UnknownId);
        }
        let wire = response.to_wire()?;
        let frame = seal_body(&self.key, RESPONSE_KIND, id, &wire)?;
        self.in_flight.remove(id);
        Ok(frame)
    }
}
