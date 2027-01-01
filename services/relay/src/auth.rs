//! Zitadel access-token verification (RS256 / ES256) against the issuer's
//! OIDC discovery document and JWKS, with a small cache that refetches when a
//! token arrives with an unknown `kid`.
use async_trait::async_trait;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use jsonwebtoken::jwk::{AlgorithmParameters, EllipticCurve, Jwk, JwkSet};
use jsonwebtoken::{decode, decode_header, Algorithm, DecodingKey, Validation};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::io::Read;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

/// Largest accepted access token (bytes). Real tokens are well under 8 KiB.
const MAX_TOKEN_BYTES: usize = 16 * 1024;
/// Largest accepted discovery or JWKS response (bytes).
const MAX_JWKS_RESPONSE_BYTES: usize = 1024 * 1024;
/// Clock skew allowed for `exp` and `nbf`.
const CLOCK_SKEW_SECONDS: u64 = 30;

/// The authenticated user extracted from a verified access token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct User {
    pub sub: String,
    pub email: Option<String>,
    pub name: Option<String>,
    pub picture: Option<String>,
}

/// Why an access token was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthError {
    /// The token is missing a required claim, expired, not yet valid, signed by
    /// an unknown key, signed for another client or malformed.
    Invalid(&'static str),
    /// The issuer's discovery/JWKS could not be fetched; the client may retry.
    Unavailable,
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(reason) => write!(f, "invalid access token: {reason}"),
            Self::Unavailable => f.write_str("identity provider unavailable"),
        }
    }
}

impl std::error::Error for AuthError {}

/// Verifies bearer tokens and returns the user. Real deployments use
/// [`JwtVerifier`]; tests can plug a deterministic fake.
#[async_trait]
pub trait TokenVerifier: Send + Sync + 'static {
    async fn verify_user(&self, token: &str) -> Result<User, AuthError>;
}

/// Settings for [`JwtVerifier`].
#[derive(Debug, Clone)]
pub struct VerifierConfig {
    pub issuer: String,
    pub client_id: String,
    /// Optional API audience accepted in addition to the desktop client id.
    pub audience: Option<String>,
    /// Override the discovery URL (defaults to
    /// `{issuer}/.well-known/openid-configuration`).
    pub discovery_url: Option<String>,
    /// Skip discovery and fetch this JWKS URL directly.
    pub jwks_url: Option<String>,
    /// How long a fetched JWKS is trusted before refetching.
    pub cache_ttl: Duration,
    /// Timeout for discovery and JWKS HTTP requests.
    pub http_timeout: Duration,
}

impl VerifierConfig {
    pub fn new(issuer: impl Into<String>, client_id: impl Into<String>) -> Self {
        Self {
            issuer: issuer.into(),
            client_id: client_id.into(),
            audience: None,
            discovery_url: None,
            jwks_url: None,
            cache_ttl: Duration::from_secs(300),
            http_timeout: Duration::from_secs(10),
        }
    }

    pub fn with_audience(mut self, audience: Option<String>) -> Self {
        self.audience = audience;
        self
    }

    pub fn with_discovery_url(mut self, url: Option<String>) -> Self {
        self.discovery_url = url;
        self
    }

    pub fn with_jwks_url(mut self, url: Option<String>) -> Self {
        self.jwks_url = url;
        self
    }

    pub fn with_cache_ttl(mut self, ttl: Duration) -> Self {
        self.cache_ttl = ttl;
        self
    }
}

struct CachedJwks {
    fetched_at: Instant,
    jwks_uri: String,
    keys: Vec<Jwk>,
}

/// OIDC access-token verifier with a cached, kid-indexed JWKS.
pub struct JwtVerifier {
    config: VerifierConfig,
    agent: ureq::Agent,
    cache: Mutex<Option<CachedJwks>>,
}

