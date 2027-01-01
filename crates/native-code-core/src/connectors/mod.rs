//! Native connectors (connected apps) for agents and Bots.
//!
//! A curated catalog of external apps is served by two backends:
//! - **Composio** REST v3.1 (default aggregator): OAuth Connect Links through
//!   tool-router sessions, connected-account management, bounded tool search
//!   and tool execution. The project API key lives in the encrypted Vault.
//! - **Direct MCP**: the official remote GitHub MCP server (token from the
//!   environment or `gh auth token`) and Google Workspace via `uvx
//!   workspace-mcp` with a Google Cloud OAuth client. Detection is local and
//!   testable; automatic fallback to Composio applies when direct credentials
//!   are missing.
//!
//! Model turns receive an ephemeral capability bridge
//! ([`crate::connectors_bridge`]) with an MCP stdio server
//! (`native_code_connectors`), a CLI (`native-code connectors ...`) and
//! per-turn injection of the available direct MCP servers. Actions that write
//! never run on the agent's word alone: inside a session turn they pause for
//! the user's decision on an in-app approval card ([`approval`]).
pub(crate) mod approval;
mod catalog;
mod catalog_cache;
mod cloudflare;
mod composio;
pub(crate) mod direct;
pub(crate) mod http;
mod service;
mod tool_spec;
mod tools;
mod trigger_cache;
mod types;

#[cfg(test)]
mod integration_tests;

pub use approval::APPROVAL_WAIT;
pub use catalog::{
    accent_for_remote, category_label, find, find_by_composio_slug, monogram_for_remote,
    normalize_remote_toolkit, DirectSupport, RemoteApp, CATALOG, CATEGORIES,
};
pub use cloudflare::{probe as probe_cloudflare_mcp, ProbeResult as CloudflareProbeResult};
pub use direct::{
    DetectInput, DirectDetection, CLOUDFLARE_ENV_KEYS, CLOUDFLARE_MCP_URL, CLOUDFLARE_SERVER_NAME,
    CLOUDFLARE_TOKEN_ENV, GITHUB_MCP_URL, GITHUB_SERVER_NAME, GITHUB_TOKEN_ENV,
    GOOGLE_CLIENT_ID_ENV, GOOGLE_CLIENT_SECRET_ENV, GOOGLE_CLIENT_SECRET_PATH_ENV,
    GOOGLE_SERVER_NAME,
};
pub use service::{
    curated_catalog_apps, global, init_global, is_risky_tool, open_browser_url, ConnectorsService,
};
pub use tool_spec::{definitions as tool_definitions, documentation_text, TOOL_NAMES};
pub(crate) use tools::execute_in_turn;
pub use tools::{execute as execute_tool, execute_for_session};
pub use types::{
    AccountView, ActionParameter, ActionSearch, ActionSummary, AppView, Backend, BackendPreference,
    CatalogAppView, ConnectOutcome, ConnectedAccount, DirectServer, DirectStatusView, Snapshot,
    TriggerConfigField, TriggerTypeView, TriggerTypesResult, CATALOG_CACHE_FILE, CATALOG_TTL_MS,
    CLOUDFLARE_API_TOKEN_ENTRY, CLOUDFLARE_VAULT_TAG, COMPOSIO_API_KEY_ENTRY, COMPOSIO_BASE_ENV,
    COMPOSIO_DEFAULT_BASE, COMPOSIO_VAULT_TAG, USER_ID,
};

/// Ends every connector approval still waiting in the turn of `session`: the
/// turn is over, so a late Allow must not run anything. Owners of a turn that
/// routes through [`execute_for_session`] call it when the turn ends.
pub fn cancel_pending_approval(session: i64) {
    approval::cancel_pending(crate::interact::ask_service(), session);
}
