//! Native Code's own control layer for agent turns, independent of the
//! underlying CLI/harness:
//!
//! - effective MCP servers (registry + internal bridges + non-colliding CLI
//!   servers), injected ephemerally per harness and turn;
//! - unified skills (Native Code library + project/user discovery), exposed
//!   through each harness's native mechanism or a compact catalog;
//! - unified instructions (global Settings + project AGENTS.md/CLAUDE.md/
//!   .cursorrules + Bot rules as before), deduplicated per harness.
//!
//! Nothing here writes to a CLI's user configuration or to the project.
use crate::mcp_registry::{self, McpServerDef, ResolvedTransport, ToolLoading};
use crate::provider::Kind;
use crate::skills::{self, library, DiscoveredSkill};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{LazyLock, RwLock};

const MAX_INSTRUCTIONS_PER_FILE: usize = 128 * 1024;
const MAX_INSTRUCTIONS_TOTAL: usize = 192 * 1024;
const MAX_GLOBAL_INSTRUCTIONS: usize = 32 * 1024;
const MAX_CATALOG_SKILLS: usize = 64;
const MAX_CATALOG_DESCRIPTION: usize = 240;
/// Total character budget for the skills catalog in a system prompt. If the
/// listed skills would exceed it, descriptions shrink and then the tail is
/// replaced by a count so the catalog cannot crowd out instructions.
const MAX_CATALOG_CHARS: usize = 16 * 1024;
const MIN_CATALOG_DESCRIPTION: usize = 40;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControlPrefs {
    /// Global instructions edited in Settings.
    pub global_instructions: String,
    /// Whether project instruction files are discovered and injected.
    pub project_instructions: bool,
    /// Skills hidden globally in Settings (paths).
    pub disabled_skill_paths: Vec<String>,
}

impl Default for ControlPrefs {
    fn default() -> Self {
        Self {
            global_instructions: String::new(),
            project_instructions: true,
            disabled_skill_paths: Vec::new(),
        }
    }
}

impl ControlPrefs {
    fn enabled_project(&self) -> bool {
        self.project_instructions
    }
}

static PREFS: LazyLock<RwLock<ControlPrefs>> = LazyLock::new(|| {
    RwLock::new(ControlPrefs {
        global_instructions: String::new(),
        project_instructions: true,
        disabled_skill_paths: Vec::new(),
    })
});
static DATA_DIR: LazyLock<RwLock<Option<PathBuf>>> = LazyLock::new(|| RwLock::new(None));

pub fn set_global_prefs(prefs: ControlPrefs) {
    if let Ok(mut slot) = PREFS.write() {
        *slot = prefs;
    }
}

pub fn global_prefs() -> ControlPrefs {
    PREFS.read().map(|prefs| prefs.clone()).unwrap_or_default()
}

/// Registers the app data folder used for the MCP registry and content-
/// addressed staging (instructions, skills, per-turn extensions).
pub fn init_global(data_dir: &Path) {
    mcp_registry::init_global(data_dir);
    if let Ok(mut slot) = DATA_DIR.write() {
        *slot = Some(data_dir.to_path_buf());
    }
}

