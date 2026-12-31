//! Local-only detection of CLI/provider subscriptions for the Usage section.
//!
//! Nothing here opens a socket, spawns a process, or writes credentials: it
//! only reads the local config/credential files that the CLIs (and Native
//! Code's own provider stores) already keep on disk, and never returns tokens.
//! A credential that is missing or unreadable simply yields no subscription
//! row; the UI explains what was detectable.

use super::opencode::{opencode_go_key_source, OpencodePaths};
use crate::accounts::identity;
use crate::provider::Kind;
use serde_json::Value;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

/// How the subscription credential is currently valid, from local files only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubscriptionState {
    /// Local credentials are present and not expired.
    SignedIn,
    /// A credential file exists but its access token expired; the CLI may
    /// still renew it on its next run (refreshing is never done here).
    Expired,
    /// Only an API key is present (no plan metadata is visible locally).
    KeyPresent,
    /// Nothing local was found for this provider.
    Missing,
}

impl SubscriptionState {
    pub fn label(self) -> &'static str {
        match self {
            Self::SignedIn => "Signed in",
            Self::Expired => "Expired",
            Self::KeyPresent => "Key present",
            Self::Missing => "Not detected",
        }
    }
    pub fn is_detected(self) -> bool {
        !matches!(self, Self::Missing)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalSubscription {
    /// Provider id (`claude`, `codex`, `opencode-go`, `devin`, `pi`).
    pub provider: String,
    /// Human provider label shown next to the plan.
    pub provider_label: String,
    /// Plan label, e.g. "Claude Pro", "ChatGPT Plus", "OpenCode Go".
    pub plan: String,
    pub state: SubscriptionState,
    /// Short provenance of the local file/source, never a secret.
    pub source: String,
    /// Expiry of the access token (ms), when the local file records one.
    pub expires_at: Option<i64>,
}

/// Summary of what `detect` found. `subscriptions` only contains detected
/// rows (`Missing` providers are offered as hints separately).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SubscriptionReport {
    pub subscriptions: Vec<LocalSubscription>,
    /// Providers that could be checked but have nothing locally connected.
    pub missing: Vec<&'static str>,
}

impl SubscriptionReport {
    pub fn has_any(&self) -> bool {
        !self.subscriptions.is_empty()
    }
}

/// Explicit file locations for every provider, resolved from the environment
/// once and separated from reading so tests use fixtures instead of the home.
#[derive(Clone, Debug)]
struct LocalRoots {
    pub claude_config_dir: Option<PathBuf>,
    pub home: Option<PathBuf>,
    pub codex_home: Option<PathBuf>,
    pub opencode: OpencodePaths,
    pub devin_candidates: Vec<PathBuf>,
    pub pi_dir: Option<PathBuf>,
}

