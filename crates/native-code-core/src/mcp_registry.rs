//! Native Code's own MCP server registry.
//!
//! Servers live in `<data>/mcp-servers.json` (never in a CLI's config files)
//! and are injected ephemerally into each provider turn by [`crate::control`].
//! Credentials must be Vault references (`vault:<entry id or unique name>`),
//! never literal secrets in the registry JSON, UI, logs or prompts.
use crate::mcp::{self, McpConnection, McpRawServer};
use crate::time::now_ms;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex, RwLock};
use std::time::{Duration, Instant};

pub const FORMAT: &str = "native-code-mcp-registry";
pub const VERSION: u32 = 1;
pub const FILE_NAME: &str = "mcp-servers.json";
pub const DEFAULT_TIMEOUT_MS: u64 = 30_000;
pub const MIN_TIMEOUT_MS: u64 = 1_000;
pub const MAX_TIMEOUT_MS: u64 = 600_000;
const MAX_DESCRIPTION: usize = 500;
const MAX_VALUE: usize = 8_192;
const MAX_ARGS: usize = 64;
const MAX_ARG: usize = 4_096;
const MAX_ENTRIES: usize = 64;
const MAX_NAME: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum McpTransport {
    Stdio {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
    },
    Http {
        url: String,
        #[serde(default)]
        headers: BTreeMap<String, String>,
    },
}

impl McpTransport {
    pub fn id(&self) -> &'static str {
        match self {
            Self::Stdio { .. } => "stdio",
            Self::Http { .. } => "http",
        }
    }
}

/// How a registry server's tools reach harnesses without native tool search:
/// lazily through the Native Code MCP gateway (default) or eagerly injected.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolLoading {
    #[default]
    Lazy,
    Eager,
}

impl ToolLoading {
    pub fn id(self) -> &'static str {
        match self {
            Self::Lazy => "lazy",
            Self::Eager => "eager",
        }
    }

    pub fn is_lazy(&self) -> bool {
        matches!(self, Self::Lazy)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct McpServerDef {
    pub name: String,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub transport: McpTransport,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    /// Per-server override for harnesses without native ToolSearch.
    #[serde(skip_serializing_if = "ToolLoading::is_lazy")]
    pub tool_loading: ToolLoading,
}

impl Default for McpServerDef {
    fn default() -> Self {
        Self {
            name: String::new(),
            enabled: true,
            description: None,
            transport: McpTransport::Stdio {
                command: String::new(),
                args: Vec::new(),
                env: BTreeMap::new(),
                cwd: None,
            },
            timeout_ms: None,
            tool_loading: ToolLoading::Lazy,
        }
    }
}

impl McpServerDef {
    pub fn timeout(&self) -> Duration {
        Duration::from_millis(self.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS))
    }

    /// Strict validation/normalization before anything is saved or injected.
    pub fn normalize(mut self) -> Result<Self, String> {
        self.name = self.name.trim().to_owned();
        validate_server_name(&self.name)?;
        if self.name.starts_with("native_code_") {
            return Err(
                "Server names starting with native_code_ are reserved for Native Code bridges"
                    .into(),
            );
        }
        self.description = self
            .description
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty());
        if let Some(description) = &self.description {
            if description.chars().count() > MAX_DESCRIPTION {
                return Err(format!(
                    "description can be at most {MAX_DESCRIPTION} characters"
                ));
            }
            if description
                .chars()
                .any(|c| c.is_control() || c == '\r' || c == '\n')
            {
                return Err("description must be a single line".into());
            }
        }
        if let Some(timeout) = self.timeout_ms {
            if !(MIN_TIMEOUT_MS..=MAX_TIMEOUT_MS).contains(&timeout) {
                return Err(format!(
                    "timeoutMs must be between {MIN_TIMEOUT_MS} and {MAX_TIMEOUT_MS}"
                ));
            }
        }
        self.transport = validate_transport(self.transport)?;
        Ok(self)
    }

    /// Value keys that must be Vault references, not literals. Used by the UI
    /// and import to avoid writing credentials in the clear.
    pub fn vault_references(&self) -> Vec<String> {
        let mut refs = Vec::new();
        match &self.transport {
            McpTransport::Stdio { env, .. } => {
                for value in env.values() {
                    refs.extend(vault_refs_in(value));
                }
            }
            McpTransport::Http { headers, .. } => {
                for value in headers.values() {
                    refs.extend(vault_refs_in(value));
                }
            }
        }
        refs.sort();
        refs.dedup();
        refs
    }
}

pub fn validate_server_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > MAX_NAME {
        return Err(format!("name must be 1–{MAX_NAME} characters"));
    }
    let mut chars = name.chars();
    let first = chars.next().unwrap_or_default();
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return Err("name must start with a lowercase letter or digit".into());
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
    {
        return Err(
            "name may contain only lowercase letters, digits, hyphens and underscores".into(),
        );
    }
    if name.ends_with('-') || name.ends_with('_') {
        return Err("name cannot end with a hyphen or underscore".into());
    }
    Ok(())
}

fn clean_text(value: &str, what: &str, max: usize) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() || value.len() > max {
        return Err(format!("{what} must be 1–{max} characters"));
    }
    if value.contains('\0') || value.chars().any(char::is_control) {
        return Err(format!("{what} cannot contain control characters"));
    }
    Ok(value.to_owned())
}

fn validate_env_key(key: &str) -> Result<(), String> {
    if key.is_empty()
        || key.len() > 128
        || key.contains(['=', '\0'])
        || key.chars().any(char::is_whitespace)
        || key.chars().any(char::is_control)
    {
        return Err(format!("Invalid environment variable name: {key:?}"));
    }
    Ok(())
}

fn validate_header_name(name: &str) -> Result<(), String> {
    let valid = !name.is_empty()
        && name.len() <= 128
        && name.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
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
        });
    if !valid {
        return Err(format!("Invalid HTTP header name: {name:?}"));
    }
    Ok(())
}

fn validate_value(value: &str, what: &str) -> Result<(), String> {
    if value.len() > MAX_VALUE {
        return Err(format!("{what} can be at most {MAX_VALUE} bytes"));
    }
    if value.contains('\0') || value.chars().any(char::is_control) {
        return Err(format!("{what} cannot contain control characters"));
    }
    Ok(())
}