impl JwtVerifier {
    pub fn new(config: VerifierConfig) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout(config.http_timeout)
            .build();
        Self {
            config,
            agent,
            cache: Mutex::new(None),
        }
    }

    pub fn config(&self) -> &VerifierConfig {
        &self.config
    }

    /// Returns the signing key for `kid`, using the cache while it is fresh
    /// and refetching once for an unknown key or an expired cache.
    ///
    /// The cache lock is held across the fetch so a burst of tokens with the
    /// same new `kid` triggers a single JWKS request.
    async fn key_for(&self, kid: &str) -> Result<Jwk, AuthError> {
        let mut cache = self.cache.lock().await;
        if let Some(cached) = cache.as_ref() {
            if cached.fetched_at.elapsed() < self.config.cache_ttl {
                if let Some(key) = find_key(&cached.keys, kid) {
                    return Ok(key.clone());
                }
            }
        }
        let known_uri = cache.as_ref().map(|cached| cached.jwks_uri.clone());
        let (jwks_uri, keys) = self.fetch_jwks(known_uri).await?;
        let key = find_key(&keys, kid).cloned();
        *cache = Some(CachedJwks {
            fetched_at: Instant::now(),
            jwks_uri,
            keys,
        });
        key.ok_or(AuthError::Invalid("unknown signing key"))
    }

    async fn fetch_jwks(&self, known_uri: Option<String>) -> Result<(String, Vec<Jwk>), AuthError> {
        // The jwks_uri from discovery is reused between refetches; discovery
        // itself is only contacted when there is no known URI (or an override
        // is configured).
        let uri = match self.config.jwks_url.clone().or(known_uri) {
            Some(uri) => uri,
            None => {
                let config = self.config.clone();
                let agent = self.agent.clone();
                tokio::task::spawn_blocking(move || discover(&agent, &config))
                    .await
                    .map_err(|_| AuthError::Unavailable)??
            }
        };
        let agent = self.agent.clone();
        let uri_for_fetch = uri.clone();
        let keys = tokio::task::spawn_blocking(move || fetch_keys(&agent, &uri_for_fetch))
            .await
            .map_err(|_| AuthError::Unavailable)??;
        Ok((uri, keys))
    }
}

#[async_trait]
impl TokenVerifier for JwtVerifier {
    async fn verify_user(&self, token: &str) -> Result<User, AuthError> {
        if token.is_empty() || token.len() > MAX_TOKEN_BYTES {
            return Err(AuthError::Invalid("token length"));
        }
        let header = decode_header(token).map_err(|_| AuthError::Invalid("malformed token"))?;
        let algorithm = match header.alg {
            Algorithm::RS256 | Algorithm::ES256 => header.alg,
            _ => return Err(AuthError::Invalid("unsupported algorithm")),
        };
        let kid = header
            .kid
            .as_deref()
            .filter(|kid| !kid.is_empty() && kid.len() <= 256)
            .ok_or(AuthError::Invalid("missing key id"))?;
        let key = self.key_for(kid).await?;
        ensure_key_matches(algorithm, &key)?;
        let decoding =
            DecodingKey::from_jwk(&key).map_err(|_| AuthError::Invalid("invalid signing key"))?;

        let mut validation = Validation::new(algorithm);
        validation.set_issuer(&[self.config.issuer.as_str()]);
        validation.set_required_spec_claims(&["exp", "iss", "sub"]);
        // Audience rules are checked below: the token must target the desktop
        // client (via `aud` or `azp`) or the configured API audience.
        validation.validate_aud = false;
        validation.validate_nbf = true;
        validation.leeway = CLOCK_SKEW_SECONDS;

        let decoded = decode::<Claims>(token, &decoding, &validation)
            .map_err(|_| AuthError::Invalid("signature or claims"))?;
        let claims = decoded.claims;
        if !self.client_allowed(&claims) {
            return Err(AuthError::Invalid("unexpected audience"));
        }
        if claims.sub.trim().is_empty() {
            return Err(AuthError::Invalid("missing subject"));
        }
        Ok(User {
            sub: claims.sub,
            email: claims.email,
            name: claims.name,
            picture: claims.picture,
        })
    }
}

impl JwtVerifier {
    fn client_allowed(&self, claims: &Claims) -> bool {
        if claims.azp.as_deref() == Some(self.config.client_id.as_str()) {
            return true;
        }
        if audience_contains(claims.aud.as_ref(), &self.config.client_id) {
            return true;
        }
        self.config
            .audience
            .as_deref()
            .is_some_and(|audience| audience_contains(claims.aud.as_ref(), audience))
    }
}

