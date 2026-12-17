//! The service the app owns: saved connections, the adapters, and one entry
//! point per operation. Every method is blocking; the shell and the Settings
//! page call it from their background executors.
use super::{
    adapters::{self, Ctx, Tokens},
    config::{Config, ProviderConfig},
    http::Http,
    types::{CreateOptions, ExecOutput, ProviderId, ProviderView, Sandbox, SandboxError},
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, OnceLock, RwLock},
};

static GLOBAL: OnceLock<Arc<SandboxService>> = OnceLock::new();

/// Initializes the shared service under the app's data directory. Idempotent:
/// the first root wins for the process.
pub fn init_global(root: PathBuf) -> Result<Arc<SandboxService>, String> {
    if let Some(service) = GLOBAL.get() {
        return Ok(service.clone());
    }
    let service = Arc::new(SandboxService::start(root)?);
    let _ = GLOBAL.set(service.clone());
    Ok(service)
}

pub fn global() -> Option<Arc<SandboxService>> {
    GLOBAL.get().cloned()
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
    tokens: Tokens,
    config: RwLock<Config>,
    /// A load or save problem worth showing, kept until the next change.
    notice: RwLock<Option<String>>,
}

impl SandboxService {
    pub fn start(root: PathBuf) -> Result<Self, String> {
        std::fs::create_dir_all(&root)
            .map_err(|error| format!("Cannot create {}: {error}", root.display()))?;
        let (config, notice) = match Config::load(&root) {
            Ok(config) => (config, None),
            Err(error) => (Config::default(), Some(error)),
        };
        Ok(Self {
            root,
            http: Http::new(),
            tokens: Tokens::default(),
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

    /// Every provider in catalog order, connected or not.
    pub fn providers(&self) -> Vec<ProviderView> {
        self.config().views()
    }

    pub fn view(&self, provider: ProviderId) -> ProviderView {
        self.config()
            .get(provider)
            .cloned()
            .unwrap_or_else(|| ProviderConfig {
                enabled: true,
                ..Default::default()
            })
            .view(provider)
    }

    /// Saves a connection. The key is validated for shape and the base URL for
    /// scheme; the provider itself is reached by [`Self::validate`].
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
        let mut config = self
            .config
            .write()
            .map_err(|_| "Sandbox settings are unavailable")?;
        let mut entry = config.get(provider).cloned().unwrap_or_default();
        let key = input.api_key.trim();
        if !key.is_empty() {
            if key.len() > 4096 || key.chars().any(char::is_whitespace) {
                return Err("API key must be a single line without spaces.".into());
            }
            entry.api_key = key.to_owned();
        }
        if entry.api_key.trim().is_empty() {
            return Err("An API key is required to connect this provider.".into());
        }
        entry.base_url = base.to_owned();
        let data = input.data_url.trim();
        if !data.is_empty() {
            let lowered = data.to_ascii_lowercase();
            if !(lowered.starts_with("https://") || lowered.starts_with("http://")) {
                return Err(
                    "Sandbox host must start with https:// (or http:// for a local proxy).".into(),
                );
            }
        }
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
        if let Ok(mut notice) = self.notice.write() {
            *notice = None;
        }
        Ok(entry.view(provider))
    }

    /// Forgets a provider's key and settings.
    pub fn disconnect(&self, provider: ProviderId) -> Result<(), String> {
        let mut config = self
            .config
            .write()
            .map_err(|_| "Sandbox settings are unavailable")?;
        config.remove(provider);
        config.save(&self.root)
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
        if !entry.configured() {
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

    fn with<T>(
        &self,
        provider: ProviderId,
        run: impl FnOnce(&Ctx<'_>) -> Result<T, SandboxError>,
    ) -> Result<T, SandboxError> {
        let config = self.connected(provider)?;
        let ctx = Ctx {
            provider,
            http: &self.http,
            config: &config,
            tokens: &self.tokens,
        };
        run(&ctx).map_err(|error| error.scrub(&config.api_key))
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
        let limit = 8 * 1024 * 1024;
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service() -> (tempfile::TempDir, SandboxService) {
        let dir = tempfile::tempdir().unwrap();
        let service = SandboxService::start(dir.path().to_path_buf()).unwrap();
        (dir, service)
    }

    #[test]
    fn saving_a_connection_persists_without_exposing_the_key() {
        let (dir, service) = service();
        let error = service
            .save(
                ProviderId::Boat,
                &ConnectInput {
                    api_key: String::new(),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert!(error.contains("API key"));

        let view = service
            .save(
                ProviderId::Boat,
                &ConnectInput {
                    api_key: "boat_abcdef123456".into(),
                    base_url: " https://boat.dev/api/v1 ".into(),
                    data_url: String::new(),
                    region: String::new(),
                    template: "base".into(),
                    enabled: true,
                },
            )
            .unwrap();
        assert!(view.has_key);
        assert_eq!(view.key_tail.as_deref(), Some("3456"));
        assert_eq!(view.base_url, "https://boat.dev/api/v1");
        let reloaded = SandboxService::start(dir.path().to_path_buf()).unwrap();
        assert_eq!(reloaded.view(ProviderId::Boat).template, "base");
        assert!(reloaded.connected(ProviderId::Boat).is_ok());
    }

    #[test]
    fn empty_key_keeps_the_stored_one_and_a_bad_url_is_rejected() {
        let (_dir, service) = service();
        service
            .save(
                ProviderId::E2b,
                &ConnectInput {
                    api_key: "e2b_key_1234".into(),
                    enabled: true,
                    ..Default::default()
                },
            )
            .unwrap();
        let view = service
            .save(
                ProviderId::E2b,
                &ConnectInput {
                    api_key: String::new(),
                    base_url: "https://proxy.internal/e2b".into(),
                    enabled: true,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(view.has_key);
        assert_eq!(view.base_url, "https://proxy.internal/e2b");
        let error = service
            .save(
                ProviderId::E2b,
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
        let error = service.list(ProviderId::Daytona).unwrap_err();
        assert!(error.to_string().contains("not connected"));
        assert!(error.to_string().contains("Settings -> Sandbox Providers"));
    }

    #[test]
    fn disconnecting_forgets_the_key_and_lists_nothing() {
        let (_dir, service) = service();
        service
            .save(
                ProviderId::Runloop,
                &ConnectInput {
                    api_key: "rl_12345678".into(),
                    enabled: true,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(service.list_all().len(), 1);
        service.disconnect(ProviderId::Runloop).unwrap();
        assert!(service.list_all().is_empty());
        assert!(!service.view(ProviderId::Runloop).has_key);
    }

    #[test]
    fn empty_commands_and_paths_are_rejected_before_any_request() {
        let (_dir, service) = service();
        service
            .save(
                ProviderId::Agent37,
                &ConnectInput {
                    api_key: "sk_live_test".into(),
                    enabled: true,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(service
            .exec(ProviderId::Agent37, "abc", "  ", None)
            .is_err());
        assert!(service.read_file(ProviderId::Agent37, "abc", "").is_err());
        assert!(service
            .write_file(
                ProviderId::Agent37,
                "abc",
                "/tmp/x",
                &[0u8; 9 * 1024 * 1024]
            )
            .unwrap_err()
            .to_string()
            .contains("larger"));
    }
}
