//! One adapter per provider. Each one speaks that provider's documented REST
//! API and maps its own status strings, field names and limits onto the shared
//! [`Sandbox`](super::types::Sandbox) model.
use super::{
    config::ProviderConfig,
    http::Http,
    types::{CreateOptions, ExecOutput, ProviderId, Sandbox, SandboxError},
};
use std::{collections::HashMap, sync::Mutex, time::Duration};

mod agent37;
mod boat;
mod daytona;
mod e2b;
mod instabox;
mod runloop;
pub(super) mod util;

/// Access tokens issued per sandbox (E2B hands one out with every sandbox and
/// it is not the project key). Kept in memory only.
#[derive(Default)]
pub struct Tokens {
    entries: Mutex<HashMap<String, String>>,
}

impl Tokens {
    fn slot(provider: ProviderId, sandbox: &str) -> String {
        format!("{}:{sandbox}", provider.id())
    }

    pub fn get(&self, provider: ProviderId, sandbox: &str) -> Option<String> {
        self.entries
            .lock()
            .ok()
            .and_then(|entries| entries.get(&Self::slot(provider, sandbox)).cloned())
    }

    pub fn set(&self, provider: ProviderId, sandbox: &str, token: &str) {
        if let Ok(mut entries) = self.entries.lock() {
            entries.insert(Self::slot(provider, sandbox), token.to_owned());
        }
    }

    pub fn forget(&self, provider: ProviderId, sandbox: &str) {
        if let Ok(mut entries) = self.entries.lock() {
            entries.remove(&Self::slot(provider, sandbox));
        }
    }
}

/// Everything an adapter needs for one call.
pub struct Ctx<'a> {
    pub provider: ProviderId,
    pub http: &'a Http,
    pub config: &'a ProviderConfig,
    pub tokens: &'a Tokens,
}

impl Ctx<'_> {
    pub fn base(&self) -> String {
        self.config.endpoint(self.provider)
    }

    /// The provider's bearer key.
    pub fn key(&self) -> &str {
        self.config.api_key.trim()
    }

    /// The template/image/blueprint to create with, config first.
    pub fn template(&self, options: &CreateOptions) -> Option<String> {
        options
            .template
            .clone()
            .or_else(|| Some(self.config.template.clone()).filter(|value| !value.trim().is_empty()))
    }

    pub fn region(&self, options: &CreateOptions) -> Option<String> {
        options
            .region
            .clone()
            .or_else(|| Some(self.config.region.clone()).filter(|value| !value.trim().is_empty()))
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
}

pub fn adapter(provider: ProviderId) -> &'static dyn Adapter {
    match provider {
        ProviderId::Boat => &boat::Boat,
        ProviderId::Instabox => &instabox::Instabox,
        ProviderId::Agent37 => &agent37::Agent37,
        ProviderId::E2b => &e2b::E2b,
        ProviderId::Daytona => &daytona::Daytona,
        ProviderId::Runloop => &runloop::Runloop,
    }
}

/// The "this provider cannot do that" error, with the reason and the docs.
pub(super) fn unsupported(provider: ProviderId, capability: &str, reason: &str) -> SandboxError {
    SandboxError::new(provider, format!("{capability} is not available here"))
        .hint(format!("{reason} See {}.", provider.docs_url()))
}
