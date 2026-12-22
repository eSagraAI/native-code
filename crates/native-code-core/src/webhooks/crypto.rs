//! HMAC-SHA256 signing and constant-time verification for incoming webhooks.
//!
//! GitHub-compatible signatures use `X-Hub-Signature-256: sha256=<hex>`. The
//! generic headers accept the same signature under `X-Webhook-Signature` or
//! `X-Webhook-Token` (the token may be the signature or the shared secret
//! itself, compared in constant time). Secrets are never logged.
use sha2::{Digest, Sha256};

const BLOCK: usize = 64;

/// Hex encoding without pulling an extra crate.
pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(DIGITS[(byte >> 4) as usize] as char);
        output.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    output
}

/// Lowercase hex SHA-256 digest, used for body-hash idempotency keys.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// HMAC-SHA256 over `body` with `secret`, as raw bytes.
pub fn hmac_sha256(secret: &[u8], body: &[u8]) -> [u8; 32] {
    let mut key = [0u8; BLOCK];
    if secret.len() > BLOCK {
        let digest = Sha256::digest(secret);
        key[..32].copy_from_slice(&digest);
    } else {
        key[..secret.len()].copy_from_slice(secret);
    }
    let mut ipad = [0x36u8; BLOCK];
    let mut opad = [0x5cu8; BLOCK];
    for index in 0..BLOCK {
        ipad[index] ^= key[index];
        opad[index] ^= key[index];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(body);
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner);
    let mut output = [0u8; 32];
    output.copy_from_slice(&outer.finalize());
    output
}

/// Lowercase hex HMAC-SHA256 over the exact request body bytes.
pub fn hmac_sha256_hex(secret: &str, body: &[u8]) -> String {
    hex(&hmac_sha256(secret.as_bytes(), body))
}

/// `sha256=<hex>` signature header value for `body`.
pub fn sign_body(secret: &str, body: &[u8]) -> String {
    format!("sha256={}", hmac_sha256_hex(secret, body))
}

/// Constant-time byte comparison. A length mismatch fails without reading
/// the contents, which is safe for fixed-length digests and MACs.
pub fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    // `black_box` keeps the loop from being optimized into an early exit.
    let mut index = 0;
    while index < left.len() {
        diff |= std::hint::black_box(left[index]) ^ std::hint::black_box(right[index]);
        index += 1;
    }
    diff == 0
}

/// Constant-time secret comparison for arbitrary lengths: both sides are
/// hashed first so a mismatch never leaks the secret's length or prefix.
pub fn secret_token_eq(candidate: &str, secret: &str) -> bool {
    let left = Sha256::digest(candidate.as_bytes());
    let right = Sha256::digest(secret.as_bytes());
    constant_time_eq(&left, &right)
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim())
}

/// Whether a signature-style header value matches the HMAC of the body.
/// Accepts `sha256=<hex>`, bare `<hex>`, and a `sha256=<hex>` prefix in
/// either case. Constant-time comparison against the expected digest.
fn signature_matches(value: &str, expected_hex: &str) -> bool {
    let value = value.trim();
    let value = value
        .strip_prefix("sha256=")
        .or_else(|| value.strip_prefix("SHA256="))
        .unwrap_or(value);
    constant_time_eq(value.as_bytes(), expected_hex.as_bytes())
}

/// True when any supported signature/token header authenticates `body`.
///
/// Supported:
/// - `X-Hub-Signature-256` (GitHub): `sha256=<hmac hex>`.
/// - `X-Webhook-Signature`: `sha256=<hmac hex>` or `<hmac hex>`.
/// - `X-Webhook-Token`: `<hmac hex>`, `sha256=<hmac hex>`, or the shared
///   secret itself (constant-time compared).
pub fn verify_signature_headers(secret: &str, body: &[u8], headers: &[(String, String)]) -> bool {
    if secret.is_empty() {
        return false;
    }
    let expected = hmac_sha256_hex(secret, body);
    if let Some(value) = header(headers, "x-hub-signature-256") {
        if signature_matches(value, &expected) {
            return true;
        }
    }
    if let Some(value) = header(headers, "x-webhook-signature") {
        if signature_matches(value, &expected) {
            return true;
        }
    }
    if let Some(value) = header(headers, "x-webhook-token") {
        let value = value.trim();
        let stripped = value
            .strip_prefix("sha256=")
            .or_else(|| value.strip_prefix("SHA256="))
            .unwrap_or(value);
        if constant_time_eq(stripped.as_bytes(), expected.as_bytes()) {
            return true;
        }
        // A raw shared token is matched by hashing both sides first, so a
        // mismatch never leaks the secret's length or prefix.
        if secret_token_eq(value, secret) {
            return true;
        }
    }
    false
}