impl LocalRoots {
    fn from_env() -> Self {
        let home = crate::accounts::home();
        let env_dir = |name: &str| {
            std::env::var_os(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        let claude_config_dir = env_dir("CLAUDE_CONFIG_DIR");
        let codex_home =
            env_dir("CODEX_HOME").or_else(|| home.as_ref().map(|home| home.join(".codex")));
        Self {
            claude_config_dir,
            home,
            codex_home,
            opencode: OpencodePaths::from_env(),
            devin_candidates: super::devin::credentials_candidates(),
            pi_dir: super::pi::default_agent_dir(),
        }
    }

    /// Directory holding Claude Code's `.credentials.json` / `.claude.json`.
    /// `CLAUDE_CONFIG_DIR` wins when set; otherwise `~/.claude`.
    fn claude_dir(&self) -> Option<PathBuf> {
        self.claude_config_dir
            .clone()
            .or_else(|| self.home.as_ref().map(|home| home.join(".claude")))
    }

    /// Claude Code keeps `oauthAccount` in the active config root's
    /// `.claude.json`, falling back to `~/.claude.json` when a custom config
    /// directory does not contain one.
    fn claude_json(&self) -> Option<PathBuf> {
        let dir = self.claude_dir()?;
        let local = dir.join(".claude.json");
        if local.is_file() {
            return Some(local);
        }
        self.home
            .as_ref()
            .map(|home| home.join(".claude.json"))
            .filter(|path| path.is_file())
            .or(Some(local))
    }
}

fn read_json(path: &Path) -> Option<Value> {
    // Bound the read: Claude's `.claude.json` can grow with project history.
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() > 8 * 1024 * 1024 {
        return None;
    }
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Hash of the stat metadata (length + mtime) of every local file `detect`
/// reads, plus env-blob presence. Cheap enough to poll while the Usage
/// section is open; a new value means the subscription state may have changed.
pub fn local_signature() -> u64 {
    signature(&LocalRoots::from_env())
}

fn signature(roots: &LocalRoots) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    roots_signature(roots).hash(&mut hasher);
    roots
        .opencode
        .auth_content
        .as_deref()
        .map(str::len)
        .hash(&mut hasher);
    roots
        .opencode
        .config_content
        .as_deref()
        .map(str::len)
        .hash(&mut hasher);
    hasher.finish()
}

fn file_stamp(meta: &std::fs::Metadata) -> (u64, i64) {
    let millis = meta
        .modified()
        .ok()
        .and_then(|modified| {
            modified
                .duration_since(std::time::UNIX_EPOCH)
                .ok()
                .map(|d| d.as_millis() as i64)
        })
        .unwrap_or(0);
    (meta.len(), millis)
}

/// Whether the given path's file metadata changed since `since`. Cheap stat
/// used by the Usage section to know when to re-read local config files.
#[cfg(test)]
fn local_files_changed(signature: &[(String, Option<(u64, i64)>)]) -> bool {
    signature.iter().any(|(path, seen)| {
        let now = std::fs::metadata(path).ok().map(|meta| file_stamp(&meta));
        *seen != now
    })
}

/// Cheap stat signature for every local file `detect` reads.
fn roots_signature(roots: &LocalRoots) -> Vec<(String, Option<(u64, i64)>)> {
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut push = |path: PathBuf| {
        if !paths.contains(&path) {
            paths.push(path);
        }
    };
    if let Some(dir) = roots.claude_dir() {
        push(dir.join(".credentials.json"));
    }
    if let Some(path) = roots.claude_json() {
        push(path);
    }
    if let Some(dir) = &roots.codex_home {
        push(dir.join("auth.json"));
    }
    if let Some(dir) = &roots.opencode.data_dir {
        push(dir.join("auth.json"));
    }
    if let Some(legacy) = &roots.opencode.legacy_auth {
        push(legacy.clone());
    }
    for path in roots.opencode.config_paths() {
        push(path);
    }
    for path in &roots.devin_candidates {
        push(path.clone());
    }
    if let Some(dir) = &roots.pi_dir {
        push(dir.join("auth.json"));
    }
    paths
        .into_iter()
        .map(|path| {
            let seen = std::fs::metadata(&path).ok().map(|meta| file_stamp(&meta));
            (path.to_string_lossy().into_owned(), seen)
        })
        .collect()
}

/// Detect local subscriptions from disk only for the current user. Never
/// performs a network request.
pub fn detect_local() -> SubscriptionReport {
    let now = super::now_ms();
    detect(&LocalRoots::from_env(), now)
}

/// Detect from explicit roots (fixtures/tests); same local-only behavior.
fn detect(roots: &LocalRoots, now_ms: i64) -> SubscriptionReport {
    let mut report = SubscriptionReport::default();
    detect_claude(roots, now_ms, &mut report);
    detect_codex(roots, now_ms, &mut report);
    detect_opencode_go(roots, &mut report);
    detect_devin(roots, &mut report);
    detect_pi(roots, now_ms, &mut report);
    report
}

fn finish(
    rows: &mut Vec<LocalSubscription>,
    missing: &mut Vec<&'static str>,
    provider: &'static str,
    row: Option<LocalSubscription>,
) {
    match row {
        Some(row) if row.state.is_detected() => rows.push(row),
        _ => missing.push(provider),
    }
}

fn detect_claude(roots: &LocalRoots, now_ms: i64, report: &mut SubscriptionReport) {
    let mut plan = None;
    let mut expiry = None;
    let mut source = String::new();
    let mut has_credential = false;
    if let Some(path) = roots.claude_json() {
        if let Some(config) = read_json(&path) {
            if let Some(identity) = identity::parse_claude_identity(&config) {
                plan = identity.plan.map(|kind| format!("Claude {kind}"));
                if plan.is_some() {
                    source = ".claude.json".into();
                }
            }
        }
    }
    if let Some(dir) = roots.claude_dir() {
        let credentials_path = dir.join(".credentials.json");
        if let Some(credentials) = read_json(&credentials_path) {
            has_credential = true;
            if let Some(label) = identity::claude_subscription_label(&credentials) {
                plan = Some(label);
                source = ".credentials.json".into();
            }
            expiry = identity::claude_oauth_expiry(&credentials);
        }
    }
    let row = if has_credential || plan.is_some() {
        let expired = expiry.is_some_and(|at| at <= now_ms);
        Some(LocalSubscription {
            provider: Kind::Claude.id().into(),
            provider_label: Kind::Claude.label().into(),
            plan: plan.unwrap_or_else(|| "Claude Code".into()),
            state: if expired {
                SubscriptionState::Expired
            } else {
                SubscriptionState::SignedIn
            },
            source,
            expires_at: expiry,
        })
    } else {
        None
    };
    finish(
        &mut report.subscriptions,
        &mut report.missing,
        Kind::Claude.id(),
        row,
    );
}

fn detect_codex(roots: &LocalRoots, now_ms: i64, report: &mut SubscriptionReport) {
    let row = roots
        .codex_home
        .as_ref()
        .and_then(|dir| read_json(&dir.join("auth.json")))
        .and_then(|auth| {
            let identity = identity::parse_codex_identity(&auth);
            let claims = identity::codex_token_claims(&auth);
            let expiry = claims.as_ref().and_then(identity::codex_token_expiry_ms);
            let auth_mode = auth
                .get("auth_mode")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|mode| !mode.is_empty());
            let plan = identity
                .as_ref()
                .and_then(|identity| identity.plan.clone())
                .map(|plan| format!("ChatGPT {plan}"));
            let api_key = auth
                .get("OPENAI_API_KEY")
                .and_then(Value::as_str)
                .is_some_and(|key| !key.trim().is_empty());
            if plan.is_none() && !api_key && auth_mode != Some("apikey") {
                return None;
            }
            let state = if plan.is_none() {
                SubscriptionState::KeyPresent
            } else if expiry.is_some_and(|at| at <= now_ms) {
                SubscriptionState::Expired
            } else {
                SubscriptionState::SignedIn
            };
            Some(LocalSubscription {
                provider: Kind::Codex.id().into(),
                provider_label: Kind::Codex.label().into(),
                plan: plan.unwrap_or_else(|| "API key".into()),
                state,
                source: "auth.json".into(),
                expires_at: expiry,
            })
        });
    finish(
        &mut report.subscriptions,
        &mut report.missing,
        Kind::Codex.id(),
        row,
    );
}

fn detect_opencode_go(roots: &LocalRoots, report: &mut SubscriptionReport) {
    let row = opencode_go_key_source(&roots.opencode).map(|source| LocalSubscription {
        provider: "opencode-go".into(),
        provider_label: Kind::OpenCode.label().into(),
        plan: "OpenCode Go".into(),
        state: SubscriptionState::KeyPresent,
        source: source.label().into(),
        expires_at: None,
    });
    // OpenCode Go is an API-key plan with no local expiry or tier metadata:
    // only the presence and origin of the key can be read without a request.
    finish(
        &mut report.subscriptions,
        &mut report.missing,
        "opencode-go",
        row,
    );
}

fn detect_devin(roots: &LocalRoots, report: &mut SubscriptionReport) {
    let row =
        super::devin::credentials_present_at(&roots.devin_candidates).then(|| LocalSubscription {
            provider: Kind::Devin.id().into(),
            provider_label: Kind::Devin.label().into(),
            plan: "Devin".into(),
            state: SubscriptionState::KeyPresent,
            source: "credentials.toml".into(),
            expires_at: None,
        });
    finish(
        &mut report.subscriptions,
        &mut report.missing,
        Kind::Devin.id(),
        row,
    );
}

fn detect_pi(roots: &LocalRoots, now_ms: i64, report: &mut SubscriptionReport) {
    let mut found = Vec::new();
    if let Some(dir) = &roots.pi_dir {
        if let Some(auth) = super::pi::local_auth(dir) {
            for (key, provider_label, plan) in [
                ("anthropic", "Pi", "Anthropic"),
                ("openai-codex", "Pi", "ChatGPT"),
            ] {
                let Some(entry) = auth.get(key) else {
                    continue;
                };
                let kind = entry.get("type").and_then(Value::as_str).unwrap_or("");
                let state = if kind == "api_key" {
                    SubscriptionState::KeyPresent
                } else if kind == "oauth" {
                    let expires_ms = entry
                        .get("expires")
                        .and_then(Value::as_u64)
                        .map(|expires| expires as i64);
                    if expires_ms.is_some_and(|at| at <= now_ms) {
                        SubscriptionState::Expired
                    } else {
                        SubscriptionState::SignedIn
                    }
                } else {
                    continue;
                };
                let expires_at = entry
                    .get("expires")
                    .and_then(Value::as_u64)
                    .map(|expires| expires as i64);
                found.push(LocalSubscription {
                    provider: format!("pi:{key}"),
                    provider_label: provider_label.into(),
                    plan: plan.into(),
                    state,
                    source: "Pi auth.json".into(),
                    expires_at,
                });
            }
        }
    }
    if found.is_empty() {
        report.missing.push(Kind::Pi.id());
    } else {
        report.subscriptions.extend(found);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, LocalRoots) {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let roots = LocalRoots {
            claude_config_dir: None,
            home: Some(home.clone()),
            codex_home: Some(home.join(".codex")),
            opencode: OpencodePaths {
                auth_content: None,
                config_content: None,
                config: None,
                config_roots: vec![home.join(".config/opencode")],
                data_dir: Some(home.join(".local/share/opencode")),
                legacy_auth: Some(home.join("Library/Application Support/opencode/auth.json")),
            },
            devin_candidates: vec![home.join(".local/share/devin/credentials.toml")],
            pi_dir: Some(home.join(".pi/agent")),
        };
        (dir, roots)
    }

    fn write(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, content).unwrap();
    }

