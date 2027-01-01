//! Public data shapes shared by the connectors service, the UI, the bridge and
//! the tests. No type here ever holds a secret value.
use serde::{Deserialize, Serialize};

/// Stable local user id used for every Composio session and connected
/// account. The docs advise against `default` and unstable identifiers; this
/// desktop app has a single local user, so a fixed project-local id is safe
/// and keeps connections across restarts.
pub const USER_ID: &str = "native-code-desktop";
pub const COMPOSIO_API_KEY_ENTRY: &str = "Composio API key";
pub const CLOUDFLARE_API_TOKEN_ENTRY: &str = "Cloudflare API token";
pub const CLOUDFLARE_VAULT_TAG: &str = "cloudflare";
pub const COMPOSIO_VAULT_TAG: &str = "connectors";
pub const COMPOSIO_DEFAULT_BASE: &str = "https://backend.composio.dev/api/v3.1";
pub const COMPOSIO_BASE_ENV: &str = "NATIVE_CODE_COMPOSIO_BASE_URL";
pub const CATALOG_CACHE_FILE: &str = "catalog-cache.json";
pub const CATALOG_TTL_MS: u64 = 24 * 60 * 60 * 1000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BackendPreference {
    #[default]
    Auto,
    Direct,
    Composio,
}

impl BackendPreference {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Direct, Self::Composio];

    pub fn id(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Direct => "direct",
            Self::Composio => "composio",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Direct => "Direct MCP",
            Self::Composio => "Composio",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "direct" | "mcp" | "direct_mcp" => Some(Self::Direct),
            "composio" => Some(Self::Composio),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    Direct,
    Composio,
}

impl Backend {
    pub fn id(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Composio => "composio",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Direct => "Direct MCP",
            Self::Composio => "Composio",
        }
    }
}

/// One connected account for an app, safe to render or return to a model.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountView {
    pub id: String,
    pub label: String,
    pub alias: Option<String>,
    pub display_name: Option<String>,
    pub status: String,
    pub active: bool,
    pub disabled: bool,
}

/// One app as the UI and agents see it. Status labels are derived in the UI
/// and in [`AppView::status_label`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppView {
    pub id: String,
    pub name: String,
    pub category: String,
    pub category_label: String,
    pub description: String,
    pub monogram: String,
    pub accent: u32,
    pub composio_slug: String,
    pub direct_supported: bool,
    pub preference: BackendPreference,
    pub direct_ready: bool,
    pub direct_detail: String,
    pub composio_connected: bool,
    /// Label of the active Composio account (kept for existing callers).
    pub composio_account: Option<String>,
    /// Id of the active Composio account.
    pub composio_account_id: Option<String>,
    /// Every connected account for this toolkit, with the active one flagged.
    #[serde(default)]
    pub composio_accounts: Vec<AccountView>,
    /// True for curated apps; false for remote catalog entries.
    #[serde(default)]
    pub featured: bool,
    /// Optional catalog logo URL (kept as data for remote entries).
    #[serde(default)]
    pub logo_url: Option<String>,
    /// The backend chosen for this app (even when not connected yet).
    pub effective_backend: Option<Backend>,
    /// True when the preferred direct backend was unavailable and Composio is
    /// being used instead.
    pub fallback: bool,
    pub connected: bool,
}

impl AppView {
    pub fn status_label(&self) -> &'static str {
        if !self.connected {
            "Not connected"
        } else if self.effective_backend == Some(Backend::Direct) {
            "Connected (MCP direct)"
        } else {
            "Connected via Composio"
        }
    }
}

/// Direct-MCP detection summary, safe to render or return to a model.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectStatusView {
    pub github_ready: bool,
    pub github_source: Option<String>,
    pub github_hint: String,
    pub google_ready: bool,
    pub google_source: Option<String>,
    pub google_adc: Option<String>,
    pub google_gcloud: bool,
    pub google_hint: String,
    pub cloudflare_ready: bool,
    pub cloudflare_source: Option<String>,
    pub cloudflare_hint: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub apps: Vec<AppView>,
    pub direct: DirectStatusView,
    pub composio_key_saved: bool,
    #[serde(default)]
    pub cloudflare_token_saved: bool,
    pub composio_ready: bool,
    pub composio_error: Option<String>,
    pub user_id: String,
    /// Number of remote toolkit entries present in the cached catalog.
    #[serde(default)]
    pub catalog_remote_apps: usize,
    /// When the cached remote catalog was fetched, in Unix milliseconds.
    #[serde(default)]
    pub catalog_fetched_at_ms: Option<u64>,
    /// True when the cache is missing or older than the TTL.
    #[serde(default)]
    pub catalog_stale: bool,
    /// Last catalog refresh/load failure; curated/cached apps still render.
    #[serde(default)]
    pub catalog_error: Option<String>,
}

