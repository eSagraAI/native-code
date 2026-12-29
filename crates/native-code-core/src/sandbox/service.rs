//! The service the app owns: saved connections, the adapters, and one entry
//! point per operation. Keys live in the encrypted Vault;
//! `providers.json` keeps only non-secret metadata. Every method is blocking;
//! the shell and the Settings page call it from their background executors.
use super::{
    adapters::{self, Ctx},
    config::{self, Config, ProviderConfig},
    http::Http,
    types::{
        CreateOptions, DesktopAction, ExecOutput, ProviderId, ProviderView, Sandbox, SandboxError,
    },
};
use crate::vault::VaultService;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, OnceLock, RwLock},
};
use zeroize::{Zeroize, Zeroizing};

static GLOBAL: OnceLock<Arc<SandboxService>> = OnceLock::new();

const VAULT_UNAVAILABLE: &str = "The Vault is not available. Restart Native Code to initialize it before using sandbox provider keys.";

/// Initializes the shared service under the app's data directory. Idempotent:
/// the first root wins for the process. The Vault must be initialized first so
/// provider keys are stored encrypted instead of kept in memory.
pub fn init_global(root: PathBuf) -> Result<Arc<SandboxService>, String> {
    if let Some(service) = GLOBAL.get() {
        return Ok(service.clone());
    }
    let vault = crate::vault::global().ok_or_else(|| {
        "The Vault must be initialized before sandbox providers so their API keys can be stored encrypted."
            .to_owned()
    })?;
    let service = Arc::new(SandboxService::start_with(root, Some(vault))?);
    let _ = GLOBAL.set(service.clone());
    Ok(service)
}

pub fn global() -> Option<Arc<SandboxService>> {
    GLOBAL.get().cloned()
}

fn vault_status_error(vault: &VaultService) -> Option<String> {
    let status = vault.status();
    if !status.initialized {
        return Some(
            "The Vault is not ready yet. Restart Native Code to create it before saving sandbox provider keys."
                .into(),
        );
    }
    if status.locked {
        return Some(if status.migration_required {
            "The legacy passphrase Vault needs its one-time migration in Settings → Vault before using sandbox provider keys."
                .into()
        } else {
            status.locked_message().into()
        });
    }
    None
}

fn validate_key(key: &str) -> Result<(), String> {
    if key.len() > 4096 || key.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("API key must be a single line without spaces.".into());
    }
    Ok(())
}

/// What the connect form sends. An empty `api_key` keeps the stored key, so a
/// user can change the base URL or template without retyping the secret.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConnectInput {
    pub api_key: String,
    pub base_url: String,
    pub data_url: String,
    pub region: String,
    pub template: String,
    pub enabled: bool,
}

pub struct SandboxService {
    root: PathBuf,
    http: Http,
    vault: Option<Arc<VaultService>>,
    config: RwLock<Config>,
    /// A load, migration or save problem worth showing, kept until the next change.
    notice: RwLock<Option<String>>,
}

impl SandboxService {
    /// Production constructor: uses the process Vault (initialize it first).
    pub fn start(root: PathBuf) -> Result<Self, String> {
        Self::start_with(root, crate::vault::global())
    }

