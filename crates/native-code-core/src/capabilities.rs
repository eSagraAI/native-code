//! Unified per-thread and per-Bot capability model for integrated tools.
//! Global defaults live in the desktop preferences; each thread and each Bot
//! can inherit, force on or force off. Computer Use is global-only: it has no
//! thread or Bot override, so legacy `"computer"` keys in saved overrides are
//! ignored on read. What a Bot may do with this PC is a separate, stricter
//! choice: see [`crate::desktops::BotWorkplace`].
use crate::bot::Bot;
use crate::store::Store;
use serde::{Deserialize, Serialize};
use std::sync::{LazyLock, RwLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Capability {
    Browser,
    Sandbox,
    Vault,
    Email,
    Connectors,
    /// Docker desktops for Bots. Threads without a Bot never use it.
    Desktop,
}

impl Capability {
    /// Capabilities a thread without a Bot can override.
    pub const THREAD: [Self; 5] = [
        Self::Browser,
        Self::Sandbox,
        Self::Vault,
        Self::Email,
        Self::Connectors,
    ];
    pub const ALL: [Self; 6] = [
        Self::Browser,
        Self::Sandbox,
        Self::Vault,
        Self::Email,
        Self::Connectors,
        Self::Desktop,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Browser => "browser",
            Self::Sandbox => "sandbox",
            Self::Vault => "vault",
            Self::Email => "email",
            Self::Connectors => "connectors",
            Self::Desktop => "desktop",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Browser => "Browser",
            Self::Sandbox => "Cloud Sandboxes",
            Self::Vault => "Vault",
            Self::Email => "Email",
            Self::Connectors => "Connectors",
            Self::Desktop => "Bot desktops",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "browser" => Some(Self::Browser),
            "sandbox" => Some(Self::Sandbox),
            "vault" => Some(Self::Vault),
            "email" => Some(Self::Email),
            "connectors" => Some(Self::Connectors),
            "desktop" => Some(Self::Desktop),
            _ => None,
        }
    }
}

/// Override stored on a thread or Bot. Inherit defers to the next level:
/// thread -> Bot (for Bot sessions) -> global.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CapabilityOverride {
    #[default]
    Inherit,
    On,
    Off,
}

impl CapabilityOverride {
    pub const ALL: [Self; 3] = [Self::Inherit, Self::On, Self::Off];

