//! Account configuration: the self-hosted OIDC identity provider, the desktop
//! public client and the optional relay API base.
//!
//! Defaults point at the project's hosted Zitadel and relay; every value can be
//! overridden with an environment variable so a self-hosted deployment (or a
//! test) can point somewhere else without rebuilding.
use std::time::Duration;

pub const DEFAULT_ISSUER: &str = "https://auth.nativecode.zeryn.pro";
/// Hosted Zitadel desktop public client (PKCE, no secret); override with
/// `NATIVE_CODE_AUTH_CLIENT_ID` for another deployment.
pub const DEFAULT_CLIENT_ID: &str = "406546000908388355";
pub const DEFAULT_API_BASE: &str = "https://relay.nativecode.zeryn.pro";
pub const REDIRECT_HOST: &str = "127.0.0.1";
pub const REDIRECT_PORT: u16 = 17843;
pub const REDIRECT_PATH: &str = "/callback";
pub const SCOPES: &str = "openid profile email offline_access";
/// How long the loopback listener waits for the browser callback.
pub const DEFAULT_SIGN_IN_TIMEOUT: Duration = Duration::from_secs(300);

pub const ENV_ISSUER: &str = "NATIVE_CODE_AUTH_ISSUER";
pub const ENV_CLIENT_ID: &str = "NATIVE_CODE_AUTH_CLIENT_ID";
pub const ENV_API_BASE: &str = "NATIVE_CODE_RELAY_URL";
/// Test/staging override for the loopback callback port.
pub const ENV_REDIRECT_PORT: &str = "NATIVE_CODE_AUTH_REDIRECT_PORT";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudConfig {
    pub issuer: String,
    pub client_id: String,
    pub api_base: String,
    pub redirect_host: String,
    pub redirect_port: u16,
    pub redirect_path: String,
    pub scopes: String,
    pub sign_in_timeout: Duration,
}

impl Default for CloudConfig {
    fn default() -> Self {
        Self::from_lookup(|_| None)
    }
}

impl CloudConfig {
    /// Reads the `NATIVE_CODE_AUTH_*` and `NATIVE_CODE_RELAY_URL` overrides.
    pub fn from_env() -> Self {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    /// Same as [`Self::from_env`] over an explicit lookup, so tests do not have
    /// to mutate process-wide environment variables.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Self {
        let pick = |key: &str| {
            lookup(key)
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        let issuer = pick(ENV_ISSUER)
            .unwrap_or_else(|| DEFAULT_ISSUER.to_owned())
            .trim_end_matches('/')
            .to_owned();
        let client_id = pick(ENV_CLIENT_ID).unwrap_or_else(|| DEFAULT_CLIENT_ID.to_owned());
        let api_base = pick(ENV_API_BASE)
            .unwrap_or_else(|| DEFAULT_API_BASE.to_owned())
            .trim_end_matches('/')
            .to_owned();
        let redirect_port = pick(ENV_REDIRECT_PORT)
            .and_then(|value| value.parse::<u16>().ok())
            .unwrap_or(REDIRECT_PORT);
        Self {
            issuer,
            client_id,
            api_base,
            redirect_host: REDIRECT_HOST.to_owned(),
            redirect_port,
            redirect_path: REDIRECT_PATH.to_owned(),
            scopes: SCOPES.to_owned(),
            sign_in_timeout: DEFAULT_SIGN_IN_TIMEOUT,
        }
    }

    /// The loopback redirect URI registered for the desktop public client.
    pub fn redirect_uri(&self) -> String {
        format!(
            "http://{}:{}{}",
            self.redirect_host, self.redirect_port, self.redirect_path
        )
    }

    /// The post-logout redirect URI registered for the desktop public client.
    pub fn post_logout_redirect_uri(&self) -> String {
        format!("http://{}:{}/", self.redirect_host, self.redirect_port)
    }

    pub fn discovery_url(&self) -> String {
        format!("{}/.well-known/openid-configuration", self.issuer)
    }

    /// Where "Manage account" sends the user: the IdP's own account console.
    pub fn account_url(&self) -> String {
        self.issuer.clone()
    }
}
