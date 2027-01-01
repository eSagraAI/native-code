//! In-memory rate limiting and quotas for the relay HTTP API and WebSockets.
//!
//! Every bucket lives in process memory and expires with its sliding window or
//! bounded backoff: nothing here can permanently ban an IP, a token or an
//! account. Maps are swept lazily and capped so spoofed proxy headers cannot
//! grow memory without bound.
use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::request::Parts;
use axum::http::HeaderMap;
use std::collections::{HashMap, VecDeque};
use std::convert::Infallible;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Maximum number of keys kept per limiter map (evicted when full).
const MAX_ENTRIES: usize = 65_536;

/// Sliding-window and quota configuration. Defaults are documented in
/// `docs/CLOUD.md` and `services/relay/README.md`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Sliding window for every "per minute" limit (default 60 s).
    pub window: Duration,
    /// Overall HTTP requests per IP per window (default 120).
    pub http_per_ip: u32,
    /// `POST`/`DELETE /v1/machines` per account per window (default 30).
    pub machine_mutations_per_account: u32,
    /// Auth failures (401) per IP per window before temporary backoff
    /// (default 20).
    pub auth_failure_threshold: u32,
    /// First temporary auth backoff; repeated triggers double it (default 30 s).
    pub auth_backoff_base: Duration,
    /// Cap for every temporary backoff (default 300 s).
    pub max_backoff: Duration,
    /// `GET /v1/relay/machine` attempts per machine-token hash per window
    /// (default 30), in addition to the per-IP HTTP limit.
    pub machine_token_connects: u32,
    /// Forwarded data frames per socket per window (default 6000).
    pub frames_per_socket: u32,
    /// Forwarded data frames per account per window, across sockets and
    /// reconnects (default 12000).
    pub frames_per_account: u32,
    /// Registered machines allowed per account (default 50).
    pub max_machines_per_account: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            window: Duration::from_secs(60),
            http_per_ip: 120,
            machine_mutations_per_account: 30,
            auth_failure_threshold: 20,
            auth_backoff_base: Duration::from_secs(30),
            max_backoff: Duration::from_secs(300),
            machine_token_connects: 30,
            frames_per_socket: 6000,
            frames_per_account: 12000,
            max_machines_per_account: 50,
        }
    }
}

impl Limits {
    /// Reads `RATE_LIMIT_*` and `MAX_MACHINES_PER_ACCOUNT` overrides.
    pub fn from_lookup<F>(lookup: F) -> Result<Self, String>
    where
        F: Fn(&str) -> Option<String>,
    {
        let raw = |name: &str| {
            lookup(name)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };
        let positive = |name: &str, default: u32| -> Result<u32, String> {
            match raw(name) {
                None => Ok(default),
                Some(text) => match text.parse::<u32>() {
                    Ok(value) if value > 0 => Ok(value),
                    _ => Err(format!("{name} must be a positive integer (got {text:?})")),
                },
            }
        };
        let defaults = Self::default();
        let seconds = |value: u32| Duration::from_secs(u64::from(value));
        Ok(Self {
            window: seconds(positive(
                "RATE_LIMIT_WINDOW_SECONDS",
                defaults.window.as_secs() as u32,
            )?),
            http_per_ip: positive("RATE_LIMIT_HTTP_PER_IP", defaults.http_per_ip)?,
            machine_mutations_per_account: positive(
                "RATE_LIMIT_MACHINE_MUTATIONS_PER_ACCOUNT",
                defaults.machine_mutations_per_account,
            )?,
            auth_failure_threshold: positive(
                "RATE_LIMIT_AUTH_FAILURES",
                defaults.auth_failure_threshold,
            )?,
            auth_backoff_base: seconds(positive(
                "RATE_LIMIT_AUTH_BACKOFF_BASE_SECONDS",
                defaults.auth_backoff_base.as_secs() as u32,
            )?),
            max_backoff: seconds(positive(
                "RATE_LIMIT_MAX_BACKOFF_SECONDS",
                defaults.max_backoff.as_secs() as u32,
            )?),
            machine_token_connects: positive(
                "RATE_LIMIT_MACHINE_TOKEN_CONNECTS",
                defaults.machine_token_connects,
            )?,
            frames_per_socket: positive(
                "RATE_LIMIT_FRAMES_PER_SOCKET",
                defaults.frames_per_socket,
            )?,
            frames_per_account: positive(
                "RATE_LIMIT_FRAMES_PER_ACCOUNT",
                defaults.frames_per_account,
            )?,
            max_machines_per_account: positive(
                "MAX_MACHINES_PER_ACCOUNT",
                defaults.max_machines_per_account as u32,
            )? as usize,
        })
    }
}