    fn codex_auth(claims: Value) -> String {
        use base64::Engine as _;
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(serde_json::to_vec(&claims).unwrap());
        serde_json::json!({
            "auth_mode": "chatgpt",
            "tokens": { "id_token": format!("header.{payload}.signature") }
        })
        .to_string()
    }

    #[test]
    fn detects_claude_codex_opencode_go_and_never_reads_network() {
        let (_dir, mut roots) = fixture();
        let home = roots.home.clone().unwrap();
        let now = 1_798_738_000_000_i64;
        write(
            &home.join(".claude.json"),
            &serde_json::json!({
                "oauthAccount": {
                    "organizationType": "claude_pro",
                    "emailAddress": "ada@example.com"
                }
            })
            .to_string(),
        );
        write(
            &home.join(".claude/.credentials.json"),
            &serde_json::json!({
                "claudeAiOauth": {
                    "accessToken": "secret",
                    "refreshToken": "secret",
                    "expiresAt": now + 60_000,
                    "subscriptionType": "pro"
                }
            })
            .to_string(),
        );
        write(
            &home.join(".codex/auth.json"),
            &codex_auth(serde_json::json!({
                "exp": (now / 1000) - 10,
                "https://api.openai.com/auth": { "chatgpt_plan_type": "plus" }
            })),
        );
        roots.opencode.config_roots = vec![];
        write(
            &home.join(".local/share/opencode/auth.json"),
            &serde_json::json!({ "opencode-go": { "key": "secret-key" } }).to_string(),
        );
        write(
            &home.join(".local/share/devin/credentials.toml"),
            "devin_api_key = \"secret-key\"\n",
        );

        let report = detect(&roots, now);
        let by = |id: &str| {
            report
                .subscriptions
                .iter()
                .find(|row| row.provider == id)
                .unwrap_or_else(|| panic!("missing {id}: {:?}", report.subscriptions))
        };
        let claude = by("claude");
        assert_eq!(claude.plan, "Claude Pro");
        assert_eq!(claude.state, SubscriptionState::SignedIn);
        assert_eq!(claude.expires_at, Some(now + 60_000));
        let codex = by("codex");
        assert_eq!(codex.plan, "ChatGPT Plus");
        assert_eq!(codex.state, SubscriptionState::Expired);
        let opencode = by("opencode-go");
        assert_eq!(opencode.plan, "OpenCode Go");
        assert_eq!(opencode.state, SubscriptionState::KeyPresent);
        assert_eq!(opencode.source, "OpenCode auth file");
        let devin = by("devin");
        assert_eq!(devin.state, SubscriptionState::KeyPresent);
        // No token ever leaks into the report fields.
        let rendered = format!("{:?}", report);
        assert!(!rendered.contains("secret"));
    }

