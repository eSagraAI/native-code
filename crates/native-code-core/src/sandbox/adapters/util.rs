//! Helpers shared by the sandbox adapters: JSON access, URL joining and query
//! escaping.
use super::super::types::{ProviderId, SandboxError};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::Value;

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

pub fn b64(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

pub fn unb64(text: &str) -> Result<Vec<u8>, String> {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    STANDARD
        .decode(compact.as_bytes())
        .map_err(|error| error.to_string())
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
    }
}
