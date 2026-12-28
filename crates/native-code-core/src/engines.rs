//! User-defined agent engines: ACP servers and OpenAI-compatible endpoints.
//!
//! Configuration lives in a versioned `<data>/engines.json`. Secrets are never
//! accepted literally: API keys and secret-looking environment values must be
//! `vault:<entry>` references resolved through the encrypted Vault at launch.
use crate::provider::Kind;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashSet},
    io::Read,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    thread,
    time::{Duration, SystemTime},
};
use zeroize::Zeroizing;

pub const FILE_NAME: &str = "engines.json";
pub const FORMAT_VERSION: u32 = 1;
pub const HARNESS_PREFIX: &str = "custom:";
const MAX_FILE_BYTES: u64 = 512 * 1024;
const MAX_HTTP_BYTES: u64 = 2 * 1024 * 1024;
const MAX_ERROR_BODY: u64 = 8 * 1024;
pub const LOCAL_PROBE_TIMEOUT: Duration = Duration::from_millis(450);
pub const OPENAI_CATALOG_TIMEOUT: Duration = Duration::from_secs(12);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EngineType {
    #[default]
    Acp,
    OpenAi,
}

impl EngineType {
    pub fn id(self) -> &'static str {
        match self {
            Self::Acp => "acp",
            Self::OpenAi => "openai",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Acp => "ACP",
            Self::OpenAi => "OpenAI-compatible",
        }
    }
}

/// One configured engine. ACP uses `command`/`args`/`env`; OpenAI-compatible
/// uses `base_url`/`model`/`api_key` (a `vault:<entry>` reference) and optional
/// HTTP `headers` (plain values for non-secret headers, `vault:<entry>` for
/// secret-bearing ones).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Engine {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: EngineType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(rename = "api_key", default, skip_serializing_if = "Option::is_none")]
    pub api_key_ref: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EngineFile {
    version: u32,
    #[serde(default)]
    engines: Vec<Engine>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalServer {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub models: Vec<String>,
}

static ROOT: OnceLock<PathBuf> = OnceLock::new();
type EngineCache = Option<(PathBuf, Option<SystemTime>, Vec<Engine>)>;
static CACHE: OnceLock<Mutex<EngineCache>> = OnceLock::new();

fn cache() -> &'static Mutex<EngineCache> {
    CACHE.get_or_init(|| Mutex::new(None))
}

fn modified_at(root: &Path) -> Option<SystemTime> {
    std::fs::metadata(store_path(root))
        .ok()
        .and_then(|metadata| metadata.modified().ok())
}

fn load_cached(root: &Path) -> Result<Vec<Engine>, String> {
    let modified = modified_at(root);
    if let Ok(guard) = cache().lock() {
        if let Some((cached_root, cached_modified, engines)) = guard.as_ref() {
            if cached_root == root && *cached_modified == modified {
                return Ok(engines.clone());
            }
        }
    }
    let engines = load_at(root)?;
    if let Ok(mut guard) = cache().lock() {
        *guard = Some((root.to_path_buf(), modified, engines.clone()));
    }
    Ok(engines)
}

fn invalidate_cache(root: &Path) {
    if let Ok(mut guard) = cache().lock() {
        if guard
            .as_ref()
            .is_some_and(|(cached_root, ..)| cached_root == root)
        {
            *guard = None;
        }
    }
}

/// The app calls this once with its data directory (the database's parent).
pub fn initialize(root: impl Into<PathBuf>) {
    let _ = ROOT.set(root.into());
}

fn root() -> Option<PathBuf> {
    ROOT.get().cloned().or_else(|| {
        std::env::var_os("NATIVE_CODE_DATA_DIR")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    })
}

pub fn store_path(root: &Path) -> PathBuf {
    root.join(FILE_NAME)
}

pub fn harness_id(slug: &str) -> String {
    format!("{HARNESS_PREFIX}{slug}")
}

pub fn slug_from_harness(id: &str) -> Option<&str> {
    let slug = id.strip_prefix(HARNESS_PREFIX)?;
    validate_slug(slug).ok()?;
    Some(slug)
}

pub fn is_custom_harness(id: &str) -> bool {
    slug_from_harness(id).is_some()
}

/// Whether `id` is a built-in provider id or syntactically a custom harness.
pub fn provider_known(id: &str) -> bool {
    Kind::parse(id).is_some() || is_custom_harness(id)
}

/// Whether a harness accepts mid-turn steering. Custom ACP sessions use
/// `session/prompt`; OpenAI-compatible engines are single-request and queue.
pub fn can_steer_harness(id: &str) -> bool {
    if let Some(kind) = Kind::parse(id) {
        return kind.can_steer();
    }
    find(id).is_some_and(|engine| engine.kind == EngineType::Acp)
}

/// Display name for any harness id, resolving custom engines from disk.
pub fn harness_label(id: &str) -> String {
    if let Some(kind) = Kind::parse(id) {
        return kind.label().into();
    }
    if let Some(slug) = slug_from_harness(id) {
        if let Some(engine) = find(id) {
            return engine.name;
        }
        return format!("Custom ({slug})");
    }
    id.into()
}

pub fn validate_slug(slug: &str) -> Result<(), String> {
    if slug.is_empty() || slug.len() > 48 {
        return Err(
            "Engine id must be 1–48 characters (lowercase letters, digits, '.', '_' or '-')."
                .into(),
        );
    }
    let bytes = slug.as_bytes();
    if !bytes[0].is_ascii_lowercase() && !bytes[0].is_ascii_digit() {
        return Err("Engine id must start with a lowercase letter or digit.".into());
    }
    if !bytes.iter().all(|byte| {
        byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'_' | b'-')
    }) {
        return Err("Engine id may only use lowercase letters, digits, '.', '_' or '-'.".into());
    }
    if Kind::parse(slug).is_some() {
        return Err(format!(
            "Engine id \"{slug}\" is reserved by a built-in provider; choose another slug."
        ));
    }
    Ok(())
}

