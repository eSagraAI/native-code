//! Image generation settings, persisted in versioned `<data>/images.json`.
//! API keys are never stored here: the settings keep only a `vault:<entry>`
//! reference resolved through the encrypted Vault when a tool runs.
use serde::{Deserialize, Serialize};
use std::{
    io::Write,
    path::{Path, PathBuf},
};

pub const FILE_NAME: &str = "images.json";
pub const FORMAT_VERSION: u32 = 1;
const MAX_FILE_BYTES: u64 = 512 * 1024;
pub const MAX_PER_TURN_MIN: u32 = 1;
pub const MAX_PER_TURN_MAX: u32 = 10;
pub const MAX_PER_CALL_MIN: u32 = 1;
pub const MAX_PER_CALL_MAX: u32 = 4;
pub const DEFAULT_MAX_PER_TURN: u32 = 4;
pub const DEFAULT_MAX_PER_CALL: u32 = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    #[default]
    OpenAi,
    OpenRouter,
    Gemini,
}

impl Provider {
    pub const ALL: [Self; 3] = [Self::OpenAi, Self::OpenRouter, Self::Gemini];

    pub fn id(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::OpenRouter => "openrouter",
            Self::Gemini => "gemini",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::OpenAi => "OpenAI Images",
            Self::OpenRouter => "OpenRouter",
            Self::Gemini => "Google Gemini",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|provider| provider.id() == id)
    }

    pub fn default_model(self) -> &'static str {
        match self {
            Self::OpenAi => "gpt-image-1",
            Self::OpenRouter => "google/gemini-2.5-flash-image",
            Self::Gemini => "gemini-2.5-flash-image",
        }
    }

    pub fn default_base_url(self) -> &'static str {
        match self {
            Self::OpenAi => "https://api.openai.com/v1",
            Self::OpenRouter => "https://openrouter.ai/api/v1",
            Self::Gemini => "https://generativelanguage.googleapis.com",
        }
    }

    pub fn key_hint(self) -> &'static str {
        match self {
            Self::OpenAi => "OpenAI API key (stored in the Vault)",
            Self::OpenRouter => "OpenRouter API key (stored in the Vault)",
            Self::Gemini => "Google AI Studio API key (stored in the Vault)",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Off until the user enables it in Settings -> Images.
    pub enabled: bool,
    pub provider: Provider,
    /// Empty means the provider's default model.
    pub model: String,
    /// `vault:<entry>` reference, empty when not configured.
    pub api_key_ref: String,
    /// Optional endpoint override (proxies or local test servers).
    pub base_url: String,
    /// Images allowed across one agent turn, 1-10.
    pub max_per_turn: u32,
    /// Images allowed in a single tool call, 1-4.
    pub max_per_call: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: Provider::OpenAi,
            model: String::new(),
            api_key_ref: String::new(),
            base_url: String::new(),
            max_per_turn: DEFAULT_MAX_PER_TURN,
            max_per_call: DEFAULT_MAX_PER_CALL,
        }
    }
}

impl Config {
    pub fn normalized(mut self) -> Self {
        self.model = self.model.trim().to_owned();
        self.api_key_ref = self.api_key_ref.trim().to_owned();
        self.base_url = self.base_url.trim().to_owned();
        self
    }

    pub fn effective_model(&self) -> String {
        let model = self.model.trim();
        if model.is_empty() {
            self.provider.default_model().to_owned()
        } else {
            model.to_owned()
        }
    }

    pub fn effective_base_url(&self) -> String {
        let base = self.base_url.trim();
        if base.is_empty() {
            self.provider
                .default_base_url()
                .trim_end_matches('/')
                .to_owned()
        } else {
            base.trim_end_matches('/').to_owned()
        }
    }

    pub fn configured(&self) -> bool {
        !self.api_key_ref.trim().is_empty()
    }

    /// Whether a turn should receive the image tools: enabled, a Vault
    /// reference present and a valid configuration.
    pub fn available(&self) -> bool {
        self.enabled && self.configured() && self.validate().is_ok()
    }

    pub fn validate(&self) -> Result<(), String> {
        let model = self.model.trim();
        if model.len() > 120 || model.chars().any(char::is_control) {
            return Err("Model must be at most 120 characters without control characters.".into());
        }
        let reference = self.api_key_ref.trim();
        if !reference.is_empty() {
            crate::engines::vault_reference(reference)?;
        }
        let base = self.base_url.trim();
        if !base.is_empty() {
            if base.len() > 500 || base.chars().any(|c| c.is_whitespace() || c.is_control()) {
                return Err(
                    "Base URL must be a single http(s) URL of at most 500 characters.".into(),
                );
            }
            let parsed = url::Url::parse(base)
                .map_err(|_| "Base URL must be a valid http(s) URL.".to_string())?;
            if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
                return Err(
                    "Base URL must start with https:// (or http:// for a local proxy).".into(),
                );
            }
            if !parsed.username().is_empty() || parsed.password().is_some() {
                return Err("Base URL cannot embed credentials; keep keys in the Vault.".into());
            }
        }
        if !(MAX_PER_TURN_MIN..=MAX_PER_TURN_MAX).contains(&self.max_per_turn) {
            return Err(format!(
                "Max images per turn must be between {MAX_PER_TURN_MIN} and {MAX_PER_TURN_MAX}."
            ));
        }
        if !(MAX_PER_CALL_MIN..=MAX_PER_CALL_MAX).contains(&self.max_per_call) {
            return Err(format!(
                "Max images per call must be between {MAX_PER_CALL_MIN} and {MAX_PER_CALL_MAX}."
            ));
        }
        Ok(())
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

/// Loads and validates `<root>/images.json`; a missing file is the off-by-
/// default configuration.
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
/// secrets or out-of-range limits can never reach disk.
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