#[derive(Debug, Deserialize)]
struct Claims {
    sub: String,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    picture: Option<String>,
    #[serde(default)]
    azp: Option<String>,
    #[serde(default)]
    aud: Option<Audience>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Audience {
    One(String),
    Many(Vec<String>),
}

fn audience_contains(audience: Option<&Audience>, expected: &str) -> bool {
    match audience {
        Some(Audience::One(single)) => single == expected,
        Some(Audience::Many(many)) => many.iter().any(|value| value == expected),
        None => false,
    }
}

fn find_key<'a>(keys: &'a [Jwk], kid: &str) -> Option<&'a Jwk> {
    keys.iter()
        .find(|jwk| jwk.common.key_id.as_deref() == Some(kid))
}

/// Only keys whose type and curve match the token's algorithm are accepted.
fn ensure_key_matches(algorithm: Algorithm, jwk: &Jwk) -> Result<(), AuthError> {
    let matches = match (algorithm, &jwk.algorithm) {
        (Algorithm::RS256, AlgorithmParameters::RSA(params)) => {
            !params.n.is_empty() && !params.e.is_empty()
        }
        (Algorithm::ES256, AlgorithmParameters::EllipticCurve(params)) => {
            params.curve == EllipticCurve::P256
                && is_base64url_len(&params.x, 32)
                && is_base64url_len(&params.y, 32)
        }
        _ => false,
    };
    if matches {
        Ok(())
    } else {
        Err(AuthError::Invalid("signing key does not match algorithm"))
    }
}

fn is_base64url_len(text: &str, expected: usize) -> bool {
    URL_SAFE_NO_PAD
        .decode(text.as_bytes())
        .is_ok_and(|bytes| bytes.len() == expected)
}

#[derive(Deserialize)]
struct DiscoveryDocument {
    #[serde(default)]
    issuer: Option<String>,
    jwks_uri: String,
}

/// Fetches the discovery document and returns its `jwks_uri` (validating the
/// advertised issuer when present).
fn discover(agent: &ureq::Agent, config: &VerifierConfig) -> Result<String, AuthError> {
    let url = config.discovery_url.clone().unwrap_or_else(|| {
        format!(
            "{}/.well-known/openid-configuration",
            config.issuer.trim_end_matches('/')
        )
    });
    let document: DiscoveryDocument = get_json(agent, &url)?;
    if let Some(issuer) = document.issuer.as_deref() {
        if issuer != config.issuer {
            log::warn!("OIDC discovery issuer does not match OIDC_ISSUER");
            return Err(AuthError::Unavailable);
        }
    }
    if document.jwks_uri.is_empty() {
        return Err(AuthError::Unavailable);
    }
    Ok(document.jwks_uri)
}

fn fetch_keys(agent: &ureq::Agent, jwks_uri: &str) -> Result<Vec<Jwk>, AuthError> {
    let set: JwkSet = get_json(agent, jwks_uri)?;
    Ok(set.keys)
}