    /// Testable constructor with an injected Vault. `None` keeps the service
    /// usable for metadata-only calls but key operations report an actionable
    /// Vault-unavailable error.
    pub fn start_with(root: PathBuf, vault: Option<Arc<VaultService>>) -> Result<Self, String> {
        std::fs::create_dir_all(&root)
            .map_err(|error| format!("Cannot create {}: {error}", root.display()))?;
        let (mut config, mut notice) = match Config::load(&root) {
            Ok(config) => (config, None),
            Err(error) => (Config::default(), Some(error)),
        };
        if config.has_legacy_keys() {
            let migrated = match vault.as_ref() {
                Some(service) => match vault_status_error(service) {
                    Some(error) => Err(error),
                    None => match config.migrate_legacy_keys(service) {
                        Ok(true) => config.save(&root),
                        Ok(false) => Ok(()),
                        Err(error) => Err(error),
                    },
                },
                None => Err(VAULT_UNAVAILABLE.to_owned()),
            };
            if let Err(error) = migrated {
                notice = Some(format!(
                    "Sandbox provider API keys could not be moved to the Vault: {error}"
                ));
            }
        }
        Ok(Self {
            root,
            http: Http::new(),
            vault,
            config: RwLock::new(config),
            notice: RwLock::new(notice),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn notice(&self) -> Option<String> {
        self.notice.read().ok().and_then(|notice| notice.clone())
    }

    fn config(&self) -> Config {
        self.config
            .read()
            .map(|config| config.clone())
            .unwrap_or_default()
    }

    fn vault(&self) -> Result<&Arc<VaultService>, String> {
        let vault = self
            .vault
            .as_ref()
            .ok_or_else(|| VAULT_UNAVAILABLE.to_owned())?;
        if let Some(error) = vault_status_error(vault) {
            return Err(error);
        }
        Ok(vault)
    }

    /// Every provider in catalog order, connected or not.
    pub fn providers(&self) -> Vec<ProviderView> {
        let config = self.config();
        ProviderId::ALL
            .into_iter()
            .map(|provider| self.provider_view(provider, config.get(provider)))
            .collect()
    }

    pub fn view(&self, provider: ProviderId) -> ProviderView {
        let config = self.config();
        self.provider_view(provider, config.get(provider))
    }

    fn provider_view(&self, provider: ProviderId, entry: Option<&ProviderConfig>) -> ProviderView {
        let entry = entry.cloned().unwrap_or_else(|| ProviderConfig {
            enabled: true,
            ..Default::default()
        });
        let (has_key, key_tail) = self.key_summary(provider, &entry);
        entry.view_with(provider, has_key, key_tail)
    }

    /// Key presence and tail for UI metadata. The Vault is read (in memory,
    /// unlocked) only when available; otherwise metadata falls back to a
    /// legacy in-memory key or the stored entry reference.
    fn key_summary(&self, provider: ProviderId, entry: &ProviderConfig) -> (bool, Option<String>) {
        if let Some(vault) = &self.vault {
            let ready = vault_status_error(vault).is_none();
            if ready {
                match vault.list(None, None, None) {
                    Ok(entries) => {
                        if let Some(found) = config::find_key_entry(
                            &entries,
                            provider.id(),
                            entry.key_entry_id.as_deref(),
                        ) {
                            if let Ok(secret) = vault.peek(&found.id) {
                                let key = secret.trim();
                                if key.is_empty() {
                                    return (false, None);
                                }
                                return (true, Some(config::tail(key)));
                            }
                        } else if entry.api_key.trim().is_empty() {
                            return (false, None);
                        }
                    }
                    Err(_) => {
                        if entry.api_key.trim().is_empty() {
                            return (entry.key_entry_id.is_some(), None);
                        }
                    }
                }
            } else if entry.api_key.trim().is_empty() {
                return (entry.key_entry_id.is_some(), None);
            }
        }
        let key = entry.api_key.trim();
        if key.is_empty() {
            (entry.key_entry_id.is_some(), None)
        } else {
            (true, Some(config::tail(key)))
        }
    }

    /// Saves a connection. The key is validated for shape, stored in the Vault
    /// and never written to `providers.json`; the base URL is validated for
    /// scheme and the provider itself is reached by [`Self::validate`].
    pub fn save(&self, provider: ProviderId, input: &ConnectInput) -> Result<ProviderView, String> {
        let base = input.base_url.trim();
        if !base.is_empty() {
            let lowered = base.to_ascii_lowercase();
            if !(lowered.starts_with("https://") || lowered.starts_with("http://")) {
                return Err(
                    "Base URL must start with https:// (or http:// for a local proxy).".into(),
                );
            }
        }
        let data = input.data_url.trim();
        if !data.is_empty() {
            let lowered = data.to_ascii_lowercase();
            if !(lowered.starts_with("https://") || lowered.starts_with("http://")) {
                return Err(
                    "Sandbox host must start with https:// (or http:// for a local proxy).".into(),
                );
            }
        }
        let key = input.api_key.trim();
        if !key.is_empty() {
            validate_key(key)?;
        }
        let vault = self.vault()?.clone();
        let mut config = self
            .config
            .write()
            .map_err(|_| "Sandbox settings are unavailable")?;
        if config.migrate_legacy_keys(&vault)? {
            config.save(&self.root).inspect_err(|error| {
                let _ = self
                    .notice
                    .write()
                    .map(|mut notice| *notice = Some(error.clone()));
            })?;
        }
        let mut entry = config.get(provider).cloned().unwrap_or_default();
        let entries = vault
            .list(None, None, None)
            .map_err(|error| format!("Vault: {error}"))?;
        let existing =
            config::find_key_entry(&entries, provider.id(), entry.key_entry_id.as_deref())
                .map(|found| found.id.clone());
        let legacy = Zeroizing::new(entry.api_key.trim().to_owned());
        let key_for_vault = if !key.is_empty() {
            Some(key)
        } else if !legacy.is_empty() {
            Some(legacy.as_str())
        } else {
            None
        };
        let stored = match key_for_vault {
            Some(key) => {
                config::upsert_key_entry(&vault, provider.id(), existing.as_deref(), Some(key))?
            }
            None if existing.is_some() => {
                config::upsert_key_entry(&vault, provider.id(), existing.as_deref(), None)?
            }
            None => return Err("An API key is required to connect this provider.".into()),
        };
        entry.key_entry_id = Some(stored.id);
        entry.api_key.zeroize();
        entry.base_url = base.to_owned();
        entry.data_url = data.to_owned();
        entry.region = input.region.trim().to_owned();
        entry.template = input.template.trim().to_owned();
        entry.enabled = input.enabled;
        config.set(provider, entry.clone());
        config.save(&self.root).inspect_err(|error| {
            let _ = self
                .notice
                .write()
                .map(|mut notice| *notice = Some(error.clone()));
        })?;
        drop(config);
        if let Ok(mut notice) = self.notice.write() {
            *notice = None;
        }
        let (has_key, key_tail) = self.key_summary(provider, &entry);
        Ok(entry.view_with(provider, has_key, key_tail))
    }

    /// Forgets a provider's key and settings. The Vault entry is deleted before
    /// the metadata file is rewritten; the operation is idempotent.
    pub fn disconnect(&self, provider: ProviderId) -> Result<(), String> {
        let vault = self.vault()?.clone();
        let mut config = self
            .config
            .write()
            .map_err(|_| "Sandbox settings are unavailable")?;
        if config.migrate_legacy_keys(&vault)? {
            config.save(&self.root).inspect_err(|error| {
                let _ = self
                    .notice
                    .write()
                    .map(|mut notice| *notice = Some(error.clone()));
            })?;
        }
        let entries = vault
            .list(None, None, None)
            .map_err(|error| format!("Vault: {error}"))?;
        let stored_id = config
            .get(provider)
            .and_then(|entry| entry.key_entry_id.as_deref());
        let targets: Vec<String> = config::matching_key_entries(&entries, provider.id(), stored_id)
            .into_iter()
            .map(|entry| entry.id.clone())
            .collect();
        for id in targets {
            vault
                .delete_entry(&id)
                .map_err(|error| format!("Vault: {error}"))?;
        }
        if let Some(mut removed) = config.providers.remove(provider.id()) {
            removed.api_key.zeroize();
        }
        config.save(&self.root).inspect_err(|error| {
            let _ = self
                .notice
                .write()
                .map(|mut notice| *notice = Some(error.clone()));
        })?;
        drop(config);
        if let Ok(mut notice) = self.notice.write() {
            *notice = None;
        }
        Ok(())
    }

    fn connected(&self, provider: ProviderId) -> Result<ProviderConfig, SandboxError> {
        let config = self.config();
        let entry = config.get(provider).cloned().unwrap_or_default();
        if !entry.enabled {
            return Err(
                SandboxError::new(provider, format!("{} is disabled", provider.label()))
                    .hint("Enable it in Settings -> Sandbox Providers."),
            );
        }
        let (has_key, _) = self.key_summary(provider, &entry);
        if !has_key {
            return Err(SandboxError::new(
                provider,
                format!("{} is not connected", provider.label()),
            )
            .hint(
                "Add its API key in Settings -> Sandbox Providers, then validate the connection.",
            ));
        }
        Ok(entry)
    }

    /// Resolves the provider key from the unlocked Vault for one outbound call.
    /// The secret stays in a zeroizing buffer for the duration of the request.
    fn resolve_key(
        &self,
        provider: ProviderId,
        entry: &ProviderConfig,
    ) -> Result<Zeroizing<String>, SandboxError> {
        let vault = self.vault.as_ref().ok_or_else(|| {
            SandboxError::new(provider, VAULT_UNAVAILABLE).hint("Open Settings -> Vault.")
        })?;
        if let Some(error) = vault_status_error(vault) {
            return Err(SandboxError::new(provider, error).hint("Open Settings -> Vault."));
        }
        let entries = vault
            .list(None, None, None)
            .map_err(|error| SandboxError::new(provider, format!("Vault: {error}")))?;
        if let Some(found) =
            config::find_key_entry(&entries, provider.id(), entry.key_entry_id.as_deref())
        {
            let value = vault
                .peek(&found.id)
                .map_err(|error| SandboxError::new(provider, format!("Vault: {error}")))?;
            let trimmed = value.trim();
            if trimmed.is_empty() {
                return Err(SandboxError::new(
                    provider,
                    format!("The saved {} API key is empty", provider.label()),
                )
                .hint("Save the API key again in Settings -> Sandbox Providers."));
            }
            return Ok(Zeroizing::new(trimmed.to_owned()));
        }
        // Fallback for a legacy key whose startup migration could not finish
        // (for example, the Vault was locked at launch).
        let legacy = entry.api_key.trim();
        if !legacy.is_empty() {
            return Ok(Zeroizing::new(legacy.to_owned()));
        }
        Err(SandboxError::new(
            provider,
            format!("{} API key is not stored in the Vault", provider.label()),
        )
        .hint("Add its API key in Settings -> Sandbox Providers, then validate the connection."))
    }

    fn with<T>(
        &self,
        provider: ProviderId,
        run: impl FnOnce(&Ctx<'_>) -> Result<T, SandboxError>,
    ) -> Result<T, SandboxError> {
        let config = self.connected(provider)?;
        let key = self.resolve_key(provider, &config)?;
        let ctx = Ctx {
            provider,
            http: &self.http,
            config: &config,
            key: key.as_str(),
        };
        run(&ctx).map_err(|error| error.scrub(ctx.key()))
    }

    pub fn validate(&self, provider: ProviderId) -> Result<String, SandboxError> {
        self.with(provider, |ctx| adapters::adapter(provider).validate(ctx))
    }

    pub fn list(&self, provider: ProviderId) -> Result<Vec<Sandbox>, SandboxError> {
        self.with(provider, |ctx| adapters::adapter(provider).list(ctx))
    }

    /// Lists every connected provider. Failures are returned per provider so
    /// one bad key does not hide the rest.
    pub fn list_all(&self) -> Vec<(ProviderId, Result<Vec<Sandbox>, SandboxError>)> {
        ProviderId::ALL
            .into_iter()
            .filter(|provider| self.connected(*provider).is_ok())
            .map(|provider| (provider, self.list(provider)))
            .collect()
    }

    pub fn create(
        &self,
        provider: ProviderId,
        options: &CreateOptions,
    ) -> Result<Sandbox, SandboxError> {
        self.with(provider, |ctx| {
            adapters::adapter(provider).create(ctx, options)
        })
    }

    pub fn get(&self, provider: ProviderId, id: &str) -> Result<Sandbox, SandboxError> {
        self.with(provider, |ctx| adapters::adapter(provider).get(ctx, id))
    }

    pub fn exec(
        &self,
        provider: ProviderId,
        id: &str,
        command: &str,
        timeout_seconds: Option<u64>,
    ) -> Result<ExecOutput, SandboxError> {
        if command.trim().is_empty() {
            return Err(SandboxError::new(provider, "The command is empty"));
        }
        if command.len() > 64 * 1024 {
            return Err(
                SandboxError::new(provider, "The command is larger than 64 KiB")
                    .hint("Write the script to a file first, then run it."),
            );
        }
        self.with(provider, |ctx| {
            adapters::adapter(provider).exec(ctx, id, command, timeout_seconds)
        })
    }

    pub fn read_file(
        &self,
        provider: ProviderId,
        id: &str,
        path: &str,
    ) -> Result<Vec<u8>, SandboxError> {
        if path.trim().is_empty() {
            return Err(SandboxError::new(provider, "The file path is empty"));
        }
        self.with(provider, |ctx| {
            adapters::adapter(provider).read_file(ctx, id, path)
        })
    }

    pub fn write_file(
        &self,
        provider: ProviderId,
        id: &str,
        path: &str,
        bytes: &[u8],
    ) -> Result<u64, SandboxError> {
        if path.trim().is_empty() {
            return Err(SandboxError::new(provider, "The file path is empty"));
        }
        let limit = super::tools::MAX_FILE;
        if bytes.len() > limit {
            return Err(SandboxError::new(
                provider,
                format!(
                    "The file is larger than the {} MiB tool limit",
                    limit / (1024 * 1024)
                ),
            )
            .hint(
                "Write it from inside the sandbox, for example with a command that downloads it.",
            ));
        }
        self.with(provider, |ctx| {
            adapters::adapter(provider).write_file(ctx, id, path, bytes)
        })
    }

    pub fn stop(&self, provider: ProviderId, id: &str) -> Result<Sandbox, SandboxError> {
        self.with(provider, |ctx| adapters::adapter(provider).stop(ctx, id))
    }

    pub fn delete(&self, provider: ProviderId, id: &str) -> Result<(), SandboxError> {
        self.with(provider, |ctx| adapters::adapter(provider).delete(ctx, id))
    }

    pub fn url(
        &self,
        provider: ProviderId,
        id: &str,
        port: Option<u16>,
    ) -> Result<String, SandboxError> {
        self.with(provider, |ctx| {
            adapters::adapter(provider).url(ctx, id, port)
        })
    }

    pub fn desktop(
        &self,
        provider: ProviderId,
        id: &str,
        action: DesktopAction,
    ) -> Result<serde_json::Value, SandboxError> {
        self.with(provider, |ctx| {
            adapters::adapter(provider).desktop(ctx, id, action)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::{EntryInput, EntryKind, KeyMode, Scope};
    use std::sync::Arc;

    const PASSPHRASE: &str = "fixture-passphrase";

    fn unlocked_vault(dir: &Path) -> Arc<VaultService> {
        let vault = Arc::new(VaultService::start(dir.join("vault")).unwrap());
        vault
            .initialize(KeyMode::Passphrase, Some(PASSPHRASE))
            .unwrap();
        vault
    }

    fn service_with_vault() -> (tempfile::TempDir, Arc<VaultService>, SandboxService) {
        let dir = tempfile::tempdir().unwrap();
        let vault = unlocked_vault(dir.path());
        let service =
            SandboxService::start_with(dir.path().join("sandbox"), Some(vault.clone())).unwrap();
        (dir, vault, service)
    }

    fn service() -> (tempfile::TempDir, SandboxService) {
        let (dir, _vault, service) = service_with_vault();
        (dir, service)
    }

    fn providers_json(dir: &Path) -> String {
        std::fs::read_to_string(dir.join("sandbox").join(config::FILE)).unwrap()
    }

    fn vault_entries(vault: &VaultService) -> Vec<crate::vault::EntryView> {
        vault.list(None, None, None).unwrap()
    }

    fn connect(key: String) -> ConnectInput {
        ConnectInput {
            api_key: key,
            enabled: true,
            ..Default::default()
        }
    }

    #[test]
    fn saving_a_connection_persists_without_exposing_the_key() {
        let (dir, vault, service) = service_with_vault();
        let error = service
            .save(ProviderId::Instabox, &ConnectInput::default())
            .unwrap_err();
        assert!(error.contains("API key"));

        let key = "ibk_example_abcdef123456";
        let view = service
            .save(
                ProviderId::Instabox,
                &ConnectInput {
                    base_url: " https://api.instabox.sh/v1 ".into(),
                    data_url: String::new(),
                    region: String::new(),
                    template: "ci".into(),
                    ..connect(key.into())
                },
            )
            .unwrap();
        assert!(view.has_key);
        assert_eq!(view.key_tail.as_deref(), Some("3456"));
        assert_eq!(view.base_url, "https://api.instabox.sh/v1");
        let text = providers_json(dir.path());
        assert!(!text.contains(key));
        assert!(!text.contains("\"api_key\""));
        assert!(text.contains("ci"));
        let entries = vault_entries(&vault);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "Instabox API key");
        assert_eq!(entries[0].kind, EntryKind::ApiKey);
        assert!(entries[0].tags.contains(&"sandbox".to_string()));
        assert!(entries[0].tags.contains(&"provider:instabox".to_string()));
        assert_eq!(vault.peek(&entries[0].id).unwrap().as_str(), key);

        drop(service);
        drop(vault);
        let reopened_vault = Arc::new(VaultService::start(dir.path().join("vault")).unwrap());
        reopened_vault.unlock(Some(PASSPHRASE)).unwrap();
        let reloaded =
            SandboxService::start_with(dir.path().join("sandbox"), Some(reopened_vault)).unwrap();
        assert_eq!(reloaded.view(ProviderId::Instabox).template, "ci");
        assert!(reloaded.view(ProviderId::Instabox).has_key);
        assert_eq!(
            reloaded.view(ProviderId::Instabox).key_tail.as_deref(),
            Some("3456")
        );
        assert!(reloaded.connected(ProviderId::Instabox).is_ok());
    }

    #[test]
    fn empty_key_keeps_the_stored_one_and_a_bad_url_is_rejected() {
        let (_dir, service) = service();
        service
            .save(
                ProviderId::Instabox,
                &connect("ibk_example_key_1234".into()),
            )
            .unwrap();
        let view = service
            .save(
                ProviderId::Instabox,
                &ConnectInput {
                    base_url: "https://proxy.internal/instabox".into(),
                    ..connect(String::new())
                },
            )
            .unwrap();
        assert!(view.has_key);
        assert_eq!(view.key_tail.as_deref(), Some("1234"));
        assert_eq!(view.base_url, "https://proxy.internal/instabox");
        let error = service
            .save(
                ProviderId::Instabox,
                &ConnectInput {
                    base_url: "ftp://nope".into(),
                    enabled: true,
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert!(error.contains("https://"));
    }

    #[test]
    fn operations_on_a_disconnected_provider_say_how_to_connect() {
        let (_dir, service) = service();
        let error = service.list(ProviderId::Instabox).unwrap_err();
        assert!(error.to_string().contains("not connected"));
        assert!(error.to_string().contains("Settings -> Sandbox Providers"));
    }

    #[test]
    fn disconnecting_forgets_the_key_and_lists_nothing() {
        let (_dir, vault, service) = service_with_vault();
        service
            .save(
                ProviderId::Instabox,
                &connect("ibk_example_12345678".into()),
            )
            .unwrap();
        assert_eq!(service.list_all().len(), 1);
        assert_eq!(vault_entries(&vault).len(), 1);
        service.disconnect(ProviderId::Instabox).unwrap();
        assert!(service.list_all().is_empty());
        assert!(!service.view(ProviderId::Instabox).has_key);
        assert!(vault_entries(&vault).is_empty());
        let text = providers_json(_dir.path());
        assert!(!text.contains("instabox"));
        assert!(!text.contains("ibk_example_12345678"));
        // Idempotent.
        service.disconnect(ProviderId::Instabox).unwrap();
        assert!(service
            .list(ProviderId::Instabox)
            .unwrap_err()
            .to_string()
            .contains("not connected"));
    }

    #[test]
    fn empty_commands_and_paths_are_rejected_before_any_request() {
        let (_dir, service) = service();
        service
            .save(ProviderId::Instabox, &connect("ibk_example_test".into()))
            .unwrap();
        assert!(service
            .exec(ProviderId::Instabox, "abc", "  ", None)
            .is_err());
        assert!(service.read_file(ProviderId::Instabox, "abc", "").is_err());
        assert!(service
            .write_file(
                ProviderId::Instabox,
                "abc",
                "/tmp/x",
                &[0u8; 9 * 1024 * 1024]
            )
            .unwrap_err()
            .to_string()
            .contains("larger"));
    }

    #[test]
    fn legacy_providers_json_is_migrated_to_the_vault_on_start() {
        let dir = tempfile::tempdir().unwrap();
        let vault = unlocked_vault(dir.path());
        let existing = vault
            .add_entry(EntryInput {
                name: "Instabox API key".into(),
                kind: EntryKind::ApiKey,
                value: Some("ibk_old_fixture_0000".into()),
                notes: "old fixture".into(),
                tags: vec!["sandbox".into(), "provider:instabox".into()],
                scope: Scope::Global,
            })
            .unwrap();
        let root = dir.path().join("sandbox");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join(config::FILE),
            r#"{
  "version": 1,
  "providers": {
    "instabox": {
      "enabled": true,
      "api_key": "ibk_example_legacy_9012",
      "base_url": "https://api.instabox.sh/v1",
      "template": "ci"
    },
    "boat": {
      "api_key": "bx_example_legacy_0000",
      "base_url": "https://boat.example/v1"
    }
  }
}"#,
        )
        .unwrap();

        let service = SandboxService::start_with(root.clone(), Some(vault.clone())).unwrap();
        assert!(service.notice().is_none(), "notice: {:?}", service.notice());
        let text = std::fs::read_to_string(root.join(config::FILE)).unwrap();
        assert!(!text.contains("ibk_example_legacy_9012"));
        assert!(!text.contains("bx_example_legacy_0000"));
        assert!(!text.contains("\"api_key\""));
        assert!(text.contains("\"template\": \"ci\""));

        let entries = vault_entries(&vault);
        let instabox: Vec<_> = entries
            .iter()
            .filter(|entry| entry.tags.iter().any(|tag| tag == "provider:instabox"))
            .collect();
        assert_eq!(instabox.len(), 1);
        assert_eq!(instabox[0].id, existing.id);
        assert_eq!(instabox[0].name, "Instabox API key");
        assert_eq!(
            vault.peek(&existing.id).unwrap().as_str(),
            "ibk_example_legacy_9012"
        );
        let boat: Vec<_> = entries
            .iter()
            .filter(|entry| entry.tags.iter().any(|tag| tag == "provider:boat"))
            .collect();
        assert_eq!(boat.len(), 1);
        assert_eq!(boat[0].name, "boat API key");
        assert_eq!(
            vault.peek(&boat[0].id).unwrap().as_str(),
            "bx_example_legacy_0000"
        );

        let view = service.view(ProviderId::Instabox);
        assert!(view.has_key);
        assert_eq!(view.key_tail.as_deref(), Some("9012"));
        assert_eq!(view.template, "ci");
        assert_eq!(service.providers().len(), 1);

        // A second start sees metadata-only JSON and creates no duplicates.
        drop(service);
        let reopened_vault = Arc::new(VaultService::start(dir.path().join("vault")).unwrap());
        reopened_vault.unlock(Some(PASSPHRASE)).unwrap();
        let again = SandboxService::start_with(root, Some(reopened_vault.clone())).unwrap();
        assert!(again.notice().is_none());
        assert_eq!(vault_entries(&reopened_vault).len(), 2);
        assert_eq!(
            again.view(ProviderId::Instabox).key_tail.as_deref(),
            Some("9012")
        );
    }

    #[test]
    fn saving_again_updates_the_same_vault_entry_without_duplicates() {
        let (dir, vault, service) = service_with_vault();
        service
            .save(
                ProviderId::Instabox,
                &ConnectInput {
                    base_url: "https://api.instabox.sh/v1".into(),
                    template: "first".into(),
                    ..connect("ibk_example_first_1111".into())
                },
            )
            .unwrap();
        let first = vault_entries(&vault);
        assert_eq!(first.len(), 1);
        let entry_id = first[0].id.clone();

        let view = service
            .save(
                ProviderId::Instabox,
                &ConnectInput {
                    base_url: "https://api.instabox.sh/v1".into(),
                    template: "second".into(),
                    ..connect("ibk_example_second_2222".into())
                },
            )
            .unwrap();
        assert_eq!(view.key_tail.as_deref(), Some("2222"));
        let entries = vault_entries(&vault);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, entry_id);
        assert_eq!(
            vault.peek(&entry_id).unwrap().as_str(),
            "ibk_example_second_2222"
        );

        let view = service
            .save(
                ProviderId::Instabox,
                &ConnectInput {
                    base_url: "https://proxy.internal/instabox".into(),
                    template: "third".into(),
                    ..connect(String::new())
                },
            )
            .unwrap();
        assert!(view.has_key);
        assert_eq!(view.key_tail.as_deref(), Some("2222"));
        assert_eq!(view.base_url, "https://proxy.internal/instabox");
        assert_eq!(view.template, "third");
        let entries = vault_entries(&vault);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, entry_id);
        assert_eq!(
            vault.peek(&entry_id).unwrap().as_str(),
            "ibk_example_second_2222"
        );
        let text = providers_json(dir.path());
        assert!(!text.contains("ibk_example_first_1111"));
        assert!(!text.contains("ibk_example_second_2222"));
        assert!(!text.contains("\"api_key\""));
    }

    #[test]
    fn vault_errors_are_actionable() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("sandbox");
        let input = connect("ibk_example_112233".into());

        let no_vault = SandboxService::start_with(root.clone(), None).unwrap();
        let error = no_vault.save(ProviderId::Instabox, &input).unwrap_err();
        assert!(error.contains("Vault is not available"));

        let uninitialized = Arc::new(VaultService::start(dir.path().join("vault")).unwrap());
        let service =
            SandboxService::start_with(root.clone(), Some(uninitialized.clone())).unwrap();
        let error = service.save(ProviderId::Instabox, &input).unwrap_err();
        assert!(error.contains("not ready"));

        uninitialized
            .initialize(KeyMode::Passphrase, Some(PASSPHRASE))
            .unwrap();
        let saved = SandboxService::start_with(root.clone(), Some(uninitialized.clone())).unwrap();
        saved.save(ProviderId::Instabox, &input).unwrap();
        drop(saved);
        drop(service);
        drop(uninitialized);
        let legacy = Arc::new(VaultService::start(dir.path().join("vault")).unwrap());
        assert!(legacy.status().locked);
        assert_eq!(legacy.status().migration_required, cfg!(windows));
        let reason = if cfg!(windows) {
            "legacy passphrase Vault"
        } else {
            "Vault is not available"
        };
        let service = SandboxService::start_with(root, Some(legacy)).unwrap();
        let error = service.save(ProviderId::Instabox, &input).unwrap_err();
        assert!(error.contains(reason));
        assert!(error.contains("Settings → Vault"));
        let list_error = service.list(ProviderId::Instabox).unwrap_err();
        assert!(list_error.to_string().contains(reason));
        assert!(service.view(ProviderId::Instabox).has_key);
    }

    #[test]
    fn the_system_vault_keeps_the_sandbox_key_across_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("sandbox");
        let key = "ibk_example_system_3456";
        let vault = Arc::new(VaultService::start(dir.path().join("vault")).unwrap());
        vault.ensure_ready().unwrap();
        let service = SandboxService::start_with(root.clone(), Some(vault)).unwrap();
        service
            .save(ProviderId::Instabox, &connect(key.into()))
            .unwrap();
        drop(service);

        // A fresh process auto-unlocks the Vault and reads the key.
        let reopened = Arc::new(VaultService::start(dir.path().join("vault")).unwrap());
        assert!(!reopened.status().locked);
        let service = SandboxService::start_with(root, Some(reopened.clone())).unwrap();
        let view = service.view(ProviderId::Instabox);
        assert!(view.has_key);
        assert_eq!(view.key_tail.as_deref(), Some("3456"));
        let entries = vault_entries(&reopened);
        assert_eq!(entries.len(), 1);
        assert_eq!(reopened.peek(&entries[0].id).unwrap().as_str(), key);
        let text = providers_json(dir.path());
        assert!(!text.contains(key));
        assert!(!text.contains("\"api_key\""));
    }
}
