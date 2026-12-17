//! Provider connections, persisted beside the app's other services.
//!
//! The file holds the API keys, so it is written atomically with `0600` on
//! Unix; on Windows it inherits the user's profile ACLs. Secrets never leave
//! this module: [`ProviderConfig::view`] exposes only whether a key exists and
//! its last four characters.
use super::types::{ProviderId, ProviderView};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fmt,
    io::Write,
    path::{Path, PathBuf},
};

pub const FILE: &str = "providers.json";
const VERSION: u32 = 1;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderConfig {
    #[serde(default = "enabled_default")]
    pub enabled: bool,
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub base_url: String,
    /// The host used for per-sandbox work, when the provider separates it.
    #[serde(default)]
    pub data_url: String,
    #[serde(default)]
    pub region: String,
    #[serde(default)]
    pub template: String,
}

fn enabled_default() -> bool {
    true
}

impl Default for ProviderConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            api_key: String::new(),
            base_url: String::new(),
            data_url: String::new(),
            region: String::new(),
            template: String::new(),
        }
    }
}

impl fmt::Debug for ProviderConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProviderConfig")
            .field("enabled", &self.enabled)
            .field("api_key", &self.redacted())
            .field("base_url", &self.base_url)
            .field("data_url", &self.data_url)
            .field("region", &self.region)
            .field("template", &self.template)
            .finish()
    }
}

impl ProviderConfig {
    pub fn with_key(api_key: impl Into<String>) -> Self {
        Self {
            enabled: true,
            api_key: api_key.into(),
            ..Default::default()
        }
    }

    pub fn configured(&self) -> bool {
        !self.api_key.trim().is_empty()
    }

    /// The base URL to call: the user's override, else the provider's default.
    pub fn endpoint(&self, provider: ProviderId) -> String {
        let base = self.base_url.trim();
        let base = if base.is_empty() {
            provider.default_base_url()
        } else {
            base
        };
        base.trim_end_matches('/').to_owned()
    }

    /// The per-sandbox host to call, or the provider's default.
    pub fn data_endpoint(&self, provider: ProviderId) -> String {
        let base = self.data_url.trim();
        let base = if base.is_empty() {
            provider.default_data_url()
        } else {
            base
        };
        base.trim_end_matches('/').to_owned()
    }

    pub fn redacted(&self) -> String {
        let key = self.api_key.trim();
        if key.is_empty() {
            String::new()
        } else if key.chars().count() <= 4 {
            "••••".into()
        } else {
            format!("••••{}", tail(key))
        }
    }

    pub fn view(&self, provider: ProviderId) -> ProviderView {
        let key = self.api_key.trim();
        ProviderView {
            id: provider,
            label: provider.label().into(),
            tagline: provider.tagline().into(),
            docs_url: provider.docs_url().into(),
            enabled: self.enabled,
            has_key: !key.is_empty(),
            key_tail: (!key.is_empty()).then(|| tail(key)),
            base_url: self.endpoint(provider),
            default_base_url: provider.default_base_url().into(),
            data_url: self.data_endpoint(provider),
            default_data_url: provider.default_data_url().into(),
            data_hint: provider.data_hint().map(str::to_owned),
            region: self.region.clone(),
            template: self.template.clone(),
            key_hint: provider.key_hint().into(),
            region_hint: provider.region_hint().map(str::to_owned),
            template_hint: provider.template_hint().map(str::to_owned),
            monogram: provider.monogram().into(),
            accent: provider.accent(),
        }
    }
}

fn tail(key: &str) -> String {
    key.chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect()
}

/// The whole set of connections. A provider without an entry is simply not
/// connected.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub providers: BTreeMap<String, ProviderConfig>,
}

impl Config {
    pub fn get(&self, provider: ProviderId) -> Option<&ProviderConfig> {
        self.providers.get(provider.id())
    }

    pub fn connected(&self, provider: ProviderId) -> Option<&ProviderConfig> {
        self.get(provider).filter(|config| config.configured())
    }

    pub fn set(&mut self, provider: ProviderId, config: ProviderConfig) {
        self.version = VERSION;
        self.providers.insert(provider.id().into(), config);
    }

    pub fn remove(&mut self, provider: ProviderId) -> bool {
        self.providers.remove(provider.id()).is_some()
    }

    /// Every provider in catalog order, connected or not.
    pub fn views(&self) -> Vec<ProviderView> {
        ProviderId::ALL
            .into_iter()
            .map(|provider| {
                self.get(provider)
                    .cloned()
                    .unwrap_or_else(|| ProviderConfig {
                        enabled: true,
                        ..Default::default()
                    })
                    .view(provider)
            })
            .collect()
    }

