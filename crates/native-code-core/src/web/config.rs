//! Web search and page reading settings, persisted in versioned
//! `<data>/web.json`. API keys are never stored here: the settings keep only
//! `vault:<entry>` references resolved through the encrypted Vault when a tool
//! runs. A fresh installation defaults to DuckDuckGo + the built-in HTTP
//! reader, both of which need no key.
use serde::{Deserialize, Serialize};
use std::{
    io::Write,
    path::{Path, PathBuf},
};

pub const FILE_NAME: &str = "web.json";
pub const FORMAT_VERSION: u32 = 1;
const MAX_FILE_BYTES: u64 = 512 * 1024;

/// Built-in search providers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SearchProvider {
    #[default]
    #[serde(rename = "duckduckgo")]
    DuckDuckGo,
    /// Exa's public hosted MCP endpoint: works without a key at a free rate
    /// limit; an optional Exa API key raises it.
    ExaMcp,
    Brave,
    Serper,
    Tavily,
    Exa,
    #[serde(rename = "tinyfish")]
    TinyFish,
    /// Firecrawl's official API: the docs allow starting without a key at a
    /// lower rate limit; an API key raises it.
    Firecrawl,
}

impl SearchProvider {
    pub const ALL: [Self; 8] = [
        Self::DuckDuckGo,
        Self::ExaMcp,
        Self::Brave,
        Self::Serper,
        Self::Tavily,
        Self::Exa,
        Self::TinyFish,
        Self::Firecrawl,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::DuckDuckGo => "duckduckgo",
            Self::ExaMcp => "exa-mcp",
            Self::Brave => "brave",
            Self::Serper => "serper",
            Self::Tavily => "tavily",
            Self::Exa => "exa",
            Self::TinyFish => "tinyfish",
            Self::Firecrawl => "firecrawl",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::DuckDuckGo => "DuckDuckGo",
            Self::ExaMcp => "Exa MCP",
            Self::Brave => "Brave Search",
            Self::Serper => "Serper",
            Self::Tavily => "Tavily",
            Self::Exa => "Exa",
            Self::TinyFish => "TinyFish",
            Self::Firecrawl => "Firecrawl",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        let id = id.trim();
        Self::ALL.into_iter().find(|provider| provider.id() == id)
    }

    /// The provider cannot work without an API key.
    pub fn requires_key(self) -> bool {
        matches!(
            self,
            Self::Brave | Self::Serper | Self::Tavily | Self::Exa | Self::TinyFish
        )
    }

    /// Whether a Vault key reference makes sense for this provider (either
    /// required or optional to lift the free tier's limits).
    pub fn accepts_key(self) -> bool {
        self != Self::DuckDuckGo
    }

    /// Whether the provider requires a paid/keyed plan, is optional, or is
    /// fully keyless. Used by Settings to show "No key" vs "API key".
    pub fn access(self) -> ProviderAccess {
        if self.requires_key() {
            ProviderAccess::Required
        } else if self.accepts_key() {
            ProviderAccess::Optional
        } else {
            ProviderAccess::Free
        }
    }

    /// Human hint for the Vault key reference field.
    pub fn key_hint(self) -> Option<&'static str> {
        match self {
            Self::DuckDuckGo => None,
            Self::ExaMcp => Some(
                "Optional: an Exa API key raises the free rate limit of the hosted MCP endpoint.",
            ),
            Self::Brave => Some("Brave Search API key (stored in the Vault)."),
            Self::Serper => Some("Serper API key (stored in the Vault)."),
            Self::Tavily => Some("Tavily API key (stored in the Vault)."),
            Self::Exa => Some("Exa API key (stored in the Vault)."),
            Self::TinyFish => Some("TinyFish API key (stored in the Vault)."),
            Self::Firecrawl => Some(
                "Optional: Firecrawl works without a key at a lower rate limit; add one for higher limits.",
            ),
        }
    }

    /// Vault reference slot this provider reads (empty for keyless ones).
    pub fn key_ref(self, keys: &ProviderKeys) -> &str {
        match self {
            Self::DuckDuckGo => "",
            Self::ExaMcp | Self::Exa => &keys.exa,
            Self::Brave => &keys.brave,
            Self::Serper => &keys.serper,
            Self::Tavily => &keys.tavily,
            Self::TinyFish => &keys.tinyfish,
            Self::Firecrawl => &keys.firecrawl,
        }
    }

    /// The Vault reference field name used when saving keys.
    pub fn key_slot(self) -> Option<KeySlot> {
        match self {
            Self::DuckDuckGo => None,
            Self::ExaMcp | Self::Exa => Some(KeySlot::Exa),
            Self::Brave => Some(KeySlot::Brave),
            Self::Serper => Some(KeySlot::Serper),
            Self::Tavily => Some(KeySlot::Tavily),
            Self::TinyFish => Some(KeySlot::TinyFish),
            Self::Firecrawl => Some(KeySlot::Firecrawl),
        }
    }
}

