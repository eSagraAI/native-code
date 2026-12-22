//! Versioned, installable skills persisted in Native Code's app data.
//!
//! Layout under the library root (`<data>/skills-library`):
//!
//! ```text
//! index.json                  metadata + full definitions (single source)
//! skills/<name>/SKILL.md      materialized so existing discovery and `/name`
//! skills/<name>/<resource>    invocation keep working unchanged
//! ```
//!
//! Imports are text-only and bounded: no binaries, no symlinks, no archive
//! extraction, no execution. Scripts are accepted only as plain-text resources
//! and are never run by Native Code. Importing is always an explicit
//! preview-then-install action; a different version updates the installed
//! skill, while a same-version file never overwrites silently.

use super::{is_valid_skill_name, slug_name};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, RwLock};

pub const INDEX_FORMAT: &str = "native-code-skills-library";
pub const BUNDLE_FORMAT: &str = "native-code-skill-bundle";
pub const VERSION: u32 = 1;
pub const DEFAULT_VERSION: &str = "1.0.0";
pub const ENTRY: &str = "SKILL.md";
pub const INDEX_FILE: &str = "index.json";
pub const SKILLS_DIR: &str = "skills";

pub const MAX_DESCRIPTION_CHARS: usize = 500;
pub const MAX_INSTRUCTIONS_BYTES: usize = 128 * 1024;
pub const MAX_RESOURCES: usize = 64;
pub const MAX_RESOURCE_BYTES: usize = 64 * 1024;
pub const MAX_RESOURCES_TOTAL_BYTES: usize = 512 * 1024;
pub const MAX_TAGS: usize = 12;
pub const MAX_TAG_CHARS: usize = 24;
pub const MAX_META_CHARS: usize = 120;
pub const MAX_RESOURCE_PATH_CHARS: usize = 160;
pub const MAX_CANDIDATES: usize = 64;
const MAX_BUNDLE_BYTES: usize = 1024 * 1024;
const MAX_SCAN_ENTRIES: usize = 512;
const MAX_SCAN_DEPTH: usize = 4;

static GLOBAL_ROOT: LazyLock<RwLock<Option<PathBuf>>> = LazyLock::new(|| RwLock::new(None));

/// Sets the process-wide library root used by skill discovery (`list_skills`)
/// and Bot prompt resolution. The desktop app configures it beside its store;
/// callers that manage several roots (tests, tools) pass the root explicitly.
pub fn init_global(root: PathBuf) {
    if let Ok(mut global) = GLOBAL_ROOT.write() {
        *global = Some(root);
    }
}

pub fn global_root() -> Option<PathBuf> {
    GLOBAL_ROOT.read().ok().and_then(|global| global.clone())
}

/// The library directory for an app data directory.
pub fn root_for_data(data_dir: &Path) -> PathBuf {
    data_dir.join("skills-library")
}

fn default_version() -> String {
    DEFAULT_VERSION.into()
}

fn default_entry() -> String {
    ENTRY.into()
}

fn default_format() -> String {
    INDEX_FORMAT.into()
}

fn default_bundle_format() -> String {
    BUNDLE_FORMAT.into()
}

fn default_version_number() -> u32 {
    VERSION
}

/// One plain-text file bundled with a skill. Paths are relative to the skill
/// folder and always written non-executable; Native Code never runs them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillResource {
    pub path: String,
    #[serde(default)]
    pub content: String,
}

/// The portable definition of a skill. `entry` is always `SKILL.md`; the
/// instructions are rendered into that file, with any resources beside it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SkillDefinition {
    pub name: String,
    pub description: String,
    pub version: String,
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub entry: String,
    pub instructions: String,
    pub resources: Vec<SkillResource>,
}

impl Default for SkillDefinition {
    fn default() -> Self {
        Self {
            name: String::new(),
            description: String::new(),
            version: default_version(),
            tags: Vec::new(),
            author: None,
            source: None,
            entry: default_entry(),
            instructions: String::new(),
            resources: Vec::new(),
        }
    }
}

/// A skill as persisted in the library index.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledSkill {
    #[serde(flatten)]
    pub definition: SkillDefinition,
    #[serde(default)]
    pub installed_at: u64,
    #[serde(default)]
    pub updated_at: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LibraryIndex {
    #[serde(default = "default_format")]
    format: String,
    #[serde(default = "default_version_number")]
    version: u32,
    #[serde(default)]
    skills: Vec<InstalledSkill>,
}

