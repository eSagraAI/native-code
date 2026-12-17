//! Shared vocabulary for the sandbox providers: who they are, what state a
//! sandbox is in, and the errors the adapters report.
use serde::{Deserialize, Serialize};
use std::fmt;

/// The providers Native Code speaks to directly. The identifiers are stored in
/// `settings.json` and named in tool calls, so they never change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderId {
    Boat,
    Instabox,
    Agent37,
    E2b,
    Daytona,
    Runloop,
}

impl ProviderId {
    pub const ALL: [Self; 6] = [
        Self::Boat,
        Self::Instabox,
        Self::Agent37,
        Self::E2b,
        Self::Daytona,
        Self::Runloop,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Boat => "boat",
            Self::Instabox => "instabox",
            Self::Agent37 => "agent37",
            Self::E2b => "e2b",
            Self::Daytona => "daytona",
            Self::Runloop => "runloop",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Boat => "Boat",
            Self::Instabox => "Instabox",
            Self::Agent37 => "Agent37",
            Self::E2b => "E2B",
            Self::Daytona => "Daytona",
            Self::Runloop => "Runloop",
        }
    }

    /// The letterform its tile shows, since the providers' marks are not
    /// shipped with the app.
    pub const fn monogram(self) -> &'static str {
        match self {
            Self::Boat => "B",
            Self::Instabox => "I",
            Self::Agent37 => "A37",
            Self::E2b => "E2B",
            Self::Daytona => "D",
            Self::Runloop => "R",
        }
    }

    /// The brand tint of the tile, in the app's own palette.
    pub const fn accent(self) -> u32 {
        match self {
            Self::Boat => 0x3B82F6,
            Self::Instabox => 0xF97316,
            Self::Agent37 => 0x8B5CF6,
            Self::E2b => 0x14B8A6,
            Self::Daytona => 0xEAB308,
            Self::Runloop => 0x22C55E,
        }
    }

    pub const fn tagline(self) -> &'static str {
        match self {
            Self::Boat => "Persistent cloud computers with a files, commands and ports API",
            Self::Instabox => "Sandboxes that keep their disk across stop, pause and start",
            Self::Agent37 => "Instances for agent harnesses, with exec and preview URLs",
            Self::E2b => "Firecracker microVMs with envd exec and file endpoints",
            Self::Daytona => "Managed sandboxes with a toolbox API for exec and files",
            Self::Runloop => "Devboxes with executions, file contents and snapshots",
        }
    }

    pub const fn docs_url(self) -> &'static str {
        match self {
            Self::Boat => "https://docs.boat.dev/api/v1",
            Self::Instabox => "https://instabox.sh/docs/api-reference/machines/get-a-sandbox",
            Self::Agent37 => "https://www.agent37.com/docs/agents-api/concepts",
            Self::E2b => "https://docs.e2b.dev/api-reference/sandboxes/create-sandbox-v2",
            Self::Daytona => "https://www.daytona.io/docs/en/api",
            Self::Runloop => "https://docs.runloop.ai/api-reference",
        }
    }

    pub const fn default_base_url(self) -> &'static str {
        match self {
            Self::Boat => "https://boat.dev/api/v1",
            Self::Instabox => "https://api.instabox.sh/v1",
            Self::Agent37 => "https://api.agent37.com/v1",
            Self::E2b => "https://api.e2b.app",
            Self::Daytona => "https://app.daytona.io/api",
            Self::Runloop => "https://api.runloop.ai",
        }
    }

    /// The key's prefix, shown as a sanity check in the connect form.
    /// The host that serves per-sandbox work (commands, files), when it is not
    /// the control plane. E2B calls it envd; Agent37 calls it the Sandbox API.
    pub const fn default_data_url(self) -> &'static str {
        match self {
            Self::Agent37 => "https://sandbox.agent37.app/v1",
            Self::E2b => "https://sandbox.e2b.app",
            _ => "",
        }
    }

    pub const fn data_hint(self) -> Option<&'static str> {
        match self {
            Self::Agent37 => Some("Sandbox API host, sandbox.agent37.app by default"),
            Self::E2b => Some("envd host, sandbox.e2b.app by default"),
            _ => None,
        }
    }

    pub const fn key_hint(self) -> &'static str {
        match self {
            Self::Boat => "boat_… or bx_…",
            Self::Instabox => "ibk_…",
            Self::Agent37 => "sk_live_…",
            Self::E2b => "e2b_…",
            Self::Daytona => "a Daytona API key",
            Self::Runloop => "rl_…",
        }
    }

    pub const fn region_hint(self) -> Option<&'static str> {
        match self {
            Self::Daytona => Some("Optional target region, for example us-east-1"),
            Self::E2b => Some("Optional sandbox domain, for example e2b.app"),
            _ => None,
        }
    }

    pub const fn template_hint(self) -> Option<&'static str> {
        match self {
            Self::Agent37 => Some("agent37-base"),
            Self::E2b => Some("base"),
            Self::Daytona => Some("daytona-default"),
            Self::Instabox => Some("A template id or a snapshot id (sn_… / im_…)"),
            Self::Runloop => Some("a blueprint name or id"),
            Self::Boat => Some("an environment name, base by default"),
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|provider| provider.id() == id)
    }
}

