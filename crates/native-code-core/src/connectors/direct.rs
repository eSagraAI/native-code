//! Direct MCP detection for the first-class direct backends:
//! - GitHub: the official remote GitHub MCP server
//!   (`https://api.githubcopilot.com/mcp/`) authenticated with a bearer token
//!   from the environment or `gh auth token`.
//! - Google Workspace: the community `workspace-mcp` server (`uvx
//!   workspace-mcp`) with an OAuth desktop client (`GOOGLE_OAUTH_CLIENT_ID` +
//!   `GOOGLE_OAUTH_CLIENT_SECRET`, `GOOGLE_CLIENT_SECRET_PATH`, or
//!   `~/.config/workspace-mcp/oauth_secret.json`). Google Cloud ADC and the
//!   `gcloud` CLI are detected for diagnostics; workspace-mcp itself needs an
//!   OAuth client, so ADC alone does not enable the direct backend.
//! - Cloudflare: the official remote Cloudflare MCP server
//!   (`https://mcp.cloudflare.com/mcp`) authenticated with a bearer API token
//!   from the Vault, `CLOUDFLARE_API_TOKEN` or `CF_API_TOKEN`.
//!
//! Detection never logs or serializes token/secret values. Tests inject fake
//! binaries, environments and home directories.
use super::catalog::{self, AppDef, DirectSupport};
use super::types::{BackendPreference, DirectServer, DirectStatusView};
use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

pub const GITHUB_MCP_URL: &str = "https://api.githubcopilot.com/mcp/";
pub const GITHUB_SERVER_NAME: &str = "github";
pub const GOOGLE_SERVER_NAME: &str = "google_workspace";
pub const CLOUDFLARE_MCP_URL: &str = "https://mcp.cloudflare.com/mcp";
pub const CLOUDFLARE_SERVER_NAME: &str = "cloudflare";
pub const GITHUB_TOKEN_ENV: &str = "NATIVE_CODE_CONNECTORS_GITHUB_TOKEN";
pub const CLOUDFLARE_TOKEN_ENV: &str = "NATIVE_CODE_CONNECTORS_CLOUDFLARE_TOKEN";
pub const CLOUDFLARE_ENV_KEYS: [&str; 2] = ["CLOUDFLARE_API_TOKEN", "CF_API_TOKEN"];
pub const CLOUDFLARE_TOKEN_MIN_LEN: usize = 20;
pub const CLOUDFLARE_TOKEN_MAX_LEN: usize = 4096;
pub const GOOGLE_CLIENT_ID_ENV: &str = "GOOGLE_OAUTH_CLIENT_ID";
pub const GOOGLE_CLIENT_SECRET_ENV: &str = "GOOGLE_OAUTH_CLIENT_SECRET";
pub const GOOGLE_CLIENT_SECRET_PATH_ENV: &str = "GOOGLE_CLIENT_SECRET_PATH";

const RELEVANT_ENV: [&str; 11] = [
    "GITHUB_PERSONAL_ACCESS_TOKEN",
    "GITHUB_TOKEN",
    "GH_TOKEN",
    "CLOUDFLARE_API_TOKEN",
    "CF_API_TOKEN",
    "GOOGLE_OAUTH_CLIENT_ID",
    "GOOGLE_OAUTH_CLIENT_SECRET",
    "GOOGLE_CLIENT_SECRET_PATH",
    "GOOGLE_APPLICATION_CREDENTIALS",
    "APPDATA",
    "USERPROFILE",
];

#[derive(Clone)]
pub struct DetectInput {
    /// Only the relevant variables are copied from the process environment.
    pub env: HashMap<String, String>,
    pub home: PathBuf,
    pub gh_bin: Option<PathBuf>,
    pub uvx_bin: Option<PathBuf>,
    pub gcloud_bin: Option<PathBuf>,
}