fn clean_text(value: &str, field: &str, max: usize) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("{field} is required."));
    }
    if value != value.trim() {
        return Err(format!("{field} cannot start or end with whitespace."));
    }
    if value.len() > max {
        return Err(format!("{field} is limited to {max} bytes."));
    }
    if value.chars().any(char::is_control) {
        return Err(format!(
            "{field} cannot contain control characters or line breaks."
        ));
    }
    Ok(())
}

fn clean_arg(value: &str) -> Result<(), String> {
    if value.len() > 1024 {
        return Err("Each argument is limited to 1024 bytes.".into());
    }
    if value.chars().any(char::is_control) {
        return Err("Arguments cannot contain control characters or line breaks.".into());
    }
    Ok(())
}

const MAX_HEADERS: usize = 32;
const MAX_HEADER_NAME: usize = 128;
const MAX_HEADER_VALUE: usize = 4096;

fn clean_header_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > MAX_HEADER_NAME {
        return Err("HTTP header names must be 1–128 characters.".into());
    }
    let token = |byte: u8| {
        byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'!' | b'#'
                    | b'$'
                    | b'%'
                    | b'&'
                    | b'\''
                    | b'*'
                    | b'+'
                    | b'-'
                    | b'.'
                    | b'^'
                    | b'_'
                    | b'`'
                    | b'|'
                    | b'~'
            )
    };
    if !name.bytes().all(token) {
        return Err(format!("Invalid HTTP header name \"{name}\"."));
    }
    Ok(())
}

fn reserved_header_name(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "host"
            | "content-length"
            | "content-type"
            | "accept"
            | "connection"
            | "transfer-encoding"
            | "upgrade"
            | "te"
            | "trailer"
            | "proxy-connection"
            | "expect"
    )
}

fn sensitive_header_name(name: &str) -> bool {
    sensitive_env_key(name) || name.to_ascii_uppercase().contains("COOKIE")
}

fn clean_header_value(name: &str, value: &str) -> Result<(), String> {
    if value.is_empty() {
        return Err(format!("HTTP header {name} cannot be empty."));
    }
    if value != value.trim() {
        return Err(format!(
            "HTTP header {name} cannot start or end with whitespace."
        ));
    }
    if value.len() > MAX_HEADER_VALUE {
        return Err(format!(
            "HTTP header {name} is limited to {MAX_HEADER_VALUE} bytes."
        ));
    }
    if value.chars().any(char::is_control) {
        return Err(format!(
            "HTTP header {name} cannot contain control characters or line breaks."
        ));
    }
    if value.starts_with("vault:") {
        return vault_reference(value)
            .map(|_| ())
            .map_err(|error| format!("HTTP header {name}: {error}"));
    }
    if sensitive_header_name(name) || secret_prefix(value) {
        return Err(format!(
            "HTTP header {name} looks like a secret. Use a Vault reference (vault:<entry>) instead of a literal secret."
        ));
    }
    Ok(())
}

/// Splits the Settings form's header text (`Name=value; Name2=value2`) into the
/// JSON `headers` map. Validation still runs through [`Engine::validate`].
pub fn parse_header_pairs(raw: &str) -> Result<BTreeMap<String, String>, String> {
    let mut headers = BTreeMap::new();
    let mut seen = HashSet::new();
    for entry in raw.split(';') {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let (name, value) = entry
            .split_once('=')
            .ok_or("Header entries must be Name=value pairs separated by ';'.")?;
        let name = name.trim();
        if !seen.insert(name.to_ascii_lowercase()) {
            return Err(format!("Duplicate HTTP header {name}."));
        }
        headers.insert(name.to_owned(), value.trim().to_owned());
    }
    Ok(headers)
}

/// Formats headers for the Settings form, preserving the `;`/`=` convention.
pub fn header_pairs_text(headers: &BTreeMap<String, String>) -> String {
    headers
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join("; ")
}

fn clean_env_key(key: &str) -> Result<(), String> {
    let mut chars = key.chars();
    let Some(first) = chars.next() else {
        return Err("Environment variable names cannot be empty.".into());
    };
    if !(first.is_ascii_alphabetic() || first == '_')
        || !chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        || key.len() > 64
    {
        return Err(format!(
            "Invalid environment variable name \"{key}\": use letters, digits and '_'."
        ));
    }
    Ok(())
}

fn clean_env_value(key: &str, value: &str) -> Result<(), String> {
    if value.len() > 4096 {
        return Err(format!(
            "Environment value for {key} is limited to 4096 bytes."
        ));
    }
    if value.chars().any(char::is_control) {
        return Err(format!(
            "Environment value for {key} cannot contain control characters."
        ));
    }
    if value.starts_with("vault:") {
        return vault_reference(value).map(|_| ());
    }
    if sensitive_env_key(key) || secret_prefix(value) {
        return Err(format!(
            "Environment value for {key} looks like a secret. Use a Vault reference (vault:<entry>) instead of a literal secret."
        ));
    }
    Ok(())
}

fn sensitive_env_key(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    [
        "KEY",
        "TOKEN",
        "SECRET",
        "PASSWORD",
        "PASSWD",
        "CREDENTIAL",
        "AUTH",
    ]
    .iter()
    .any(|marker| upper.contains(marker))
}

fn secret_prefix(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    [
        "sk-", "sk_", "pk-", "ghp_", "gho_", "ghu_", "ghs_", "ghr_", "glpat-", "xoxb-", "xoxp-",
        "xoxa-", "xoxr-", "akia", "aiza", "bearer ",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix))
        || (trimmed.starts_with("eyJ") && trimmed.matches('.').count() >= 2)
}

pub fn vault_reference(value: &str) -> Result<&str, String> {
    if value != value.trim() {
        return Err("Vault references cannot start or end with whitespace.".into());
    }
    let entry = value.strip_prefix("vault:").ok_or_else(|| {
        "API keys must be Vault references (vault:<entry>); literal secrets are not allowed."
            .to_string()
    })?;
    if entry.is_empty() || entry.len() > 120 || entry.chars().any(char::is_control) {
        return Err("Use a Vault reference like vault:<entry> (entry id or unique name).".into());
    }
    Ok(entry)
}

