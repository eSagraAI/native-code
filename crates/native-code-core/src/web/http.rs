//! Bounded HTTP client with SSRF protection.
//!
//! Every URL — initial and each redirect hop — is validated before a
//! connection is attempted, and ureq resolves hostnames through a custom
//! resolver that rejects any non-public address. That closes the classic DNS
//! rebinding gap: the address actually connected to is the one checked.
//! Redirects are followed manually so each `Location` is revalidated and
//! credentials are stripped on cross-host hops. Proxies from the environment
//! are ignored because a proxy would bypass the resolver check.
use std::{
    io::{self, Read},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs},
    time::Duration,
};
use url::Url;

/// Browser-like User-Agent for DuckDuckGo and public pages: DuckDuckGo's HTML
/// endpoint answers with a bot challenge to non-browser agents, and several
/// sites reject unknown agents outright.
pub const BROWSER_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
/// Honest User-Agent for the keyed JSON APIs.
pub fn api_user_agent() -> String {
    format!(
        "NativeCode/{} (+https://github.com/eSagraAI/native-code)",
        env!("CARGO_PKG_VERSION")
    )
}

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
pub const MAX_REDIRECTS: usize = 8;

#[derive(Clone, Debug)]
pub struct HttpReply {
    pub status: u16,
    /// Final URL after redirects.
    pub url: Url,
    pub content_type: String,
    pub body: Vec<u8>,
    pub headers: Vec<(String, String)>,
}