impl DetectInput {
    pub fn from_process() -> Self {
        let mut env = HashMap::new();
        for key in RELEVANT_ENV {
            if let Ok(value) = std::env::var(key) {
                if !value.trim().is_empty() {
                    env.insert(key.to_owned(), value);
                }
            }
        }
        let home = crate::scm::shell::dirs_home()
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("."));
        let [gh_bin, uvx_bin, gcloud_bin] = find_all_in_path(&["gh", "uvx", "gcloud"]);
        Self {
            env,
            home,
            gh_bin: binary_override("NATIVE_CODE_GH_BIN").or(gh_bin),
            uvx_bin: binary_override("NATIVE_CODE_UVX_BIN").or(uvx_bin),
            gcloud_bin: binary_override("NATIVE_CODE_GCLOUD_BIN").or(gcloud_bin),
        }
    }
}

fn binary_override(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .map(PathBuf::from)
        .filter(|path| path.is_file())
}

fn find_all_in_path(names: &[&str]) -> [Option<PathBuf>; 3] {
    let path = std::env::var_os("PATH");
    let pathext = if cfg!(windows) {
        Some(std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into()))
    } else {
        None
    };
    let results = find_in_paths(path.as_deref(), pathext.as_deref(), names);
    let mut iter = results.into_iter();
    [
        iter.next().flatten(),
        iter.next().flatten(),
        iter.next().flatten(),
    ]
}

/// Looks up several executables in one pass over PATH. Reading each directory
/// once is much cheaper on Windows than stat-ing every name times every
/// PATHEXT entry (11 extensions there) across the whole PATH.
fn find_in_paths(
    path: Option<&std::ffi::OsStr>,
    pathext: Option<&str>,
    names: &[&str],
) -> Vec<Option<PathBuf>> {
    let mut found = vec![None; names.len()];
    let Some(path) = path else {
        return found;
    };
    let extensions: Vec<String> = match pathext {
        Some(raw) => raw
            .split(';')
            .filter(|ext| !ext.trim().is_empty())
            .map(|ext| ext.to_ascii_lowercase())
            .collect(),
        None => vec![String::new()],
    };
    if extensions.is_empty() {
        return found;
    }
    let key = |name: String| {
        if cfg!(windows) {
            name.to_ascii_lowercase()
        } else {
            name
        }
    };
    let wanted: HashMap<String, (usize, usize)> = names
        .iter()
        .enumerate()
        .flat_map(|(ix, name)| {
            extensions
                .iter()
                .enumerate()
                .map(move |(rank, ext)| (key(format!("{name}{ext}")), (ix, rank)))
        })
        .collect();
    for dir in std::env::split_paths(path) {
        if found.iter().all(Option::is_some) {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut best: Vec<Option<(usize, PathBuf)>> = vec![None; names.len()];
        for entry in entries.flatten() {
            let Some(file_name) = entry.file_name().into_string().ok() else {
                continue;
            };
            let Some(&(ix, rank)) = wanted.get(&key(file_name)) else {
                continue;
            };
            if found[ix].is_some() || best[ix].as_ref().is_some_and(|(old, _)| *old <= rank) {
                continue;
            }
            let candidate = entry.path();
            if candidate.is_file() {
                best[ix] = Some((rank, candidate));
            }
        }
        for ix in 0..names.len() {
            if found[ix].is_none() {
                found[ix] = best[ix].take().map(|(_, candidate)| candidate);
            }
        }
    }
    found
}

/// Google OAuth desktop client configuration. Values stay in `Zeroizing`
/// buffers and are never serialized by this type.
pub struct GoogleOAuth {
    pub source: String,
    pub client_id: Option<Zeroizing<String>>,
    pub oauth_secret: Option<Zeroizing<String>>,
    pub client_secret_path: Option<PathBuf>,
}

pub struct DirectDetection {
    pub github_token: Option<Zeroizing<String>>,
    pub github_source: Option<String>,
    pub cloudflare_token: Option<Zeroizing<String>>,
    pub cloudflare_source: Option<String>,
    pub google_oauth: Option<GoogleOAuth>,
    pub google_adc: Option<String>,
    pub google_gcloud: bool,
    pub uvx_available: bool,
}

impl std::fmt::Debug for DirectDetection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectDetection")
            .field("github_ready", &self.github_ready())
            .field("github_source", &self.github_source)
            .field("cloudflare_ready", &self.cloudflare_ready())
            .field("cloudflare_source", &self.cloudflare_source)
            .field("google_ready", &self.google_ready())
            .field(
                "google_oauth_source",
                &self.google_oauth.as_ref().map(|o| &o.source),
            )
            .field("google_adc", &self.google_adc)
            .field("google_gcloud", &self.google_gcloud)
            .field("uvx_available", &self.uvx_available)
            .finish()
    }
}