/// Splits the Settings form's argument text (space-separated, shell-style
/// quoting) into the JSON `args` array.
pub fn split_args(raw: &str) -> Result<Vec<String>, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    shlex::split(raw).ok_or_else(|| "Invalid argument quoting.".to_string())
}

pub fn validate_base_url(value: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err("Base URL is required.".into());
    }
    if value != value.trim() {
        return Err("Base URL cannot start or end with whitespace.".into());
    }
    if value.len() > 2048 {
        return Err("Base URL is limited to 2048 bytes.".into());
    }
    let url = url::Url::parse(value)
        .map_err(|_| "Base URL must be a valid http:// or https:// URL.".to_string())?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("Base URL must use http:// or https://.".into());
    }
    if url.host_str().is_none() {
        return Err("Base URL needs a host (for example http://127.0.0.1:11434/v1).".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(
            "Do not put credentials in the base URL; use a Vault api_key reference.".into(),
        );
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err("Base URL cannot include a query string or fragment.".into());
    }
    let path = url.path().trim_end_matches('/');
    if path.ends_with("/chat/completions") || path.ends_with("/models") {
        return Err("Use the API root as base_url (for example http://127.0.0.1:1234/v1), not a full endpoint.".into());
    }
    Ok(())
}

impl Engine {
    pub fn harness(&self) -> String {
        harness_id(&self.id)
    }

    /// Strict config validation; never logs or echoes secret values.
    pub fn validate(&self) -> Result<(), String> {
        validate_slug(&self.id)?;
        clean_text(&self.name, "Name", 80)?;
        match self.kind {
            EngineType::Acp => {
                if self.base_url.is_some()
                    || self.model.is_some()
                    || self.api_key_ref.is_some()
                    || !self.headers.is_empty()
                {
                    return Err("ACP engines only use command, args and env; base_url/model/api_key/headers belong to OpenAI-compatible engines.".into());
                }
                let command = self
                    .command
                    .as_deref()
                    .ok_or("ACP engines need a command.")?;
                clean_text(command, "Command", 512)?;
                let path = Path::new(command);
                if (command.contains('/') || command.contains('\\')) && !path.is_absolute() {
                    return Err(
                        "Command must be a name resolved on PATH or an absolute path.".into(),
                    );
                }
                if path
                    .components()
                    .any(|component| component == std::path::Component::ParentDir)
                {
                    return Err("Command cannot contain '..' path components.".into());
                }
                if self.args.len() > 64 {
                    return Err("Use at most 64 arguments.".into());
                }
                for arg in &self.args {
                    clean_arg(arg)?;
                }
                if self.env.len() > 64 {
                    return Err("Use at most 64 environment variables.".into());
                }
                for (key, value) in &self.env {
                    clean_env_key(key)?;
                    clean_env_value(key, value)?;
                }
            }
            EngineType::OpenAi => {
                if self.command.is_some() || !self.args.is_empty() || !self.env.is_empty() {
                    return Err("OpenAI-compatible engines only use base_url, model, api_key and headers; command/args/env belong to ACP engines.".into());
                }
                if self.headers.len() > MAX_HEADERS {
                    return Err(format!("Use at most {MAX_HEADERS} HTTP headers."));
                }
                let mut seen = HashSet::new();
                for (name, value) in &self.headers {
                    clean_header_name(name)?;
                    clean_header_value(name, value)?;
                    if reserved_header_name(name) {
                        return Err(format!(
                            "HTTP header {name} is managed by the OpenAI-compatible transport."
                        ));
                    }
                    if name.eq_ignore_ascii_case("authorization") && self.api_key_ref.is_some() {
                        return Err(
                            "Use either api_key or an Authorization header, not both.".into()
                        );
                    }
                    if !seen.insert(name.to_ascii_lowercase()) {
                        return Err(format!("Duplicate HTTP header {name}."));
                    }
                }
                let base_url = self
                    .base_url
                    .as_deref()
                    .ok_or("OpenAI-compatible engines need a base_url.")?;
                validate_base_url(base_url)?;
                let model = self
                    .model
                    .as_deref()
                    .ok_or("OpenAI-compatible engines need a model.")?;
                clean_text(model, "Model", 200)?;
                if let Some(reference) = &self.api_key_ref {
                    vault_reference(reference)?;
                }
            }
        }
        Ok(())
    }

    /// Binary path for ACP engines, resolved like the built-in providers.
    pub fn resolve_binary(&self) -> Result<PathBuf, String> {
        if self.kind != EngineType::Acp {
            return Err(format!("Engine \"{}\" is not an ACP engine.", self.name));
        }
        let command = self
            .command
            .as_deref()
            .ok_or_else(|| format!("Engine \"{}\" has no command.", self.name))?;
        resolve_command(command).ok_or_else(|| {
            format!(
                "Engine \"{}\" command not found: {command}. Install it, add it to PATH, or use an absolute path.",
                self.name
            )
        })
    }

    pub fn is_available(&self) -> bool {
        match self.kind {
            EngineType::Acp => self.resolve_binary().is_ok(),
            EngineType::OpenAi => self.validate().is_ok(),
        }
    }

    pub fn endpoint(&self, path: &str) -> String {
        let base = self.base_url.as_deref().unwrap_or("").trim_end_matches('/');
        format!("{base}/{}", path.trim_start_matches('/'))
    }

    /// Resolves environment values: `vault:<entry>` references come from the
    /// running Vault service, plain configuration values pass through.
    pub fn resolved_env(&self) -> Result<Vec<(String, String)>, String> {
        self.resolve_env_with(|reference| {
            let service = crate::vault::global().ok_or_else(|| {
                "The Vault service is unavailable; restart Native Code before using Vault references."
                    .to_string()
            })?;
            resolve_vault_entry(&service, reference)
        })
    }

    /// Resolves custom HTTP headers at request time. `vault:<entry>` values come
    /// from the running Vault service; plain values pass through. Returned errors
    /// name the header and the Vault entry but never echo a secret value.
    pub fn resolved_headers(&self) -> Result<Vec<(String, Zeroizing<String>)>, String> {
        self.resolve_headers_with(|reference| {
            let service = crate::vault::global().ok_or_else(|| {
                "The Vault service is unavailable; restart Native Code before using Vault references."
                    .to_string()
            })?;
            resolve_vault_entry(&service, reference)
        })
    }