    pub fn path(root: &Path) -> PathBuf {
        root.join(FILE)
    }

    /// Reads the saved connections. A missing file is an empty catalog; a
    /// corrupt one keeps the file untouched and starts empty, which the service
    /// reports as a notice instead of overwriting what the user had.
    pub fn load(root: &Path) -> Result<Self, String> {
        let path = Self::path(root);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => return Err(format!("Cannot read {}: {error}", path.display())),
        };
        serde_json::from_str(&text).map_err(|error| {
            format!(
                "{} is not valid JSON: {error}. Fix or remove it; connections were left untouched.",
                path.display()
            )
        })
    }

    pub fn save(&self, root: &Path) -> Result<(), String> {
        std::fs::create_dir_all(root).map_err(|error| error.to_string())?;
        let path = Self::path(root);
        let text = serde_json::to_string_pretty(self).map_err(|error| error.to_string())?;
        let temporary = path.with_extension("json.tmp");
        {
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options
                .open(&temporary)
                .map_err(|error| format!("Cannot write {}: {error}", temporary.display()))?;
            file.write_all(text.as_bytes())
                .map_err(|error| error.to_string())?;
            file.sync_all().map_err(|error| error.to_string())?;
        }
        std::fs::rename(&temporary, &path)
            .map_err(|error| format!("Cannot replace {}: {error}", path.display()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn missing_file_is_an_empty_catalog() {
        let dir = root();
        let config = Config::load(dir.path()).unwrap();
        assert!(config.providers.is_empty());
        assert_eq!(config.views().len(), ProviderId::ALL.len());
        assert!(config.views().iter().all(|view| !view.has_key));
    }

    #[test]
    fn connections_round_trip_and_the_key_stays_out_of_views() {
        let dir = root();
        let mut config = Config::default();
        config.set(
            ProviderId::Instabox,
            ProviderConfig {
                api_key: "ibk_1234567890abcdef".into(),
                region: "eu".into(),
                ..ProviderConfig::with_key("ibk_1234567890abcdef")
            },
        );
        config.save(dir.path()).unwrap();
        let loaded = Config::load(dir.path()).unwrap();
        let saved = loaded.get(ProviderId::Instabox).unwrap();
        assert_eq!(saved.api_key, "ibk_1234567890abcdef");
        assert_eq!(
            saved.endpoint(ProviderId::Instabox),
            "https://api.instabox.sh/v1"
        );
        let view = loaded
            .views()
            .into_iter()
            .find(|view| view.id == ProviderId::Instabox)
            .unwrap();
        assert!(view.has_key);
        assert_eq!(view.key_tail.as_deref(), Some("cdef"));
        let json = serde_json::to_string(&view).unwrap();
        assert!(!json.contains("1234567890abcdef"));
        assert!(format!("{saved:?}").contains("••••cdef"));
        assert!(!format!("{saved:?}").contains("1234567890abcdef"));
    }

    #[test]
    fn base_url_overrides_are_trimmed_and_corrupt_files_are_reported() {
        let dir = root();
        let mut config = Config::default();
        config.set(
            ProviderId::Instabox,
            ProviderConfig {
                base_url: "https://instabox.internal/api/".into(),
                ..ProviderConfig::with_key("key")
            },
        );
        assert_eq!(
            config
                .get(ProviderId::Instabox)
                .unwrap()
                .endpoint(ProviderId::Instabox),
            "https://instabox.internal/api"
        );
        config.save(dir.path()).unwrap();
        std::fs::write(Config::path(dir.path()), "{not json").unwrap();
        let error = Config::load(dir.path()).unwrap_err();
        assert!(error.contains("Fix or remove"));
        assert_eq!(
            std::fs::read_to_string(Config::path(dir.path())).unwrap(),
            "{not json"
        );
    }

    #[test]
    fn removing_a_connection_clears_it() {
        let mut config = Config::default();
        config.set(ProviderId::Instabox, ProviderConfig::with_key("ibk_key"));
        assert!(config.remove(ProviderId::Instabox));
        assert!(!config.remove(ProviderId::Instabox));
        assert!(config.connected(ProviderId::Instabox).is_none());
    }

    #[test]
    fn legacy_provider_entries_are_ignored_but_preserved() {
        let dir = root();
        std::fs::write(
            Config::path(dir.path()),
            r#"{"version":1,"providers":{"boat":{"api_key":"old"},"instabox":{"api_key":"ibk_live"}}}"#,
        )
        .unwrap();
        let config = Config::load(dir.path()).unwrap();
        assert_eq!(config.views().len(), 1);
        assert_eq!(config.views()[0].id, ProviderId::Instabox);
        assert!(config.connected(ProviderId::Instabox).is_some());
    }
}