impl DirectDetection {
    pub fn github_ready(&self) -> bool {
        self.github_token.is_some()
    }

    pub fn cloudflare_ready(&self) -> bool {
        self.cloudflare_token.is_some()
    }

    /// Vault token overrides the environment detection (the service calls this
    /// after `detect`). The token itself is never serialized.
    pub fn set_cloudflare_token(&mut self, token: Zeroizing<String>, source: &str) {
        self.cloudflare_token = Some(token);
        self.cloudflare_source = Some(source.to_owned());
    }

    pub fn google_ready(&self) -> bool {
        self.google_oauth.is_some() && self.uvx_available
    }

    pub fn view(&self) -> DirectStatusView {
        let github_hint = if let Some(source) = &self.github_source {
            format!("Direct MCP via the official remote GitHub MCP server ({source}).")
        } else {
            "Not detected. Run `gh auth login` so `gh auth token` works, or set GITHUB_PERSONAL_ACCESS_TOKEN / GITHUB_TOKEN / GH_TOKEN. Without it, Native Code falls back to Composio."
                .into()
        };
        let google_source = self.google_oauth.as_ref().map(|oauth| oauth.source.clone());
        let google_hint = match (&self.google_oauth, self.uvx_available) {
            (Some(oauth), true) => format!(
                "Direct MCP via workspace-mcp (uvx) with the OAuth client from {}.",
                oauth.source
            ),
            (Some(oauth), false) => format!(
                "OAuth client detected ({}) but `uvx` (uv) is not installed. Install uv to run workspace-mcp, or use Composio.",
                oauth.source
            ),
            (None, _) => {
                let adc = self
                    .google_adc
                    .as_ref()
                    .map(|path| format!(" Google Cloud ADC was found at {path}, but workspace-mcp needs an OAuth client."))
                    .unwrap_or_default();
                format!(
                    "Not detected.{adc} Set GOOGLE_OAUTH_CLIENT_ID and GOOGLE_OAUTH_CLIENT_SECRET, or save a Desktop OAuth client JSON at ~/.config/workspace-mcp/oauth_secret.json, and install uv (uvx). Otherwise Native Code falls back to Composio."
                )
            }
        };
        let cloudflare_hint = if let Some(source) = &self.cloudflare_source {
            format!("Direct MCP via the official remote Cloudflare MCP server ({source}).")
        } else {
            "Not detected. Add a Cloudflare API token in Marketplace → Apps → Cloudflare, or set CLOUDFLARE_API_TOKEN / CF_API_TOKEN. Without it, Native Code falls back to Composio."
                .into()
        };
        DirectStatusView {
            github_ready: self.github_ready(),
            github_source: self.github_source.clone(),
            github_hint,
            google_ready: self.google_ready(),
            google_source,
            google_adc: self.google_adc.clone(),
            google_gcloud: self.google_gcloud,
            google_hint,
            cloudflare_ready: self.cloudflare_ready(),
            cloudflare_source: self.cloudflare_source.clone(),
            cloudflare_hint,
        }
    }

