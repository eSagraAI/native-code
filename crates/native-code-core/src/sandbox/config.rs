//! Provider connections, persisted beside the app's other services.
//!
//! `providers.json` keeps only non-secret metadata: enabled, URLs, region,
//! template and the Vault entry reference. API keys live in the encrypted Vault
//! (`sandbox` + `provider:<id>` tags). Legacy plaintext `api_key` fields are
//! read only to migrate them on load/save and are never serialized;
//! [`ProviderConfig::with_key`] remains for tests and in-memory migration.
use super::types::{ProviderId, ProviderView};
use crate::vault::{EntryInput, EntryKind, EntryView, Scope, VaultService};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fmt,
    io::Write,
    path::{Path, PathBuf},
};
use zeroize::{Zeroize, Zeroizing};

pub const FILE: &str = "providers.json";
const VERSION: u32 = 1;
pub(crate) const VAULT_TAG: &str = "sandbox";

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderConfig {
    #[serde(default = "enabled_default")]
    pub enabled: bool,
    /// Legacy/in-memory key, accepted when reading old files and by test
    /// constructors. Never serialized; [`Config::migrate_legacy_keys`] moves it
    /// to the Vault and zeroes it.
    #[serde(default, skip_serializing)]
    pub api_key: String,
    /// Non-secret reference to the Vault entry that stores the key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_entry_id: Option<String>,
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
        let key = String::new();
        Self {
            enabled: true,
            api_key: key,
            key_entry_id: None,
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
            .field("key_entry_id", &self.key_entry_id)
            .field("base_url", &self.base_url)
            .field("data_url", &self.data_url)
            .field("region", &self.region)
            .field("template", &self.template)
            .finish()
    }
}

impl ProviderConfig {
    pub fn with_key(key: impl Into<String>) -> Self {
        let key = key.into();
        Self {
            enabled: true,
            api_key: key,
            ..Default::default()
        }
    }

    pub fn configured(&self) -> bool {
        !self.api_key.trim().is_empty() || self.key_entry_id.is_some()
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
        let has_key = !key.is_empty() || self.key_entry_id.is_some();
        let key_tail = (!key.is_empty()).then(|| tail(key));
        self.view_with(provider, has_key, key_tail)
    }

    /// Builds the UI view from explicit key metadata resolved by the service.
    pub fn view_with(
        &self,
        provider: ProviderId,
        has_key: bool,
        key_tail: Option<String>,
    ) -> ProviderView {
        ProviderView {
            id: provider,
            label: provider.label().into(),
            tagline: provider.tagline().into(),
            docs_url: provider.docs_url().into(),
            enabled: self.enabled,
            has_key,
            key_tail: has_key.then_some(key_tail).flatten(),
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

pub(crate) fn tail(key: &str) -> String {
    key.chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect()
}

fn key_entry_identity(provider: &str) -> (String, String, String) {
    let label = ProviderId::from_id(provider)
        .map(ProviderId::label)
        .unwrap_or(provider);
    (
        format!("{label} API key"),
        format!("provider:{provider}"),
        format!("Native Code sandbox provider: {label}"),
    )
}

pub(crate) fn find_key_entry<'a>(
    entries: &'a [EntryView],
    provider: &str,
    key_entry_id: Option<&str>,
) -> Option<&'a EntryView> {
    let (name, tag, _) = key_entry_identity(provider);
    key_entry_id
        .and_then(|wanted| entries.iter().find(|entry| entry.id == wanted))
        .or_else(|| {
            entries
                .iter()
                .find(|entry| entry.tags.iter().any(|tag_value| tag_value == &tag))
        })
        .or_else(|| entries.iter().find(|entry| entry.name == name))
}

pub(crate) fn matching_key_entries<'a>(
    entries: &'a [EntryView],
    provider: &str,
    key_entry_id: Option<&str>,
) -> Vec<&'a EntryView> {
    let (name, tag, _) = key_entry_identity(provider);
    entries
        .iter()
        .filter(|entry| {
            key_entry_id.is_some_and(|wanted| entry.id == wanted)
                || entry.tags.iter().any(|tag_value| tag_value == &tag)
                || entry.name == name
        })
        .collect()
}

