use super::*;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use serde_json::{json, Value};
use std::collections::HashSet;

const MACHINE_ID: &str = "11111111-2222-4333-8444-555555555555";
const OTHER_MACHINE_ID: &str = "22222222-2222-4222-8222-222222222222";

// Fixed test vector computed with an independent X25519 + HKDF-SHA256 +
// AES-256-GCM implementation (OpenSSL through Node's crypto module):
//   host static secret = 00 01 02 ... 1f
//   client ephemeral   = 20 21 22 ... 3f
//   machine_id         = MACHINE_ID
const HOST_PUBLIC_B64: &str = "j0DFrbaPJWJK5bIU6nZ6bslNgp09e14a0bpvPiE4KF8";
const HELLO_FRAME: &str =
    r#"{"v":1,"type":"hello","eph":"NYBy1jZYgNGu6jKa35EhODhR7SGijjt16WXQ0s0WYlQ"}"#;
const WELCOME_FRAME: &str = r#"{"v":1,"type":"welcome","proof":"5CDe0ungq78_M0-KGYMyLzcZpz2Ai0fgUc7cI6M_volPYW5KCrgOlnQQIteX7VchiEYGNg"}"#;

fn numbered(start: u8) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (index, byte) in out.iter_mut().enumerate() {
        *byte = start + index as u8;
    }
    out
}

fn ready_pair() -> (HostSession, ClientSession) {
    let keys = HostKeypair::generate();
    let pinned = keys.public_key();
    let (hello, mut client) = ClientSession::start(&pinned, MACHINE_ID).unwrap();
    let (welcome, host) = HostSession::accept(&keys, MACHINE_ID, &hello).unwrap();
    assert_eq!(client.open_frame(&welcome).unwrap(), ClientFrame::Welcome);
    (host, client)
}

fn sealed_request() -> (HostSession, ClientSession, Outgoing) {
    let (host, mut client) = ready_pair();
    let outgoing = client
        .seal_request(&Request::post("/rpc", b"{\"method\":\"sessions.list\"}"))
        .unwrap();
    (host, client, outgoing)
}

fn as_json(frame: &str) -> Value {
    serde_json::from_str(frame).unwrap()
}

fn with_field(frame: &str, key: &str, value: Value) -> String {
    let mut parsed = as_json(frame);
    parsed[key] = value;
    serde_json::to_string(&parsed).unwrap()
}

fn is_uuid_v4(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (index, byte) in bytes.iter().enumerate() {
        match index {
            8 | 13 | 18 | 23 => {
                if *byte != b'-' {
                    return false;
                }
            }
            _ => {
                if !byte.is_ascii_hexdigit() {
                    return false;
                }
            }
        }
    }
    bytes[14] == b'4' && matches!(bytes[19], b'8' | b'9' | b'a' | b'b')
}

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

#[test]
fn fixed_key_handshake_vector() {
    let keys = HostKeypair::from_secret_bytes(numbered(0));
    let pinned = keys.public_key();
    assert_eq!(pinned.to_base64url(), HOST_PUBLIC_B64);
    assert_eq!(
        HostPublicKey::from_base64url(HOST_PUBLIC_B64).unwrap(),
        pinned
    );
    assert_eq!(keys.secret_bytes()[..], numbered(0)[..]);

    let (hello, mut client) =
        ClientSession::start_with_ephemeral(&pinned, MACHINE_ID, numbered(32)).unwrap();
    assert_eq!(hello, HELLO_FRAME);
    assert!(!client.is_ready());

    let (welcome, mut host) = HostSession::accept(&keys, MACHINE_ID, &hello).unwrap();
    assert_eq!(welcome, WELCOME_FRAME);
    assert_eq!(client.open_frame(&welcome).unwrap(), ClientFrame::Welcome);
    assert!(client.is_ready());

    // The host derives the same key and can open the client's first frame.
    let outgoing = client.seal_request(&Request::post("/rpc", b"{}")).unwrap();
    let HostFrame::Request { id, request } = host.open_frame(&outgoing.frame).unwrap() else {
        panic!("expected a request");
    };
    assert_eq!(id, outgoing.id);
    assert_eq!(request.path, "/rpc");
}