fn validate_transport(transport: McpTransport) -> Result<McpTransport, String> {
    match transport {
        McpTransport::Stdio {
            command,
            args,
            env,
            cwd,
        } => {
            let command = clean_text(&command, "command", 1_024)?;
            if args.len() > MAX_ARGS {
                return Err(format!("args can contain at most {MAX_ARGS} entries"));
            }
            let mut clean_args = Vec::with_capacity(args.len());
            for arg in args {
                if arg.len() > MAX_ARG || arg.contains('\0') {
                    return Err("each arg must be at most 4096 bytes without NUL".into());
                }
                clean_args.push(arg);
            }
            if env.len() > MAX_ENTRIES {
                return Err(format!("env can contain at most {MAX_ENTRIES} entries"));
            }
            let mut clean_env = BTreeMap::new();
            for (key, value) in env {
                let key = key.trim().to_owned();
                validate_env_key(&key)?;
                validate_value(&value, &format!("env value for {key}"))?;
                if is_secret_key(&key) && !value.contains("vault:") {
                    return Err(format!(
                        "env {key} must reference the Vault (vault:<entry>), never a literal secret"
                    ));
                }
                clean_env.insert(key, value);
            }
            let cwd = cwd
                .map(|cwd| cwd.trim().to_owned())
                .filter(|cwd| !cwd.is_empty());
            if let Some(cwd) = &cwd {
                clean_text(cwd, "cwd", 4_096)?;
            }
            Ok(McpTransport::Stdio {
                command,
                args: clean_args,
                env: clean_env,
                cwd,
            })
        }
        McpTransport::Http { url, headers } => {
            let url = url.trim().to_owned();
            let parsed = url::Url::parse(&url).map_err(|e| format!("Invalid url: {e}"))?;
            if !matches!(parsed.scheme(), "http" | "https") {
                return Err("url must use http or https".into());
            }
            if parsed.host_str().is_none_or(str::is_empty) {
                return Err("url must include a host".into());
            }
            if !parsed.username().is_empty() || parsed.password().is_some() {
                return Err(
                    "Put credentials in headers as vault:<entry> references, not in the URL".into(),
                );
            }
            if headers.len() > MAX_ENTRIES {
                return Err(format!("headers can contain at most {MAX_ENTRIES} entries"));
            }
            let mut clean_headers = BTreeMap::new();
            for (name, value) in headers {
                validate_header_name(&name)?;
                validate_value(&value, &format!("header value for {name}"))?;
                if value.contains(['\r', '\n']) {
                    return Err(format!("header value for {name} cannot contain CR/LF"));
                }
                if is_secret_key(&name) && !value.contains("vault:") {
                    return Err(format!(
                        "header {name} must reference the Vault (vault:<entry>), never a literal secret"
                    ));
                }
                clean_headers.insert(name, value);
            }
            Ok(McpTransport::Http {
                url,
                headers: clean_headers,
            })
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct McpRegistry {
    pub format: String,
    pub version: u32,
    /// Global switch shown at the top of Settings -> MCP.
    pub enabled: bool,
    /// Defer lazy registry servers behind the compact gateway on harnesses
    /// without native ToolSearch. Turning it off restores eager injection.
    #[serde(default = "default_true")]
    pub lazy_tools: bool,
    pub servers: Vec<McpServerDef>,
}

impl Default for McpRegistry {
    fn default() -> Self {
        Self {
            format: FORMAT.into(),
            version: VERSION,
            enabled: true,
            lazy_tools: true,
            servers: Vec::new(),
        }
    }
}

impl McpRegistry {
    pub fn validate(mut self) -> Result<Self, String> {
        if self.format != FORMAT {
            return Err(format!("Unsupported MCP registry format: {}", self.format));
        }
        if self.version > VERSION {
            return Err(format!(
                "MCP registry version {} is newer than this app supports ({VERSION})",
                self.version
            ));
        }
        self.version = VERSION;
        let mut names = std::collections::HashSet::new();
        let mut servers = Vec::with_capacity(self.servers.len());
        for server in self.servers {
            let server = server.normalize()?;
            if !names.insert(server.name.clone()) {
                return Err(format!("Duplicate MCP server name: {}", server.name));
            }
            servers.push(server);
        }
        self.servers = servers;
        Ok(self)
    }

    pub fn server(&self, name: &str) -> Option<&McpServerDef> {
        self.servers.iter().find(|server| server.name == name)
    }

    pub fn server_mut(&mut self, name: &str) -> Option<&mut McpServerDef> {
        self.servers.iter_mut().find(|server| server.name == name)
    }

    pub fn add(&mut self, server: McpServerDef) -> Result<(), String> {
        let server = server.normalize()?;
        if self.server(&server.name).is_some() {
            return Err(format!(
                "An MCP server named {} already exists",
                server.name
            ));
        }
        self.servers.push(server);
        self.servers.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(())
    }

    pub fn update(&mut self, target: &str, server: McpServerDef) -> Result<(), String> {
        let server = server.normalize()?;
        let index = self
            .servers
            .iter()
            .position(|existing| existing.name == target)
            .ok_or_else(|| format!("No MCP server named {target}"))?;
        if server.name != target && self.server(&server.name).is_some() {
            return Err(format!(
                "An MCP server named {} already exists",
                server.name
            ));
        }
        self.servers[index] = server;
        self.servers.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(())
    }

    pub fn remove(&mut self, name: &str) -> Result<McpServerDef, String> {
        let index = self
            .servers
            .iter()
            .position(|server| server.name == name)
            .ok_or_else(|| format!("No MCP server named {name}"))?;
        Ok(self.servers.remove(index))
    }

    /// Enabled servers when the global switch is on. An empty registry or the
    /// global off switch yields no injections.
    pub fn active_servers(&self) -> Vec<McpServerDef> {
        if !self.enabled {
            return Vec::new();
        }
        self.servers
            .iter()
            .filter(|server| server.enabled)
            .cloned()
            .collect()
    }
}

static ROOT: LazyLock<RwLock<Option<PathBuf>>> = LazyLock::new(|| RwLock::new(None));

/// Initializes the registry path (`<data>/mcp-servers.json`) for this process.
pub fn init_global(data_dir: &Path) {
    if let Ok(mut slot) = ROOT.write() {
        *slot = Some(path_for_data(data_dir));
    }
}

pub fn path_for_data(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE_NAME)
}

pub fn global_path() -> Option<PathBuf> {
    ROOT.read().ok().and_then(|slot| slot.clone())
}

pub fn load_at(path: &Path) -> Result<McpRegistry, String> {
    let raw = match std::fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(McpRegistry::default());
        }
        Err(error) => return Err(format!("Cannot read {}: {error}", path.display())),
    };
    let registry: McpRegistry =
        serde_json::from_str(&raw).map_err(|e| format!("Invalid MCP registry: {e}"))?;
    registry
        .validate()
        .map_err(|e| format!("Invalid MCP registry: {e}"))
}

pub fn save_at(path: &Path, registry: &McpRegistry) -> Result<(), String> {
    let registry = registry.clone().validate()?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let encoded = serde_json::to_string_pretty(&registry).map_err(|e| e.to_string())?;
    let temporary = path.with_extension(format!("tmp-{}", uuid::Uuid::new_v4().simple()));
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
        file.write_all(encoded.as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result.map_err(|e| e.to_string())?;
    clear_health_cache();
    Ok(())
}

/// Loads the process registry, or the explicit path when provided.
pub fn load(registry_path: Option<&Path>) -> Result<McpRegistry, String> {
    match registry_path {
        Some(path) => load_at(path),
        None => match global_path() {
            Some(path) => load_at(&path),
            None => Ok(McpRegistry::default()),
        },
    }
}

// ---------------------------------------------------------------------------
// Vault references
// ---------------------------------------------------------------------------

pub fn vault_ref(value: &str) -> Option<&str> {
    value
        .strip_prefix("vault:")
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
}

/// Every `vault:<entry>` reference in a value, including inline forms such as
/// `Bearer vault:token`. Used for validation and display.
pub fn vault_refs_in(value: &str) -> Vec<String> {
    if !value.contains("vault:") {
        return Vec::new();
    }
    if let Some(entry) = vault_ref(value) {
        if !entry.contains("vault:") {
            return vec![entry.to_owned()];
        }
    }
    let mut refs = Vec::new();
    let mut rest = value;
    while let Some(at) = rest.find("vault:") {
        let tail = &rest[at + 6..];
        let end = tail
            .find(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '"' | '\''))
            .unwrap_or(tail.len());
        let entry = tail[..end].trim();
        if !entry.is_empty() {
            refs.push(entry.to_owned());
        }
        rest = &tail[end..];
    }
    refs
}