/// Built-in page reading providers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FetchProvider {
    /// Built-in HTTP reader (no key, no JavaScript).
    #[default]
    Http,
    Firecrawl,
    Tavily,
    Exa,
    /// Exa's hosted MCP fetch tool (works without a key at a free rate limit).
    ExaMcp,
    Jina,
}

impl FetchProvider {
    pub const ALL: [Self; 6] = [
        Self::Http,
        Self::Firecrawl,
        Self::Tavily,
        Self::Exa,
        Self::ExaMcp,
        Self::Jina,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Firecrawl => "firecrawl",
            Self::Tavily => "tavily",
            Self::Exa => "exa",
            Self::ExaMcp => "exa-mcp",
            Self::Jina => "jina",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Http => "Built-in HTTP",
            Self::Firecrawl => "Firecrawl",
            Self::Tavily => "Tavily",
            Self::Exa => "Exa",
            Self::ExaMcp => "Exa MCP",
            Self::Jina => "Jina Reader",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        let id = id.trim();
        Self::ALL.into_iter().find(|provider| provider.id() == id)
    }

    pub fn requires_key(self) -> bool {
        matches!(self, Self::Tavily | Self::Exa)
    }

    pub fn accepts_key(self) -> bool {
        self != Self::Http
    }

    pub fn access(self) -> ProviderAccess {
        if self.requires_key() {
            ProviderAccess::Required
        } else if self.accepts_key() {
            ProviderAccess::Optional
        } else {
            ProviderAccess::Free
        }
    }

    pub fn key_hint(self) -> Option<&'static str> {
        match self {
            Self::Http => None,
            Self::Firecrawl => Some(
                "Optional: Firecrawl works without a key at a lower rate limit; add one for higher limits.",
            ),
            Self::Tavily => Some("Tavily API key (stored in the Vault)."),
            Self::Exa => Some("Exa API key (stored in the Vault)."),
            Self::ExaMcp => Some(
                "Optional: an Exa API key raises the free rate limit of the hosted MCP endpoint.",
            ),
            Self::Jina => Some(
                "Optional: Jina Reader works without a key at a lower rate limit; an API key raises it.",
            ),
        }
    }

    pub fn key_ref(self, keys: &ProviderKeys) -> &str {
        match self {
            Self::Http => "",
            Self::Firecrawl => &keys.firecrawl,
            Self::Tavily => &keys.tavily,
            Self::Exa | Self::ExaMcp => &keys.exa,
            Self::Jina => &keys.jina,
        }
    }

    pub fn key_slot(self) -> Option<KeySlot> {
        match self {
            Self::Http => None,
            Self::Firecrawl => Some(KeySlot::Firecrawl),
            Self::Tavily => Some(KeySlot::Tavily),
            Self::Exa | Self::ExaMcp => Some(KeySlot::Exa),
            Self::Jina => Some(KeySlot::Jina),
        }
    }
}

/// How a provider authenticates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderAccess {
    /// No key needed and none accepted.
    Free,
    /// Works without a key; a key raises limits.
    Optional,
    /// Requires an API key stored in the Vault.
    Required,
}

impl ProviderAccess {
    pub fn short_label(self) -> &'static str {
        match self {
            Self::Free => "No key",
            Self::Optional => "Optional key",
            Self::Required => "API key",
        }
    }
}

/// One Vault key reference per provider family.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeySlot {
    Brave,
    Serper,
    Tavily,
    Exa,
    TinyFish,
    Firecrawl,
    Jina,
}