    fn resolve_headers_with(
        &self,
        resolve: impl Fn(&str) -> Result<Zeroizing<String>, String>,
    ) -> Result<Vec<(String, Zeroizing<String>)>, String> {
        let mut out = Vec::with_capacity(self.headers.len());
        for (name, value) in &self.headers {
            let resolved = if let Some(reference) = value.strip_prefix("vault:") {
                let secret =
                    resolve(reference).map_err(|error| format!("HTTP header {name}: {error}"))?;
                let trimmed = secret.trim();
                if trimmed.is_empty() {
                    return Err(format!(
                        "The Vault entry used by HTTP header {name} is empty."
                    ));
                }
                Zeroizing::new(trimmed.to_owned())
            } else {
                Zeroizing::new(value.clone())
            };
            out.push((name.clone(), resolved));
        }
        Ok(out)
    }

    fn resolve_env_with(
        &self,
        resolve: impl Fn(&str) -> Result<Zeroizing<String>, String>,
    ) -> Result<Vec<(String, String)>, String> {
        let mut out = Vec::with_capacity(self.env.len());
        for (key, value) in &self.env {
            let resolved = if let Some(reference) = value.strip_prefix("vault:") {
                let secret = resolve(reference)?;
                let trimmed = secret.trim();
                if trimmed.is_empty() {
                    return Err(format!(
                        "Vault entry used by environment variable {key} is empty."
                    ));
                }
                trimmed.to_owned()
            } else {
                value.clone()
            };
            out.push((key.clone(), resolved));
        }
        Ok(out)
    }

    /// Resolves the OpenAI-compatible API key from the Vault. Never returned in
    /// logs or errors.
    pub fn api_key(&self) -> Result<Option<Zeroizing<String>>, String> {
        let Some(value) = self.api_key_ref.as_deref() else {
            return Ok(None);
        };
        if self.kind != EngineType::OpenAi {
            return Err(format!("Engine \"{}\" does not use an API key.", self.name));
        }
        let reference = vault_reference(value)?;
        let service = crate::vault::global().ok_or_else(|| {
            "The Vault service is unavailable; restart Native Code before using Vault references."
                .to_string()
        })?;
        let secret = resolve_vault_entry(&service, reference)?;
        let trimmed = secret.trim();
        if trimmed.is_empty() {
            return Err("The Vault entry for this engine's API key is empty.".into());
        }
        Ok(Some(Zeroizing::new(trimmed.to_owned())))
    }

    /// Tests an engine: ACP initialize/session probe or OpenAI `/models`.
    pub fn test_connection(&self) -> Result<String, String> {
        self.validate()?;
        match self.kind {
            EngineType::Acp => {
                let result = crate::provider::probe_acp_engine(self)?;
                let models = crate::catalog::acp_models(self.transport_kind(), &result);
                Ok(match models.len() {
                    0 => "ACP handshake OK".into(),
                    1 => "Connected · 1 model".into(),
                    count => format!("Connected · {count} models"),
                })
            }
            EngineType::OpenAi => {
                let key = self.api_key()?;
                let headers = self.resolved_headers()?;
                let models = fetch_models_with_headers(
                    self.base_url.as_deref().unwrap_or(""),
                    key.as_deref().map(|value| value.as_str()),
                    &headers,
                    OPENAI_CATALOG_TIMEOUT,
                )?;
                let configured = self.model.as_deref().unwrap_or("");
                let count = models.iter().filter(|id| id.as_str() != configured).count()
                    + usize::from(!configured.is_empty());
                Ok(match count {
                    0 => "Connected (no models advertised)".into(),
                    1 => "Connected · 1 model".into(),
                    count => format!("Connected · {count} models"),
                })
            }
        }
    }

    /// The built-in transport kind used for generic ACP behavior.
    pub fn transport_kind(&self) -> Kind {
        Kind::Hermes
    }
}

/// Resolves a Vault reference by entry id first, then by a unique entry name.
fn resolve_vault_entry(
    service: &crate::vault::VaultService,
    reference: &str,
) -> Result<Zeroizing<String>, String> {
    if let Ok(secret) = service.peek(reference) {
        return Ok(secret);
    }
    let found = service.list(Some(reference), None, None)?;
    let matches: Vec<_> = found
        .into_iter()
        .filter(|row| row.name == reference)
        .collect();
    match matches.as_slice() {
        [one] => service.peek(&one.id),
        [] => Err(format!("Vault entry not found: {reference}")),
        _ => Err(format!(
            "More than one Vault entry is named {reference}; use its id"
        )),
    }
}

fn executable(path: &Path) -> bool {
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        metadata.is_file()
    }
}

fn command_candidates(command: &str) -> Vec<PathBuf> {
    let path = Path::new(command);
    if path.is_absolute() || command.contains('/') || command.contains('\\') {
        return vec![path.to_path_buf()];
    }
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&std::ffi::OsString::from(
        crate::scm::shell::gui_search_path(),
    ))
    .filter(|dir| !dir.as_os_str().is_empty())
    .collect();
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        let home = PathBuf::from(home);
        for dir in [".local/bin", ".cargo/bin", ".bun/bin", ".npm-global/bin"] {
            dirs.push(home.join(dir));
        }
        #[cfg(windows)]
        dirs.push(home.join("AppData/Roaming/npm"));
    }
    for dir in [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/usr/bin",
        "/snap/bin",
    ] {
        dirs.push(PathBuf::from(dir));
    }
    let mut candidates = Vec::new();
    for dir in dirs {
        let direct = dir.join(command);
        if command.ends_with(".exe") || command.ends_with(".cmd") || command.ends_with(".bat") {
            candidates.push(direct);
            continue;
        }
        #[cfg(windows)]
        {
            candidates.push(direct.clone());
            for extension in ["exe", "cmd", "bat", "com"] {
                candidates.push(direct.with_extension(extension));
            }
        }
        #[cfg(not(windows))]
        candidates.push(direct);
    }
    candidates
}