    /// Environment variables the provider child needs for the active direct
    /// MCP servers. Values are secrets and must only travel in the ephemeral
    /// per-turn environment, never in logs or persisted settings.
    pub fn environment_for(&self, servers: &[DirectServer]) -> HashMap<String, String> {
        let mut env = HashMap::new();
        for server in servers {
            match server {
                DirectServer::Http { bearer_env, .. } => {
                    if bearer_env == GITHUB_TOKEN_ENV {
                        if let Some(token) = &self.github_token {
                            env.insert(GITHUB_TOKEN_ENV.into(), token.as_str().to_owned());
                        }
                    } else if bearer_env == CLOUDFLARE_TOKEN_ENV {
                        if let Some(token) = &self.cloudflare_token {
                            env.insert(CLOUDFLARE_TOKEN_ENV.into(), token.as_str().to_owned());
                        }
                    }
                }
                DirectServer::Stdio {
                    name, env: names, ..
                } if name == GOOGLE_SERVER_NAME => {
                    if let Some(oauth) = &self.google_oauth {
                        for key in names {
                            match key.as_str() {
                                GOOGLE_CLIENT_ID_ENV => {
                                    if let Some(value) = &oauth.client_id {
                                        env.insert(key.clone(), value.as_str().to_owned());
                                    }
                                }
                                GOOGLE_CLIENT_SECRET_ENV => {
                                    if let Some(value) = &oauth.oauth_secret {
                                        env.insert(key.clone(), value.as_str().to_owned());
                                    }
                                }
                                GOOGLE_CLIENT_SECRET_PATH_ENV => {
                                    if let Some(path) = &oauth.client_secret_path {
                                        env.insert(
                                            key.clone(),
                                            path.to_string_lossy().into_owned(),
                                        );
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        env
    }
}

fn non_empty(value: Option<&String>) -> Option<String> {
    value
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn existing_file(value: Option<&String>) -> Option<PathBuf> {
    non_empty(value)
        .map(PathBuf::from)
        .filter(|path| path.is_file())
}

pub fn detect(input: &DetectInput) -> DirectDetection {
    let (github_token, github_source) = detect_github(input);
    let (cloudflare_token, cloudflare_source) = detect_cloudflare(input);
    let google_oauth = detect_google_oauth(input);
    let google_adc = detect_google_adc(input);
    let google_gcloud = input.gcloud_bin.as_deref().is_some_and(Path::is_file);
    let uvx_available = input.uvx_bin.as_deref().is_some_and(Path::is_file);
    DirectDetection {
        github_token,
        github_source,
        cloudflare_token,
        cloudflare_source,
        google_oauth,
        google_adc,
        google_gcloud,
        uvx_available,
    }
}

/// A Cloudflare API token is a single-line bearer credential. Values are
/// trimmed by callers before validation; spaces/controls are rejected.
pub fn valid_cloudflare_token(token: &str) -> bool {
    token.len() >= CLOUDFLARE_TOKEN_MIN_LEN
        && token.len() <= CLOUDFLARE_TOKEN_MAX_LEN
        && !token.chars().any(|c| c.is_whitespace() || c.is_control())
}

fn detect_cloudflare(input: &DetectInput) -> (Option<Zeroizing<String>>, Option<String>) {
    for key in CLOUDFLARE_ENV_KEYS {
        if let Some(token) = non_empty(input.env.get(key)) {
            if valid_cloudflare_token(&token) {
                return (Some(Zeroizing::new(token)), Some(key.to_owned()));
            }
        }
    }
    (None, None)
}

fn detect_github(input: &DetectInput) -> (Option<Zeroizing<String>>, Option<String>) {
    for key in ["GITHUB_PERSONAL_ACCESS_TOKEN", "GITHUB_TOKEN", "GH_TOKEN"] {
        if let Some(token) = non_empty(input.env.get(key)) {
            if token.len() <= 4096 && !token.contains(['\r', '\n']) {
                return (Some(Zeroizing::new(token)), Some(key.to_owned()));
            }
        }
    }
    if let Some(gh) = input.gh_bin.as_deref().filter(|path| path.is_file()) {
        if let Some(output) = run_token_command(gh, &["auth", "token"], Duration::from_secs(5)) {
            let token = output.trim();
            if !token.is_empty() && token.len() <= 4096 && !token.contains(['\r', '\n']) {
                return (
                    Some(Zeroizing::new(token.to_owned())),
                    Some("gh auth token".into()),
                );
            }
        }
    }
    (None, None)
}

fn detect_google_oauth(input: &DetectInput) -> Option<GoogleOAuth> {
    let client_id = non_empty(input.env.get(GOOGLE_CLIENT_ID_ENV));
    let oauth_secret = non_empty(input.env.get(GOOGLE_CLIENT_SECRET_ENV));
    if let (Some(id), Some(secret)) = (client_id, oauth_secret) {
        if id.len() <= 4096
            && secret.len() <= 4096
            && !id.contains(['\r', '\n'])
            && !secret.contains(['\r', '\n'])
        {
            return Some(GoogleOAuth {
                source: "GOOGLE_OAUTH_CLIENT_ID / GOOGLE_OAUTH_CLIENT_SECRET".into(),
                client_id: Some(Zeroizing::new(id)),
                oauth_secret: Some(Zeroizing::new(secret)),
                client_secret_path: None,
            });
        }
    }
    if let Some(path) = existing_file(input.env.get(GOOGLE_CLIENT_SECRET_PATH_ENV)) {
        return Some(GoogleOAuth {
            source: format!("GOOGLE_CLIENT_SECRET_PATH ({})", path.display()),
            client_id: None,
            oauth_secret: None,
            client_secret_path: Some(path),
        });
    }
    let standard = input.home.join(".config/workspace-mcp/oauth_secret.json");
    if standard.is_file() {
        return Some(GoogleOAuth {
            source: format!("{}", standard.display()),
            client_id: None,
            oauth_secret: None,
            client_secret_path: Some(standard),
        });
    }
    None
}

fn detect_google_adc(input: &DetectInput) -> Option<String> {
    if let Some(path) = existing_file(input.env.get("GOOGLE_APPLICATION_CREDENTIALS")) {
        return Some(path.display().to_string());
    }
    if let Some(appdata) = non_empty(input.env.get("APPDATA")) {
        let path = PathBuf::from(appdata).join("gcloud/application_default_credentials.json");
        if path.is_file() {
            return Some(path.display().to_string());
        }
    }
    let path = input
        .home
        .join(".config/gcloud/application_default_credentials.json");
    path.is_file().then(|| path.display().to_string())
}

/// Direct MCP servers to inject for the current preferences. A server is only
/// included when at least one app using it has a non-Composio preference and
/// its credentials were detected.
pub fn direct_servers(
    detection: &DirectDetection,
    preferences: &BTreeMap<String, BackendPreference>,
    catalog: &[AppDef],
) -> Vec<DirectServer> {
    let mut servers = Vec::new();
    let pref = |id: &str| {
        preferences
            .get(id)
            .copied()
            .unwrap_or(BackendPreference::Auto)
    };
    if detection.github_ready()
        && catalog.iter().any(|app| {
            app.direct == DirectSupport::GitHub && pref(app.id) != BackendPreference::Composio
        })
    {
        servers.push(DirectServer::Http {
            name: GITHUB_SERVER_NAME.into(),
            url: GITHUB_MCP_URL.into(),
            bearer_env: GITHUB_TOKEN_ENV.into(),
        });
    }
    if detection.cloudflare_ready()
        && catalog.iter().any(|app| {
            app.direct == DirectSupport::Cloudflare && pref(app.id) != BackendPreference::Composio
        })
    {
        servers.push(DirectServer::Http {
            name: CLOUDFLARE_SERVER_NAME.into(),
            url: CLOUDFLARE_MCP_URL.into(),
            bearer_env: CLOUDFLARE_TOKEN_ENV.into(),
        });
    }
    if detection.google_ready() {
        let services: Vec<String> = catalog
            .iter()
            .filter(|app| {
                app.direct == DirectSupport::GoogleWorkspace
                    && pref(app.id) != BackendPreference::Composio
            })
            .filter_map(|app| catalog::workspace_service(app.id).map(str::to_owned))
            .collect();
        if !services.is_empty() {
            let mut args = vec![
                "workspace-mcp".to_owned(),
                "--tool-tier".to_owned(),
                "core".to_owned(),
                "--tools".to_owned(),
            ];
            args.extend(services);
            let oauth = detection.google_oauth.as_ref().expect("google_ready");
            let env = if oauth.client_secret_path.is_some() {
                vec![GOOGLE_CLIENT_SECRET_PATH_ENV.to_owned()]
            } else {
                vec![
                    GOOGLE_CLIENT_ID_ENV.to_owned(),
                    GOOGLE_CLIENT_SECRET_ENV.to_owned(),
                ]
            };
            servers.push(DirectServer::Stdio {
                name: GOOGLE_SERVER_NAME.into(),
                command: "uvx".into(),
                args,
                env,
            });
        }
    }
    servers
}

fn run_token_command(binary: &Path, args: &[&str], timeout: Duration) -> Option<String> {
    let mut command = if cfg!(windows)
        && binary
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "cmd" | "bat"))
    {
        let mut command = Command::new("cmd");
        command.arg("/C").arg(binary);
        command
    } else {
        Command::new(binary)
    };
    command.args(args);
    crate::scm::shell::apply_gui_env(&mut command);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    crate::process::isolate(&mut command);
    let mut child = command.spawn().ok()?;
    let _registration = crate::process::register(child.id());
    let stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.take(8192).read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Err(_) => break None,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    let output = reader.join().ok()?;
    status.filter(|status| status.success()).map(|_| output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connectors::catalog::CATALOG;
    use std::fs;

    fn base_input(home: &Path) -> DetectInput {
        DetectInput {
            env: HashMap::new(),
            home: home.to_path_buf(),
            gh_bin: None,
            uvx_bin: None,
            gcloud_bin: None,
        }
    }

    fn fake_binary(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = if cfg!(windows) {
            dir.join(format!("{name}.cmd"))
        } else {
            dir.join(name)
        };
        fs::write(&path, body).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        }
        path
    }

    #[test]
    fn detects_github_token_from_env_and_prefers_personal_token() {
        let dir = tempfile::tempdir().unwrap();
        let mut input = base_input(dir.path());
        input.env.insert("GH_TOKEN".into(), "gh-token-1".into());
        let detection = detect(&input);
        assert!(detection.github_ready());
        assert_eq!(detection.github_source.as_deref(), Some("GH_TOKEN"));
        assert_eq!(
            detection.github_token.as_ref().unwrap().as_str(),
            "gh-token-1"
        );
        input
            .env
            .insert("GITHUB_PERSONAL_ACCESS_TOKEN".into(), "pat-2".into());
        let detection = detect(&input);
        assert_eq!(
            detection.github_source.as_deref(),
            Some("GITHUB_PERSONAL_ACCESS_TOKEN")
        );
        assert_eq!(detection.github_token.as_ref().unwrap().as_str(), "pat-2");
        // Debug never prints the token.
        assert!(!format!("{detection:?}").contains("pat-2"));
        assert!(!format!("{:?}", detection.view()).contains("pat-2"));
    }

    #[test]
    fn detects_github_token_from_fake_gh_binary() {
        let dir = tempfile::tempdir().unwrap();
        let body = if cfg!(windows) {
            "@echo off\r\necho fake-gh-token-123\r\n"
        } else {
            "#!/bin/sh\necho fake-gh-token-123\n"
        };
        let gh = fake_binary(dir.path(), "gh", body);
        let mut input = base_input(dir.path());
        input.gh_bin = Some(gh);
        let detection = detect(&input);
        assert!(detection.github_ready());
        assert_eq!(detection.github_source.as_deref(), Some("gh auth token"));
        assert_eq!(
            detection.github_token.as_ref().unwrap().as_str(),
            "fake-gh-token-123"
        );
        // A failing binary is ignored.
        let failing = fake_binary(
            dir.path(),
            "gh-fail",
            if cfg!(windows) {
                "@echo off\r\nexit /b 1\r\n"
            } else {
                "#!/bin/sh\nexit 1\n"
            },
        );
        input.gh_bin = Some(failing);
        assert!(!detect(&input).github_ready());
    }

    #[test]
    fn detects_google_oauth_env_file_adc_and_uvx() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        fs::create_dir_all(home.join(".config/gcloud")).unwrap();
        let adc = home.join(".config/gcloud/application_default_credentials.json");
        fs::write(&adc, "{}").unwrap();
        let uvx = fake_binary(dir.path(), "uvx", "#!/bin/sh\nexit 0\n");
        let gcloud = fake_binary(dir.path(), "gcloud", "#!/bin/sh\nexit 0\n");
        let mut input = base_input(&home);
        input.uvx_bin = Some(uvx.clone());
        input.gcloud_bin = Some(gcloud);
        let detection = detect(&input);
        assert!(!detection.google_ready());
        assert_eq!(
            detection.google_adc.as_deref(),
            Some(adc.to_string_lossy().as_ref())
        );
        assert!(detection.google_gcloud);
        assert!(detection.view().google_hint.contains("ADC"));

        // Environment client credentials plus uvx enable direct MCP.
        input.env.insert(
            GOOGLE_CLIENT_ID_ENV.into(),
            "client-id.apps.googleusercontent.com".into(),
        );
        input
            .env
            .insert(GOOGLE_CLIENT_SECRET_ENV.into(), "client-secret".into());
        let detection = detect(&input);
        assert!(detection.google_ready());
        assert!(detection
            .view()
            .google_source
            .unwrap()
            .contains("GOOGLE_OAUTH"));

        // A oauth_secret.json file also works.
        let file_dir = home.join(".config/workspace-mcp");
        fs::create_dir_all(&file_dir).unwrap();
        let secret_file = file_dir.join("oauth_secret.json");
        fs::write(&secret_file, "{}").unwrap();
        let mut input = base_input(&home);
        input.uvx_bin = Some(uvx);
        let detection = detect(&input);
        assert!(detection.google_ready());
        assert_eq!(
            detection
                .google_oauth
                .as_ref()
                .unwrap()
                .client_secret_path
                .as_deref(),
            Some(secret_file.as_path())
        );
        // Without uvx the OAuth client alone is not enough.
        input.uvx_bin = None;
        assert!(!detect(&input).google_ready());
    }

    #[test]
    fn direct_servers_respect_backend_preferences_and_redact_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let uvx = fake_binary(dir.path(), "uvx", "#!/bin/sh\nexit 0\n");
        let mut input = base_input(dir.path());
        input
            .env
            .insert("GITHUB_TOKEN".into(), "secret-token".into());
        input.env.insert(GOOGLE_CLIENT_ID_ENV.into(), "id".into());
        input
            .env
            .insert(GOOGLE_CLIENT_SECRET_ENV.into(), "secret".into());
        input.uvx_bin = Some(uvx);
        let detection = detect(&input);
        let mut prefs = BTreeMap::new();
        let servers = direct_servers(&detection, &prefs, CATALOG);
        assert_eq!(servers.len(), 2);
        let github = servers
            .iter()
            .find(|s| s.name() == GITHUB_SERVER_NAME)
            .unwrap();
        match github {
            DirectServer::Http {
                url, bearer_env, ..
            } => {
                assert_eq!(url, GITHUB_MCP_URL);
                assert_eq!(bearer_env, GITHUB_TOKEN_ENV);
            }
            _ => panic!("github must be http"),
        }
        let google = servers
            .iter()
            .find(|s| s.name() == GOOGLE_SERVER_NAME)
            .unwrap();
        match google {
            DirectServer::Stdio {
                command, args, env, ..
            } => {
                assert_eq!(command, "uvx");
                assert_eq!(args[0], "workspace-mcp");
                assert!(args.contains(&"gmail".to_owned()));
                assert!(args.contains(&"calendar".to_owned()));
                assert_eq!(
                    env,
                    &vec![
                        GOOGLE_CLIENT_ID_ENV.to_owned(),
                        GOOGLE_CLIENT_SECRET_ENV.to_owned()
                    ]
                );
            }
            _ => panic!("google must be stdio"),
        }
        // The descriptor JSON carries no secret values.
        let encoded = serde_json::to_string(&servers).unwrap();
        assert!(!encoded.contains("secret-token"));
        assert!(!encoded.contains("\"secret\""));
        let env = detection.environment_for(&servers);
        assert_eq!(env.get(GITHUB_TOKEN_ENV).unwrap(), "secret-token");
        assert_eq!(env.get(GOOGLE_CLIENT_SECRET_ENV).unwrap(), "secret");

        // Selecting Composio for GitHub removes its direct server.
        prefs.insert("github".into(), BackendPreference::Composio);
        let servers = direct_servers(&detection, &prefs, CATALOG);
        assert!(servers.iter().all(|s| s.name() != GITHUB_SERVER_NAME));
        // Selecting Composio for every Google app removes workspace-mcp.
        for app in CATALOG
            .iter()
            .filter(|app| app.direct == DirectSupport::GoogleWorkspace)
        {
            prefs.insert(app.id.into(), BackendPreference::Composio);
        }
        assert!(direct_servers(&detection, &prefs, CATALOG).is_empty());
    }

    #[test]
    fn cloudflare_token_prefers_vault_then_env_and_is_injected_without_leaking() {
        let dir = tempfile::tempdir().unwrap();
        let mut input = base_input(dir.path());
        input
            .env
            .insert("CF_API_TOKEN".into(), "cf-env-token-1234567890".into());
        let detection = detect(&input);
        assert!(detection.cloudflare_ready());
        assert_eq!(detection.cloudflare_source.as_deref(), Some("CF_API_TOKEN"));
        assert_eq!(
            detection.cloudflare_token.as_ref().unwrap().as_str(),
            "cf-env-token-1234567890"
        );
        input.env.insert(
            "CLOUDFLARE_API_TOKEN".into(),
            "cf-primary-token-1234567890".into(),
        );
        let mut detection = detect(&input);
        assert_eq!(
            detection.cloudflare_source.as_deref(),
            Some("CLOUDFLARE_API_TOKEN")
        );
        // Vault token has priority over the environment.
        detection.set_cloudflare_token(Zeroizing::new("cf-vault-token-1234567890".into()), "Vault");
        assert_eq!(detection.cloudflare_source.as_deref(), Some("Vault"));
        let servers = direct_servers(&detection, &BTreeMap::new(), CATALOG);
        let cloudflare = servers
            .iter()
            .find(|s| s.name() == CLOUDFLARE_SERVER_NAME)
            .unwrap();
        match cloudflare {
            DirectServer::Http {
                url, bearer_env, ..
            } => {
                assert_eq!(url, CLOUDFLARE_MCP_URL);
                assert_eq!(bearer_env, CLOUDFLARE_TOKEN_ENV);
            }
            _ => panic!("cloudflare must be http"),
        }
        let encoded = serde_json::to_string(&servers).unwrap();
        assert!(!encoded.contains("cf-vault-token"));
        assert!(!format!("{detection:?}").contains("cf-vault-token"));
        assert!(!format!("{:?}", detection.view()).contains("cf-vault-token"));
        let env = detection.environment_for(&servers);
        assert_eq!(
            env.get(CLOUDFLARE_TOKEN_ENV).map(String::as_str),
            Some("cf-vault-token-1234567890")
        );
        // Composio preference removes the Cloudflare server.
        let mut prefs = BTreeMap::new();
        prefs.insert("cloudflare".into(), BackendPreference::Composio);
        assert!(direct_servers(&detection, &prefs, CATALOG)
            .iter()
            .all(|s| s.name() != CLOUDFLARE_SERVER_NAME));
        // Invalid/too short tokens are ignored.
        let mut short = base_input(dir.path());
        short.env.insert("CF_API_TOKEN".into(), "short".into());
        assert!(!detect(&short).cloudflare_ready());
    }

    #[test]
    fn path_lookup_reads_each_directory_once_and_keeps_order() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("first");
        let second = root.path().join("second");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        std::fs::write(first.join("tool.exe"), b"").unwrap();
        std::fs::write(first.join("tool.cmd"), b"").unwrap();
        std::fs::write(second.join("tool.exe"), b"").unwrap();
        // Directories with an executable-looking name are not executables.
        std::fs::create_dir(first.join("other.exe")).unwrap();
        let path = std::env::join_paths([&first, &second]).unwrap();
        let path = path.as_os_str();
        let found = find_in_paths(
            Some(path),
            Some(".COM;.EXE;.BAT;.CMD"),
            &["tool", "other", "missing"],
        );
        assert_eq!(found[0], Some(first.join("tool.exe")));
        assert_eq!(found[1], None);
        assert_eq!(found[2], None);
        let found = find_in_paths(Some(path), Some(".CMD;.EXE"), &["tool"]);
        assert_eq!(found[0], Some(first.join("tool.cmd")));
        let only_second = std::env::join_paths([&second]).unwrap();
        let found = find_in_paths(Some(only_second.as_os_str()), Some(".EXE"), &["tool"]);
        assert_eq!(found[0], Some(second.join("tool.exe")));
    }
}