fn resolve_entry(entry: &str) -> Result<String, String> {
    let entry = entry.trim();
    if entry.is_empty() {
        return Err("Empty Vault reference (vault:<entry>)".into());
    }
    let service = crate::vault::global()
        .ok_or_else(|| format!("Vault reference vault:{entry} needs the Vault service"))?;
    let secret = match service.peek(entry) {
        Ok(secret) => secret,
        Err(_) => {
            let found = service.list(Some(entry), None, None)?;
            let matches: Vec<_> = found.into_iter().filter(|row| row.name == entry).collect();
            match matches.as_slice() {
                [one] => service.peek(&one.id)?,
                [] => return Err(format!("Vault entry not found: {entry}")),
                _ => {
                    return Err(format!(
                        "More than one Vault entry is named {entry}; use its id"
                    ));
                }
            }
        }
    };
    Ok(secret.to_string())
}

/// Resolves `vault:<entry>` references against the running Vault service (id
/// first, then a unique entry name). Plain values pass through; inline forms
/// such as `Bearer vault:token` resolve each reference.
pub fn resolve_value(value: &str) -> Result<String, String> {
    if !value.contains("vault:") {
        return Ok(value.to_owned());
    }
    if let Some(entry) = vault_ref(value) {
        if !entry.contains("vault:") {
            return resolve_entry(entry);
        }
    }
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(at) = rest.find("vault:") {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 6..];
        let end = tail
            .find(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '"' | '\''))
            .unwrap_or(tail.len());
        let entry = &tail[..end];
        out.push_str(&resolve_entry(entry)?);
        rest = &tail[end..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Resolved transport: Vault references replaced by their values. Debug redacts
/// values so it can never leak into logs.
#[derive(Clone, PartialEq, Eq)]
pub enum ResolvedTransport {
    Stdio {
        command: String,
        args: Vec<String>,
        env: Vec<(String, String)>,
        cwd: Option<String>,
    },
    Http {
        url: String,
        headers: Vec<(String, String)>,
    },
}

impl std::fmt::Debug for ResolvedTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stdio {
                command,
                args,
                env,
                cwd,
            } => f
                .debug_struct("Stdio")
                .field("command", command)
                .field("args", args)
                .field(
                    "env_keys",
                    &env.iter().map(|(key, _)| key).collect::<Vec<_>>(),
                )
                .field("cwd", cwd)
                .finish(),
            Self::Http { url, headers } => f
                .debug_struct("Http")
                .field("url", url)
                .field(
                    "header_keys",
                    &headers.iter().map(|(key, _)| key).collect::<Vec<_>>(),
                )
                .finish(),
        }
    }
}

impl ResolvedTransport {
    pub fn id(&self) -> &'static str {
        match self {
            Self::Stdio { .. } => "stdio",
            Self::Http { .. } => "http",
        }
    }
}

pub fn resolve_transport(transport: &McpTransport) -> Result<ResolvedTransport, String> {
    match transport {
        McpTransport::Stdio {
            command,
            args,
            env,
            cwd,
        } => {
            let mut resolved = Vec::with_capacity(env.len());
            for (key, value) in env {
                resolved.push((key.clone(), resolve_value(value)?));
            }
            Ok(ResolvedTransport::Stdio {
                command: command.clone(),
                args: args.clone(),
                env: resolved,
                cwd: cwd.clone(),
            })
        }
        McpTransport::Http { url, headers } => {
            let mut resolved = Vec::with_capacity(headers.len());
            for (name, value) in headers {
                resolved.push((name.clone(), resolve_value(value)?));
            }
            Ok(ResolvedTransport::Http {
                url: url.clone(),
                headers: resolved,
            })
        }
    }
}

// ---------------------------------------------------------------------------
// Import from CLI configurations
// ---------------------------------------------------------------------------

fn is_secret_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    [
        "authorization",
        "token",
        "secret",
        "password",
        "passwd",
        "cookie",
        "api-key",
        "apikey",
        "api_key",
        "credential",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn interpolated(value: &str) -> bool {
    value.contains("${") || value.contains("{env:")
}

fn import_value(
    server_name: &str,
    key: &str,
    value: &str,
    secret: bool,
) -> Result<Option<String>, String> {
    if value.is_empty() {
        return Ok(Some(value.to_owned()));
    }
    if vault_ref(value).is_some() {
        return Ok(Some(value.to_owned()));
    }
    if interpolated(value) {
        return Err(format!(
            "{key} uses CLI environment interpolation; add the server manually with a vault:<entry> reference"
        ));
    }
    if secret {
        let service = crate::vault::global().ok_or_else(|| {
            "a literal credential was found but the Vault is unavailable; add it manually as vault:<entry>"
                .to_owned()
        })?;
        let name = format!("MCP {server_name} {key}");
        let input = crate::vault::EntryInput {
            name,
            kind: crate::vault::EntryKind::Token,
            value: Some(value.to_owned()),
            notes: format!("Imported from a CLI MCP config for server {server_name}"),
            tags: vec!["mcp".into()],
            scope: crate::vault::Scope::Global,
        };
        let view = service
            .add_entry(input)
            .map_err(|e| format!("could not move {key} into the Vault: {e}"))?;
        return Ok(Some(format!("vault:{}", view.id)));
    }
    Ok(Some(value.to_owned()))
}

fn string_map(
    server_name: &str,
    value: Option<&Value>,
    header: bool,
) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    let Some(object) = value.and_then(Value::as_object) else {
        return Ok(out);
    };
    for (key, raw) in object {
        let Some(text) = raw.as_str() else {
            return Err(format!("{key} must be a string"));
        };
        let secret = is_secret_key(key);
        if let Some(clean) = import_value(server_name, key, text, secret)? {
            out.insert(key.clone(), clean);
        }
    }
    if header {
        for key in out.keys() {
            validate_header_name(key)?;
        }
    } else {
        for key in out.keys() {
            validate_env_key(key)?;
        }
    }
    Ok(out)
}

fn string_list(value: Option<&Value>) -> Result<Vec<String>, String> {
    match value {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| "args must contain only strings".to_owned())
            })
            .collect(),
        Some(Value::String(text)) => Ok(text
            .split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>()),
        _ => Err("args must be an array of strings".into()),
    }
}