/// Resolves a configured command: absolute/path-like commands must exist;
/// bare names are searched in PATH and the usual user install directories.
pub fn resolve_command(command: &str) -> Option<PathBuf> {
    let path = Path::new(command);
    if (path.is_absolute() || command.contains('/') || command.contains('\\'))
        && !path.is_absolute()
    {
        return None;
    }
    command_candidates(command)
        .into_iter()
        .find(|candidate| executable(candidate))
}

fn validate_collection(engines: &[Engine]) -> Result<(), String> {
    let mut seen = HashSet::new();
    for engine in engines {
        engine
            .validate()
            .map_err(|error| format!("Engine \"{}\": {error}", engine.id))?;
        if !seen.insert(engine.id.as_str()) {
            return Err(format!("Duplicate engine id \"{}\".", engine.id));
        }
    }
    Ok(())
}

/// Loads and validates `<root>/engines.json`; a missing file is an empty list.
pub fn load_at(root: &Path) -> Result<Vec<Engine>, String> {
    let path = store_path(root);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("Cannot read {}: {error}", path.display())),
    };
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(format!(
            "{} is larger than {} KiB; refusing to load it.",
            path.display(),
            MAX_FILE_BYTES / 1024
        ));
    }
    let text =
        String::from_utf8(bytes).map_err(|_| format!("{} is not valid UTF-8.", path.display()))?;
    let text = text.trim_start_matches('\u{feff}');
    let file: EngineFile = serde_json::from_str(text)
        .map_err(|error| format!("Invalid {}: {error}", path.display()))?;
    if file.version != FORMAT_VERSION {
        return Err(format!(
            "{} uses unsupported version {}; this build supports version {FORMAT_VERSION}.",
            path.display(),
            file.version
        ));
    }
    validate_collection(&file.engines)
        .map_err(|error| format!("Invalid {}: {error}", path.display()))?;
    Ok(file.engines)
}

/// Atomically writes the versioned engine list. Validation runs first so an
/// invalid or secret-bearing configuration can never reach disk.
pub fn save_at(root: &Path, engines: &[Engine]) -> Result<(), String> {
    validate_collection(engines)?;
    std::fs::create_dir_all(root)
        .map_err(|error| format!("Cannot create {}: {error}", root.display()))?;
    let payload = EngineFile {
        version: FORMAT_VERSION,
        engines: engines.to_vec(),
    };
    let text = serde_json::to_vec_pretty(&payload).map_err(|error| error.to_string())?;
    let path = store_path(root);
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
        use std::io::Write;
        file.write_all(&text)
            .map_err(|error| format!("Cannot write {}: {error}", temporary.display()))?;
        file.sync_all()
            .map_err(|error| format!("Cannot sync {}: {error}", temporary.display()))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&temporary, &path)
        .map_err(|error| format!("Cannot replace {}: {error}", path.display()))?;
    invalidate_cache(root);
    Ok(())
}

/// Loads the global engine list; missing/uninitialized data directory is empty.
pub fn catalog() -> Result<Vec<Engine>, String> {
    match root() {
        Some(root) => load_cached(&root),
        None => Ok(Vec::new()),
    }
}

pub fn list() -> Vec<Engine> {
    catalog().unwrap_or_default()
}

pub fn save(engines: &[Engine]) -> Result<(), String> {
    let root = root().ok_or_else(|| {
        "The engines folder is unavailable. Restart Native Code from its data directory."
            .to_string()
    })?;
    save_at(&root, engines)
}

pub fn find(harness: &str) -> Option<Engine> {
    let slug = slug_from_harness(harness)?;
    list().into_iter().find(|engine| engine.id == slug)
}

/// Finds an engine by harness id and surfaces a corrupt file instead of hiding it.
pub fn find_checked(harness: &str) -> Result<Engine, String> {
    let slug = slug_from_harness(harness).ok_or_else(|| format!("Unknown provider: {harness}"))?;
    let engines = catalog().map_err(|error| format!("Cannot read custom engines: {error}"))?;
    engines
        .into_iter()
        .find(|engine| engine.id == slug)
        .ok_or_else(|| {
            format!(
            "Unknown custom engine \"{harness}\". Add it in Settings → Providers → Custom engines."
        )
        })
}

/// Parses the OpenAI `/models` response body into model ids (deduplicated).
pub fn parse_models_body(bytes: &[u8]) -> Result<Vec<String>, String> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|error| format!("Invalid /models response: {error}"))?;
    let rows = value["data"]
        .as_array()
        .or_else(|| value.as_array())
        .ok_or("The server did not return an OpenAI model list (data[]).")?;
    let mut seen = HashSet::new();
    let mut models = Vec::new();
    for row in rows {
        let id = row
            .as_str()
            .or_else(|| row["id"].as_str())
            .map(str::trim)
            .filter(|id| !id.is_empty());
        if let Some(id) = id {
            if seen.insert(id.to_owned()) {
                models.push(id.to_owned());
            }
        }
    }
    Ok(models)
}

fn read_bounded(response: ureq::Response, limit: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Cannot read HTTP response: {error}"))?;
    if bytes.len() as u64 > limit {
        return Err("HTTP response exceeded its limit.".into());
    }
    Ok(bytes)
}

fn http_error(url: &str, status: u16, body: &[u8]) -> String {
    let text = String::from_utf8_lossy(body);
    let message = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|value| {
            value["error"]["message"]
                .as_str()
                .or_else(|| value["error"].as_str())
                .map(str::to_owned)
        })
        .filter(|message| !message.trim().is_empty())
        .or_else(|| {
            text.lines()
                .next()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
        });
    match message {
        Some(message) => format!("HTTP {status} from {url}: {message}"),
        None => format!("HTTP {status} from {url}"),
    }
}

fn http_agent(timeout: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(timeout)
        .timeout_read(timeout)
        .timeout_write(timeout)
        .timeout(timeout)
        .redirects(0)
        .build()
}

