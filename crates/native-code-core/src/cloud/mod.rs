//! Optional, local-first Native Code account ("cloud" identity).
//!
//! This module is separate from [`crate::accounts`] (which manages the local
//! logins of agent CLIs): it implements an OIDC Authorization Code + PKCE
//! public-client sign-in against a self-hosted Zitadel issuer, keeps the
//! tokens exclusively in the encrypted [`crate::vault`], and exposes a cheap
//! observable status for the onboarding, Settings → Account and sidebar UI.
//! Continuing without an account leaves every local feature untouched.
mod config;
mod oidc;
mod pkce;
mod profile;
pub mod relay;
mod service;
mod session;
mod types;

#[cfg(test)]
mod tests;

pub use config::{
    CloudConfig, DEFAULT_API_BASE, DEFAULT_CLIENT_ID, DEFAULT_ISSUER, DEFAULT_SIGN_IN_TIMEOUT,
    DEFAULT_UI_LOCALES, ENV_API_BASE, ENV_CLIENT_ID, ENV_ISSUER, ENV_REDIRECT_PORT, ENV_UI_LOCALES,
    REDIRECT_HOST, REDIRECT_PATH, REDIRECT_PORT, SCOPES,
};
pub use profile::{
    mask_email, normalize_display_name, validate_avatar, LocalProfile, LocalProfileStore,
    AVATAR_EXTENSIONS, MASKED_EMAIL_FALLBACK, MAX_AVATAR_BYTES, MAX_DISPLAY_NAME_CHARS,
};
pub use relay::{EnrolledRelayMachine, RegisterRelayMachine, RelayMachine};
pub use service::{global, init_global, BrowserOpener, CloudAccounts, SESSION_EXPIRED};
pub use session::{VAULT_ENTRY_NAME, VAULT_ENTRY_TAG};
pub use types::{CloudProfile, CloudStatus};