/// Converts one raw CLI definition into a registry server. Returns `Err` for a
/// definition the registry cannot represent safely (for example credentials
/// that could not be moved into the Vault).
pub fn from_raw(raw: &McpRawServer) -> Result<McpServerDef, String> {
    let config = &raw.config;
    let name = raw.name.trim().to_owned();
    let description = config
        .get("description")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let enabled = raw.enabled
        && config.get("enabled").and_then(Value::as_bool) != Some(false)
        && config.get("disabled").and_then(Value::as_bool) != Some(true);
    // OpenCode: local command array + environment; remote url + headers.
    if raw.provider == "opencode" {
        if let Some(url) = config.get("url").and_then(Value::as_str) {
            let headers = string_map(&name, config.get("headers"), true)?;
            return McpServerDef {
                name,
                enabled,
                description,
                transport: McpTransport::Http {
                    url: url.into(),
                    headers,
                },
                timeout_ms: None,
                tool_loading: ToolLoading::Lazy,
            }
            .normalize();
        }
        if let Some(command) = config.get("command") {
            let parts = match command {
                Value::Array(items) => items
                    .iter()
                    .map(|item| {
                        item.as_str()
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                            .ok_or_else(|| {
                                "command array must contain non-empty strings".to_owned()
                            })
                    })
                    .collect::<Result<Vec<_>, _>>()?,
                Value::String(text) => vec![text.clone()],
                _ => return Err("command must be a string or array".into()),
            };
            let (command, args) = parts
                .split_first()
                .ok_or("command cannot be empty".to_owned())?;
            let env = string_map(
                &name,
                config.get("environment").or_else(|| config.get("env")),
                false,
            )?;
            let cwd = config.get("cwd").and_then(Value::as_str).map(str::to_owned);
            return McpServerDef {
                name,
                enabled,
                description,
                transport: McpTransport::Stdio {
                    command: command.clone(),
                    args: args.to_vec(),
                    env,
                    cwd,
                },
                timeout_ms: None,
                tool_loading: ToolLoading::Lazy,
            }
            .normalize();
        }
        return Err("OpenCode server has neither command nor url".into());
    }
    // Codex TOML: env, http_headers.
    let env_value = config.get("env");
    let header_value = config.get("http_headers").or_else(|| config.get("headers"));
    if let Some(url) = config.get("url").and_then(Value::as_str) {
        let headers = string_map(&name, header_value, true)?;
        return McpServerDef {
            name,
            enabled,
            description,
            transport: McpTransport::Http {
                url: url.into(),
                headers,
            },
            timeout_ms: None,
            tool_loading: ToolLoading::Lazy,
        }
        .normalize();
    }
    if let Some(command) = config.get("command").and_then(Value::as_str) {
        let args = string_list(config.get("args"))?;
        let env = string_map(&name, env_value, false)?;
        let cwd = config.get("cwd").and_then(Value::as_str).map(str::to_owned);
        return McpServerDef {
            name,
            enabled,
            description,
            transport: McpTransport::Stdio {
                command: command.into(),
                args,
                env,
                cwd,
            },
            timeout_ms: None,
            tool_loading: ToolLoading::Lazy,
        }
        .normalize();
    }
    Err("Unsupported MCP server definition".into())
}

/// Imports discovered CLI servers into `registry`. Never writes secrets in
/// the clear: literal credentials go to the Vault when available, otherwise
/// the server is skipped with a readable reason.
pub fn import_discovered(
    registry: &mut McpRegistry,
    cwd: &str,
) -> (Vec<String>, Vec<(String, String)>) {
    let mut imported = Vec::new();
    let mut skipped = Vec::new();
    for raw in mcp::discover_raw(cwd) {
        if registry.server(&raw.name).is_some() {
            skipped.push((raw.name, "already in the Native Code registry".into()));
            continue;
        }
        match from_raw(&raw) {
            Ok(def) => {
                let name = def.name.clone();
                match registry.add(def) {
                    Ok(()) => imported.push(name),
                    Err(error) => skipped.push((name, error)),
                }
            }
            Err(error) => skipped.push((raw.name, error)),
        }
    }
    (imported, skipped)
}

// ---------------------------------------------------------------------------
// Real handshake (initialize + tools/list)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpHealth {
    pub ok: bool,
    pub latency_ms: u64,
    pub tools: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub checked_at_ms: u64,
}

static HEALTH_CACHE: LazyLock<Mutex<HashMap<String, McpHealth>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
const HEALTH_CACHE_LIMIT: usize = 256;

fn cache_health(map: &mut HashMap<String, McpHealth>, key: String, health: McpHealth) {
    if map.len() >= HEALTH_CACHE_LIMIT && !map.contains_key(&key) {
        if let Some(oldest) = map.keys().next().cloned() {
            map.remove(&oldest);
        }
    }
    map.insert(key, health);
}

fn health_key(def: &McpServerDef) -> String {
    format!(
        "{}|{}",
        def.name,
        serde_json::to_string(def).unwrap_or_default()
    )
}

pub fn cached_health(def: &McpServerDef) -> Option<McpHealth> {
    HEALTH_CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&health_key(def))
        .cloned()
}

pub fn clear_health_cache() {
    HEALTH_CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

/// Runs a bounded MCP handshake for one server and caches the result.
pub fn test_server(def: &McpServerDef) -> McpHealth {
    let started = Instant::now();
    let outcome = resolve_transport(&def.transport)
        .and_then(|transport| handshake(&transport, def.timeout()));
    let health = match outcome {
        Ok(tools) => McpHealth {
            ok: true,
            latency_ms: started.elapsed().as_millis() as u64,
            tools,
            error: None,
            checked_at_ms: now_ms(),
        },
        Err(error) => McpHealth {
            ok: false,
            latency_ms: started.elapsed().as_millis() as u64,
            tools: 0,
            error: Some(error),
            checked_at_ms: now_ms(),
        },
    };
    cache_health(
        &mut HEALTH_CACHE.lock().unwrap_or_else(|e| e.into_inner()),
        health_key(def),
        health.clone(),
    );
    health
}

fn initialize_params() -> Value {
    json!({
        "protocolVersion": "2025-06-18",
        "capabilities": {},
        "clientInfo": {"name": "native-code", "version": env!("CARGO_PKG_VERSION")}
    })
}

fn handshake(transport: &ResolvedTransport, timeout: Duration) -> Result<usize, String> {
    let timeout = timeout.min(Duration::from_secs(30));
    fetch_tools(transport, timeout).map(|tools| tools.len())
}

/// Fetches one MCP server's full `tools/list` definitions (bounded session).
pub fn fetch_tools(transport: &ResolvedTransport, timeout: Duration) -> Result<Vec<Value>, String> {
    let timeout = timeout.clamp(Duration::from_secs(1), Duration::from_secs(600));
    let result = rpc(transport, timeout, Rpc::ListTools)?;
    result["tools"]
        .as_array()
        .cloned()
        .ok_or_else(|| "tools/list reply has no tools array".into())
}

/// Calls one MCP tool over a bounded session and returns its `result` object
/// (`content`, `isError`, ...). Transport or JSON-RPC errors are `Err`.
pub fn call_tool(
    transport: &ResolvedTransport,
    tool: &str,
    arguments: &Value,
    timeout: Duration,
) -> Result<Value, String> {
    let timeout = timeout.clamp(Duration::from_secs(1), Duration::from_secs(600));
    rpc(transport, timeout, Rpc::CallTool { tool, arguments })
}

enum Rpc<'a> {
    ListTools,
    CallTool { tool: &'a str, arguments: &'a Value },
}

impl Rpc<'_> {
    fn frame(&self) -> Value {
        match self {
            Self::ListTools => json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}),
            Self::CallTool { tool, arguments } => json!({
                "jsonrpc":"2.0",
                "id":2,
                "method":"tools/call",
                "params":{"name": tool, "arguments": arguments}
            }),
        }
    }
}