/// Per-connection data-frame quota. Combined with [`RateLimits::allow_frame`]
/// the account bucket is shared across sockets and reconnects.
pub struct SocketQuota {
    hits: VecDeque<Instant>,
    limit: u32,
    window: Duration,
}

impl SocketQuota {
    pub fn new(limit: u32, window: Duration) -> Self {
        Self {
            hits: VecDeque::new(),
            limit,
            window,
        }
    }
}

struct Bucket {
    hits: VecDeque<Instant>,
    blocked_until: Option<Instant>,
    /// After a temporary block expires, strikes decay once this instant passes
    /// without a new violation.
    decay_at: Option<Instant>,
    strikes: u32,
}

impl Bucket {
    fn new() -> Self {
        Self {
            hits: VecDeque::new(),
            blocked_until: None,
            decay_at: None,
            strikes: 0,
        }
    }
}

#[derive(Clone, Copy)]
enum BucketMap {
    HttpIp,
    MachineMutations,
    MachineTokens,
}

struct Inner {
    http_ip: HashMap<String, Bucket>,
    machine_mutations: HashMap<String, Bucket>,
    machine_tokens: HashMap<String, Bucket>,
    frames_account: HashMap<String, Bucket>,
    auth_ip: HashMap<String, Bucket>,
    last_sweep: Instant,
}

impl Inner {
    fn new() -> Self {
        Self {
            http_ip: HashMap::new(),
            machine_mutations: HashMap::new(),
            machine_tokens: HashMap::new(),
            frames_account: HashMap::new(),
            auth_ip: HashMap::new(),
            last_sweep: Instant::now(),
        }
    }

    fn map_mut(&mut self, which: BucketMap) -> &mut HashMap<String, Bucket> {
        match which {
            BucketMap::HttpIp => &mut self.http_ip,
            BucketMap::MachineMutations => &mut self.machine_mutations,
            BucketMap::MachineTokens => &mut self.machine_tokens,
        }
    }

    fn sweep_if_needed(&mut self, now: Instant, window: Duration) {
        let cap_reached = self.http_ip.len() >= MAX_ENTRIES
            || self.machine_mutations.len() >= MAX_ENTRIES
            || self.machine_tokens.len() >= MAX_ENTRIES
            || self.frames_account.len() >= MAX_ENTRIES
            || self.auth_ip.len() >= MAX_ENTRIES;
        let interval = window.min(Duration::from_secs(60));
        if !cap_reached && now.saturating_duration_since(self.last_sweep) < interval {
            return;
        }
        self.last_sweep = now;
        for map in [
            &mut self.http_ip,
            &mut self.machine_mutations,
            &mut self.machine_tokens,
            &mut self.frames_account,
            &mut self.auth_ip,
        ] {
            sweep_map(map, now, window);
        }
    }
}

fn sweep_map(map: &mut HashMap<String, Bucket>, now: Instant, window: Duration) {
    map.retain(|_, bucket| {
        prune(&mut bucket.hits, now, window);
        if let Some(until) = bucket.blocked_until {
            if now < until {
                return true;
            }
            bucket.blocked_until = None;
            bucket.decay_at = Some(now + window);
        }
        if bucket.decay_at.is_some_and(|decay| now >= decay) {
            bucket.strikes = 0;
            bucket.decay_at = None;
        }
        !bucket.hits.is_empty() || bucket.decay_at.is_some()
    });
}