/// Fetches `/models` from an OpenAI-compatible API. Keys stay in the
/// Authorization header and never appear in returned errors.
pub fn fetch_models(
    base_url: &str,
    api_key: Option<&str>,
    timeout: Duration,
) -> Result<Vec<String>, String> {
    fetch_models_with_headers(base_url, api_key, &[], timeout)
}

/// Same as [`fetch_models`], adding already-resolved custom HTTP headers.
pub fn fetch_models_with_headers(
    base_url: &str,
    api_key: Option<&str>,
    headers: &[(String, Zeroizing<String>)],
    timeout: Duration,
) -> Result<Vec<String>, String> {
    validate_base_url(base_url)?;
    let url = format!("{}/models", base_url.trim_end_matches('/'));
    let agent = http_agent(timeout);
    let mut request = agent.get(&url).set("Accept", "application/json");
    if let Some(key) = api_key.filter(|key| !key.trim().is_empty()) {
        request = request.set("Authorization", &format!("Bearer {}", key.trim()));
    }
    for (name, value) in headers {
        request = request.set(name, value.as_str());
    }
    let response = match request.call() {
        Ok(response) => response,
        Err(ureq::Error::Status(status, response)) => {
            let body = read_bounded(response, MAX_ERROR_BODY).unwrap_or_default();
            return Err(http_error(&url, status, &body));
        }
        Err(ureq::Error::Transport(error)) => {
            return Err(format!(
                "Cannot reach {base_url}: {}",
                error.message().unwrap_or("connection failed")
            ));
        }
    };
    let bytes = read_bounded(response, MAX_HTTP_BYTES)?;
    parse_models_body(&bytes)
}

fn ollama_tags(base_url: &str, timeout: Duration) -> Result<Vec<String>, String> {
    let url = format!(
        "{}/api/tags",
        base_url.trim_end_matches('/').trim_end_matches("/v1")
    );
    let response = http_agent(timeout)
        .get(&url)
        .set("Accept", "application/json")
        .call()
        .map_err(|_| "Not an Ollama server".to_string())?;
    let bytes = read_bounded(response, MAX_HTTP_BYTES)?;
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("Invalid Ollama /api/tags response: {error}"))?;
    Ok(value["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| row["name"].as_str().map(str::to_owned))
        .collect())
}