#[test]
fn keypair_persists_and_encodes() {
    let keys = HostKeypair::generate();
    let saved = *keys.secret_bytes();
    let restored = HostKeypair::from_secret_bytes(saved);
    assert_eq!(restored.public_key(), keys.public_key());

    let encoded = keys.public_key().to_base64url();
    assert_eq!(encoded.len(), 43);
    assert_eq!(bytes_of(&encoded).len(), 32);
    let decoded = HostPublicKey::from_base64url(&encoded).unwrap();
    assert_eq!(decoded.as_bytes(), keys.public_key().as_bytes());

    assert_eq!(
        HostPublicKey::from_base64url("not base64!!").unwrap_err(),
        ProtocolError::BadBase64("public key")
    );
    assert_eq!(
        HostPublicKey::from_base64url(&b64(&[7u8; 31])).unwrap_err(),
        ProtocolError::BadLength("public key")
    );
    assert_eq!(
        HostPublicKey::from_base64url(&format!("{encoded}=")).unwrap_err(),
        ProtocolError::BadBase64("public key")
    );
}

fn bytes_of(text: &str) -> Vec<u8> {
    URL_SAFE_NO_PAD.decode(text).unwrap()
}

#[test]
fn start_uses_a_fresh_ephemeral_key_each_time() {
    let keys = HostKeypair::generate();
    let pinned = keys.public_key();
    let (first, _) = ClientSession::start(&pinned, MACHINE_ID).unwrap();
    let (second, _) = ClientSession::start(&pinned, MACHINE_ID).unwrap();
    assert_ne!(as_json(&first)["eph"], as_json(&second)["eph"]);
    assert_ne!(first, second);
}

#[test]
fn roundtrip_request_and_response_both_directions() {
    let (mut host, mut client) = ready_pair();

    let request = Request::new(
        "POST",
        "/rpc",
        vec![
            ("authorization".into(), "Bearer device-token".into()),
            ("content-type".into(), "application/json".into()),
        ],
        br#"{"version":1,"method":"sessions.list"}"#.to_vec(),
    );
    let outgoing = client.seal_request(&request).unwrap();
    assert!(is_uuid_v4(&outgoing.id));
    assert_eq!(client.in_flight(), 1);
    assert_eq!(host.in_flight(), 0);

    let HostFrame::Request {
        id,
        request: opened,
    } = host.open_frame(&outgoing.frame).unwrap()
    else {
        panic!("expected a request");
    };
    assert_eq!(id, outgoing.id);
    assert_eq!(opened, request);
    assert_eq!(host.in_flight(), 1);

    let response = Response::new(
        200,
        vec![("content-type".into(), "application/json".into())],
        br#"{"ok":true}"#.to_vec(),
    );
    let reply = host.seal_response(&id, &response).unwrap();
    assert_eq!(host.in_flight(), 0);

    let ClientFrame::Response { id, response: got } = client.open_frame(&reply).unwrap() else {
        panic!("expected a response");
    };
    assert_eq!(id, outgoing.id);
    assert_eq!(got, response);
    assert_eq!(client.in_flight(), 0);

    // An error response keeps its status, headers and binary body intact.
    let outgoing = client.seal_request(&Request::get("/health")).unwrap();
    let HostFrame::Request { id, request } = host.open_frame(&outgoing.frame).unwrap() else {
        panic!("expected a request");
    };
    assert_eq!(request.method, "GET");
    assert!(request.body.is_empty());
    let reply = host
        .seal_response(
            &id,
            &Response::new(503, vec![], [0u8, 1, 2, 254, 255].to_vec()),
        )
        .unwrap();
    let ClientFrame::Response { response, .. } = client.open_frame(&reply).unwrap() else {
        panic!("expected a response");
    };
    assert_eq!(response.status, 503);
    assert_eq!(response.body, [0u8, 1, 2, 254, 255]);
}