fn prune(hits: &mut VecDeque<Instant>, now: Instant, window: Duration) {
    while hits
        .front()
        .is_some_and(|hit| now.saturating_duration_since(*hit) >= window)
    {
        hits.pop_front();
    }
}

fn ensure_room(map: &mut HashMap<String, Bucket>, key: &str) {
    if map.len() >= MAX_ENTRIES && !map.contains_key(key) {
        let victim = map.keys().next().cloned();
        if let Some(victim) = victim {
            map.remove(&victim);
        }
    }
}

fn backoff_after_strike(strikes: u32, first_retry: Duration, max_backoff: Duration) -> Duration {
    let shift = strikes.saturating_sub(1).min(16);
    let factor = 1u32 << shift;
    first_retry
        .saturating_mul(factor)
        .min(max_backoff)
        .max(Duration::from_millis(1))
}

fn grow_backoff(
    bucket: &mut Bucket,
    first_retry: Duration,
    now: Instant,
    max_backoff: Duration,
) -> Duration {
    bucket.strikes = bucket.strikes.saturating_add(1);
    let retry = backoff_after_strike(bucket.strikes, first_retry, max_backoff);
    bucket.blocked_until = Some(now + retry);
    bucket.decay_at = None;
    retry
}

/// Shared in-memory rate limiter and quota state for one relay process.
#[derive(Clone)]
pub struct RateLimits {
    limits: Limits,
    inner: Arc<Mutex<Inner>>,
}