pub fn data_dir() -> Option<PathBuf> {
    DATA_DIR.read().ok().and_then(|slot| slot.clone())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControlSkill {
    pub name: String,
    pub description: String,
    pub path: String,
    pub scope: String,
    pub source: String,
}

impl From<DiscoveredSkill> for ControlSkill {
    fn from(skill: DiscoveredSkill) -> Self {
        Self {
            name: skill.name,
            description: skill.description,
            path: skill.path,
            scope: skill.scope,
            source: skill.source,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ControlMcpServer {
    pub name: String,
    pub description: Option<String>,
    pub transport: ResolvedTransport,
    pub timeout_ms: u64,
    /// Per-server loading preference from Settings → MCP.
    pub tool_loading: ToolLoading,
}

impl ControlMcpServer {
    pub fn from_def(def: &McpServerDef, transport: ResolvedTransport) -> Self {
        Self {
            name: def.name.clone(),
            description: def.description.clone(),
            transport,
            timeout_ms: def.timeout_ms.unwrap_or(mcp_registry::DEFAULT_TIMEOUT_MS),
            tool_loading: def.tool_loading,
        }
    }
}

/// The prepared per-turn control payload. Ephemeral: stored in `Settings` with
/// `#[serde(skip)]`, never persisted with the conversation.
#[derive(Clone, Debug, Default)]
pub struct TurnControl {
    pub mcp: Vec<ControlMcpServer>,
    pub skills: Vec<ControlSkill>,
    /// Ready-to-inject instructions for this harness (already deduplicated and
    /// including the skills catalog where the harness uses catalog mode).
    pub instructions: String,
    pub warnings: Vec<String>,
    pub data_dir: Option<PathBuf>,
    /// Global lazy loading switch from Settings → MCP (default on). When off,
    /// every harness receives registry servers directly, as before.
    pub lazy_mcp: bool,
}

impl TurnControl {
    pub fn is_empty(&self) -> bool {
        self.mcp.is_empty() && self.skills.is_empty() && self.instructions.trim().is_empty()
    }

    /// Whether any active registry server wants deferred tool loading.
    pub fn has_lazy_mcp(&self) -> bool {
        self.lazy_mcp && self.mcp.iter().any(|server| server.tool_loading.is_lazy())
    }
}

/// Whether this harness consumes a compact skills catalog in its system
/// prompt instead of loading skill files. File-based harnesses (OpenCode, Pi,
/// omp) receive the effective skills through their own explicit mechanism.
pub fn uses_skills_catalog(kind: Kind) -> bool {
    kind == Kind::Claude || kind == Kind::Codex || kind.is_acp()
}

/// Reads project instruction files (`AGENTS.md`, `CLAUDE.md`, `.cursorrules`)
/// from the current directory up to the repository root (inclusive), returning
/// outermost-first so nearer files read as more specific. Duplicate contents
/// are dropped, even across different filenames.
fn discover_project_instructions(cwd: &Path) -> Vec<(PathBuf, &'static str, String)> {
    let mut directories = Vec::new();
    let mut current = cwd.to_path_buf();
    let home = crate::scm::shell::dirs_home().map(PathBuf::from);
    for _ in 0..16 {
        directories.push(current.clone());
        if current.join(".git").exists() {
            break;
        }
        let Some(parent) = current.parent() else {
            break;
        };
        if home.as_deref() == Some(parent) || parent == current {
            break;
        }
        current = parent.to_path_buf();
    }
    directories.reverse();
    let mut seen_content = HashSet::new();
    let mut seen_paths = HashSet::new();
    let mut out = Vec::new();
    let mut total = 0usize;
    for directory in directories {
        for (file, label) in [
            ("AGENTS.md", "agents"),
            ("CLAUDE.md", "claude"),
            (".cursorrules", "cursor"),
        ] {
            let path = directory.join(file);
            let canonical = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if !seen_paths.insert(canonical) {
                continue;
            }
            let Ok(metadata) = std::fs::metadata(&path) else {
                continue;
            };
            if !metadata.is_file() || metadata.len() > MAX_INSTRUCTIONS_PER_FILE as u64 {
                continue;
            }
            let Ok(raw) = std::fs::read_to_string(&path) else {
                continue;
            };
            let content = raw.replace("\r\n", "\n").replace('\r', "\n");
            let content = content.trim();
            if content.is_empty() {
                continue;
            }
            let digest = content_hash(content);
            if !seen_content.insert(digest) {
                continue;
            }
            let remaining = MAX_INSTRUCTIONS_TOTAL.saturating_sub(total);
            if remaining == 0 {
                break;
            }
            let truncated = content.len() > remaining;
            let piece = if truncated {
                format!(
                    "{}\n\n[truncated by Native Code]",
                    limit_chars(content, remaining)
                )
            } else {
                content.to_owned()
            };
            total += piece.len();
            out.push((path, label, piece));
        }
    }
    out
}

/// Preview of the project instructions Native Code would inject for `cwd`:
/// file headings plus contents, already deduplicated by content.
pub fn preview_project_instructions(cwd: &str) -> String {
    let cwd_path = Path::new(cwd);
    let files = discover_project_instructions(cwd_path);
    if files.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    for (path, _label, content) in files {
        out.push_str(&format!(
            "### {}\n{}\n\n",
            project_label(cwd_path, &path),
            content
        ));
    }
    out.trim_end().to_owned()
}

fn content_hash(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    format!("{:x}", hasher.finalize())
}

fn limit_chars(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes;
    while !text.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    text[..end].to_owned()
}

fn project_label(cwd: &Path, path: &Path) -> String {
    path.strip_prefix(cwd)
        .ok()
        .filter(|relative| !relative.as_os_str().is_empty())
        .or_else(|| path.file_name().map(Path::new))
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|| path.display().to_string())
}

fn harness_reads_natively(kind: Kind, label: &str) -> bool {
    match kind {
        Kind::Claude => label == "claude",
        Kind::Codex | Kind::OpenCode => label == "agents",
        _ => false,
    }
}

/// Compact skills catalog: name + description + exact SKILL.md path so the
/// model loads the body only when a task matches.
pub fn skills_catalog(skills: &[ControlSkill]) -> String {
    if skills.is_empty() {
        return String::new();
    }
    let header = "## Native Code skills\nWhen a task matches one of these skills, read its SKILL.md file before acting; load only the skills you need.\n";
    let listed = skills.len().min(MAX_CATALOG_SKILLS);
    let rows: Vec<(String, String, String)> = skills[..listed]
        .iter()
        .map(|skill| {
            (
                skill.name.clone(),
                skill
                    .description
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" "),
                skill.path.clone(),
            )
        })
        .collect();
    // Per-description cap chosen so all listed entries fit the total budget
    // whenever possible; the tail is dropped with an explicit count if even a
    // minimal description does not leave room.
    let fixed = header.chars().count()
        + rows
            .iter()
            .map(|(name, _, path)| name.chars().count() + path.chars().count() + 10)
            .sum::<usize>();
    let available = MAX_CATALOG_CHARS.saturating_sub(fixed);
    let description_cap = if rows.is_empty() {
        MAX_CATALOG_DESCRIPTION
    } else {
        (available / rows.len()).clamp(MIN_CATALOG_DESCRIPTION, MAX_CATALOG_DESCRIPTION)
    };
    let mut out = String::from(header);
    let mut used = fixed;
    let mut shown = 0usize;
    for (index, (name, description, path)) in rows.iter().enumerate() {
        let description = limit_chars(description, description_cap);
        let line = format!("- **{name}**: {description} — `{path}`\n");
        if used + line.chars().count() > MAX_CATALOG_CHARS && index > 0 {
            break;
        }
        used += line.chars().count();
        out.push_str(&line);
        shown += 1;
    }
    let remaining = skills.len().saturating_sub(shown);
    if remaining > 0 {
        out.push_str(&format!(
            "\n({remaining} more skills exist; use / to search in Native Code.)\n"
        ));
    }
    out
}

/// Composes the instruction block for one harness. Native files the harness
/// already reads on its own are omitted to avoid duplicates; Pi/omp disable
/// their native context discovery and receive every file.
pub fn compose_instructions(
    kind: Kind,
    prefs: &ControlPrefs,
    cwd: &Path,
    skills: &[ControlSkill],
    include_catalog: bool,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    let global = prefs.global_instructions.trim();
    if !global.is_empty() {
        let global = limit_chars(global, MAX_GLOBAL_INSTRUCTIONS);
        parts.push(format!("## Native Code global instructions\n{global}"));
    }
    if prefs.enabled_project() {
        let mut project = String::new();
        for (path, label, content) in discover_project_instructions(cwd) {
            if harness_reads_natively(kind, label) {
                continue;
            }
            project.push_str(&format!(
                "### Project instructions: {}\n{content}\n\n",
                project_label(cwd, &path)
            ));
        }
        if !project.trim().is_empty() {
            parts.push(format!(
                "## Native Code project instructions\n{}",
                project.trim_end()
            ));
        }
    }
    if include_catalog {
        let catalog = skills_catalog(skills);
        if !catalog.is_empty() {
            parts.push(catalog);
        }
    }
    if parts.is_empty() {
        return String::new();
    }
    format!(
        "<native_code_control>\nNative Code's control layer supplies these instructions and skills for every harness. When they conflict with the underlying CLI's own files, Native Code's definitions win.\n\n{}\n</native_code_control>",
        parts.join("\n\n")
    )
}

/// Discovers the effective skills for a turn: Native Code library + project
/// and user roots, deduped by name (project/personal/harness first, library
/// last — see docs/SKILLS.md), minus globally disabled paths and the Bot's
/// disabled skill names.
pub fn effective_skills(
    cwd: &str,
    prefs: &ControlPrefs,
    disabled_skills: &[String],
    library_root: Option<&Path>,
) -> Result<Vec<ControlSkill>, String> {
    let disabled =
        (!prefs.disabled_skill_paths.is_empty()).then(|| prefs.disabled_skill_paths.clone());
    let list = skills::list_skills_with_library(cwd.to_owned(), disabled, library_root)?;
    Ok(list
        .into_iter()
        .filter(|skill| !disabled_skills.iter().any(|name| name == &skill.name))
        .map(ControlSkill::from)
        .collect())
}

fn active_mcp(
    registry_path: Option<&Path>,
    warnings: &mut Vec<String>,
) -> (Vec<ControlMcpServer>, bool) {
    let registry = match registry_path {
        Some(path) => match mcp_registry::load_at(path) {
            Ok(registry) => registry,
            Err(error) => {
                warnings.push(error);
                return (Vec::new(), true);
            }
        },
        None => match mcp_registry::load(None) {
            Ok(registry) => registry,
            Err(error) => {
                warnings.push(error);
                return (Vec::new(), true);
            }
        },
    };
    let lazy_mcp = registry.lazy_tools;
    let mut servers = Vec::new();
    for def in registry.active_servers() {
        match mcp_registry::resolve_transport(&def.transport) {
            Ok(transport) => {
                servers.push(ControlMcpServer::from_def(&def, transport));
            }
            Err(error) => warnings.push(format!("MCP server {} skipped: {error}", def.name)),
        }
    }
    (servers, lazy_mcp)
}

/// The MCP servers turned on in Settings, with their credentials, and why any
/// of them had to be left out. They stay inside this process.
pub fn active_servers() -> (Vec<ControlMcpServer>, Vec<String>) {
    let mut warnings = Vec::new();
    let (servers, _) = active_mcp(None, &mut warnings);
    (servers, warnings)
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ControlRoots<'a> {
    pub registry: Option<&'a Path>,
    pub library: Option<&'a Path>,
    pub data_dir: Option<&'a Path>,
}

/// Prepares the control payload for a turn using explicit roots (tests).
pub fn prepare_turn_with(
    kind: Kind,
    cwd: &str,
    disabled_skills: &[String],
    prefs: &ControlPrefs,
    roots: ControlRoots<'_>,
    text_only: bool,
) -> TurnControl {
    if text_only {
        return TurnControl::default();
    }
    let mut warnings = Vec::new();
    let (mcp, lazy_mcp) = active_mcp(roots.registry, &mut warnings);
    let skills = match effective_skills(cwd, prefs, disabled_skills, roots.library) {
        Ok(skills) => skills,
        Err(error) => {
            warnings.push(format!("Skills discovery failed: {error}"));
            Vec::new()
        }
    };
    let instructions = compose_instructions(
        kind,
        prefs,
        Path::new(cwd),
        &skills,
        uses_skills_catalog(kind),
    );
    TurnControl {
        mcp,
        skills,
        instructions,
        warnings,
        data_dir: roots.data_dir.map(Path::to_path_buf),
        lazy_mcp,
    }
}

/// Production entry point used by the turn runtime.
pub fn prepare_turn(
    kind: Kind,
    cwd: &str,
    disabled_skills: &[String],
    text_only: bool,
) -> TurnControl {
    let prefs = global_prefs();
    let registry = mcp_registry::global_path();
    let library_root = library::global_root();
    let data_dir = data_dir();
    prepare_turn_with(
        kind,
        cwd,
        disabled_skills,
        &prefs,
        ControlRoots {
            registry: registry.as_deref(),
            library: library_root.as_deref(),
            data_dir: data_dir.as_deref(),
        },
        text_only,
    )
}

/// Production entry point for turns that may use connected apps: the direct
/// MCP servers (GitHub, Google Workspace, Cloudflare, ...) join the registry
/// servers only when the `connectors` capability is on. A missing connectors
/// service or unresolved credentials leave the turn unchanged.
pub fn prepare_turn_for_runtime(
    kind: Kind,
    cwd: &str,
    disabled_skills: &[String],
    text_only: bool,
    connected_apps: bool,
) -> TurnControl {
    let mut control = prepare_turn(kind, cwd, disabled_skills, text_only);
    if !text_only && connected_apps {
        let service = crate::connectors::global();
        include_direct_connectors(&mut control, service.as_deref());
    }
    control
}

/// Appends the direct MCP servers of connected apps to a prepared turn.
/// Registry servers keep precedence on name collisions, so the same server is
/// never injected twice; without a service the control payload is unchanged.
pub fn include_direct_connectors(
    control: &mut TurnControl,
    service: Option<&crate::connectors::ConnectorsService>,
) {
    let Some(service) = service else { return };
    for server in crate::connectors_bridge::direct_control_servers(service) {
        if !control.mcp.iter().any(|known| known.name == server.name) {
            control.mcp.push(server);
        }
    }
}

// ---------------------------------------------------------------------------
// Ephemeral env bindings and per-harness payloads
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerBindings {
    /// (env key, generated env var name)
    pub env: Vec<(String, String)>,
    /// (header name, generated env var name)
    pub headers: Vec<(String, String)>,
}

pub(crate) fn env_slug(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect()
}

pub fn bindings(server: &ControlMcpServer) -> ServerBindings {
    let slug = env_slug(&server.name);
    match &server.transport {
        ResolvedTransport::Stdio { env, .. } => ServerBindings {
            env: env
                .iter()
                .enumerate()
                .map(|(index, (key, _))| {
                    (key.clone(), format!("NATIVE_CODE_MCP_{slug}_ENV_{index}"))
                })
                .collect(),
            headers: Vec::new(),
        },
        ResolvedTransport::Http { headers, .. } => ServerBindings {
            env: Vec::new(),
            headers: headers
                .iter()
                .enumerate()
                .map(|(index, (name, _))| {
                    (
                        name.clone(),
                        format!("NATIVE_CODE_MCP_{slug}_HEADER_{index}"),
                    )
                })
                .collect(),
        },
    }
}

/// Sets generated environment variables on the provider command (values never
/// appear in argv/config arguments) and returns their names.
pub fn apply_bindings(command: &mut Command, server: &ControlMcpServer) -> ServerBindings {
    let bindings = bindings(server);
    match &server.transport {
        ResolvedTransport::Stdio { env, .. } => {
            for (index, (_, value)) in env.iter().enumerate() {
                command.env(&bindings.env[index].1, value);
            }
        }
        ResolvedTransport::Http { headers, .. } => {
            for (index, (_, value)) in headers.iter().enumerate() {
                command.env(&bindings.headers[index].1, value);
            }
        }
    }
    bindings
}

fn env_ref(name: &str) -> String {
    format!("${{{name}}}")
}

fn opencode_ref(name: &str) -> String {
    format!("{{env:{name}}}")
}

/// Claude's `--mcp-config` server entry, with values referenced through
/// `${ENV}` (Claude expands them; the actual values live in the child env).
pub fn claude_server(server: &ControlMcpServer, bindings: &ServerBindings) -> serde_json::Value {
    match &server.transport {
        ResolvedTransport::Stdio {
            command,
            args,
            env,
            cwd,
        } => {
            let mut entry = serde_json::json!({
                "type": "stdio",
                "command": command,
                "args": args,
            });
            if !env.is_empty() {
                let mut values = serde_json::Map::new();
                for (key, _) in env {
                    let env_name = bindings
                        .env
                        .iter()
                        .find(|(k, _)| k == key)
                        .map(|(_, name)| name.as_str())
                        .unwrap_or_default();
                    values.insert(key.clone(), serde_json::json!(env_ref(env_name)));
                }
                entry["env"] = values.into();
            }
            if let Some(cwd) = cwd {
                entry["cwd"] = cwd.clone().into();
            }
            entry
        }
        ResolvedTransport::Http { url, headers } => {
            let mut entry = serde_json::json!({"type": "http", "url": url});
            if !headers.is_empty() {
                let mut values = serde_json::Map::new();
                for (name, _) in headers {
                    let env_name = bindings
                        .headers
                        .iter()
                        .find(|(k, _)| k == name)
                        .map(|(_, name)| name.as_str())
                        .unwrap_or_default();
                    values.insert(name.clone(), serde_json::json!(env_ref(env_name)));
                }
                entry["headers"] = values.into();
            }
            entry
        }
    }
}

/// Codex `-c mcp_servers.<name>.*` arguments plus process env bindings.
pub fn configure_codex(command: &mut Command, servers: &[ControlMcpServer]) {
    for server in servers {
        let bindings = apply_bindings(command, server);
        let name = &server.name;
        match &server.transport {
            ResolvedTransport::Stdio {
                command: executable,
                args,
                env,
                cwd,
            } => {
                let mut pairs = vec![
                    ("command", serde_json::json!(executable)),
                    ("args", serde_json::json!(args)),
                ];
                if let Some(cwd) = cwd {
                    pairs.push(("cwd", serde_json::json!(cwd)));
                }
                if !env.is_empty() {
                    pairs.push((
                        "env_vars",
                        serde_json::json!(bindings
                            .env
                            .iter()
                            .map(|(_, env_name)| env_name.clone())
                            .collect::<Vec<_>>()),
                    ));
                }
                if server.timeout_ms != mcp_registry::DEFAULT_TIMEOUT_MS {
                    pairs.push((
                        "tool_timeout_sec",
                        serde_json::json!(server.timeout_ms.div_ceil(1_000)),
                    ));
                }
                for (key, value) in pairs {
                    command.args(["-c", &format!("mcp_servers.{name}.{key}={value}")]);
                }
            }
            ResolvedTransport::Http { url, headers } => {
                command.args([
                    "-c",
                    &format!("mcp_servers.{name}.url={}", serde_json::json!(url)),
                ]);
                if !headers.is_empty() {
                    let mut map = serde_json::Map::new();
                    for (header, _) in headers {
                        let env_name = bindings
                            .headers
                            .iter()
                            .find(|(k, _)| k == header)
                            .map(|(_, name)| name.clone())
                            .unwrap_or_default();
                        map.insert(header.clone(), serde_json::json!(env_name));
                    }
                    command.args([
                        "-c",
                        &format!(
                            "mcp_servers.{name}.env_http_headers={}",
                            serde_json::Value::Object(map)
                        ),
                    ]);
                }
            }
        }
    }
}

/// ACP `mcpServers` entry for `session/new|load`.
pub fn acp_server(server: &ControlMcpServer) -> serde_json::Value {
    match &server.transport {
        ResolvedTransport::Stdio {
            command,
            args,
            env,
            cwd,
        } => {
            let mut entry = serde_json::json!({
                "name": server.name,
                "command": command,
                "args": args,
                "env": env.iter().map(|(name, value)| serde_json::json!({"name": name, "value": value})).collect::<Vec<_>>(),
            });
            if let Some(cwd) = cwd {
                entry["cwd"] = cwd.clone().into();
            }
            entry
        }
        ResolvedTransport::Http { url, headers } => serde_json::json!({
            "type": "http",
            "name": server.name,
            "url": url,
            "headers": headers.iter().map(|(name, value)| serde_json::json!({"name": name, "value": value})).collect::<Vec<_>>(),
        }),
    }
}

/// OpenCode inline config (`OPENCODE_CONFIG_CONTENT`): MCP map, staged skills
/// directory and staged instructions file. v2 nests servers under `mcp.servers`.
pub fn opencode_config(
    control: &TurnControl,
    v2: bool,
    skills_stage: Option<&Path>,
    instructions_file: Option<&Path>,
) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    for server in &control.mcp {
        let bindings = bindings(server);
        let mut entry = match &server.transport {
            ResolvedTransport::Stdio {
                command,
                args,
                env,
                cwd,
            } => {
                let mut command_line = Vec::with_capacity(args.len() + 1);
                command_line.push(command.clone());
                command_line.extend(args.iter().cloned());
                let mut entry = serde_json::json!({
                    "type": "local",
                    "command": command_line,
                });
                if !env.is_empty() {
                    let mut environment = serde_json::Map::new();
                    for (key, _) in env {
                        let env_name = bindings
                            .env
                            .iter()
                            .find(|(k, _)| k == key)
                            .map(|(_, name)| name.as_str())
                            .unwrap_or_default();
                        environment.insert(key.clone(), serde_json::json!(opencode_ref(env_name)));
                    }
                    entry["environment"] = environment.into();
                }
                if let Some(cwd) = cwd {
                    entry["cwd"] = cwd.clone().into();
                }
                entry
            }
            ResolvedTransport::Http { url, headers } => {
                let mut entry = serde_json::json!({
                    "type": "remote",
                    "url": url,
                });
                if !headers.is_empty() {
                    let mut values = serde_json::Map::new();
                    for (name, _) in headers {
                        let env_name = bindings
                            .headers
                            .iter()
                            .find(|(k, _)| k == name)
                            .map(|(_, name)| name.as_str())
                            .unwrap_or_default();
                        values.insert(name.clone(), serde_json::json!(opencode_ref(env_name)));
                    }
                    entry["headers"] = values.into();
                    entry["oauth"] = false.into();
                }
                entry
            }
        };
        if v2 {
            // OpenCode v2 Code Mode is the native deferred-tool mechanism.
            // Make the choice explicit per server so eager servers and the
            // global "load on demand" switch behave as configured.
            let lazy = control.lazy_mcp && server.tool_loading.is_lazy();
            entry["codemode"] = serde_json::Value::Bool(lazy);
        }
        map.insert(server.name.clone(), entry);
    }
    let mut config = serde_json::Map::new();
    if !map.is_empty() {
        if v2 {
            config.insert("mcp".into(), serde_json::json!({"servers": map}));
        } else {
            config.insert("mcp".into(), serde_json::Value::Object(map));
        }
    }
    if let Some(stage) = skills_stage {
        config.insert(
            "skills".into(),
            serde_json::json!([stage.to_string_lossy()]),
        );
    }
    if let Some(file) = instructions_file {
        config.insert(
            "instructions".into(),
            serde_json::json!([file.to_string_lossy()]),
        );
    }
    serde_json::Value::Object(config)
}

/// Pi extension source: registers each effective server for this process only.
/// File-configured `mcp.json` servers still win in Pi on a name collision; the
/// Settings → MCP page surfaces that collision so the user can import it.
pub fn pi_extension_js(servers: &[ControlMcpServer]) -> String {
    let mut out = String::from(
        "// Generated by Native Code for one provider process; not installed anywhere.\nexport default function (pi) {\n",
    );
    for server in servers {
        let bindings = bindings(server);
        let config = match &server.transport {
            ResolvedTransport::Stdio {
                command,
                args,
                env,
                cwd,
            } => {
                let mut config = serde_json::json!({
                    "command": command,
                    "args": args,
                });
                if !env.is_empty() {
                    let mut values = serde_json::Map::new();
                    for (key, _) in env {
                        let env_name = bindings
                            .env
                            .iter()
                            .find(|(k, _)| k == key)
                            .map(|(_, name)| name.as_str())
                            .unwrap_or_default();
                        values.insert(key.clone(), serde_json::json!(env_ref(env_name)));
                    }
                    config["env"] = values.into();
                }
                if let Some(cwd) = cwd {
                    config["cwd"] = cwd.clone().into();
                }
                config
            }
            ResolvedTransport::Http { url, headers } => {
                let mut config = serde_json::json!({"url": url});
                if !headers.is_empty() {
                    let mut values = serde_json::Map::new();
                    for (name, _) in headers {
                        let env_name = bindings
                            .headers
                            .iter()
                            .find(|(k, _)| k == name)
                            .map(|(_, name)| name.as_str())
                            .unwrap_or_default();
                        values.insert(name.clone(), serde_json::json!(env_ref(env_name)));
                    }
                    config["headers"] = values.into();
                }
                config
            }
        };
        out.push_str(&format!(
            "  pi.registerMcpServer({}, {});\n",
            serde_json::Value::String(server.name.clone()),
            config
        ));
    }
    out.push_str("}\n");
    out
}

/// omp plugin `.mcp.json`: `${VAR}` references resolved by omp from its
/// process environment.
pub fn omp_mcp_json(servers: &[ControlMcpServer]) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    for server in servers {
        let bindings = bindings(server);
        let entry = match &server.transport {
            ResolvedTransport::Stdio {
                command,
                args,
                env,
                cwd,
            } => {
                let mut entry = serde_json::json!({
                    "command": command,
                    "args": args,
                });
                if !env.is_empty() {
                    let mut values = serde_json::Map::new();
                    for (key, _) in env {
                        let env_name = bindings
                            .env
                            .iter()
                            .find(|(k, _)| k == key)
                            .map(|(_, name)| name.as_str())
                            .unwrap_or_default();
                        values.insert(key.clone(), serde_json::json!(env_ref(env_name)));
                    }
                    entry["env"] = values.into();
                }
                if let Some(cwd) = cwd {
                    entry["cwd"] = cwd.clone().into();
                }
                entry
            }
            ResolvedTransport::Http { url, headers } => {
                let mut entry = serde_json::json!({"type": "http", "url": url});
                if !headers.is_empty() {
                    let mut values = serde_json::Map::new();
                    for (name, _) in headers {
                        let env_name = bindings
                            .headers
                            .iter()
                            .find(|(k, _)| k == name)
                            .map(|(_, name)| name.as_str())
                            .unwrap_or_default();
                        values.insert(name.clone(), serde_json::json!(env_ref(env_name)));
                    }
                    entry["headers"] = values.into();
                }
                entry
            }
        };
        map.insert(server.name.clone(), entry);
    }
    serde_json::json!({"mcpServers": map})
}

