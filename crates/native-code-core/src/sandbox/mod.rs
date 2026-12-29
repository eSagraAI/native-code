//! Sandbox providers: direct connections to cloud sandboxes.
//!
//! The desktop owns one [`SandboxService`], started under the app's data
//! directory. It stores one connection per provider (`providers.json`, written
//! with `0600` on Unix) and speaks each provider's documented HTTPS API through
//! an adapter. Model turns receive an ephemeral capability bridge
//! ([`crate::sandbox_bridge`]) with an MCP stdio server and a matching CLI, so
//! agents create, run commands in, move files through, and stop sandboxes with
//! compact, redacted output.
//!
//! Supported provider, and the base URL its adapter uses by default:
//!
//! | Provider | API | Auth |
//! | --- | --- | --- |
//! | Instabox | `https://api.instabox.sh/v1` | `X-API-Key` |
mod adapters;
mod config;
mod http;
mod service;
mod tool_spec;
mod tools;
mod types;

#[cfg(test)]
mod integration_tests;

pub use config::{Config, ProviderConfig};
pub use service::{global, init_global, ConnectInput, SandboxService};
pub use tool_spec::{
    definitions as tool_definitions, documentation_text, SANDBOX_GUIDE, TOOL_NAMES,
};
pub use tools::{execute as execute_tool, MAX_FILE};
pub use types::{
    Binding, CreateOptions, ExecOutput, ProviderId, ProviderView, Sandbox, SandboxError,
    SandboxState,
};