impl Default for LibraryIndex {
    fn default() -> Self {
        Self {
            format: INDEX_FORMAT.into(),
            version: VERSION,
            skills: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SkillBundle {
    #[serde(default = "default_bundle_format")]
    format: String,
    #[serde(default = "default_version_number")]
    version: u32,
    skills: Vec<SkillDefinition>,
}

/// What installing a candidate would do to the current library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallAction {
    Install,
    Update { from: String },
    Unchanged,
}

impl InstallAction {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Install => "Install",
            Self::Update { .. } => "Update",
            Self::Unchanged => "Up to date",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CandidatePreview {
    pub definition: SkillDefinition,
    pub action: InstallAction,
    pub warnings: Vec<String>,
}

/// Result of inspecting a file, folder or local catalog before installing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportPreview {
    pub source: PathBuf,
    pub candidates: Vec<CandidatePreview>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallReport {
    pub installed: Vec<String>,
    pub updated: Vec<String>,
    pub unchanged: Vec<String>,
    pub notes: Vec<String>,
}

impl InstallReport {
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if !self.installed.is_empty() {
            parts.push(format!("Installed {}", self.installed.join(", ")));
        }
        if !self.updated.is_empty() {
            parts.push(format!("Updated {}", self.updated.join(", ")));
        }
        if !self.unchanged.is_empty() {
            parts.push(format!("Already up to date: {}", self.unchanged.join(", ")));
        }
        if parts.is_empty() {
            "Nothing changed".into()
        } else {
            parts.join(" · ")
        }
    }
}

pub fn index_path(root: &Path) -> PathBuf {
    root.join(INDEX_FILE)
}

pub fn skills_dir(root: &Path) -> PathBuf {
    root.join(SKILLS_DIR)
}

pub fn skill_dir(root: &Path, name: &str) -> PathBuf {
    skills_dir(root).join(name)
}

/// The materialized `SKILL.md` that existing discovery scans.
pub fn skill_md_path(root: &Path, name: &str) -> PathBuf {
    skill_dir(root, name).join(ENTRY)
}

pub fn valid_version(version: &str) -> bool {
    !version.is_empty()
        && version.len() <= 32
        && version.chars().any(|c| c.is_ascii_alphanumeric())
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+' | '_'))
}

fn clean_meta(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn valid_meta(value: &str) -> bool {
    value.chars().count() <= MAX_META_CHARS && !value.chars().any(char::is_control)
}

/// Validates a resource path and converts it to `/` separators. Rejects
/// absolute paths, traversal, hidden components and Windows device names.
fn normalize_resource_path(raw: &str) -> Result<String, String> {
    let raw = raw.trim().replace('\\', "/");
    if raw.is_empty() || raw.starts_with('/') || raw.chars().count() > MAX_RESOURCE_PATH_CHARS {
        return Err("Resource path must be a relative path up to 160 characters".into());
    }
    if raw.contains(':') || raw.chars().any(char::is_control) {
        return Err(format!("Resource path contains invalid characters: {raw}"));
    }
    let mut parts = Vec::new();
    for part in raw.split('/') {
        if part.is_empty() || part == "." || part == ".." || part.starts_with('.') {
            return Err(format!("Resource path is not allowed: {raw}"));
        }
        let lower = part.to_ascii_lowercase();
        let stem = lower.split('.').next().unwrap_or_default();
        if matches!(stem, "con" | "prn" | "aux" | "nul")
            || (stem.len() == 4
                && (stem.starts_with("com") || stem.starts_with("lpt"))
                && stem.as_bytes()[3].is_ascii_digit())
        {
            return Err(format!("Resource path is not portable: {raw}"));
        }
        parts.push(part);
    }
    let path = parts.join("/");
    if path.eq_ignore_ascii_case(ENTRY) {
        return Err("Resources cannot replace SKILL.md".into());
    }
    Ok(path)
}

fn normalize_tags(tags: &[String]) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for raw in tags {
        let tag = raw.trim().trim_start_matches('#').trim().to_lowercase();
        if tag.is_empty() {
            continue;
        }
        if tag.chars().count() > MAX_TAG_CHARS
            || !tag
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | '/'))
        {
            return Err(format!(
                "Tag must be up to {MAX_TAG_CHARS} letters, numbers or - _ . : /: {raw}"
            ));
        }
        if seen.insert(tag.clone()) {
            out.push(tag);
        }
        if out.len() > MAX_TAGS {
            return Err(format!("A skill can have at most {MAX_TAGS} tags"));
        }
    }
    Ok(out)
}

/// Normalizes and validates a definition for storage and materialization.
pub fn normalize_definition(def: SkillDefinition) -> Result<SkillDefinition, String> {
    let name = def.name.trim().to_string();
    if !is_valid_skill_name(&name) {
        return Err(
            "Skill name must be 1–64 lowercase letters, numbers or hyphens (no leading/trailing hyphen)"
                .into(),
        );
    }
    let description = clean_meta(&def.description);
    if description.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(format!(
            "Skill description must be at most {MAX_DESCRIPTION_CHARS} characters"
        ));
    }
    let version = if def.version.trim().is_empty() {
        default_version()
    } else {
        def.version.trim().to_string()
    };
    if !valid_version(&version) {
        return Err("Skill version must be 1–32 characters of letters, numbers, . - + _".into());
    }
    let tags = normalize_tags(&def.tags)?;
    let opt_meta = |value: Option<String>, label: &str| -> Result<Option<String>, String> {
        let Some(value) = value else {
            return Ok(None);
        };
        let cleaned = clean_meta(&value);
        if cleaned.is_empty() {
            return Ok(None);
        }
        if !valid_meta(&cleaned) {
            return Err(format!(
                "Skill {label} must be at most {MAX_META_CHARS} single-line characters"
            ));
        }
        Ok(Some(cleaned))
    };
    let author = opt_meta(def.author, "author")?;
    let source = opt_meta(def.source, "source")?;
    let entry = if def.entry.trim().is_empty() {
        default_entry()
    } else {
        def.entry.trim().to_string()
    };
    if entry != ENTRY {
        return Err(format!("Skill entry must be {ENTRY}"));
    }
    let instructions = def.instructions.trim().to_string();
    if instructions.is_empty() {
        return Err("Skill instructions cannot be empty".into());
    }
    if instructions.len() > MAX_INSTRUCTIONS_BYTES {
        return Err(format!(
            "Skill instructions exceed the {} KB limit",
            MAX_INSTRUCTIONS_BYTES / 1024
        ));
    }
    if instructions.contains('\0') {
        return Err("Skill instructions contain a NUL byte".into());
    }
    if def.resources.len() > MAX_RESOURCES {
        return Err(format!(
            "A skill can bundle at most {MAX_RESOURCES} resources"
        ));
    }
    let mut resources = Vec::with_capacity(def.resources.len());
    let mut seen_paths = HashSet::new();
    let mut total = 0usize;
    for resource in def.resources {
        let path = normalize_resource_path(&resource.path)?;
        let key = path.to_lowercase();
        if !seen_paths.insert(key) {
            return Err(format!("Duplicate resource path: {path}"));
        }
        if resource.content.len() > MAX_RESOURCE_BYTES {
            return Err(format!(
                "Resource {path} exceeds the {} KB limit",
                MAX_RESOURCE_BYTES / 1024
            ));
        }
        if resource.content.contains('\0') {
            return Err(format!("Resource {path} is binary or contains NUL bytes"));
        }
        total += resource.content.len();
        if total > MAX_RESOURCES_TOTAL_BYTES {
            return Err(format!(
                "Skill resources exceed the {} KB total limit",
                MAX_RESOURCES_TOTAL_BYTES / 1024
            ));
        }
        resources.push(SkillResource {
            path,
            content: resource.content,
        });
    }
    resources.sort_by_key(|a| a.path.to_lowercase());
    Ok(SkillDefinition {
        name,
        description,
        version,
        tags,
        author,
        source,
        entry,
        instructions,
        resources,
    })
}

fn unquote(value: &str) -> String {
    let value = value.trim();
    let bytes = value.as_bytes();
    if bytes.len() >= 2 {
        let first = bytes[0];
        let last = bytes[bytes.len() - 1];
        if (first == b'"' && last == b'"') || (first == b'\'' && last == b'\'') {
            return value[1..value.len() - 1]
                .replace("\\n", "\n")
                .replace("\\\"", "\"")
                .replace("\\'", "'");
        }
    }
    value.to_string()
}