impl HttpReply {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

#[derive(Clone, Debug)]
pub enum HttpError {
    /// Refused by the SSRF policy (private/loopback/link-local/metadata...).
    Blocked(String),
    InvalidUrl(String),
    TooLarge(String),
    TooManyRedirects,
    Transport(String),
}

impl HttpError {
    pub fn message(&self) -> String {
        match self {
            Self::Blocked(message) | Self::InvalidUrl(message) => message.clone(),
            Self::TooLarge(message) => message.clone(),
            Self::TooManyRedirects => "The request exceeded the redirect limit.".into(),
            Self::Transport(message) => message.clone(),
        }
    }
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

/// Which addresses a client may connect to. Production clients always use
/// [`Self::Public`]; only tests against a loopback mock server opt into that
/// exact `SocketAddr`. Every other non-public address stays blocked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetworkPolicy {
    Public,
    AllowExactForTests(SocketAddr),
}

impl NetworkPolicy {
    fn allows(&self, addr: SocketAddr) -> bool {
        is_public_ip(addr.ip()) || *self == Self::AllowExactForTests(addr)
    }
}

#[derive(Clone)]
pub struct HttpClient {
    agent: ureq::Agent,
    policy: NetworkPolicy,
}

impl HttpClient {
    pub fn new(policy: NetworkPolicy) -> Self {
        let resolver = move |netloc: &str| -> io::Result<Vec<SocketAddr>> {
            let addrs: Vec<SocketAddr> = netloc.to_socket_addrs()?.collect();
            if addrs.is_empty() {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("no address for {netloc}"),
                ));
            }
            for addr in &addrs {
                if !policy.allows(*addr) {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        format!("blocked non-public address for {netloc}"),
                    ));
                }
            }
            Ok(addrs)
        };
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(CONNECT_TIMEOUT)
            .timeout_read(REQUEST_TIMEOUT)
            .timeout_write(REQUEST_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .redirects(0)
            .try_proxy_from_env(false)
            .resolver(resolver)
            .build();
        Self { agent, policy }
    }

    /// Validates a public http(s) URL against the client's network policy.
    pub fn validate_url(&self, raw: &str) -> Result<Url, HttpError> {
        validate_url(raw, self.policy)
    }

    /// Sends a bounded request, following redirects manually and revalidating
    /// every hop. Non-2xx statuses are returned as replies so callers can
    /// parse provider error bodies.
    pub fn request(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, String)],
        body: Option<&[u8]>,
        max_bytes: u64,
    ) -> Result<HttpReply, HttpError> {
        let mut current = self.validate_url(url)?;
        let mut method = method.to_ascii_uppercase();
        let mut body = body.map(|bytes| bytes.to_vec());
        let mut headers: Vec<(&str, String)> = headers.to_vec();
        for hop in 0..=MAX_REDIRECTS {
            let response = self.send_once(&method, &current, &headers, body.as_deref())?;
            let status = response.status();
            let redirect = matches!(status, 301 | 302 | 303 | 307 | 308);
            if redirect {
                let Some(location) = response.header("location") else {
                    return Err(HttpError::Transport(format!(
                        "{} returned HTTP {status} without a Location header.",
                        host_of(&current)
                    )));
                };
                if hop == MAX_REDIRECTS {
                    return Err(HttpError::TooManyRedirects);
                }
                let next = current.join(location).map_err(|_| {
                    HttpError::InvalidUrl(format!(
                        "{} returned an invalid redirect URL.",
                        host_of(&current)
                    ))
                })?;
                // Revalidate every redirect target before connecting again.
                let next = validate_url(next.as_str(), self.policy)?;
                if !same_origin(&current, &next) {
                    // Never forward credentials or cookies across origins.
                    headers.retain(|(name, _)| !is_sensitive_header(name));
                }
                if status == 303 || (matches!(status, 301 | 302) && method != "GET") {
                    method = "GET".into();
                    body = None;
                    headers.retain(|(name, _)| !name.eq_ignore_ascii_case("content-type"));
                }
                current = next;
                continue;
            }
            let content_type = response
                .header("content-type")
                .unwrap_or("")
                .to_ascii_lowercase();
            let declared: Option<u64> = response
                .header("content-length")
                .and_then(|value| value.trim().parse().ok());
            if declared.is_some_and(|size| size > max_bytes) {
                return Err(HttpError::TooLarge(format!(
                    "{} exceeded the {} KiB response limit.",
                    host_of(&current),
                    max_bytes / 1024
                )));
            }
            let collected_headers = response
                .headers_names()
                .into_iter()
                .filter_map(|name| response.header(&name).map(|value| (name, value.to_owned())))
                .collect();
            let mut bytes = Vec::new();
            response
                .into_reader()
                .take(max_bytes + 1)
                .read_to_end(&mut bytes)
                .map_err(|error| {
                    HttpError::Transport(format!(
                        "Cannot read the response from {}: {error}",
                        host_of(&current)
                    ))
                })?;
            if bytes.len() as u64 > max_bytes {
                return Err(HttpError::TooLarge(format!(
                    "{} exceeded the {} KiB response limit.",
                    host_of(&current),
                    max_bytes / 1024
                )));
            }
            return Ok(HttpReply {
                status,
                url: current,
                content_type,
                body: bytes,
                headers: collected_headers,
            });
        }
        Err(HttpError::TooManyRedirects)
    }

    pub fn get(
        &self,
        url: &str,
        headers: &[(&str, String)],
        max_bytes: u64,
    ) -> Result<HttpReply, HttpError> {
        self.request("GET", url, headers, None, max_bytes)
    }

    pub fn post(
        &self,
        url: &str,
        headers: &[(&str, String)],
        body: &[u8],
        max_bytes: u64,
    ) -> Result<HttpReply, HttpError> {
        self.request("POST", url, headers, Some(body), max_bytes)
    }

    fn send_once(
        &self,
        method: &str,
        url: &Url,
        headers: &[(&str, String)],
        body: Option<&[u8]>,
    ) -> Result<ureq::Response, HttpError> {
        let mut request = match method {
            "GET" => self.agent.get(url.as_str()),
            "POST" => self.agent.post(url.as_str()),
            "DELETE" => self.agent.delete(url.as_str()),
            other => {
                return Err(HttpError::Transport(format!(
                    "Unsupported HTTP method {other}."
                )));
            }
        };
        let has_user_agent = headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("user-agent"));
        if !has_user_agent {
            request = request.set("User-Agent", &api_user_agent());
        }
        for (name, value) in headers {
            request = request.set(name, value);
        }
        let result = match body {
            Some(bytes) if method == "POST" => request.send_bytes(bytes),
            Some(bytes) => request.send_bytes(bytes),
            None if method == "POST" => request.send_bytes(&[]),
            None => request.call(),
        };
        match result {
            Ok(response) => Ok(response),
            // 4xx/5xx arrive as `Status`; they are normal replies here.
            Err(ureq::Error::Status(_, response)) => Ok(response),
            Err(ureq::Error::Transport(error)) => {
                let detail = error.message().unwrap_or("connection failed");
                let hint = if detail.contains("PermissionDenied")
                    || detail.contains("non-public")
                    || detail.contains("blocked")
                {
                    " Blocked by the network policy (private, loopback or link-local address)."
                } else {
                    ""
                };
                Err(HttpError::Transport(format!(
                    "Cannot reach {}: {detail}.{hint}",
                    host_of(url)
                )))
            }
        }
    }
}

fn is_sensitive_header(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == "authorization"
        || lower == "cookie"
        || lower == "x-api-key"
        || lower == "x-subscription-token"
        || lower == "api-key"
}

fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str() == b.host_str()
        && a.port_or_known_default() == b.port_or_known_default()
}

pub fn host_of(url: &Url) -> String {
    url.host_str()
        .unwrap_or("")
        .trim_start_matches("www.")
        .to_owned()
}