impl RateLimits {
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            inner: Arc::new(Mutex::new(Inner::new())),
        }
    }

    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn check_sliding(&self, which: BucketMap, key: &str, limit: u32) -> Result<(), Duration> {
        let now = Instant::now();
        let window = self.limits.window;
        let max_backoff = self.limits.max_backoff;
        let mut inner = self.lock();
        inner.sweep_if_needed(now, window);
        let map = inner.map_mut(which);
        ensure_room(map, key);
        let bucket = map.entry(key.to_owned()).or_insert_with(Bucket::new);
        prune(&mut bucket.hits, now, window);
        if let Some(until) = bucket.blocked_until {
            if now < until {
                return Err(until - now);
            }
            bucket.blocked_until = None;
            bucket.decay_at = Some(now + window);
        }
        if bucket.decay_at.is_some_and(|decay| now >= decay) {
            bucket.strikes = 0;
            bucket.decay_at = None;
        }
        if bucket.hits.len() >= limit as usize {
            let oldest = bucket.hits.front().copied().unwrap_or(now);
            let free_in = window
                .saturating_sub(now.saturating_duration_since(oldest))
                .max(Duration::from_millis(1));
            return Err(grow_backoff(bucket, free_in, now, max_backoff));
        }
        bucket.hits.push_back(now);
        Ok(())
    }

    /// Overall HTTP limit keyed by resolved client IP.
    pub fn check_http(&self, ip: IpAddr) -> Result<(), Duration> {
        self.check_sliding(BucketMap::HttpIp, &ip.to_string(), self.limits.http_per_ip)
    }

    /// `POST`/`DELETE /v1/machines` limit keyed by account `sub`.
    pub fn check_machine_mutation(&self, owner_sub: &str) -> Result<(), Duration> {
        self.check_sliding(
            BucketMap::MachineMutations,
            owner_sub,
            self.limits.machine_mutations_per_account,
        )
    }

    /// Short-window limit keyed by SHA-256 machine-token hash.
    pub fn check_machine_token(&self, token_hash: &str) -> Result<(), Duration> {
        self.check_sliding(
            BucketMap::MachineTokens,
            token_hash,
            self.limits.machine_token_connects,
        )
    }

    /// Remaining temporary auth block for `ip`, if any.
    pub fn auth_blocked(&self, ip: IpAddr) -> Option<Duration> {
        let key = ip.to_string();
        let now = Instant::now();
        let window = self.limits.window;
        let mut inner = self.lock();
        let bucket = inner.auth_ip.get_mut(&key)?;
        if let Some(until) = bucket.blocked_until {
            if now < until {
                return Some(until - now);
            }
            bucket.blocked_until = None;
            bucket.decay_at = Some(now + window);
        }
        if bucket.decay_at.is_some_and(|decay| now >= decay) {
            bucket.strikes = 0;
            bucket.decay_at = None;
        }
        None
    }

    /// Records an auth failure; returns the temporary backoff when the
    /// threshold is reached.
    pub fn record_auth_failure(&self, ip: IpAddr) -> Option<Duration> {
        let key = ip.to_string();
        let now = Instant::now();
        let window = self.limits.window;
        let threshold = self.limits.auth_failure_threshold.max(1);
        let first_retry = self.limits.auth_backoff_base;
        let max_backoff = self.limits.max_backoff;
        let mut inner = self.lock();
        inner.sweep_if_needed(now, window);
        ensure_room(&mut inner.auth_ip, &key);
        let bucket = inner.auth_ip.entry(key).or_insert_with(Bucket::new);
        prune(&mut bucket.hits, now, window);
        if let Some(until) = bucket.blocked_until {
            if now < until {
                return Some(until - now);
            }
            bucket.blocked_until = None;
            bucket.decay_at = Some(now + window);
        }
        if bucket.decay_at.is_some_and(|decay| now >= decay) {
            bucket.strikes = 0;
            bucket.decay_at = None;
        }
        bucket.hits.push_back(now);
        if bucket.hits.len() as u32 >= threshold {
            bucket.hits.clear();
            return Some(grow_backoff(bucket, first_retry, now, max_backoff));
        }
        None
    }

    /// A successful authentication clears failures and backoff for `ip`.
    pub fn record_auth_success(&self, ip: IpAddr) {
        self.lock().auth_ip.remove(&ip.to_string());
    }

    /// Checks and records one forwarded data frame against both the
    /// per-socket and the per-account quotas.
    pub fn allow_frame(&self, owner_sub: &str, socket: &mut SocketQuota) -> bool {
        let now = Instant::now();
        let window = self.limits.window;
        let account_limit = self.limits.frames_per_account;
        let mut inner = self.lock();
        inner.sweep_if_needed(now, window);
        ensure_room(&mut inner.frames_account, owner_sub);
        let bucket = inner
            .frames_account
            .entry(owner_sub.to_owned())
            .or_insert_with(Bucket::new);
        prune(&mut bucket.hits, now, window);
        prune(&mut socket.hits, now, socket.window);
        if bucket.hits.len() >= account_limit as usize || socket.hits.len() >= socket.limit as usize
        {
            return false;
        }
        bucket.hits.push_back(now);
        socket.hits.push_back(now);
        true
    }
}

/// Client IP extracted from the request, honoring proxy headers only when the
/// TCP peer is loopback/private.
pub struct ClientIp(pub IpAddr);

impl<S> FromRequestParts<S> for ClientIp
where
    S: Send + Sync,
{
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let peer = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|info| info.0.ip());
        Ok(Self(resolve_client_ip(&parts.headers, peer)))
    }
}

/// Resolves the client IP: the TCP peer by default; only a loopback or private
/// peer (Traefik on the internal network) may supply the first valid
/// `X-Forwarded-For` address, or `X-Real-IP` when that header has none.
pub fn resolve_client_ip(headers: &HeaderMap, peer: Option<IpAddr>) -> IpAddr {
    let peer = peer.unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
    if !is_trusted_peer(peer) {
        return peer;
    }
    if let Some(ip) = forwarded_for(headers) {
        return ip;
    }
    if let Some(ip) = first_header_ip(headers, "x-real-ip") {
        return ip;
    }
    peer
}

fn is_trusted_peer(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_trusted_peer(IpAddr::V4(v4));
            }
            v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local()
        }
    }
}

