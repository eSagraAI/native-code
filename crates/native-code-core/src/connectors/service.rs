//! Shared connectors service owned by the desktop app. It keeps non-secret
//! preferences in `<data>/connectors/connectors.json`, stores the Composio API
//! key in the encrypted Vault (`Composio API key`), detects direct MCP
//! credentials, and drives Composio REST v3.1 through an injectable transport.
use super::catalog::{self, AppDef, DirectSupport, RemoteApp, CATALOG, CATEGORIES};
use super::catalog_cache::{self, CatalogCache};
use super::cloudflare;
use super::composio::{valid_account_id, ComposioClient};
use super::direct::{self, DetectInput, DirectDetection};
use super::http::{HttpTransport, UreqTransport};
use super::trigger_cache::TriggerCache;
use super::types::{
    AccountView, ActionSearch, ActionSummary, AppView, Backend, BackendPreference, CatalogAppView,
    ConnectOutcome, ConnectedAccount, DirectServer, DirectStatusView, Snapshot, TriggerTypesResult,
    CLOUDFLARE_API_TOKEN_ENTRY, CLOUDFLARE_VAULT_TAG, COMPOSIO_API_KEY_ENTRY, COMPOSIO_BASE_ENV,
    COMPOSIO_VAULT_TAG, USER_ID,
};
use crate::app_events::{TriggerEvent, TriggerUpsertRequest, TriggerUpsertResult};
use crate::vault::{EntryInput, EntryKind, Scope, VaultService};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};
use zeroize::Zeroizing;

const CONFIG_FILE: &str = "connectors.json";
const MAX_TOOL_OUTPUT_CHARS: usize = 64 * 1024;

static GLOBAL: OnceLock<Arc<ConnectorsService>> = OnceLock::new();

/// Initializes the process-wide service (first root wins), like the vault.
pub fn init_global(root: PathBuf) -> Result<Arc<ConnectorsService>, String> {
    if let Some(service) = GLOBAL.get() {
        return Ok(service.clone());
    }
    let service = Arc::new(ConnectorsService::start(root)?);
    let _ = GLOBAL.set(service.clone());
    Ok(service)
}

pub fn global() -> Option<Arc<ConnectorsService>> {
    GLOBAL.get().cloned()
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Config {
    version: u32,
    composio_entry_id: Option<String>,
    cloudflare_token_entry_id: Option<String>,
    preferences: BTreeMap<String, BackendPreference>,
    /// Preferred active connected account id per app id (non-secret).
    active_accounts: BTreeMap<String, String>,
}

impl Config {
    fn load(root: &Path) -> Result<Self, String> {
        let path = root.join(CONFIG_FILE);
        match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|error| format!("Invalid {}: {error}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(format!("Cannot read {}: {error}", path.display())),
        }
    }

    fn save(&self, root: &Path) -> Result<(), String> {
        let path = root.join(CONFIG_FILE);
        let encoded = serde_json::to_vec_pretty(self).map_err(|error| error.to_string())?;
        let temporary = root.join(format!(".{CONFIG_FILE}.{}.tmp", rand::random::<u128>()));
        let result = (|| -> std::io::Result<()> {
            use std::io::Write;
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&temporary)?;
            file.write_all(&encoded)?;
            file.sync_all()?;
            std::fs::rename(&temporary, &path)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&temporary);
        }
        result.map_err(|error| format!("Cannot save {}: {error}", path.display()))
    }
}

type BrowserLauncher = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

#[derive(Default)]
struct CatalogState {
    cache: Option<CatalogCache>,
    error: Option<String>,
}

pub struct ConnectorsService {
    root: PathBuf,
    transport: Arc<dyn HttpTransport>,
    vault: Option<Arc<VaultService>>,
    detect: DetectInput,
    config: RwLock<Config>,
    catalog: RwLock<CatalogState>,
    trigger_cache: RwLock<TriggerCache>,
    base_url: Option<String>,
    browser: Option<BrowserLauncher>,
    notice: RwLock<Option<String>>,
}

impl ConnectorsService {
    /// Production service: real HTTP, the process Vault and the current
    /// environment for direct-MCP detection.
    pub fn start(root: PathBuf) -> Result<Self, String> {
        let transport = Arc::new(UreqTransport::new());
        let detect = DetectInput::from_process();
        let base_url = std::env::var(COMPOSIO_BASE_ENV).ok();
        let browser: BrowserLauncher = Arc::new(open_browser_url);
        Self::build(
            root,
            transport,
            crate::vault::global(),
            detect,
            base_url,
            Some(browser),
        )
    }

    /// Testable constructor with an injected transport, Vault and detection
    /// inputs. It never opens a browser.
    pub fn start_with(
        root: PathBuf,
        transport: Arc<dyn HttpTransport>,
        vault: Option<Arc<VaultService>>,
        detect: DetectInput,
        base_url: Option<String>,
    ) -> Result<Self, String> {
        Self::build(root, transport, vault, detect, base_url, None)
    }