/// Extracts the explicit idempotency key from `X-GitHub-Delivery` or
/// `Idempotency-Key`, if present and sane.
pub fn explicit_delivery_key(headers: &[(String, String)]) -> Option<String> {
    let raw =
        header(headers, "x-github-delivery").or_else(|| header(headers, "idempotency-key"))?;
    let cleaned: String = raw
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | ':' | '/'))
        .take(crate::webhooks::types::MAX_IDEMPOTENCY_KEY)
        .collect();
    (!cleaned.is_empty()).then_some(cleaned)
}

/// The `X-GitHub-Event`/`X-Webhook-Event` annotation stored with deliveries.
pub fn event_header(headers: &[(String, String)]) -> String {
    header(headers, "x-github-event")
        .or_else(|| header(headers, "x-webhook-event"))
        .map(|value| value.chars().take(80).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_matches_known_github_style_vector() {
        // RFC 4231 test case 1 with a 20-byte key, re-expressed as the
        // lowercase hex HMAC-SHA256 GitHub puts after `sha256=`.
        let key = [0x0bu8; 20];
        let data = b"Hi There";
        let expected = "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7";
        assert_eq!(hex(&hmac_sha256(&key, data)), expected);
        assert_eq!(
            sign_body("secret", b"{}"),
            format!("sha256={}", hmac_sha256_hex("secret", b"{}"))
        );
    }

    #[test]
    fn signature_headers_accept_github_generic_and_token_forms_and_reject_bad_ones() {
        let secret = "whsec_test_secret";
        let body = br#"{"event":"deploy"}"#;
        let expected = hmac_sha256_hex(secret, body);
        let headers = |name: &str, value: String| vec![(name.to_string(), value)];

        assert!(verify_signature_headers(
            secret,
            body,
            &headers("X-Hub-Signature-256", format!("sha256={expected}"))
        ));
        assert!(verify_signature_headers(
            secret,
            body,
            &headers("x-webhook-signature", expected.clone())
        ));
        assert!(verify_signature_headers(
            secret,
            body,
            &headers("X-Webhook-Signature", format!("sha256={expected}"))
        ));
        assert!(verify_signature_headers(
            secret,
            body,
            &headers("X-Webhook-Token", expected.clone())
        ));
        assert!(verify_signature_headers(
            secret,
            body,
            &headers("X-Webhook-Token", secret.into())
        ));

        assert!(!verify_signature_headers(
            secret,
            body,
            &headers("X-Hub-Signature-256", format!("sha256={}", "0".repeat(64)))
        ));
        assert!(!verify_signature_headers(
            secret,
            body,
            &headers("X-Webhook-Token", "wrong".into())
        ));
        // Signature of a different body is rejected.
        assert!(!verify_signature_headers(
            secret,
            br#"{"event":"other"}"#,
            &headers("X-Hub-Signature-256", format!("sha256={expected}"))
        ));
        // No signature header at all.
        assert!(!verify_signature_headers(secret, body, &[]));
        assert!(!verify_signature_headers(
            "",
            body,
            &headers("X-Webhook-Token", expected)
        ));
    }

    #[test]
    fn constant_time_comparison_has_no_prefix_match() {
        assert!(constant_time_eq(b"abcdef", b"abcdef"));
        assert!(!constant_time_eq(b"abcdef", b"abcdeg"));
        assert!(!constant_time_eq(b"abcdef", b"abcde"));
        assert!(!constant_time_eq(b"", b"a"));
        assert!(constant_time_eq(b"", b""));
        assert!(secret_token_eq("same-secret", "same-secret"));
        assert!(!secret_token_eq("same-secreT", "same-secret"));
    }

    #[test]
    fn explicit_delivery_keys_are_cleaned_and_bounded() {
        let headers = vec![
            ("X-GitHub-Delivery".into(), "  abc-123_def  ".into()),
            ("Idempotency-Key".into(), "ignored".into()),
        ];
        assert_eq!(
            explicit_delivery_key(&headers).as_deref(),
            Some("abc-123_def")
        );
        let none = vec![("X-GitHub-Delivery".into(), "!!!".into())];
        assert_eq!(explicit_delivery_key(&none), None);
        let long = vec![("Idempotency-Key".into(), "a".repeat(400))];
        assert_eq!(
            explicit_delivery_key(&long).unwrap().len(),
            crate::webhooks::types::MAX_IDEMPOTENCY_KEY
        );
        let events = vec![("X-GitHub-Event".into(), "push".into())];
        assert_eq!(event_header(&events), "push");
    }
}
