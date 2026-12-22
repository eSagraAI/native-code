//! Data model for incoming webhooks: registry records, redacted deliveries,
//! request bindings and the receiver status the UI and agents read.
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Stable default loopback port. Users can change it in Settings → Webhooks;
/// if it is busy the receiver falls back to an ephemeral loopback port.
pub const DEFAULT_PORT: u16 = 38471;
/// Maximum accepted request body.
pub const MAX_BODY_BYTES: usize = 256 * 1024;
/// Maximum header block accepted by the receiver.
pub const MAX_HEADER_BYTES: usize = 16 * 1024;
/// Maximum rendered message delivered to a Bot or automation prompt.
pub const MAX_MESSAGE_BYTES: usize = 24_000;
/// Maximum automation envelope appended to an automation prompt.
pub const MAX_AUTOMATION_ENVELOPE_BYTES: usize = 9_000;
/// Maximum stored template length.
pub const MAX_TEMPLATE_BYTES: usize = 8 * 1024;
pub const MAX_NAME: usize = 100;
pub const MAX_DESCRIPTION: usize = 500;
pub const MAX_TARGET: usize = 200;
/// Recent deliveries kept per webhook.
pub const MAX_DELIVERIES: i64 = 50;
/// Characters kept of a redacted payload in the delivery log.
pub const MAX_DELIVERY_PAYLOAD_CHARS: usize = 4_000;
/// Requests accepted per webhook per fixed one-minute window.
pub const RATE_LIMIT_PER_MINUTE: u32 = 60;
/// Explicit `X-GitHub-Delivery`/`Idempotency-Key` keys are remembered this long.
pub const DEDUPE_EXPLICIT_WINDOW_MS: i64 = 24 * 60 * 60 * 1000;
/// Body-hash dedupe window for requests without an explicit key.
pub const DEDUPE_BODY_WINDOW_MS: i64 = 10 * 60 * 1000;
/// Maximum length of an explicit idempotency key.
pub const MAX_IDEMPOTENCY_KEY: usize = 200;
/// Delivery keys kept per webhook.
pub const MAX_DEDUPE_ROWS: i64 = 2_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Destination {
    /// Deliver to a Bot's chat through the Bot's own turn pipeline.
    Bot,
    /// Trigger every enabled automation with a `webhook` trigger for the event.
    Automation,
}

impl Destination {
    pub fn id(self) -> &'static str {
        match self {
            Self::Bot => "bot",
            Self::Automation => "automation",
        }
    }
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "bot" => Some(Self::Bot),
            "automation" => Some(Self::Automation),
            _ => None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Bot => "Bot",
            Self::Automation => "Automation event",
        }
    }
}

fn default_true() -> bool {
    true
}

/// Persisted webhook definition. `secret_entry_id` points at the Vault entry;
/// the secret itself never appears here, in views, in logs or in deliveries.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Webhook {
    pub id: String,
    /// Opaque, unguessable path segment almost nobody can guess: `whk_<hex>`.
    pub public_id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub enabled: bool,
    pub destination: Destination,
    /// Bot id when `destination` is `Bot`, event name when it is `Automation`.
    pub target: String,
    #[serde(default)]
    pub template: String,
    pub secret_entry_id: String,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_delivery_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_delivery_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_delivery_error: Option<String>,
}

/// Input accepted by create/update from the UI and app actions.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookInput {
    /// Empty on create; required on update.
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub destination: Destination,
    pub target: String,
    #[serde(default)]
    pub template: String,
}

impl Webhook {
    /// The path the external service posts to.
    pub fn path(&self) -> String {
        format!("/webhooks/{}", self.public_id)
    }
    /// A view safe to show to the UI and agents: no secret value or entry id.
    pub fn view(&self, base_url: Option<&str>) -> WebhookView {
        let path = self.path();
        WebhookView {
            id: self.id.clone(),
            public_id: self.public_id.clone(),
            name: self.name.clone(),
            description: self.description.clone(),
            enabled: self.enabled,
            destination: self.destination,
            target: self.target.clone(),
            template: self.template.clone(),
            path: path.clone(),
            url: base_url.map(|base| format!("{}{}", base.trim_end_matches('/'), path)),
            secret_masked: "••••••••••••".into(),
            secret_configured: !self.secret_entry_id.is_empty(),
            created_at: self.created_at,
            updated_at: self.updated_at,
            last_delivery_at: self.last_delivery_at,
            last_delivery_status: self.last_delivery_status.clone(),
            last_delivery_error: self.last_delivery_error.clone(),
        }
    }
}

