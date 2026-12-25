//! One adapter per provider. Each one speaks that provider's documented REST
//! API and maps its own status strings, field names and limits onto the shared
//! [`Sandbox`](super::types::Sandbox) model.
use super::{
    config::ProviderConfig,
    http::Http,
    types::{CreateOptions, DesktopAction, ExecOutput, ProviderId, Sandbox, SandboxError},
};
use std::time::Duration;

mod instabox;
pub(super) mod util;

/// Everything an adapter needs for one call. The key is resolved from the
/// Vault by the service for this call only and zeroed when it ends.
pub struct Ctx<'a> {
    pub provider: ProviderId,
    pub http: &'a Http,
    pub config: &'a ProviderConfig,
    pub key: &'a str,
}

impl Ctx<'_> {
    pub fn base(&self) -> String {
        self.config.endpoint(self.provider)
    }

    /// The provider's bearer key.
    pub fn key(&self) -> &str {
        self.key.trim()
    }

    /// The template/image/blueprint to create with, config first.
    pub fn template(&self, options: &CreateOptions) -> Option<String> {
        options
            .template
            .clone()
            .or_else(|| Some(self.config.template.clone()).filter(|value| !value.trim().is_empty()))
    }

    pub fn exec_timeout(&self, seconds: Option<u64>) -> Duration {
        Duration::from_secs(seconds.unwrap_or(120).clamp(5, 600) + 20)
    }

    pub fn error(&self, message: impl Into<String>) -> SandboxError {
        SandboxError::new(self.provider, message)
    }
}

pub trait Adapter: Sync {
    /// A cheap authenticated call that proves the key and base URL work. The
    /// answer names the account or how many sandboxes it can see.
    fn validate(&self, ctx: &Ctx<'_>) -> Result<String, SandboxError>;

    fn list(&self, ctx: &Ctx<'_>) -> Result<Vec<Sandbox>, SandboxError>;

    fn get(&self, ctx: &Ctx<'_>, id: &str) -> Result<Sandbox, SandboxError>;

    fn create(&self, ctx: &Ctx<'_>, options: &CreateOptions) -> Result<Sandbox, SandboxError>;

    fn exec(
        &self,
        ctx: &Ctx<'_>,
        id: &str,
        command: &str,
        timeout_seconds: Option<u64>,
    ) -> Result<ExecOutput, SandboxError>;

    fn read_file(&self, ctx: &Ctx<'_>, id: &str, path: &str) -> Result<Vec<u8>, SandboxError>;

    fn write_file(
        &self,
        ctx: &Ctx<'_>,
        id: &str,
        path: &str,
        bytes: &[u8],
    ) -> Result<u64, SandboxError>;

    /// Stops (or pauses, when that is the provider's stop) without deleting.
    fn stop(&self, ctx: &Ctx<'_>, id: &str) -> Result<Sandbox, SandboxError>;

    fn delete(&self, ctx: &Ctx<'_>, id: &str) -> Result<(), SandboxError>;

    /// A URL for `port`, when the provider exposes one.
    fn url(&self, ctx: &Ctx<'_>, id: &str, port: Option<u16>) -> Result<String, SandboxError>;

    /// The sandbox's graphical desktop, as compact JSON for the agent.
    fn desktop(
        &self,
        ctx: &Ctx<'_>,
        id: &str,
        action: DesktopAction,
    ) -> Result<serde_json::Value, SandboxError>;
}

pub fn adapter(provider: ProviderId) -> &'static dyn Adapter {
    match provider {
        ProviderId::Instabox => &instabox::Instabox,
    }
}