#[test]
fn pipelined_requests_can_be_answered_out_of_order() {
    let (mut host, mut client) = ready_pair();
    let first = client.seal_request(&Request::post("/rpc", b"one")).unwrap();
    let second = client.seal_request(&Request::post("/rpc", b"two")).unwrap();
    assert_ne!(first.id, second.id);
    assert_eq!(client.in_flight(), 2);

    let first_body = match host.open_frame(&first.frame).unwrap() {
        HostFrame::Request { request, .. } => request.body,
        other => panic!("expected request, got {other:?}"),
    };
    let HostFrame::Request {
        id: second_id,
        request,
    } = host.open_frame(&second.frame).unwrap()
    else {
        panic!("expected request");
    };
    assert_eq!(first_body, b"one");
    assert_eq!(request.body, b"two");

    let second_reply = host
        .seal_response(&second_id, &Response::new(200, vec![], b"two!"))
        .unwrap();
    let first_reply = host
        .seal_response(&first.id, &Response::new(200, vec![], b"one!"))
        .unwrap();

    let ClientFrame::Response { id, response } = client.open_frame(&second_reply).unwrap() else {
        panic!("expected response");
    };
    assert_eq!(id, second_id);
    assert_eq!(response.body, b"two!");
    let ClientFrame::Response { id, response } = client.open_frame(&first_reply).unwrap() else {
        panic!("expected response");
    };
    assert_eq!(id, first.id);
    assert_eq!(response.body, b"one!");
    assert_eq!(client.in_flight(), 0);
}

#[test]
fn control_frames_are_valid_after_the_handshake() {
    assert_eq!(Control::Ping.frame(), PING_FRAME);
    assert_eq!(Control::Pong.frame(), PONG_FRAME);
    assert_eq!(Control::Bye.frame(), BYE_FRAME);

    let (mut host, mut client) = ready_pair();
    assert_eq!(host.open_frame(PING_FRAME).unwrap(), HostFrame::Ping);
    assert_eq!(host.open_frame(PONG_FRAME).unwrap(), HostFrame::Pong);
    assert_eq!(host.open_frame(BYE_FRAME).unwrap(), HostFrame::Bye);
    assert_eq!(client.open_frame(PING_FRAME).unwrap(), ClientFrame::Ping);
    assert_eq!(client.open_frame(PONG_FRAME).unwrap(), ClientFrame::Pong);
    assert_eq!(client.open_frame(BYE_FRAME).unwrap(), ClientFrame::Bye);
}

#[test]
fn control_frames_before_the_handshake_are_ignored() {
    let keys = HostKeypair::generate();
    let pinned = keys.public_key();
    let (hello, mut pending) = ClientSession::start(&pinned, MACHINE_ID).unwrap();
    assert_eq!(
        pending.open_frame(PING_FRAME).unwrap(),
        ClientFrame::Ignored
    );
    assert_eq!(
        pending.open_frame(PONG_FRAME).unwrap(),
        ClientFrame::Ignored
    );
    assert_eq!(pending.open_frame(BYE_FRAME).unwrap(), ClientFrame::Ignored);
    assert!(!pending.is_ready());
    assert_eq!(
        pending
            .seal_request(&Request::post("/rpc", b"{}"))
            .unwrap_err(),
        ProtocolError::HandshakeRequired
    );

    // The host will only accept `hello` as its first frame.
    assert_eq!(
        HostSession::accept(&keys, MACHINE_ID, PING_FRAME).unwrap_err(),
        ProtocolError::UnexpectedType("hello")
    );
    assert_eq!(
        HostSession::accept(&keys, MACHINE_ID, PONG_FRAME).unwrap_err(),
        ProtocolError::UnexpectedType("hello")
    );
    assert_eq!(
        HostSession::accept(&keys, MACHINE_ID, BYE_FRAME).unwrap_err(),
        ProtocolError::UnexpectedType("hello")
    );
    let (welcome, _host) = HostSession::accept(&keys, MACHINE_ID, &hello).unwrap();
    assert_eq!(pending.open_frame(&welcome).unwrap(), ClientFrame::Welcome);
}

#[test]
fn tampered_ciphertext_is_rejected() {
    let (mut host, _, outgoing) = sealed_request();
    let ciphertext = bytes_of(as_json(&outgoing.frame)["b"].as_str().unwrap());
    for index in [0, ciphertext.len() / 2, ciphertext.len() - 1] {
        let mut tampered = ciphertext.clone();
        tampered[index] ^= 0x01;
        let frame = with_field(&outgoing.frame, "b", json!(b64(&tampered)));
        assert_eq!(
            host.open_frame(&frame).unwrap_err(),
            ProtocolError::Integrity,
            "tampering byte {index}"
        );
    }
}