/// Public view of a webhook. Secrets are always masked; `url` is filled when
/// the receiver status gives a loopback base URL.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookView {
    pub id: String,
    pub public_id: String,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    pub destination: Destination,
    pub target: String,
    pub template: String,
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub secret_masked: String,
    pub secret_configured: bool,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_delivery_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_delivery_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_delivery_error: Option<String>,
}

/// One logged delivery. `payload` is redacted and truncated; signatures and
/// secrets are never stored.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookDelivery {
    pub id: String,
    pub webhook_id: String,
    pub received_at: i64,
    pub source: String,
    /// Event name from `X-GitHub-Event` or `X-Webhook-Event`, if any.
    #[serde(default)]
    pub event: String,
    /// Idempotency key used (`X-GitHub-Delivery`, `Idempotency-Key` or body hash).
    pub delivery_key: String,
    /// received | delivered | failed | duplicate
    pub status: String,
    pub status_code: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub payload: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<i64>,
}

impl WebhookDelivery {
    pub fn status_label(&self) -> &'static str {
        match self.status.as_str() {
            "delivered" => "Delivered",
            "failed" => "Failed",
            "duplicate" => "Duplicate",
            "rate_limited" => "Rate limited",
            _ => "Received",
        }
    }
}

impl WebhookView {
    pub fn status_label(&self) -> &'static str {
        if !self.enabled {
            return "Paused";
        }
        match self.last_delivery_status.as_deref() {
            Some("delivered") => "Delivered",
            Some("failed") => "Failed",
            Some("received") | Some("accepted") => "Received",
            _ => "Active",
        }
    }
}

/// Settings of the local receiver. Loopback is the default; listening on the
/// LAN is an explicit opt-in that the UI warns about.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ServerSettings {
    pub port: u16,
    pub bind_lan: bool,
}

impl Default for ServerSettings {
    fn default() -> Self {
        Self {
            port: DEFAULT_PORT,
            bind_lan: false,
        }
    }
}

/// Live state of the local receiver, shared by the UI, agents and the tool
/// layer. `port` is the actual bound port; `fallback` says it differs from
/// the preferred one because it was busy.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ServerStatus {
    pub running: bool,
    pub port: u16,
    pub preferred_port: u16,
    pub bind_lan: bool,
    pub fallback: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Default for ServerStatus {
    fn default() -> Self {
        Self {
            running: false,
            port: 0,
            preferred_port: DEFAULT_PORT,
            bind_lan: false,
            fallback: false,
            error: None,
        }
    }
}

impl ServerStatus {
    /// `http://127.0.0.1:<port>` while running. LAN listeners still expose the
    /// loopback address locally, which is what the UI and self-test use.
    pub fn base_url(&self) -> Option<String> {
        self.running
            .then(|| format!("http://127.0.0.1:{}", self.port))
    }
    pub fn lan_url(&self) -> Option<String> {
        (self.running && self.bind_lan).then(|| format!("http://0.0.0.0:{}", self.port))
    }
}

/// A verified, accepted request handed to the app for dispatch. The secret is
/// not included.
#[derive(Clone, Debug)]
pub struct WebhookEvent {
    pub webhook: Webhook,
    pub delivery_id: String,
    pub delivery_key: String,
    pub event: String,
    pub payload: Value,
    /// Set for `text/plain` bodies; JSON bodies use `payload`.
    pub raw_text: Option<String>,
    pub source: String,
    pub received_at: i64,
    /// Redacted, truncated body preview for the delivery card.
    pub preview: String,
}
/// Outcome of asking the service to accept one authenticated request.
#[derive(Clone, Debug)]
pub enum Acceptance {
    Accepted {
        delivery: Box<WebhookDelivery>,
        /// The same idempotency key was already accepted inside its window.
        duplicate: bool,
    },
    RateLimited {
        retry_after_secs: u32,
    },
}

impl Acceptance {
    pub fn is_duplicate(&self) -> bool {
        matches!(
            self,
            Self::Accepted {
                duplicate: true,
                ..
            }
        )
    }
}

/// Unix millis helper shared by this module.
pub(crate) fn now_millis() -> i64 {
    crate::time::now_ms().min(i64::MAX as u64) as i64
}