// ---------------------------------------------------------------------------
// Content-addressed staging under <data>/control (never in the project)
// ---------------------------------------------------------------------------

fn control_root(data_dir: &Path) -> PathBuf {
    data_dir.join("control")
}

pub(crate) fn write_restricted(path: &Path, content: &[u8]) -> Result<(), String> {
    if path.exists() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(path) {
        Ok(mut file) => file.write_all(content).map_err(|e| e.to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

/// Writes an instructions file under `<data>/control/text/<label>-<hash>.md`.
pub fn stage_instructions(
    data_dir: &Path,
    label: &str,
    instructions: &str,
) -> Result<PathBuf, String> {
    if instructions.trim().is_empty() {
        return Err("No instructions to stage".into());
    }
    let digest = content_hash(instructions);
    let label: String = label
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let path = control_root(data_dir)
        .join("text")
        .join(format!("{label}-{}.md", &digest[..16]));
    write_restricted(&path, instructions.as_bytes())?;
    Ok(path)
}

/// Deterministic staging directory for a harness's MCP payload (Pi extension,
/// omp plugin folder). Content is derived from server names and transports
/// with values referenced through environment variables.
pub fn stage_mcp_payload(
    data_dir: &Path,
    harness: &str,
    payload: &str,
    filename: &str,
    extra: &[(&str, &str)],
) -> Result<PathBuf, String> {
    let digest = content_hash(payload);
    let dir = control_root(data_dir)
        .join("mcp")
        .join(format!("{harness}-{}", &digest[..16]));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    write_restricted(&dir.join(filename), payload.as_bytes())?;
    for (name, content) in extra {
        write_restricted(&dir.join(name), content.as_bytes())?;
    }
    Ok(dir)
}

fn copy_skill_tree(
    source: &Path,
    target: &Path,
    files: &mut usize,
    bytes: &mut usize,
) -> Result<(), String> {
    std::fs::create_dir_all(target).map_err(|e| e.to_string())?;
    let mut entries: Vec<_> = std::fs::read_dir(source)
        .map_err(|e| e.to_string())?
        .flatten()
        .collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry.file_name();
        let name_lossy = name.to_string_lossy();
        if name_lossy.starts_with('.') || name_lossy == "node_modules" {
            continue;
        }
        let path = entry.path();
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.file_type().is_symlink() {
            continue;
        }
        if metadata.is_dir() {
            copy_skill_tree(&path, &target.join(&*name_lossy), files, bytes)?;
        } else if metadata.is_file() {
            if *files >= 128
                || metadata.len() > 256 * 1024
                || *bytes + metadata.len() as usize > 2 * 1024 * 1024
            {
                continue;
            }
            let content = std::fs::read(&path).map_err(|e| e.to_string())?;
            *files += 1;
            *bytes += content.len();
            write_restricted(&target.join(&*name_lossy), &content)?;
        }
    }
    Ok(())
}

/// Materializes the effective skills into a content-addressed directory under
/// `<data>/control/skills-<hash>/<name>/` for OpenCode's explicit `skills`
/// list. Copying is bounded (128 files, 256 KiB each, 2 MiB total) and never
/// follows symlinks.
pub fn stage_skills(data_dir: &Path, skills: &[ControlSkill]) -> Result<Option<PathBuf>, String> {
    if skills.is_empty() {
        return Ok(None);
    }
    let mut hasher = Sha256::new();
    let mut sources: Vec<(String, PathBuf)> = Vec::new();
    for skill in skills {
        let skill_file = Path::new(&skill.path);
        let dir = skill_file.parent().unwrap_or(skill_file).to_path_buf();
        let body = std::fs::read(skill_file).unwrap_or_default();
        hasher.update(skill.name.as_bytes());
        hasher.update(b"\0");
        hasher.update(&body);
        hasher.update(b"\0");
        let folder: String = skill
            .name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        sources.push((folder, dir));
    }
    let digest = format!("{:x}", hasher.finalize());
    let root = control_root(data_dir).join("skills").join(&digest[..16]);
    if root.exists() {
        return Ok(Some(root));
    }
    let temporary = control_root(data_dir)
        .join("skills")
        .join(format!(".tmp-{}", uuid::Uuid::new_v4().simple()));
    let mut files = 0usize;
    let mut bytes = 0usize;
    for (folder, source) in &sources {
        copy_skill_tree(source, &temporary.join(folder), &mut files, &mut bytes)?;
    }
    if let Some(parent) = root.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    match std::fs::rename(&temporary, &root) {
        Ok(()) => Ok(Some(root)),
        Err(_) if root.exists() => {
            let _ = std::fs::remove_dir_all(&temporary);
            Ok(Some(root))
        }
        Err(error) => {
            let _ = std::fs::remove_dir_all(&temporary);
            Err(error.to_string())
        }
    }
}

/// Removes staging entries older than `max_age` (called at app startup).
pub fn prune_staging(max_age: std::time::Duration) {
    let Some(data_dir) = data_dir() else {
        return;
    };
    let root = control_root(&data_dir);
    let Ok(entries) = std::fs::read_dir(&root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        let Ok(modified) = metadata.modified() else {
            continue;
        };
        if modified.elapsed().is_ok_and(|age| age > max_age) {
            if metadata.is_dir() {
                let _ = std::fs::remove_dir_all(&path);
            } else {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn server(name: &str) -> ControlMcpServer {
        ControlMcpServer {
            name: name.into(),
            description: Some("Test server".into()),
            transport: ResolvedTransport::Stdio {
                command: "docker".into(),
                args: vec!["run".into(), "--rm".into(), name.into()],
                env: vec![("API_TOKEN".into(), "secret-literal".into())],
                cwd: None,
            },
            timeout_ms: mcp_registry::DEFAULT_TIMEOUT_MS,
            tool_loading: ToolLoading::Lazy,
        }
    }

    fn http_server(name: &str) -> ControlMcpServer {
        ControlMcpServer {
            name: name.into(),
            description: None,
            transport: ResolvedTransport::Http {
                url: "https://example.test/mcp".into(),
                headers: vec![("Authorization".into(), "Bearer secret-literal".into())],
            },
            timeout_ms: mcp_registry::DEFAULT_TIMEOUT_MS,
            tool_loading: ToolLoading::Lazy,
        }
    }

    fn skill(name: &str, description: &str, path: &str) -> ControlSkill {
        ControlSkill {
            name: name.into(),
            description: description.into(),
            path: path.into(),
            scope: "project".into(),
            source: "agents".into(),
        }
    }

    #[test]
    fn claude_payload_references_env_instead_of_secrets() {
        let stdio = server("crawl4ai");
        let b = bindings(&stdio);
        let value = claude_server(&stdio, &b);
        let text = value.to_string();
        assert!(text.contains("${NATIVE_CODE_MCP_CRAWL4AI_ENV_0}"));
        assert!(!text.contains("secret-literal"));
        assert_eq!(value["command"], "docker");
        let http = http_server("searxng");
        let b = bindings(&http);
        let value = claude_server(&http, &b);
        assert_eq!(value["type"], "http");
        assert_eq!(
            value["headers"]["Authorization"],
            "${NATIVE_CODE_MCP_SEARXNG_HEADER_0}"
        );
        assert!(!value.to_string().contains("secret-literal"));
    }

    #[test]
    fn codex_args_use_env_bindings_and_no_literal_values() {
        let mut command = Command::new("codex");
        configure_codex(&mut command, &[server("crawl4ai"), http_server("searxng")]);
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let joined = args.join(" ");
        assert!(joined.contains("mcp_servers.crawl4ai.command=\"docker\""));
        assert!(
            joined.contains("mcp_servers.crawl4ai.env_vars=[\"NATIVE_CODE_MCP_CRAWL4AI_ENV_0\"]")
        );
        assert!(joined.contains("mcp_servers.searxng.url=\"https://example.test/mcp\""));
        assert!(joined
            .contains("env_http_headers={\"Authorization\":\"NATIVE_CODE_MCP_SEARXNG_HEADER_0\"}"));
        assert!(!joined.contains("secret-literal"));
        let env: HashMap<String, String> = command
            .get_envs()
            .filter_map(|(k, v)| {
                Some((
                    k.to_string_lossy().into_owned(),
                    v?.to_string_lossy().into_owned(),
                ))
            })
            .collect();
        assert_eq!(env["NATIVE_CODE_MCP_CRAWL4AI_ENV_0"], "secret-literal");
        assert_eq!(
            env["NATIVE_CODE_MCP_SEARXNG_HEADER_0"],
            "Bearer secret-literal"
        );
    }

    #[test]
    fn acp_and_opencode_payloads_include_servers_skills_and_instructions() {
        let control = TurnControl {
            mcp: vec![server("crawl4ai"), http_server("searxng")],
            skills: vec![skill("review", "Review code", "/skills/review/SKILL.md")],
            instructions: "do the thing".into(),
            warnings: Vec::new(),
            data_dir: None,
            lazy_mcp: false,
        };
        let acp = acp_server(&control.mcp[0]);
        assert_eq!(acp["name"], "crawl4ai");
        assert_eq!(acp["env"][0]["name"], "API_TOKEN");
        let acp_http = acp_server(&control.mcp[1]);
        assert_eq!(acp_http["type"], "http");
        assert_eq!(acp_http["headers"][0]["name"], "Authorization");

        let config = opencode_config(
            &control,
            true,
            Some(Path::new("/stage/skills")),
            Some(Path::new("/stage/instructions.md")),
        );
        assert_eq!(config["mcp"]["servers"]["crawl4ai"]["type"], "local");
        assert_eq!(
            config["mcp"]["servers"]["crawl4ai"]["environment"]["API_TOKEN"],
            "{env:NATIVE_CODE_MCP_CRAWL4AI_ENV_0}"
        );
        assert_eq!(config["mcp"]["servers"]["searxng"]["type"], "remote");
        assert_eq!(config["mcp"]["servers"]["searxng"]["oauth"], false);
        assert_eq!(config["skills"][0], "/stage/skills");
        assert_eq!(config["instructions"][0], "/stage/instructions.md");
        let v1 = opencode_config(&control, false, None, None);
        assert_eq!(v1["mcp"]["crawl4ai"]["type"], "local");
        assert!(v1.get("skills").is_none());
        // No literal secrets in the inline config.
        assert!(!config.to_string().contains("secret-literal"));
    }

    #[test]
    fn pi_and_omp_payloads_register_servers_without_literals() {
        let servers = vec![server("crawl4ai"), http_server("searxng")];
        let js = pi_extension_js(&servers);
        assert!(js.contains("pi.registerMcpServer(\"crawl4ai\""));
        assert!(js.contains("${NATIVE_CODE_MCP_CRAWL4AI_ENV_0}"));
        assert!(js.contains("${NATIVE_CODE_MCP_SEARXNG_HEADER_0}"));
        assert!(!js.contains("secret-literal"));
        let omp = omp_mcp_json(&servers);
        assert_eq!(omp["mcpServers"]["crawl4ai"]["command"], "docker");
        assert_eq!(
            omp["mcpServers"]["crawl4ai"]["env"]["API_TOKEN"],
            "${NATIVE_CODE_MCP_CRAWL4AI_ENV_0}"
        );
        assert_eq!(omp["mcpServers"]["searxng"]["type"], "http");
        assert!(!omp.to_string().contains("secret-literal"));
    }

    #[test]
    fn instructions_compose_precedence_dedupe_and_harness_skips() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("AGENTS.md"), "Root agents rules\n").unwrap();
        std::fs::write(root.join("CLAUDE.md"), "Shared duplicate\n").unwrap();
        std::fs::write(root.join(".cursorrules"), "Shared duplicate\n").unwrap();
        let child = root.join("sub");
        std::fs::create_dir_all(&child).unwrap();
        std::fs::write(child.join("AGENTS.md"), "Child agents rules\n").unwrap();
        std::fs::write(child.join("CLAUDE.md"), "Child claude rules\n").unwrap();
        // A .git marker stops ancestor discovery at this root.
        std::fs::create_dir_all(root.join(".git")).unwrap();

        let prefs = ControlPrefs {
            global_instructions: "Global rule".into(),
            project_instructions: true,
            disabled_skill_paths: Vec::new(),
        };
        let skills = vec![skill("review", "Review code", "/skills/review/SKILL.md")];

        let claude = compose_instructions(Kind::Claude, &prefs, &child, &skills, true);
        assert!(claude.starts_with("<native_code_control>"));
        assert!(claude.contains("Native Code global instructions\nGlobal rule"));
        // Claude reads CLAUDE.md itself; Native Code injects AGENTS.md.
        assert!(claude.contains("Root agents rules"));
        assert!(claude.contains("Child agents rules"));
        assert!(!claude.contains("Child claude rules"));
        assert!(
            !claude.contains("Shared duplicate"),
            "duplicate content dropped"
        );
        assert!(claude.contains("**review**: Review code — `/skills/review/SKILL.md`"));
        // Global precedes project, outer project precedes inner project, skills last.
        let global_at = claude.find("Global rule").unwrap();
        let root_at = claude.find("Root agents rules").unwrap();
        let child_at = claude.find("Child agents rules").unwrap();
        let skills_at = claude.find("Native Code skills").unwrap();
        assert!(global_at < root_at && root_at < child_at && child_at < skills_at);

        let codex = compose_instructions(Kind::Codex, &prefs, &child, &skills, true);
        // Codex already reads AGENTS.md; native layer injects CLAUDE.md/.cursorrules.
        assert!(!codex.contains("Root agents rules"));
        assert!(!codex.contains("Child agents rules"));
        assert!(codex.contains("Shared duplicate"));
        assert!(codex.contains("Child claude rules"));
        assert!(codex.contains("Native Code skills"));

        let pi = compose_instructions(Kind::Pi, &prefs, &child, &skills, false);
        // Pi runs with --no-context-files, so every project file is injected.
        assert!(pi.contains("Root agents rules"));
        assert!(pi.contains("Child agents rules"));
        assert!(pi.contains("Child claude rules"));
        assert!(
            !pi.contains("Native Code skills"),
            "Pi receives skill files explicitly"
        );

        let disabled = ControlPrefs {
            project_instructions: false,
            ..prefs.clone()
        };
        let no_project = compose_instructions(Kind::Claude, &disabled, &child, &skills, true);
        assert!(!no_project.contains("Root agents rules"));
        assert!(no_project.contains("Global rule"));
    }

    #[test]
    fn effective_skills_apply_global_and_bot_disabled_names() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        let library_root = dir.path().join("library");
        for (root, name, body) in [
            (
                project.join(".agents/skills/review"),
                "review",
                "project review",
            ),
            (
                library_root.join("skills/deploy"),
                "deploy",
                "library deploy",
            ),
        ] {
            std::fs::create_dir_all(&root).unwrap();
            std::fs::write(
                root.join("SKILL.md"),
                format!("---\nname: {name}\ndescription: {body}\n---\n# {name}\n"),
            )
            .unwrap();
        }
        let prefs = ControlPrefs {
            project_instructions: true,
            ..Default::default()
        };
        let skills = effective_skills(
            &project.to_string_lossy(),
            &prefs,
            &["deploy".to_string()],
            Some(&library_root),
        )
        .unwrap();
        let names: Vec<_> = skills.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"review"));
        assert!(!names.contains(&"deploy"), "Bot-disabled skill is hidden");

        let mut hidden = prefs.clone();
        hidden.disabled_skill_paths = vec![skills
            .iter()
            .find(|skill| skill.name == "review")
            .unwrap()
            .path
            .clone()];
        let visible = effective_skills(
            &project.to_string_lossy(),
            &hidden,
            &[],
            Some(&library_root),
        )
        .unwrap();
        assert!(visible.iter().all(|skill| skill.name != "review"));
    }

    #[test]
    fn staging_is_content_addressed_and_never_touches_project() {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let skill_dir = project.path().join("skill/review");
        std::fs::create_dir_all(skill_dir.join("references")).unwrap();
        std::fs::write(skill_dir.join("SKILL.md"), "---\nname: review\n---\nbody").unwrap();
        std::fs::write(skill_dir.join("references/check.md"), "check").unwrap();
        let skills = vec![skill(
            "review",
            "desc",
            &skill_dir.join("SKILL.md").to_string_lossy(),
        )];
        let staged = stage_skills(data.path(), &skills).unwrap().unwrap();
        assert!(staged.starts_with(data.path()));
        assert!(staged.join("review/SKILL.md").exists());
        assert!(staged.join("review/references/check.md").exists());
        assert_eq!(stage_skills(data.path(), &skills).unwrap(), Some(staged));
        // Nothing was materialized inside the project.
        assert!(!project.path().join(".opencode").exists());

        let text = stage_instructions(data.path(), "pi", "hello world").unwrap();
        assert!(text.starts_with(data.path()));
        assert_eq!(std::fs::read_to_string(&text).unwrap(), "hello world");
        assert_eq!(
            stage_instructions(data.path(), "pi", "hello world").unwrap(),
            text
        );
    }

    #[test]
    fn skills_catalog_stays_within_the_total_budget() {
        let skills: Vec<ControlSkill> = (0..80)
            .map(|index| {
                skill(
                    &format!("skill-{index:02}"),
                    &"Detailed workflow description ".repeat(20),
                    &format!("/very/long/library/path/to/skills/skill-{index:02}/SKILL.md"),
                )
            })
            .collect();
        let catalog = skills_catalog(&skills);
        assert!(
            catalog.chars().count() <= MAX_CATALOG_CHARS + 200,
            "catalog exceeded its budget: {} chars",
            catalog.chars().count()
        );
        assert!(catalog.contains("more skills exist"), "{catalog}");
        assert!(catalog.contains("skill-00"));
        // Small catalogs keep the exact, untruncated format.
        let small = skills_catalog(&[skill("review", "Review code", "/skills/review/SKILL.md")]);
        assert!(small.contains("- **review**: Review code — `/skills/review/SKILL.md`"));
    }

    #[test]
    fn opencode_v2_makes_codemode_explicit_and_respects_eager_servers() {
        let mut lazy = server("lazy-server");
        lazy.tool_loading = ToolLoading::Lazy;
        let mut eager = server("eager-server");
        eager.tool_loading = ToolLoading::Eager;
        let mut control = TurnControl {
            mcp: vec![lazy, eager],
            skills: Vec::new(),
            instructions: String::new(),
            warnings: Vec::new(),
            data_dir: None,
            lazy_mcp: true,
        };
        let v2 = opencode_config(&control, true, None, None);
        assert_eq!(v2["mcp"]["servers"]["lazy-server"]["codemode"], true);
        assert_eq!(v2["mcp"]["servers"]["eager-server"]["codemode"], false);
        // Global lazy loading off restores eager injection everywhere.
        control.lazy_mcp = false;
        let eager_only = opencode_config(&control, true, None, None);
        assert_eq!(
            eager_only["mcp"]["servers"]["lazy-server"]["codemode"],
            false
        );
        // v1 never receives the v2-only codemode field.
        let v1 = opencode_config(&control, false, None, None);
        assert!(v1["mcp"]["lazy-server"].get("codemode").is_none());
    }

    #[test]
    fn prepare_turn_sets_lazy_mcp_from_the_registry_switch() {
        let data = tempfile::tempdir().unwrap();
        let path = mcp_registry::path_for_data(data.path());
        std::fs::write(
            &path,
            serde_json::to_string(&serde_json::json!({
                "version": 1,
                "enabled": true,
                "lazyTools": false,
                "servers": [{
                    "name": "local",
                    "enabled": true,
                    "toolLoading": "lazy",
                    "transport": {"type": "stdio", "command": "docker", "args": ["run"]}
                }]
            }))
            .unwrap(),
        )
        .unwrap();
        let control = prepare_turn_with(
            Kind::Pi,
            &data.path().to_string_lossy(),
            &[],
            &ControlPrefs::default(),
            ControlRoots {
                registry: Some(&path),
                library: None,
                data_dir: Some(data.path()),
            },
            false,
        );
        assert!(!control.lazy_mcp);
        assert_eq!(control.mcp.len(), 1);
        assert!(control.mcp[0].tool_loading.is_lazy());
        assert!(!control.has_lazy_mcp());
    }

    #[test]
    fn connectors_direct_servers_join_turn_control_with_gateway_bindings() {
        use crate::connectors::{ConnectorsService, DetectInput};
        use crate::mcp_gateway::{config_for, GatewayTransport};
        use std::sync::Arc;

        let dir = tempfile::tempdir().unwrap();
        let token = "cf_control_fixture_token_123456";
        let service = ConnectorsService::start_with(
            dir.path().join("connectors"),
            Arc::new(crate::connectors::http::UreqTransport::new()),
            None,
            DetectInput {
                env: HashMap::from([("CLOUDFLARE_API_TOKEN".into(), token.to_owned())]),
                home: dir.path().to_path_buf(),
                gh_bin: None,
                uvx_bin: None,
                gcloud_bin: None,
            },
            None,
        )
        .unwrap();
        let registry_path = dir.path().join("mcp-servers.json");
        let make_control = || {
            prepare_turn_with(
                Kind::Omp,
                &dir.path().to_string_lossy(),
                &[],
                &ControlPrefs::default(),
                ControlRoots {
                    registry: Some(&registry_path),
                    library: None,
                    data_dir: Some(dir.path()),
                },
                false,
            )
        };

        // The connector server joins the turn control lazily, so the gateway
        // exposes it through find_tools/call_tool like registry servers.
        let mut control = make_control();
        assert!(control.mcp.is_empty());
        include_direct_connectors(&mut control, Some(&service));
        let cloudflare = control
            .mcp
            .iter()
            .find(|server| server.name == "cloudflare")
            .expect("cloudflare direct server");
        assert!(cloudflare.tool_loading.is_lazy());
        assert!(control.has_lazy_mcp());
        match &cloudflare.transport {
            ResolvedTransport::Http { url, headers } => {
                assert_eq!(url, crate::connectors::CLOUDFLARE_MCP_URL);
                assert_eq!(headers[0].0, "Authorization");
                assert_eq!(headers[0].1, format!("Bearer {token}"));
            }
            other => panic!("cloudflare must be HTTP, got {other:?}"),
        }

        // The staged gateway config carries only the binding, never the token.
        let config = config_for(&control.mcp);
        let encoded = serde_json::to_string(&config).unwrap();
        assert!(!encoded.contains(token), "{encoded}");
        let server = config
            .servers
            .iter()
            .find(|server| server.name == "cloudflare")
            .expect("gateway cloudflare server");
        match &server.transport {
            GatewayTransport::Http { url, headers } => {
                assert_eq!(url, crate::connectors::CLOUDFLARE_MCP_URL);
                assert_eq!(headers.len(), 1);
                assert_eq!(headers[0].key, "Authorization");
                assert_eq!(headers[0].env, "NATIVE_CODE_MCP_CLOUDFLARE_HEADER_0");
            }
            other => panic!("gateway cloudflare must be HTTP, got {other:?}"),
        }
        let mut command = Command::new("provider");
        apply_bindings(&mut command, cloudflare);
        let env: HashMap<_, _> = command
            .get_envs()
            .filter_map(|(key, value)| {
                Some((
                    key.to_string_lossy().into_owned(),
                    value?.to_string_lossy().into_owned(),
                ))
            })
            .collect();
        assert_eq!(
            env["NATIVE_CODE_MCP_CLOUDFLARE_HEADER_0"],
            format!("Bearer {token}")
        );

        // A registry server with the same name wins; merging never duplicates.
        let mut registry = mcp_registry::McpRegistry::default();
        let mut def: McpServerDef = serde_json::from_value(serde_json::json!({
            "name": "cloudflare",
            "transport": {"type": "stdio", "command": "docker", "args": ["run"]}
        }))
        .unwrap();
        def = def.normalize().unwrap();
        registry.add(def).unwrap();
        mcp_registry::save_at(&registry_path, &registry).unwrap();
        let mut control = make_control();
        include_direct_connectors(&mut control, Some(&service));
        assert_eq!(
            control
                .mcp
                .iter()
                .filter(|server| server.name == "cloudflare")
                .count(),
            1
        );
        assert!(matches!(
            control.mcp[0].transport,
            ResolvedTransport::Stdio { .. }
        ));

        // Missing service is graceful.
        mcp_registry::save_at(&registry_path, &mcp_registry::McpRegistry::default()).unwrap();
        let mut plain = make_control();
        include_direct_connectors(&mut plain, None);
        assert!(plain.mcp.is_empty());
    }

    #[test]
    fn prepare_turn_reads_registry_and_skips_unresolved_vault_refs() {
        let data = tempfile::tempdir().unwrap();
        let path = mcp_registry::path_for_data(data.path());
        let mut registry = mcp_registry::McpRegistry::default();
        let mut def: McpServerDef = serde_json::from_value(serde_json::json!({
            "name": "searxng",
            "transport": {"type": "stdio", "command": "docker", "args": ["run"], "env": {"TOKEN": "vault:missing"}}
        }))
        .unwrap();
        def = def.normalize().unwrap();
        registry.add(def).unwrap();
        let mut plain: McpServerDef = serde_json::from_value(serde_json::json!({
            "name": "local",
            "transport": {"type": "stdio", "command": "docker", "args": ["run"]}
        }))
        .unwrap();
        plain = plain.normalize().unwrap();
        registry.add(plain).unwrap();
        mcp_registry::save_at(&path, &registry).unwrap();

        let control = prepare_turn_with(
            Kind::Claude,
            &data.path().to_string_lossy(),
            &[],
            &ControlPrefs::default(),
            ControlRoots {
                registry: Some(&path),
                library: None,
                data_dir: Some(data.path()),
            },
            false,
        );
        assert_eq!(control.mcp.len(), 1);
        assert_eq!(control.mcp[0].name, "local");
        assert!(control.warnings.iter().any(|w| w.contains("searxng")));
        let text = prepare_turn_with(
            Kind::Claude,
            &data.path().to_string_lossy(),
            &[],
            &ControlPrefs::default(),
            ControlRoots {
                registry: Some(&path),
                library: None,
                data_dir: Some(data.path()),
            },
            true,
        );
        assert!(text.is_empty());
    }
}
