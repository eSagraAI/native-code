//! Incoming webhooks: wake Bots and automation runs from external services.
//!
//! A webhook has a private, unguessable path (`/webhooks/whk_…`), a shared
//! secret stored only in the encrypted Vault, and a destination: a Bot's chat
//! or an automation event (`trigger_kind: "webhook"`). The local receiver
//! listens on loopback by default; every request is HMAC-authenticated in
//! constant time, bounded in size/time/concurrency, rate limited,
//! deduplicated and logged with a redacted payload. Payloads reach Bots and
//! automation prompts wrapped in an explicit untrusted-data envelope.
mod crypto;
mod docs;
mod server;
mod service;
pub mod tools;
mod types;

#[cfg(test)]
mod tests;

pub use crypto::{
    constant_time_eq, explicit_delivery_key, hmac_sha256_hex, secret_token_eq, sign_body,
    verify_signature_headers,
};
pub use docs::{documentation_text, HELP, WEBHOOKS_GUIDE};
pub use server::{self_test, WebhookServer};
pub use service::{
    claim_webhook_automations, compose_automation_prompt, compose_bot_message, generate_public_id,
    generate_secret, global, init_global, render_template, truncate_chars, untrusted_message,
    verify_webhook_signature, MemorySecrets, SecretStore, WebhookService,
};
pub use types::*;