    fn build(
        root: PathBuf,
        transport: Arc<dyn HttpTransport>,
        vault: Option<Arc<VaultService>>,
        detect: DetectInput,
        base_url: Option<String>,
        browser: Option<BrowserLauncher>,
    ) -> Result<Self, String> {
        std::fs::create_dir_all(&root)
            .map_err(|error| format!("Cannot create {}: {error}", root.display()))?;
        let (config, notice) = match Config::load(&root) {
            Ok(config) => (config, None),
            Err(error) => (Config::default(), Some(error)),
        };
        let catalog = match CatalogCache::load(&root) {
            Ok(cache) => CatalogState { cache, error: None },
            Err(error) => CatalogState {
                cache: None,
                error: Some(error),
            },
        };
        let trigger_cache = TriggerCache::load(&root).unwrap_or_default();
        Ok(Self {
            root,
            transport,
            vault,
            detect,
            config: RwLock::new(config),
            catalog: RwLock::new(catalog),
            trigger_cache: RwLock::new(trigger_cache),
            base_url,
            browser,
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

    fn update_config(
        &self,
        change: impl FnOnce(&mut Config) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut config = self
            .config
            .write()
            .map_err(|_| "Connector settings are unavailable".to_owned())?;
        let mut next = config.clone();
        change(&mut next)?;
        next.save(&self.root)?;
        *config = next;
        Ok(())
    }

    fn vault(&self) -> Result<&Arc<VaultService>, String> {
        let vault = self.vault.as_ref().ok_or_else(|| {
            "The Vault is not available. Restart Native Code to initialize it.".to_owned()
        })?;
        let status = vault.status();
        if !status.initialized {
            return Err(
                "The Vault is not ready yet. Restart Native Code to create it before saving connector credentials."
                    .into(),
            );
        }
        if status.locked {
            return Err(if status.migration_required {
                "The legacy passphrase Vault needs its one-time migration in Settings → Vault before using connector credentials.".into()
            } else {
                status.locked_message().into()
            });
        }
        Ok(vault)
    }

    /// Finds an existing Vault entry by saved id or, as a fallback, by its
    /// stable display name.
    fn secret_entry_id(
        entries: &[crate::vault::EntryView],
        previous_id: Option<&str>,
        name: &str,
    ) -> Option<String> {
        previous_id
            .and_then(|id| entries.iter().find(|entry| entry.id == id))
            .or_else(|| entries.iter().find(|entry| entry.name == name))
            .map(|entry| entry.id.clone())
    }

    fn upsert_secret(
        &self,
        previous_id: Option<&str>,
        name: &str,
        value: &str,
        notes: &str,
        tags: Vec<String>,
    ) -> Result<String, String> {
        let vault = self.vault()?;
        let entries = vault
            .list(None, None, None)
            .map_err(|error| format!("Vault: {error}"))?;
        let existing = Self::secret_entry_id(&entries, previous_id, name);
        let input = EntryInput {
            name: name.into(),
            kind: EntryKind::ApiKey,
            value: Some(value.to_owned()),
            notes: notes.into(),
            tags,
            scope: Scope::Global,
        };
        let view = match existing {
            Some(id) => vault
                .update_entry(&id, input)
                .map_err(|error| format!("Vault: {error}"))?,
            None => vault
                .add_entry(input)
                .map_err(|error| format!("Vault: {error}"))?,
        };
        Ok(view.id)
    }

    fn delete_secret(&self, previous_id: Option<&str>, name: &str) -> Result<(), String> {
        let vault = self.vault()?;
        let entries = vault
            .list(None, None, None)
            .map_err(|error| format!("Vault: {error}"))?;
        if let Some(id) = Self::secret_entry_id(&entries, previous_id, name) {
            vault
                .delete_entry(&id)
                .map_err(|error| format!("Vault: {error}"))?;
        }
        Ok(())
    }

    fn read_secret(
        &self,
        previous_id: Option<&str>,
        name: &str,
        missing_error: &str,
        empty_error: &str,
    ) -> Result<Zeroizing<String>, String> {
        let vault = self.vault()?;
        let entries = vault
            .list(None, None, None)
            .map_err(|error| format!("Vault: {error}"))?;
        let id = Self::secret_entry_id(&entries, previous_id, name)
            .ok_or_else(|| missing_error.to_owned())?;
        let value = vault
            .reveal(&id)
            .map_err(|error| format!("Vault: {error}"))?;
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err(empty_error.to_owned());
        }
        Ok(Zeroizing::new(trimmed.to_owned()))
    }

    fn client(&self, key: Zeroizing<String>) -> ComposioClient {
        ComposioClient::new(key, self.transport.clone(), self.base_url.clone())
    }

    pub fn composio_key_saved(&self) -> bool {
        self.config().composio_entry_id.is_some()
    }

    pub fn cloudflare_token_saved(&self) -> bool {
        self.config().cloudflare_token_entry_id.is_some()
    }

    /// Saves (or replaces) the Composio API key in the Vault. The key is
    /// never written to the connectors config file or returned in errors.
    pub fn save_composio_key(&self, key: &str) -> Result<(), String> {
        let key = key.trim();
        if key.is_empty() {
            return Err("Paste a Composio API key first.".into());
        }
        if key.len() > 4096 || key.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err("The Composio API key must be a single line without spaces.".into());
        }
        let previous_id = self.config().composio_entry_id;
        let id = self.upsert_secret(
            previous_id.as_deref(),
            COMPOSIO_API_KEY_ENTRY,
            key,
            "Native Code connectors: Composio API key",
            vec![COMPOSIO_VAULT_TAG.into(), "composio".into()],
        )?;
        self.update_config(|config| {
            config.version = 1;
            config.composio_entry_id = Some(id.clone());
            Ok(())
        })
    }

    /// Removes the saved Composio API key from the Vault and clears the local
    /// reference. Per-app backend preferences are kept; apps fall back to
    /// direct MCP where available. Never touches the network.
    pub fn forget_composio_key(&self) -> Result<(), String> {
        let previous_id = self.config().composio_entry_id;
        self.delete_secret(previous_id.as_deref(), COMPOSIO_API_KEY_ENTRY)?;
        self.update_config(|config| {
            config.version = 1;
            config.composio_entry_id = None;
            Ok(())
        })
    }

    /// Reads the Composio API key from the Vault for an outbound request.
    /// Callers must never log or return the returned buffer.
    pub fn composio_key(&self) -> Result<Zeroizing<String>, String> {
        let previous_id = self.config().composio_entry_id;
        self.read_secret(
            previous_id.as_deref(),
            COMPOSIO_API_KEY_ENTRY,
            "No Composio API key is saved. Add it in Settings → Connectors.",
            "The saved Composio API key is empty. Save it again in Settings → Connectors.",
        )
    }

    pub fn composio_test(&self) -> Result<String, String> {
        let key = self.composio_key()?;
        self.client(key).test_key()
    }

    /// Saves (or replaces) the Cloudflare API token in the Vault. The token
    /// is never written to connectors.json, logged or returned in errors.
    pub fn save_cloudflare_token(&self, token: &str) -> Result<(), String> {
        let token = token.trim();
        if token.is_empty() {
            return Err("Paste a Cloudflare API token first.".into());
        }
        if !direct::valid_cloudflare_token(token) {
            return Err(format!(
                "The Cloudflare API token must be a single line of {} to {} characters without spaces.",
                direct::CLOUDFLARE_TOKEN_MIN_LEN,
                direct::CLOUDFLARE_TOKEN_MAX_LEN
            ));
        }
        let previous_id = self.config().cloudflare_token_entry_id;
        let id = self.upsert_secret(
            previous_id.as_deref(),
            CLOUDFLARE_API_TOKEN_ENTRY,
            token,
            "Native Code connectors: Cloudflare API token",
            vec![COMPOSIO_VAULT_TAG.into(), CLOUDFLARE_VAULT_TAG.into()],
        )?;
        self.update_config(|config| {
            config.version = 1;
            config.cloudflare_token_entry_id = Some(id.clone());
            Ok(())
        })
    }

    /// Removes the saved Cloudflare API token from the Vault and clears the
    /// local reference. Never touches the network.
    pub fn forget_cloudflare_token(&self) -> Result<(), String> {
        let previous_id = self.config().cloudflare_token_entry_id;
        self.delete_secret(previous_id.as_deref(), CLOUDFLARE_API_TOKEN_ENTRY)?;
        self.update_config(|config| {
            config.version = 1;
            config.cloudflare_token_entry_id = None;
            Ok(())
        })
    }

    /// Reads the Cloudflare API token from the Vault. Callers must never log
    /// or return the returned buffer.
    pub fn cloudflare_token(&self) -> Result<Zeroizing<String>, String> {
        let previous_id = self.config().cloudflare_token_entry_id;
        self.read_secret(
            previous_id.as_deref(),
            CLOUDFLARE_API_TOKEN_ENTRY,
            "No Cloudflare API token is saved. Add it in Marketplace → Apps → Cloudflare.",
            "The saved Cloudflare API token is empty. Save it again in Marketplace → Apps → Cloudflare.",
        )
    }

    /// Probes the official Cloudflare MCP server (`initialize` + `tools/list`)
    /// with the detected token (Vault over environment). Never returns the
    /// token in errors.
    pub fn cloudflare_test(&self) -> Result<String, String> {
        let detection = self.direct_detection();
        let Some(token) = detection.cloudflare_token.as_ref() else {
            return Err(
                "No Cloudflare API token detected. Add one in Marketplace → Apps → Cloudflare, or set CLOUDFLARE_API_TOKEN / CF_API_TOKEN."
                    .into(),
            );
        };
        let result = cloudflare::probe(Some(token.as_str()), self.transport.as_ref())?;
        Ok(format!(
            "Cloudflare MCP is ready ({}: {} tools available).",
            result.server, result.tools
        ))
    }

    pub fn direct_detection(&self) -> DirectDetection {
        let mut detection = direct::detect(&self.detect);
        // The Vault token has priority over CLOUDFLARE_API_TOKEN / CF_API_TOKEN.
        // A locked or unreadable Vault silently falls back to the environment;
        // `cloudflare_token_saved` and the Composio/Vault error banners expose
        // the lock state elsewhere.
        if let Ok(token) = self.cloudflare_token() {
            detection.set_cloudflare_token(token, "Vault");
        }
        detection
    }

    pub fn direct_status(&self) -> DirectStatusView {
        self.direct_detection().view()
    }

    pub fn direct_servers(&self) -> Vec<DirectServer> {
        let detection = self.direct_detection();
        direct::direct_servers(&detection, &self.config().preferences, CATALOG)
    }

    fn catalog_state(&self) -> (Option<CatalogCache>, Option<String>) {
        self.catalog
            .read()
            .map(|state| (state.cache.clone(), state.error.clone()))
            .unwrap_or((None, None))
    }

    fn catalog_needs_refresh(&self) -> bool {
        let now = catalog_cache::now_ms();
        self.catalog
            .read()
            .map(|state| state.cache.as_ref().is_none_or(|cache| cache.is_stale(now)))
            .unwrap_or(true)
    }

    fn catalog_entries(&self) -> Vec<CatalogEntry> {
        let remote = self
            .catalog
            .read()
            .ok()
            .and_then(|state| state.cache.as_ref().map(|cache| cache.apps.clone()))
            .unwrap_or_default();
        combined_entries(&remote)
    }

    fn resolve_entry(&self, app_id: &str) -> Option<CatalogEntry> {
        let app_id = app_id.trim();
        if app_id.is_empty() {
            return None;
        }
        let entries = self.catalog_entries();
        entries
            .iter()
            .find(|app| app.id == app_id)
            .or_else(|| {
                entries
                    .iter()
                    .find(|app| app.id.eq_ignore_ascii_case(app_id))
            })
            .or_else(|| {
                entries
                    .iter()
                    .find(|app| app.composio_slug.eq_ignore_ascii_case(app_id))
            })
            .cloned()
    }

    fn refresh_catalog_with_key(&self, key: Zeroizing<String>) -> Result<(), String> {
        let apps = self.client(key).list_toolkits()?;
        let cache = CatalogCache::new(catalog_cache::now_ms(), apps);
        cache.save(&self.root)?;
        let mut state = self
            .catalog
            .write()
            .map_err(|_| "The connector catalog is unavailable.".to_owned())?;
        state.cache = Some(cache);
        state.error = None;
        Ok(())
    }

    /// Forces a remote catalog refresh, persists the cache and returns the
    /// updated snapshot. Errors keep the previous cache/curated catalog.
    pub fn refresh_catalog(&self) -> Result<Snapshot, String> {
        let key = self.composio_key()?;
        if let Err(error) = self.refresh_catalog_with_key(key) {
            if let Ok(mut state) = self.catalog.write() {
                state.error = Some(error.clone());
            }
            return Err(error);
        }
        Ok(self.snapshot())
    }

    fn snapshot_internal(&self, refresh_catalog: bool) -> Snapshot {
        let detection = self.direct_detection();
        let direct_view = detection.view();
        let config = self.config();
        let key_saved = config.composio_entry_id.is_some();
        if refresh_catalog && key_saved && self.catalog_needs_refresh() {
            if let Ok(key) = self.composio_key() {
                if let Err(error) = self.refresh_catalog_with_key(key) {
                    if let Ok(mut state) = self.catalog.write() {
                        state.error = Some(error);
                    }
                }
            }
        }
        let (cache, catalog_error) = self.catalog_state();
        let now = catalog_cache::now_ms();
        let catalog_stale = cache.as_ref().is_none_or(|cache| cache.is_stale(now));
        let catalog_fetched_at_ms = cache.as_ref().map(|cache| cache.fetched_at_ms);
        let remote_apps = cache.map(|cache| cache.apps).unwrap_or_default();
        let (composio_ready, accounts, composio_error) = match self.composio_key() {
            Ok(key) => match self.client(key).list_connected_accounts() {
                Ok(accounts) => (true, accounts, None),
                Err(error) => (true, Vec::new(), Some(error)),
            },
            Err(error) => {
                let message = if key_saved {
                    Some(error)
                } else if error.starts_with("No Composio API key") {
                    None
                } else {
                    Some(error)
                };
                (false, Vec::new(), message)
            }
        };
        let entries = combined_entries(&remote_apps);
        let catalog_remote_apps = entries.iter().filter(|app| !app.featured).count();
        let apps = catalog_views(&detection, &config, &accounts, key_saved, &entries);
        Snapshot {
            apps,
            direct: direct_view,
            composio_key_saved: key_saved,
            cloudflare_token_saved: config.cloudflare_token_entry_id.is_some(),
            composio_ready,
            composio_error,
            user_id: USER_ID.into(),
            catalog_remote_apps,
            catalog_fetched_at_ms,
            catalog_stale,
            catalog_error,
        }
    }

    /// Full snapshot for the Settings page and the agents' `connectors_list`.
    /// Serves the cached remote catalog without starting a network refresh.
    pub fn snapshot(&self) -> Snapshot {
        self.snapshot_internal(false)
    }

    /// Snapshot that refreshes the remote catalog when the cache is missing or
    /// stale and a Composio API key is available. A failed refresh is reported
    /// in `catalog_error` while cached/curated apps still render.
    pub fn snapshot_with_catalog_refresh(&self) -> Snapshot {
        self.snapshot_internal(true)
    }

    /// Fallback snapshot used by the UI before the service is initialized.
    pub fn default_snapshot() -> Snapshot {
        let detection = DirectDetection {
            github_token: None,
            github_source: None,
            cloudflare_token: None,
            cloudflare_source: None,
            google_oauth: None,
            google_adc: None,
            google_gcloud: false,
            uvx_available: false,
        };
        let entries = combined_entries(&[]);
        let apps = catalog_views(&detection, &Config::default(), &[], false, &entries);
        Snapshot {
            apps,
            direct: detection.view(),
            composio_key_saved: false,
            cloudflare_token_saved: false,
            composio_ready: false,
            composio_error: None,
            user_id: USER_ID.into(),
            catalog_remote_apps: 0,
            catalog_fetched_at_ms: None,
            catalog_stale: true,
            catalog_error: None,
        }
    }

    pub fn set_preference(
        &self,
        app_id: &str,
        preference: BackendPreference,
    ) -> Result<(), String> {
        let app = self
            .resolve_entry(app_id)
            .ok_or_else(|| format!("Unknown app {app_id:?}."))?;
        if preference == BackendPreference::Direct && !app.direct_supported() {
            return Err(format!(
                "{} has no direct MCP backend; use Composio or Auto.",
                app.name
            ));
        }
        self.update_config(|config| {
            config.version = 1;
            if preference == BackendPreference::Auto {
                config.preferences.remove(&app.id);
            } else {
                config.preferences.insert(app.id.clone(), preference);
            }
            Ok(())
        })
    }

    pub fn preference(&self, app_id: &str) -> BackendPreference {
        self.resolve_entry(app_id)
            .and_then(|app| self.config().preferences.get(&app.id).copied())
            .unwrap_or_default()
    }

    /// Resolves the effective backend for an app given detection and current
    /// Composio connection state. Used by both UI snapshots and tool calls.
    fn effective_backend(
        &self,
        app: &CatalogEntry,
        preference: BackendPreference,
        detection: &DirectDetection,
        key_saved: bool,
        composio_connected: bool,
    ) -> (Option<Backend>, bool, bool) {
        resolve_backend(
            app.direct_supported(),
            preference,
            app.direct_ready(detection),
            key_saved,
            composio_connected,
            app.direct == DirectSupport::Cloudflare,
        )
    }

    pub fn connect(&self, app_id: &str) -> Result<ConnectOutcome, String> {
        self.connect_with_alias(app_id, None)
    }

    /// Starts the connection flow for an app. For Composio, `alias` labels the
    /// new account (e.g. "Personal", "Work") and becomes the preferred active
    /// account once the link is created.
    pub fn connect_with_alias(
        &self,
        app_id: &str,
        alias: Option<&str>,
    ) -> Result<ConnectOutcome, String> {
        let app = self
            .resolve_entry(app_id)
            .ok_or_else(|| format!("Unknown app {app_id:?}."))?;
        let detection = self.direct_detection();
        let preference = self.preference(&app.id);
        let direct_ready = app.direct_ready(&detection);
        let view = detection.view();
        let direct_detail = direct_detail_for(app.direct, &view);
        if app.direct_supported() && preference != BackendPreference::Composio && direct_ready {
            return Ok(ConnectOutcome::Direct {
                app: app.id.clone(),
                detail: direct_detail,
            });
        }
        let key = match self.composio_key() {
            Ok(key) => key,
            Err(error) if app.direct_supported() => return Err(format!("{error} {direct_detail}")),
            Err(error) => return Err(error),
        };
        let link = self.client(key).connect(&app.composio_slug, alias)?;
        if !link.connected_account_id.is_empty() {
            let app_id = app.id.clone();
            let account_id = link.connected_account_id.clone();
            let _ = self.update_config(|config| {
                config.version = 1;
                config.active_accounts.insert(app_id, account_id);
                Ok(())
            });
        }
        Ok(ConnectOutcome::OAuth {
            app: app.id,
            redirect_url: link.redirect_url,
            connected_account_id: link.connected_account_id,
            session_id: link.session_id,
        })
    }

    /// Opens a Connect Link in the system browser when the service was
    /// started in production mode (tests have no browser launcher).
    pub fn open_connect_url(&self, url: &str) -> Result<(), String> {
        let Some(browser) = &self.browser else {
            return Ok(());
        };
        browser(url)
    }

    pub fn disconnect(&self, app_id: &str) -> Result<usize, String> {
        let app = self
            .resolve_entry(app_id)
            .ok_or_else(|| format!("Unknown app {app_id:?}."))?;
        let detection = self.direct_detection();
        let key = match self.composio_key() {
            Ok(key) => key,
            Err(error) => {
                if app.direct_ready(&detection) {
                    if app.direct == DirectSupport::Cloudflare {
                        return Err(
                            "Cloudflare uses direct MCP with an API token (saved in the Vault or the environment). Use Forget token in Marketplace → Apps → Cloudflare, or switch the backend to Composio."
                                .into(),
                        );
                    }
                    return Err(
                        "This app uses direct MCP configured outside Native Code (gh auth or Google Cloud). Change that configuration or switch the backend to Composio."
                            .into(),
                    );
                }
                return Err(error);
            }
        };
        let removed = self.client(key).disconnect(&app.composio_slug)?;
        if removed > 0 {
            let app_id = app.id.clone();
            let _ = self.update_config(|config| {
                config.active_accounts.remove(&app_id);
                Ok(())
            });
        }
        Ok(removed)
    }

    /// Cached/curated app list for synchronous selectors (no network).
    pub fn catalog_apps(&self) -> Vec<CatalogAppView> {
        self.catalog_entries()
            .into_iter()
            .map(|app| CatalogAppView {
                category_label: app.category_label().to_owned(),
                id: app.id,
                name: app.name,
                composio_slug: app.composio_slug,
                category: app.category,
                monogram: app.monogram,
                accent: app.accent,
                featured: app.featured,
            })
            .collect()
    }

    /// Connected accounts for one app (metadata only) used by the app-event
    /// editor selector.
    pub fn app_accounts(&self, app_id: &str) -> Result<Vec<AccountView>, String> {
        let app = self
            .resolve_entry(app_id)
            .ok_or_else(|| format!("Unknown app {app_id:?}."))?;
        let key = self.composio_key()?;
        let accounts = self.client(key).list_connected_accounts()?;
        let preferred = self.config().active_accounts.get(&app.id).cloned();
        let active = active_account_for(&accounts, &app.composio_slug, preferred.as_deref());
        let active_id = active.map(|account| account.id.as_str());
        Ok(accounts
            .iter()
            .filter(|account| account.toolkit.eq_ignore_ascii_case(&app.composio_slug))
            .map(|account| AccountView {
                id: account.id.clone(),
                label: account.label(),
                alias: account.alias.clone(),
                display_name: account.display_name.clone(),
                status: account.status.clone(),
                active: active_id == Some(account.id.as_str()),
                disabled: account.disabled,
            })
            .collect())
    }

    /// Lists trigger types for an app, using the per-toolkit 24 h cache and
    /// falling back to stale data with an error note when Composio fails.
    pub fn trigger_types(&self, app_id: &str) -> Result<TriggerTypesResult, String> {
        let app = self
            .resolve_entry(app_id)
            .ok_or_else(|| format!("Unknown app {app_id:?}."))?;
        let toolkit = app.composio_slug.clone();
        let now = catalog_cache::now_ms();
        let cached = self
            .trigger_cache
            .read()
            .ok()
            .and_then(|cache| cache.entry(&toolkit).cloned());
        let fresh = cached
            .as_ref()
            .filter(|entry| !entry.is_stale(now))
            .cloned();
        if let Some(entry) = &fresh {
            return Ok(TriggerTypesResult {
                app: app.id,
                toolkit,
                triggers: entry.triggers.clone(),
                fetched_at_ms: Some(entry.fetched_at_ms),
                stale: false,
                error: None,
            });
        }
        let key = match self.composio_key() {
            Ok(key) => key,
            Err(error) => {
                if let Some(entry) = cached.as_ref() {
                    return Ok(TriggerTypesResult {
                        app: app.id,
                        toolkit,
                        triggers: entry.triggers.clone(),
                        fetched_at_ms: Some(entry.fetched_at_ms),
                        stale: true,
                        error: Some(error),
                    });
                }
                return Err(error);
            }
        };
        match self.client(key).list_trigger_types(&toolkit) {
            Ok(triggers) => {
                let fetched_at_ms = catalog_cache::now_ms();
                let save_result = match self.trigger_cache.write() {
                    Ok(mut cache) => {
                        cache.put(&toolkit, fetched_at_ms, triggers.clone());
                        cache.save(&self.root)
                    }
                    Err(_) => Err("The trigger cache is unavailable.".to_owned()),
                };
                if let Err(error) = &save_result {
                    if cached.is_some() {
                        return Ok(TriggerTypesResult {
                            app: app.id,
                            toolkit,
                            triggers,
                            fetched_at_ms: Some(fetched_at_ms),
                            stale: false,
                            error: Some(error.clone()),
                        });
                    }
                }
                Ok(TriggerTypesResult {
                    app: app.id,
                    toolkit,
                    triggers,
                    fetched_at_ms: Some(fetched_at_ms),
                    stale: false,
                    error: save_result.err(),
                })
            }
            Err(error) => {
                if let Some(entry) = cached.as_ref() {
                    return Ok(TriggerTypesResult {
                        app: app.id,
                        toolkit,
                        triggers: entry.triggers.clone(),
                        fetched_at_ms: Some(entry.fetched_at_ms),
                        stale: true,
                        error: Some(error),
                    });
                }
                Err(error)
            }
        }
    }

    /// Creates/updates the Composio trigger instance for an app-event
    /// trigger, resolving and pinning its connected account.
    pub fn app_event_upsert(
        &self,
        request: &TriggerUpsertRequest,
    ) -> Result<TriggerUpsertResult, String> {
        let toolkit = request.toolkit.trim().to_ascii_lowercase();
        let slug = request.slug.trim().to_ascii_uppercase();
        if toolkit.is_empty() || slug.is_empty() {
            return Err("App event triggers need an app and a trigger type.".into());
        }
        let key = self.composio_key()?;
        let client = self.client(key);
        let accounts = client.list_connected_accounts()?;
        let requested = request
            .account
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let selected = match requested {
            Some(requested) => resolve_requested_account(&accounts, &toolkit, requested)?,
            None => {
                let app_id = catalog::find_by_composio_slug(&toolkit)
                    .map(|app| app.id.to_owned())
                    .unwrap_or_else(|| toolkit.clone());
                let preferred = self.config().active_accounts.get(&app_id).cloned();
                active_account_for(&accounts, &toolkit, preferred.as_deref()).ok_or_else(|| {
                    format!(
                        "{toolkit} is not connected via Composio. Connect it in Settings → Connectors before subscribing to app events."
                    )
                })?
            }
        };
        let upserted = client.upsert_trigger(&slug, &request.config, Some(selected.id.as_str()))?;
        Ok(TriggerUpsertResult {
            trigger_id: upserted.trigger_id,
            delivery_type: upserted.delivery_type,
            fallback_reason: upserted.fallback_reason,
            polling_interval: upserted.polling_interval,
            account_id: selected.id.clone(),
            account_label: selected.label(),
        })
    }

    pub fn app_event_pause(&self, trigger_id: &str) -> Result<(), String> {
        let key = self.composio_key()?;
        self.client(key).set_trigger_status(trigger_id, false)
    }

    pub fn app_event_resume(&self, trigger_id: &str) -> Result<(), String> {
        let key = self.composio_key()?;
        self.client(key).set_trigger_status(trigger_id, true)
    }

    pub fn app_event_delete(&self, trigger_id: &str) -> Result<(), String> {
        let key = self.composio_key()?;
        self.client(key).delete_trigger(trigger_id)
    }

    pub fn app_event_poll(
        &self,
        trigger_id: &str,
        from_ms: i64,
        to_ms: i64,
        limit: usize,
    ) -> Result<Vec<TriggerEvent>, String> {
        let key = self.composio_key()?;
        self.client(key)
            .list_trigger_logs(trigger_id, from_ms, to_ms, limit)
    }

    pub fn test(&self, app_id: &str) -> Result<String, String> {
        let app = self
            .resolve_entry(app_id)
            .ok_or_else(|| format!("Unknown app {app_id:?}."))?;
        let detection = self.direct_detection();
        let view = detection.view();
        let preference = self
            .config()
            .preferences
            .get(&app.id)
            .copied()
            .unwrap_or_default();
        let direct_ready = app.direct_ready(&detection);
        let direct_hint = direct_detail_for(app.direct, &view);
        if app.direct_supported() && preference != BackendPreference::Composio && direct_ready {
            return Ok(direct_hint);
        }
        let key = match self.composio_key() {
            Ok(key) => key,
            Err(_error) if app.direct_supported() && preference == BackendPreference::Direct => {
                return Err(format!("Direct MCP is not ready. {direct_hint}"))
            }
            Err(error) => return Err(error),
        };
        match self.client(key).test_connection(&app.composio_slug) {
            Ok(message) => Ok(message),
            Err(error) if app.direct_supported() && preference == BackendPreference::Auto => {
                Err(format!("{error} Direct MCP: {direct_hint}"))
            }
            Err(error) => Err(error),
        }
    }

    /// Switches the preferred active Composio account for an app (label or
    /// id from the connected accounts list). Persists the non-secret account
    /// id in `connectors.json` and returns the selected label.
    pub fn set_active_account(&self, app_id: &str, account: &str) -> Result<String, String> {
        let app = self
            .resolve_entry(app_id)
            .ok_or_else(|| format!("Unknown app {app_id:?}."))?;
        let key = self.composio_key()?;
        let accounts = self.client(key).list_connected_accounts()?;
        let selected = resolve_requested_account(&accounts, &app.composio_slug, account)?;
        let label = selected.label();
        let account_id = selected.id.clone();
        let entry_id = app.id;
        self.update_config(|config| {
            config.version = 1;
            config.active_accounts.insert(entry_id, account_id);
            Ok(())
        })?;
        Ok(label)
    }

    pub fn search_actions(
        &self,
        query: &str,
        app_id: Option<&str>,
        limit: usize,
    ) -> Result<ActionSearch, String> {
        let detection = self.direct_detection();
        let config = self.config();
        let key_saved = config.composio_entry_id.is_some();
        let app = match app_id {
            Some(id) => Some(
                self.resolve_entry(id)
                    .ok_or_else(|| format!("Unknown app {id:?}. Call connectors_list."))?,
            ),
            None => None,
        };
        if let Some(app) = &app {
            let preference = config.preferences.get(&app.id).copied().unwrap_or_default();
            let direct_ready = app.direct_ready(&detection);
            if app.direct_supported() && preference != BackendPreference::Composio && direct_ready {
                let (tools, note) = direct_action_hint(app.direct);
                return Ok(ActionSearch {
                    backend: Backend::Direct,
                    actions: Vec::new(),
                    app: Some(app.id.clone()),
                    app_name: Some(app.name.clone()),
                    note: Some(note),
                    tools,
                });
            }
            if app.direct_supported() && preference == BackendPreference::Direct && !direct_ready {
                return Err(format!(
                    "Direct MCP is not ready for {}. {}",
                    app.name,
                    direct_detail_for(app.direct, &detection.view())
                ));
            }
        }
        let key = self.composio_key()?;
        let toolkit = app.as_ref().map(|app| app.composio_slug.as_str());
        let actions = self.client(key).search_tools(query, toolkit, limit)?;
        // Hide actions from apps that are currently served by direct MCP, so
        // the model does not try to execute them through Composio.
        let actions: Vec<ActionSummary> = actions
            .into_iter()
            .filter(|action| {
                let Some(mapped) = catalog::find_by_composio_slug(&action.toolkit) else {
                    return true;
                };
                let preference = config
                    .preferences
                    .get(mapped.id)
                    .copied()
                    .unwrap_or_default();
                let (backend, _, _) = resolve_backend(
                    mapped.direct != DirectSupport::None,
                    preference,
                    match mapped.direct {
                        DirectSupport::GitHub => detection.github_ready(),
                        DirectSupport::GoogleWorkspace => detection.google_ready(),
                        DirectSupport::Cloudflare => detection.cloudflare_ready(),
                        DirectSupport::None => false,
                    },
                    key_saved,
                    false,
                    mapped.direct == DirectSupport::Cloudflare,
                );
                backend != Some(Backend::Direct)
            })
            .collect();
        Ok(ActionSearch {
            backend: Backend::Composio,
            actions,
            app: app.as_ref().map(|app| app.id.clone()),
            app_name: app.as_ref().map(|app| app.name.clone()),
            note: None,
            tools: Vec::new(),
        })
    }

    /// Runs one Composio action. Approval of write actions is not decided
    /// here: the service knows no session. Session turns go through
    /// [`super::tools::execute_for_session`], which pauses for the user.
    pub fn execute_action(
        &self,
        tool_slug: &str,
        arguments: &Value,
        account: Option<&str>,
    ) -> Result<Value, String> {
        let slug = tool_slug.trim().to_ascii_uppercase();
        let detection = self.direct_detection();
        let config = self.config();
        let key_saved = config.composio_entry_id.is_some();
        let entries = self.catalog_entries();
        let mapped = entry_for_tool_slug(&entries, tool_slug.trim()).cloned();
        if let Some(app) = &mapped {
            let preference = config.preferences.get(&app.id).copied().unwrap_or_default();
            let (backend, _, _) =
                self.effective_backend(app, preference, &detection, key_saved, false);
            if backend == Some(Backend::Direct) {
                if !app.direct_ready(&detection) {
                    return Err(format!(
                        "Direct MCP is not ready for {}. {}",
                        app.name,
                        direct_detail_for(app.direct, &detection.view())
                    ));
                }
                return Err(format!(
                    "{} is connected via direct MCP. Use its injected MCP tools instead of connectors_execute (call connectors_search with app={} for a hint).",
                    app.name, app.id
                ));
            }
        }
        let key = self.composio_key()?;
        let client = self.client(key);
        let requested_account = account.map(str::trim).filter(|value| !value.is_empty());
        let mut account_id = None;
        if let Some(app) = &mapped {
            let accounts = client.list_connected_accounts()?;
            let selected = match requested_account {
                Some(requested) => Some(resolve_requested_account(
                    &accounts,
                    &app.composio_slug,
                    requested,
                )?),
                None => active_account_for(
                    &accounts,
                    &app.composio_slug,
                    config.active_accounts.get(&app.id).map(String::as_str),
                ),
            };
            match selected {
                Some(account) => account_id = Some(account.id.clone()),
                None => {
                    return Err(format!(
                        "{} is not connected via Composio. Connect it in Settings → Connectors, or use direct MCP if available.",
                        app.name
                    ))
                }
            }
        } else if let Some(requested) = requested_account {
            let accounts = client.list_connected_accounts()?;
            let found = accounts
                .iter()
                .find(|account| account.id == requested)
                .or_else(|| accounts.iter().find(|account| account.matches(requested)));
            match found {
                Some(account) if account.is_active() => account_id = Some(account.id.clone()),
                Some(account) => {
                    return Err(format!(
                        "Account {} ({}) is not active (status {}). Choose an active account or reconnect it.",
                        account.label(),
                        account.id,
                        account.status
                    ))
                }
                None if valid_account_id(requested) => account_id = Some(requested.to_owned()),
                None => {
                    return Err(format!(
                        "No active connected account matches {requested:?}. Use connectors_list to see account labels and ids."
                    ))
                }
            }
        }
        let result = client.execute_tool(&slug, arguments, account_id.as_deref())?;
        let mut text = serde_json::to_string(&result).map_err(|error| error.to_string())?;
        if text.chars().count() > MAX_TOOL_OUTPUT_CHARS {
            text = format!(
                "{}… [truncated at {MAX_TOOL_OUTPUT_CHARS} characters]",
                text.chars().take(MAX_TOOL_OUTPUT_CHARS).collect::<String>()
            );
            return Ok(serde_json::json!({"truncated": true, "text": text}));
        }
        Ok(result)
    }
}

#[derive(Clone, Debug)]
struct CatalogEntry {
    id: String,
    name: String,
    category: String,
    description: String,
    composio_slug: String,
    direct: DirectSupport,
    monogram: String,
    accent: u32,
    featured: bool,
    logo_url: Option<String>,
}

impl CatalogEntry {
    fn from_curated(app: &AppDef) -> Self {
        Self {
            id: app.id.to_owned(),
            name: app.name.to_owned(),
            category: app.category.to_owned(),
            description: app.description.to_owned(),
            composio_slug: app.composio_slug.to_owned(),
            direct: app.direct,
            monogram: app.monogram.to_owned(),
            accent: app.accent,
            featured: true,
            logo_url: None,
        }
    }