#[test]
fn tampered_nonce_is_rejected() {
    let (mut host, _, outgoing) = sealed_request();
    let original = bytes_of(as_json(&outgoing.frame)["n"].as_str().unwrap());
    let mut tampered = original;
    tampered[0] ^= 0x80;
    let frame = with_field(&outgoing.frame, "n", json!(b64(&tampered)));
    assert_eq!(
        host.open_frame(&frame).unwrap_err(),
        ProtocolError::Integrity
    );
}

#[test]
fn tampered_id_is_rejected() {
    let (mut host, _, outgoing) = sealed_request();
    let frame = with_field(&outgoing.frame, "id", json!(OTHER_MACHINE_ID));
    assert_eq!(
        host.open_frame(&frame).unwrap_err(),
        ProtocolError::Integrity
    );
}

#[test]
fn swapping_the_direction_breaks_the_aad() {
    let (mut host, mut client, outgoing) = sealed_request();
    // The client still has the id in flight, so it would decrypt a `res`
    // frame with that id; the type swap changes the AAD and must fail.
    let swapped = with_field(&outgoing.frame, "type", json!("res"));
    assert_eq!(
        client.open_frame(&swapped).unwrap_err(),
        ProtocolError::Integrity
    );
    assert_eq!(
        host.open_frame(&swapped).unwrap_err(),
        ProtocolError::UnexpectedType("res")
    );
    // A response swapped into a request frame must not open either.
    let HostFrame::Request { id, .. } = host.open_frame(&outgoing.frame).unwrap() else {
        panic!("expected request");
    };
    let reply = host
        .seal_response(&id, &Response::new(200, vec![], b"ok"))
        .unwrap();
    let swapped = with_field(&reply, "type", json!("req"));
    assert_eq!(
        client.open_frame(&swapped).unwrap_err(),
        ProtocolError::UnexpectedType("req")
    );
    // A fresh request with the response's id would be rejected by the host as
    // a duplicate of the still in-flight request.
    let duplicate = host.open_frame(&reply).unwrap_err();
    assert_eq!(duplicate, ProtocolError::UnexpectedType("res"));
}

#[test]
fn truncated_frames_are_rejected() {
    let (mut host, _, outgoing) = sealed_request();
    let cut = &outgoing.frame[..outgoing.frame.len() - 7];
    assert_eq!(
        host.open_frame(cut).unwrap_err(),
        ProtocolError::Malformed("frame is not valid JSON")
    );

    // Dropping tag bytes from the ciphertext keeps the JSON valid but fails
    // authentication.
    let ciphertext = bytes_of(as_json(&outgoing.frame)["b"].as_str().unwrap());
    let truncated = &ciphertext[..ciphertext.len() - 8];
    let frame = with_field(&outgoing.frame, "b", json!(b64(truncated)));
    assert_eq!(
        host.open_frame(&frame).unwrap_err(),
        ProtocolError::Integrity
    );
}