fn rpc(transport: &ResolvedTransport, timeout: Duration, call: Rpc<'_>) -> Result<Value, String> {
    match transport {
        ResolvedTransport::Stdio {
            command,
            args,
            env,
            cwd,
        } => rpc_stdio(command, args, env, cwd.as_deref(), timeout, &call),
        ResolvedTransport::Http { url, headers } => rpc_http(url, headers, timeout, &call),
    }
}

fn error_text(response: &Value) -> String {
    let error = &response["error"];
    let message = error["message"].as_str().unwrap_or("MCP error");
    match error["code"].as_i64() {
        Some(code) => format!("{message} (code {code})"),
        None => message.to_owned(),
    }
}

fn rpc_stdio(
    command: &str,
    args: &[String],
    env: &[(String, String)],
    cwd: Option<&str>,
    timeout: Duration,
    call: &Rpc<'_>,
) -> Result<Value, String> {
    use std::sync::mpsc;
    let mut child = Command::new(command);
    child
        .args(args)
        .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(cwd) = cwd {
        child.current_dir(crate::scm::expand_home(Path::new(cwd)));
    }
    crate::process::isolate(&mut child);
    let mut child = child
        .spawn()
        .map_err(|e| format!("Could not start {command}: {e}"))?;
    let stdin = child.stdin.take().ok_or("MCP server stdin unavailable")?;
    let stdout = child.stdout.take().ok_or("MCP server stdout unavailable")?;
    let stderr = child.stderr.take();
    let (send, receive) = mpsc::channel::<Result<Value, String>>();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if let Ok(value) = serde_json::from_str::<Value>(line) {
                if send.send(Ok(value)).is_err() {
                    break;
                }
            }
        }
    });
    let stderr_text = std::sync::Arc::new(Mutex::new(String::new()));
    if let Some(stderr) = stderr {
        let captured = stderr_text.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stderr).take(4_096);
            let mut text = String::new();
            let _ = reader.read_to_string(&mut text);
            *captured.lock().unwrap_or_else(|e| e.into_inner()) = text;
        });
    }
    let deadline = Instant::now() + timeout;
    let result = (|| -> Result<Value, String> {
        let mut stdin = stdin;
        let mut send = |value: Value| -> Result<(), String> {
            let mut line = serde_json::to_vec(&value).map_err(|e| e.to_string())?;
            line.push(b'\n');
            stdin
                .write_all(&line)
                .and_then(|()| stdin.flush())
                .map_err(|e| format!("MCP server closed stdin: {e}"))
        };
        let wait =
            |id: u64, receive: &mpsc::Receiver<Result<Value, String>>| -> Result<Value, String> {
                loop {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        return Err("MCP request timed out".into());
                    }
                    match receive.recv_timeout(remaining) {
                        Ok(Ok(value)) => {
                            if value["id"].as_u64() == Some(id) {
                                return Ok(value);
                            }
                        }
                        Ok(Err(error)) => return Err(error),
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            return Err("MCP request timed out".into());
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => {
                            return Err("MCP server exited before replying".into());
                        }
                    }
                }
            };
        send(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":initialize_params()}))?;
        let init = wait(1, &receive)?;
        if !init["error"].is_null() {
            return Err(error_text(&init));
        }
        send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))?;
        send(call.frame())?;
        let response = wait(2, &receive)?;
        if !response["error"].is_null() {
            return Err(error_text(&response));
        }
        if response["result"].is_null() {
            return Err("MCP request returned no result".into());
        }
        Ok(response["result"].clone())
    })();
    let _ = child.kill();
    let _ = child.wait();
    result.map_err(|error| {
        let tail = stderr_text
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .trim()
            .to_owned();
        if tail.is_empty() {
            error
        } else {
            let tail: String = tail
                .chars()
                .rev()
                .take(300)
                .collect::<String>()
                .chars()
                .rev()
                .collect();
            format!("{error}: {tail}")
        }
    })
}

fn http_request(
    agent: &ureq::Agent,
    url: &str,
    headers: &[(String, String)],
    session: Option<&str>,
    body: &Value,
    timeout: Duration,
) -> Result<(Value, Option<String>), String> {
    let mut request = agent
        .post(url)
        .timeout(timeout)
        .set("Content-Type", "application/json")
        .set("Accept", "application/json, text/event-stream");
    for (name, value) in headers {
        request = request.set(name, value);
    }
    if let Some(session) = session {
        request = request.set("Mcp-Session-Id", session);
    }
    let response = match request.send_string(&body.to_string()) {
        Ok(response) => response,
        Err(ureq::Error::Status(code, response)) => {
            let text = response.into_string().unwrap_or_default();
            return Err(format!(
                "MCP HTTP {code}: {}",
                text.chars().take(300).collect::<String>()
            ));
        }
        Err(error) => return Err(format!("MCP HTTP request failed: {error}")),
    };
    let session = response.header("Mcp-Session-Id").map(str::to_owned);
    let content_type = response
        .header("Content-Type")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let text = response.into_string().map_err(|e| e.to_string())?;
    if text.trim().is_empty() {
        return Ok((Value::Null, session));
    }
    if content_type.contains("text/event-stream")
        || text.trim_start().starts_with("event:")
        || text.trim_start().starts_with("data:")
    {
        let mut data = String::new();
        let mut last = Value::Null;
        for line in text.lines() {
            let line = line.trim_end_matches('\r');
            if line.is_empty() {
                if !data.trim().is_empty() {
                    if let Ok(value) = serde_json::from_str::<Value>(data.trim()) {
                        last = value;
                    }
                }
                data.clear();
            } else if let Some(part) = line.strip_prefix("data:") {
                data.push_str(part.strip_prefix(' ').unwrap_or(part));
                data.push('\n');
            }
        }
        if !data.trim().is_empty() {
            if let Ok(value) = serde_json::from_str::<Value>(data.trim()) {
                last = value;
            }
        }
        if last.is_null() {
            return Err("MCP HTTP response carried no JSON-RPC frame".into());
        }
        return Ok((last, session));
    }
    let value: Value =
        serde_json::from_str(&text).map_err(|e| format!("MCP HTTP returned invalid JSON: {e}"))?;
    Ok((value, session))
}

fn rpc_http(
    url: &str,
    headers: &[(String, String)],
    timeout: Duration,
    call: &Rpc<'_>,
) -> Result<Value, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(timeout.min(Duration::from_secs(10)))
        .build();
    let (init, session) = http_request(
        &agent,
        url,
        headers,
        None,
        &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":initialize_params()}),
        timeout,
    )?;
    if !init["error"].is_null() {
        return Err(error_text(&init));
    }
    if init["result"].is_null() {
        return Err("MCP HTTP initialize returned no result".into());
    }
    // Notifications may return 202 with an empty body.
    let notify = http_request(
        &agent,
        url,
        headers,
        session.as_deref(),
        &json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        timeout,
    );
    if let Err(error) = notify {
        if !error.contains("HTTP 202") && !error.contains("HTTP 200") && !error.contains("HTTP 204")
        {
            return Err(error);
        }
    }
    let (response, _) = http_request(
        &agent,
        url,
        headers,
        session.as_deref(),
        &call.frame(),
        timeout,
    )?;
    if !response["error"].is_null() {
        return Err(error_text(&response));
    }
    if response["result"].is_null() {
        return Err("MCP HTTP request returned no result".into());
    }
    Ok(response["result"].clone())
}