fn split_frontmatter(text: &str) -> Option<(&str, &str)> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut offset = 0usize;
    let mut started = false;
    let mut yaml_start = 0usize;
    let mut yaml_end = None;
    let mut body_start = 0usize;
    for line in text.split_inclusive('\n') {
        let content = line.trim_end_matches(['\r', '\n']);
        if !started {
            if content.trim() != "---" {
                return None;
            }
            started = true;
            offset += line.len();
            yaml_start = offset;
            continue;
        }
        if content.trim() == "---" {
            yaml_end = Some(offset);
            body_start = offset + line.len();
            break;
        }
        offset += line.len();
    }
    let end = yaml_end?;
    Some((&text[yaml_start..end], &text[body_start..]))
}

fn parse_frontmatter_fields(yaml: &str) -> HashMap<String, Vec<String>> {
    let mut fields: HashMap<String, Vec<String>> = HashMap::new();
    let mut current: Option<(String, bool)> = None; // key, folding with spaces
    for raw in yaml.lines() {
        let line = raw.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            let Some((key, fold)) = current.clone() else {
                continue;
            };
            let value = line.trim();
            if let Some(item) = value.strip_prefix("- ").or_else(|| value.strip_prefix("-")) {
                let item = unquote(item).trim().to_string();
                if !item.is_empty() {
                    fields.entry(key).or_default().push(item);
                }
            } else if matches!(
                key.as_str(),
                "description" | "name" | "version" | "author" | "source"
            ) {
                let entry = fields.entry(key).or_default();
                if fold {
                    let mut joined = entry.join(" ");
                    if !joined.is_empty() {
                        joined.push(' ');
                    }
                    joined.push_str(&clean_meta(value));
                    *entry = vec![joined];
                } else {
                    entry.push(unquote(value));
                }
            }
            continue;
        }
        let Some((key, rest)) = line.split_once(':') else {
            current = None;
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = rest.trim();
        if value.is_empty() {
            current = Some((key, false));
            continue;
        }
        if value == ">" || value == ">-" || value == "|" || value == "|-" {
            current = Some((key.clone(), value.starts_with('>')));
            fields.entry(key).or_default();
            continue;
        }
        current = None;
        if key == "tags" {
            let inner = value
                .trim()
                .trim_start_matches('[')
                .trim_end_matches(']')
                .to_string();
            for tag in inner.split(',') {
                let tag = unquote(tag);
                let tag = tag.trim().to_string();
                if !tag.is_empty() {
                    fields.entry(key.clone()).or_default().push(tag);
                }
            }
        } else {
            fields
                .entry(key)
                .or_default()
                .push(unquote(value).trim().to_string());
        }
    }
    fields
}

