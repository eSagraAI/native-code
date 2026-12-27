//! Built-in web search and page reading for agents.
//!
//! Mirrors the `image` subsystem: versioned settings in `<data>/web.json`,
//! Vault-backed API key references resolved at call time, provider adapters
//! behind one SSRF-safe HTTP client, and tools (`web_docs`, `web_search`,
//! `web_fetch`) exposed through `crate::web_bridge`. A fresh install works
//! with no configuration using DuckDuckGo + the built-in HTTP reader.
mod config;
mod html;
mod http;
mod providers;
mod service;
#[cfg(test)]
mod tests;
mod tool_spec;
mod tools;

pub use config::{
    load_at, path as config_path, save_at, Config, FetchProvider, KeySlot, ProviderAccess,
    ProviderKeys, SearchProvider, FILE_NAME,
};
pub use html::{extract as extract_html, ExtractedPage};
pub use service::{available, global, init_global, resolve_vault_key, TestReport, WebService};
pub use tool_spec::{definitions as tool_definitions, documentation_text, TOOL_NAMES, WEB_GUIDE};
pub use tools::execute_tool;