#[test]
fn malformed_frames_are_rejected() {
    let (mut host, _) = ready_pair();
    let nonce = b64(&[0u8; 12]);
    let short_nonce = b64(&[0u8; 8]);
    let tag = b64(&[0u8; 16]);
    let short_ciphertext = b64(&[0u8; 8]);
    let hello_with_extra = json!({
        "v": 1,
        "type": "hello",
        "eph": b64(&[0u8; 32]),
        "extra": true
    })
    .to_string();
    let cases = [
        (
            "not json".to_string(),
            ProtocolError::Malformed("frame is not valid JSON"),
        ),
        (
            r#"{"v":2,"type":"ping"}"#.to_string(),
            ProtocolError::UnsupportedVersion(2),
        ),
        (
            r#"{"v":1,"type":"nope"}"#.to_string(),
            ProtocolError::UnexpectedType("unknown"),
        ),
        (
            r#"{"v":1,"type":"hello","eph":"%%%"}"#.to_string(),
            ProtocolError::BadBase64("eph"),
        ),
        (
            json!({"v": 1, "type": "hello", "eph": b64(&[0u8; 16])}).to_string(),
            ProtocolError::BadLength("eph"),
        ),
        (
            r#"{"v":1,"type":"hello"}"#.to_string(),
            ProtocolError::Malformed("hello without eph"),
        ),
        (
            hello_with_extra,
            ProtocolError::Malformed("frame is not valid JSON"),
        ),
        (
            r#"{"v":1,"type":"welcome"}"#.to_string(),
            ProtocolError::Malformed("welcome without proof"),
        ),
        (
            json!({"v": 1, "type": "welcome", "proof": tag}).to_string(),
            ProtocolError::BadLength("proof"),
        ),
        (
            json!({"v": 1, "type": "hello", "eph": b64(&[0u8; 32]), "id": "x"}).to_string(),
            ProtocolError::Malformed("hello has unexpected fields"),
        ),
        (
            json!({"v": 1, "type": "req", "n": nonce, "b": tag}).to_string(),
            ProtocolError::Malformed("encrypted frame without id"),
        ),
        (
            json!({"v": 1, "type": "req", "id": "", "n": nonce, "b": tag}).to_string(),
            ProtocolError::Malformed("frame id"),
        ),
        (
            json!({"v": 1, "type": "req", "id": "has space", "n": nonce, "b": tag}).to_string(),
            ProtocolError::Malformed("frame id"),
        ),
        (
            json!({"v": 1, "type": "req", "id": "id-1", "b": tag}).to_string(),
            ProtocolError::Malformed("encrypted frame without nonce"),
        ),
        (
            json!({"v": 1, "type": "req", "id": "id-1", "n": short_nonce, "b": tag}).to_string(),
            ProtocolError::BadLength("nonce"),
        ),
        (
            json!({"v": 1, "type": "req", "id": "id-1", "n": nonce, "b": "!!!"}).to_string(),
            ProtocolError::BadBase64("ciphertext"),
        ),
        (
            json!({"v": 1, "type": "req", "id": "id-1", "n": nonce, "b": short_ciphertext})
                .to_string(),
            ProtocolError::BadLength("ciphertext"),
        ),
        (
            json!({"v": 1, "type": "req", "id": "id-1", "n": nonce}).to_string(),
            ProtocolError::Malformed("encrypted frame without ciphertext"),
        ),
        (
            json!({"v": 1, "type": "req", "id": "id-1", "n": nonce, "b": tag, "eph": "x"})
                .to_string(),
            ProtocolError::Malformed("encrypted frame has handshake fields"),
        ),
        (
            json!({"v": 1, "type": "ping", "id": "x"}).to_string(),
            ProtocolError::Malformed("control frame has unexpected fields"),
        ),
    ];
    for (frame, expected) in cases {
        assert_eq!(
            host.open_frame(&frame).unwrap_err(),
            expected,
            "frame: {frame}"
        );
    }
}

#[test]
fn wrong_pinned_key_fails_the_welcome() {
    let real_keys = HostKeypair::generate();
    let other_keys = HostKeypair::generate();
    let (hello, mut client) = ClientSession::start(&other_keys.public_key(), MACHINE_ID).unwrap();
    let (welcome, _host) = HostSession::accept(&real_keys, MACHINE_ID, &hello).unwrap();
    assert_eq!(
        client.open_frame(&welcome).unwrap_err(),
        ProtocolError::Integrity
    );
    assert!(!client.is_ready());
}

#[test]
fn wrong_machine_id_fails_the_welcome() {
    let keys = HostKeypair::generate();
    let pinned = keys.public_key();
    let (hello, mut client) = ClientSession::start(&pinned, MACHINE_ID).unwrap();
    let (welcome, _host) = HostSession::accept(&keys, OTHER_MACHINE_ID, &hello).unwrap();
    assert_eq!(
        client.open_frame(&welcome).unwrap_err(),
        ProtocolError::Integrity
    );
    assert!(!client.is_ready());

    // Same length but different id: still rejected.
    let (hello, mut client) = ClientSession::start(&pinned, MACHINE_ID).unwrap();
    let (welcome, _host) =
        HostSession::accept(&keys, "11111111-2222-4333-8444-555555555556", &hello).unwrap();
    assert_eq!(
        client.open_frame(&welcome).unwrap_err(),
        ProtocolError::Integrity
    );
}