    fn from_remote(app: &RemoteApp) -> Self {
        let slug = app.slug.trim();
        let category = if CATEGORIES
            .iter()
            .any(|(id, _)| *id == app.category.as_str())
        {
            app.category.clone()
        } else {
            "other".to_owned()
        };
        Self {
            id: slug.to_owned(),
            name: if app.name.trim().is_empty() {
                slug.to_owned()
            } else {
                app.name.trim().to_owned()
            },
            category,
            description: app.description.trim().to_owned(),
            composio_slug: slug.to_owned(),
            direct: DirectSupport::None,
            monogram: catalog::monogram_for_remote(&app.name, slug),
            accent: catalog::accent_for_remote(slug),
            featured: false,
            logo_url: app.logo_url.clone(),
        }
    }

    fn direct_supported(&self) -> bool {
        self.direct != DirectSupport::None
    }

    fn direct_ready(&self, detection: &DirectDetection) -> bool {
        match self.direct {
            DirectSupport::GitHub => detection.github_ready(),
            DirectSupport::GoogleWorkspace => detection.google_ready(),
            DirectSupport::Cloudflare => detection.cloudflare_ready(),
            DirectSupport::None => false,
        }
    }

    fn category_label(&self) -> &'static str {
        catalog::category_label(&self.category)
    }
}

