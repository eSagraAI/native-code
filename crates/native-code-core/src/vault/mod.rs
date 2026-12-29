//! Encrypted secrets vault for the user and for agents.
//!
//! The desktop owns one [`VaultService`], started under the app's data
//! directory (`<data>/vault/vault.ncv`). Entries are sealed with AES-256-GCM
//! (fresh 96-bit nonce per write, header bound as AAD) under a 256-bit master
//! key that is itself wrapped with Windows DPAPI, the desktop's keyring
//! (Linux, macOS) or a master passphrase (PBKDF2-HMAC-SHA256). The file is written atomically with restricted
//! permissions, secrets are zeroized in memory on lock, and the vault
//! auto-locks after inactivity.
//!
//! Model turns receive an ephemeral capability bridge ([`crate::vault_bridge`])
//! with an MCP stdio server and a matching CLI. Agents can list entry metadata,
//! ask the user for a secret through a native approval form (`vault_request`),
//! and run commands with an approved secret injected (`vault_exec`) — the
//! value is never returned to the model and is redacted from output.
pub(crate) mod crypto;
mod file;
mod service;
mod system_key;
mod tool_spec;
mod tools;
mod types;

#[cfg(test)]
mod integration_tests;

pub use crypto::MasterKey;
pub use service::EntryInput;
pub use service::{
    global, init_global, redact_secret, run_with_secret, ExecInput, ExecMode, ExecOutcome,
    ExportReport, GeneratorOptions, ImportReport, PendingRequestView, ReleasedSecret,
    RequestDecision, RequestOutcome, SecretRequestInput, VaultService, VaultStatusView,
    DEFAULT_AUTO_LOCK_MINUTES, DEFAULT_EXEC_TIMEOUT_SECONDS, DEFAULT_TTL_SECONDS,
    DEFAULT_WAIT_SECONDS, MAX_TTL_SECONDS, MAX_WAIT_SECONDS, MIN_TTL_SECONDS,
};
pub use tool_spec::{definitions as tool_definitions, documentation_text, TOOL_NAMES, VAULT_GUIDE};
pub use tools::{exec_released, execute as execute_tool, execute_elsewhere, Elsewhere};
pub use types::{
    Entry, EntryKind, EntryView, KeyMode, Scope, EXPORT_FORMAT, FILE_NAME, FORMAT, VERSION,
};