    #[test]
    fn honours_claude_config_dir_opencode_precedence_and_pi_entries() {
        let (dir, mut roots) = fixture();
        let custom = dir.path().join("claude-profile");
        roots.claude_config_dir = Some(custom.clone());
        let now = 1_000_000_i64;
        write(
            &custom.join(".claude.json"),
            &serde_json::json!({ "oauthAccount": { "organizationType": "claude_max" } })
                .to_string(),
        );
        write(
            &custom.join(".credentials.json"),
            &serde_json::json!({
                "claudeAiOauth": { "accessToken": "x", "expiresAt": now - 1, "subscriptionType": "max" }
            })
            .to_string(),
        );
        // Env blob is authoritative when it parses, even without opencode-go.
        roots.opencode.auth_content = Some(r#"{"anthropic":{"type":"oauth"}}"#.into());
        write(
            &dir.path().join("data/auth.json"),
            &serde_json::json!({ "opencode-go": { "key": "ignored" } }).to_string(),
        );
        roots.opencode.data_dir = Some(dir.path().join("data"));
        let pi = roots.pi_dir.clone().unwrap();
        write(
            &pi.join("auth.json"),
            &serde_json::json!({
                "anthropic": { "type": "oauth", "access": "x", "expires": now + 5_000 },
                "openai-codex": { "type": "api_key", "key": "k" }
            })
            .to_string(),
        );

        let report = detect(&roots, now);
        let claude = report
            .subscriptions
            .iter()
            .find(|row| row.provider == "claude")
            .unwrap();
        assert_eq!(claude.plan, "Claude Max");
        assert_eq!(claude.state, SubscriptionState::Expired);
        assert!(report.missing.contains(&"opencode-go"));
        assert!(!report
            .subscriptions
            .iter()
            .any(|row| row.provider == "opencode-go"));
        let pi_oauth = report
            .subscriptions
            .iter()
            .find(|row| row.provider == "pi:anthropic")
            .unwrap();
        assert_eq!(pi_oauth.state, SubscriptionState::SignedIn);
        let pi_key = report
            .subscriptions
            .iter()
            .find(|row| row.provider == "pi:openai-codex")
            .unwrap();
        assert_eq!(pi_key.state, SubscriptionState::KeyPresent);
        assert!(!report.missing.contains(&"pi"));
    }

    #[test]
    fn empty_fixture_reports_nothing_detected() {
        let (_dir, roots) = fixture();
        let report = detect(&roots, 1_000_000);
        assert!(!report.has_any());
        assert!(report.missing.contains(&"claude"));
        assert!(report.missing.contains(&"codex"));
        assert!(report.missing.contains(&"opencode-go"));
        assert!(report.missing.contains(&"pi"));
    }

    #[test]
    fn file_signature_tracks_mtime_and_size_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("auth.json");
        write(&path, "{}");
        let roots = LocalRoots {
            claude_config_dir: None,
            home: None,
            codex_home: None,
            opencode: OpencodePaths {
                data_dir: Some(dir.path().to_path_buf()),
                ..Default::default()
            },
            devin_candidates: vec![],
            pi_dir: None,
        };
        let before = roots_signature(&roots);
        write(&path, "{\"opencode-go\":{\"key\":\"k\"}}");
        assert!(local_files_changed(&before));
        let after = roots_signature(&roots);
        assert!(!local_files_changed(&after));
    }
}
