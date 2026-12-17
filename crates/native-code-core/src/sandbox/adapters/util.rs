//! Helpers the providers share: JSON access, URL joining, shell quoting and the
//! base64 transfer used by providers without a native write endpoint.
use super::super::types::{ProviderId, SandboxError};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::Value;

/// The largest file a base64-over-exec transfer carries. Beyond this the
/// adapters point at the provider's own upload URL instead.
pub const BASE64_LIMIT: usize = 2 * 1024 * 1024;

pub fn json(provider: ProviderId, bytes: &[u8], what: &str) -> Result<Value, SandboxError> {
    serde_json::from_slice(bytes).map_err(|_| {
        SandboxError::new(
            provider,
            format!("{what} returned a reply Native Code does not understand"),
        )
        .hint(
            "The provider may have changed its API. Check its documentation or update Native Code.",
        )
    })
}

/// Walks nested objects: `text(&value, &["data", "id"])`.
pub fn text(value: &Value, path: &[&str]) -> Option<String> {
    let mut current = value;
    for key in path {
        current = current.get(*key)?;
    }
    match current {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

pub fn number(value: &Value, path: &[&str]) -> Option<i64> {
    let mut current = value;
    for key in path {
        current = current.get(*key)?;
    }
    match current {
        Value::Number(number) => number.as_i64(),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

pub fn boolean(value: &Value, path: &[&str]) -> Option<bool> {
    let mut current = value;
    for key in path {
        current = current.get(*key)?;
    }
    current.as_bool()
}

/// Joins a base URL and a path without doubling slashes.
pub fn join(base: &str, path: &str) -> String {
    format!(
        "{}/{}",
        base.trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

/// Percent-encodes one query value.
pub fn query(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                encoded.push(*byte as char)
            }
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

/// A POSIX single-quoted string.
pub fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

pub fn b64(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

pub fn unb64(text: &str) -> Result<Vec<u8>, String> {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    STANDARD
        .decode(compact.as_bytes())
        .map_err(|error| error.to_string())
}

/// `mkdir -p` plus a base64 decode, for providers whose only write path is a
/// shell. The payload is streamed through `base64 -d`, so no quoting of the
/// file's contents is involved.
pub fn write_command(
    provider: ProviderId,
    path: &str,
    bytes: &[u8],
) -> Result<String, SandboxError> {
    if bytes.len() > BASE64_LIMIT {
        return Err(SandboxError::new(
            provider,
            format!(
                "{} is larger than the {} MiB this provider's write path carries",
                path,
                BASE64_LIMIT / (1024 * 1024)
            ),
        )
        .hint("Use the provider's own upload URL, or write the file from a command inside the sandbox."));
    }
    Ok(format!(
        "mkdir -p -- {} && printf %s {} | base64 -d > {}",
        quote(&parent(path)),
        b64(bytes),
        quote(path)
    ))
}

fn parent(path: &str) -> String {
    match path.rfind('/') {
        Some(0) | None => ".".to_owned(),
        Some(index) => path[..index].to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_access_and_joining_are_forgiving() {
        let value = serde_json::json!({"data":{"id":7,"ok":true}});
        assert_eq!(text(&value, &["data", "id"]).as_deref(), Some("7"));
        assert_eq!(number(&value, &["data", "id"]), Some(7));
        assert_eq!(boolean(&value, &["data", "ok"]), Some(true));
        assert_eq!(text(&value, &["missing"]), None);
        assert_eq!(
            join("https://api.test/v1/", "/sandboxes"),
            "https://api.test/v1/sandboxes"
        );
        assert_eq!(query("a b/c"), "a%20b/c");
        assert_eq!(quote("it's"), r"'it'\''s'");
    }

    #[test]
    fn base64_transfers_round_trip_and_quotes_paths() {
        let bytes = b"hello\nworld";
        let command = write_command(ProviderId::E2b, "/tmp/it's/a.txt", bytes).unwrap();
        assert!(command.contains("mkdir -p -- '/tmp/it'\\''s'"));
        assert!(command.contains(&b64(bytes)));
        assert!(command.contains("base64 -d"));
        assert_eq!(unb64(&b64(bytes)).unwrap(), bytes);
        let too_big = vec![0u8; BASE64_LIMIT + 1];
        assert!(write_command(ProviderId::E2b, "/tmp/big", &too_big).is_err());
    }
}