impl fmt::Display for ProviderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// The provider-neutral lifecycle a sandbox is in. Adapters map their own
/// strings onto these and keep the original in [`Sandbox::raw_state`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SandboxState {
    Creating,
    Running,
    Stopped,
    Paused,
    Error,
    Deleting,
    Unknown,
}

impl SandboxState {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Creating => "creating",
            Self::Running => "running",
            Self::Stopped => "stopped",
            Self::Paused => "paused",
            Self::Error => "error",
            Self::Deleting => "deleting",
            Self::Unknown => "unknown",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Creating => "Starting",
            Self::Running => "Running",
            Self::Stopped => "Stopped",
            Self::Paused => "Paused",
            Self::Error => "Error",
            Self::Deleting => "Deleting",
            Self::Unknown => "Unknown",
        }
    }

    pub const fn is_live(self) -> bool {
        matches!(self, Self::Running | Self::Creating)
    }

    /// Provider status strings, lowercased and split on spaces, underscores and
    /// hyphens. Unrecognised strings stay [`SandboxState::Unknown`] and the raw
    /// value is preserved for the UI.
    pub fn parse(raw: &str) -> Self {
        let normalized = raw.trim().to_ascii_lowercase();
        let token = normalized.replace([' ', '_', '-'], "");
        match token.as_str() {
            "creating" | "provisioning" | "starting" | "queued" | "scheduled" | "init"
            | "initializing" | "restoring" | "pending" | "pendingbuild" | "building"
            | "buildingsnapshot" | "pulling" | "pullinganapshot" | "pullingasnapshot"
            | "resuming" | "waking" | "cloning" | "provisioned" | "startingup" => Self::Creating,
            "running" | "ready" | "started" | "idle" | "active" | "startedup" => Self::Running,
            "stopped" | "stop" | "shutdown" | "shuttingdown" | "archived" | "archiving"
            | "stopping" | "suspended" | "suspending" | "paused" | "pausing" | "sleeping"
            | "deleted" => Self::Stopped,
            "pausedonly" => Self::Paused,
            "error" | "failed" | "failure" | "buildfailed" | "unhealthy" => Self::Error,
            "deleting" | "destroying" | "destroyed" => Self::Deleting,
            _ => Self::Unknown,
        }
    }
}

/// The cloud sandbox a thread runs its sandbox tools against by default, as
/// chosen in the composer's Environment menu. It lives in the session settings,
/// so it survives restarts without touching the provider configuration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binding {
    pub provider: ProviderId,
    pub id: String,
}

impl Binding {
    pub fn new(provider: ProviderId, id: impl Into<String>) -> Self {
        Self {
            provider,
            id: id.into(),
        }
    }

    /// `boat:b-123`, the value the composer menu carries.
    pub fn key(&self) -> String {
        format!("{}:{}", self.provider.id(), self.id)
    }

    /// The inverse of [`Binding::key`]; unknown providers and empty ids fail.
    pub fn parse(text: &str) -> Option<Self> {
        let (provider, id) = text.trim().split_once(':')?;
        let id = id.trim();
        if id.is_empty() {
            return None;
        }
        Some(Self::new(ProviderId::from_id(provider)?, id))
    }

    /// `Boat · b-123…`, short enough for the composer pill.
    pub fn label(&self) -> String {
        let mut short: String = self.id.chars().take(14).collect();
        if self.id.chars().count() > 14 {
            short.push('…');
        }
        format!("{} · {short}", self.provider.label())
    }
}

/// One sandbox as the app and the tools present it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sandbox {
    pub provider: ProviderId,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub state: SandboxState,
    /// The provider's own status string, for diagnostics.
    pub raw_state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    /// A reachable URL when the provider exposes one without extra work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The size or class, when the provider reports one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
}