#[test]
fn degenerate_peer_keys_and_bad_machine_ids_are_rejected() {
    let keys = HostKeypair::generate();
    let hello_zero_eph = json!({"v": 1, "type": "hello", "eph": b64(&[0u8; 32])}).to_string();
    assert_eq!(
        HostSession::accept(&keys, MACHINE_ID, &hello_zero_eph).unwrap_err(),
        ProtocolError::Integrity
    );

    let pinned = keys.public_key();
    assert_eq!(
        ClientSession::start(&pinned, "").unwrap_err(),
        ProtocolError::BadLength("machine id")
    );
    let too_long = "x".repeat(MAX_MACHINE_ID_BYTES + 1);
    assert_eq!(
        ClientSession::start(&pinned, &too_long).unwrap_err(),
        ProtocolError::BadLength("machine id")
    );
    assert_eq!(
        HostSession::accept(&keys, &too_long, &b64(&[0u8; 32])).unwrap_err(),
        ProtocolError::BadLength("machine id")
    );
}

#[test]
fn oversized_body_is_rejected() {
    let (mut host, mut client) = ready_pair();
    let oversized = vec![0u8; MAX_PLAINTEXT_BODY + 1];
    assert_eq!(
        client
            .seal_request(&Request::post("/rpc", oversized.clone()))
            .unwrap_err(),
        ProtocolError::TooLarge("body")
    );
    assert_eq!(client.in_flight(), 0);

    let outgoing = client.seal_request(&Request::post("/rpc", b"{}")).unwrap();
    let HostFrame::Request { id, .. } = host.open_frame(&outgoing.frame).unwrap() else {
        panic!("expected request");
    };
    assert_eq!(
        host.seal_response(&id, &Response::new(200, vec![], oversized))
            .unwrap_err(),
        ProtocolError::TooLarge("body")
    );
    // The request stays in flight and can still be answered.
    let reply = host
        .seal_response(&id, &Response::new(200, vec![], b"ok"))
        .unwrap();
    assert!(matches!(
        client.open_frame(&reply).unwrap(),
        ClientFrame::Response { .. }
    ));
}

#[test]
fn oversized_frames_are_rejected() {
    let (mut host, mut client) = ready_pair();

    // A frame above 20 MiB is rejected before parsing any JSON.
    let huge = " ".repeat(MAX_FRAME_BYTES + 1);
    assert_eq!(
        host.open_frame(&huge).unwrap_err(),
        ProtocolError::TooLarge("frame")
    );
    assert_eq!(
        client.open_frame(&huge).unwrap_err(),
        ProtocolError::TooLarge("frame")
    );

    // A body within the plaintext limit whose outer frame would exceed 20 MiB
    // is rejected on seal.
    let body = vec![0u8; 14 * 1024 * 1024];
    let error = client
        .seal_request(&Request::post("/rpc", body))
        .unwrap_err();
    assert!(
        matches!(error, ProtocolError::TooLarge(_)),
        "unexpected error: {error:?}"
    );
    assert_eq!(client.in_flight(), 0);
}

#[test]
fn nonces_and_ids_are_unique() {
    let (mut host, mut client) = ready_pair();
    let mut nonces = HashSet::new();
    let mut ids = HashSet::new();
    let mut ciphertexts = HashSet::new();
    for _ in 0..8 {
        let outgoing = client
            .seal_request(&Request::post("/rpc", b"identical body"))
            .unwrap();
        let frame = as_json(&outgoing.frame);
        let nonce = frame["n"].as_str().unwrap().to_string();
        assert_eq!(bytes_of(&nonce).len(), NONCE_BYTES);
        assert!(nonces.insert(nonce));
        assert!(ids.insert(outgoing.id.clone()));
        assert!(is_uuid_v4(&outgoing.id));
        assert!(ciphertexts.insert(frame["b"].as_str().unwrap().to_string()));
        assert!(matches!(
            host.open_frame(&outgoing.frame).unwrap(),
            HostFrame::Request { .. }
        ));
    }

    // Responses also use fresh nonces.
    let first = client.seal_request(&Request::post("/rpc", b"{}")).unwrap();
    let second = client.seal_request(&Request::post("/rpc", b"{}")).unwrap();
    let HostFrame::Request { id: first_id, .. } = host.open_frame(&first.frame).unwrap() else {
        panic!("expected request");
    };
    let HostFrame::Request { id: second_id, .. } = host.open_frame(&second.frame).unwrap() else {
        panic!("expected request");
    };
    let first_reply = host
        .seal_response(&first_id, &Response::new(200, vec![], b"same"))
        .unwrap();
    let second_reply = host
        .seal_response(&second_id, &Response::new(200, vec![], b"same"))
        .unwrap();
    let first_nonce = as_json(&first_reply)["n"].as_str().unwrap().to_string();
    let second_nonce = as_json(&second_reply)["n"].as_str().unwrap().to_string();
    assert_ne!(first_nonce, second_nonce);
    assert_ne!(
        as_json(&first_reply)["b"].as_str().unwrap(),
        as_json(&second_reply)["b"].as_str().unwrap()
    );
}