    pub fn id(self) -> &'static str {
        match self {
            Self::Inherit => "inherit",
            Self::On => "on",
            Self::Off => "off",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Inherit => "Inherit",
            Self::On => "On",
            Self::Off => "Off",
        }
    }

    pub fn from_id(id: &str) -> Self {
        match id {
            "on" => Self::On,
            "off" => Self::Off,
            _ => Self::Inherit,
        }
    }

    pub fn is_inherit(&self) -> bool {
        *self == Self::Inherit
    }

    fn resolve(self, _global: bool) -> Option<bool> {
        match self {
            Self::Inherit => None,
            Self::On => Some(true),
            Self::Off => Some(false),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CapabilityOverrides {
    #[serde(skip_serializing_if = "CapabilityOverride::is_inherit")]
    pub browser: CapabilityOverride,
    #[serde(skip_serializing_if = "CapabilityOverride::is_inherit")]
    pub sandbox: CapabilityOverride,
    #[serde(skip_serializing_if = "CapabilityOverride::is_inherit")]
    pub vault: CapabilityOverride,
    #[serde(skip_serializing_if = "CapabilityOverride::is_inherit")]
    pub email: CapabilityOverride,
    #[serde(skip_serializing_if = "CapabilityOverride::is_inherit")]
    pub connectors: CapabilityOverride,
    #[serde(skip_serializing_if = "CapabilityOverride::is_inherit")]
    pub desktop: CapabilityOverride,
}

impl CapabilityOverrides {
    pub fn get(&self, capability: Capability) -> CapabilityOverride {
        match capability {
            Capability::Browser => self.browser,
            Capability::Sandbox => self.sandbox,
            Capability::Vault => self.vault,
            Capability::Email => self.email,
            Capability::Connectors => self.connectors,
            Capability::Desktop => self.desktop,
        }
    }

    pub fn set(&mut self, capability: Capability, value: CapabilityOverride) {
        match capability {
            Capability::Browser => self.browser = value,
            Capability::Sandbox => self.sandbox = value,
            Capability::Vault => self.vault = value,
            Capability::Email => self.email = value,
            Capability::Connectors => self.connectors = value,
            Capability::Desktop => self.desktop = value,
        }
    }

    pub fn is_inherit(&self) -> bool {
        *self == Self::default()
    }
}

/// Global defaults edited in Settings. Browser defaults on to preserve the
/// integrated browser's existing behaviour; Computer Use is opt-in and
/// global-only (no thread/Bot override).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GlobalCapabilities {
    pub browser: bool,
    pub computer: bool,
    pub sandbox: bool,
    /// Opt-in: the vault lists secret metadata and brokers secret use, so it
    /// stays off until the user enables it in Settings -> Vault.
    pub vault: bool,
    /// Opt-in: the email tools read the user's mail cache and save drafts, so
    /// it stays off until the user enables it in Settings -> Email.
    pub email: bool,
    /// Opt-in: connectors reach the user's external apps (GitHub, Google
    /// Workspace, Slack...), so they stay off until the user enables them in
    /// Settings -> Connectors.
    pub connectors: bool,
    /// On by default: a Bot desktop is isolated in Docker, and nothing starts
    /// until its image was built from Settings -> Bot desktops.
    pub desktop: bool,
}

impl Default for GlobalCapabilities {
    fn default() -> Self {
        Self {
            browser: true,
            computer: false,
            sandbox: true,
            vault: false,
            email: false,
            connectors: false,
            desktop: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CapabilitySource {
    Thread,
    Bot,
    Global,
}

impl CapabilitySource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Thread => "thread",
            Self::Bot => "bot",
            Self::Global => "global",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectiveCapabilities {
    pub browser: bool,
    pub computer: bool,
    pub sandbox: bool,
    pub vault: bool,
    pub email: bool,
    pub connectors: bool,
    pub desktop: bool,
    pub browser_source: CapabilitySource,
    pub computer_source: CapabilitySource,
    pub sandbox_source: CapabilitySource,
    pub vault_source: CapabilitySource,
    pub email_source: CapabilitySource,
    pub connectors_source: CapabilitySource,
    pub desktop_source: CapabilitySource,
}

impl EffectiveCapabilities {
    pub fn get(&self, capability: Capability) -> bool {
        match capability {
            Capability::Browser => self.browser,
            Capability::Sandbox => self.sandbox,
            Capability::Vault => self.vault,
            Capability::Email => self.email,
            Capability::Connectors => self.connectors,
            Capability::Desktop => self.desktop,
        }
    }

    pub fn source(&self, capability: Capability) -> CapabilitySource {
        match capability {
            Capability::Browser => self.browser_source,
            Capability::Sandbox => self.sandbox_source,
            Capability::Vault => self.vault_source,
            Capability::Email => self.email_source,
            Capability::Connectors => self.connectors_source,
            Capability::Desktop => self.desktop_source,
        }
    }
}

fn resolve_one(
    capability: Capability,
    global: bool,
    thread: CapabilityOverrides,
    bot: Option<CapabilityOverrides>,
) -> (bool, CapabilitySource) {
    if let Some(value) = thread.get(capability).resolve(global) {
        return (value, CapabilitySource::Thread);
    }
    if let Some(bot) = bot {
        if let Some(value) = bot.get(capability).resolve(global) {
            return (value, CapabilitySource::Bot);
        }
    }
    (global, CapabilitySource::Global)
}

/// Resolve a capability for a thread, with an optional owning Bot override.
pub fn resolve(
    global: GlobalCapabilities,
    thread: CapabilityOverrides,
    bot: Option<CapabilityOverrides>,
) -> EffectiveCapabilities {
    let (browser, browser_source) = resolve_one(Capability::Browser, global.browser, thread, bot);
    // Computer Use is a single global switch (Settings -> Computer Use).
    // Any legacy per-thread/per-Bot override is ignored.
    let (computer, computer_source) = (global.computer, CapabilitySource::Global);
    let (sandbox, sandbox_source) = resolve_one(Capability::Sandbox, global.sandbox, thread, bot);
    let (vault, vault_source) = resolve_one(Capability::Vault, global.vault, thread, bot);
    let (email, email_source) = resolve_one(Capability::Email, global.email, thread, bot);
    let (connectors, connectors_source) =
        resolve_one(Capability::Connectors, global.connectors, thread, bot);
    let (desktop, desktop_source) = resolve_one(Capability::Desktop, global.desktop, thread, bot);
    EffectiveCapabilities {
        browser,
        computer,
        sandbox,
        vault,
        email,
        connectors,
        desktop,
        browser_source,
        computer_source,
        sandbox_source,
        vault_source,
        email_source,
        connectors_source,
        desktop_source,
    }
}

static GLOBAL: LazyLock<RwLock<GlobalCapabilities>> =
    LazyLock::new(|| RwLock::new(GlobalCapabilities::default()));

/// Bumped whenever a global, thread or Bot capability override changes so
/// UI caches can reuse resolved capabilities without taking the store lock.
static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn generation() -> u64 {
    GENERATION.load(std::sync::atomic::Ordering::Relaxed)
}

/// Invalidates in-memory capability snapshots after an override was saved.
pub fn invalidate() {
    GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

fn global_slot() -> &'static RwLock<GlobalCapabilities> {
    &GLOBAL
}

/// Updates the global defaults shared by provider turn setup and UI. Called
/// by the desktop shell whenever preferences change.
pub fn set_global(capabilities: GlobalCapabilities) {
    if let Ok(mut slot) = global_slot().write() {
        *slot = capabilities;
    }
    invalidate();
}

pub fn global() -> GlobalCapabilities {
    global_slot().read().map(|slot| *slot).unwrap_or_default()
}

impl Store {
    pub fn session_capabilities(&self, session: i64) -> Result<CapabilityOverrides, String> {
        let key = format!("session-capabilities:{session}");
        match self.setting(&key)? {
            Some(text) => {
                serde_json::from_str(&text).map_err(|e| format!("Cannot read capabilities: {e}"))
            }
            None => Ok(CapabilityOverrides::default()),
        }
    }

    /// Thread overrides for several sessions with one settings scan. Invalid
    /// entries fall back to the default override, matching callers of
    /// `session_capabilities`.
    pub fn session_capabilities_many(
        &self,
        sessions: &[i64],
    ) -> std::collections::HashMap<i64, CapabilityOverrides> {
        let wanted: std::collections::HashSet<i64> = sessions.iter().copied().collect();
        let mut out = std::collections::HashMap::with_capacity(sessions.len());
        let Ok(saved) = self.settings_with_prefix("session-capabilities:") else {
            return out;
        };
        for (id, text) in saved {
            if wanted.contains(&id) {
                if let Ok(capabilities) = serde_json::from_str(&text) {
                    out.insert(id, capabilities);
                }
            }
        }
        out
    }

    pub fn save_session_capabilities(
        &self,
        session: i64,
        capabilities: &CapabilityOverrides,
    ) -> Result<(), String> {
        let key = format!("session-capabilities:{session}");
        let text = serde_json::to_string(capabilities).map_err(|e| e.to_string())?;
        self.save_setting(&key, &text)?;
        invalidate();
        Ok(())
    }

    /// Effective capabilities for a thread. Bot overrides come from the
    /// explicit owner when one is at hand, or from the saved roster for a
    /// Bot's own or launched sessions.
    pub fn resolve_session_capabilities(
        &self,
        session: i64,
        bot: Option<&Bot>,
    ) -> EffectiveCapabilities {
        let thread = self.session_capabilities(session).unwrap_or_default();
        let bot_overrides = bot.map(|m| m.capabilities).or_else(|| {
            crate::bot::Roster::load(self)
                .ok()
                .and_then(|roster| roster.owner_of_session(session).map(|m| m.capabilities))
        });
        resolve(global(), thread, bot_overrides)
    }

    /// Effective capabilities for a Bot's own conversation, optionally
    /// including the thread override of its saved chat session.
    pub fn resolve_bot_capabilities(&self, bot: &Bot) -> EffectiveCapabilities {
        let thread = bot
            .session_id
            .and_then(|id| self.session_capabilities(id).ok())
            .unwrap_or_default();
        resolve(global(), thread, Some(bot.capabilities))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_then_bot_then_global_precedence_is_stable() {
        let global = GlobalCapabilities {
            browser: true,
            computer: false,
            sandbox: true,
            vault: false,
            email: false,
            connectors: false,
            desktop: true,
        };
        let inherit = CapabilityOverrides::default();
        let resolved = resolve(global, inherit, None);
        assert!(resolved.browser);
        assert!(!resolved.computer);
        assert_eq!(resolved.browser_source, CapabilitySource::Global);
        assert!(resolved.sandbox);
        assert_eq!(resolved.sandbox_source, CapabilitySource::Global);

        let bot = CapabilityOverrides {
            browser: CapabilityOverride::Off,
            ..Default::default()
        };
        let resolved = resolve(global, inherit, Some(bot));
        assert!(!resolved.browser);
        assert_eq!(resolved.browser_source, CapabilitySource::Bot);
        assert!(resolved.sandbox);

        let thread = CapabilityOverrides {
            browser: CapabilityOverride::On,
            ..Default::default()
        };
        let resolved = resolve(global, thread, Some(bot));
        assert!(resolved.browser);
        assert_eq!(resolved.browser_source, CapabilitySource::Thread);
        let mut caps = CapabilityOverrides::default();
        caps.set(Capability::Sandbox, CapabilityOverride::Off);
        let resolved = resolve(global, caps, None);
        assert!(!resolved.sandbox);
        assert_eq!(resolved.sandbox_source, CapabilitySource::Thread);
        assert_eq!(Capability::from_id("sandbox"), Some(Capability::Sandbox));
        assert_eq!(Capability::from_id("vault"), Some(Capability::Vault));
        assert_eq!(Capability::from_id("email"), Some(Capability::Email));
        assert_eq!(
            Capability::from_id("connectors"),
            Some(Capability::Connectors)
        );
        assert_eq!(Capability::from_id("computer"), None);
        assert_eq!(Capability::from_id("desktop"), Some(Capability::Desktop));
        // Threads without a Bot have no Bot desktop to switch.
        assert!(!Capability::THREAD.contains(&Capability::Desktop));
        assert_eq!(Capability::ALL.len(), Capability::THREAD.len() + 1);
        // Vault is opt-in globally and resolvable per thread.
        assert!(!resolved.vault);
        let mut caps = CapabilityOverrides::default();
        caps.set(Capability::Vault, CapabilityOverride::On);
        let resolved = resolve(global, caps, None);
        assert!(resolved.vault);
        assert_eq!(resolved.vault_source, CapabilitySource::Thread);
        // Email is opt-in globally and resolvable per thread.
        assert!(!resolved.email);
        let mut caps = CapabilityOverrides::default();
        caps.set(Capability::Email, CapabilityOverride::On);
        let resolved = resolve(global, caps, None);
        assert!(resolved.email);
        assert_eq!(resolved.email_source, CapabilitySource::Thread);
        // Connectors are opt-in globally and resolvable per thread.
        assert!(!resolved.connectors);
        let mut caps = CapabilityOverrides::default();
        caps.set(Capability::Connectors, CapabilityOverride::On);
        let resolved = resolve(global, caps, None);
        assert!(resolved.connectors);
        assert_eq!(resolved.connectors_source, CapabilitySource::Thread);
    }

    #[test]
    fn computer_use_is_global_only_and_legacy_overrides_are_ignored() {
        let global = GlobalCapabilities {
            computer: true,
            ..Default::default()
        };
        // Legacy saved data may still contain `"computer":"off"`; serde reads
        // the remaining fields and the stale computer value has no effect.
        let legacy: CapabilityOverrides =
            serde_json::from_str(r#"{"browser":"off","computer":"off"}"#).unwrap();
        assert_eq!(legacy.browser, CapabilityOverride::Off);
        assert_eq!(legacy.get(Capability::Browser), CapabilityOverride::Off);
        let bot: CapabilityOverrides = serde_json::from_str(r#"{"computer":"off"}"#).unwrap();
        assert!(bot.is_inherit());
        let resolved = resolve(global, legacy, Some(bot));
        assert!(!resolved.browser);
        assert!(resolved.computer, "Computer Use follows the global switch");
        assert_eq!(resolved.computer_source, CapabilitySource::Global);

        let mut caps = CapabilityOverrides::default();
        caps.set(Capability::Browser, CapabilityOverride::On);
        let text = serde_json::to_string(&caps).unwrap();
        assert_eq!(text, r#"{"browser":"on"}"#);
        assert!(!text.contains("computer"));
    }

    #[test]
    fn overrides_round_trip_with_compact_json() {
        let inherit = CapabilityOverrides::default();
        assert_eq!(serde_json::to_string(&inherit).unwrap(), "{}");
        let parsed: CapabilityOverrides = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed, inherit);
        let mut caps = CapabilityOverrides::default();
        caps.set(Capability::Browser, CapabilityOverride::Off);
        caps.set(Capability::Sandbox, CapabilityOverride::On);
        let text = serde_json::to_string(&caps).unwrap();
        assert_eq!(text, r#"{"browser":"off","sandbox":"on"}"#);
        assert_eq!(
            serde_json::from_str::<CapabilityOverrides>(&text).unwrap(),
            caps
        );
    }

    #[test]
    fn session_overrides_persist_and_bot_owner_applies() {
        let store = Store::open_desktop(std::path::Path::new(":memory:")).unwrap();
        let session = store.create("codex", "/project").unwrap();
        assert_eq!(
            store.session_capabilities(session.id).unwrap(),
            CapabilityOverrides::default()
        );
        let mut caps = CapabilityOverrides::default();
        caps.set(Capability::Sandbox, CapabilityOverride::On);
        store.save_session_capabilities(session.id, &caps).unwrap();
        assert_eq!(store.session_capabilities(session.id).unwrap(), caps);

        let mut roster = crate::bot::Roster::default();
        let mut bot = crate::bot::Bot {
            id: "bot-a".into(),
            session_id: Some(session.id),
            ..Default::default()
        };
        bot.capabilities
            .set(Capability::Browser, CapabilityOverride::Off);
        roster.bots.push(bot);
        roster.save(&store).unwrap();
        let resolved = store.resolve_session_capabilities(session.id, None);
        // The thread override wins over the Bot override.
        assert!(resolved.sandbox);
        assert_eq!(resolved.sandbox_source, CapabilitySource::Thread);
        // The Bot override still applies to Browser because the thread inherits.
        assert!(!resolved.browser);
        assert_eq!(resolved.browser_source, CapabilitySource::Bot);
        let roster = crate::bot::Roster::load(&store).unwrap();
        assert_eq!(roster.owner_of_session(session.id).unwrap().id, "bot-a");
    }

    #[test]
    fn session_capabilities_many_matches_per_session_reads() {
        for store in [
            Store::open(std::path::Path::new(":memory:")).unwrap(),
            Store::open_desktop(std::path::Path::new(":memory:")).unwrap(),
        ] {
            let first = store.create("codex", "/project").unwrap();
            let second = store.create("claude", "/project").unwrap();
            let mut caps = CapabilityOverrides::default();
            caps.set(Capability::Sandbox, CapabilityOverride::On);
            store.save_session_capabilities(first.id, &caps).unwrap();
            store
                .save_setting(&format!("session-capabilities:{}", second.id), "{broken")
                .unwrap();
            let batch = store.session_capabilities_many(&[first.id, second.id, 999_999]);
            assert_eq!(batch.get(&first.id), Some(&caps));
            assert_eq!(batch.get(&second.id), None);
            assert_eq!(batch.len(), 1);
            assert!(store.session_capabilities(second.id).is_err());
        }
    }
}
