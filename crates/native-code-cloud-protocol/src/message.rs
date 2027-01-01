use crate::error::ProtocolError;
use crate::MAX_PLAINTEXT_BODY;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Maximum number of header pairs in one request or response.
pub const MAX_HEADERS: usize = 128;
/// Maximum combined length of header names and values.
pub const MAX_HEADER_BYTES: usize = 64 * 1024;
/// Maximum length of a request path.
pub const MAX_PATH_BYTES: usize = 4096;
/// Maximum length of a request method.
pub const MAX_METHOD_BYTES: usize = 32;

/// Control frames, unencrypted and only meaningful after the handshake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    /// Liveness probe; the peer should answer with [`Control::Pong`].
    Ping,
    /// Answer to a [`Control::Ping`].
    Pong,
    /// The sender is closing the tunnel gracefully.
    Bye,
}

impl Control {
    /// The exact JSON text frame to send for this control.
    pub const fn frame(self) -> &'static str {
        match self {
            Self::Ping => PING_FRAME,
            Self::Pong => PONG_FRAME,
            Self::Bye => BYE_FRAME,
        }
    }
}

/// `{"v":1,"type":"ping"}`.
pub const PING_FRAME: &str = r#"{"v":1,"type":"ping"}"#;
/// `{"v":1,"type":"pong"}`.
pub const PONG_FRAME: &str = r#"{"v":1,"type":"pong"}"#;
/// `{"v":1,"type":"bye"}`.
pub const BYE_FRAME: &str = r#"{"v":1,"type":"bye"}"#;

/// An app-level request carried inside an encrypted `req` frame.
///
/// Mirrors the host's HTTP JSON RPC surface (`POST /rpc`): the method, path,
/// headers and raw body are forwarded to the host's loopback HTTP server.
#[derive(Clone, PartialEq, Eq)]
pub struct Request {
    /// HTTP method, for example `POST`.
    pub method: String,
    /// Path beginning with `/`, for example `/rpc`.
    pub path: String,
    /// Header name/value pairs.
    pub headers: Vec<(String, String)>,
    /// Raw body bytes, base64url-encoded on the wire.
    pub body: Vec<u8>,
}

impl Request {
    /// Builds a request. Limits are checked when the request is sealed.
    pub fn new(
        method: impl Into<String>,
        path: impl Into<String>,
        headers: Vec<(String, String)>,
        body: impl Into<Vec<u8>>,
    ) -> Self {
        Self {
            method: method.into(),
            path: path.into(),
            headers,
            body: body.into(),
        }
    }

    /// A `POST` request with no headers.
    pub fn post(path: impl Into<String>, body: impl Into<Vec<u8>>) -> Self {
        Self::new("POST", path, Vec::new(), body)
    }

    /// A `GET` request with no headers or body.
    pub fn get(path: impl Into<String>) -> Self {
        Self::new("GET", path, Vec::new(), Vec::new())
    }

    /// Replaces the headers.
    pub fn with_headers(mut self, headers: Vec<(String, String)>) -> Self {
        self.headers = headers;
        self
    }

    pub(crate) fn to_wire(&self) -> Result<WireRequest, ProtocolError> {
        validate_method(&self.method)?;
        validate_path(&self.path)?;
        validate_headers(&self.headers)?;
        check_body(&self.body)?;
        Ok(WireRequest {
            method: self.method.clone(),
            path: self.path.clone(),
            headers: self.headers.clone(),
            body: URL_SAFE_NO_PAD.encode(&self.body),
        })
    }

    pub(crate) fn from_wire(wire: WireRequest) -> Result<Self, ProtocolError> {
        validate_method(&wire.method)?;
        validate_path(&wire.path)?;
        validate_headers(&wire.headers)?;
        let body = decode_body(&wire.body)?;
        Ok(Self {
            method: wire.method,
            path: wire.path,
            headers: wire.headers,
            body,
        })
    }
}