fn get_json<T: DeserializeOwned>(agent: &ureq::Agent, url: &str) -> Result<T, AuthError> {
    let response = agent.get(url).call().map_err(|error| {
        log::warn!("OIDC request to {url} failed: {error}");
        AuthError::Unavailable
    })?;
    let mut body = Vec::new();
    response
        .into_reader()
        .take((MAX_JWKS_RESPONSE_BYTES + 1) as u64)
        .read_to_end(&mut body)
        .map_err(|_| AuthError::Unavailable)?;
    if body.len() > MAX_JWKS_RESPONSE_BYTES {
        log::warn!("OIDC response from {url} is too large");
        return Err(AuthError::Unavailable);
    }
    serde_json::from_slice(&body).map_err(|_| {
        log::warn!("OIDC response from {url} is not the expected JSON");
        AuthError::Unavailable
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;
    use axum::response::{IntoResponse, Response};
    use axum::routing::get;
    use axum::{Json, Router};
    use p256::ecdsa::signature::Signer;
    use p256::ecdsa::{Signature, SigningKey};
    use serde_json::{json, Value};
    use std::net::SocketAddr;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;

    const ISSUER: &str = "https://auth.example.test";
    const CLIENT_ID: &str = "native-code-desktop";

    fn b64(bytes: &[u8]) -> String {
        URL_SAFE_NO_PAD.encode(bytes)
    }

    struct TestKey {
        signing: SigningKey,
        x: Vec<u8>,
        y: Vec<u8>,
    }

    impl TestKey {
        fn from_seed(seed: u8) -> Self {
            let signing = SigningKey::from_slice(&[seed; 32]).unwrap();
            let point = signing.verifying_key().to_sec1_point(false);
            let bytes = point.as_bytes();
            assert_eq!(bytes.len(), 65);
            assert_eq!(bytes[0], 0x04);
            Self {
                signing,
                x: bytes[1..33].to_vec(),
                y: bytes[33..65].to_vec(),
            }
        }

        fn jwk(&self, kid: &str) -> Value {
            json!({
                "kty": "EC",
                "crv": "P-256",
                "kid": kid,
                "use": "sig",
                "alg": "ES256",
                "x": b64(&self.x),
                "y": b64(&self.y)
            })
        }
    }

    struct IssuerServer {
        addr: SocketAddr,
        discovery_hits: Arc<AtomicUsize>,
        jwks_hits: Arc<AtomicUsize>,
        keys: Arc<std::sync::Mutex<Vec<Value>>>,
        fail_jwks: Arc<AtomicBool>,
        _task: tokio::task::JoinHandle<()>,
    }

    impl IssuerServer {
        async fn start(keys: Vec<Value>) -> Self {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let discovery_hits = Arc::new(AtomicUsize::new(0));
            let jwks_hits = Arc::new(AtomicUsize::new(0));
            let keys_state = Arc::new(std::sync::Mutex::new(keys));
            let fail_jwks = Arc::new(AtomicBool::new(false));

            let discovery = {
                let hits = discovery_hits.clone();
                let jwks_uri = format!("http://{addr}/jwks.json");
                move || {
                    let hits = hits.clone();
                    let jwks_uri = jwks_uri.clone();
                    async move {
                        hits.fetch_add(1, Ordering::SeqCst);
                        Json(json!({"issuer": ISSUER, "jwks_uri": jwks_uri}))
                    }
                }
            };
            let jwks = {
                let keys = keys_state.clone();
                let hits = jwks_hits.clone();
                let fail = fail_jwks.clone();
                move || {
                    let keys = keys.clone();
                    let hits = hits.clone();
                    let fail = fail.clone();
                    async move {
                        let body: Response = if fail.load(Ordering::SeqCst) {
                            (StatusCode::INTERNAL_SERVER_ERROR, "unavailable").into_response()
                        } else {
                            let keys = keys.lock().unwrap_or_else(|e| e.into_inner()).clone();
                            Json(json!({"keys": keys})).into_response()
                        };
                        hits.fetch_add(1, Ordering::SeqCst);
                        body
                    }
                }
            };
            let app = Router::new()
                .route("/.well-known/openid-configuration", get(discovery))
                .route("/jwks.json", get(jwks));
            let task = tokio::spawn(async move {
                let _ = axum::serve(listener, app).await;
            });
            Self {
                addr,
                discovery_hits,
                jwks_hits,
                keys: keys_state,
                fail_jwks,
                _task: task,
            }
        }

        fn verifier(&self, audience: Option<&str>) -> JwtVerifier {
            let config = VerifierConfig::new(ISSUER, CLIENT_ID)
                .with_audience(audience.map(str::to_string))
                .with_discovery_url(Some(format!(
                    "http://{}/.well-known/openid-configuration",
                    self.addr
                )));
            JwtVerifier::new(config)
        }

        fn rotate(&self, keys: Vec<Value>) {
            *self.keys.lock().unwrap_or_else(|e| e.into_inner()) = keys;
        }
    }

    fn claims(audience: Value, azp: Option<&str>) -> Value {
        let now = chrono::Utc::now().timestamp();
        let mut claims = json!({
            "iss": ISSUER,
            "sub": "user-123",
            "aud": audience,
            "exp": now + 300,
            "iat": now - 5,
            "nbf": now - 5,
            "email": "ada@example.test",
            "name": "Ada Lovelace",
            "picture": "https://auth.example.test/pictures/ada"
        });
        if let Some(azp) = azp {
            claims["azp"] = json!(azp);
        }
        claims
    }

    fn token_with_header(key: &TestKey, header: &Value, claims: &Value) -> String {
        let header_part = b64(&serde_json::to_vec(header).unwrap());
        let claims_part = b64(&serde_json::to_vec(claims).unwrap());
        let input = format!("{header_part}.{claims_part}");
        let signature: Signature = key.signing.sign(input.as_bytes());
        format!("{input}.{}", b64(signature.to_bytes().as_slice()))
    }

    fn token(key: &TestKey, kid: &str, claims: &Value) -> String {
        token_with_header(
            key,
            &json!({"alg": "ES256", "kid": kid, "typ": "JWT"}),
            claims,
        )
    }

    #[tokio::test]
    async fn valid_token_returns_user_and_caches_jwks() {
        let key = TestKey::from_seed(7);
        let server = IssuerServer::start(vec![key.jwk("key-1")]).await;
        let verifier = server.verifier(None);
        let token = token(&key, "key-1", &claims(json!(CLIENT_ID), None));
        let user = verifier.verify_user(&token).await.unwrap();
        assert_eq!(
            user,
            User {
                sub: "user-123".into(),
                email: Some("ada@example.test".into()),
                name: Some("Ada Lovelace".into()),
                picture: Some("https://auth.example.test/pictures/ada".into()),
            }
        );
        // A second token with the same kid uses the cached JWKS.
        verifier.verify_user(&token).await.unwrap();
        assert_eq!(server.discovery_hits.load(Ordering::SeqCst), 1);
        assert_eq!(server.jwks_hits.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn accepts_client_audience_azp_and_configured_audience() {
        let key = TestKey::from_seed(8);
        let server = IssuerServer::start(vec![key.jwk("key-1")]).await;
        let verifier = server.verifier(Some("nativecode-api"));

        // aud as a single string equal to the client id.
        verifier
            .verify_user(&token(&key, "key-1", &claims(json!(CLIENT_ID), None)))
            .await
            .unwrap();
        // aud as a list containing the client id.
        verifier
            .verify_user(&token(
                &key,
                "key-1",
                &claims(json!(["other", CLIENT_ID]), None),
            ))
            .await
            .unwrap();
        // azp equal to the client id, even when aud names something else.
        verifier
            .verify_user(&token(
                &key,
                "key-1",
                &claims(json!("other"), Some(CLIENT_ID)),
            ))
            .await
            .unwrap();
        // aud contains the configured OIDC_AUDIENCE.
        verifier
            .verify_user(&token(
                &key,
                "key-1",
                &claims(json!(["nativecode-api"]), None),
            ))
            .await
            .unwrap();
        // Without OIDC_AUDIENCE the API audience is not accepted.
        let strict = server.verifier(None);
        assert_eq!(
            strict
                .verify_user(&token(
                    &key,
                    "key-1",
                    &claims(json!("nativecode-api"), None)
                ))
                .await
                .unwrap_err(),
            AuthError::Invalid("unexpected audience")
        );
        // No audience, no azp: rejected.
        assert!(verifier
            .verify_user(&token(&key, "key-1", &claims(json!("other"), Some("else"))))
            .await
            .is_err());
    }

    #[tokio::test]
    async fn rejects_expired_not_yet_valid_and_wrong_issuer_tokens() {
        let key = TestKey::from_seed(9);
        let server = IssuerServer::start(vec![key.jwk("key-1")]).await;
        let verifier = server.verifier(None);
        let now = chrono::Utc::now().timestamp();

        let mut expired = claims(json!(CLIENT_ID), None);
        expired["exp"] = json!(now - 3600);
        assert_eq!(
            verifier
                .verify_user(&token(&key, "key-1", &expired))
                .await
                .unwrap_err(),
            AuthError::Invalid("signature or claims")
        );

        let mut not_yet_valid = claims(json!(CLIENT_ID), None);
        not_yet_valid["nbf"] = json!(now + 3600);
        assert!(verifier
            .verify_user(&token(&key, "key-1", &not_yet_valid))
            .await
            .is_err());

        let mut wrong_issuer = claims(json!(CLIENT_ID), None);
        wrong_issuer["iss"] = json!("https://evil.example.test");
        assert!(verifier
            .verify_user(&token(&key, "key-1", &wrong_issuer))
            .await
            .is_err());

        let mut no_exp = claims(json!(CLIENT_ID), None);
        no_exp.as_object_mut().unwrap().remove("exp");
        assert!(verifier
            .verify_user(&token(&key, "key-1", &no_exp))
            .await
            .is_err());

        let mut empty_sub = claims(json!(CLIENT_ID), None);
        empty_sub["sub"] = json!("");
        assert_eq!(
            verifier
                .verify_user(&token(&key, "key-1", &empty_sub))
                .await
                .unwrap_err(),
            AuthError::Invalid("missing subject")
        );
    }

    #[tokio::test]
    async fn rejects_bad_signature_and_wrong_keys() {
        let key = TestKey::from_seed(10);
        let other = TestKey::from_seed(11);
        let server = IssuerServer::start(vec![key.jwk("key-1")]).await;
        let verifier = server.verifier(None);
        let claims = claims(json!(CLIENT_ID), None);

        // Signed by another key, but claims the published kid.
        assert_eq!(
            verifier
                .verify_user(&token(&other, "key-1", &claims))
                .await
                .unwrap_err(),
            AuthError::Invalid("signature or claims")
        );

        // Tampered signature bytes.
        let valid = token(&key, "key-1", &claims);
        let mut parts = valid.split('.').map(str::to_string).collect::<Vec<_>>();
        let mut signature = URL_SAFE_NO_PAD.decode(parts[2].as_bytes()).unwrap();
        signature[0] ^= 0x01;
        parts[2] = b64(&signature);
        assert_eq!(
            verifier.verify_user(&parts.join(".")).await.unwrap_err(),
            AuthError::Invalid("signature or claims")
        );

        // Tampered payload (claims changed after signing).
        let mut tampered = valid.split('.').map(str::to_string).collect::<Vec<_>>();
        let mut payload = URL_SAFE_NO_PAD.decode(tampered[1].as_bytes()).unwrap();
        payload.extend_from_slice(b" ");
        tampered[1] = b64(&payload);
        assert!(verifier.verify_user(&tampered.join(".")).await.is_err());
    }

    #[tokio::test]
    async fn rejects_unsupported_algorithm_missing_kid_and_malformed_tokens() {
        let key = TestKey::from_seed(12);
        let server = IssuerServer::start(vec![key.jwk("key-1")]).await;
        let verifier = server.verifier(None);
        let claims = claims(json!(CLIENT_ID), None);

        let hs256 = token_with_header(&key, &json!({"alg": "HS256", "kid": "key-1"}), &claims);
        assert_eq!(
            verifier.verify_user(&hs256).await.unwrap_err(),
            AuthError::Invalid("unsupported algorithm")
        );

        let no_kid = token_with_header(&key, &json!({"alg": "ES256"}), &claims);
        assert_eq!(
            verifier.verify_user(&no_kid).await.unwrap_err(),
            AuthError::Invalid("missing key id")
        );

        for malformed in [
            "",
            "not-a-jwt",
            "a.b",
            "a.b.c.d",
            &"x".repeat(MAX_TOKEN_BYTES + 1),
        ] {
            assert!(matches!(
                verifier.verify_user(malformed).await.unwrap_err(),
                AuthError::Invalid(_)
            ));
        }
        // None of those reached the JWKS endpoint.
        assert_eq!(server.jwks_hits.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn refetches_jwks_on_unknown_kid_and_rotation() {
        let first = TestKey::from_seed(13);
        let second = TestKey::from_seed(14);
        let third = TestKey::from_seed(15);
        let server = IssuerServer::start(vec![first.jwk("key-1")]).await;
        let verifier = server.verifier(None);

        verifier
            .verify_user(&token(&first, "key-1", &claims(json!(CLIENT_ID), None)))
            .await
            .unwrap();
        assert_eq!(server.discovery_hits.load(Ordering::SeqCst), 1);
        assert_eq!(server.jwks_hits.load(Ordering::SeqCst), 1);

        // IdP rotates to a new kid; the unknown kid triggers one refetch and
        // discovery is not contacted again.
        server.rotate(vec![first.jwk("key-1"), second.jwk("key-2")]);
        verifier
            .verify_user(&token(&second, "key-2", &claims(json!(CLIENT_ID), None)))
            .await
            .unwrap();
        assert_eq!(server.discovery_hits.load(Ordering::SeqCst), 1);
        assert_eq!(server.jwks_hits.load(Ordering::SeqCst), 2);

        // A kid that is nowhere to be found is rejected after one refetch.
        assert_eq!(
            verifier
                .verify_user(&token(
                    &third,
                    "key-missing",
                    &claims(json!(CLIENT_ID), None)
                ))
                .await
                .unwrap_err(),
            AuthError::Invalid("unknown signing key")
        );
        assert_eq!(server.jwks_hits.load(Ordering::SeqCst), 3);

        // If the JWKS endpoint fails during a refetch, the error is
        // `Unavailable` and the previous cache keeps serving known keys.
        server.fail_jwks.store(true, Ordering::SeqCst);
        assert_eq!(
            verifier
                .verify_user(&token(&third, "key-3", &claims(json!(CLIENT_ID), None)))
                .await
                .unwrap_err(),
            AuthError::Unavailable
        );
        verifier
            .verify_user(&token(&second, "key-2", &claims(json!(CLIENT_ID), None)))
            .await
            .unwrap();

        // Once the endpoint recovers, the new key is fetched.
        server.fail_jwks.store(false, Ordering::SeqCst);
        server.rotate(vec![third.jwk("key-3")]);
        verifier
            .verify_user(&token(&third, "key-3", &claims(json!(CLIENT_ID), None)))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn rejects_ec_key_with_wrong_curve() {
        let key = TestKey::from_seed(16);
        let mut jwk = key.jwk("key-1");
        jwk["crv"] = json!("P-384");
        let server = IssuerServer::start(vec![jwk]).await;
        let verifier = server.verifier(None);
        assert_eq!(
            verifier
                .verify_user(&token(&key, "key-1", &claims(json!(CLIENT_ID), None)))
                .await
                .unwrap_err(),
            AuthError::Invalid("signing key does not match algorithm")
        );
    }

    #[test]
    fn key_matching_requires_rsa_for_rs256_and_p256_for_es256() {
        let rsa: Jwk = serde_json::from_value(json!({
            "kty": "RSA",
            "kid": "rsa",
            "n": "AQAB",
            "e": "AQAB"
        }))
        .unwrap();
        assert!(ensure_key_matches(Algorithm::RS256, &rsa).is_ok());
        assert!(ensure_key_matches(Algorithm::ES256, &rsa).is_err());

        let key = TestKey::from_seed(1);
        let ec: Jwk = serde_json::from_value(key.jwk("ec")).unwrap();
        assert!(ensure_key_matches(Algorithm::ES256, &ec).is_ok());
        assert!(ensure_key_matches(Algorithm::RS256, &ec).is_err());

        let mut empty_exponent = rsa.clone();
        if let AlgorithmParameters::RSA(params) = &mut empty_exponent.algorithm {
            params.e.clear();
        }
        assert!(ensure_key_matches(Algorithm::RS256, &empty_exponent).is_err());
    }

    #[tokio::test]
    async fn discovery_errors_are_unavailable() {
        // A verifier pointed at a closed port cannot fetch discovery.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let config = VerifierConfig::new(ISSUER, CLIENT_ID).with_discovery_url(Some(format!(
            "http://{addr}/.well-known/openid-configuration"
        )));
        let verifier = JwtVerifier::new(config);
        let token = token(
            &TestKey::from_seed(17),
            "key-1",
            &claims(json!(CLIENT_ID), None),
        );
        assert_eq!(
            verifier.verify_user(&token).await.unwrap_err(),
            AuthError::Unavailable
        );
    }
}