// ---------------------------------------------------------------------------
// App/CLI actions and Settings helpers
// ---------------------------------------------------------------------------

/// Value-safe metadata for UI and app actions: env/header values are never
/// returned, only their keys and Vault references.
pub fn public_json(def: &McpServerDef) -> Value {
    let (command, url, env_keys, header_keys, cwd) = match &def.transport {
        McpTransport::Stdio {
            command, env, cwd, ..
        } => (
            Some(command.clone()),
            None,
            env.keys().cloned().collect::<Vec<_>>(),
            Vec::new(),
            cwd.clone(),
        ),
        McpTransport::Http { url, headers } => (
            None,
            Some(url.clone()),
            Vec::new(),
            headers.keys().cloned().collect::<Vec<_>>(),
            None,
        ),
    };
    let mut out = json!({
        "name": def.name,
        "enabled": def.enabled,
        "description": def.description,
        "transport": def.transport.id(),
        "timeoutMs": def.timeout_ms,
        "toolLoading": def.tool_loading.id(),
        "vaultRefs": def.vault_references(),
        "envKeys": env_keys,
        "headerKeys": header_keys,
    });
    if let Some(command) = command {
        out["command"] = command.into();
    }
    if let Some(url) = url {
        out["url"] = url.into();
    }
    if let Some(cwd) = cwd {
        out["cwd"] = cwd.into();
    }
    out
}

pub fn registry_json(registry: &McpRegistry) -> Value {
    json!({
        "enabled": registry.enabled,
        "version": registry.version,
        "lazyTools": registry.lazy_tools,
        "servers": registry.servers.iter().map(public_json).collect::<Vec<_>>(),
    })
}

fn parse_server_input(input: &Value, fallback_name: Option<&str>) -> Result<McpServerDef, String> {
    let value = input
        .get("server")
        .cloned()
        .ok_or("Provide server (an MCP server definition object)")?;
    let mut def: McpServerDef =
        serde_json::from_value(value).map_err(|e| format!("Invalid server definition: {e}"))?;
    if let Some(name) = input.get("name").and_then(Value::as_str) {
        def.name = name.to_owned();
    } else if let Some(name) = fallback_name {
        if def.name.trim().is_empty() {
            def.name = name.to_owned();
        }
    }
    if let Some(enabled) = input.get("enabled").and_then(Value::as_bool) {
        def.enabled = enabled;
    }
    def.normalize()
}

/// Runs an `mcp.*` app action against the registry at `path`. `cwd` resolves
/// CLI config discovery for import.
pub fn app_action(path: &Path, cwd: &str, action: &str, input: &Value) -> Result<Value, String> {
    let mut registry = load_at(path)?;
    match action {
        "mcp.list" => {
            let discovered = crate::mcp::mcp_discover(cwd.to_owned()).unwrap_or_default();
            let mut out = registry_json(&registry);
            out["discovered"] = discovered
                .iter()
                .map(|row| {
                    json!({
                        "provider": row.provider,
                        "name": row.name,
                        "scope": row.scope,
                        "enabled": row.enabled,
                        "transport": row.transport,
                    })
                })
                .collect::<Vec<_>>()
                .into();
            Ok(out)
        }
        "mcp.add" => {
            let def = parse_server_input(input, None)?;
            let name = def.name.clone();
            registry.add(def)?;
            save_at(path, &registry)?;
            Ok(json!({"name": name, "server": public_json(registry.server(&name).unwrap())}))
        }
        "mcp.update" => {
            let target = input
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_owned();
            if target.is_empty() {
                return Err("Provide name".into());
            }
            let def = parse_server_input(input, None)?;
            let name = def.name.clone();
            registry.update(&target, def)?;
            save_at(path, &registry)?;
            Ok(json!({"name": name, "previousName": target}))
        }
        "mcp.remove" => {
            let name = input
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_owned();
            if name.is_empty() {
                return Err("Provide name".into());
            }
            registry.remove(&name)?;
            save_at(path, &registry)?;
            Ok(json!({"removed": true, "name": name}))
        }
        "mcp.test" => {
            let name = input
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_owned();
            let def = registry
                .server(&name)
                .ok_or_else(|| format!("No MCP server named {name}"))?
                .clone();
            Ok(json!({"name": name, "health": test_server(&def)}))
        }
        "mcp.import" => {
            let provider = input.get("provider").and_then(Value::as_str);
            let name_filter = input
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty());
            let before: Vec<String> = registry.servers.iter().map(|s| s.name.clone()).collect();
            let (imported, skipped) = if provider.is_some() || name_filter.is_some() {
                let raw: Vec<McpRawServer> = crate::mcp::discover_raw(cwd)
                    .into_iter()
                    .filter(|row| Some(row.provider.as_str()) == provider || provider.is_none())
                    .filter(|row| Some(row.name.as_str()) == name_filter || name_filter.is_none())
                    .collect();
                import_raw_list(&mut registry, raw)
            } else {
                import_discovered(&mut registry, cwd)
            };
            if !imported.is_empty() || registry.servers.len() != before.len() {
                save_at(path, &registry)?;
            }
            Ok(
                json!({"imported": imported, "skipped": skipped.iter().map(|(name, reason)| json!({"name": name, "reason": reason})).collect::<Vec<_>>()}),
            )
        }
        _ => Err(format!("Unknown MCP action: {action}")),
    }
}

fn import_raw_list(
    registry: &mut McpRegistry,
    raw: Vec<McpRawServer>,
) -> (Vec<String>, Vec<(String, String)>) {
    let mut imported = Vec::new();
    let mut skipped = Vec::new();
    for raw in raw {
        if registry.server(&raw.name).is_some() {
            skipped.push((raw.name, "already in the Native Code registry".into()));
            continue;
        }
        match from_raw(&raw) {
            Ok(def) => {
                let name = def.name.clone();
                match registry.add(def) {
                    Ok(()) => imported.push(name),
                    Err(error) => skipped.push((name, error)),
                }
            }
            Err(error) => skipped.push((raw.name, error)),
        }
    }
    (imported, skipped)
}