/// A direct MCP server descriptor safe to put in the provider environment:
/// it names the environment variable holding each credential instead of
/// embedding the secret. Provider helpers expand the values into the
/// ephemeral per-turn MCP configuration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "transport", rename_all = "lowercase")]
pub enum DirectServer {
    Http {
        name: String,
        url: String,
        bearer_env: String,
    },
    Stdio {
        name: String,
        command: String,
        args: Vec<String>,
        env: Vec<String>,
    },
}

impl DirectServer {
    pub fn name(&self) -> &str {
        match self {
            Self::Http { name, .. } | Self::Stdio { name, .. } => name,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ConnectOutcome {
    OAuth {
        app: String,
        redirect_url: String,
        connected_account_id: String,
        session_id: String,
    },
    Direct {
        app: String,
        detail: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionParameter {
    pub name: String,
    pub kind: String,
    pub required: bool,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionSummary {
    pub slug: String,
    pub name: String,
    pub toolkit: String,
    pub description: String,
    pub required: Vec<String>,
    pub parameters: Vec<ActionParameter>,
    pub tags: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionSearch {
    pub backend: Backend,
    pub actions: Vec<ActionSummary>,
    pub app: Option<String>,
    pub app_name: Option<String>,
    pub note: Option<String>,
    pub tools: Vec<String>,
}

/// One app in the cached connector catalog (curated + cached remote), used by
/// selectors such as the automation app-event editor without network calls.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogAppView {
    pub id: String,
    pub name: String,
    pub composio_slug: String,
    pub category: String,
    pub category_label: String,
    pub monogram: String,
    pub accent: u32,
    pub featured: bool,
}

/// One config field from a Composio trigger type's JSON schema.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriggerConfigField {
    pub name: String,
    pub kind: String,
    pub required: bool,
    pub description: String,
}

/// Normalized Composio trigger type (metadata only, never credentials).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriggerTypeView {
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub toolkit: String,
    #[serde(default)]
    pub types: Vec<String>,
    #[serde(default)]
    pub requires_webhook_endpoint_setup: bool,
    #[serde(default)]
    pub config_fields: Vec<TriggerConfigField>,
}

impl TriggerTypeView {
    pub fn required_fields(&self) -> Vec<String> {
        self.config_fields
            .iter()
            .filter(|field| field.required)
            .map(|field| field.name.clone())
            .collect()
    }
    pub fn delivery_label(&self) -> &'static str {
        match self.types.as_slice() {
            [kind, ..] if kind == "poll" => "Polling",
            [kind, ..] if kind == "webhook" => "Webhook",
            _ => "Automatic",
        }
    }
}

/// Result of listing trigger types for one app, including cache metadata and
/// any refresh error when stale data was served.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriggerTypesResult {
    pub app: String,
    pub toolkit: String,
    pub triggers: Vec<TriggerTypeView>,
    #[serde(default)]
    pub fetched_at_ms: Option<u64>,
    #[serde(default)]
    pub stale: bool,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectedAccount {
    pub id: String,
    pub toolkit: String,
    pub status: String,
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub word_id: Option<String>,
    #[serde(default)]
    pub disabled: bool,
}

impl ConnectedAccount {
    pub fn is_active(&self) -> bool {
        self.status.eq_ignore_ascii_case("ACTIVE") && !self.disabled
    }

    /// User label first (alias), then provider display name, then Composio's
    /// human-friendly word id; the raw id is the last fallback.
    pub fn label(&self) -> String {
        for value in [&self.alias, &self.display_name, &self.word_id] {
            if let Some(value) = value.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
                return value.to_owned();
            }
        }
        self.id.clone()
    }

    /// Matches an id or label/alias case-insensitively.
    pub fn matches(&self, query: &str) -> bool {
        let query = query.trim();
        if query.is_empty() {
            return false;
        }
        self.id.eq_ignore_ascii_case(query)
            || self
                .alias
                .as_deref()
                .is_some_and(|value| value.trim().eq_ignore_ascii_case(query))
            || self
                .display_name
                .as_deref()
                .is_some_and(|value| value.trim().eq_ignore_ascii_case(query))
            || self
                .word_id
                .as_deref()
                .is_some_and(|value| value.trim().eq_ignore_ascii_case(query))
    }
}