impl Sandbox {
    pub fn new(
        provider: ProviderId,
        id: impl Into<String>,
        state: SandboxState,
        raw: &str,
    ) -> Self {
        Self {
            provider,
            id: id.into(),
            name: None,
            state,
            raw_state: raw.to_owned(),
            template: None,
            created_at: None,
            url: None,
            size: None,
        }
    }

    pub fn named(mut self, name: Option<String>) -> Self {
        self.name = name.filter(|name| !name.trim().is_empty());
        self
    }

    pub fn from_template(mut self, template: Option<&str>) -> Self {
        self.template = template.map(str::to_owned);
        self
    }

    pub fn dated(mut self, created_at: Option<String>) -> Self {
        self.created_at = created_at;
        self
    }

    pub fn linked(mut self, url: Option<String>) -> Self {
        self.url = url.filter(|url| !url.is_empty());
        self
    }

    pub fn sized(mut self, size: Option<String>) -> Self {
        self.size = size.filter(|size| !size.is_empty());
        self
    }

    /// A short line for lists and tool output: `boat bx_123 running base`.
    pub fn cursor(&self) -> String {
        let mut line = format!("{} {} {}", self.provider.id(), self.id, self.state.id());
        if let Some(template) = &self.template {
            line.push(' ');
            line.push_str(template);
        }
        line
    }
}

/// What a create call can ask for. Every field is optional: the adapters fill
/// in the provider's own default.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CreateOptions {
    pub template: Option<String>,
    pub name: Option<String>,
    /// Seconds before the provider stops the sandbox, when it supports one.
    pub timeout_seconds: Option<u64>,
    /// A provider region or target.
    pub region: Option<String>,
}

/// The result of running one command.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ExecOutput {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
    /// The sandbox's state was changing (starting/stopped) and the provider
    /// refused the command for now.
    pub retryable: bool,
}

impl ExecOutput {
    pub fn succeeded(&self) -> bool {
        self.exit_code == Some(0)
    }
}

/// An actionable failure. `hint` says what the user can do, and never contains
/// credentials: [`SandboxError::scrub`] removes the configured key.
#[derive(Clone, Debug, PartialEq)]
pub struct SandboxError {
    pub provider: ProviderId,
    pub message: String,
    pub status: Option<u16>,
    pub code: Option<String>,
    pub hint: Option<String>,
}

impl SandboxError {
    pub fn new(provider: ProviderId, message: impl Into<String>) -> Self {
        Self {
            provider,
            message: message.into(),
            status: None,
            code: None,
            hint: None,
        }
    }

    pub fn status(mut self, status: u16) -> Self {
        self.status = Some(status);
        self
    }

    pub fn code(mut self, code: Option<String>) -> Self {
        self.code = code.filter(|code| !code.trim().is_empty());
        self
    }

    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// The HTTP status mapped onto a sentence the user can act on.
    pub fn http(provider: ProviderId, status: u16, message: impl Into<String>) -> Self {
        let message = message.into();
        let hint = match status {
            401 | 403 => "Check the API key in Settings -> Sandbox Providers, then validate the connection.",
            402 => "The provider account needs credit or a plan for this action.",
            404 => "The sandbox or template no longer exists. Refresh the list and try again.",
            409 => "The sandbox is busy or in the wrong state; wait a moment and retry.",
            413 => "The file exceeds the provider's size limit. Use a smaller file or the provider's signed upload URL.",
            429 => "The provider is rate limiting. Wait a few seconds and retry.",
            500..=599 => "The provider failed to answer. Retry; if it persists, check the provider's status page.",
            _ => "Check the provider's API documentation for this request.",
        };
        Self {
            provider,
            message,
            status: Some(status),
            code: None,
            hint: Some(hint.into()),
        }
    }

    pub fn unreachable(provider: ProviderId, error: impl Into<String>) -> Self {
        Self::new(provider, error).hint("Check the base URL and this machine's network connection.")
    }

    /// Removes a secret from every field, so errors never leak the API key.
    pub fn scrub(mut self, secret: &str) -> Self {
        let secret = secret.trim();
        if secret.len() >= 6 {
            self.message = self.message.replace(secret, "[redacted]");
            self.hint = self.hint.map(|hint| hint.replace(secret, "[redacted]"));
            self.code = self.code.map(|code| code.replace(secret, "[redacted]"));
        }
        self
    }