fn forwarded_for(headers: &HeaderMap) -> Option<IpAddr> {
    for value in headers.get_all("x-forwarded-for") {
        let Ok(text) = value.to_str() else {
            continue;
        };
        for part in text.split(',') {
            if let Some(ip) = parse_ip_token(part) {
                return Some(ip);
            }
        }
    }
    None
}

fn first_header_ip(headers: &HeaderMap, name: &str) -> Option<IpAddr> {
    for value in headers.get_all(name) {
        let Ok(text) = value.to_str() else {
            continue;
        };
        if let Some(ip) = parse_ip_token(text) {
            return Some(ip);
        }
    }
    None
}

fn parse_ip_token(raw: &str) -> Option<IpAddr> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if let Ok(ip) = raw.parse::<IpAddr>() {
        return Some(ip);
    }
    if let Ok(addr) = raw.parse::<SocketAddr>() {
        return Some(addr.ip());
    }
    if let Some(inner) = raw.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        if let Ok(ip) = inner.parse::<IpAddr>() {
            return Some(ip);
        }
    }
    None
}

/// Rounds a retry duration up to whole seconds for `Retry-After`.
pub fn retry_after_seconds(retry: Duration) -> u64 {
    retry.as_secs_f64().ceil().max(1.0) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lookup(values: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = values
            .iter()
            .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
            .collect();
        move |name| map.get(name).cloned()
    }

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in pairs {
            headers.append(
                axum::http::HeaderName::from_bytes(name.as_bytes()).unwrap(),
                value.parse().unwrap(),
            );
        }
        headers
    }

    #[test]
    fn defaults_match_the_documented_values() {
        let limits = Limits::default();
        assert_eq!(limits.window, Duration::from_secs(60));
        assert_eq!(limits.http_per_ip, 120);
        assert_eq!(limits.machine_mutations_per_account, 30);
        assert_eq!(limits.auth_failure_threshold, 20);
        assert_eq!(limits.auth_backoff_base, Duration::from_secs(30));
        assert_eq!(limits.max_backoff, Duration::from_secs(300));
        assert_eq!(limits.machine_token_connects, 30);
        assert_eq!(limits.frames_per_socket, 6000);
        assert_eq!(limits.frames_per_account, 12000);
        assert_eq!(limits.max_machines_per_account, 50);
        assert_eq!(Limits::from_lookup(lookup(&[])).unwrap(), limits);
    }

    #[test]
    fn env_overrides_apply_and_invalid_values_are_rejected() {
        let limits = Limits::from_lookup(lookup(&[
            ("RATE_LIMIT_WINDOW_SECONDS", "30"),
            ("RATE_LIMIT_HTTP_PER_IP", "7"),
            ("RATE_LIMIT_MACHINE_MUTATIONS_PER_ACCOUNT", "5"),
            ("RATE_LIMIT_AUTH_FAILURES", "3"),
            ("RATE_LIMIT_AUTH_BACKOFF_BASE_SECONDS", "2"),
            ("RATE_LIMIT_MAX_BACKOFF_SECONDS", "9"),
            ("RATE_LIMIT_MACHINE_TOKEN_CONNECTS", "4"),
            ("RATE_LIMIT_FRAMES_PER_SOCKET", "100"),
            ("RATE_LIMIT_FRAMES_PER_ACCOUNT", "200"),
            ("MAX_MACHINES_PER_ACCOUNT", "8"),
            ("RATE_LIMIT_HTTP_PER_IP_IGNORED", "1"),
        ]))
        .unwrap();
        assert_eq!(limits.window, Duration::from_secs(30));
        assert_eq!(limits.http_per_ip, 7);
        assert_eq!(limits.machine_mutations_per_account, 5);
        assert_eq!(limits.auth_failure_threshold, 3);
        assert_eq!(limits.auth_backoff_base, Duration::from_secs(2));
        assert_eq!(limits.max_backoff, Duration::from_secs(9));
        assert_eq!(limits.machine_token_connects, 4);
        assert_eq!(limits.frames_per_socket, 100);
        assert_eq!(limits.frames_per_account, 200);
        assert_eq!(limits.max_machines_per_account, 8);

        // Empty values behave like unset ones.
        assert_eq!(
            Limits::from_lookup(lookup(&[("RATE_LIMIT_HTTP_PER_IP", "  ")]))
                .unwrap()
                .http_per_ip,
            120
        );
        for (name, value) in [
            ("RATE_LIMIT_HTTP_PER_IP", "0"),
            ("RATE_LIMIT_WINDOW_SECONDS", "abc"),
            ("RATE_LIMIT_FRAMES_PER_SOCKET", "-1"),
            ("MAX_MACHINES_PER_ACCOUNT", "0"),
        ] {
            let error = Limits::from_lookup(lookup(&[(name, value)])).unwrap_err();
            assert!(error.contains(name), "error should name {name}: {error}");
        }
    }

    #[test]
    fn proxy_headers_are_only_honored_from_loopback_or_private_peers() {
        // First valid XFF entry wins; malformed entries are skipped.
        let h = headers(&[("x-forwarded-for", "garbage, 203.0.113.7, 10.0.0.1")]);
        assert_eq!(
            resolve_client_ip(&h, Some(ip("127.0.0.1"))),
            ip("203.0.113.7")
        );
        assert_eq!(
            resolve_client_ip(&h, Some(ip("10.0.0.5"))),
            ip("203.0.113.7")
        );
        assert_eq!(
            resolve_client_ip(&h, Some(ip("192.168.1.10"))),
            ip("203.0.113.7")
        );

        // Public peers ignore forwarding headers entirely.
        assert_eq!(
            resolve_client_ip(&h, Some(ip("198.51.100.20"))),
            ip("198.51.100.20")
        );

        // X-Real-IP is the fallback when XFF has no valid address.
        let fallback = headers(&[
            ("x-forwarded-for", "not-an-ip"),
            ("x-real-ip", "198.51.100.9"),
        ]);
        assert_eq!(
            resolve_client_ip(&fallback, Some(ip("127.0.0.1"))),
            ip("198.51.100.9")
        );

        // Socket/bracketed forms and missing ConnectInfo (direct tests).
        let socket_form = headers(&[("x-forwarded-for", "203.0.113.8:443")]);
        assert_eq!(
            resolve_client_ip(&socket_form, Some(ip("::1"))),
            ip("203.0.113.8")
        );
        let bracketed = headers(&[("x-forwarded-for", "[2001:db8::1]")]);
        assert_eq!(
            resolve_client_ip(&bracketed, Some(ip("::1"))),
            ip("2001:db8::1")
        );
        assert_eq!(resolve_client_ip(&HeaderMap::new(), None), ip("127.0.0.1"));
        assert_eq!(
            resolve_client_ip(&HeaderMap::new(), Some(ip("fe80::1"))),
            ip("fe80::1")
        );
    }

    #[test]
    fn backoff_doubles_and_caps() {
        let base = Duration::from_secs(30);
        let max = Duration::from_secs(300);
        assert_eq!(backoff_after_strike(1, base, max), Duration::from_secs(30));
        assert_eq!(backoff_after_strike(2, base, max), Duration::from_secs(60));
        assert_eq!(backoff_after_strike(3, base, max), Duration::from_secs(120));
        assert_eq!(backoff_after_strike(4, base, max), Duration::from_secs(240));
        assert_eq!(backoff_after_strike(5, base, max), Duration::from_secs(300));
        assert_eq!(
            backoff_after_strike(99, base, max),
            Duration::from_secs(300)
        );
        assert_eq!(retry_after_seconds(Duration::from_millis(1)), 1);
        assert_eq!(retry_after_seconds(Duration::from_secs(60)), 60);
        assert_eq!(retry_after_seconds(Duration::from_millis(1500)), 2);
    }
}
