use crate::auth::VerifierConfig;
use crate::limits::Limits;
use std::net::SocketAddr;

/// Default listen address inside the container (Traefik terminates TLS).
pub const DEFAULT_BIND_ADDR: &str = "0.0.0.0:8080";
/// Default Zitadel issuer.
pub const DEFAULT_OIDC_ISSUER: &str = "https://auth.nativecode.zeryn.pro";
/// Default public relay URL.
pub const DEFAULT_PUBLIC_URL: &str = "https://relay.nativecode.zeryn.pro";

/// Service configuration read from the environment.
#[derive(Debug, Clone)]
pub struct Config {
    pub bind_addr: SocketAddr,
    pub database_url: String,
    pub oidc_issuer: String,
    pub oidc_client_id: String,
    pub oidc_audience: Option<String>,
    pub public_url: String,
    pub limits: Limits,
}

impl Config {
    /// Reads the configuration from the process environment.
    pub fn from_env() -> Result<Self, String> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    /// Reads the configuration from a lookup function (tests inject values).
    pub fn from_lookup<F>(lookup: F) -> Result<Self, String>
    where
        F: Fn(&str) -> Option<String>,
    {
        let value = |name: &str| {
            lookup(name)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };
        let bind = value("BIND_ADDR").unwrap_or_else(|| DEFAULT_BIND_ADDR.to_string());
        let bind_addr: SocketAddr = bind
            .parse()
            .map_err(|_| format!("BIND_ADDR must be host:port (got {bind:?})"))?;
        let database_url =
            value("DATABASE_URL").ok_or("DATABASE_URL is required (Postgres connection string)")?;
        let oidc_issuer = value("OIDC_ISSUER").unwrap_or_else(|| DEFAULT_OIDC_ISSUER.to_string());
        let oidc_client_id = value("OIDC_CLIENT_ID")
            .ok_or("OIDC_CLIENT_ID is required (desktop public client id)")?;
        let oidc_audience = value("OIDC_AUDIENCE");
        let public_url = value("PUBLIC_URL").unwrap_or_else(|| DEFAULT_PUBLIC_URL.to_string());
        let limits = Limits::from_lookup(&lookup)?;
        Ok(Self {
            bind_addr,
            database_url,
            oidc_issuer,
            oidc_client_id,
            oidc_audience,
            public_url,
            limits,
        })
    }

    /// Configuration for the OIDC access-token verifier.
    pub fn verifier_config(&self) -> VerifierConfig {
        VerifierConfig::new(self.oidc_issuer.clone(), self.oidc_client_id.clone())
            .with_audience(self.oidc_audience.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn lookup(values: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = values
            .iter()
            .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
            .collect();
        move |name| map.get(name).cloned()
    }

    #[test]
    fn defaults_apply_with_required_values_only() {
        let config = Config::from_lookup(lookup(&[
            ("DATABASE_URL", "postgres://relay:secret@db/relay"),
            ("OIDC_CLIENT_ID", "native-code-desktop"),
        ]))
        .unwrap();
        assert_eq!(config.bind_addr.to_string(), DEFAULT_BIND_ADDR);
        assert_eq!(config.oidc_issuer, DEFAULT_OIDC_ISSUER);
        assert_eq!(config.public_url, DEFAULT_PUBLIC_URL);
        assert_eq!(config.oidc_client_id, "native-code-desktop");
        assert!(config.oidc_audience.is_none());
        assert_eq!(config.limits, Limits::default());
    }

    #[test]
    fn overrides_and_validation() {
        let config = Config::from_lookup(lookup(&[
            ("BIND_ADDR", "127.0.0.1:9000"),
            ("DATABASE_URL", "postgres://localhost/relay"),
            ("OIDC_ISSUER", "https://auth.example.test"),
            ("OIDC_CLIENT_ID", "desktop"),
            ("OIDC_AUDIENCE", "native-code"),
            ("PUBLIC_URL", "https://relay.example.test"),
            ("RATE_LIMIT_HTTP_PER_IP", "9"),
            ("MAX_MACHINES_PER_ACCOUNT", "4"),
            ("RATE_LIMIT_FRAMES_PER_SOCKET", "500"),
            ("RATE_LIMIT_FRAMES_PER_ACCOUNT", "1000"),
        ]))
        .unwrap();
        assert_eq!(config.bind_addr.to_string(), "127.0.0.1:9000");
        assert_eq!(config.oidc_audience.as_deref(), Some("native-code"));
        assert_eq!(config.public_url, "https://relay.example.test");
        assert_eq!(config.limits.http_per_ip, 9);
        assert_eq!(config.limits.max_machines_per_account, 4);
        assert_eq!(config.limits.frames_per_socket, 500);
        assert_eq!(config.limits.frames_per_account, 1000);

        assert!(
            Config::from_lookup(lookup(&[("OIDC_CLIENT_ID", "desktop")]))
                .unwrap_err()
                .contains("DATABASE_URL")
        );
        assert!(
            Config::from_lookup(lookup(&[("DATABASE_URL", "postgres://db/relay")]))
                .unwrap_err()
                .contains("OIDC_CLIENT_ID")
        );
        assert!(Config::from_lookup(lookup(&[
            ("BIND_ADDR", "not-an-address"),
            ("DATABASE_URL", "postgres://db/relay"),
            ("OIDC_CLIENT_ID", "desktop"),
        ]))
        .unwrap_err()
        .contains("BIND_ADDR"));
        // Empty values behave like unset ones.
        assert!(Config::from_lookup(lookup(&[
            ("DATABASE_URL", "postgres://db/relay"),
            ("OIDC_CLIENT_ID", "   "),
        ]))
        .unwrap_err()
        .contains("OIDC_CLIENT_ID"));
        let defaults = Config::from_lookup(lookup(&[
            ("DATABASE_URL", "postgres://db/relay"),
            ("OIDC_CLIENT_ID", "desktop"),
            ("OIDC_AUDIENCE", ""),
            ("OIDC_ISSUER", ""),
        ]))
        .unwrap();
        assert_eq!(defaults.oidc_issuer, DEFAULT_OIDC_ISSUER);
        assert!(defaults.oidc_audience.is_none());
        assert!(Config::from_lookup(lookup(&[
            ("DATABASE_URL", "postgres://db/relay"),
            ("OIDC_CLIENT_ID", "desktop"),
            ("RATE_LIMIT_HTTP_PER_IP", "nope"),
        ]))
        .unwrap_err()
        .contains("RATE_LIMIT_HTTP_PER_IP"));
    }
}