#[test]
fn duplicate_and_unknown_ids_are_rejected() {
    let (mut host, mut client, outgoing) = sealed_request();
    let HostFrame::Request { id, .. } = host.open_frame(&outgoing.frame).unwrap() else {
        panic!("expected request");
    };
    assert_eq!(id, outgoing.id);
    assert_eq!(
        host.open_frame(&outgoing.frame).unwrap_err(),
        ProtocolError::DuplicateId
    );

    assert_eq!(
        host.seal_response("unknown-id", &Response::new(200, vec![], b"no"))
            .unwrap_err(),
        ProtocolError::UnknownId
    );
    let reply = host
        .seal_response(&id, &Response::new(200, vec![], b"ok"))
        .unwrap();
    assert_eq!(
        host.seal_response(&id, &Response::new(200, vec![], b"ok"))
            .unwrap_err(),
        ProtocolError::UnknownId
    );
    assert!(matches!(
        client.open_frame(&reply).unwrap(),
        ClientFrame::Response { .. }
    ));
    assert_eq!(
        client.open_frame(&reply).unwrap_err(),
        ProtocolError::UnknownId
    );

    // A response for a request this desktop never sent is rejected before
    // touching its ciphertext.
    let keys = HostKeypair::generate();
    let pinned = keys.public_key();
    let (hello, mut client_a) = ClientSession::start(&pinned, MACHINE_ID).unwrap();
    let (welcome, host_a) = HostSession::accept(&keys, MACHINE_ID, &hello).unwrap();
    client_a.open_frame(&welcome).unwrap();
    let (hello_b, mut client_b) = ClientSession::start(&pinned, MACHINE_ID).unwrap();
    let (welcome_b, mut host_b) = HostSession::accept(&keys, MACHINE_ID, &hello_b).unwrap();
    client_b.open_frame(&welcome_b).unwrap();
    let outgoing_b = client_b.seal_request(&Request::post("/rpc", b"b")).unwrap();
    let HostFrame::Request { id: id_b, .. } = host_b.open_frame(&outgoing_b.frame).unwrap() else {
        panic!("expected request");
    };
    let reply_b = host_b
        .seal_response(&id_b, &Response::new(200, vec![], b"b"))
        .unwrap();
    assert_eq!(
        client_a.open_frame(&reply_b).unwrap_err(),
        ProtocolError::UnknownId
    );
    assert_eq!(client_a.in_flight(), 0);
    let _ = host_a.in_flight();
}

#[test]
fn handshake_state_is_enforced() {
    let keys = HostKeypair::generate();
    let pinned = keys.public_key();
    let (hello, mut pending) = ClientSession::start(&pinned, MACHINE_ID).unwrap();

    let response_like = json!({
        "v": 1,
        "type": "res",
        "id": MACHINE_ID,
        "n": b64(&[0u8; 12]),
        "b": b64(&[0u8; 16])
    })
    .to_string();
    let request_like = json!({
        "v": 1,
        "type": "req",
        "id": MACHINE_ID,
        "n": b64(&[0u8; 12]),
        "b": b64(&[0u8; 16])
    })
    .to_string();
    assert_eq!(
        pending.open_frame(&response_like).unwrap_err(),
        ProtocolError::HandshakeRequired
    );
    assert_eq!(
        pending.open_frame(&request_like).unwrap_err(),
        ProtocolError::UnexpectedType("req")
    );

    let (welcome, mut host) = HostSession::accept(&keys, MACHINE_ID, &hello).unwrap();
    assert_eq!(pending.open_frame(&welcome).unwrap(), ClientFrame::Welcome);
    assert_eq!(
        pending.open_frame(&welcome).unwrap_err(),
        ProtocolError::UnexpectedType("welcome")
    );

    // The host rejects handshake frames once the session is established.
    let hello_shape = json!({"v": 1, "type": "hello", "eph": b64(&[0u8; 32])}).to_string();
    assert_eq!(
        host.open_frame(&hello_shape).unwrap_err(),
        ProtocolError::UnexpectedType("hello")
    );
    assert_eq!(
        host.open_frame(&response_like).unwrap_err(),
        ProtocolError::UnexpectedType("res")
    );
    assert_eq!(
        HostSession::accept(&keys, MACHINE_ID, &response_like).unwrap_err(),
        ProtocolError::UnexpectedType("hello")
    );
    assert_eq!(
        HostSession::accept(&keys, MACHINE_ID, &hello_shape).unwrap_err(),
        ProtocolError::Integrity
    );
}