/// Creates or updates the provider's Vault entry. `key: None` keeps the
/// stored value while normalizing the entry metadata; a missing entry is an
/// error instead of an empty add.
pub(crate) fn upsert_key_entry(
    vault: &VaultService,
    provider: &str,
    key_entry_id: Option<&str>,
    key: Option<&str>,
) -> Result<EntryView, String> {
    let entries = vault
        .list(None, None, None)
        .map_err(|error| format!("Vault: {error}"))?;
    let existing = find_key_entry(&entries, provider, key_entry_id);
    let (name, tag, notes) = key_entry_identity(provider);
    let input = EntryInput {
        name,
        kind: EntryKind::ApiKey,
        value: key.map(str::to_owned),
        notes,
        tags: vec![VAULT_TAG.to_owned(), tag],
        scope: Scope::Global,
    };
    match existing {
        Some(entry) => vault
            .update_entry(&entry.id, input)
            .map_err(|error| format!("Vault: {error}")),
        None if key.is_some() => vault
            .add_entry(input)
            .map_err(|error| format!("Vault: {error}")),
        None => Err(format!(
            "No API key is stored in the Vault for provider {provider}."
        )),
    }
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

    /// True when any provider (including legacy unknown ones) still carries an
    /// in-memory or freshly loaded plaintext key that must reach the Vault.
    pub fn has_legacy_keys(&self) -> bool {
        self.providers
            .values()
            .any(|config| !config.api_key.trim().is_empty())
    }

    /// Moves every in-memory/legacy plaintext key to the Vault, updating each
    /// provider's `key_entry_id` and zeroing the in-memory copy. All-or-nothing
    /// on error: a failure leaves the config unchanged. Returns whether
    /// anything changed; re-running it is idempotent and updates existing
    /// entries instead of creating duplicates.
    pub fn migrate_legacy_keys(&mut self, vault: &VaultService) -> Result<bool, String> {
        let legacy: Vec<(String, Zeroizing<String>, Option<String>)> = self
            .providers
            .iter()
            .filter_map(|(id, config)| {
                let key = config.api_key.trim();
                (!key.is_empty()).then(|| {
                    (
                        id.clone(),
                        Zeroizing::new(key.to_owned()),
                        config.key_entry_id.clone(),
                    )
                })
            })
            .collect();
        if legacy.is_empty() {
            return Ok(false);
        }
        let mut next = self.clone();
        for (id, key, key_entry_id) in legacy {
            let view = upsert_key_entry(vault, &id, key_entry_id.as_deref(), Some(key.as_str()))?;
            if let Some(entry) = next.providers.get_mut(&id) {
                entry.key_entry_id = Some(view.id);
                entry.api_key.zeroize();
            }
        }
        *self = next;
        Ok(true)
    }

    /// Migrates any plaintext keys to the Vault, then rewrites the JSON with
    /// metadata only (atomic replace, `0600` on Unix).
    pub fn save_with_vault(&mut self, root: &Path, vault: &VaultService) -> Result<(), String> {
        self.migrate_legacy_keys(vault)?;
        self.save(root)
    }

    /// Every provider in catalog order, connected or not (raw config view;
    /// the service resolves the actual Vault presence and key tail).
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

    /// Writes metadata-only JSON. Refuses to write while an in-memory plaintext
    /// key remains, so a secret is never serialized or silently dropped: call
    /// [`Self::migrate_legacy_keys`] / [`Self::save_with_vault`] first.
    pub fn save(&self, root: &Path) -> Result<(), String> {
        if self.has_legacy_keys() {
            return Err(
                "Provider API keys must be stored in the Vault before saving providers.json."
                    .into(),
            );
        }
        std::fs::create_dir_all(root).map_err(|error| error.to_string())?;
        let path = Self::path(root);
        let text = serde_json::to_string_pretty(self).map_err(|error| error.to_string())?;
        let temporary = path.with_extension("json.tmp");
        let written = (|| -> Result<(), String> {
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
        })();
        if written.is_err() {
            let _ = std::fs::remove_file(&temporary);
        }
        written
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::KeyMode;

    fn root() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    fn unlocked_vault(dir: &Path) -> VaultService {
        let vault = VaultService::start(dir.join("vault")).unwrap();
        vault
            .initialize(KeyMode::Passphrase, Some("fixture-passphrase"))
            .unwrap();
        vault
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
    fn connections_round_trip_with_metadata_only() {
        let dir = root();
        let mut config = Config::default();
        config.set(
            ProviderId::Instabox,
            ProviderConfig {
                region: "eu".into(),
                template: "ci".into(),
                ..Default::default()
            },
        );
        config.save(dir.path()).unwrap();
        let text = std::fs::read_to_string(Config::path(dir.path())).unwrap();
        assert!(!text.contains("\"api_key\""));
        let loaded = Config::load(dir.path()).unwrap();
        let saved = loaded.get(ProviderId::Instabox).unwrap();
        assert_eq!(saved.region, "eu");
        assert_eq!(saved.template, "ci");
        assert_eq!(
            saved.endpoint(ProviderId::Instabox),
            "https://api.instabox.sh/v1"
        );
        let view = loaded
            .views()
            .into_iter()
            .find(|view| view.id == ProviderId::Instabox)
            .unwrap();
        assert!(!view.has_key);
        assert!(view.key_tail.is_none());
        let json = serde_json::to_string(&view).unwrap();
        assert!(!json.contains("api_key"));
    }

    #[test]
    fn in_memory_keys_migrate_to_the_vault_and_are_never_written_in_clear() {
        let dir = root();
        let vault = unlocked_vault(dir.path());
        let key = "ibk_fixture_1234567890abcdef";
        let mut config = Config::default();
        config.set(
            ProviderId::Instabox,
            ProviderConfig {
                region: "eu".into(),
                ..ProviderConfig::with_key(key)
            },
        );
        assert!(config.has_legacy_keys());
        assert!(config.save(dir.path()).is_err());
        assert!(!Config::path(dir.path()).exists());

        config.save_with_vault(dir.path(), &vault).unwrap();
        let text = std::fs::read_to_string(Config::path(dir.path())).unwrap();
        assert!(!text.contains(key));
        assert!(!text.contains("\"api_key\""));
        let loaded = Config::load(dir.path()).unwrap();
        let saved = loaded.get(ProviderId::Instabox).unwrap();
        assert!(saved.api_key.is_empty());
        assert!(saved.key_entry_id.is_some());
        assert_eq!(saved.region, "eu");
        assert!(loaded.connected(ProviderId::Instabox).is_some());
        let entries = vault.list(None, None, None).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "Instabox API key");
        assert_eq!(entries[0].kind, EntryKind::ApiKey);
        assert!(entries[0].tags.contains(&VAULT_TAG.to_string()));
        assert!(entries[0].tags.contains(&"provider:instabox".to_string()));
        assert_eq!(vault.peek(&entries[0].id).unwrap().as_str(), key);

        // Migrating another in-memory key updates that same entry.
        let mut reloaded = Config::load(dir.path()).unwrap();
        reloaded.providers.get_mut("instabox").unwrap().api_key = "ibk_example_updated_5678".into();
        assert!(reloaded.migrate_legacy_keys(&vault).unwrap());
        assert_eq!(vault.list(None, None, None).unwrap().len(), 1);
        assert_eq!(
            vault.peek(&entries[0].id).unwrap().as_str(),
            "ibk_example_updated_5678"
        );
        assert!(!reloaded.migrate_legacy_keys(&vault).unwrap());
    }

    #[test]
    fn base_url_overrides_are_trimmed_and_corrupt_files_are_reported() {
        let dir = root();
        let mut config = Config::default();
        config.set(
            ProviderId::Instabox,
            ProviderConfig {
                base_url: "https://instabox.internal/api/".into(),
                ..Default::default()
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
            r#"{"version":1,"providers":{"boat":{"api_key":"old"},"instabox":{"api_key":"ibk_example_live"}}}"#,
        )
        .unwrap();
        let config = Config::load(dir.path()).unwrap();
        assert_eq!(config.views().len(), 1);
        assert_eq!(config.views()[0].id, ProviderId::Instabox);
        assert!(config.connected(ProviderId::Instabox).is_some());
        assert!(config.providers.contains_key("boat"));
        assert!(config.has_legacy_keys());
    }
}