fn combined_entries(remote: &[RemoteApp]) -> Vec<CatalogEntry> {
    let mut entries: Vec<CatalogEntry> = CATALOG.iter().map(CatalogEntry::from_curated).collect();
    let reserved: HashSet<String> = entries
        .iter()
        .flat_map(|app| [app.id.clone(), app.composio_slug.clone()])
        .collect();
    let mut remote_sorted: Vec<&RemoteApp> = remote
        .iter()
        .filter(|app| catalog::is_valid_remote_slug(app.slug.trim()))
        .collect();
    remote_sorted.sort_by(|left, right| {
        left.name
            .to_ascii_lowercase()
            .cmp(&right.name.to_ascii_lowercase())
            .then_with(|| left.slug.cmp(&right.slug))
    });
    let mut seen: HashSet<String> = HashSet::new();
    for app in remote_sorted {
        let slug = app.slug.trim();
        if reserved.contains(slug) || !seen.insert(slug.to_owned()) {
            continue;
        }
        entries.push(CatalogEntry::from_remote(app));
    }
    entries
}

fn entry_for_tool_slug<'a>(
    entries: &'a [CatalogEntry],
    tool_slug: &str,
) -> Option<&'a CatalogEntry> {
    let lower = tool_slug.trim().to_ascii_lowercase();
    entries
        .iter()
        .filter(|app| {
            lower == app.composio_slug
                || lower
                    .strip_prefix(&app.composio_slug)
                    .is_some_and(|rest| rest.starts_with('_'))
        })
        .max_by_key(|app| app.composio_slug.len())
}

fn resolve_backend(
    direct_supported: bool,
    preference: BackendPreference,
    direct_ready: bool,
    key_saved: bool,
    composio_connected: bool,
    direct_only: bool,
) -> (Option<Backend>, bool, bool) {
    if direct_supported && preference != BackendPreference::Composio && direct_ready {
        return (Some(Backend::Direct), false, true);
    }
    match preference {
        BackendPreference::Composio => (Some(Backend::Composio), false, composio_connected),
        BackendPreference::Direct if direct_supported => {
            if direct_only || !(composio_connected || key_saved) {
                // Cloudflare never silently switches to Composio under an
                // explicit Direct preference: it stays Direct and reports the
                // missing token through the hint.
                (Some(Backend::Direct), false, false)
            } else {
                (Some(Backend::Composio), true, composio_connected)
            }
        }
        BackendPreference::Direct => (Some(Backend::Composio), false, composio_connected),
        BackendPreference::Auto => {
            if direct_supported && !direct_ready && (composio_connected || key_saved) {
                (Some(Backend::Composio), true, composio_connected)
            } else if !direct_supported {
                (Some(Backend::Composio), false, composio_connected)
            } else {
                (None, false, false)
            }
        }
    }
}

fn direct_detail_for(direct: DirectSupport, view: &DirectStatusView) -> String {
    match direct {
        DirectSupport::GitHub => view.github_hint.clone(),
        DirectSupport::GoogleWorkspace => view.google_hint.clone(),
        DirectSupport::Cloudflare => view.cloudflare_hint.clone(),
        DirectSupport::None => String::new(),
    }
}

fn active_account_for<'a>(
    accounts: &'a [ConnectedAccount],
    toolkit: &str,
    preferred: Option<&str>,
) -> Option<&'a ConnectedAccount> {
    let matches_active = |account: &&ConnectedAccount| {
        account.toolkit.eq_ignore_ascii_case(toolkit) && account.is_active()
    };
    if let Some(preferred) = preferred {
        if let Some(found) = accounts
            .iter()
            .find(|account| matches_active(account) && account.id == preferred)
        {
            return Some(found);
        }
    }
    accounts.iter().find(matches_active)
}

fn resolve_requested_account<'a>(
    accounts: &'a [ConnectedAccount],
    toolkit: &str,
    requested: &str,
) -> Result<&'a ConnectedAccount, String> {
    let requested = requested.trim();
    if requested.is_empty() {
        return Err("Provide an account label or id.".into());
    }
    let matching: Vec<&ConnectedAccount> = accounts
        .iter()
        .filter(|account| account.toolkit.eq_ignore_ascii_case(toolkit))
        .collect();
    let found = matching
        .iter()
        .copied()
        .find(|account| account.id == requested)
        .or_else(|| {
            matching
                .iter()
                .copied()
                .find(|account| account.matches(requested))
        });
    let Some(found) = found else {
        if matching.is_empty() {
            return Err(format!(
                "{toolkit} has no connected accounts in Composio. Connect it in Settings → Connectors."
            ));
        }
        let available = matching
            .iter()
            .map(|account| format!("{} ({})", account.label(), account.id))
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!(
            "No connected account matches {requested:?} for {toolkit}. Available accounts: {available}."
        ));
    };
    if !found.is_active() {
        return Err(format!(
            "Account {} ({}) is not active (status {}). Choose an active account or reconnect it.",
            found.label(),
            found.id,
            found.status
        ));
    }
    Ok(found)
}

fn catalog_views(
    detection: &DirectDetection,
    config: &Config,
    accounts: &[ConnectedAccount],
    key_saved: bool,
    entries: &[CatalogEntry],
) -> Vec<AppView> {
    let direct_view = detection.view();
    entries
        .iter()
        .cloned()
        .map(|app| {
            let preference = config.preferences.get(&app.id).copied().unwrap_or_default();
            let direct_supported = app.direct_supported();
            let direct_ready = app.direct_ready(detection);
            let direct_detail = direct_detail_for(app.direct, &direct_view);
            let preferred = config.active_accounts.get(&app.id).map(String::as_str);
            let active = active_account_for(accounts, &app.composio_slug, preferred);
            let active_id = active.map(|account| account.id.as_str());
            let composio_connected = active.is_some();
            let account_views = accounts
                .iter()
                .filter(|account| account.toolkit.eq_ignore_ascii_case(&app.composio_slug))
                .map(|account| AccountView {
                    id: account.id.clone(),
                    label: account.label(),
                    alias: account.alias.clone(),
                    display_name: account.display_name.clone(),
                    status: account.status.clone(),
                    active: active_id == Some(account.id.as_str()),
                    disabled: account.disabled,
                })
                .collect();
            let (effective_backend, fallback, _) = resolve_backend(
                direct_supported,
                preference,
                direct_ready,
                key_saved,
                composio_connected,
                app.direct == DirectSupport::Cloudflare,
            );
            let connected = match effective_backend {
                Some(Backend::Direct) => direct_ready,
                Some(Backend::Composio) => composio_connected,
                None => false,
            };
            let category_label = app.category_label();
            AppView {
                id: app.id,
                name: app.name,
                category: app.category,
                category_label: category_label.into(),
                description: app.description,
                monogram: app.monogram,
                accent: app.accent,
                composio_slug: app.composio_slug,
                direct_supported,
                preference,
                direct_ready,
                direct_detail,
                composio_connected,
                composio_account: active.map(|account| account.label()),
                composio_account_id: active.map(|account| account.id.clone()),
                composio_accounts: account_views,
                featured: app.featured,
                logo_url: app.logo_url,
                effective_backend,
                fallback,
                connected,
            }
        })
        .collect()
}