impl fmt::Debug for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Request")
            .field("method", &self.method)
            .field("path", &self.path)
            .field("headers", &self.headers.len())
            .field("body_len", &self.body.len())
            .finish()
    }
}

/// An app-level response carried inside an encrypted `res` frame.
#[derive(Clone, PartialEq, Eq)]
pub struct Response {
    /// HTTP status code in `100..=599`.
    pub status: u16,
    /// Header name/value pairs.
    pub headers: Vec<(String, String)>,
    /// Raw body bytes, base64url-encoded on the wire.
    pub body: Vec<u8>,
}

impl Response {
    /// Builds a response. Limits are checked when the response is sealed.
    pub fn new(status: u16, headers: Vec<(String, String)>, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            headers,
            body: body.into(),
        }
    }

    pub(crate) fn to_wire(&self) -> Result<WireResponse, ProtocolError> {
        if !(100..=599).contains(&self.status) {
            return Err(ProtocolError::Malformed("response status"));
        }
        validate_headers(&self.headers)?;
        check_body(&self.body)?;
        Ok(WireResponse {
            status: self.status,
            headers: self.headers.clone(),
            body: URL_SAFE_NO_PAD.encode(&self.body),
        })
    }

    pub(crate) fn from_wire(wire: WireResponse) -> Result<Self, ProtocolError> {
        if !(100..=599).contains(&wire.status) {
            return Err(ProtocolError::Malformed("response status"));
        }
        validate_headers(&wire.headers)?;
        let body = decode_body(&wire.body)?;
        Ok(Self {
            status: wire.status,
            headers: wire.headers,
            body,
        })
    }
}

impl fmt::Debug for Response {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Response")
            .field("status", &self.status)
            .field("headers", &self.headers.len())
            .field("body_len", &self.body.len())
            .finish()
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireRequest {
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireResponse {
    pub(crate) status: u16,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: String,
}

fn validate_method(method: &str) -> Result<(), ProtocolError> {
    if method.is_empty()
        || method.len() > MAX_METHOD_BYTES
        || !method.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return Err(ProtocolError::Malformed("request method"));
    }
    Ok(())
}

fn validate_path(path: &str) -> Result<(), ProtocolError> {
    if path.is_empty()
        || path.len() > MAX_PATH_BYTES
        || !path.starts_with('/')
        || !path.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return Err(ProtocolError::Malformed("request path"));
    }
    Ok(())
}

fn validate_headers(headers: &[(String, String)]) -> Result<(), ProtocolError> {
    if headers.len() > MAX_HEADERS {
        return Err(ProtocolError::TooLarge("headers"));
    }
    let mut total = 0usize;
    for (name, value) in headers {
        if name.is_empty()
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_graphic() && byte != b':')
        {
            return Err(ProtocolError::Malformed("header name"));
        }
        if value
            .bytes()
            .any(|byte| byte == b'\r' || byte == b'\n' || byte == 0)
        {
            return Err(ProtocolError::Malformed("header value"));
        }
        total += name.len() + value.len();
        if total > MAX_HEADER_BYTES {
            return Err(ProtocolError::TooLarge("headers"));
        }
    }
    Ok(())
}

fn check_body(body: &[u8]) -> Result<(), ProtocolError> {
    if body.len() > MAX_PLAINTEXT_BODY {
        return Err(ProtocolError::TooLarge("body"));
    }
    Ok(())
}

fn decode_body(encoded: &str) -> Result<Vec<u8>, ProtocolError> {
    // Upper bound of the unpadded base64url encoding of MAX_PLAINTEXT_BODY.
    let max_encoded = MAX_PLAINTEXT_BODY.div_ceil(3) * 4;
    if encoded.len() > max_encoded {
        return Err(ProtocolError::TooLarge("body"));
    }
    let body = URL_SAFE_NO_PAD
        .decode(encoded.as_bytes())
        .map_err(|_| ProtocolError::BadBase64("body"))?;
    check_body(&body)?;
    Ok(body)
}
