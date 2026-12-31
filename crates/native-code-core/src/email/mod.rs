//! Native email client: real IMAP/SMTP over TLS, a local SQLite cache for
//! offline reading and speed, sanitized HTML rendering, rules, and agent
//! tools that never send mail without explicit user confirmation.
//!
//! Credentials live in the encrypted vault (`Email: <address>` entries);
//! this module never stores them in the database or logs. See
//! `docs/EMAIL.md`.
mod account;
mod avatar;
mod imap_client;
mod live;
mod mime;
mod rules;
mod sanitize;
mod service;
mod smtp_client;
mod store;
mod sync;
mod tool_spec;
mod tools;
mod types;

#[cfg(test)]
mod integration_tests;
#[cfg(test)]
mod mock;

pub use account::{detect_preset, generic_preset, validate_account_input, Preset};
pub use avatar::{generated_style, gravatar_hash, gravatar_url, initials, Avatar, AvatarKind};
pub use live::{
    Backoff, EmailEvent, EmailEvents, EventPoll, LiveConfig, LiveMode, LiveStatus, WakeReason,
};
pub use service::{global, init_global, open_session, EmailService, NO_SUCH_MESSAGE_ERROR};
pub use store::EmailStore;
pub use sync::sync_account;
pub use tool_spec::{definitions as tool_definitions, documentation_text, EMAIL_GUIDE, TOOL_NAMES};
pub use tools::execute as execute_tool;
pub use types::*;
