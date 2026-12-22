//! Unified per-thread and per-Bot capability model for integrated tools
//! (browser and computer use). Global defaults live in the desktop
//! preferences; each thread and each Bot can inherit, force on or force off.
use crate::mono::Mono;
use crate::store::Store;
use serde::{Deserialize, Serialize};
use std::sync::{LazyLock, RwLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Capability {
    Browser,
    Computer,
    Sandbox,
    Vault,
    Email,
    Connectors,
}

impl Capability {
    pub const ALL: [Self; 6] = [
        Self::Browser,
        Self::Computer,
        Self::Sandbox,
        Self::Vault,
        Self::Email,
        Self::Connectors,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Browser => "browser",
            Self::Computer => "computer",
            Self::Sandbox => "sandbox",
            Self::Vault => "vault",
            Self::Email => "email",
            Self::Connectors => "connectors",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Browser => "Browser",
            Self::Computer => "Computer Use",
            Self::Sandbox => "Cloud Sandboxes",
            Self::Vault => "Vault",
            Self::Email => "Email",
            Self::Connectors => "Connectors",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "browser" => Some(Self::Browser),
            "computer" => Some(Self::Computer),
            "sandbox" => Some(Self::Sandbox),
            "vault" => Some(Self::Vault),
            "email" => Some(Self::Email),
            "connectors" => Some(Self::Connectors),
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
    pub computer: CapabilityOverride,
    #[serde(skip_serializing_if = "CapabilityOverride::is_inherit")]
    pub sandbox: CapabilityOverride,
    #[serde(skip_serializing_if = "CapabilityOverride::is_inherit")]
    pub vault: CapabilityOverride,
    #[serde(skip_serializing_if = "CapabilityOverride::is_inherit")]
    pub email: CapabilityOverride,
    #[serde(skip_serializing_if = "CapabilityOverride::is_inherit")]
    pub connectors: CapabilityOverride,
}

impl CapabilityOverrides {
    pub fn get(&self, capability: Capability) -> CapabilityOverride {
        match capability {
            Capability::Browser => self.browser,
            Capability::Computer => self.computer,
            Capability::Sandbox => self.sandbox,
            Capability::Vault => self.vault,
            Capability::Email => self.email,
            Capability::Connectors => self.connectors,
        }
    }

    pub fn set(&mut self, capability: Capability, value: CapabilityOverride) {
        match capability {
            Capability::Browser => self.browser = value,
            Capability::Computer => self.computer = value,
            Capability::Sandbox => self.sandbox = value,
            Capability::Vault => self.vault = value,
            Capability::Email => self.email = value,
            Capability::Connectors => self.connectors = value,
        }
    }

    pub fn is_inherit(&self) -> bool {
        *self == Self::default()
    }
}

/// Global defaults edited in Settings. Browser defaults on to preserve the
/// integrated browser's existing behaviour; Computer Use is opt-in.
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
    pub browser_source: CapabilitySource,
    pub computer_source: CapabilitySource,
    pub sandbox_source: CapabilitySource,
    pub vault_source: CapabilitySource,
    pub email_source: CapabilitySource,
    pub connectors_source: CapabilitySource,
}

impl EffectiveCapabilities {
    pub fn get(&self, capability: Capability) -> bool {
        match capability {
            Capability::Browser => self.browser,
            Capability::Computer => self.computer,
            Capability::Sandbox => self.sandbox,
            Capability::Vault => self.vault,
            Capability::Email => self.email,
            Capability::Connectors => self.connectors,
        }
    }

    pub fn source(&self, capability: Capability) -> CapabilitySource {
        match capability {
            Capability::Browser => self.browser_source,
            Capability::Computer => self.computer_source,
            Capability::Sandbox => self.sandbox_source,
            Capability::Vault => self.vault_source,
            Capability::Email => self.email_source,
            Capability::Connectors => self.connectors_source,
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
    let (computer, computer_source) =
        resolve_one(Capability::Computer, global.computer, thread, bot);
    let (sandbox, sandbox_source) = resolve_one(Capability::Sandbox, global.sandbox, thread, bot);
    let (vault, vault_source) = resolve_one(Capability::Vault, global.vault, thread, bot);
    let (email, email_source) = resolve_one(Capability::Email, global.email, thread, bot);
    let (connectors, connectors_source) =
        resolve_one(Capability::Connectors, global.connectors, thread, bot);
    EffectiveCapabilities {
        browser,
        computer,
        sandbox,
        vault,
        email,
        connectors,
        browser_source,
        computer_source,
        sandbox_source,
        vault_source,
        email_source,
        connectors_source,
    }
}

static GLOBAL: LazyLock<RwLock<GlobalCapabilities>> =
    LazyLock::new(|| RwLock::new(GlobalCapabilities::default()));

fn global_slot() -> &'static RwLock<GlobalCapabilities> {
    &GLOBAL
}

/// Updates the global defaults shared by provider turn setup and UI. Called
/// by the desktop shell whenever preferences change.
pub fn set_global(capabilities: GlobalCapabilities) {
    if let Ok(mut slot) = global_slot().write() {
        *slot = capabilities;
    }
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
        self.save_setting(&key, &text)
    }

    /// Effective capabilities for a thread. Bot overrides come from the
    /// explicit owner when one is at hand, or from the saved roster for a
    /// Bot's own or launched sessions.
    pub fn resolve_session_capabilities(
        &self,
        session: i64,
        bot: Option<&Mono>,
    ) -> EffectiveCapabilities {
        let thread = self.session_capabilities(session).unwrap_or_default();
        let bot_overrides = bot.map(|m| m.capabilities).or_else(|| {
            crate::mono::Roster::load(self)
                .ok()
                .and_then(|roster| roster.owner_of_session(session).map(|m| m.capabilities))
        });
        resolve(global(), thread, bot_overrides)
    }

    /// Effective capabilities for a Bot's own conversation, optionally
    /// including the thread override of its saved chat session.
    pub fn resolve_bot_capabilities(&self, bot: &Mono) -> EffectiveCapabilities {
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
            computer: CapabilityOverride::On,
            ..Default::default()
        };
        let resolved = resolve(global, inherit, Some(bot));
        assert!(!resolved.browser);
        assert!(resolved.computer);
        assert_eq!(resolved.browser_source, CapabilitySource::Bot);
        assert_eq!(resolved.computer_source, CapabilitySource::Bot);
        assert!(resolved.sandbox);

        let thread = CapabilityOverrides {
            browser: CapabilityOverride::On,
            computer: CapabilityOverride::Off,
            ..Default::default()
        };
        let resolved = resolve(global, thread, Some(bot));
        assert!(resolved.browser);
        assert!(!resolved.computer);
        assert_eq!(resolved.browser_source, CapabilitySource::Thread);
        assert_eq!(resolved.computer_source, CapabilitySource::Thread);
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
        assert_eq!(Capability::ALL.len(), 6);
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
    fn overrides_round_trip_with_compact_json() {
        let inherit = CapabilityOverrides::default();
        assert_eq!(serde_json::to_string(&inherit).unwrap(), "{}");
        let parsed: CapabilityOverrides = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed, inherit);
        let mut caps = CapabilityOverrides::default();
        caps.set(Capability::Browser, CapabilityOverride::Off);
        caps.set(Capability::Computer, CapabilityOverride::On);
        let text = serde_json::to_string(&caps).unwrap();
        assert_eq!(text, r#"{"browser":"off","computer":"on"}"#);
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
        caps.set(Capability::Computer, CapabilityOverride::On);
        store.save_session_capabilities(session.id, &caps).unwrap();
        assert_eq!(store.session_capabilities(session.id).unwrap(), caps);

        let mut roster = crate::mono::Roster::default();
        let mut mono = crate::mono::Mono {
            id: "mono-a".into(),
            session_id: Some(session.id),
            ..Default::default()
        };
        mono.capabilities
            .set(Capability::Browser, CapabilityOverride::Off);
        roster.monos.push(mono);
        roster.save(&store).unwrap();
        let resolved = store.resolve_session_capabilities(session.id, None);
        // The thread override wins over the Bot override.
        assert!(resolved.computer);
        assert_eq!(resolved.computer_source, CapabilitySource::Thread);
        // The Bot override still applies to Browser because the thread inherits.
        assert!(!resolved.browser);
        assert_eq!(resolved.browser_source, CapabilitySource::Bot);
        let roster = crate::mono::Roster::load(&store).unwrap();
        assert_eq!(roster.owner_of_session(session.id).unwrap().id, "mono-a");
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