    pub fn into_message(self) -> String {
        match (self.hint, self.status) {
            (Some(hint), Some(status)) => {
                format!("{} ({status}): {} {}", self.provider, self.message, hint)
            }
            (Some(hint), None) => format!("{}: {} {}", self.provider, self.message, hint),
            (None, Some(status)) => format!("{} ({status}): {}", self.provider, self.message),
            (None, None) => format!("{}: {}", self.provider, self.message),
        }
    }
}

impl fmt::Display for SandboxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.clone().into_message())
    }
}

impl std::error::Error for SandboxError {}

/// What Settings shows about one provider, without its secret.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProviderView {
    pub id: ProviderId,
    pub label: String,
    pub tagline: String,
    pub docs_url: String,
    pub enabled: bool,
    pub has_key: bool,
    /// The last four characters of the stored key, for a sanity check.
    pub key_tail: Option<String>,
    pub base_url: String,
    pub default_base_url: String,
    /// The per-sandbox host, for providers that have a separate one.
    pub data_url: String,
    pub default_data_url: String,
    pub data_hint: Option<String>,
    pub region: String,
    pub template: String,
    pub key_hint: String,
    pub region_hint: Option<String>,
    pub template_hint: Option<String>,
    pub monogram: String,
    pub accent: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_ids_round_trip_and_stay_stable() {
        for provider in ProviderId::ALL {
            assert_eq!(ProviderId::from_id(provider.id()), Some(provider));
            let json = serde_json::to_string(&provider).unwrap();
            assert_eq!(json, format!("\"{}\"", provider.id()));
            assert_eq!(serde_json::from_str::<ProviderId>(&json).unwrap(), provider);
        }
        assert_eq!(ProviderId::ALL.len(), 6);
        assert_eq!(ProviderId::from_id("nope"), None);
    }

    #[test]
    fn states_parse_every_documented_spelling() {
        for raw in [
            "running",
            "RUNNING",
            "provisioning",
            "starting",
            "queued",
            "scheduled",
            "initializing",
            "restoring",
            "suspended",
            "paused",
            "suspending",
            "shutdown",
            "archived",
            "deleting",
            "destroyed",
            "build_failed",
            "failure",
            "waking",
        ] {
            assert_ne!(
                SandboxState::parse(raw),
                SandboxState::Unknown,
                "{raw} should be recognised"
            );
        }
        assert_eq!(SandboxState::parse("running"), SandboxState::Running);
        assert_eq!(SandboxState::parse("build_failed"), SandboxState::Error);
        assert_eq!(SandboxState::parse("shutdown"), SandboxState::Stopped);
        assert_eq!(SandboxState::parse("something-new"), SandboxState::Unknown);
        assert!(SandboxState::Running.is_live());
        assert!(!SandboxState::Error.is_live());
    }

    #[test]
    fn errors_are_actionable_and_never_echo_the_key() {
        let error = SandboxError::http(ProviderId::Boat, 401, "unauthorized key boat_secretvalue");
        let error = error.scrub("boat_secretvalue");
        let text = error.to_string();
        assert!(text.contains("Boat"));
        assert!(text.contains("401"));
        assert!(text.contains("Settings -> Sandbox Providers"));
        assert!(!text.contains("boat_secretvalue"));
        assert!(text.contains("[redacted]"));
        let short = SandboxError::unreachable(ProviderId::E2b, "dns failed").to_string();
        assert!(short.contains("base URL"));
        assert!(!short.contains("[redacted]"));
    }

    #[test]
    fn bindings_round_trip_through_the_composer_key() {
        let binding = Binding::new(ProviderId::Boat, "b-123");
        assert_eq!(binding.key(), "boat:b-123");
        assert_eq!(Binding::parse("boat:b-123"), Some(binding.clone()));
        assert_eq!(binding.label(), "Boat · b-123");
        assert!(Binding::parse("boat:").is_none());
        assert!(Binding::parse("nope:1").is_none());
        assert!(Binding::parse("boat").is_none());
        let long = Binding::new(ProviderId::E2b, "i-0123456789abcdef");
        assert!(long.label().starts_with("E2B · i-0123456789ab"));
        assert!(long.label().ends_with('…'));
    }

    #[test]
    fn sandbox_cursor_is_compact_and_optional_fields_are_skipped() {
        let sandbox = Sandbox::new(
            ProviderId::Daytona,
            "sb-1",
            SandboxState::Running,
            "started",
        )
        .from_template(Some("daytona-default"));
        assert_eq!(sandbox.cursor(), "daytona sb-1 running daytona-default");
        let json = serde_json::to_string(&sandbox).unwrap();
        assert!(!json.contains("name"));
        assert!(!json.contains("url"));
    }
}