/// Parses a `SKILL.md` document into a definition. Missing metadata uses the
/// folder/file fallback name, version 1.0.0 and an empty description, keeping
/// hand-written skills from other harnesses importable.
pub fn parse_skill_md(text: &str, fallback_name: &str) -> Result<SkillDefinition, String> {
    let (description, instructions) = split_frontmatter(text)
        .map(|(yaml, body)| (parse_frontmatter_fields(yaml), body))
        .unwrap_or_else(|| (HashMap::new(), text));
    let pick = |key: &str| {
        description
            .get(key)
            .map(|values| values.join(" "))
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    let name = pick("name").unwrap_or_else(|| fallback_name.to_string());
    let mut def = SkillDefinition {
        name,
        description: pick("description").unwrap_or_default(),
        version: pick("version").unwrap_or_else(default_version),
        tags: description.get("tags").cloned().unwrap_or_default(),
        author: pick("author"),
        source: pick("source"),
        entry: default_entry(),
        instructions: instructions.trim().to_string(),
        resources: Vec::new(),
    };
    def = normalize_definition(def)?;
    Ok(def)
}

fn read_utf8_file(path: &Path, max: usize, label: &str) -> Result<String, String> {
    let metadata =
        std::fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if metadata.file_type().is_symlink() {
        return Err(format!("{label} cannot be a symlink: {}", path.display()));
    }
    if !metadata.is_file() {
        return Err(format!("{label} is not a file: {}", path.display()));
    }
    if metadata.len() > max as u64 {
        return Err(format!(
            "{label} exceeds the {} KB limit: {}",
            max / 1024,
            path.display()
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.len() > max {
        return Err(format!(
            "{label} exceeds the {} KB limit: {}",
            max / 1024,
            path.display()
        ));
    }
    String::from_utf8(bytes).map_err(|_| format!("{label} is not valid UTF-8: {}", path.display()))
}

fn collect_resources(
    root: &Path,
    dir: &Path,
    depth: usize,
    entries_seen: &mut usize,
    resources: &mut Vec<SkillResource>,
    warnings: &mut Vec<String>,
) -> Result<(), String> {
    if depth > MAX_SCAN_DEPTH {
        return Err("Skill folder is nested too deeply".into());
    }
    let reader = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut paths: Vec<PathBuf> = Vec::new();
    for entry in reader {
        let entry = entry.map_err(|e| e.to_string())?;
        paths.push(entry.path());
        *entries_seen += 1;
        if *entries_seen > MAX_SCAN_ENTRIES {
            return Err("Skill folder contains too many files".into());
        }
    }
    paths.sort();
    for path in paths {
        let metadata = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if metadata.file_type().is_symlink() {
            warnings.push(format!(
                "Skipped symlink {}",
                path.file_name().unwrap_or_default().to_string_lossy()
            ));
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .map_err(|_| "Invalid skill folder path".to_string())?
            .to_string_lossy()
            .replace('\\', "/");
        if metadata.is_dir() {
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            if name.starts_with('.') {
                continue;
            }
            collect_resources(root, &path, depth + 1, entries_seen, resources, warnings)?;
            continue;
        }
        if !metadata.is_file() {
            continue;
        }
        if depth == 0 && rel.eq_ignore_ascii_case(ENTRY) {
            continue;
        }
        let normalized = normalize_resource_path(&rel)?;
        if resources.len() >= MAX_RESOURCES {
            return Err(format!(
                "A skill can bundle at most {MAX_RESOURCES} resources"
            ));
        }
        let total: usize = resources.iter().map(|r| r.content.len()).sum();
        if total >= MAX_RESOURCES_TOTAL_BYTES {
            return Err(format!(
                "Skill resources exceed the {} KB total limit",
                MAX_RESOURCES_TOTAL_BYTES / 1024
            ));
        }
        if metadata.len() > MAX_RESOURCE_BYTES as u64 {
            warnings.push(format!(
                "Skipped {normalized}: larger than {} KB",
                MAX_RESOURCE_BYTES / 1024
            ));
            continue;
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        if bytes.len() > MAX_RESOURCE_BYTES {
            warnings.push(format!(
                "Skipped {normalized}: larger than {} KB",
                MAX_RESOURCE_BYTES / 1024
            ));
            continue;
        }
        if bytes.contains(&0) {
            warnings.push(format!("Skipped binary file {normalized}"));
            continue;
        }
        let Ok(content) = String::from_utf8(bytes) else {
            warnings.push(format!("Skipped non-UTF-8 file {normalized}"));
            continue;
        };
        if total + content.len() > MAX_RESOURCES_TOTAL_BYTES {
            return Err(format!(
                "Skill resources exceed the {} KB total limit",
                MAX_RESOURCES_TOTAL_BYTES / 1024
            ));
        }
        resources.push(SkillResource {
            path: normalized,
            content,
        });
    }
    Ok(())
}

fn read_folder_skill(dir: &Path) -> Result<(SkillDefinition, Vec<String>), String> {
    let skill_md = dir.join(ENTRY);
    if !skill_md.is_file() {
        return Err(format!("No {ENTRY} found in {}", dir.display()));
    }
    let text = read_utf8_file(&skill_md, MAX_INSTRUCTIONS_BYTES + 32 * 1024, "SKILL.md")?;
    let fallback = dir
        .file_name()
        .map(|name| slug_name(&name.to_string_lossy()))
        .unwrap_or_default();
    let mut def = parse_skill_md(&text, &fallback)?;
    let mut warnings = Vec::new();
    let mut entries_seen = 0usize;
    collect_resources(
        dir,
        dir,
        0,
        &mut entries_seen,
        &mut def.resources,
        &mut warnings,
    )?;
    let def = normalize_definition(def)?;
    Ok((def, warnings))
}

fn read_bundle_value(
    value: serde_json::Value,
    display: &str,
) -> Result<Vec<SkillDefinition>, String> {
    if value.get("format").and_then(|v| v.as_str()) == Some(BUNDLE_FORMAT) {
        if let Some(version) = value.get("version").and_then(|v| v.as_u64()) {
            if version > u64::from(VERSION) {
                return Err(format!(
                    "{display} uses skill bundle version {version}, but this build reads up to version {VERSION}"
                ));
            }
        }
        let bundle: SkillBundle = serde_json::from_value(value)
            .map_err(|e| format!("{display} is not a valid skill bundle: {e}"))?;
        if bundle.format != BUNDLE_FORMAT {
            return Err(format!("{display} is not a Native Code skill bundle"));
        }
        if bundle.version > VERSION {
            return Err(format!(
                "{display} uses skill bundle version {}, but this build reads up to version {VERSION}",
                bundle.version
            ));
        }
        if bundle.skills.is_empty() {
            return Err(format!("{display} contains no skills"));
        }
        return bundle
            .skills
            .into_iter()
            .map(normalize_definition)
            .collect();
    }
    let def: SkillDefinition = serde_json::from_value(value)
        .map_err(|e| format!("{display} is not a valid skill definition: {e}"))?;
    Ok(vec![normalize_definition(def)?])
}

fn read_json_file(path: &Path) -> Result<Vec<SkillDefinition>, String> {
    let text = read_utf8_file(path, MAX_BUNDLE_BYTES, "Skill file")?;
    let value: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| format!("{} is not valid JSON: {e}", path.display()))?;
    read_bundle_value(value, &path.display().to_string())
}

fn read_source_definitions(source: &Path) -> Result<(Vec<SkillDefinition>, Vec<String>), String> {
    let metadata =
        std::fs::symlink_metadata(source).map_err(|e| format!("{}: {e}", source.display()))?;
    if metadata.file_type().is_symlink() {
        return Err("Skill sources cannot be symlinks".into());
    }
    if metadata.is_file() {
        let extension = source
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if extension == "json" {
            return Ok((read_json_file(source)?, Vec::new()));
        }
        if matches!(extension.as_str(), "md" | "markdown" | "txt") || extension.is_empty() {
            let text = read_utf8_file(source, MAX_INSTRUCTIONS_BYTES + 32 * 1024, "Skill file")?;
            let stem = source
                .file_stem()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default();
            let fallback = if stem.eq_ignore_ascii_case("skill") {
                source
                    .parent()
                    .and_then(|parent| parent.file_name())
                    .map(|name| slug_name(&name.to_string_lossy()))
                    .unwrap_or_default()
            } else {
                slug_name(&stem)
            };
            return Ok((vec![parse_skill_md(&text, &fallback)?], Vec::new()));
        }
        return Err(
            "Choose a SKILL.md, a skill bundle .json, or a folder containing SKILL.md".into(),
        );
    }
    if !metadata.is_dir() {
        return Err("Skill source must be a file or folder".into());
    }
    if source.join(ENTRY).is_file() {
        let (def, warnings) = read_folder_skill(source)?;
        return Ok((vec![def], warnings));
    }
    // A local catalog: immediate subfolders with SKILL.md and *.json bundles.
    let mut entries: Vec<PathBuf> = std::fs::read_dir(source)
        .map_err(|e| format!("{}: {e}", source.display()))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    let mut defs = Vec::new();
    let mut warnings = Vec::new();
    for path in entries {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let metadata = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if metadata.file_type().is_symlink() {
            warnings.push(format!("Skipped symlink {name}"));
            continue;
        }
        if metadata.is_dir() && path.join(ENTRY).is_file() {
            let (def, mut found) = read_folder_skill(&path)?;
            defs.push(def);
            warnings.append(&mut found);
        } else if metadata.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        {
            let mut found = read_json_file(&path)?;
            defs.append(&mut found);
        }
        if defs.len() > MAX_CANDIDATES {
            return Err(format!(
                "A catalog can install at most {MAX_CANDIDATES} skills at once"
            ));
        }
    }
    if defs.is_empty() {
        return Err(format!(
            "No SKILL.md folders or skill bundles found in {}",
            source.display()
        ));
    }
    Ok((defs, warnings))
}

fn load_index(root: &Path) -> Result<LibraryIndex, String> {
    let path = index_path(root);
    let raw = match std::fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(LibraryIndex::default());
        }
        Err(error) => return Err(format!("Cannot read installed skills: {error}")),
    };
    let mut index: LibraryIndex =
        serde_json::from_str(&raw).map_err(|e| format!("Cannot read skill library index: {e}"))?;
    if index.format != INDEX_FORMAT {
        return Err("This file is not a Native Code skills library index".into());
    }
    if index.version > VERSION {
        return Err(format!(
            "The skill library uses version {}, but this build reads up to version {VERSION}",
            index.version
        ));
    }
    index.skills = index
        .skills
        .into_iter()
        .filter_map(|mut skill| {
            let definition = normalize_definition(skill.definition.clone()).ok()?;
            skill.definition = definition;
            Some(skill)
        })
        .collect();
    Ok(index)
}

fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    let parent = path.parent().ok_or("Invalid library path")?;
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let temp = parent.join(format!(
        ".{}.tmp",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("library")
    ));
    std::fs::write(&temp, text).map_err(|e| format!("{}: {e}", temp.display()))?;
    match std::fs::rename(&temp, path) {
        Ok(()) => Ok(()),
        Err(first) => {
            // Windows rejects rename over an existing file.
            if path.exists() {
                if let Err(remove_error) = std::fs::remove_file(path) {
                    let _ = std::fs::remove_file(&temp);
                    return Err(format!(
                        "{}: {remove_error} (after {first})",
                        path.display()
                    ));
                }
                match std::fs::rename(&temp, path) {
                    Ok(()) => Ok(()),
                    Err(error) => {
                        let _ = std::fs::remove_file(&temp);
                        Err(format!("{}: {error}", path.display()))
                    }
                }
            } else {
                let _ = std::fs::remove_file(&temp);
                Err(format!("{}: {first}", path.display()))
            }
        }
    }
}

fn save_index(root: &Path, index: &LibraryIndex) -> Result<(), String> {
    index_format_ok(index)?;
    let text = serde_json::to_string_pretty(index).map_err(|e| e.to_string())? + "\n";
    write_atomic(&index_path(root), &text)
}

fn index_format_ok(index: &LibraryIndex) -> Result<(), String> {
    if index.format != INDEX_FORMAT {
        return Err("Invalid skill library format".into());
    }
    if index.version > VERSION {
        return Err("Unsupported skill library version".into());
    }
    Ok(())
}

/// Lists installed skills, sorted by name. A missing index is an empty library;
/// a corrupt index is a legible error so the user can repair/remove it.
pub fn list(root: &Path) -> Result<Vec<InstalledSkill>, String> {
    let mut skills = load_index(root)?.skills;
    skills.sort_by(|a, b| a.definition.name.cmp(&b.definition.name));
    Ok(skills)
}

pub fn get(root: &Path, name: &str) -> Result<Option<InstalledSkill>, String> {
    Ok(list(root)?
        .into_iter()
        .find(|skill| skill.definition.name == name))
}

fn preview_action(index: &LibraryIndex, def: &SkillDefinition) -> (InstallAction, Vec<String>) {
    match index
        .skills
        .iter()
        .find(|skill| skill.definition.name == def.name)
    {
        None => (InstallAction::Install, Vec::new()),
        Some(existing) if existing.definition.version == def.version => {
            if existing.definition == *def {
                (InstallAction::Unchanged, Vec::new())
            } else {
                (
                    InstallAction::Unchanged,
                    vec![format!(
                        "{} {} is already installed with different content; bump its version to update it",
                        def.name, def.version
                    )],
                )
            }
        }
        Some(existing) => (
            InstallAction::Update {
                from: existing.definition.version.clone(),
            },
            Vec::new(),
        ),
    }
}

/// Reads and validates a file, folder or local catalog without changing
/// anything on disk. The preview states whether each skill would be installed,
/// updated or left untouched.
pub fn inspect_source(root: &Path, source: &Path) -> Result<ImportPreview, String> {
    let index = load_index(root)?;
    let (defs, warnings) = read_source_definitions(source)?;
    let mut seen: HashMap<String, SkillDefinition> = HashMap::new();
    let mut candidates = Vec::new();
    for def in defs {
        let def = normalize_definition(def)?;
        if let Some(previous) = seen.get(&def.name) {
            if previous != &def {
                return Err(format!(
                    "The source contains two different skills named {}",
                    def.name
                ));
            }
            continue;
        }
        seen.insert(def.name.clone(), def.clone());
        let (action, mut notes) = preview_action(&index, &def);
        if candidates.len() >= MAX_CANDIDATES {
            return Err(format!(
                "A source can install at most {MAX_CANDIDATES} skills at once"
            ));
        }
        candidates.push(CandidatePreview {
            definition: def,
            action,
            warnings: std::mem::take(&mut notes),
        });
    }
    if candidates.is_empty() {
        return Err("No installable skills found".into());
    }
    Ok(ImportPreview {
        source: source.to_path_buf(),
        candidates,
        warnings,
    })
}

fn format_frontmatter_value(value: &str) -> String {
    value
        .replace(['\r', '\n'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn render_skill_md(def: &SkillDefinition) -> String {
    let mut out = String::from("---\n");
    out.push_str(&format!("name: {}\n", def.name));
    if !def.description.is_empty() {
        out.push_str(&format!(
            "description: {}\n",
            format_frontmatter_value(&def.description)
        ));
    }
    out.push_str(&format!(
        "version: {}\n",
        format_frontmatter_value(&def.version)
    ));
    if !def.tags.is_empty() {
        out.push_str(&format!("tags: {}\n", def.tags.join(", ")));
    }
    if let Some(author) = &def.author {
        out.push_str(&format!("author: {}\n", format_frontmatter_value(author)));
    }
    if let Some(source) = &def.source {
        out.push_str(&format!("source: {}\n", format_frontmatter_value(source)));
    }
    out.push_str("---\n\n");
    out.push_str(def.instructions.trim());
    out.push('\n');
    out
}

fn write_skill_files(root: &Path, def: &SkillDefinition) -> Result<(), String> {
    let parent = skills_dir(root);
    std::fs::create_dir_all(&parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let temp = parent.join(format!(".tmp-{}-{:032x}", def.name, rand::random::<u128>()));
    let target = skill_dir(root, &def.name);
    let write = || -> Result<(), String> {
        std::fs::create_dir_all(&temp).map_err(|e| format!("{}: {e}", temp.display()))?;
        std::fs::write(temp.join(ENTRY), render_skill_md(def))
            .map_err(|e| format!("{}: {e}", temp.join(ENTRY).display()))?;
        for resource in &def.resources {
            let path = temp.join(&resource.path);
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            }
            if !path.starts_with(&temp) {
                return Err("Resource path escaped the skill folder".into());
            }
            std::fs::write(&path, &resource.content)
                .map_err(|e| format!("{}: {e}", path.display()))?;
        }
        Ok(())
    };
    if let Err(error) = write() {
        let _ = std::fs::remove_dir_all(&temp);
        return Err(error);
    }
    if target.exists() {
        let backup = parent.join(format!(".old-{}-{:032x}", def.name, rand::random::<u128>()));
        if let Err(error) = std::fs::rename(&target, &backup) {
            let _ = std::fs::remove_dir_all(&temp);
            return Err(format!("{}: {error}", target.display()));
        }
        if let Err(error) = std::fs::rename(&temp, &target) {
            let _ = std::fs::rename(&backup, &target);
            let _ = std::fs::remove_dir_all(&temp);
            return Err(format!("{}: {error}", target.display()));
        }
        let _ = std::fs::remove_dir_all(&backup);
    } else if let Err(error) = std::fs::rename(&temp, &target) {
        let _ = std::fs::remove_dir_all(&temp);
        return Err(format!("{}: {error}", target.display()));
    }
    Ok(())
}

/// Installs or updates skills. A skill with no existing record is installed;
/// a different version replaces the record and its files; the same version is
/// left untouched (with a note when the content differs).
pub fn install(
    root: &Path,
    definitions: &[SkillDefinition],
    now: u64,
) -> Result<InstallReport, String> {
    if definitions.is_empty() {
        return Err("No skills to install".into());
    }
    if definitions.len() > MAX_CANDIDATES {
        return Err(format!(
            "At most {MAX_CANDIDATES} skills can be installed at once"
        ));
    }
    let mut index = load_index(root)?;
    let mut unique: Vec<SkillDefinition> = Vec::new();
    for def in definitions {
        let def = normalize_definition(def.clone())?;
        if let Some(previous) = unique.iter().find(|d| d.name == def.name) {
            if previous != &def {
                return Err(format!(
                    "Conflicting definitions for skill {} in one batch",
                    def.name
                ));
            }
            continue;
        }
        unique.push(def);
    }
    let mut report = InstallReport::default();
    let mut changed = false;
    for def in unique {
        let existing = index
            .skills
            .iter()
            .position(|skill| skill.definition.name == def.name);
        match existing {
            None => {
                write_skill_files(root, &def)?;
                index.skills.push(InstalledSkill {
                    definition: def.clone(),
                    installed_at: now,
                    updated_at: now,
                });
                report.installed.push(def.name);
                changed = true;
            }
            Some(position) => {
                let current = index.skills[position].definition.clone();
                if current == def {
                    report.unchanged.push(def.name);
                } else if current.version == def.version {
                    report.unchanged.push(def.name.clone());
                    report.notes.push(format!(
                        "{} {} already has different content; bump the version to update it",
                        def.name, def.version
                    ));
                } else {
                    write_skill_files(root, &def)?;
                    let installed_at = index.skills[position].installed_at;
                    index.skills[position] = InstalledSkill {
                        definition: def.clone(),
                        installed_at,
                        updated_at: now,
                    };
                    report.updated.push(def.name);
                    changed = true;
                }
            }
        }
    }
    index
        .skills
        .sort_by(|a, b| a.definition.name.cmp(&b.definition.name));
    if changed {
        save_index(root, &index)?;
    }
    Ok(report)
}

/// Removes an installed skill and its materialized files. Unknown names are a
/// legible error rather than a silent success.
pub fn uninstall(root: &Path, name: &str) -> Result<(), String> {
    if !is_valid_skill_name(name) {
        return Err("Invalid skill name".into());
    }
    let mut index = load_index(root)?;
    let Some(position) = index
        .skills
        .iter()
        .position(|skill| skill.definition.name == name)
    else {
        return Err(format!("Skill not installed: {name}"));
    };
    let dir = skill_dir(root, name);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    index.skills.remove(position);
    save_index(root, &index)
}

/// The portable bundle JSON for one or more skill definitions.
pub fn bundle_json(definitions: &[SkillDefinition]) -> Result<String, String> {
    if definitions.is_empty() {
        return Err("No skills to export".into());
    }
    let normalized: Vec<SkillDefinition> = definitions
        .iter()
        .cloned()
        .map(normalize_definition)
        .collect::<Result<_, _>>()?;
    let bundle = serde_json::json!({
        "format": BUNDLE_FORMAT,
        "version": VERSION,
        "skills": normalized,
    });
    serde_json::to_string_pretty(&bundle).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

    struct Tmp(PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn tmp(label: &str) -> Tmp {
        loop {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "native-code-skill-lib-{label}-{}-{stamp}-{seq}",
                std::process::id()
            ));
            match std::fs::create_dir(&dir) {
                Ok(()) => return Tmp(dir),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("{error}"),
            }
        }
    }

    fn example(name: &str, version: &str) -> SkillDefinition {
        SkillDefinition {
            name: name.into(),
            description: "Review pull requests carefully".into(),
            version: version.into(),
            tags: vec!["review".into(), "git".into()],
            author: Some("Native Code".into()),
            source: Some("local".into()),
            entry: ENTRY.into(),
            instructions: "# Review\n\nRead the diff before commenting.".into(),
            resources: vec![SkillResource {
                path: "references/checklist.md".into(),
                content: "- Check tests\n".into(),
            }],
        }
    }

    #[test]
    fn validates_names_versions_resources_and_paths() {
        let def = normalize_definition(example("review-pr", "1.2.3")).unwrap();
        assert_eq!(def.entry, "SKILL.md");
        let mut bad = example("Review PR", "1.0.0");
        assert!(normalize_definition(bad.clone()).is_err());
        bad = example("review-pr", "not a version");
        assert!(normalize_definition(bad).is_err());
        for path in [
            "../escape.md",
            "/absolute.md",
            "a/../b.md",
            "a\\..\\b.md",
            "C:/windows.md",
            ".hidden.md",
            "SKILL.md",
            "con.txt",
        ] {
            let mut def = example("review-pr", "1.0.0");
            def.resources[0].path = path.into();
            assert!(
                normalize_definition(def).is_err(),
                "resource path should be rejected: {path}"
            );
        }
        let mut def = example("review-pr", "1.0.0");
        def.resources.push(SkillResource {
            path: "REFERENCES/CHECKLIST.md".into(),
            content: "dup".into(),
        });
        assert!(
            normalize_definition(def).is_err(),
            "case-insensitive duplicate"
        );
        let mut def = example("review-pr", "1.0.0");
        def.resources[0].content = "\0binary".into();
        assert!(normalize_definition(def).is_err());
        let mut def = example("review-pr", "1.0.0");
        def.instructions = String::new();
        assert!(normalize_definition(def).is_err());
        let mut def = example("review-pr", "1.0.0");
        def.entry = "OTHER.md".into();
        assert!(normalize_definition(def).is_err());
    }

    #[test]
    fn parses_skill_md_frontmatter_lists_and_folded_description() {
        let text = "---\nname: review-pr\ndescription: >\n  Review pull requests.\n  Use before merging.\nversion: 2.1.0\ntags: [git, review, #git]\nauthor: Team\n---\n\n# Review\n\nRead the diff.\n";
        let def = parse_skill_md(text, "fallback").unwrap();
        assert_eq!(def.name, "review-pr");
        assert_eq!(def.description, "Review pull requests. Use before merging.");
        assert_eq!(def.version, "2.1.0");
        assert_eq!(def.tags, vec!["git".to_string(), "review".to_string()]);
        assert_eq!(def.author.as_deref(), Some("Team"));
        assert_eq!(def.instructions, "# Review\n\nRead the diff.");
        assert!(def.source.is_none());

        let minimal = parse_skill_md("# Plain\n\nDo the thing.\n", "my-skill").unwrap();
        assert_eq!(minimal.name, "my-skill");
        assert_eq!(minimal.version, DEFAULT_VERSION);
        assert_eq!(minimal.instructions, "# Plain\n\nDo the thing.");
    }

    #[test]
    fn round_trips_installed_skill_and_materializes_discovery_files() {
        let dir = tmp("roundtrip");
        let root = dir.0.join("library");
        let def = normalize_definition(example("review-pr", "1.0.0")).unwrap();
        let report = install(&root, std::slice::from_ref(&def), 100).unwrap();
        assert_eq!(report.installed, vec!["review-pr"]);
        let listed = list(&root).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].definition, def);
        let md = std::fs::read_to_string(skill_md_path(&root, "review-pr")).unwrap();
        assert!(md.contains("name: review-pr"));
        assert!(md.contains("description: Review pull requests carefully"));
        assert!(md.contains("version: 1.0.0"));
        assert!(md.contains("tags: review, git"));
        assert!(md.contains("# Review"));
        assert_eq!(
            std::fs::read_to_string(skill_dir(&root, "review-pr").join("references/checklist.md"))
                .unwrap(),
            "- Check tests\n"
        );
        // Parsing the materialized file returns the same definition.
        let parsed = parse_skill_md(&md, "fallback").unwrap();
        assert_eq!(parsed.name, def.name);
        assert_eq!(parsed.description, def.description);
        assert_eq!(parsed.version, def.version);
        assert_eq!(parsed.tags, def.tags);
        assert_eq!(parsed.author, def.author);
        assert_eq!(parsed.source, def.source);
        assert_eq!(parsed.instructions, def.instructions);

        // Same content: unchanged; same version with new content: not overwritten.
        let again = install(&root, std::slice::from_ref(&def), 200).unwrap();
        assert_eq!(again.unchanged, vec!["review-pr"]);
        assert!(again.installed.is_empty() && again.updated.is_empty());
        let mut changed = def.clone();
        changed.instructions = "Changed without a version bump".into();
        let skipped = install(&root, std::slice::from_ref(&changed), 300).unwrap();
        assert_eq!(skipped.unchanged, vec!["review-pr"]);
        assert_eq!(list(&root).unwrap()[0].definition, def);
        assert!(skipped.notes[0].contains("bump the version"));

        // A different version updates metadata and files, preserving installedAt.
        let mut next = example("review-pr", "1.1.0");
        next.instructions = "Updated instructions".into();
        let updated = install(&root, std::slice::from_ref(&next), 400).unwrap();
        assert_eq!(updated.updated, vec!["review-pr"]);
        let listed = list(&root).unwrap();
        assert_eq!(listed[0].definition.version, "1.1.0");
        assert_eq!(listed[0].installed_at, 100);
        assert_eq!(listed[0].updated_at, 400);
        assert!(std::fs::read_to_string(skill_md_path(&root, "review-pr"))
            .unwrap()
            .contains("Updated instructions"));

        uninstall(&root, "review-pr").unwrap();
        assert!(list(&root).unwrap().is_empty());
        assert!(!skill_dir(&root, "review-pr").exists());
        assert!(uninstall(&root, "review-pr").is_err());
    }

    #[test]
    fn inspects_folder_with_resources_skipping_binary_and_symlinks() {
        let dir = tmp("folder");
        let root = dir.0.join("library");
        let skill = dir.0.join("catalog/My Skill");
        std::fs::create_dir_all(skill.join("references")).unwrap();
        std::fs::write(
            skill.join("SKILL.md"),
            "---\nname: my-skill\ndescription: A folder skill\nversion: 1.0.0\ntags:\n  - one\n  - two\n---\n\n# Steps\n\n1. Do it.\n",
        )
        .unwrap();
        std::fs::write(skill.join("references/guide.md"), "Guide\n").unwrap();
        std::fs::write(skill.join("reference.bin"), [0u8, 1, 2, 3]).unwrap();
        std::fs::write(skill.join("notes.txt"), "plain text\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let _ = symlink(skill.join("references/guide.md"), skill.join("linked.md"));
        }

        let preview = inspect_source(&root, &skill).unwrap();
        assert_eq!(preview.candidates.len(), 1);
        let candidate = &preview.candidates[0];
        assert_eq!(candidate.definition.name, "my-skill");
        assert_eq!(candidate.definition.description, "A folder skill");
        assert_eq!(
            candidate.definition.tags,
            vec!["one".to_string(), "two".to_string()]
        );
        assert_eq!(candidate.definition.resources.len(), 2);
        assert!(candidate
            .definition
            .resources
            .iter()
            .any(|r| r.path == "references/guide.md"));
        assert!(candidate
            .definition
            .resources
            .iter()
            .any(|r| r.path == "notes.txt"));
        assert!(preview.warnings.iter().any(|w| w.contains("binary")));
        assert_eq!(candidate.action, InstallAction::Install);
        assert!(
            !skill_dir(&root, "my-skill").exists(),
            "preview writes nothing"
        );

        let report = install(&root, std::slice::from_ref(&candidate.definition), 10).unwrap();
        assert_eq!(report.installed, vec!["my-skill"]);
        let preview = inspect_source(&root, &skill).unwrap();
        assert_eq!(preview.candidates[0].action, InstallAction::Unchanged);

        // Changing the version in the source previews an update.
        let md = std::fs::read_to_string(skill.join("SKILL.md"))
            .unwrap()
            .replace("version: 1.0.0", "version: 1.1.0");
        std::fs::write(skill.join("SKILL.md"), md).unwrap();
        let preview = inspect_source(&root, &skill).unwrap();
        assert_eq!(
            preview.candidates[0].action,
            InstallAction::Update {
                from: "1.0.0".into()
            }
        );
    }

    #[test]
    fn imports_bundles_catalogs_and_single_markdown_without_writing_before_install() {
        let dir = tmp("sources");
        let root = dir.0.join("library");
        let bundle = bundle_json(&[
            example("alpha-skill", "1.0.0"),
            example("beta-skill", "2.0.0"),
        ])
        .unwrap();
        let bundle_path = dir.0.join("skill-bundle.json");
        std::fs::write(&bundle_path, bundle).unwrap();
        let preview = inspect_source(&root, &bundle_path).unwrap();
        assert_eq!(preview.candidates.len(), 2);
        assert!(preview
            .candidates
            .iter()
            .all(|c| c.action == InstallAction::Install));
        let report = install(
            &root,
            &preview
                .candidates
                .iter()
                .map(|c| c.definition.clone())
                .collect::<Vec<_>>(),
            50,
        )
        .unwrap();
        assert_eq!(report.installed.len(), 2);
        assert!(list(&root)
            .unwrap()
            .iter()
            .any(|s| s.definition.name == "beta-skill"));

        // Single markdown file, name from the filename slug.
        let md_path = dir.0.join("Deploy Helper.md");
        std::fs::write(&md_path, "# Deploy\n\nShip it.\n").unwrap();
        let preview = inspect_source(&root, &md_path).unwrap();
        assert_eq!(preview.candidates[0].definition.name, "deploy-helper");
        assert_eq!(preview.candidates[0].definition.version, "1.0.0");

        // Local catalog directory: one folder skill + one JSON bundle.
        let catalog = dir.0.join("catalog");
        let folder = catalog.join("gamma-skill");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("SKILL.md"),
            "---\nname: gamma-skill\ndescription: Gamma\n---\n\nDo gamma.\n",
        )
        .unwrap();
        std::fs::create_dir_all(&catalog).unwrap();
        std::fs::write(
            catalog.join("delta.json"),
            serde_json::json!({
                "name": "delta-skill",
                "description": "Delta",
                "version": "0.2.0",
                "instructions": "Do delta."
            })
            .to_string(),
        )
        .unwrap();
        let preview = inspect_source(&root, &catalog).unwrap();
        let names: Vec<&str> = preview
            .candidates
            .iter()
            .map(|c| c.definition.name.as_str())
            .collect();
        assert_eq!(names, vec!["delta-skill", "gamma-skill"]);

        // Unsupported/invalid sources fail before changing anything.
        let bad = dir.0.join("bad.json");
        std::fs::write(
            &bad,
            serde_json::json!({"format": BUNDLE_FORMAT, "version": 99, "skills": []}).to_string(),
        )
        .unwrap();
        assert!(inspect_source(&root, &bad)
            .unwrap_err()
            .contains("version 99"));
        let bad_name = dir.0.join("Bad Name.md");
        std::fs::write(&bad_name, "---\nname: Bad Name\n---\n\ntext").unwrap();
        assert!(inspect_source(&root, &bad_name).is_err());
        let wrong_extension = dir.0.join("bad.png");
        std::fs::write(&wrong_extension, "text").unwrap();
        assert!(inspect_source(&root, &wrong_extension).is_err());
    }

    #[test]
    fn installed_library_skills_join_discovery_without_shadowing_existing_roots() {
        use crate::skills::list_skills_from_with_library;
        let dir = tmp("discovery");
        let root = dir.0.join("library");
        let project = dir.0.join("project");
        let home = dir.0.join("home");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        install(&root, &[example("review-pr", "1.2.0")], 10).unwrap();
        let skills = list_skills_from_with_library(&project, Some(&home), None, Some(&root));
        let installed = skills.iter().find(|s| s.name == "review-pr").unwrap();
        assert_eq!(installed.source, "library");
        assert_eq!(installed.scope, "user");
        assert_eq!(installed.description, "Review pull requests carefully");
        assert!(installed.path.ends_with("skills/review-pr/SKILL.md"));

        // A project or personal skill of the same name keeps winning.
        let own = project.join(".agents/skills/review-pr");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(
            own.join("SKILL.md"),
            "---\nname: review-pr\ndescription: Project copy\n---\n\nProject body.",
        )
        .unwrap();
        let skills = list_skills_from_with_library(&project, Some(&home), None, Some(&root));
        let winner = skills.iter().find(|s| s.name == "review-pr").unwrap();
        assert_eq!(winner.source, "agents");
        assert_eq!(winner.description, "Project copy");

        // Disabling the materialized path hides the library entry, like any other skill.
        let skills = list_skills_from_with_library(
            &project,
            Some(&home),
            Some(std::slice::from_ref(&installed.path)),
            Some(&root),
        );
        assert!(!skills.iter().any(|s| s.source == "library"));
        assert!(get(&root, "review-pr").unwrap().is_some());
        assert!(get(&root, "missing").unwrap().is_none());
    }

    #[test]
    fn index_is_portable_and_survives_reload_without_ui_state() {
        let dir = tmp("persist");
        let root = dir.0.join("library");
        install(&root, &[example("alpha-skill", "0.1.0")], 1).unwrap();
        let raw = std::fs::read_to_string(index_path(&root)).unwrap();
        assert!(raw.contains("\"format\": \"native-code-skills-library\""));
        assert!(raw.contains("\"version\": 1"));
        assert!(raw.contains("\"instructions\""));
        // A fresh handle sees identical metadata and files.
        let listed = list(&root).unwrap();
        assert_eq!(listed[0].definition, example("alpha-skill", "0.1.0"));
        assert!(skill_dir(&root, "alpha-skill").join("SKILL.md").is_file());
    }

    #[test]
    fn rejects_corrupt_or_newer_index_versions() {
        let dir = tmp("index");
        let root = dir.0.join("library");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(index_path(&root), "{ not json").unwrap();
        assert!(list(&root).is_err());
        std::fs::write(
            index_path(&root),
            serde_json::json!({"format": INDEX_FORMAT, "version": 99, "skills": []}).to_string(),
        )
        .unwrap();
        assert!(list(&root).unwrap_err().contains("version 99"));
        std::fs::write(
            index_path(&root),
            serde_json::json!({"format": "other", "version": 1, "skills": []}).to_string(),
        )
        .unwrap();
        assert!(list(&root).is_err());
    }
}