/// Known local OpenAI-compatible servers (id, label, base URL).
pub fn local_endpoints() -> [(&'static str, &'static str, &'static str); 2] {
    [
        ("ollama", "Ollama", "http://127.0.0.1:11434/v1"),
        ("lm-studio", "LM Studio", "http://127.0.0.1:1234/v1"),
    ]
}

/// Probes one endpoint with a short timeout; returns the advertised models.
pub fn probe_local(id: &str, name: &str, base_url: &str, timeout: Duration) -> Option<LocalServer> {
    let models = match fetch_models(base_url, None, timeout) {
        Ok(models) => models,
        Err(_) if id == "ollama" => ollama_tags(base_url, timeout).ok()?,
        Err(_) => return None,
    };
    Some(LocalServer {
        id: id.into(),
        name: name.into(),
        base_url: base_url.into(),
        models,
    })
}

/// Scans known local ports concurrently with short timeouts. Never blocks on
/// one server; safe to call from a background worker.
pub fn detect_local(timeout: Duration) -> Vec<LocalServer> {
    let handles: Vec<_> = local_endpoints()
        .into_iter()
        .map(|(id, name, base_url)| thread::spawn(move || probe_local(id, name, base_url, timeout)))
        .collect();
    handles
        .into_iter()
        .filter_map(|handle| handle.join().ok().flatten())
        .collect()
}

/// Picks a unique engine slug for a newly detected local server.
pub fn unique_slug(base: &str, existing: &[Engine]) -> String {
    if !existing.iter().any(|engine| engine.id == base) {
        return base.into();
    }
    for index in 2..1000 {
        let candidate = format!("{base}-{index}");
        if !existing.iter().any(|engine| engine.id == candidate) {
            return candidate;
        }
    }
    format!("{base}-local")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use std::net::TcpListener;

    fn acp(env: &[(&str, &str)]) -> Engine {
        Engine {
            id: "vibe-local".into(),
            name: "Vibe local".into(),
            kind: EngineType::Acp,
            command: Some("vibe-acp".into()),
            args: vec!["--stdio".into()],
            env: env
                .iter()
                .map(|(key, value)| ((*key).into(), (*value).into()))
                .collect(),
            base_url: None,
            model: None,
            api_key_ref: None,
            headers: BTreeMap::new(),
        }
    }

    fn openai() -> Engine {
        Engine {
            id: "local-llm".into(),
            name: "Local LLM".into(),
            kind: EngineType::OpenAi,
            command: None,
            args: Vec::new(),
            env: BTreeMap::new(),
            base_url: Some("http://127.0.0.1:1234/v1".into()),
            model: Some("qwen2.5-coder".into()),
            api_key_ref: Some("vault:local-llm".into()),
            headers: BTreeMap::new(),
        }
    }

    #[test]
    fn validation_accepts_well_formed_engines_and_rejects_literal_secrets() {
        acp(&[("MISTRAL_HOME", "/tmp/vibe")]).validate().unwrap();
        openai().validate().unwrap();

        let mut bad = openai();
        bad.api_key_ref = Some("sk-literal-secret".into());
        assert!(bad.validate().unwrap_err().contains("vault:"));

        let mut bad = acp(&[]);
        bad.env
            .insert("MISTRAL_API_KEY".into(), "plain-secret".into());
        assert!(bad.validate().unwrap_err().contains("vault:"));

        let mut bad = acp(&[]);
        bad.env.insert("DEBUG".into(), "sk-1234567890".into());
        assert!(bad.validate().unwrap_err().contains("vault:"));

        let mut bad = acp(&[]);
        bad.env
            .insert("MISTRAL_API_KEY".into(), "vault:vibe-key".into());
        bad.validate().unwrap();
    }

    #[test]
    fn headers_accept_compat_payloads_and_reject_literal_secrets() {
        let mut engine = openai();
        engine.api_key_ref = None;
        engine
            .headers
            .insert("X-CE-Free-Only".into(), "true".into());
        engine
            .headers
            .insert("X-CE-Pin-Offer".into(), "offer-42".into());
        engine
            .headers
            .insert("X-Gateway-Key".into(), "vault:gateway-key".into());
        engine.validate().unwrap();

        let mut bad = openai();
        bad.api_key_ref = None;
        bad.headers
            .insert("X-Gateway-Key".into(), "plain-secret".into());
        let error = bad.validate().unwrap_err();
        assert!(error.contains("vault:"));
        assert!(!error.contains("plain-secret"));

        let mut bad = openai();
        bad.api_key_ref = None;
        bad.headers.insert("X-Trace".into(), "sk-literal".into());
        let error = bad.validate().unwrap_err();
        assert!(error.contains("vault:"));
        assert!(!error.contains("sk-literal"));

        let mut bad = openai();
        bad.api_key_ref = None;
        bad.headers.insert("X-Bad".into(), "line\r\nbreak".into());
        assert!(bad.validate().is_err());

        let mut bad = openai();
        bad.api_key_ref = None;
        bad.headers.insert("Bad Header".into(), "value".into());
        assert!(bad.validate().is_err());

        let mut bad = openai();
        bad.headers.insert("X-API-Key".into(), "vault:x".into());
        assert!(bad.validate().is_ok());
        bad.headers.insert("Authorization".into(), "vault:x".into());
        assert!(bad.validate().unwrap_err().contains("api_key"));

        let mut bad = openai();
        bad.api_key_ref = None;
        bad.headers
            .insert("Content-Type".into(), "text/plain".into());
        assert!(bad.validate().unwrap_err().contains("managed"));

        let mut bad = acp(&[]);
        bad.headers.insert("X-CE-Free-Only".into(), "true".into());
        assert!(bad.validate().unwrap_err().contains("OpenAI-compatible"));

        let mut duplicate = openai();
        duplicate.api_key_ref = None;
        duplicate.headers.insert("X-Trace".into(), "a".into());
        duplicate.headers.insert("x-trace".into(), "b".into());
        assert!(duplicate.validate().unwrap_err().contains("Duplicate"));
    }

    #[test]
    fn headers_serialize_compatibly_and_parse_from_form_text() {
        let mut engine = openai();
        engine.api_key_ref = None;
        engine
            .headers
            .insert("X-CE-Free-Only".into(), "true".into());
        engine
            .headers
            .insert("X-Gateway-Key".into(), "vault:gateway-key".into());
        let raw = serde_json::to_value(&engine).unwrap();
        assert_eq!(raw["headers"]["X-CE-Free-Only"], "true");
        assert_eq!(raw["headers"]["X-Gateway-Key"], "vault:gateway-key");
        let round_trip: Engine = serde_json::from_value(raw).unwrap();
        assert_eq!(round_trip, engine);

        let parsed =
            parse_header_pairs("X-CE-Free-Only=true; X-CE-Pin-Offer=offer-42; X-Key=vault:secret")
                .unwrap();
        assert_eq!(parsed["X-CE-Free-Only"], "true");
        assert_eq!(parsed["X-CE-Pin-Offer"], "offer-42");
        assert_eq!(parsed["X-Key"], "vault:secret");
        assert_eq!(
            header_pairs_text(&parsed),
            "X-CE-Free-Only=true; X-CE-Pin-Offer=offer-42; X-Key=vault:secret"
        );
        assert!(parse_header_pairs("missing-separator").is_err());
        assert!(parse_header_pairs("X-Trace=one; X-Trace=two")
            .unwrap_err()
            .contains("Duplicate HTTP header X-Trace"));
        assert!(parse_header_pairs("X-Trace=one; x-trace=two").is_err());

        // Files written before headers existed keep loading without the field.
        let old: Engine = serde_json::from_str(
            r#"{"id":"old","name":"Old","type":"openai","base_url":"http://127.0.0.1:1234/v1","model":"m"}"#,
        )
        .unwrap();
        assert!(old.headers.is_empty());
        assert!(serde_json::to_value(&old).unwrap().get("headers").is_none());
    }

    #[test]
    fn resolved_headers_use_vault_without_echoing_values_in_errors() {
        let mut engine = openai();
        engine.api_key_ref = None;
        engine
            .headers
            .insert("X-CE-Free-Only".into(), "true".into());
        engine
            .headers
            .insert("X-Gateway-Key".into(), "vault:gateway-key".into());
        let resolved = engine
            .resolve_headers_with(|reference| Ok(Zeroizing::new(format!("secret-{reference}"))))
            .unwrap();
        let map: BTreeMap<_, _> = resolved
            .into_iter()
            .map(|(name, value)| (name, value.as_str().to_owned()))
            .collect();
        assert_eq!(map["X-CE-Free-Only"], "true");
        assert_eq!(map["X-Gateway-Key"], "secret-gateway-key");

        let error = engine
            .resolve_headers_with(|_| Err("Vault entry not found: gateway-key".into()))
            .unwrap_err();
        assert!(error.contains("Vault entry not found: gateway-key"));
        assert!(error.contains("X-Gateway-Key"));
        assert!(!error.contains("secret-"));

        let mut empty = engine.clone();
        empty
            .headers
            .insert("X-Gateway-Key".into(), "vault:empty".into());
        let error = empty
            .resolve_headers_with(|_| Ok(Zeroizing::new("   ".into())))
            .unwrap_err();
        assert!(error.contains("empty"));
        assert!(!error.contains("   "));
    }

    #[test]
    fn validation_rejects_reserved_slugs_cross_fields_and_unsafe_urls() {
        for slug in ["", "Vibe", "1 bad", "codex", "-vibe", "a/b"] {
            let mut engine = acp(&[]);
            engine.id = slug.into();
            assert!(engine.validate().is_err(), "slug {slug:?}");
        }
        let mut engine = acp(&[]);
        engine.base_url = Some("http://127.0.0.1:11434/v1".into());
        assert!(engine.validate().unwrap_err().contains("OpenAI-compatible"));

        let mut engine = openai();
        engine.command = Some("vibe-acp".into());
        assert!(engine.validate().unwrap_err().contains("ACP engines"));

        for url in [
            "ftp://127.0.0.1/v1",
            "http://user:pass@127.0.0.1/v1",
            "http://127.0.0.1:1234/v1?token=x",
            "http://127.0.0.1:1234/v1/models",
            "http://127.0.0.1:1234/v1/chat/completions",
        ] {
            let mut engine = openai();
            engine.base_url = Some(url.into());
            assert!(engine.validate().is_err(), "url {url}");
        }

        let mut engine = acp(&[]);
        engine.command = Some("./relative/vibe".into());
        assert!(engine.validate().is_err());
    }

    #[test]
    fn file_is_versioned_strict_and_round_trips_atomically() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load_at(dir.path()).unwrap().is_empty());
        let engines = vec![acp(&[]), openai()];
        save_at(dir.path(), &engines).unwrap();
        assert_eq!(load_at(dir.path()).unwrap(), engines);
        let raw: Value =
            serde_json::from_slice(&std::fs::read(store_path(dir.path())).unwrap()).unwrap();
        assert_eq!(raw["version"], 1);
        assert_eq!(raw["engines"][0]["id"], "vibe-local");
        assert_eq!(raw["engines"][1]["api_key"], "vault:local-llm");

        let mut duplicate = engines.clone();
        duplicate.push(acp(&[]));
        assert!(save_at(dir.path(), &duplicate).is_err());

        std::fs::write(store_path(dir.path()), r#"{"version":2,"engines":[]}"#).unwrap();
        assert!(load_at(dir.path()).unwrap_err().contains("version 2"));

        std::fs::write(
            store_path(dir.path()),
            r#"{"version":1,"engines":[{"id":"x","name":"X","type":"acp","command":"x","unknown":1}]}"#,
        )
        .unwrap();
        assert!(load_at(dir.path()).unwrap_err().contains("unknown field"));

        // Failed saves never replace the previous valid file.
        save_at(dir.path(), &engines).unwrap();
        let before = std::fs::read(store_path(dir.path())).unwrap();
        assert!(save_at(dir.path(), &[openai(), openai()]).is_err());
        assert_eq!(std::fs::read(store_path(dir.path())).unwrap(), before);
    }

    #[test]
    fn env_vault_references_resolve_without_writing_secrets_to_errors() {
        let engine = acp(&[
            ("MISTRAL_API_KEY", "vault:vibe-key"),
            ("VIBE_HOME", "/tmp/vibe"),
        ]);
        let resolved = engine
            .resolve_env_with(|reference| Ok(Zeroizing::new(format!("secret-{reference}"))))
            .unwrap();
        let map: BTreeMap<_, _> = resolved.into_iter().collect();
        assert_eq!(map["MISTRAL_API_KEY"], "secret-vibe-key");
        assert_eq!(map["VIBE_HOME"], "/tmp/vibe");

        let error = engine
            .resolve_env_with(|_| Err("Vault entry not found: vibe-key".into()))
            .unwrap_err();
        assert!(error.contains("Vault entry not found"));
        assert!(!error.contains("secret-"));
    }

    #[test]
    fn command_resolution_accepts_absolute_files_and_rejects_unknown_names() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("fixture-engine");
        std::fs::write(&file, "fixture").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let mut engine = acp(&[]);
        engine.command = Some(file.to_string_lossy().into_owned());
        assert_eq!(engine.resolve_binary().unwrap(), file);

        let mut engine = acp(&[]);
        engine.command = Some("definitely-not-a-real-engine-command-xyz".into());
        assert!(engine.resolve_binary().is_err());
    }

    #[test]
    fn local_probe_reads_openai_models_and_ollama_tags_without_external_network() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buffer = [0u8; 2048];
                let _ = stream.read(&mut buffer);
                let body = r#"{"object":"list","data":[{"id":"qwen2.5-coder"},{"id":"llama3"},{"id":"qwen2.5-coder"}]}"#;
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
            }
        });
        let base = format!("http://{addr}/v1");
        let models = fetch_models(&base, None, Duration::from_secs(2)).unwrap();
        assert_eq!(models, vec!["qwen2.5-coder", "llama3"]);
        let detected =
            probe_local("lm-studio", "LM Studio", &base, Duration::from_secs(2)).unwrap();
        assert_eq!(detected.models, models);
        server.join().unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 2048];
            let _ = stream.read(&mut buffer);
            let body = r#"{"models":[{"name":"llama3:latest"}]}"#;
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
        });
        let base = format!("http://{addr}/v1");
        let tags = ollama_tags(&base, Duration::from_secs(2)).unwrap();
        assert_eq!(tags, vec!["llama3:latest"]);
        server.join().unwrap();

        // A closed port fails fast instead of hanging.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        assert!(fetch_models(
            &format!("http://{addr}/v1"),
            None,
            Duration::from_millis(300)
        )
        .is_err());
    }

    #[test]
    fn model_body_parsing_is_bounded_and_never_echoes_authorization_headers() {
        assert_eq!(
            parse_models_body(br#"{"data":[{"id":"a"},{"id":"b"}]}"#).unwrap(),
            vec!["a", "b"]
        );
        assert!(parse_models_body(b"not json")
            .unwrap_err()
            .contains("Invalid"));
    }

    #[test]
    fn harness_helpers_recognize_custom_ids_and_pick_unique_local_slugs() {
        assert_eq!(harness_id("ollama"), "custom:ollama");
        assert_eq!(slug_from_harness("custom:ollama"), Some("ollama"));
        assert_eq!(slug_from_harness("custom:codex"), None);
        assert!(is_custom_harness("custom:lm-studio"));
        assert!(!is_custom_harness("codex"));
        assert!(provider_known("codex"));
        assert!(provider_known("custom:vibe-local"));
        assert_eq!(harness_label("codex"), "Codex");
        let existing = vec![acp(&[])];
        assert_eq!(unique_slug("ollama", &existing), "ollama");
        let mut existing = existing;
        existing[0].id = "ollama".into();
        assert_eq!(unique_slug("ollama", &existing), "ollama-2");
    }
}