/// Parses and checks URL syntax (http/https, no credentials, host present)
/// without applying any network policy.
pub fn validate_url_syntax(raw: &str) -> Result<Url, HttpError> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(HttpError::InvalidUrl("The URL is empty.".into()));
    }
    if raw.len() > 4096 {
        return Err(HttpError::InvalidUrl(
            "The URL is longer than 4096 characters.".into(),
        ));
    }
    if raw.chars().any(char::is_control) {
        return Err(HttpError::InvalidUrl(
            "The URL contains control characters.".into(),
        ));
    }
    let url = Url::parse(raw).map_err(|_| {
        HttpError::InvalidUrl("The URL is not a valid absolute http(s) URL.".into())
    })?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(HttpError::InvalidUrl(
            "Only http:// and https:// URLs can be fetched.".into(),
        ));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(HttpError::InvalidUrl(
            "URLs with embedded credentials are not allowed.".into(),
        ));
    }
    if url
        .host_str()
        .is_none_or(|host| host.trim_end_matches('.').is_empty())
    {
        return Err(HttpError::InvalidUrl("The URL has no host.".into()));
    }
    Ok(url)
}

/// Parses and checks a URL for the given policy.
pub fn validate_url(raw: &str, policy: NetworkPolicy) -> Result<Url, HttpError> {
    let url = validate_url_syntax(raw)?;
    let host = url.host_str().unwrap_or("");
    let host_lower = host.trim_end_matches('.').to_ascii_lowercase();
    if is_localhost_name(&host_lower) {
        return Err(HttpError::Blocked(format!(
            "Blocked URL: {host} is a local address. The built-in reader never opens loopback, private or link-local hosts."
        )));
    }
    if let Ok(ip) = host_lower
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<IpAddr>()
    {
        if !is_public_ip(ip) {
            let allowed = match policy {
                NetworkPolicy::Public => false,
                NetworkPolicy::AllowExactForTests(addr) => {
                    addr.ip() == ip
                        && Some(addr.port())
                            == url
                                .port_or_known_default()
                                .or(Some(if url.scheme() == "https" { 443 } else { 80 }))
                }
            };
            if !allowed {
                return Err(HttpError::Blocked(format!(
                    "Blocked URL: {ip} is not a public internet address (loopback, private, link-local, metadata or reserved)."
                )));
            }
        }
    }
    Ok(url)
}

fn is_localhost_name(host: &str) -> bool {
    host == "localhost"
        || host.ends_with(".localhost")
        || host == "localhost.localdomain"
        || host.ends_with(".local")
        || host == "metadata.google.internal"
}

/// Whether an IP is a public internet unicast address. Everything loopback,
/// private, link-local (including the 169.254.169.254 metadata endpoint),
/// carrier-grade NAT, multicast, broadcast, documentation, benchmark or
/// otherwise reserved is rejected.
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => is_public_v6(v6),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    if ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
    {
        return false;
    }
    // Carrier-grade NAT (100.64.0.0/10).
    if a == 100 && (64..=127).contains(&b) {
        return false;
    }
    // 0.0.0.0/8 ("this network").
    if a == 0 {
        return false;
    }
    // 192.0.0.0/24 (IETF protocol assignments) and 192.0.2.0/24 (TEST-NET-1).
    if a == 192 && b == 0 && (c == 0 || c == 2) {
        return false;
    }
    // 198.18.0.0/15 (benchmarking).
    if a == 198 && (b == 18 || b == 19) {
        return false;
    }
    // 198.51.100.0/24 and 203.0.113.0/24 (TEST-NET-2/3).
    if (a == 198 && b == 51 && c == 100) || (a == 203 && b == 0 && c == 113) {
        return false;
    }
    // 240.0.0.0/4 reserved, including 255.255.255.255.
    if a >= 240 {
        return false;
    }
    true
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    if ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() {
        return false;
    }
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_v4(v4);
    }
    let segments = ip.segments();
    // Unique local addresses (fc00::/7).
    if segments[0] & 0xfe00 == 0xfc00 {
        return false;
    }
    // Link-local (fe80::/10) and deprecated site-local (fec0::/10).
    if segments[0] & 0xffc0 == 0xfe80 || segments[0] & 0xffc0 == 0xfec0 {
        return false;
    }
    // IPv4-compatible addresses (::a.b.c.d) are deprecated and not public.
    if segments[..6] == [0, 0, 0, 0, 0, 0] {
        return false;
    }
    // 2001:db8::/32 documentation.
    if segments[0] == 0x2001 && segments[1] == 0x0db8 {
        return false;
    }
    // 100::/64 discard-only.
    if segments[..4] == [0x0100, 0, 0, 0] {
        return false;
    }
    true
}

/// Splits a URL host path into a compact label for result sources.
pub fn url_host(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    let host = parsed.host_str()?;
    Some(host.trim_start_matches("www.").to_owned())
}