impl KeySlot {
    pub const ALL: [Self; 7] = [
        Self::Brave,
        Self::Serper,
        Self::Tavily,
        Self::Exa,
        Self::TinyFish,
        Self::Firecrawl,
        Self::Jina,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Brave => "brave",
            Self::Serper => "serper",
            Self::Tavily => "tavily",
            Self::Exa => "exa",
            Self::TinyFish => "tinyfish",
            Self::Firecrawl => "firecrawl",
            Self::Jina => "jina",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Brave => "Brave Search",
            Self::Serper => "Serper",
            Self::Tavily => "Tavily",
            Self::Exa => "Exa",
            Self::TinyFish => "TinyFish",
            Self::Firecrawl => "Firecrawl",
            Self::Jina => "Jina Reader",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProviderKeys {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub brave: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub serper: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tavily: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub exa: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tinyfish: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub firecrawl: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub jina: String,
}

impl ProviderKeys {
    pub fn get(&self, slot: KeySlot) -> &str {
        match slot {
            KeySlot::Brave => &self.brave,
            KeySlot::Serper => &self.serper,
            KeySlot::Tavily => &self.tavily,
            KeySlot::Exa => &self.exa,
            KeySlot::TinyFish => &self.tinyfish,
            KeySlot::Firecrawl => &self.firecrawl,
            KeySlot::Jina => &self.jina,
        }
    }

    pub fn set(&mut self, slot: KeySlot, value: String) {
        match slot {
            KeySlot::Brave => self.brave = value,
            KeySlot::Serper => self.serper = value,
            KeySlot::Tavily => self.tavily = value,
            KeySlot::Exa => self.exa = value,
            KeySlot::TinyFish => self.tinyfish = value,
            KeySlot::Firecrawl => self.firecrawl = value,
            KeySlot::Jina => self.jina = value,
        }
    }

    fn normalize(&mut self) {
        for value in [
            &mut self.brave,
            &mut self.serper,
            &mut self.tavily,
            &mut self.exa,
            &mut self.tinyfish,
            &mut self.firecrawl,
            &mut self.jina,
        ] {
            let trimmed = value.trim().to_owned();
            *value = trimmed;
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub search_provider: SearchProvider,
    pub fetch_provider: FetchProvider,
    pub keys: ProviderKeys,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            search_provider: SearchProvider::DuckDuckGo,
            fetch_provider: FetchProvider::Http,
            keys: ProviderKeys::default(),
        }
    }
}

impl Config {
    pub fn normalized(mut self) -> Self {
        self.keys.normalize();
        self
    }

    pub fn validate(&self) -> Result<(), String> {
        for slot in KeySlot::ALL {
            let reference = self.keys.get(slot);
            if reference.is_empty() {
                continue;
            }
            crate::engines::vault_reference(reference)
                .map_err(|_| {
                    format!(
                        "{} key must be a Vault reference (vault:<entry>); literal secrets are not allowed.",
                        slot.label()
                    )
                })?;
        }
        Ok(())
    }

    /// The built-in providers need no configuration, so a valid config is
    /// always usable.
    pub fn available(&self) -> bool {
        self.validate().is_ok()
    }

    pub fn search_reference(&self, provider: SearchProvider) -> &str {
        provider.key_ref(&self.keys)
    }

    pub fn fetch_reference(&self, provider: FetchProvider) -> &str {
        provider.key_ref(&self.keys)
    }

    /// Whether the provider can run as configured (required key present).
    pub fn search_ready(&self, provider: SearchProvider) -> bool {
        !provider.requires_key() || !self.search_reference(provider).is_empty()
    }

    pub fn fetch_ready(&self, provider: FetchProvider) -> bool {
        !provider.requires_key() || !self.fetch_reference(provider).is_empty()
    }

    pub fn search_configured(&self) -> bool {
        self.search_ready(self.search_provider)
    }

    pub fn fetch_configured(&self) -> bool {
        self.fetch_ready(self.fetch_provider)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigFile {
    version: u32,
    config: Config,
}

pub fn path(root: &Path) -> PathBuf {
    root.join(FILE_NAME)
}

/// Loads and validates `<root>/web.json`; a missing file is the default
/// configuration (DuckDuckGo + built-in HTTP reader).
pub fn load_at(root: &Path) -> Result<Config, String> {
    let file = path(root);
    let bytes = match std::fs::read(&file) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Config::default());
        }
        Err(error) => return Err(format!("Cannot read {}: {error}", file.display())),
    };
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(format!(
            "{} is larger than {} KiB; refusing to load it.",
            file.display(),
            MAX_FILE_BYTES / 1024
        ));
    }
    let text =
        String::from_utf8(bytes).map_err(|_| format!("{} is not valid UTF-8.", file.display()))?;
    let text = text.trim_start_matches('\u{feff}');
    let parsed: ConfigFile = serde_json::from_str(text)
        .map_err(|error| format!("Invalid {}: {error}", file.display()))?;
    if parsed.version != FORMAT_VERSION {
        return Err(format!(
            "{} uses unsupported version {}; this build supports version {FORMAT_VERSION}.",
            file.display(),
            parsed.version
        ));
    }
    let config = parsed.config.normalized();
    config
        .validate()
        .map_err(|error| format!("Invalid {}: {error}", file.display()))?;
    Ok(config)
}

/// Atomically writes the versioned configuration after validation, so literal
/// secrets can never reach disk.
pub fn save_at(root: &Path, config: &Config) -> Result<(), String> {
    let config = config.clone().normalized();
    config.validate()?;
    std::fs::create_dir_all(root)
        .map_err(|error| format!("Cannot create {}: {error}", root.display()))?;
    let payload = ConfigFile {
        version: FORMAT_VERSION,
        config,
    };
    let text = serde_json::to_vec_pretty(&payload).map_err(|error| error.to_string())?;
    let file = path(root);
    let temporary = file.with_extension("json.tmp");
    {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut handle = options
            .open(&temporary)
            .map_err(|error| format!("Cannot write {}: {error}", temporary.display()))?;
        handle
            .write_all(&text)
            .map_err(|error| format!("Cannot write {}: {error}", temporary.display()))?;
        handle
            .sync_all()
            .map_err(|error| format!("Cannot sync {}: {error}", temporary.display()))?;
    }
    std::fs::rename(&temporary, &file)
        .map_err(|error| format!("Cannot replace {}: {error}", file.display()))?;
    Ok(())
}