#[test]
fn request_and_response_validation() {
    let (mut host, mut client) = ready_pair();

    assert_eq!(
        client
            .seal_request(&Request::new("", "/rpc", vec![], vec![]))
            .unwrap_err(),
        ProtocolError::Malformed("request method")
    );
    assert_eq!(
        client
            .seal_request(&Request::post("rpc", vec![]))
            .unwrap_err(),
        ProtocolError::Malformed("request path")
    );
    assert_eq!(
        client
            .seal_request(
                &Request::post("/rpc", vec![])
                    .with_headers(vec![("bad name".into(), "value".into())])
            )
            .unwrap_err(),
        ProtocolError::Malformed("header name")
    );
    assert_eq!(
        client
            .seal_request(
                &Request::post("/rpc", vec![])
                    .with_headers(vec![("x-test".into(), "line1\r\nline2".into())])
            )
            .unwrap_err(),
        ProtocolError::Malformed("header value")
    );
    assert_eq!(
        client
            .seal_request(
                &Request::post("/rpc", vec![])
                    .with_headers(vec![("x".into(), "y".into()); MAX_HEADERS + 1])
            )
            .unwrap_err(),
        ProtocolError::TooLarge("headers")
    );

    let outgoing = client.seal_request(&Request::post("/rpc", b"ok")).unwrap();
    let HostFrame::Request { id, .. } = host.open_frame(&outgoing.frame).unwrap() else {
        panic!("expected request");
    };
    assert_eq!(
        host.seal_response(&id, &Response::new(99, vec![], vec![]))
            .unwrap_err(),
        ProtocolError::Malformed("response status")
    );
    assert_eq!(
        host.seal_response(&id, &Response::new(600, vec![], vec![]))
            .unwrap_err(),
        ProtocolError::Malformed("response status")
    );
}

#[test]
fn in_flight_requests_are_bounded() {
    let (_, mut client) = ready_pair();
    for _ in 0..MAX_IN_FLIGHT {
        client.seal_request(&Request::post("/rpc", b"{}")).unwrap();
    }
    assert_eq!(
        client
            .seal_request(&Request::post("/rpc", b"{}"))
            .unwrap_err(),
        ProtocolError::TooManyInFlight
    );
}

#[test]
fn encrypted_frames_do_not_leak_plaintext() {
    let (mut host, mut client) = ready_pair();
    let outgoing = client
        .seal_request(&Request::post(
            "/rpc",
            b"super-secret-body-marker-1234567890",
        ))
        .unwrap();
    assert!(!outgoing.frame.contains("/rpc"));
    assert!(!outgoing.frame.contains("super-secret-body-marker"));
    assert!(!outgoing.frame.contains("POST"));

    let HostFrame::Request { id, request } = host.open_frame(&outgoing.frame).unwrap() else {
        panic!("expected request");
    };
    assert_eq!(request.path, "/rpc");
    assert_eq!(request.body, b"super-secret-body-marker-1234567890");
    let reply = host
        .seal_response(
            &id,
            &Response::new(200, vec![], b"another-secret-body-marker"),
        )
        .unwrap();
    assert!(!reply.contains("another-secret-body-marker"));
    assert!(!reply.contains("200"));
    let ClientFrame::Response { response, .. } = client.open_frame(&reply).unwrap() else {
        panic!("expected response");
    };
    assert_eq!(response.body, b"another-secret-body-marker");
}

#[test]
fn debug_output_does_not_print_bodies() {
    let request = Request::post("/rpc", b"do-not-print-this-body");
    assert!(!format!("{request:?}").contains("do-not-print-this-body"));
    let response = Response::new(200, vec![], b"do-not-print-this-body");
    assert!(!format!("{response:?}").contains("do-not-print-this-body"));
}
