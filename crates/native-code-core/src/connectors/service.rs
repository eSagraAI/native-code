//! Shared connectors service owned by the desktop app. It keeps non-secret
//! preferences in `<data>/connectors/connectors.json`, stores the Composio API
//! key in the encrypted Vault (`Composio API key`), detects direct MCP
//! credentials, and drives Composio REST v3.1 through an injectable transport.
use super::catalog::{self, AppDef, DirectSupport, CATALOG};
use super::composio::ComposioClient;
use super::direct::{self, DetectInput, DirectDetection};
use super::http::{HttpTransport, UreqTransport};
use super::types::{
    ActionSearch, ActionSummary, AppView, Backend, BackendPreference, ConnectOutcome, DirectServer,
    DirectStatusView, Snapshot, COMPOSIO_API_KEY_ENTRY, COMPOSIO_BASE_ENV, COMPOSIO_VAULT_TAG,
    USER_ID,
};
use crate::vault::{EntryInput, EntryKind, Scope, VaultService};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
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
    preferences: BTreeMap<String, BackendPreference>,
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

pub struct ConnectorsService {
    root: PathBuf,
    transport: Arc<dyn HttpTransport>,
    vault: Option<Arc<VaultService>>,
    detect: DetectInput,
    config: RwLock<Config>,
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
        Ok(Self {
            root,
            transport,
            vault,
            detect,
            config: RwLock::new(config),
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
                "The Vault is not ready yet. Restart Native Code to create it before saving the Composio API key."
                    .into(),
            );
        }
        if status.locked {
            return Err(if status.migration_required {
                "The legacy passphrase Vault needs its one-time migration in Settings → Vault before using the Composio API key.".into()
            } else {
                "The Vault is not available. Restart Native Code to unlock it with Windows DPAPI."
                    .into()
            });
        }
        Ok(vault)
    }

    fn client(&self, key: Zeroizing<String>) -> ComposioClient {
        ComposioClient::new(key, self.transport.clone(), self.base_url.clone())
    }

    pub fn composio_key_saved(&self) -> bool {
        self.config().composio_entry_id.is_some()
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
        let vault = self.vault()?;
        let previous_id = self.config().composio_entry_id;
        let entries = vault
            .list(None, None, None)
            .map_err(|error| format!("Vault: {error}"))?;
        let existing = previous_id
            .as_ref()
            .and_then(|id| entries.iter().find(|entry| &entry.id == id))
            .or_else(|| {
                entries
                    .iter()
                    .find(|entry| entry.name == COMPOSIO_API_KEY_ENTRY)
            });
        let input = EntryInput {
            name: COMPOSIO_API_KEY_ENTRY.into(),
            kind: EntryKind::ApiKey,
            value: Some(key.to_owned()),
            notes: "Native Code connectors: Composio API key".into(),
            tags: vec![COMPOSIO_VAULT_TAG.into(), "composio".into()],
            scope: Scope::Global,
        };
        let view = match existing {
            Some(entry) => vault
                .update_entry(&entry.id, input)
                .map_err(|error| format!("Vault: {error}"))?,
            None => vault
                .add_entry(input)
                .map_err(|error| format!("Vault: {error}"))?,
        };
        self.update_config(|config| {
            config.version = 1;
            config.composio_entry_id = Some(view.id.clone());
            Ok(())
        })
    }

    /// Removes the saved Composio API key from the Vault and clears the local
    /// reference. Per-app backend preferences are kept; apps fall back to
    /// direct MCP where available. Never touches the network.
    pub fn forget_composio_key(&self) -> Result<(), String> {
        let vault = self.vault()?;
        let config = self.config();
        let entries = vault
            .list(None, None, None)
            .map_err(|error| format!("Vault: {error}"))?;
        let entry = config
            .composio_entry_id
            .as_ref()
            .and_then(|id| entries.iter().find(|entry| &entry.id == id))
            .or_else(|| {
                entries
                    .iter()
                    .find(|entry| entry.name == COMPOSIO_API_KEY_ENTRY)
            });
        if let Some(entry) = entry {
            vault
                .delete_entry(&entry.id)
                .map_err(|error| format!("Vault: {error}"))?;
        }
        self.update_config(|config| {
            config.version = 1;
            config.composio_entry_id = None;
            Ok(())
        })
    }

    /// Reads the Composio API key from the Vault for an outbound request.
    /// Callers must never log or return the returned buffer.
    pub fn composio_key(&self) -> Result<Zeroizing<String>, String> {
        let vault = self.vault()?;
        let config = self.config();
        let entries = vault
            .list(None, None, None)
            .map_err(|error| format!("Vault: {error}"))?;
        let entry = config
            .composio_entry_id
            .as_ref()
            .and_then(|id| entries.iter().find(|entry| &entry.id == id))
            .or_else(|| {
                entries
                    .iter()
                    .find(|entry| entry.name == COMPOSIO_API_KEY_ENTRY)
            })
            .ok_or_else(|| {
                "No Composio API key is saved. Add it in Settings → Connectors.".to_owned()
            })?;
        let value = vault
            .reveal(&entry.id)
            .map_err(|error| format!("Vault: {error}"))?;
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err(
                "The saved Composio API key is empty. Save it again in Settings → Connectors."
                    .into(),
            );
        }
        Ok(Zeroizing::new(trimmed.to_owned()))
    }

    pub fn composio_test(&self) -> Result<String, String> {
        let key = self.composio_key()?;
        self.client(key).test_key()
    }

    pub fn direct_detection(&self) -> DirectDetection {
        direct::detect(&self.detect)
    }

    pub fn direct_status(&self) -> DirectStatusView {
        self.direct_detection().view()
    }

    pub fn direct_servers(&self) -> Vec<DirectServer> {
        let detection = self.direct_detection();
        direct::direct_servers(&detection, &self.config().preferences, CATALOG)
    }

    /// Full snapshot for the Settings page and the agents' `connectors_list`.
    pub fn snapshot(&self) -> Snapshot {
        let detection = self.direct_detection();
        let direct_view = detection.view();
        let config = self.config();
        let key_saved = config.composio_entry_id.is_some();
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
        let apps = catalog_views(&detection, &config.preferences, &accounts, key_saved);
        Snapshot {
            apps,
            direct: direct_view,
            composio_key_saved: key_saved,
            composio_ready,
            composio_error,
            user_id: USER_ID.into(),
        }
    }

    /// Fallback snapshot used by the UI before the service is initialized.
    pub fn default_snapshot() -> Snapshot {
        let detection = DirectDetection {
            github_token: None,
            github_source: None,
            google_oauth: None,
            google_adc: None,
            google_gcloud: false,
            uvx_available: false,
        };
        Snapshot {
            apps: catalog_views(&detection, &BTreeMap::new(), &[], false),
            direct: detection.view(),
            composio_key_saved: false,
            composio_ready: false,
            composio_error: None,
            user_id: USER_ID.into(),
        }
    }

    pub fn set_preference(
        &self,
        app_id: &str,
        preference: BackendPreference,
    ) -> Result<(), String> {
        let app = catalog::find(app_id).ok_or_else(|| format!("Unknown app {app_id:?}."))?;
        if preference == BackendPreference::Direct && app.direct == DirectSupport::None {
            return Err(format!(
                "{} has no direct MCP backend; use Composio or Auto.",
                app.name
            ));
        }
        self.update_config(|config| {
            config.version = 1;
            if preference == BackendPreference::Auto {
                config.preferences.remove(app_id);
            } else {
                config.preferences.insert(app_id.to_owned(), preference);
            }
            Ok(())
        })
    }

    pub fn preference(&self, app_id: &str) -> BackendPreference {
        self.config()
            .preferences
            .get(app_id)
            .copied()
            .unwrap_or_default()
    }

    /// Resolves the effective backend for an app given detection and current
    /// Composio connection state. Used by both UI snapshots and tool calls.
    fn effective_backend(
        &self,
        app: &AppDef,
        preference: BackendPreference,
        detection: &DirectDetection,
        key_saved: bool,
        composio_connected: bool,
    ) -> (Option<Backend>, bool, bool) {
        let direct_ready = match app.direct {
            DirectSupport::GitHub => detection.github_ready(),
            DirectSupport::GoogleWorkspace => detection.google_ready(),
            DirectSupport::None => false,
        };
        let direct_supported = app.direct != DirectSupport::None;
        if direct_supported && preference != BackendPreference::Composio && direct_ready {
            return (Some(Backend::Direct), false, true);
        }
        match preference {
            BackendPreference::Composio => (Some(Backend::Composio), false, composio_connected),
            BackendPreference::Direct if direct_supported => {
                if composio_connected || key_saved {
                    (Some(Backend::Composio), true, composio_connected)
                } else {
                    (Some(Backend::Direct), false, false)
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

    pub fn connect(&self, app_id: &str) -> Result<ConnectOutcome, String> {
        let app = catalog::find(app_id).ok_or_else(|| format!("Unknown app {app_id:?}."))?;
        let detection = self.direct_detection();
        let preference = self.preference(app.id);
        let direct_ready = match app.direct {
            DirectSupport::GitHub => detection.github_ready(),
            DirectSupport::GoogleWorkspace => detection.google_ready(),
            DirectSupport::None => false,
        };
        let view = detection.view();
        let direct_detail = match app.direct {
            DirectSupport::GitHub => view.github_hint,
            DirectSupport::GoogleWorkspace => view.google_hint,
            DirectSupport::None => String::new(),
        };
        if app.direct != DirectSupport::None
            && preference != BackendPreference::Composio
            && direct_ready
        {
            return Ok(ConnectOutcome::Direct {
                app: app.id.into(),
                detail: direct_detail,
            });
        }
        let key = match self.composio_key() {
            Ok(key) => key,
            Err(error) if app.direct != DirectSupport::None => {
                return Err(format!("{error} {direct_detail}"))
            }
            Err(error) => return Err(error),
        };
        let link = self.client(key).connect(app.composio_slug)?;
        Ok(ConnectOutcome::OAuth {
            app: app.id.into(),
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
        let app = catalog::find(app_id).ok_or_else(|| format!("Unknown app {app_id:?}."))?;
        let detection = self.direct_detection();
        let key = match self.composio_key() {
            Ok(key) => key,
            Err(error) => {
                let direct_ready = match app.direct {
                    DirectSupport::GitHub => detection.github_ready(),
                    DirectSupport::GoogleWorkspace => detection.google_ready(),
                    DirectSupport::None => false,
                };
                if direct_ready {
                    return Err(
                        "This app uses direct MCP configured outside Native Code (gh auth or Google Cloud). Change that configuration or switch the backend to Composio."
                            .into(),
                    );
                }
                return Err(error);
            }
        };
        self.client(key).disconnect(app.composio_slug)
    }

    pub fn test(&self, app_id: &str) -> Result<String, String> {
        let app = catalog::find(app_id).ok_or_else(|| format!("Unknown app {app_id:?}."))?;
        let detection = self.direct_detection();
        let view = detection.view();
        let preference = self.preference(app.id);
        let (direct_ready, direct_hint) = match app.direct {
            DirectSupport::GitHub => (detection.github_ready(), view.github_hint),
            DirectSupport::GoogleWorkspace => (detection.google_ready(), view.google_hint),
            DirectSupport::None => (false, String::new()),
        };
        if app.direct != DirectSupport::None
            && preference != BackendPreference::Composio
            && direct_ready
        {
            return Ok(direct_hint);
        }
        let key = match self.composio_key() {
            Ok(key) => key,
            Err(_error)
                if app.direct != DirectSupport::None && preference == BackendPreference::Direct =>
            {
                return Err(format!("Direct MCP is not ready. {direct_hint}"))
            }
            Err(error) => return Err(error),
        };
        match self.client(key).test_connection(app.composio_slug) {
            Ok(message) => Ok(message),
            Err(error)
                if app.direct != DirectSupport::None && preference == BackendPreference::Auto =>
            {
                Err(format!("{error} Direct MCP: {direct_hint}"))
            }
            Err(error) => Err(error),
        }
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
                catalog::find(id)
                    .or_else(|| catalog::find_by_composio_slug(id))
                    .ok_or_else(|| format!("Unknown app {id:?}. Call connectors_list."))?,
            ),
            None => None,
        };
        if let Some(app) = app {
            let preference = config.preferences.get(app.id).copied().unwrap_or_default();
            let direct_ready = match app.direct {
                DirectSupport::GitHub => detection.github_ready(),
                DirectSupport::GoogleWorkspace => detection.google_ready(),
                DirectSupport::None => false,
            };
            if app.direct != DirectSupport::None
                && preference != BackendPreference::Composio
                && direct_ready
            {
                let (tools, note) = direct_action_hint(app);
                return Ok(ActionSearch {
                    backend: Backend::Direct,
                    actions: Vec::new(),
                    app: Some(app.id.into()),
                    app_name: Some(app.name.into()),
                    note: Some(note),
                    tools,
                });
            }
        }
        let key = self.composio_key()?;
        let toolkit = app.map(|app| app.composio_slug);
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
                let (backend, _, _) =
                    self.effective_backend(mapped, preference, &detection, key_saved, false);
                backend != Some(Backend::Direct)
            })
            .collect();
        Ok(ActionSearch {
            backend: Backend::Composio,
            actions,
            app: app.map(|app| app.id.to_owned()),
            app_name: app.map(|app| app.name.to_owned()),
            note: None,
            tools: Vec::new(),
        })
    }

    pub fn execute_action(
        &self,
        tool_slug: &str,
        arguments: &Value,
        confirm: bool,
    ) -> Result<Value, String> {
        let slug = tool_slug.trim().to_ascii_uppercase();
        let detection = self.direct_detection();
        let config = self.config();
        let key_saved = config.composio_entry_id.is_some();
        let mapped = CATALOG.iter().find(|app| {
            let prefix = format!("{}_", app.composio_slug.to_ascii_uppercase());
            slug.starts_with(&prefix)
        });
        if let Some(app) = mapped {
            let preference = config.preferences.get(app.id).copied().unwrap_or_default();
            let (backend, _, _) =
                self.effective_backend(app, preference, &detection, key_saved, false);
            if backend == Some(Backend::Direct) {
                return Err(format!(
                    "{} is connected via direct MCP. Use its injected MCP tools instead of connectors_execute (call connectors_search with app={} for a hint).",
                    app.name, app.id
                ));
            }
        }
        if is_risky_tool(&slug) && !confirm {
            return Err(format!(
                "CONFIRMATION REQUIRED: {slug} can create, modify, send or delete data. Ask the user and only call connectors_execute again with confirm: true after they explicitly approve."
            ));
        }
        let key = self.composio_key()?;
        let client = self.client(key);
        let mut account_id = None;
        if let Some(app) = mapped {
            let accounts = client.list_connected_accounts()?;
            let active = accounts.iter().find(|account| {
                account.toolkit.eq_ignore_ascii_case(app.composio_slug) && account.is_active()
            });
            match active {
                Some(account) => account_id = Some(account.id.clone()),
                None => {
                    return Err(format!(
                        "{} is not connected via Composio. Connect it in Settings → Connectors, or use direct MCP if available.",
                        app.name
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

fn catalog_views(
    detection: &DirectDetection,
    preferences: &BTreeMap<String, BackendPreference>,
    accounts: &[super::types::ConnectedAccount],
    key_saved: bool,
) -> Vec<AppView> {
    let direct_view = detection.view();
    let composio_key_saved = key_saved;
    CATALOG
        .iter()
        .map(|app| {
            let preference = preferences.get(app.id).copied().unwrap_or_default();
            let direct_supported = app.direct != DirectSupport::None;
            let (direct_ready, direct_detail) = match app.direct {
                DirectSupport::GitHub => {
                    (detection.github_ready(), direct_view.github_hint.clone())
                }
                DirectSupport::GoogleWorkspace => {
                    (detection.google_ready(), direct_view.google_hint.clone())
                }
                DirectSupport::None => (false, String::new()),
            };
            let account = accounts.iter().find(|account| {
                account.toolkit.eq_ignore_ascii_case(app.composio_slug) && account.is_active()
            });
            let composio_connected = account.is_some();
            let (effective_backend, fallback, _) = resolve_view_backend(
                app,
                preference,
                direct_ready,
                composio_key_saved,
                composio_connected,
            );
            let connected = match effective_backend {
                Some(Backend::Direct) => direct_ready,
                Some(Backend::Composio) => composio_connected,
                None => false,
            };
            AppView {
                id: app.id.into(),
                name: app.name.into(),
                category: app.category.into(),
                category_label: catalog::category_label(app.category).into(),
                description: app.description.into(),
                monogram: app.monogram.into(),
                accent: app.accent,
                composio_slug: app.composio_slug.into(),
                direct_supported,
                preference,
                direct_ready,
                direct_detail,
                composio_connected,
                composio_account: account.map(|account| account.label()),
                composio_account_id: account.map(|account| account.id.clone()),
                effective_backend,
                fallback,
                connected,
            }
        })
        .collect()
}

fn resolve_view_backend(
    app: &AppDef,
    preference: BackendPreference,
    direct_ready: bool,
    key_saved: bool,
    composio_connected: bool,
) -> (Option<Backend>, bool, bool) {
    let direct_supported = app.direct != DirectSupport::None;
    if direct_supported && preference != BackendPreference::Composio && direct_ready {
        return (Some(Backend::Direct), false, true);
    }
    match preference {
        BackendPreference::Composio => (Some(Backend::Composio), false, composio_connected),
        BackendPreference::Direct if direct_supported => {
            if composio_connected || key_saved {
                (Some(Backend::Composio), true, composio_connected)
            } else {
                (Some(Backend::Direct), false, false)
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

fn direct_action_hint(app: &AppDef) -> (Vec<String>, String) {
    match app.direct {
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
        DirectSupport::None => (Vec::new(), String::new()),
    }
}

/// True for actions that create, modify, send or delete data. They require
/// `confirm: true` after explicit user approval.
pub fn is_risky_tool(slug: &str) -> bool {
    const RISKY: &[&str] = &[
        "CREATE", "UPDATE", "DELETE", "REMOVE", "SEND", "EDIT", "WRITE", "ARCHIVE", "CLOSE",
        "MERGE", "PUSH", "PAY", "CHARGE", "REFUND", "TRANSFER", "CANCEL", "REVOKE", "SHARE",
        "INVITE", "COMMENT", "POST", "PUT", "PATCH", "SET", "ADD", "MOVE", "COPY", "UPLOAD",
        "REPLY", "FORWARD", "DRAFT", "LABEL", "STAR", "UNSTAR", "ASSIGN", "SUBMIT", "APPROVE",
        "REJECT", "RUN", "TRIGGER", "ENABLE", "DISABLE", "REOPEN", "RESOLVE", "SCHEDULE",
    ];
    slug.split('_').any(|token| RISKY.contains(&token))
}

/// Opens an https URL with the system browser without a shell.
pub fn open_browser_url(url: &str) -> Result<(), String> {
    if !url.starts_with("https://")
        || url.len() > 2048
        || url.chars().any(|c| c.is_control() || c == '"' || c == '\'')
    {
        return Err("Refusing to open an unsafe connection URL.".into());
    }
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = std::process::Command::new("cmd");
        command.args(["/C", "start", "", &format!("\"{url}\"")]);
        command
    };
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
        let error = service.save_composio_key("key").unwrap_err();
        assert!(error.contains("legacy passphrase Vault"));
        let error = service.composio_key().unwrap_err();
        assert!(error.contains("legacy passphrase Vault"));
        let error = service.forget_composio_key().unwrap_err();
        assert!(error.contains("legacy passphrase Vault"));
    }

    #[cfg(windows)]
    #[test]
    fn dpapi_vault_auto_unlocks_for_the_composio_key_across_restarts() {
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
        service.save_composio_key("comp-dpapi-fixture-1").unwrap();
        drop(service);
        drop(vault);

        // A fresh process (fresh service) auto-unlocks the DPAPI vault and the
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
            "comp-dpapi-fixture-1"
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
    fn execute_requires_confirmation_for_writes_and_blocks_direct_apps() {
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
        let error = service
            .execute_action("SLACK_SEND_MESSAGE", &json!({"text": "hi"}), false)
            .unwrap_err();
        assert!(error.contains("CONFIRMATION REQUIRED"));
        assert_eq!(transport.requests().len(), 0);
        let result = service
            .execute_action("SLACK_SEND_MESSAGE", &json!({"text": "hi"}), true)
            .unwrap();
        assert_eq!(result["data"]["ok"], true);
        let requests = transport.requests();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].url, "https://backend.composio.dev/api/v3.1/connected_accounts?user_ids=native-code-desktop&limit=100");
        assert_eq!(
            requests[1].body.as_ref().unwrap()["connected_account_id"],
            "ca_slack"
        );

        let error = service
            .execute_action("GITHUB_CREATE_AN_ISSUE", &json!({}), true)
            .unwrap_err();
        assert!(error.contains("direct MCP"));
        assert!(is_risky_tool("GITHUB_CREATE_AN_ISSUE"));
        assert!(is_risky_tool("GMAIL_SEND_EMAIL"));
        assert!(!is_risky_tool("GITHUB_GET_ISSUE"));
        assert!(!is_risky_tool("GMAIL_FETCH_EMAILS"));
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
}
