//! Telegram Bot API transport, persistence and long-polling runner.
//!
//! Each Native Code Bot may link its own Telegram bot (created with
//! @BotFather). The token lives only in the encrypted Vault; SQLite keeps
//! the connection metadata, authorized chats, pairing codes and update
//! offsets. Only paired chats reach a Bot, and their text is wrapped as
//! untrusted external data. See `docs/TELEGRAM.md`.
pub mod api;
pub mod docs;
mod runner;
pub mod service;
pub mod tools;
pub mod types;

#[cfg(test)]
mod tests;

pub use api::{validate_token, TelegramApi, TelegramError, TelegramUser};
pub use docs::{documentation_text, HELP, TELEGRAM_GUIDE};
pub use runner::{spawn_runner, RunnerHandle, RunnerOptions};
pub use service::{global, init_global, TelegramService};
pub use types::*;