fn direct_action_hint(direct: DirectSupport) -> (Vec<String>, String) {
    match direct {
        DirectSupport::GitHub => (
            [
                "search_repositories",
                "get_file_contents",
                "search_code",
                "list_issues",
                "issue_read",
                "list_pull_requests",
                "pull_request_read",
                "create_pull_request",
                "create_issue",
                "list_commits",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
            "GitHub is connected via direct MCP (the official remote GitHub MCP server is injected as `github` in providers that support per-turn MCP). Use those MCP tools directly instead of connectors_execute.".into(),
        ),
        DirectSupport::GoogleWorkspace => (
            [
                "search_gmail_messages",
                "get_events",
                "search_drive_files",
                "get_drive_file_content",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
            "Google Workspace is connected via direct MCP (workspace-mcp is injected as `google_workspace` in providers that support per-turn MCP). Use those MCP tools directly instead of connectors_execute.".into(),
        ),
        DirectSupport::Cloudflare => (
            [
                "dns_records_list",
                "zones_list",
                "workers_list",
                "kv_namespaces_list",
                "r2_buckets_list",
                "d1_databases_list",
                "pages_projects_list",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
            "Cloudflare is connected via direct MCP (the official remote Cloudflare MCP server is injected as `cloudflare` in providers that support per-turn MCP). Use those MCP tools directly instead of connectors_execute.".into(),
        ),
        DirectSupport::None => (Vec::new(), String::new()),
    }
}

/// Curated app list when no `ConnectorsService` has been initialized (tests,
/// early startup or selectors that must work without network access).
pub fn curated_catalog_apps() -> Vec<CatalogAppView> {
    combined_entries(&[])
        .into_iter()
        .map(|app| CatalogAppView {
            category_label: app.category_label().to_owned(),
            id: app.id,
            name: app.name,
            composio_slug: app.composio_slug,
            category: app.category,
            monogram: app.monogram,
            accent: app.accent,
            featured: app.featured,
        })
        .collect()
}

/// Verbs of actions that create, modify, send or delete data.
const WRITE_VERBS: &[&str] = &[
    "CREATE", "UPDATE", "DELETE", "REMOVE", "SEND", "EDIT", "WRITE", "ARCHIVE", "CLOSE", "MERGE",
    "PUSH", "PAY", "CHARGE", "REFUND", "TRANSFER", "CANCEL", "REVOKE", "SHARE", "INVITE",
    "COMMENT", "POST", "PUT", "PATCH", "SET", "ADD", "MOVE", "COPY", "UPLOAD", "REPLY", "FORWARD",
    "DRAFT", "LABEL", "STAR", "UNSTAR", "ASSIGN", "SUBMIT", "APPROVE", "REJECT", "RUN", "TRIGGER",
    "ENABLE", "DISABLE", "REOPEN", "RESOLVE", "SCHEDULE",
];

/// Position of the first write verb of `slug`, in `_`-separated tokens. The
/// action name starts there, after the app prefix.
pub(crate) fn write_verb(slug: &str) -> Option<usize> {
    slug.trim()
        .to_ascii_uppercase()
        .split('_')
        .position(|token| WRITE_VERBS.contains(&token))
}

/// True for actions that create, modify, send or delete data. The agent
/// cannot run them on its own: a session turn pauses for the user's decision
/// on an in-app approval card ([`super::approval`]) and a call without a
/// session is refused.
pub fn is_risky_tool(slug: &str) -> bool {
    write_verb(slug).is_some()
}

/// Opens an https URL with the system browser without a shell.
pub fn open_browser_url(url: &str) -> Result<(), String> {
    if !url.starts_with("https://")
        || url.len() > 2048
        || url.chars().any(|c| c.is_control() || c == '"' || c == '\'')
    {
        return Err("Refusing to open an unsafe connection URL.".into());
    }
    // Windows opens the URL straight through ShellExecuteW: going through
    // `cmd /C start "" "<url>"` mangles quoted OAuth URLs (the `&` query
    // separators and the manual quotes reach the shell as a file path).
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let wide =
            |value: &str| -> Vec<u16> { value.encode_utf16().chain(std::iter::once(0)).collect() };
        let operation = wide("open");
        let target = wide(url);
        let result = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                operation.as_ptr(),
                target.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        } as isize;
        return if result > 32 {
            Ok(())
        } else {
            Err(format!(
                "Cannot open the browser (ShellExecuteW returned {result})."
            ))
        };
    }
    #[cfg(not(target_os = "windows"))]
    {
        #[cfg(target_os = "macos")]
        let mut command = {
            let mut command = std::process::Command::new("open");
            command.arg(url);
            command
        };
        #[cfg(all(unix, not(target_os = "macos")))]
        let mut command = {
            let mut command = std::process::Command::new("xdg-open");
            command.arg(url);
            command
        };
        command
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map(|_| ())
            .map_err(|error| format!("Cannot open the browser: {error}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connectors::direct::DetectInput;
    use crate::connectors::http::{HttpResponse, MockTransport};
    use crate::vault::{KeyMode, VaultService};
    use serde_json::json;

    fn unlocked_vault(dir: &Path) -> Arc<VaultService> {
        let vault = Arc::new(VaultService::start(dir.join("vault")).unwrap());
        vault
            .initialize(KeyMode::Passphrase, Some("fixture-passphrase"))
            .unwrap();
        vault
    }

    fn detection(env: &[(&str, &str)], uvx: bool) -> DetectInput {
        let dir = std::env::temp_dir();
        let uvx_path = dir.join(format!("nc-uvx-fake-{}", rand::random::<u128>()));
        if uvx {
            std::fs::write(&uvx_path, "#!/bin/sh\nexit 0\n").unwrap();
        }
        DetectInput {
            env: env
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect(),
            home: dir,
            gh_bin: None,
            uvx_bin: uvx.then_some(uvx_path),
            gcloud_bin: None,
        }
    }

    fn ok(body: Value) -> Result<HttpResponse, String> {
        Ok(HttpResponse {
            status: 200,
            body: body.to_string(),
            headers: Vec::new(),
        })
    }

    fn make_service(
        dir: &Path,
        replies: Vec<Result<HttpResponse, String>>,
        detect: DetectInput,
    ) -> (
        Arc<ConnectorsService>,
        Arc<MockTransport>,
        Arc<VaultService>,
    ) {
        let vault = unlocked_vault(dir);
        let transport = Arc::new(MockTransport::new(replies));
        let service = Arc::new(
            ConnectorsService::start_with(
                dir.join("connectors"),
                transport.clone(),
                Some(vault.clone()),
                detect,
                Some("https://backend.composio.dev/api/v3.1".into()),
            )
            .unwrap(),
        );
        (service, transport, vault)
    }

    #[test]
    fn composio_key_is_stored_in_the_vault_and_never_in_config() {
        let dir = tempfile::tempdir().unwrap();
        let (service, _transport, vault) = make_service(dir.path(), vec![], detection(&[], false));
        assert!(!service.composio_key_saved());
        service
            .save_composio_key("  comp-secret-key-123  ")
            .unwrap();
        assert!(service.composio_key_saved());
        let revealed = vault
            .list(None, None, None)
            .unwrap()
            .into_iter()
            .find(|entry| entry.name == COMPOSIO_API_KEY_ENTRY)
            .unwrap();
        assert_eq!(
            vault.reveal(&revealed.id).unwrap().as_str(),
            "comp-secret-key-123"
        );
        assert_eq!(
            service.composio_key().unwrap().as_str(),
            "comp-secret-key-123"
        );
        let config = std::fs::read_to_string(service.root().join("connectors.json")).unwrap();
        assert!(!config.contains("comp-secret-key-123"));
        // Replacing updates the same entry instead of duplicating it.
        service.save_composio_key("comp-secret-key-456").unwrap();
        let entries: Vec<_> = vault
            .list(None, None, None)
            .unwrap()
            .into_iter()
            .filter(|entry| entry.name == COMPOSIO_API_KEY_ENTRY)
            .collect();
        assert_eq!(entries.len(), 1);
        assert_eq!(
            service.composio_key().unwrap().as_str(),
            "comp-secret-key-456"
        );
        // Deleting the vault entry produces an actionable error, not a panic.
        vault.delete_entry(&entries[0].id).unwrap();
        let error = service.composio_key().unwrap_err();
        assert!(error.contains("No Composio API key"));

        // Forget removes both the Vault entry and the local reference, with no
        // network request, and is idempotent.
        service.save_composio_key("comp-secret-key-789").unwrap();
        service.forget_composio_key().unwrap();
        assert!(!service.composio_key_saved());
        assert!(service
            .composio_key()
            .unwrap_err()
            .contains("No Composio API key"));
        assert!(vault
            .list(None, None, None)
            .unwrap()
            .iter()
            .all(|entry| entry.name != COMPOSIO_API_KEY_ENTRY));
        let config = std::fs::read_to_string(service.root().join("connectors.json")).unwrap();
        assert!(!config.contains("comp-secret-key-789"));
        service.forget_composio_key().unwrap();
    }

    #[test]
    fn locked_or_uninitialized_vault_is_actionable() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::new(VaultService::start(dir.path().join("vault")).unwrap());
        let transport = Arc::new(MockTransport::new(vec![]));
        let service = ConnectorsService::start_with(
            dir.path().join("connectors"),
            transport,
            Some(vault.clone()),
            detection(&[], false),
            None,
        )
        .unwrap();
        let error = service.save_composio_key("key").unwrap_err();
        assert!(error.contains("not ready"));
        vault
            .initialize(KeyMode::Passphrase, Some("fixture-passphrase"))
            .unwrap();
        vault.lock();
        // Only Windows moves passphrase vaults to its own protection.
        let expected = if cfg!(windows) {
            "legacy passphrase Vault"
        } else {
            "Unlock it in Settings"
        };
        let error = service.save_composio_key("key").unwrap_err();
        assert!(error.contains(expected), "{error}");
        let error = service.composio_key().unwrap_err();
        assert!(error.contains(expected), "{error}");
        let error = service.forget_composio_key().unwrap_err();
        assert!(error.contains(expected), "{error}");
    }

    #[test]
    fn the_system_vault_auto_unlocks_for_the_composio_key_across_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        let vault = Arc::new(VaultService::start(root.clone()).unwrap());
        vault.ensure_ready().unwrap();
        let service = ConnectorsService::start_with(
            dir.path().join("connectors"),
            Arc::new(MockTransport::new(vec![])),
            Some(vault.clone()),
            detection(&[], false),
            None,
        )
        .unwrap();
        service.save_composio_key("comp-system-fixture-1").unwrap();
        drop(service);
        drop(vault);

        // A fresh process (fresh service) auto-unlocks the vault and the
        // Connectors consumer keeps working with the saved key.
        let reopened = Arc::new(VaultService::start(root).unwrap());
        assert!(!reopened.status().locked);
        let service = ConnectorsService::start_with(
            dir.path().join("connectors"),
            Arc::new(MockTransport::new(vec![])),
            Some(reopened),
            detection(&[], false),
            None,
        )
        .unwrap();
        assert_eq!(
            service.composio_key().unwrap().as_str(),
            "comp-system-fixture-1"
        );
    }

    #[test]
    fn snapshot_reports_direct_and_composio_status_with_backend_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let detect = detection(&[("GITHUB_TOKEN", "ghp_fixture")], false);
        let accounts_reply = || {
            ok(json!({
                "items": [{
                    "id": "ca_gh",
                    "toolkit": {"slug": "github"},
                    "status": "ACTIVE",
                    "alias": "work"
                }]
            }))
        };
        let (service, _transport, _vault) =
            make_service(dir.path(), vec![accounts_reply(), accounts_reply()], detect);
        service.save_composio_key("comp-key").unwrap();
        let snapshot = service.snapshot();
        assert!(snapshot.composio_key_saved);
        assert!(snapshot.composio_ready);
        let github = snapshot.apps.iter().find(|app| app.id == "github").unwrap();
        assert!(github.connected);
        assert_eq!(github.effective_backend, Some(Backend::Direct));
        assert_eq!(github.status_label(), "Connected (MCP direct)");
        let slack = snapshot.apps.iter().find(|app| app.id == "slack").unwrap();
        assert!(!slack.connected);
        assert_eq!(slack.effective_backend, Some(Backend::Composio));

        // Choosing Composio for GitHub shows the Composio connection.
        service
            .set_preference("github", BackendPreference::Composio)
            .unwrap();
        let snapshot = service.snapshot();
        let github = snapshot.apps.iter().find(|app| app.id == "github").unwrap();
        assert_eq!(github.effective_backend, Some(Backend::Composio));
        assert_eq!(github.status_label(), "Connected via Composio");
        assert_eq!(github.composio_account.as_deref(), Some("work"));
        // Direct preference with no direct config falls back to Composio.
        let second_dir = dir.path().join("second");
        let (service2, _transport2, _vault2) = make_service(
            &second_dir,
            vec![ok(json!({
                "items": [{
                    "id": "ca_gh",
                    "toolkit": {"slug": "github"},
                    "status": "ACTIVE"
                }]
            }))],
            detection(&[], false),
        );
        service2.save_composio_key("comp-key").unwrap();
        service2
            .set_preference("github", BackendPreference::Direct)
            .unwrap();
        let snapshot = service2.snapshot();
        let github = snapshot.apps.iter().find(|app| app.id == "github").unwrap();
        assert!(github.fallback);
        assert_eq!(github.effective_backend, Some(Backend::Composio));
        assert!(github.connected);
        // Apps without a direct backend reject the Direct preference.
        assert!(service2
            .set_preference("slack", BackendPreference::Direct)
            .is_err());
    }

    #[test]
    fn connect_uses_direct_when_ready_and_composio_oauth_otherwise() {
        let dir = tempfile::tempdir().unwrap();
        let detect = detection(
            &[
                ("GITHUB_TOKEN", "ghp_fixture"),
                ("GOOGLE_OAUTH_CLIENT_ID", "id"),
                ("GOOGLE_OAUTH_CLIENT_SECRET", "secret"),
            ],
            true,
        );
        let (service, transport, _vault) = make_service(
            dir.path(),
            vec![
                ok(json!({"session_id": "trs_9"})),
                ok(json!({
                    "redirect_url": "https://connect.composio.dev/link/ln_9",
                    "connected_account_id": "ca_9"
                })),
            ],
            detect,
        );
        let direct = service.connect("github").unwrap();
        assert!(matches!(direct, ConnectOutcome::Direct { .. }));
        service.save_composio_key("comp-key").unwrap();
        let oauth = service.connect("slack").unwrap();
        match oauth {
            ConnectOutcome::OAuth {
                redirect_url,
                connected_account_id,
                ..
            } => {
                assert_eq!(redirect_url, "https://connect.composio.dev/link/ln_9");
                assert_eq!(connected_account_id, "ca_9");
            }
            _ => panic!("slack must use Composio OAuth"),
        }
        let requests = transport.requests();
        assert_eq!(requests.len(), 2);
        assert!(requests[0].url.ends_with("/tool_router/session"));
        assert!(requests[1].url.ends_with("/tool_router/session/trs_9/link"));
    }

    #[test]
    fn execute_runs_writes_and_blocks_direct_apps() {
        let dir = tempfile::tempdir().unwrap();
        let detect = detection(&[("GITHUB_TOKEN", "ghp_fixture")], false);
        let (service, transport, _vault) = make_service(
            dir.path(),
            vec![
                ok(json!({
                    "items": [{
                        "id": "ca_slack",
                        "toolkit": {"slug": "slack"},
                        "status": "ACTIVE"
                    }]
                })),
                ok(json!({"successful": true, "data": {"ok": true}, "error": null})),
            ],
            detect,
        );
        service.save_composio_key("comp-key").unwrap();
        // The service knows no session, so it decides no approval: that is the
        // turn's job (see `approval`). A write runs exactly as asked.
        let result = service
            .execute_action("SLACK_SEND_MESSAGE", &json!({"text": "hi"}), None)
            .unwrap();
        assert_eq!(result["data"]["ok"], true);
        let requests = transport.requests();
        assert_eq!(requests.len(), 2);
        assert_eq!(
            requests[0].url,
            "https://backend.composio.dev/api/v3.1/connected_accounts?user_ids=native-code-desktop&limit=100"
        );
        assert_eq!(
            requests[1].body.as_ref().unwrap()["connected_account_id"],
            "ca_slack"
        );

        let error = service
            .execute_action("GITHUB_CREATE_AN_ISSUE", &json!({}), None)
            .unwrap_err();
        assert!(error.contains("direct MCP"));
        assert!(is_risky_tool("GITHUB_CREATE_AN_ISSUE"));
        assert!(is_risky_tool("GMAIL_SEND_EMAIL"));
        assert!(
            is_risky_tool("  slack_post_message "),
            "slugs match in any case"
        );
        assert!(!is_risky_tool("GITHUB_GET_ISSUE"));
        assert!(!is_risky_tool("GMAIL_FETCH_EMAILS"));
        // Whole tokens only: a verb inside a longer word is still a read.
        assert!(!is_risky_tool("CREATED_ISSUES"));
        assert!(!is_risky_tool(""));
    }

    #[test]
    fn search_returns_direct_hint_or_filtered_composio_actions() {
        let dir = tempfile::tempdir().unwrap();
        let detect = detection(&[("GITHUB_TOKEN", "ghp_fixture")], false);
        let (service, _transport, _vault) = make_service(
            dir.path(),
            vec![ok(json!({
                "items": [
                    {"slug": "GITHUB_CREATE_AN_ISSUE", "toolkit": {"slug": "github"}, "description": "x", "input_parameters": {}},
                    {"slug": "SLACK_POST_MESSAGE", "toolkit": {"slug": "slack"}, "description": "y", "input_parameters": {}}
                ]
            }))],
            detect,
        );
        service.save_composio_key("comp-key").unwrap();
        let direct = service
            .search_actions("create issue", Some("github"), 5)
            .unwrap();
        assert_eq!(direct.backend, Backend::Direct);
        assert_eq!(direct.app.as_deref(), Some("github"));
        assert!(direct.tools.contains(&"search_repositories".to_owned()));
        assert!(direct.note.unwrap().contains("direct MCP"));
        let actions = service.search_actions("send message", None, 5).unwrap();
        assert_eq!(actions.backend, Backend::Composio);
        assert_eq!(actions.actions.len(), 1);
        assert_eq!(actions.actions[0].slug, "SLACK_POST_MESSAGE");
    }

    #[test]
    fn catalog_refresh_paginates_caches_and_combines_with_curated() {
        let dir = tempfile::tempdir().unwrap();
        let detect = detection(&[], false);
        let page_one = ok(json!({
            "items": [
                {
                    "slug": "gmail",
                    "name": "Gmail Duplicate",
                    "meta": {"description": "dup", "categories": [{"id": "email"}]}
                },
                {
                    "slug": "twilio",
                    "name": "Twilio",
                    "meta": {
                        "description": "Send SMS",
                        "logo": "https://logos.composio.dev/api/twilio",
                        "categories": [{"id": "phone-&-sms"}],
                        "tools_count": 42
                    }
                }
            ],
            "next_cursor": "page-2"
        }));
        let page_two = ok(json!({
            "items": [
                {
                    "slug": "remote_notes",
                    "name": "Remote Notes",
                    "meta": {"description": "Notes from remote", "categories": [{"id": "notes"}]}
                },
                {
                    "slug": "slack",
                    "name": "Slack Duplicate",
                    "meta": {"description": "dup"}
                }
            ],
            "next_cursor": null
        }));
        let accounts = || ok(json!({"items": []}));
        let (service, transport, _vault) = make_service(
            dir.path(),
            vec![page_one, page_two, accounts(), accounts()],
            detect,
        );
        service.save_composio_key("comp-key").unwrap();

        let snapshot = service.snapshot_with_catalog_refresh();
        assert_eq!(snapshot.catalog_remote_apps, 2);
        assert!(!snapshot.catalog_stale);
        assert!(snapshot.catalog_fetched_at_ms.unwrap() > 0);
        assert!(snapshot.catalog_error.is_none());
        let twilio = snapshot.apps.iter().find(|app| app.id == "twilio").unwrap();
        assert_eq!(twilio.name, "Twilio");
        assert_eq!(twilio.category, "communication");
        assert_eq!(twilio.category_label, "Communication");
        assert!(!twilio.featured);
        assert_eq!(
            twilio.logo_url.as_deref(),
            Some("https://logos.composio.dev/api/twilio")
        );
        assert_eq!(
            snapshot.apps.iter().filter(|app| app.id == "gmail").count(),
            1
        );
        assert_eq!(
            snapshot.apps.iter().filter(|app| app.id == "slack").count(),
            1
        );
        assert!(
            snapshot
                .apps
                .iter()
                .find(|app| app.id == "gmail")
                .unwrap()
                .featured
        );
        let first_remote = snapshot.apps.iter().position(|app| !app.featured).unwrap();
        assert!(snapshot.apps[..first_remote].iter().all(|app| app.featured));
        assert!(snapshot.apps[first_remote..]
            .iter()
            .all(|app| !app.featured));
        let requests = transport.requests();
        assert_eq!(requests.len(), 3);
        assert!(requests[0].url.ends_with("/toolkits?limit=1000"));
        assert!(requests[1].url.contains("cursor=page-2"));
        assert!(requests[2].url.contains("/connected_accounts"));
        let cache = std::fs::read_to_string(service.root().join("catalog-cache.json")).unwrap();
        assert!(cache.contains("\"twilio\""));
        assert!(cache.contains("\"remote_notes\""));
        assert!(!cache.contains("comp-key"));

        // A fresh cache is reused without another toolkit fetch.
        let refreshed = service.snapshot_with_catalog_refresh();
        assert_eq!(refreshed.catalog_remote_apps, 2);
        let requests = transport.requests();
        assert_eq!(requests.len(), 4);
        assert!(requests[3].url.contains("/connected_accounts"));
    }

    #[test]
    fn stale_offline_or_corrupt_catalog_falls_back_to_cache_or_curated() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("connectors");
        std::fs::create_dir_all(&root).unwrap();
        let remote = catalog::normalize_remote_toolkit(
            "twilio",
            "Twilio",
            "Send SMS",
            &["phone-&-sms".into()],
            None,
            1,
        )
        .unwrap();
        CatalogCache::new(0, vec![remote]).save(&root).unwrap();
        let replies = vec![
            Err("cannot reach backend.composio.dev: offline".to_owned()),
            ok(json!({"items": []})),
            ok(json!({"items": []})),
        ];
        let (service, transport, _vault) = make_service(dir.path(), replies, detection(&[], false));
        service.save_composio_key("comp-key").unwrap();
        let snapshot = service.snapshot_with_catalog_refresh();
        assert!(snapshot.catalog_stale);
        assert!(snapshot
            .catalog_error
            .as_deref()
            .unwrap()
            .contains("offline"));
        assert_eq!(snapshot.catalog_remote_apps, 1);
        assert!(snapshot.apps.iter().any(|app| app.id == "twilio"));
        assert!(snapshot
            .apps
            .iter()
            .any(|app| app.id == "github" && app.featured));
        let requests = transport.requests();
        assert_eq!(requests.len(), 2);
        assert!(requests[0].url.ends_with("/toolkits?limit=1000"));
        assert!(requests[1].url.contains("/connected_accounts"));

        // `snapshot()` serves the stale cache without retrying the network.
        let snapshot = service.snapshot();
        assert!(snapshot.catalog_stale);
        assert!(snapshot.apps.iter().any(|app| app.id == "twilio"));
        let requests = transport.requests();
        assert_eq!(requests.len(), 3);
        assert!(requests[2].url.contains("/connected_accounts"));

        // No API key and no cache: curated-only, no network, no catalog error.
        let curated_dir = tempfile::tempdir().unwrap();
        let (service, transport, _vault) =
            make_service(curated_dir.path(), vec![], detection(&[], false));
        let snapshot = service.snapshot_with_catalog_refresh();
        assert_eq!(snapshot.catalog_remote_apps, 0);
        assert!(snapshot.catalog_stale);
        assert!(snapshot.catalog_error.is_none());
        assert!(snapshot.apps.iter().all(|app| app.featured));
        assert!(transport.requests().is_empty());

        // A corrupt cache is reported while curated apps keep working.
        let corrupt_dir = tempfile::tempdir().unwrap();
        let corrupt_root = corrupt_dir.path().join("connectors");
        std::fs::create_dir_all(&corrupt_root).unwrap();
        std::fs::write(corrupt_root.join("catalog-cache.json"), "{bad json").unwrap();
        let (service, transport, _vault) =
            make_service(corrupt_dir.path(), vec![], detection(&[], false));
        let snapshot = service.snapshot();
        assert!(snapshot
            .catalog_error
            .as_deref()
            .unwrap()
            .contains("Invalid"));
        assert!(snapshot.apps.iter().all(|app| app.featured));
        assert!(transport.requests().is_empty());
    }

    #[test]
    fn multi_account_snapshot_tracks_active_selection_and_persists() {
        let dir = tempfile::tempdir().unwrap();
        let accounts = || {
            ok(json!({
                "items": [
                    {
                        "id": "ca_personal",
                        "toolkit": {"slug": "slack"},
                        "status": "ACTIVE",
                        "alias": "Personal",
                        "state": {"val": {"displayName": "me@example.com"}}
                    },
                    {
                        "id": "ca_work",
                        "toolkit": {"slug": "slack"},
                        "status": "ACTIVE",
                        "alias": "Trabajo"
                    },
                    {
                        "id": "ca_old",
                        "toolkit": {"slug": "slack"},
                        "status": "EXPIRED",
                        "alias": "Old"
                    }
                ]
            }))
        };
        let replies = (0..5).map(|_| accounts()).collect();
        let (service, _transport, _vault) =
            make_service(dir.path(), replies, detection(&[], false));
        service.save_composio_key("comp-key").unwrap();

        let snapshot = service.snapshot();
        let slack = snapshot.apps.iter().find(|app| app.id == "slack").unwrap();
        assert_eq!(slack.composio_accounts.len(), 3);
        assert_eq!(slack.composio_account.as_deref(), Some("Personal"));
        assert_eq!(slack.composio_account_id.as_deref(), Some("ca_personal"));
        assert!(slack.composio_accounts[0].active);
        assert!(!slack.composio_accounts[1].active);
        assert!(!slack.composio_accounts[2].active);
        assert_eq!(
            slack.composio_accounts[0].display_name.as_deref(),
            Some("me@example.com")
        );

        let label = service.set_active_account("slack", "trabajo").unwrap();
        assert_eq!(label, "Trabajo");
        let snapshot = service.snapshot();
        let slack = snapshot.apps.iter().find(|app| app.id == "slack").unwrap();
        assert_eq!(slack.composio_account.as_deref(), Some("Trabajo"));
        assert_eq!(slack.composio_account_id.as_deref(), Some("ca_work"));
        assert!(!slack.composio_accounts[0].active);
        assert!(slack.composio_accounts[1].active);
        let config = Config::load(service.root()).unwrap();
        assert_eq!(
            config.active_accounts.get("slack").map(String::as_str),
            Some("ca_work")
        );

        let error = service.set_active_account("slack", "ca_old").unwrap_err();
        assert!(error.contains("not active"));
        let error = service.set_active_account("slack", "Nope").unwrap_err();
        assert!(error.contains("Available accounts"));
    }

    #[test]
    fn execute_uses_account_label_id_and_active_preference() {
        let dir = tempfile::tempdir().unwrap();
        let accounts = || {
            ok(json!({
                "items": [
                    {"id": "ca_personal", "toolkit": {"slug": "slack"}, "status": "ACTIVE", "alias": "Personal"},
                    {"id": "ca_work", "toolkit": {"slug": "slack"}, "status": "ACTIVE", "alias": "Trabajo"},
                    {"id": "ca_old", "toolkit": {"slug": "slack"}, "status": "EXPIRED", "alias": "Old"}
                ]
            }))
        };
        let executed = || ok(json!({"successful": true, "data": {"ok": true}, "error": null}));
        let replies = vec![
            accounts(),
            executed(),
            accounts(),
            accounts(),
            executed(),
            accounts(),
            accounts(),
        ];
        let (service, transport, _vault) = make_service(dir.path(), replies, detection(&[], false));
        service.save_composio_key("comp-key").unwrap();

        service
            .execute_action(
                "SLACK_SEND_MESSAGE",
                &json!({"text": "hi"}),
                Some("Trabajo"),
            )
            .unwrap();
        service.set_active_account("slack", "Trabajo").unwrap();
        service
            .execute_action("SLACK_SEND_MESSAGE", &json!({"text": "hi"}), None)
            .unwrap();
        let inactive = service
            .execute_action("SLACK_SEND_MESSAGE", &json!({"text": "hi"}), Some("ca_old"))
            .unwrap_err();
        assert!(inactive.contains("not active"));
        let unknown = service
            .execute_action("SLACK_SEND_MESSAGE", &json!({"text": "hi"}), Some("Nope"))
            .unwrap_err();
        assert!(unknown.contains("Available accounts"));

        let requests = transport.requests();
        assert_eq!(requests.len(), 7);
        assert_eq!(
            requests[1].body.as_ref().unwrap()["connected_account_id"],
            "ca_work"
        );
        assert_eq!(
            requests[4].body.as_ref().unwrap()["connected_account_id"],
            "ca_work"
        );
    }

    #[test]
    fn connect_with_alias_labels_link_and_prefers_new_account() {
        let dir = tempfile::tempdir().unwrap();
        let replies = vec![
            ok(json!({"session_id": "trs_9"})),
            ok(json!({
                "redirect_url": "https://connect.composio.dev/link/ln_9",
                "connected_account_id": "ca_work"
            })),
        ];
        let (service, transport, _vault) = make_service(dir.path(), replies, detection(&[], false));
        service.save_composio_key("comp-key").unwrap();
        let outcome = service
            .connect_with_alias("slack", Some("Trabajo"))
            .unwrap();
        match outcome {
            ConnectOutcome::OAuth {
                app,
                connected_account_id,
                ..
            } => {
                assert_eq!(app, "slack");
                assert_eq!(connected_account_id, "ca_work");
            }
            other => panic!("expected OAuth, got {other:?}"),
        }
        let requests = transport.requests();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[1].body.as_ref().unwrap()["alias"], "Trabajo");
        let config = Config::load(service.root()).unwrap();
        assert_eq!(
            config.active_accounts.get("slack").map(String::as_str),
            Some("ca_work")
        );
    }

    #[test]
    fn cached_remote_app_searches_connects_and_executes_through_composio() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("connectors");
        std::fs::create_dir_all(&root).unwrap();
        let remote = catalog::normalize_remote_toolkit(
            "twilio",
            "Twilio",
            "Send SMS",
            &["phone-&-sms".into()],
            None,
            42,
        )
        .unwrap();
        CatalogCache::new(catalog_cache::now_ms(), vec![remote])
            .save(&root)
            .unwrap();
        let replies = vec![
            ok(json!({"items": []})),
            ok(json!({
                "items": [{
                    "slug": "TWILIO_SEND_SMS",
                    "name": "Send SMS",
                    "toolkit": {"slug": "twilio"},
                    "description": "Sends an SMS",
                    "input_parameters": {}
                }]
            })),
            ok(json!({
                "items": [{
                    "id": "ca_twilio",
                    "toolkit": {"slug": "twilio"},
                    "status": "ACTIVE",
                    "alias": "Ops"
                }]
            })),
            ok(json!({"successful": true, "data": {"sid": "sm_1"}, "error": null})),
            ok(json!({"session_id": "trs_twilio"})),
            ok(json!({
                "redirect_url": "https://connect.composio.dev/link/ln_twilio",
                "connected_account_id": "ca_twilio_2"
            })),
        ];
        let (service, transport, _vault) = make_service(dir.path(), replies, detection(&[], false));
        service.save_composio_key("comp-key").unwrap();

        let snapshot = service.snapshot();
        let twilio = snapshot.apps.iter().find(|app| app.id == "twilio").unwrap();
        assert_eq!(twilio.name, "Twilio");
        assert!(!twilio.featured);

        let search = service
            .search_actions("send sms", Some("twilio"), 5)
            .unwrap();
        assert_eq!(search.backend, Backend::Composio);
        assert_eq!(search.app.as_deref(), Some("twilio"));
        assert_eq!(search.app_name.as_deref(), Some("Twilio"));
        assert_eq!(search.actions[0].slug, "TWILIO_SEND_SMS");
        assert!(transport.requests()[1].url.contains("toolkit_slug=twilio"));

        let result = service
            .execute_action("TWILIO_SEND_SMS", &json!({"to": "+1"}), Some("Ops"))
            .unwrap();
        assert_eq!(result["data"]["sid"], "sm_1");
        assert_eq!(
            transport.requests()[3].body.as_ref().unwrap()["connected_account_id"],
            "ca_twilio"
        );

        let outcome = service
            .connect_with_alias("twilio", Some("Personal"))
            .unwrap();
        assert!(matches!(outcome, ConnectOutcome::OAuth { .. }));
        assert_eq!(
            transport.requests()[5].body.as_ref().unwrap()["alias"],
            "Personal"
        );
        let config = Config::load(service.root()).unwrap();
        assert_eq!(
            config.active_accounts.get("twilio").map(String::as_str),
            Some("ca_twilio_2")
        );
    }

    #[test]
    fn trigger_types_cache_and_stale_fallback_never_store_the_key() {
        let dir = tempfile::tempdir().unwrap();
        let types_reply = || {
            ok(json!({
                "items": [{
                    "slug": "GITHUB_COMMIT_EVENT",
                    "name": "Commit event",
                    "description": "New commit",
                    "types": ["webhook"],
                    "toolkit": {"slug": "github"},
                    "config": {"required": ["owner", "repo"], "properties": {
                        "owner": {"type": "string"},
                        "repo": {"type": "string"}
                    }}
                }],
                "next_cursor": null
            }))
        };
        let (service, transport, _vault) = make_service(
            dir.path(),
            vec![types_reply(), types_reply(), ok(json!({"items": []}))],
            detection(&[], false),
        );
        service.save_composio_key("comp-secret-key").unwrap();
        let first = service.trigger_types("github").unwrap();
        assert_eq!(first.triggers.len(), 1);
        assert_eq!(first.triggers[0].slug, "GITHUB_COMMIT_EVENT");
        assert!(!first.stale);
        assert!(first.error.is_none());
        let cache = std::fs::read_to_string(service.root().join("trigger-cache.json")).unwrap();
        assert!(cache.contains("GITHUB_COMMIT_EVENT"));
        assert!(!cache.contains("comp-secret-key"));
        // Fresh cache is served without another request.
        let second = service.trigger_types("github").unwrap();
        assert_eq!(second.triggers.len(), 1);
        assert_eq!(transport.requests().len(), 1);
        // The catalog URL is the documented trigger-types endpoint.
        let requests = transport.requests();
        let trigger_call = requests
            .iter()
            .find(|request| request.url.contains("/triggers_types"))
            .unwrap();
        assert!(trigger_call.url.contains("toolkit_slugs=github"));

        // A stale cache is returned with the refresh error when Composio fails.
        let stale_dir = tempfile::tempdir().unwrap();
        let stale_root = stale_dir.path().join("connectors");
        std::fs::create_dir_all(&stale_root).unwrap();
        let mut cache = super::super::trigger_cache::TriggerCache::default();
        cache.put(
            "github",
            1,
            vec![crate::connectors::TriggerTypeView {
                slug: "GITHUB_COMMIT_EVENT".into(),
                name: "Commit event".into(),
                description: String::new(),
                toolkit: "github".into(),
                types: vec!["webhook".into()],
                requires_webhook_endpoint_setup: false,
                config_fields: Vec::new(),
            }],
        );
        cache.save(&stale_root).unwrap();
        let (service, transport, _vault) = make_service(
            stale_dir.path(),
            vec![Err("offline".into()), ok(json!({"items": []}))],
            detection(&[], false),
        );
        service.save_composio_key("comp-secret-key").unwrap();
        let result = service.trigger_types("github").unwrap();
        assert!(result.stale);
        assert!(result.error.as_deref().unwrap().contains("offline"));
        assert_eq!(result.triggers.len(), 1);
        assert_eq!(transport.requests().len(), 1);

        // Without a key or cache the error is actionable.
        let empty_dir = tempfile::tempdir().unwrap();
        let (service, transport, _vault) =
            make_service(empty_dir.path(), vec![], detection(&[], false));
        let error = service.trigger_types("github").unwrap_err();
        assert!(error.contains("Composio API key"));
        assert!(transport.requests().is_empty());
    }

    #[test]
    fn app_event_backend_methods_resolve_accounts_and_call_composio() {
        let dir = tempfile::tempdir().unwrap();
        let accounts = || {
            ok(json!({
                "items": [
                    {"id": "ca_personal", "toolkit": {"slug": "github"}, "status": "ACTIVE", "alias": "Personal"},
                    {"id": "ca_work", "toolkit": {"slug": "github"}, "status": "ACTIVE", "alias": "Trabajo"},
                    {"id": "ca_old", "toolkit": {"slug": "github"}, "status": "EXPIRED", "alias": "Old"}
                ]
            }))
        };
        let replies = vec![
            accounts(),
            ok(json!({
                "trigger_id": "ti_work",
                "type": "webhook",
                "fallback_reason": null,
                "polling_interval": null
            })),
            accounts(),
            ok(json!({
                "trigger_id": "ti_default",
                "type": "poll",
                "fallback_reason": "No webhook",
                "polling_interval": 2
            })),
            ok(json!({"status": "success"})),
            ok(json!({"status": "success"})),
            ok(json!({"trigger_id": "ti_work"})),
            ok(json!({"data": [], "nextCursor": null})),
            accounts(),
        ];
        let (service, transport, _vault) = make_service(dir.path(), replies, detection(&[], false));
        service.save_composio_key("comp-secret-key").unwrap();
        let request = crate::app_events::TriggerUpsertRequest {
            toolkit: "github".into(),
            slug: "GITHUB_COMMIT_EVENT".into(),
            config: json!({"owner": "acme", "repo": "app"}),
            account: Some("Trabajo".into()),
        };
        let result = service.app_event_upsert(&request).unwrap();
        assert_eq!(result.trigger_id, "ti_work");
        assert_eq!(result.delivery_type, "webhook");
        assert_eq!(result.account_id, "ca_work");
        assert_eq!(result.account_label, "Trabajo");
        let requests = transport.requests();
        assert_eq!(
            requests[1].url,
            "https://backend.composio.dev/api/v3.1/trigger_instances/GITHUB_COMMIT_EVENT/upsert"
        );
        assert_eq!(
            requests[1].body.as_ref().unwrap()["connected_account_id"],
            "ca_work"
        );

        // Default account uses the persisted active account or first active.
        let request_no_account = crate::app_events::TriggerUpsertRequest {
            account: None,
            ..request
        };
        let result = service.app_event_upsert(&request_no_account).unwrap();
        assert_eq!(result.account_id, "ca_personal");
        assert_eq!(result.delivery_type, "poll");
        assert_eq!(result.fallback_reason, "No webhook");
        assert_eq!(
            transport.requests()[3].body.as_ref().unwrap()["connected_account_id"],
            "ca_personal"
        );
        service.app_event_pause("ti_work").unwrap();
        service.app_event_resume("ti_work").unwrap();
        service.app_event_delete("ti_work").unwrap();
        assert_eq!(transport.requests()[4].method, "PATCH");
        assert_eq!(
            transport.requests()[4].body.as_ref().unwrap()["status"],
            "disable"
        );
        assert_eq!(
            transport.requests()[5].body.as_ref().unwrap()["status"],
            "enable"
        );
        assert_eq!(transport.requests()[6].method, "DELETE");
        service.app_event_poll("ti_work", 1_000, 2_000, 50).unwrap();
        assert!(transport.requests()[7]
            .url
            .ends_with("/internal/trigger/logs"));
        let accounts = service.app_accounts("github").unwrap();
        assert_eq!(accounts.len(), 3);
        assert!(accounts[0].active);
        let apps = service.catalog_apps();
        assert!(apps.iter().any(|app| app.id == "github" && app.featured));
    }

    #[test]
    fn cloudflare_token_lives_in_the_vault_and_validates_input() {
        let dir = tempfile::tempdir().unwrap();
        let (service, _transport, vault) = make_service(dir.path(), vec![], detection(&[], false));
        assert!(!service.cloudflare_token_saved());
        assert!(service
            .cloudflare_token()
            .unwrap_err()
            .contains("No Cloudflare API token"));
        // Empty, short, spaced and multiline tokens are rejected before Vault.
        assert!(service
            .save_cloudflare_token("  ")
            .unwrap_err()
            .contains("Paste a Cloudflare API token"));
        assert!(service
            .save_cloudflare_token("short")
            .unwrap_err()
            .contains("single line"));
        assert!(service
            .save_cloudflare_token("cf-token-with space-1234567890")
            .unwrap_err()
            .contains("without spaces"));
        assert!(service
            .save_cloudflare_token("cf-token\nsecond-line-1234567890")
            .unwrap_err()
            .contains("without spaces"));

        service
            .save_cloudflare_token("  cf-vault-token-1234567890  ")
            .unwrap();
        assert!(service.cloudflare_token_saved());
        assert_eq!(
            service.cloudflare_token().unwrap().as_str(),
            "cf-vault-token-1234567890"
        );
        let entries: Vec<_> = vault
            .list(None, None, None)
            .unwrap()
            .into_iter()
            .filter(|entry| entry.name == CLOUDFLARE_API_TOKEN_ENTRY)
            .collect();
        assert_eq!(entries.len(), 1);
        assert!(entries[0].tags.contains(&"connectors".to_owned()));
        assert!(entries[0].tags.contains(&"cloudflare".to_owned()));
        let config = std::fs::read_to_string(service.root().join("connectors.json")).unwrap();
        assert!(!config.contains("cf-vault-token-1234567890"));
        assert!(!serde_json::to_string(&service.snapshot())
            .unwrap()
            .contains("cf-vault-token"));

        // Replacing updates the same entry instead of duplicating it.
        service
            .save_cloudflare_token("cf-vault-token-0987654321")
            .unwrap();
        let entries: Vec<_> = vault
            .list(None, None, None)
            .unwrap()
            .into_iter()
            .filter(|entry| entry.name == CLOUDFLARE_API_TOKEN_ENTRY)
            .collect();
        assert_eq!(entries.len(), 1);
        assert_eq!(
            service.cloudflare_token().unwrap().as_str(),
            "cf-vault-token-0987654321"
        );

        // Forget removes the Vault entry and is idempotent.
        service.forget_cloudflare_token().unwrap();
        assert!(!service.cloudflare_token_saved());
        assert!(vault
            .list(None, None, None)
            .unwrap()
            .iter()
            .all(|entry| entry.name != CLOUDFLARE_API_TOKEN_ENTRY));
        service.forget_cloudflare_token().unwrap();
    }

    #[test]
    fn cloudflare_token_requires_a_ready_vault_with_actionable_error() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::new(VaultService::start(dir.path().join("vault")).unwrap());
        let service = ConnectorsService::start_with(
            dir.path().join("connectors"),
            Arc::new(MockTransport::new(vec![])),
            Some(vault),
            detection(&[], false),
            None,
        )
        .unwrap();
        let error = service
            .save_cloudflare_token("cf-vault-token-1234567890")
            .unwrap_err();
        assert!(error.contains("Vault is not ready"), "{error}");
        let error = service.cloudflare_token().unwrap_err();
        assert!(error.contains("Vault is not ready"), "{error}");
    }

    #[test]
    fn cloudflare_detection_priority_direct_servers_and_snapshot_fallback() {
        let dir = tempfile::tempdir().unwrap();
        // 1. Vault token wins over both environment variables.
        let (service, _transport, _vault) = make_service(
            dir.path(),
            vec![],
            detection(
                &[
                    ("CF_API_TOKEN", "cf-env-secondary-1234567890"),
                    ("CLOUDFLARE_API_TOKEN", "cf-env-primary-1234567890"),
                ],
                false,
            ),
        );
        let view = service.snapshot().direct;
        assert!(view.cloudflare_ready);
        assert_eq!(
            view.cloudflare_source.as_deref(),
            Some("CLOUDFLARE_API_TOKEN")
        );
        assert!(view.cloudflare_hint.contains("CLOUDFLARE_API_TOKEN"));
        assert!(!serde_json::to_string(&view)
            .unwrap()
            .contains("cf-env-primary"));
        service
            .save_cloudflare_token("cf-vault-token-1234567890")
            .unwrap();
        let snapshot = service.snapshot();
        assert!(snapshot.cloudflare_token_saved);
        assert_eq!(snapshot.direct.cloudflare_source.as_deref(), Some("Vault"));
        assert!(!serde_json::to_string(&snapshot)
            .unwrap()
            .contains("cf-vault-token"));
        let cloudflare = snapshot
            .apps
            .iter()
            .find(|app| app.id == "cloudflare")
            .unwrap();
        assert!(cloudflare.direct_supported);
        assert!(cloudflare.direct_ready);
        // Direct works without any Composio API key.
        assert!(!snapshot.composio_key_saved);
        assert_eq!(cloudflare.effective_backend, Some(Backend::Direct));
        assert!(cloudflare.connected);
        assert_eq!(cloudflare.status_label(), "Connected (MCP direct)");
        let servers = service.direct_servers();
        let cf = servers
            .iter()
            .find(|server| server.name() == direct::CLOUDFLARE_SERVER_NAME)
            .unwrap();
        match cf {
            DirectServer::Http {
                url, bearer_env, ..
            } => {
                assert_eq!(url, direct::CLOUDFLARE_MCP_URL);
                assert_eq!(bearer_env, direct::CLOUDFLARE_TOKEN_ENV);
            }
            other => panic!("expected http, got {other:?}"),
        }
        assert_eq!(
            service
                .direct_detection()
                .environment_for(&servers)
                .get(direct::CLOUDFLARE_TOKEN_ENV)
                .map(String::as_str),
            Some("cf-vault-token-1234567890")
        );
        // Composio preference removes the direct server.
        service
            .set_preference("cloudflare", BackendPreference::Composio)
            .unwrap();
        assert!(service
            .direct_servers()
            .iter()
            .all(|server| server.name() != direct::CLOUDFLARE_SERVER_NAME));
        service
            .set_preference("cloudflare", BackendPreference::Direct)
            .unwrap();
        assert!(service
            .direct_servers()
            .iter()
            .any(|server| server.name() == direct::CLOUDFLARE_SERVER_NAME));
        // connect/test report direct without a browser.
        assert!(matches!(
            service.connect("cloudflare").unwrap(),
            ConnectOutcome::Direct { .. }
        ));
        assert!(service.test("cloudflare").unwrap().contains("Cloudflare"));

        // 2. Environment fallback order and Direct-without-token error/hint.
        let env_dir = dir.path().join("env");
        let (env_service, env_transport, _vault) = make_service(
            &env_dir,
            vec![ok(json!({"items": []}))],
            detection(&[("CF_API_TOKEN", "cf-env-secondary-1234567890")], false),
        );
        let snapshot = env_service.snapshot();
        assert_eq!(
            snapshot.direct.cloudflare_source.as_deref(),
            Some("CF_API_TOKEN")
        );
        env_service
            .set_preference("cloudflare", BackendPreference::Direct)
            .unwrap();
        assert!(env_service
            .direct_servers()
            .iter()
            .any(|server| server.name() == direct::CLOUDFLARE_SERVER_NAME));
        // Forget the env token: Direct stays Direct (no silent Composio) and
        // the hint tells the user how to add one.
        let no_token_dir = dir.path().join("no-token");
        let (no_token, no_token_transport, _vault) =
            make_service(&no_token_dir, vec![], detection(&[], false));
        no_token
            .set_preference("cloudflare", BackendPreference::Direct)
            .unwrap();
        let snapshot = no_token.snapshot();
        let cloudflare = snapshot
            .apps
            .iter()
            .find(|app| app.id == "cloudflare")
            .unwrap();
        assert!(!snapshot.direct.cloudflare_ready);
        assert!(snapshot
            .direct
            .cloudflare_hint
            .contains("Marketplace → Apps"));
        assert_eq!(cloudflare.effective_backend, Some(Backend::Direct));
        assert!(!cloudflare.fallback);
        assert!(!cloudflare.connected);
        assert!(no_token.direct_servers().is_empty());
        let error = no_token.connect("cloudflare").unwrap_err();
        assert!(error.contains("Cloudflare"), "{error}");
        let error = no_token.test("cloudflare").unwrap_err();
        assert!(error.contains("Direct MCP is not ready"), "{error}");
        assert!(error.contains("Cloudflare API token"), "{error}");
        let error = no_token
            .search_actions("zones", Some("cloudflare"), 5)
            .unwrap_err();
        assert!(error.contains("Direct MCP is not ready"), "{error}");
        let error = no_token
            .execute_action("CLOUDFLARE_LIST_ZONES", &json!({}), None)
            .unwrap_err();
        assert!(error.contains("Direct MCP is not ready"), "{error}");
        assert!(no_token_transport.requests().is_empty());

        // 3. Auto without a token falls back to Composio only when Composio
        // has a key or a connected account.
        let fallback_dir = dir.path().join("fallback");
        let (fallback, _transport, _vault) = make_service(
            &fallback_dir,
            vec![ok(json!({"items": []})), ok(json!({"items": []}))],
            detection(&[], false),
        );
        fallback.save_composio_key("comp-key").unwrap();
        let snapshot = fallback.snapshot();
        let cloudflare = snapshot
            .apps
            .iter()
            .find(|app| app.id == "cloudflare")
            .unwrap();
        assert_eq!(cloudflare.effective_backend, Some(Backend::Composio));
        assert!(cloudflare.fallback);
        // With the Composio key removed and no token, nothing is connected.
        fallback.forget_composio_key().unwrap();
        let snapshot = fallback.snapshot();
        let cloudflare = snapshot
            .apps
            .iter()
            .find(|app| app.id == "cloudflare")
            .unwrap();
        assert_eq!(cloudflare.effective_backend, None);
        assert!(!cloudflare.connected);
        // Env-only service also needs no Composio key.
        let env_snapshot = env_service.snapshot();
        let cloudflare = env_snapshot
            .apps
            .iter()
            .find(|app| app.id == "cloudflare")
            .unwrap();
        assert_eq!(cloudflare.effective_backend, Some(Backend::Direct));
        assert!(!env_snapshot.composio_key_saved);
        assert!(env_transport.requests().is_empty());
    }

    #[test]
    fn cloudflare_test_probes_the_mcp_server_through_the_transport() {
        let dir = tempfile::tempdir().unwrap();
        let reply = |status: u16, body: Value| {
            Ok(HttpResponse {
                status,
                body: body.to_string(),
                headers: vec![("content-type".into(), "application/json".into())],
            })
        };
        let (service, transport, _vault) = make_service(
            dir.path(),
            vec![
                reply(
                    200,
                    json!({"jsonrpc": "2.0", "id": 1, "result": {"serverInfo": {"name": "cloudflare-mcp"}}}),
                ),
                Ok(HttpResponse {
                    status: 202,
                    body: String::new(),
                    headers: vec![],
                }),
                reply(
                    200,
                    json!({"jsonrpc": "2.0", "id": 2, "result": {"tools": [{"name": "zones_list"}]}}),
                ),
                reply(401, json!({})),
            ],
            detection(
                &[("CLOUDFLARE_API_TOKEN", "cf-env-token-1234567890")],
                false,
            ),
        );
        let message = service.cloudflare_test().unwrap();
        assert!(message.contains("cloudflare-mcp"));
        assert!(message.contains("1 tools"));
        assert!(!message.contains("cf-env-token"));
        let requests = transport.requests();
        assert_eq!(requests[0].url, direct::CLOUDFLARE_MCP_URL);
        assert_eq!(
            requests[0]
                .headers
                .iter()
                .find(|(key, _)| key == "Authorization")
                .unwrap()
                .1,
            "Bearer cf-env-token-1234567890"
        );
        let error = service.cloudflare_test().unwrap_err();
        assert!(error.contains("401"), "{error}");
        assert!(!error.contains("cf-env-token"), "{error}");
        // Connected Cloudflare blocks Composio execute and points to its MCP tools.
        let blocked = service
            .execute_action("CLOUDFLARE_LIST_ZONES", &json!({}), None)
            .unwrap_err();
        assert!(blocked.contains("direct MCP"), "{blocked}");
        let hint = service
            .search_actions("zones", Some("cloudflare"), 5)
            .unwrap();
        assert_eq!(hint.backend, Backend::Direct);
        assert!(hint.tools.contains(&"zones_list".to_owned()));

        // Without a token no request is sent and the hint is actionable.
        let empty_dir = dir.path().join("empty");
        let (empty, empty_transport, _vault) =
            make_service(&empty_dir, vec![], detection(&[], false));
        let error = empty.cloudflare_test().unwrap_err();
        assert!(
            error.contains("No Cloudflare API token detected"),
            "{error}"
        );
        assert!(empty_transport.requests().is_empty());
    }
}