/// Discovered CLI servers that collide with a registry server. Native Code
/// wins; Settings shows these so the user can import or remove the CLI copy.
pub fn colliding_discovered(registry: &McpRegistry, cwd: &str) -> Vec<McpConnection> {
    let names: std::collections::HashSet<&str> = registry
        .servers
        .iter()
        .map(|server| server.name.as_str())
        .collect();
    mcp::mcp_discover(cwd.to_owned())
        .unwrap_or_default()
        .into_iter()
        .filter(|row| names.contains(row.name.as_str()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_cache_stays_bounded_after_a_thousand_servers() {
        let mut cache = HashMap::new();
        for i in 0..1_000 {
            cache_health(
                &mut cache,
                format!("server-{i}"),
                McpHealth {
                    ok: true,
                    latency_ms: 1,
                    tools: 0,
                    error: None,
                    checked_at_ms: i,
                },
            );
        }
        assert_eq!(cache.len(), 256);
        assert!(cache.contains_key("server-999"));
    }

    fn stdio(name: &str, command: &str) -> McpServerDef {
        McpServerDef {
            name: name.into(),
            enabled: true,
            description: None,
            transport: McpTransport::Stdio {
                command: command.into(),
                args: vec!["--stdio".into()],
                env: BTreeMap::from([("TOKEN".into(), "vault:mcp-token".into())]),
                cwd: None,
            },
            timeout_ms: Some(5_000),
            tool_loading: ToolLoading::Lazy,
        }
    }

    #[test]
    fn registry_validates_names_transports_and_vault_refs() {
        let mut registry = McpRegistry::default();
        let server = stdio("searxng", "docker").normalize().unwrap();
        assert_eq!(server.vault_references(), vec!["mcp-token"]);
        registry.add(server.clone()).unwrap();
        assert_eq!(
            registry.add(server).unwrap_err(),
            "An MCP server named searxng already exists"
        );
        assert!(McpServerDef {
            name: "Bad Name".into(),
            ..stdio("ok", "docker")
        }
        .normalize()
        .is_err());
        assert!(McpServerDef {
            name: "native_code_app".into(),
            ..stdio("ok", "docker")
        }
        .normalize()
        .is_err());
        assert!(McpServerDef {
            name: "http".into(),
            transport: McpTransport::Http {
                url: "ftp://example.com".into(),
                headers: BTreeMap::new()
            },
            ..Default::default()
        }
        .normalize()
        .is_err());
        assert!(McpServerDef {
            name: "http".into(),
            transport: McpTransport::Http {
                url: "https://user:pass@example.com/mcp".into(),
                headers: BTreeMap::new()
            },
            ..Default::default()
        }
        .normalize()
        .is_err());
        assert!(McpServerDef {
            name: "http".into(),
            transport: McpTransport::Http {
                url: "https://example.com/mcp".into(),
                headers: BTreeMap::from([("Bad Header".into(), "x".into())])
            },
            ..Default::default()
        }
        .normalize()
        .is_err());
        assert!(McpServerDef {
            timeout_ms: Some(10),
            ..stdio("tiny", "docker")
        }
        .normalize()
        .is_err());
        // Literal credentials are rejected; Vault references (even inline) pass.
        let literal = McpServerDef {
            name: "leak".into(),
            transport: McpTransport::Http {
                url: "https://example.com/mcp".into(),
                headers: BTreeMap::from([("Authorization".into(), "Bearer abc".into())]),
            },
            ..Default::default()
        };
        assert!(literal.normalize().unwrap_err().contains("vault:"));
        let inline = McpServerDef {
            name: "inline".into(),
            transport: McpTransport::Http {
                url: "https://example.com/mcp".into(),
                headers: BTreeMap::from([(
                    "Authorization".into(),
                    "Bearer vault:api-token".into(),
                )]),
            },
            ..Default::default()
        }
        .normalize()
        .unwrap();
        assert_eq!(inline.vault_references(), vec!["api-token"]);
    }

    #[test]
    fn registry_round_trips_and_ignores_unknown_servers() {
        let dir = tempfile::tempdir().unwrap();
        let path = path_for_data(dir.path());
        assert_eq!(load_at(&path).unwrap(), McpRegistry::default());
        let mut registry = McpRegistry::default();
        registry.add(stdio("searxng", "docker")).unwrap();
        save_at(&path, &registry).unwrap();
        let loaded = load_at(&path).unwrap();
        assert_eq!(loaded, registry);
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("vault:mcp-token"));
        assert!(!raw.contains("literal-secret"));
        std::fs::write(&path, "{broken").unwrap();
        assert!(load_at(&path).unwrap_err().contains("Invalid MCP registry"));
        std::fs::write(
            &path,
            r#"{"format":"native-code-mcp-registry","version":99,"servers":[]}"#,
        )
        .unwrap();
        assert!(load_at(&path).unwrap_err().contains("newer"));
    }

    #[test]
    fn global_switch_and_disabled_servers_are_not_active() {
        let mut registry = McpRegistry::default();
        registry.add(stdio("a", "docker")).unwrap();
        let mut off = stdio("b", "docker");
        off.enabled = false;
        registry.add(off).unwrap();
        assert_eq!(
            registry
                .active_servers()
                .iter()
                .map(|s| s.name.clone())
                .collect::<Vec<_>>(),
            vec!["a"]
        );
        registry.enabled = false;
        assert!(registry.active_servers().is_empty());
    }

    #[test]
    fn public_json_never_exposes_env_or_header_values() {
        let mut def = stdio("searxng", "docker");
        if let McpTransport::Stdio { env, .. } = &mut def.transport {
            env.insert("PLAIN".into(), "hunter2-value".into());
        }
        let text = public_json(&def).to_string();
        assert!(!text.contains("hunter2-value"));
        assert!(!text.contains("vault:mcp-token"));
        assert!(text.contains("TOKEN"));
        assert!(text.contains("mcp-token"));
    }

    #[test]
    fn app_actions_add_update_list_test_remove() {
        let dir = tempfile::tempdir().unwrap();
        let path = path_for_data(dir.path());
        let cwd = dir.path().to_string_lossy().into_owned();
        let server = json!({
            "name": "searxng",
            "server": {
                "name": "searxng",
                "description": "Local search",
                "transport": {
                    "type": "stdio",
                    "command": "does-not-exist-native-code",
                    "args": ["mcp"],
                    "env": {"TOKEN": "vault:missing"}
                }
            }
        });
        app_action(&path, &cwd, "mcp.add", &server).unwrap();
        let listed = app_action(&path, &cwd, "mcp.list", &json!({})).unwrap();
        assert_eq!(listed["servers"][0]["name"], "searxng");
        assert!(listed["servers"][0].get("env").is_none());
        let tested = app_action(&path, &cwd, "mcp.test", &json!({"name":"searxng"})).unwrap();
        assert_eq!(tested["health"]["ok"], false);
        assert!(tested["health"]["error"]
            .as_str()
            .unwrap()
            .contains("Vault reference"));

        let update = json!({
            "name": "searxng",
            "server": {
                "name": "searxng",
                "enabled": false,
                "transport": {"type": "http", "url": "http://127.0.0.1:9/mcp"}
            }
        });
        app_action(&path, &cwd, "mcp.update", &update).unwrap();
        let loaded = load_at(&path).unwrap();
        assert_eq!(loaded.server("searxng").unwrap().transport.id(), "http");
        assert!(!loaded.server("searxng").unwrap().enabled);
        app_action(&path, &cwd, "mcp.remove", &json!({"name":"searxng"})).unwrap();
        assert!(load_at(&path).unwrap().servers.is_empty());
    }

    #[test]
    fn raw_cli_servers_convert_to_registry_entries() {
        let raw = McpRawServer {
            provider: "claude".into(),
            scope: "project".into(),
            name: "crawl4ai".into(),
            config: json!({
                "command": "docker",
                "args": ["run", "-i", "--rm", "crawl4ai"],
                "env": {"LOG": "info", "API_KEY": "${API_KEY}"}
            }),
            enabled: true,
        };
        let error = from_raw(&raw).unwrap_err();
        assert!(error.contains("interpolation"));
        let plain = McpRawServer {
            config: json!({
                "command": "docker",
                "args": ["run", "-i", "--rm", "crawl4ai"],
                "env": {"LOG": "info"}
            }),
            ..raw
        };
        let def = from_raw(&plain).unwrap();
        assert_eq!(def.name, "crawl4ai");
        match &def.transport {
            McpTransport::Stdio {
                command, args, env, ..
            } => {
                assert_eq!(command, "docker");
                assert_eq!(args, &vec!["run", "-i", "--rm", "crawl4ai"]);
                assert_eq!(env.get("LOG").map(String::as_str), Some("info"));
            }
            _ => panic!("stdio expected"),
        }
        let opencode = McpRawServer {
            provider: "opencode".into(),
            scope: "user".into(),
            name: "search".into(),
            config: json!({
                "type": "local",
                "command": ["docker", "run", "--rm", "searxng"],
                "environment": {"SEARXNG_BASE_URL": "http://127.0.0.1:8080"}
            }),
            enabled: true,
        };
        let def = from_raw(&opencode).unwrap();
        match def.transport {
            McpTransport::Stdio {
                command, args, env, ..
            } => {
                assert_eq!(command, "docker");
                assert_eq!(args, vec!["run", "--rm", "searxng"]);
                assert_eq!(env["SEARXNG_BASE_URL"], "http://127.0.0.1:8080");
            }
            _ => panic!("stdio expected"),
        }
    }

    // A real stdio server implemented by re-invoking this test binary. The
    // helper exits before the harness when the env marker is present.
    #[test]
    fn mcp_test_server_helper() {
        if std::env::var_os("NATIVE_CODE_TEST_MCP_SERVER").is_none() {
            return;
        }
        let stdin = std::io::stdin();
        let mut out = std::io::stdout();
        for line in stdin.lock().lines().map_while(Result::ok) {
            let Ok(value) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let method = value["method"].as_str().unwrap_or("");
            let reply = match method {
                "initialize" => {
                    json!({"jsonrpc":"2.0","id":value["id"],"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"test-mcp","version":"1"}}})
                }
                "tools/list" => {
                    json!({"jsonrpc":"2.0","id":value["id"],"result":{"tools":[{"name":"ping","description":"Ping","inputSchema":{"type":"object"}}]}})
                }
                _ => continue,
            };
            let _ = writeln!(out, "{reply}");
            let _ = out.flush();
        }
        std::process::exit(0);
    }

    #[test]
    fn real_stdio_handshake_reports_tools() {
        let exe = std::env::current_exe().unwrap();
        let def = McpServerDef {
            name: "local-test".into(),
            enabled: true,
            description: None,
            transport: McpTransport::Stdio {
                command: exe.to_string_lossy().into_owned(),
                args: vec![
                    "--exact".into(),
                    "mcp_registry::tests::mcp_test_server_helper".into(),
                    "--nocapture".into(),
                ],
                env: BTreeMap::from([("NATIVE_CODE_TEST_MCP_SERVER".into(), "1".into())]),
                cwd: None,
            },
            timeout_ms: Some(10_000),
            tool_loading: ToolLoading::Lazy,
        }
        .normalize()
        .unwrap();
        let health = test_server(&def);
        assert!(health.ok, "handshake failed: {:?}", health.error);
        assert_eq!(health.tools, 1);
        assert!(cached_health(&def).is_some());
        clear_health_cache();
        assert!(cached_health(&def).is_none());
    }

    #[test]
    fn real_http_handshake_reports_tools_and_session_header() {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming().take(3).flatten() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                let _ = reader.read_line(&mut request_line);
                let mut length = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    let lower = line.to_ascii_lowercase();
                    if let Some(value) = lower.strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap_or(0);
                    }
                    if line == "\n" || line == "\r\n" {
                        break;
                    }
                }
                let mut body = vec![0u8; length];
                let _ = reader.read_exact(&mut body);
                let value: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                let method = value["method"].as_str().unwrap_or("");
                let (status, payload) = if method == "initialize" {
                    (
                        "200 OK",
                        json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"test","version":"1"}}}).to_string(),
                    )
                } else if method == "tools/list" {
                    (
                        "200 OK",
                        json!({"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"a"},{"name":"b"}]}}).to_string(),
                    )
                } else {
                    ("202 Accepted", String::new())
                };
                let mut stream = stream;
                let extra = if method == "initialize" {
                    "Mcp-Session-Id: s-1\r\n"
                } else {
                    ""
                };
                let _ = stream.write_all(
                    format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                        payload.len()
                    )
                    .as_bytes(),
                );
                let _ = stream.flush();
            }
        });
        let def = McpServerDef {
            name: "http-test".into(),
            enabled: true,
            description: None,
            transport: McpTransport::Http {
                url: format!("http://{addr}/mcp"),
                headers: BTreeMap::from([("Authorization".into(), "Bearer test-token".into())]),
            },
            timeout_ms: Some(5_000),
            tool_loading: ToolLoading::Lazy,
        };
        let health = test_server(&def);
        assert!(health.ok, "handshake failed: {:?}", health.error);
        assert_eq!(health.tools, 2);
    }

    #[test]
    fn tool_loading_and_lazy_switch_keep_version_one_files_backward_compatible() {
        let legacy: McpRegistry = serde_json::from_value(json!({
            "version": 1,
            "enabled": true,
            "servers": [{
                "name": "old",
                "enabled": true,
                "transport": {"type": "http", "url": "http://127.0.0.1:1/mcp"}
            }]
        }))
        .unwrap();
        assert!(legacy.lazy_tools, "missing lazyTools defaults to on");
        assert_eq!(legacy.servers[0].tool_loading, ToolLoading::Lazy);
        let validated = legacy.validate().unwrap();
        assert_eq!(validated.version, VERSION);
        assert_eq!(public_json(&validated.servers[0])["toolLoading"], "lazy");
        assert_eq!(registry_json(&validated)["lazyTools"], true);
        // Future registry versions are still rejected.
        let future: McpRegistry =
            serde_json::from_value(json!({"version": VERSION + 1, "servers": []})).unwrap();
        assert!(future.validate().is_err());
        // Eager override and global off round-trip without bumping VERSION.
        let mut registry = McpRegistry {
            lazy_tools: false,
            ..Default::default()
        };
        let mut eager = stdio("eager", "docker");
        eager.tool_loading = ToolLoading::Eager;
        registry.add(eager).unwrap();
        let encoded = serde_json::to_string(&registry).unwrap();
        assert!(encoded.contains("\"toolLoading\":\"eager\""));
        assert!(encoded.contains("\"lazyTools\":false"));
        let decoded: McpRegistry = serde_json::from_str(&encoded).unwrap();
        assert!(!decoded.lazy_tools);
        assert_eq!(decoded.servers[0].tool_loading, ToolLoading::Eager);
        let parsed = parse_server_input(
            &json!({
                "server": {
                    "name": "eager-http",
                    "enabled": true,
                    "toolLoading": "eager",
                    "transport": {"type": "http", "url": "http://127.0.0.1:1/mcp"}
                }
            }),
            None,
        )
        .unwrap();
        assert_eq!(parsed.tool_loading, ToolLoading::Eager);
    }
}
