//! Portable Bot/team templates: versioned, project-independent JSON bundles
//! that can be previewed, validated and imported without touching private
//! conversations, connector credentials or provider accounts.
//!
//! A template carries identity (name, role, avatar, color), model/subscription
//! hints inherited by its sessions, its SOUL, curated memory seeds, referenced
//! or embedded skills and its habits (always imported paused). It never carries
//! projects, workspaces, chat transcripts, outbox/delegations, documents,
//! launch history or API keys — those fields do not exist in the schema and
//! unknown JSON fields are rejected.

use super::proactivity::{DEFAULT_NOTES_PER_TURN, MAX_NOTES_PER_TURN};
use super::{
    files, habits, memory, new_id, Bot, Roster, Subsessions, COLORS_BOT,
    DEFAULT_MAX_ACTIVE_SESSIONS, DEFAULT_SOUL, MAX_ACTIVE_SESSIONS, MAX_ROLE_CHARS,
};
use super::{Proactivity, QuietHours};
use crate::agent::FallbackTarget;
use crate::capabilities::CapabilityOverrides;
use crate::project_appearance::resolve_mascot_id;
use crate::skills::library::{self, SkillDefinition};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub const FORMAT: &str = "native-code-bot-template";
pub const VERSION: u32 = 1;
pub const MAX_BOTS: usize = 20;
pub const MAX_NAME_CHARS: usize = 40;
pub const MAX_TEMPLATE_NAME_CHARS: usize = 80;
pub const MAX_DESCRIPTION_CHARS: usize = 500;
pub const MAX_SOUL_BYTES: usize = 64 * 1024;
pub const MAX_SEEDS: usize = 100;
pub const MAX_SEED_CHARS: usize = 1000;
pub const MAX_HABITS: usize = habits::MAX;
pub const MAX_HABIT_INSTRUCTIONS_BYTES: usize = 32_000;
pub const MAX_SKILLS: usize = 64;
pub const MAX_SKILL_REFS: usize = 200;
pub const MAX_TEMPLATE_BYTES: usize = 2 * 1024 * 1024;

fn default_mascot() -> String {
    crate::project_appearance::MASCOTS[0].to_string()
}

fn default_color() -> u32 {
    COLORS_BOT[0]
}

fn default_max_active_sessions() -> u32 {
    DEFAULT_MAX_ACTIVE_SESSIONS
}

fn yes() -> bool {
    true
}

/// The versioned Bot/team document. `format` + `version` gate parsing before
/// the strict schema check, mirroring `theme_file`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotTemplate {
    pub format: String,
    pub version: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub bots: Vec<TemplateBot>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct TemplateBot {
    pub name: String,
    #[serde(default)]
    pub role: String,
    #[serde(default = "default_mascot")]
    pub mascot: String,
    #[serde(default = "default_color")]
    pub color: u32,
    #[serde(default)]
    pub settings: TemplateSettings,
    #[serde(default)]
    pub soul: String,
    #[serde(default)]
    pub memory_seeds: Vec<String>,
    #[serde(default)]
    pub skills: Vec<TemplateSkill>,
    #[serde(default)]
    pub disabled_skills: Vec<String>,
    #[serde(default)]
    pub habits: Vec<TemplateHabit>,
}

/// Model/subscription settings that travel with a Bot. Provider accounts and
/// keys never do; the importer simply inherits local accounts when the named
/// harness/model is available.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default, rename_all = "camelCase")]
pub struct TemplateSettings {
    pub heartbeat_minutes: u32,
    /// Omitted at their defaults, so older apps still read such templates.
    #[serde(skip_serializing_if = "is_default_proactivity")]
    pub proactivity: Proactivity,
    #[serde(skip_serializing_if = "is_default_notes")]
    pub notes_per_turn: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quiet_hours: Option<QuietHours>,
    pub max_active_sessions: u32,
    pub show_started_sessions_in_sidebar: bool,
    pub use_sidebar_folders: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subsessions: Option<Subsessions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback: Option<FallbackTarget>,
    #[serde(skip_serializing_if = "CapabilityOverrides::is_inherit")]
    pub capabilities: CapabilityOverrides,
}

impl Default for TemplateSettings {
    fn default() -> Self {
        Self {
            heartbeat_minutes: crate::bot::heartbeat::DEFAULT_MINUTES,
            proactivity: Proactivity::default(),
            notes_per_turn: DEFAULT_NOTES_PER_TURN,
            quiet_hours: None,
            max_active_sessions: default_max_active_sessions(),
            show_started_sessions_in_sidebar: false,
            use_sidebar_folders: false,
            subsessions: None,
            fallback: None,
            capabilities: CapabilityOverrides::default(),
        }
    }
}

fn is_default_proactivity(level: &Proactivity) -> bool {
    *level == Proactivity::default()
}

fn is_default_notes(notes: &u32) -> bool {
    *notes == DEFAULT_NOTES_PER_TURN
}

/// A skill reference or an embedded portable definition for one Bot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct TemplateSkill {
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub definition: Option<SkillDefinition>,
}

/// A habit definition without run history. Imports always create habits
/// paused/disabled; the user opts in per Bot after reviewing them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct TemplateHabit {
    pub name: String,
    pub instructions: String,
    pub schedule: habits::Schedule,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TemplateError {
    Malformed(String),
    WrongFormat,
    UnsupportedVersion(u32),
    Invalid(String),
}

impl std::fmt::Display for TemplateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Malformed(detail) => write!(f, "This file is not a valid Bot template: {detail}"),
            Self::WrongFormat => write!(
                f,
                "This file is not a Native Code Bot template (expected \"format\": \"{FORMAT}\")."
            ),
            Self::UnsupportedVersion(version) => write!(
                f,
                "This Bot template uses schema version {version}, but this build reads up to version {VERSION}."
            ),
            Self::Invalid(reason) => write!(f, "Invalid Bot template: {reason}"),
        }
    }
}

impl std::error::Error for TemplateError {}

fn invalid(reason: impl Into<String>) -> TemplateError {
    TemplateError::Invalid(reason.into())
}

fn single_line(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn has_control(value: &str) -> bool {
    value.chars().any(char::is_control)
}

fn check_no_secret(label: &str, text: &str) -> Result<(), TemplateError> {
    if memory::contains_secret(text) {
        return Err(invalid(format!(
            "{label} looks like it contains a secret or credential; remove it before importing"
        )));
    }
    Ok(())
}

fn valid_skill_ref(name: &str) -> bool {
    if name.is_empty() || name.len() > 96 || has_control(name) {
        return false;
    }
    name.bytes().all(|b| {
        b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b':' | b'.')
    })
}

fn validate_fallback(fallback: &Option<FallbackTarget>, index: usize) -> Result<(), TemplateError> {
    let Some(fallback) = fallback else {
        return Ok(());
    };
    let normalized = fallback.clone().normalized().ok_or_else(|| {
        invalid(format!(
            "bots[{index}].settings.fallback needs a known harness and a model"
        ))
    })?;
    if normalized.model_settings.len() > 32 {
        return Err(invalid(format!(
            "bots[{index}].settings.fallback.model_settings can contain at most 32 entries"
        )));
    }
    for (key, value) in &normalized.model_settings {
        if has_control(key) || has_control(value) {
            return Err(invalid(format!(
                "bots[{index}].settings.fallback.model_settings must be single-line text"
            )));
        }
    }
    if let Some(value) = &normalized.effort {
        if value.len() > 64 || has_control(value) {
            return Err(invalid(format!(
                "bots[{index}].settings.fallback.effort must be single-line text up to 64 characters"
            )));
        }
    }
    Ok(())
}

fn validate_subsessions(
    subsessions: &Option<Subsessions>,
    index: usize,
) -> Result<(), TemplateError> {
    let Some(subsessions) = subsessions else {
        return Ok(());
    };
    for (label, value) in [
        ("harness", &subsessions.harness),
        ("model", &subsessions.model),
        ("effort", &subsessions.effort),
    ] {
        if let Some(value) = value {
            let value = value.trim();
            if value.len() > 120 || has_control(value) {
                return Err(invalid(format!(
                    "bots[{index}].settings.subsessions.{label} must be single-line text up to 120 characters"
                )));
            }
        }
    }
    if subsessions.model.is_some()
        && subsessions
            .harness
            .as_deref()
            .is_none_or(|harness| harness.trim().is_empty())
    {
        return Err(invalid(format!(
            "bots[{index}].settings.subsessions.model requires a harness"
        )));
    }
    Ok(())
}

impl BotTemplate {
    /// Validates format, schema version, field ranges, identities, embedded
    /// skills and the no-secret rule across every text field.
    pub fn validate(&self) -> Result<(), TemplateError> {
        if self.format != FORMAT {
            return Err(TemplateError::WrongFormat);
        }
        if self.version > VERSION {
            return Err(TemplateError::UnsupportedVersion(self.version));
        }
        if self.version == 0 {
            return Err(invalid("version must be at least 1"));
        }
        let name = self.name.trim();
        if name.is_empty() || name.chars().count() > MAX_TEMPLATE_NAME_CHARS || has_control(name) {
            return Err(invalid(format!(
                "name must be 1–{MAX_TEMPLATE_NAME_CHARS} single-line characters"
            )));
        }
        if self.description.chars().count() > MAX_DESCRIPTION_CHARS
            || has_control(&self.description)
        {
            return Err(invalid(format!(
                "description must be at most {MAX_DESCRIPTION_CHARS} single-line characters"
            )));
        }
        check_no_secret("name", name)?;
        check_no_secret("description", &self.description)?;
        if self.bots.is_empty() {
            return Err(invalid("a template needs at least one Bot"));
        }
        if self.bots.len() > MAX_BOTS {
            return Err(invalid(format!(
                "a template can contain at most {MAX_BOTS} Bots"
            )));
        }
        let mut embedded: HashMap<String, SkillDefinition> = HashMap::new();
        for (index, bot) in self.bots.iter().enumerate() {
            bot.validate(index)?;
            for skill in &bot.skills {
                let Some(definition) = &skill.definition else {
                    continue;
                };
                let normalized =
                    library::normalize_definition(definition.clone()).map_err(|error| {
                        invalid(format!("bots[{index}].skills.{}: {error}", skill.name))
                    })?;
                if let Some(previous) = embedded.get(&normalized.name) {
                    if previous != &normalized {
                        return Err(invalid(format!(
                            "embedded skill {} has conflicting definitions across Bots",
                            normalized.name
                        )));
                    }
                } else {
                    embedded.insert(normalized.name.clone(), normalized);
                }
            }
        }
        Ok(())
    }

    /// Formats the template as portable JSON.
    pub fn to_json(&self) -> Result<String, TemplateError> {
        self.validate()?;
        let json = serde_json::to_string_pretty(self)
            .map(|json| json + "\n")
            .map_err(|error| TemplateError::Malformed(error.to_string()))?;
        if json.len() > MAX_TEMPLATE_BYTES {
            return Err(invalid(format!(
                "template exceeds the {} KB portable file limit",
                MAX_TEMPLATE_BYTES / 1024
            )));
        }
        Ok(json)
    }

    /// Optional human-readable companion (not importable; the JSON stays the
    /// portable source of truth). It contains only validated, redacted fields.
    pub fn to_markdown(&self) -> Result<String, TemplateError> {
        self.validate()?;
        let mut out = String::new();
        out.push_str(&format!("# {}\n\n", self.name.trim()));
        if !self.description.trim().is_empty() {
            out.push_str(&format!("{}\n\n", self.description.trim()));
        }
        out.push_str(&format!(
            "> Native Code Bot template · format `{}` v{} · {} {}\n\n",
            FORMAT,
            VERSION,
            self.bots.len(),
            if self.bots.len() == 1 { "Bot" } else { "Bots" }
        ));
        for bot in &self.bots {
            out.push_str(&format!("## {}\n\n", bot.name.trim()));
            if !bot.role.trim().is_empty() {
                out.push_str(&format!("**Role:** {}\n\n", bot.role.trim()));
            }
            out.push_str(&format!(
                "- Avatar: `{}`\n- Color: `#{:06x}`\n- Session defaults: harness {}, model {}, effort {}\n- Sub-agents: up to {}\n- Heartbeat: {}\n\n",
                bot.mascot,
                bot.color,
                bot.settings.subsessions.as_ref().and_then(|s| s.harness.as_deref()).unwrap_or("inherited"),
                bot.settings.subsessions.as_ref().and_then(|s| s.model.as_deref()).unwrap_or("inherited"),
                bot.settings.subsessions.as_ref().and_then(|s| s.effort.as_deref()).unwrap_or("inherited"),
                bot.settings.max_active_sessions,
                if bot.settings.heartbeat_minutes == 0 {
                    "off".to_string()
                } else {
                    format!("every {} min", bot.settings.heartbeat_minutes)
                }
            ));
            if let Some(fallback) = &bot.settings.fallback {
                out.push_str(&format!(
                    "- Fallback on quota limit: {} · {}{}\n",
                    fallback.harness,
                    fallback.model,
                    fallback
                        .effort
                        .as_deref()
                        .map(|effort| format!(" · {effort}"))
                        .unwrap_or_default()
                ));
            }
            if !bot.soul.trim().is_empty() {
                let fence = "~".repeat(longest_fence(&bot.soul).max(3));
                out.push_str(&format!(
                    "### SOUL\n\n{fence}markdown\n{}\n{fence}\n\n",
                    bot.soul.trim()
                ));
            }
            if !bot.memory_seeds.is_empty() {
                out.push_str("### Memory seeds\n\n");
                for seed in &bot.memory_seeds {
                    out.push_str(&format!("- {}\n", seed.trim()));
                }
                out.push('\n');
            }
            if !bot.skills.is_empty() {
                out.push_str("### Skills\n\n");
                for skill in &bot.skills {
                    let status = if skill.enabled { "enabled" } else { "disabled" };
                    let version = if skill.version.trim().is_empty() {
                        String::new()
                    } else {
                        format!(" v{}", skill.version)
                    };
                    let detail = if skill.definition.is_some() {
                        "embedded"
                    } else {
                        "reference"
                    };
                    out.push_str(&format!(
                        "- `{}`{version} — {status}, {detail}\n",
                        skill.name
                    ));
                }
                out.push('\n');
            }
            if !bot.habits.is_empty() {
                out.push_str("### Habits (paused by default)\n\n");
                for habit in &bot.habits {
                    out.push_str(&format!(
                        "- **{}** — {} ({})\n",
                        habit.name.trim(),
                        habit.instructions.trim(),
                        habit.schedule.label()
                    ));
                }
                out.push('\n');
            }
        }
        Ok(out)
    }
}

fn longest_fence(text: &str) -> usize {
    let mut longest = 0usize;
    let mut current = 0usize;
    for ch in text.chars() {
        if ch == '~' {
            current += 1;
            longest = longest.max(current);
        } else {
            current = 0;
        }
    }
    longest
}

impl TemplateBot {
    fn validate(&self, index: usize) -> Result<(), TemplateError> {
        let name = self.name.trim();
        if name.is_empty() || name.chars().count() > MAX_NAME_CHARS || has_control(name) {
            return Err(invalid(format!(
                "bots[{index}].name must be 1–{MAX_NAME_CHARS} single-line characters"
            )));
        }
        if self.role.chars().count() > MAX_ROLE_CHARS || has_control(&self.role) {
            return Err(invalid(format!(
                "bots[{index}].role must be at most {MAX_ROLE_CHARS} single-line characters"
            )));
        }
        if self.mascot.trim().is_empty()
            || self.mascot.len() > 64
            || resolve_mascot_id(self.mascot.trim()).is_none()
        {
            return Err(invalid(format!(
                "bots[{index}].mascot must name a known avatar"
            )));
        }
        if self.color > 0xffffff {
            return Err(invalid(format!(
                "bots[{index}].color must be a 24-bit RGB number"
            )));
        }
        if !(self.settings.heartbeat_minutes == 0
            || (5..=1440).contains(&self.settings.heartbeat_minutes))
        {
            return Err(invalid(format!(
                "bots[{index}].settings.heartbeatMinutes must be 0 (off) or 5–1440"
            )));
        }
        if !(1..=MAX_NOTES_PER_TURN).contains(&self.settings.notes_per_turn) {
            return Err(invalid(format!(
                "bots[{index}].settings.notesPerTurn must be 1–{MAX_NOTES_PER_TURN}"
            )));
        }
        if self
            .settings
            .quiet_hours
            .as_ref()
            .is_some_and(|window| !window.is_valid())
        {
            return Err(invalid(format!(
                "bots[{index}].settings.quietHours must be two different HH:MM times"
            )));
        }
        if !(1..=MAX_ACTIVE_SESSIONS).contains(&self.settings.max_active_sessions) {
            return Err(invalid(format!(
                "bots[{index}].settings.maxActiveSessions must be 1–{MAX_ACTIVE_SESSIONS}"
            )));
        }
        validate_subsessions(&self.settings.subsessions, index)?;
        validate_fallback(&self.settings.fallback, index)?;
        if self.soul.len() > MAX_SOUL_BYTES {
            return Err(invalid(format!(
                "bots[{index}].soul exceeds {} KB",
                MAX_SOUL_BYTES / 1024
            )));
        }
        if self.soul.contains('\0') {
            return Err(invalid(format!("bots[{index}].soul contains a NUL byte")));
        }
        check_no_secret(&format!("bots[{index}].name"), name)?;
        check_no_secret(&format!("bots[{index}].role"), &self.role)?;
        check_no_secret(&format!("bots[{index}].soul"), &self.soul)?;
        if self.memory_seeds.len() > MAX_SEEDS {
            return Err(invalid(format!(
                "bots[{index}].memorySeeds can contain at most {MAX_SEEDS} seeds"
            )));
        }
        for (seed_index, seed) in self.memory_seeds.iter().enumerate() {
            let seed = seed.trim();
            if seed.is_empty() || seed.chars().count() > MAX_SEED_CHARS || has_control(seed) {
                return Err(invalid(format!(
                    "bots[{index}].memorySeeds[{seed_index}] must be 1–{MAX_SEED_CHARS} single-line characters"
                )));
            }
            check_no_secret(&format!("bots[{index}].memorySeeds[{seed_index}]"), seed)?;
        }
        if self.skills.len() > MAX_SKILLS {
            return Err(invalid(format!(
                "bots[{index}].skills can list at most {MAX_SKILLS} skills"
            )));
        }
        let mut skill_names = HashSet::new();
        for (skill_index, skill) in self.skills.iter().enumerate() {
            if !valid_skill_ref(&skill.name) {
                return Err(invalid(format!(
                    "bots[{index}].skills[{skill_index}].name must be a lowercase skill name or namespace:name"
                )));
            }
            if !skill_names.insert(skill.name.clone()) {
                return Err(invalid(format!(
                    "bots[{index}].skills lists {} twice",
                    skill.name
                )));
            }
            if !skill.version.trim().is_empty() && !library::valid_version(skill.version.trim()) {
                return Err(invalid(format!(
                    "bots[{index}].skills[{skill_index}].version must be 1–32 letters, numbers, . - + _"
                )));
            }
            if let Some(definition) = &skill.definition {
                if definition.name != skill.name {
                    return Err(invalid(format!(
                        "bots[{index}].skills[{skill_index}] definition name must match {}",
                        skill.name
                    )));
                }
                if !skill.version.trim().is_empty() && definition.version != skill.version {
                    return Err(invalid(format!(
                        "bots[{index}].skills[{skill_index}] version does not match its definition"
                    )));
                }
                let normalized =
                    library::normalize_definition(definition.clone()).map_err(|error| {
                        invalid(format!("bots[{index}].skills[{skill_index}]: {error}"))
                    })?;
                check_no_secret(
                    &format!("bots[{index}].skills[{skill_index}].description"),
                    &normalized.description,
                )?;
                check_no_secret(
                    &format!("bots[{index}].skills[{skill_index}].instructions"),
                    &normalized.instructions,
                )?;
                for resource in &normalized.resources {
                    check_no_secret(
                        &format!(
                            "bots[{index}].skills[{skill_index}] resource {}",
                            resource.path
                        ),
                        &resource.content,
                    )?;
                }
            }
        }
        if self.disabled_skills.len() > MAX_SKILL_REFS {
            return Err(invalid(format!(
                "bots[{index}].disabledSkills can list at most {MAX_SKILL_REFS} names"
            )));
        }
        let mut disabled_seen = HashSet::new();
        for (skill_index, name) in self.disabled_skills.iter().enumerate() {
            if !valid_skill_ref(name) {
                return Err(invalid(format!(
                    "bots[{index}].disabledSkills[{skill_index}] must be a lowercase skill name or namespace:name"
                )));
            }
            if !disabled_seen.insert(name.as_str()) {
                return Err(invalid(format!(
                    "bots[{index}].disabledSkills lists {name} twice"
                )));
            }
        }
        if self.habits.len() > MAX_HABITS {
            return Err(invalid(format!(
                "bots[{index}].habits can contain at most {MAX_HABITS} habits"
            )));
        }
        for (habit_index, habit) in self.habits.iter().enumerate() {
            let name = habit.name.trim();
            if name.is_empty() || name.chars().count() > 120 || has_control(name) {
                return Err(invalid(format!(
                    "bots[{index}].habits[{habit_index}].name must be 1–120 single-line characters"
                )));
            }
            if habit.instructions.trim().is_empty()
                || habit.instructions.len() > MAX_HABIT_INSTRUCTIONS_BYTES
            {
                return Err(invalid(format!(
                    "bots[{index}].habits[{habit_index}].instructions must be 1–{MAX_HABIT_INSTRUCTIONS_BYTES} bytes"
                )));
            }
            habit.schedule.validate().map_err(|error| {
                invalid(format!(
                    "bots[{index}].habits[{habit_index}].schedule: {error}"
                ))
            })?;
            check_no_secret(&format!("bots[{index}].habits[{habit_index}].name"), name)?;
            check_no_secret(
                &format!("bots[{index}].habits[{habit_index}].instructions"),
                &habit.instructions,
            )?;
        }
        Ok(())
    }
}

/// Parses and validates a template JSON document, reporting format/version
/// mismatches before schema decoding (like `theme_file::parse`).
pub fn parse(json: &str) -> Result<BotTemplate, TemplateError> {
    if json.len() > MAX_TEMPLATE_BYTES {
        return Err(TemplateError::Malformed(format!(
            "file exceeds {} KB",
            MAX_TEMPLATE_BYTES / 1024
        )));
    }
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|error| TemplateError::Malformed(error.to_string()))?;
    parse_value(value)
}

/// Validates an already-decoded JSON value (app actions receive JSON input).
pub fn parse_value(value: serde_json::Value) -> Result<BotTemplate, TemplateError> {
    match value.get("format").and_then(|format| format.as_str()) {
        Some(FORMAT) => {}
        _ => return Err(TemplateError::WrongFormat),
    }
    if let Some(version) = value.get("version").and_then(|version| version.as_u64()) {
        if version > u64::from(VERSION) {
            return Err(TemplateError::UnsupportedVersion(version as u32));
        }
    }
    let template: BotTemplate = serde_json::from_value(value)
        .map_err(|error| TemplateError::Malformed(error.to_string()))?;
    template.validate()?;
    Ok(template)
}

/// Where Bot template functions look for the installed skills library: beside
/// the Bot data folder (`<data>/bots` -> `<data>/skills-library`).
pub fn skills_root_for(bots_root: &Path) -> PathBuf {
    bots_root
        .parent()
        .unwrap_or(bots_root)
        .join("skills-library")
}

/// Options for exporting one Bot or a team.
#[derive(Clone, Debug, Default)]
pub struct ExportOptions {
    /// Template display name; defaults to the Bot name / a team label.
    pub name: String,
    pub description: String,
    /// Curated seed facts keyed by Bot id. An entry (even an empty list)
    /// replaces that Bot's own memory bullets; an absent entry exports its
    /// current memory bullets as seeds. Secrets are always redacted.
    pub seeds: HashMap<String, Vec<String>>,
}

fn memory_bullets(memory_text: &str) -> Vec<String> {
    let mut seeds = Vec::new();
    for line in memory_text.lines() {
        let line = line.trim();
        if !line.starts_with("- ") || line.contains("~~") {
            continue;
        }
        let fact = memory::fact(line);
        if !fact.trim().is_empty() {
            seeds.push(fact);
        }
    }
    seeds
}

fn curate_seeds(raw: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for seed in raw {
        if memory::contains_secret(seed) {
            continue;
        }
        let cleaned = single_line(&memory::redact(seed));
        if cleaned.is_empty() {
            continue;
        }
        let cleaned: String = cleaned.chars().take(MAX_SEED_CHARS).collect();
        let key = cleaned.to_lowercase();
        if seen.insert(key) {
            out.push(cleaned);
        }
        if out.len() >= MAX_SEEDS {
            break;
        }
    }
    out
}

fn template_from_bot(
    root: &Path,
    bot: &Bot,
    seeded: Option<&Vec<String>>,
    library: &[library::InstalledSkill],
) -> Result<TemplateBot, String> {
    let agent = files::load(root, &bot.id, None)?;
    let soul = memory::redact(agent.soul.as_deref().unwrap_or(DEFAULT_SOUL));
    if soul.len() > MAX_SOUL_BYTES {
        return Err(format!(
            "{}'s SOUL exceeds the {} KB template limit",
            bot.label(),
            MAX_SOUL_BYTES / 1024
        ));
    }
    let raw_seeds = match seeded {
        Some(seeds) => seeds.clone(),
        None => memory_bullets(&agent.memory),
    };
    let memory_seeds = curate_seeds(&raw_seeds);
    let mut disabled_skills: Vec<String> = bot
        .disabled_skills
        .iter()
        .map(|name| name.trim().to_string())
        .filter(|name| valid_skill_ref(name))
        .collect();
    disabled_skills.sort();
    disabled_skills.dedup();
    let mut skills: Vec<TemplateSkill> = library
        .iter()
        .map(|installed| TemplateSkill {
            name: installed.definition.name.clone(),
            version: installed.definition.version.clone(),
            enabled: !bot
                .disabled_skills
                .iter()
                .any(|name| name == &installed.definition.name),
            definition: Some(installed.definition.clone()),
        })
        .collect();
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    for name in &disabled_skills {
        if !skills.iter().any(|skill| &skill.name == name) {
            skills.push(TemplateSkill {
                name: name.clone(),
                version: String::new(),
                enabled: false,
                definition: None,
            });
        }
    }
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    let habits = habits::load(root, &bot.id)?
        .into_iter()
        .map(|habit| TemplateHabit {
            name: habit.name,
            instructions: habit.instructions,
            schedule: habit.schedule,
        })
        .collect::<Vec<_>>();
    Ok(TemplateBot {
        name: bot.label(),
        role: bot.role.clone(),
        mascot: bot.mascot.clone(),
        color: bot.color,
        settings: TemplateSettings {
            heartbeat_minutes: bot.heartbeat_minutes,
            proactivity: bot.proactivity,
            notes_per_turn: bot.notes_per_turn,
            quiet_hours: bot.quiet_hours.clone(),
            max_active_sessions: bot.max_active_sessions,
            show_started_sessions_in_sidebar: bot.show_started_sessions_in_sidebar,
            use_sidebar_folders: bot.use_sidebar_folders,
            subsessions: bot.subsessions.clone().and_then(Subsessions::normalized),
            fallback: bot.fallback.clone().and_then(FallbackTarget::normalized),
            capabilities: bot.capabilities,
        },
        soul,
        memory_seeds,
        skills,
        disabled_skills,
        habits,
    })
}

/// Exports the selected Bots (one Bot or a team) as a validated portable
/// template. Project paths, workspaces, sessions, chats, documents, outbox and
/// provider/federated credentials are never read into the document.
pub fn export_template(
    root: &Path,
    roster: &Roster,
    ids: &[String],
    options: &ExportOptions,
) -> Result<BotTemplate, String> {
    if ids.is_empty() {
        return Err("Choose at least one Bot to export".into());
    }
    if ids.len() > MAX_BOTS {
        return Err(format!("Export at most {MAX_BOTS} Bots per template"));
    }
    let mut seen = HashSet::new();
    let mut selected = Vec::new();
    for id in ids {
        if !seen.insert(id.as_str()) {
            continue;
        }
        let bot = roster
            .get(id)
            .ok_or_else(|| format!("Bot not found: {id}"))?;
        selected.push(bot);
    }
    let library_root = skills_root_for(root);
    let installed = library::list(&library_root)
        .map_err(|error| format!("Cannot read installed skills while exporting: {error}"))?;
    let mut bots = Vec::with_capacity(selected.len());
    for bot in selected {
        let seeded = options.seeds.get(&bot.id);
        bots.push(template_from_bot(root, bot, seeded, &installed)?);
    }
    let name = if options.name.trim().is_empty() {
        if bots.len() == 1 {
            bots[0].name.clone()
        } else {
            format!("{} Bot team", bots.len())
        }
    } else {
        options.name.trim().to_string()
    };
    let template = BotTemplate {
        format: FORMAT.into(),
        version: VERSION,
        name,
        description: options.description.trim().to_string(),
        bots,
    };
    template.validate().map_err(|error| error.to_string())?;
    let bytes = serde_json::to_vec(&template).map_err(|error| error.to_string())?;
    if bytes.len() > MAX_TEMPLATE_BYTES {
        return Err(format!(
            "This template would exceed the {} KB portable file limit; remove some skills or Bots",
            MAX_TEMPLATE_BYTES / 1024
        ));
    }
    Ok(template)
}

/// Convenience wrapper for a single Bot export.
pub fn export_bot(
    root: &Path,
    roster: &Roster,
    id: &str,
    options: &ExportOptions,
) -> Result<BotTemplate, String> {
    export_template(root, roster, &[id.to_string()], options)
}

fn clean_skill_refs(names: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for name in names {
        let name = name.trim().to_string();
        if valid_skill_ref(&name) && seen.insert(name.clone()) {
            out.push(name);
        }
    }
    out
}

fn unique_bot_name(base: &str, taken: &HashSet<String>) -> String {
    let base = single_line(base);
    let base: String = base.chars().take(MAX_NAME_CHARS).collect();
    if !taken.contains(&base.to_lowercase()) {
        return base;
    }
    for number in 2..=9999u32 {
        let suffix = format!(" {number}");
        let keep = MAX_NAME_CHARS.saturating_sub(suffix.chars().count());
        let mut stem: String = base.chars().take(keep).collect();
        stem = stem.trim_end().to_string();
        let candidate = format!("{stem}{suffix}");
        if !taken.contains(&candidate.to_lowercase()) {
            return candidate;
        }
    }
    format!(
        "{} copy",
        base.chars().take(MAX_NAME_CHARS - 5).collect::<String>()
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BotImportAction {
    Create,
    Rename {
        from: String,
        name: String,
    },
    Replace {
        existing_id: String,
        existing_name: String,
    },
}

impl BotImportAction {
    pub fn label(&self) -> String {
        match self {
            Self::Create => "Create".into(),
            Self::Rename { name, .. } => format!("Rename to {name}"),
            Self::Replace { existing_name, .. } => format!("Replace {existing_name}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewBot {
    pub index: usize,
    pub template_name: String,
    pub final_name: String,
    pub role: String,
    pub mascot: String,
    pub color: u32,
    pub action: BotImportAction,
    pub soul_bytes: usize,
    pub seed_count: usize,
    pub habit_count: usize,
    pub skill_count: usize,
    pub disabled_skill_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewSkill {
    pub name: String,
    pub version: String,
    pub embedded: bool,
    pub action: library::InstallAction,
}

/// Detailed, side-effect-free preview shown before applying an import.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportPreview {
    pub template_name: String,
    pub description: String,
    pub version: u32,
    pub bots: Vec<PreviewBot>,
    pub skills: Vec<PreviewSkill>,
    pub unresolved_skills: Vec<String>,
    pub habits_paused: usize,
    pub replace_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportOptions {
    /// Explicit confirmation to replace existing Bots that share a name.
    /// When false, conflicts are renamed with a numeric suffix instead.
    pub overwrite: bool,
    /// Install embedded skill definitions into the local library (updating
    /// only when their version differs).
    pub import_skills: bool,
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self {
            overwrite: false,
            import_skills: true,
        }
    }
}

fn plan_import(
    roster: &Roster,
    template: &BotTemplate,
    options: &ImportOptions,
) -> Vec<PreviewBot> {
    let mut taken: HashSet<String> = roster
        .bots
        .iter()
        .map(|bot| bot.label().to_lowercase())
        .collect();
    let mut replaced_ids: HashSet<String> = HashSet::new();
    let mut plans = Vec::with_capacity(template.bots.len());
    for (index, bot) in template.bots.iter().enumerate() {
        let template_name: String = single_line(bot.name.trim())
            .chars()
            .take(MAX_NAME_CHARS)
            .collect();
        let existing = options
            .overwrite
            .then(|| {
                roster.bots.iter().find(|bot| {
                    !replaced_ids.contains(&bot.id)
                        && bot.label().eq_ignore_ascii_case(&template_name)
                })
            })
            .flatten();
        let (final_name, action) = if let Some(existing) = existing {
            replaced_ids.insert(existing.id.clone());
            (
                template_name.clone(),
                BotImportAction::Replace {
                    existing_id: existing.id.clone(),
                    existing_name: existing.label(),
                },
            )
        } else {
            let final_name = unique_bot_name(&template_name, &taken);
            let action = if final_name == template_name {
                BotImportAction::Create
            } else {
                BotImportAction::Rename {
                    from: template_name.clone(),
                    name: final_name.clone(),
                }
            };
            taken.insert(final_name.to_lowercase());
            (final_name, action)
        };
        let disabled = clean_skill_refs(
            bot.disabled_skills.iter().cloned().chain(
                bot.skills
                    .iter()
                    .filter(|skill| !skill.enabled)
                    .map(|skill| skill.name.clone()),
            ),
        );
        plans.push(PreviewBot {
            index,
            template_name,
            final_name,
            role: bot.role.trim().to_string(),
            mascot: bot.mascot.trim().to_string(),
            color: bot.color,
            action,
            soul_bytes: bot.soul.len(),
            seed_count: bot.memory_seeds.len(),
            habit_count: bot.habits.len(),
            skill_count: bot.skills.len(),
            disabled_skill_count: disabled.len(),
        });
    }
    plans
}

/// Builds the detailed preview: every Bot with its final name and action
/// (create / rename / replace), skill actions, unresolved references and how
/// many habits will be imported paused.
pub fn preview_import(
    roster: &Roster,
    template: &BotTemplate,
    options: &ImportOptions,
    bots_root: &Path,
) -> Result<ImportPreview, String> {
    template.validate().map_err(|error| error.to_string())?;
    let skills_root = skills_root_for(bots_root);
    let installed = library::list(&skills_root)
        .map_err(|error| format!("Cannot read installed skills: {error}"))?;
    let bots = plan_import(roster, template, options);
    let mut embedded: HashMap<String, SkillDefinition> = HashMap::new();
    let mut references: Vec<String> = Vec::new();
    for bot in &template.bots {
        for skill in &bot.skills {
            match &skill.definition {
                Some(definition) => {
                    let normalized = library::normalize_definition(definition.clone())
                        .map_err(|error| error.to_string())?;
                    embedded
                        .entry(normalized.name.clone())
                        .or_insert(normalized);
                }
                None => references.push(skill.name.clone()),
            }
        }
        references.extend(bot.disabled_skills.iter().cloned());
    }
    let mut skills = Vec::new();
    let embedded_names: HashSet<String> = embedded.keys().cloned().collect();
    let mut names: Vec<String> = embedded.keys().cloned().collect();
    names.sort();
    for name in names {
        let definition = &embedded[&name];
        let action = match installed
            .iter()
            .find(|item| item.definition.name == definition.name)
        {
            None => library::InstallAction::Install,
            Some(existing) if existing.definition.version == definition.version => {
                library::InstallAction::Unchanged
            }
            Some(existing) => library::InstallAction::Update {
                from: existing.definition.version.clone(),
            },
        };
        skills.push(PreviewSkill {
            name: definition.name.clone(),
            version: definition.version.clone(),
            embedded: true,
            action,
        });
    }
    references.retain(|name| !embedded_names.contains(name));
    let mut seen_refs = HashSet::new();
    references.retain(|name| seen_refs.insert(name.clone()));
    references.sort();
    let mut unresolved = Vec::new();
    for name in references {
        if !valid_skill_ref(&name) {
            continue;
        }
        if let Some(existing) = installed.iter().find(|item| item.definition.name == name) {
            skills.push(PreviewSkill {
                name,
                version: existing.definition.version.clone(),
                embedded: false,
                action: library::InstallAction::Unchanged,
            });
        } else {
            unresolved.push(name);
        }
    }
    let habits_paused = template.bots.iter().map(|bot| bot.habits.len()).sum();
    let replace_count = bots
        .iter()
        .filter(|bot| matches!(bot.action, BotImportAction::Replace { .. }))
        .count();
    Ok(ImportPreview {
        template_name: template.name.trim().to_string(),
        description: template.description.trim().to_string(),
        version: template.version,
        bots,
        skills,
        unresolved_skills: unresolved,
        habits_paused,
        replace_count,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedBot {
    pub id: String,
    pub name: String,
    pub replaced: bool,
    pub renamed_from: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportOutcome {
    pub template_name: String,
    pub bots: Vec<ImportedBot>,
    pub skills: library::InstallReport,
    pub unresolved_skills: Vec<String>,
    pub habits_paused: usize,
}

fn seed_memory_text(seeds: &[String]) -> String {
    let day = memory::date();
    let mut out = String::new();
    let mut seen = HashSet::new();
    let mut count = 0usize;
    for seed in seeds {
        let fact = single_line(&memory::redact(seed));
        if fact.is_empty() {
            continue;
        }
        let fact: String = fact.chars().take(MAX_SEED_CHARS).collect();
        if !seen.insert(fact.to_lowercase()) {
            continue;
        }
        let Ok(line) = memory::entry(&fact, &day, None) else {
            continue;
        };
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&line);
        count += 1;
        if count >= MAX_SEEDS {
            break;
        }
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

fn paused_habits(habits: &[TemplateHabit], now: u64) -> Vec<habits::Habit> {
    habits
        .iter()
        .map(|habit| habits::Habit {
            id: new_id(),
            name: habit.name.trim().to_string(),
            instructions: habit.instructions.trim().to_string(),
            schedule: habit.schedule.clone(),
            enabled: false,
            created_at: now,
            next_run_at: 0,
            last_run_at: None,
            last_outcome: None,
            last_error: None,
            runs: Vec::new(),
            run_requested: false,
            running_since: None,
            from_card: None,
        })
        .collect()
}

/// Applies a validated template to the roster, writing each Bot's `SOUL.md`,
/// `MEMORY.md` seeds and paused `habits.json` under `bots_root`. Existing
/// Bots are only replaced when `options.overwrite` is true; otherwise name
/// conflicts are renamed. The roster is left untouched on validation error.
pub fn apply_import(
    root: &Path,
    roster: &mut Roster,
    template: &BotTemplate,
    options: &ImportOptions,
) -> Result<ImportOutcome, String> {
    template.validate().map_err(|error| error.to_string())?;
    let skills_root = skills_root_for(root);
    let preview = preview_import(roster, template, options, root)?;
    if preview.replace_count > 0 && !options.overwrite {
        return Err("Import would replace existing Bots; confirm overwrite explicitly".into());
    }
    let plans = plan_import(roster, template, options);
    let now = crate::time::now_ms();

    let mut embedded: Vec<SkillDefinition> = Vec::new();
    let mut seen_skills = HashSet::new();
    for bot in &template.bots {
        for skill in &bot.skills {
            if let Some(definition) = &skill.definition {
                let normalized = library::normalize_definition(definition.clone())
                    .map_err(|error| error.to_string())?;
                if seen_skills.insert(normalized.name.clone()) {
                    embedded.push(normalized);
                }
            }
        }
    }
    embedded.sort_by(|a, b| a.name.cmp(&b.name));
    let skill_report = if options.import_skills && !embedded.is_empty() {
        library::install(&skills_root, &embedded, now)?
    } else {
        library::InstallReport::default()
    };

    let mut next = roster.clone();
    let mut outcome_bots = Vec::with_capacity(plans.len());
    let mut created_dirs: Vec<PathBuf> = Vec::new();
    for (template_bot, plan) in template.bots.iter().zip(plans.iter()) {
        let mascot = resolve_mascot_id(template_bot.mascot.trim()).ok_or("Unknown mascot")?;
        let (mut bot, replaced, renamed_from) = match &plan.action {
            BotImportAction::Replace { existing_id, .. } => {
                let existing = next
                    .get(existing_id)
                    .cloned()
                    .ok_or_else(|| format!("Bot to replace no longer exists: {existing_id}"))?;
                (existing, true, None)
            }
            BotImportAction::Rename { from, name } => (
                Bot {
                    id: new_id(),
                    ..Default::default()
                },
                false,
                (from != name).then_some(from.clone()),
            ),
            BotImportAction::Create => (
                Bot {
                    id: new_id(),
                    ..Default::default()
                },
                false,
                None,
            ),
        };
        let replaced_id = replaced.then(|| bot.id.clone());
        let new_id_value = bot.id.clone();
        if replaced {
            bot.habit_sessions.clear();
        }
        bot.name = plan.final_name.clone();
        bot.role = template_bot
            .role
            .trim()
            .chars()
            .take(MAX_ROLE_CHARS)
            .collect();
        bot.mascot = mascot;
        bot.color = template_bot.color.min(0xffffff);
        bot.heartbeat_minutes = template_bot.settings.heartbeat_minutes;
        bot.proactivity = template_bot.settings.proactivity;
        bot.notes_per_turn = template_bot.settings.notes_per_turn;
        bot.quiet_hours = template_bot.settings.quiet_hours.clone();
        bot.max_active_sessions = template_bot.settings.max_active_sessions;
        bot.show_started_sessions_in_sidebar =
            template_bot.settings.show_started_sessions_in_sidebar;
        bot.use_sidebar_folders = template_bot.settings.use_sidebar_folders;
        bot.subsessions = template_bot
            .settings
            .subsessions
            .clone()
            .and_then(Subsessions::normalized);
        bot.fallback = template_bot
            .settings
            .fallback
            .clone()
            .and_then(FallbackTarget::normalized);
        bot.capabilities = template_bot.settings.capabilities;
        bot.disabled_skills = clean_skill_refs(
            template_bot.disabled_skills.iter().cloned().chain(
                template_bot
                    .skills
                    .iter()
                    .filter(|skill| !skill.enabled)
                    .map(|skill| skill.name.clone()),
            ),
        );
        bot.normalize();

        let soul = if template_bot.soul.trim().is_empty() {
            DEFAULT_SOUL.to_string()
        } else {
            template_bot.soul.clone()
        };
        let memory_text = seed_memory_text(&template_bot.memory_seeds);
        let habits = paused_habits(&template_bot.habits, now);
        let habits_json =
            serde_json::to_string_pretty(&habits).map_err(|error| error.to_string())? + "\n";
        let write_result = (|| -> Result<(), String> {
            files::save(root, &new_id_value, None, "SOUL.md", &soul, None)?;
            files::save(root, &new_id_value, None, "MEMORY.md", &memory_text, None)?;
            files::save(root, &new_id_value, None, "habits.json", &habits_json, None)?;
            Ok(())
        })();
        if let Err(error) = write_result {
            if !replaced {
                let _ = std::fs::remove_dir_all(root.join(&new_id_value));
            }
            for dir in &created_dirs {
                let _ = std::fs::remove_dir_all(dir);
            }
            return Err(error);
        }
        if !replaced {
            created_dirs.push(root.join(&new_id_value));
        }
        if let Some(existing_id) = replaced_id {
            if let Some(slot) = next.get_mut(&existing_id) {
                *slot = bot;
            }
        } else {
            next.bots.push(bot);
        }
        outcome_bots.push(ImportedBot {
            id: new_id_value,
            name: plan.final_name.clone(),
            replaced,
            renamed_from,
        });
    }
    next.normalize();
    *roster = next;
    Ok(ImportOutcome {
        template_name: template.name.trim().to_string(),
        bots: outcome_bots,
        skills: skill_report,
        unresolved_skills: preview.unresolved_skills,
        habits_paused: preview.habits_paused,
    })
}

/// File-name slug for the export dialog's suggested name.
pub fn suggested_filename(template: &BotTemplate) -> String {
    let trimmed = template.name.trim();
    let slug = crate::skills::slug_name(trimmed);
    if slug.is_empty() {
        "bot-template.json".into()
    } else {
        format!("{slug}.bot-template.json")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skills::library::{self, SkillDefinition, SkillResource};
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static SEQ: AtomicU64 = AtomicU64::new(0);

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
            let seq = SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "native-code-template-{label}-{}-{stamp}-{seq}",
                std::process::id()
            ));
            match std::fs::create_dir(&dir) {
                Ok(()) => return Tmp(dir),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("{error}"),
            }
        }
    }

    fn root_for(dir: &Tmp) -> PathBuf {
        dir.0.join("bots")
    }

    // Built at runtime so repository secret scanners never see a token-shaped
    // literal, while the app's own redaction patterns still match the value.
    fn fixture_github_pat() -> String {
        format!("github_pat_{}", "abcdefghijklmnopqrstuvwx1234567890")
    }

    fn fixture_ghp() -> String {
        format!("ghp_{}", "abcdefghijklmnopqrstuvwx1234567890")
    }

    fn fixture_sk() -> String {
        format!("sk-{}", "abcdefghijklmnopqrstuvwx")
    }

    fn skill(name: &str, version: &str) -> SkillDefinition {
        SkillDefinition {
            name: name.into(),
            description: format!("{name} description"),
            version: version.into(),
            tags: vec!["review".into()],
            author: Some("Native Code".into()),
            source: Some("tests".into()),
            entry: "SKILL.md".into(),
            instructions: format!("# {name}\n\nFollow the checklist."),
            resources: vec![SkillResource {
                path: "references/checklist.md".into(),
                content: "- Check tests\n".into(),
            }],
        }
    }

    fn seed_bot(root: &Path, roster: &mut Roster, name: &str) -> String {
        let id = roster.create(Vec::new()).id.clone();
        let bot = roster.get_mut(&id).unwrap();
        bot.name = name.into();
        bot.role = "Reviews pull requests".into();
        bot.mascot = "cat".into();
        bot.color = 0x459cf7;
        bot.heartbeat_minutes = 30;
        bot.max_active_sessions = 4;
        bot.show_started_sessions_in_sidebar = true;
        bot.use_sidebar_folders = true;
        bot.subsessions = Some(Subsessions {
            harness: Some("codex".into()),
            model: Some("gpt-5".into()),
            effort: Some("low".into()),
        });
        bot.fallback = Some(FallbackTarget {
            harness: "claude".into(),
            model: "claude-sonnet-5".into(),
            model_settings: std::collections::HashMap::from([(
                "fast".to_string(),
                "true".to_string(),
            )]),
            effort: Some("high".into()),
        });
        bot.workplace = crate::desktops::BotWorkplace {
            place: Some(crate::desktops::Workplace::Host),
            allow_host: true,
            host_unattended: true,
        };
        bot.capabilities.browser = crate::capabilities::CapabilityOverride::Off;
        bot.projects = vec!["C:/private/client-repo".into()];
        bot.session_id = Some(42);
        bot.outbox.push(super::super::Message {
            id: "out-1".into(),
            text: format!("private chat transcript text {}", fixture_sk()),
            sent_at: Some(1),
            internal: false,
            unattended: false,
            error: None,
            attachments: vec!["C:/secret/file".into()],
            delegation: None,
            room: None,
            thread: None,
            mode: crate::delivery::SendMode::Queue,
            delivery: crate::delivery::DeliveryStatus::Queued,
            telegram: None,
        });
        files::save(
            root,
            &id,
            None,
            "SOUL.md",
            &format!("# Soul\n\nAlways cite sources. Token: {}", fixture_sk()),
            None,
        )
        .unwrap();
        let memory = format!(
            "# Memory\n\n- 2026-01-01 · User prefers concise code reviews\n- 2026-01-02 · {} leaked\n",
            fixture_github_pat()
        );
        files::save(root, &id, None, "MEMORY.md", &memory, None).unwrap();
        let habit = habits::Habit::new(
            "Weekly review".into(),
            "Review open PRs".into(),
            habits::Schedule {
                schedule_kind: "weekly".into(),
                minute: 15,
                time: "09:30".into(),
                day_of_week: 1,
            },
            1_700_000_000_000,
        )
        .unwrap();
        files::save(
            root,
            &id,
            None,
            "habits.json",
            &serde_json::to_string(&vec![habit]).unwrap(),
            None,
        )
        .unwrap();
        id
    }

    #[test]
    fn single_bot_roundtrip_redacts_secrets_drops_private_state_and_pauses_habits() {
        let dir = tmp("roundtrip");
        let root = root_for(&dir);
        std::fs::create_dir_all(&root).unwrap();
        let skills_root = skills_root_for(&root);
        library::install(&skills_root, &[skill("review-pr", "1.0.0")], 1).unwrap();
        let mut roster = Roster::default();
        let id = seed_bot(&root, &mut roster, "Atlas");
        roster.get_mut(&id).unwrap().disabled_skills = vec!["other-skill".into()];
        let template = export_bot(&root, &roster, &id, &ExportOptions::default()).unwrap();
        assert_eq!(template.format, FORMAT);
        assert_eq!(template.version, 1);
        assert_eq!(template.bots.len(), 1);
        let bot = &template.bots[0];
        assert_eq!(bot.name, "Atlas");
        assert_eq!(bot.role, "Reviews pull requests");
        assert_eq!(bot.mascot, "cat");
        assert_eq!(bot.color, 0x459cf7);
        assert_eq!(bot.settings.max_active_sessions, 4);
        assert_eq!(bot.settings.heartbeat_minutes, 30);
        assert!(bot.settings.show_started_sessions_in_sidebar);
        assert!(bot.settings.use_sidebar_folders);
        assert_eq!(
            bot.settings
                .subsessions
                .as_ref()
                .unwrap()
                .harness
                .as_deref(),
            Some("codex")
        );
        assert_eq!(bot.settings.fallback.as_ref().unwrap().harness, "claude");
        assert_eq!(
            bot.settings.fallback.as_ref().unwrap().model,
            "claude-sonnet-5"
        );
        assert_eq!(
            bot.settings.fallback.as_ref().unwrap().effort.as_deref(),
            Some("high")
        );
        assert_eq!(
            bot.settings.capabilities.browser,
            crate::capabilities::CapabilityOverride::Off
        );
        assert!(bot.soul.contains("Always cite sources."));
        assert!(!bot.soul.contains(&fixture_sk()));
        assert_eq!(
            bot.memory_seeds,
            vec!["User prefers concise code reviews".to_string()]
        );
        assert!(!template.to_json().unwrap().contains(&fixture_github_pat()));
        let json = template.to_json().unwrap();
        // Permission to use this PC never travels with a template.
        assert!(!json.contains("allowHost") && !json.contains("workplace"));
        for forbidden in [
            "private/client-repo",
            "private chat transcript",
            "C:/secret/file",
            "sessionId",
            "projects",
            "outbox",
            "delegations",
            "launches",
            "documents",
            "apiKey",
        ] {
            assert!(!json.contains(forbidden), "template leaked {forbidden}");
        }
        assert!(bot.skills.iter().any(|s| s.name == "review-pr"
            && s.enabled
            && s.version == "1.0.0"
            && s.definition.is_some()));
        assert!(bot
            .skills
            .iter()
            .any(|s| s.name == "other-skill" && !s.enabled && s.definition.is_none()));
        assert_eq!(bot.habits.len(), 1);
        assert!(bot.habits[0].name == "Weekly review");
        let json = template.to_json().unwrap();
        let parsed = parse(&json).unwrap();
        assert_eq!(parsed, template);
        let markdown = template.to_markdown().unwrap();
        assert!(markdown.contains("# Atlas"));
        assert!(!markdown.contains(&fixture_sk()));
        assert!(!markdown.contains("client-repo"));
        assert!(suggested_filename(&template).ends_with(".bot-template.json"));

        // Import into a fresh roster with a different data root.
        let target_dir = tmp("roundtrip-target");
        let target_root = root_for(&target_dir);
        std::fs::create_dir_all(&target_root).unwrap();
        let mut target = Roster::default();
        let options = ImportOptions::default();
        let preview = preview_import(&target, &parsed, &options, &target_root).unwrap();
        assert_eq!(preview.bots.len(), 1);
        assert_eq!(preview.bots[0].final_name, "Atlas");
        assert_eq!(preview.bots[0].action, BotImportAction::Create);
        assert_eq!(preview.skills.len(), 1);
        assert_eq!(preview.skills[0].action, library::InstallAction::Install);
        assert_eq!(preview.habits_paused, 1);
        assert_eq!(preview.unresolved_skills, vec!["other-skill"]);
        let outcome = apply_import(&target_root, &mut target, &parsed, &options).unwrap();
        assert_eq!(outcome.bots.len(), 1);
        let imported = target.get(&outcome.bots[0].id).unwrap();
        assert_eq!(imported.name, "Atlas");
        assert_eq!(imported.role, "Reviews pull requests");
        assert_eq!(imported.mascot, "cat");
        assert_eq!(imported.color, 0x459cf7);
        assert_eq!(imported.heartbeat_minutes, 30);
        assert_eq!(imported.max_active_sessions, 4);
        assert!(imported.projects.is_empty());
        assert_eq!(imported.disabled_skills, vec!["other-skill"]);
        assert_eq!(
            imported.subsessions.as_ref().unwrap().model.as_deref(),
            Some("gpt-5")
        );
        assert_eq!(imported.fallback.as_ref().unwrap().model, "claude-sonnet-5");
        assert_eq!(
            imported.fallback.as_ref().unwrap().effort.as_deref(),
            Some("high")
        );
        // Files: soul redacted, memory seeds dated, habits stored but paused.
        let files = files::load(&target_root, &imported.id, None).unwrap();
        assert!(files.soul.unwrap().contains("Always cite sources."));
        assert!(files.memory.contains("User prefers concise code reviews"));
        assert!(!files.memory.contains("github_pat_"));
        let imported_habits = habits::load(&target_root, &imported.id).unwrap();
        assert_eq!(imported_habits.len(), 1);
        assert!(!imported_habits[0].enabled);
        assert!(!imported_habits[0].run_requested);
        assert_eq!(imported_habits[0].next_run_at, 0);
        assert!(imported_habits[0].runs.is_empty());
        // Embedded skill was installed and discoverable.
        let installed = library::list(&skills_root_for(&target_root)).unwrap();
        assert_eq!(installed.len(), 1);
        assert_eq!(installed[0].definition.name, "review-pr");
        let discovered = crate::skills::list_skills_from_with_library(
            &target_root,
            None,
            None,
            Some(&skills_root_for(&target_root)),
        );
        assert!(discovered
            .iter()
            .any(|s| s.name == "review-pr" && s.source == "library"));
    }

    #[test]
    fn team_export_renames_conflicts_and_only_replaces_with_confirmation() {
        let dir = tmp("team");
        let root = root_for(&dir);
        std::fs::create_dir_all(&root).unwrap();
        let mut roster = Roster::default();
        let first = seed_bot(&root, &mut roster, "Alpha");
        let second = seed_bot(&root, &mut roster, "Beta");
        roster.get_mut(&first).unwrap().name = "Alpha".into();
        roster.get_mut(&second).unwrap().name = "Beta".into();
        // Remove duplicate library skill need: none installed.
        let template = export_template(
            &root,
            &roster,
            &[first.clone(), second.clone()],
            &ExportOptions {
                name: "Review team".into(),
                description: "Two reviewers".into(),
                seeds: HashMap::from([(first.clone(), vec!["Custom curated seed".into()])]),
            },
        )
        .unwrap();
        assert_eq!(template.bots.len(), 2);
        assert_eq!(template.name, "Review team");
        assert_eq!(template.bots[0].memory_seeds, vec!["Custom curated seed"]);
        assert!(!template.bots[1].memory_seeds.is_empty());
        let json = template.to_json().unwrap();
        let parsed = parse(&json).unwrap();

        // Existing roster already has "Alpha" (and a second Alpha in template is deduped).
        let mut target = Roster::default();
        let existing_id = target.create(Vec::new()).id.clone();
        {
            let bot = target.get_mut(&existing_id).unwrap();
            bot.name = "Alpha".into();
            bot.projects = vec!["C:/keep/this/project".into()];
            bot.session_id = Some(7);
        }
        // Without overwrite: preview renames and existing Bot is untouched.
        let options = ImportOptions::default();
        let preview = preview_import(&target, &parsed, &options, &root).unwrap();
        assert_eq!(preview.bots.len(), 2);
        assert_eq!(
            preview.bots[0].action,
            BotImportAction::Rename {
                from: "Alpha".into(),
                name: "Alpha 2".into()
            }
        );
        assert_eq!(preview.bots[1].final_name, "Beta");
        assert_eq!(preview.replace_count, 0);
        let outcome = apply_import(&root, &mut target, &parsed, &options).unwrap();
        assert_eq!(outcome.bots.len(), 2);
        assert_eq!(target.get(&existing_id).unwrap().name, "Alpha");
        assert_eq!(target.bots.len(), 3);
        assert_eq!(outcome.bots[0].renamed_from.as_deref(), Some("Alpha"));
        assert!(!outcome.bots[0].replaced);

        // Second import without overwrite: names now conflict with both old and new.
        let preview = preview_import(&target, &parsed, &options, &root).unwrap();
        assert_eq!(preview.bots[0].final_name, "Alpha 3");
        assert_eq!(preview.bots[1].final_name, "Beta 2");

        // With overwrite, the explicitly confirmed replace reuses the existing
        // id while preserving its projects and conversation association, but
        // replaces identity, settings and files.
        let overwrite = ImportOptions {
            overwrite: true,
            import_skills: true,
        };
        let before = target.clone();
        let preview = preview_import(&target, &parsed, &overwrite, &root).unwrap();
        assert_eq!(
            preview.bots[0].action,
            BotImportAction::Replace {
                existing_id: existing_id.clone(),
                existing_name: "Alpha".into()
            }
        );
        assert_eq!(preview.replace_count, 2);
        let outcome = apply_import(&root, &mut target, &parsed, &overwrite).unwrap();
        let replaced = outcome
            .bots
            .iter()
            .find(|bot| bot.id == existing_id && bot.replaced)
            .unwrap();
        assert_eq!(replaced.name, "Alpha");
        let bot = target.get(&existing_id).unwrap();
        assert_eq!(bot.name, "Alpha");
        assert_eq!(bot.projects, vec!["C:/keep/this/project".to_string()]);
        assert_eq!(bot.session_id, Some(7));
        assert_eq!(bot.role, "Reviews pull requests");
        assert_eq!(bot.heartbeat_minutes, 30);
        // Both template Bots replaced their same-name locals; no new Bot added.
        assert_eq!(target.bots.len(), before.bots.len());
        assert!(outcome.bots.iter().all(|bot| bot.replaced));
        let files = files::load(&root, &existing_id, None).unwrap();
        assert!(files.soul.unwrap().contains("Always cite sources."));
        // Existing has habits disabled after replace.
        assert!(habits::load(&root, &existing_id)
            .unwrap()
            .iter()
            .all(|habit| !habit.enabled));
    }

    #[test]
    fn duplicate_names_inside_a_template_are_renamed_on_import() {
        let dir = tmp("dedupe");
        let root = root_for(&dir);
        std::fs::create_dir_all(&root).unwrap();
        let template = BotTemplate {
            format: FORMAT.into(),
            version: VERSION,
            name: "Twins".into(),
            description: String::new(),
            bots: vec![
                TemplateBot {
                    name: "Same".into(),
                    mascot: "cat".into(),
                    color: 0x112233,
                    ..simple_bot("Same")
                },
                simple_bot("Same"),
            ],
        };
        template.validate().unwrap();
        let mut roster = Roster::default();
        let preview = preview_import(&roster, &template, &ImportOptions::default(), &root).unwrap();
        assert_eq!(preview.bots[0].final_name, "Same");
        assert_eq!(preview.bots[1].final_name, "Same 2");
        let outcome =
            apply_import(&root, &mut roster, &template, &ImportOptions::default()).unwrap();
        assert_eq!(outcome.bots[0].name, "Same");
        assert_eq!(outcome.bots[1].name, "Same 2");
        assert_eq!(roster.bots.len(), 2);
        assert_ne!(outcome.bots[0].id, outcome.bots[1].id);
        assert!(outcome.bots[0].id.bytes().all(|b| b.is_ascii_hexdigit()));
        // Overwrite with duplicates never replaces the same existing Bot twice.
        let preview = preview_import(
            &roster,
            &template,
            &ImportOptions {
                overwrite: true,
                import_skills: true,
            },
            &root,
        )
        .unwrap();
        assert_eq!(preview.replace_count, 1);
        assert_eq!(preview.bots[1].final_name, "Same 3");
    }

    fn simple_bot(name: &str) -> TemplateBot {
        TemplateBot {
            name: name.into(),
            role: "Helper".into(),
            mascot: "ghost".into(),
            color: 0x8b949c,
            settings: TemplateSettings::default(),
            soul: "# Soul\n\nBe helpful.".into(),
            memory_seeds: vec!["Knows the project conventions".into()],
            skills: Vec::new(),
            disabled_skills: Vec::new(),
            habits: Vec::new(),
        }
    }

    #[test]
    fn invalid_schema_versions_and_credential_fields_are_rejected() {
        let base = json!({
            "format": FORMAT,
            "version": VERSION,
            "name": "Valid",
            "bots": [{
                "name": "Atlas",
                "role": "Helper",
                "mascot": "cat",
                "color": 0x112233,
                "soul": "# Soul",
                "memorySeeds": ["One fact"],
                "habits": [{"name": "Daily", "instructions": "Review", "schedule": {"scheduleKind": "daily", "time": "09:00", "minute": 0, "dayOfWeek": 1}}]
            }]
        });
        assert!(parse(&base.to_string()).is_ok());

        // Wrong format and newer versions get precise errors.
        let mut wrong = base.clone();
        wrong["format"] = json!("native-code-theme");
        assert!(matches!(
            parse(&wrong.to_string()),
            Err(TemplateError::WrongFormat)
        ));
        let mut newer = base.clone();
        newer["version"] = json!(99);
        assert!(matches!(
            parse(&newer.to_string()),
            Err(TemplateError::UnsupportedVersion(99))
        ));
        let mut broken = base.clone();
        broken["bots"] = json!("not-an-array");
        assert!(matches!(
            parse(&broken.to_string()),
            Err(TemplateError::Malformed(_))
        ));
        // Unknown top-level and per-Bot credential fields fail schema decoding.
        for (target, key, value) in [
            ("root", "apiKey", json!(fixture_sk())),
            ("root", "connectors", json!([{"token": "x"}])),
            ("bot", "apiKey", json!(fixture_sk())),
            ("bot", "connectorTokens", json!({"github": "ghp_x"})),
            ("bot", "projects", json!(["C:/repo"])),
            ("bot", "sessionId", json!(12)),
            ("bot", "outbox", json!(["private message"])),
        ] {
            let mut value_json = base.clone();
            if target == "root" {
                value_json[key] = value;
            } else {
                value_json["bots"][0][key] = value;
            }
            assert!(
                matches!(
                    parse(&value_json.to_string()),
                    Err(TemplateError::Malformed(_))
                ),
                "{target}.{key} should be rejected"
            );
        }
        // Invalid field ranges / identities.
        type Mutation = Box<dyn Fn(&mut serde_json::Value)>;
        let mut cases: Vec<Mutation> = Vec::new();
        cases.push(Box::new(|v| v["bots"][0]["color"] = json!(0x1ffffff)));
        cases.push(Box::new(|v| v["bots"][0]["mascot"] = json!("not-a-mascot")));
        cases.push(Box::new(|v| v["bots"][0]["name"] = json!("")));
        cases.push(Box::new(|v| {
            v["bots"][0]["role"] = json!("x".repeat(MAX_ROLE_CHARS + 1))
        }));
        cases.push(Box::new(|v| {
            v["bots"][0]["settings"]["heartbeatMinutes"] = json!(2)
        }));
        cases.push(Box::new(|v| {
            v["bots"][0]["settings"]["maxActiveSessions"] = json!(21)
        }));
        cases.push(Box::new(|v| {
            v["bots"][0]["habits"][0]["schedule"]["time"] = json!("99:99")
        }));
        cases.push(Box::new(|v| {
            v["bots"][0]["habits"][0]["instructions"] = json!("")
        }));
        cases.push(Box::new(|v| {
            v["bots"][0]["skills"] = json!([{"name": "Bad Name"}])
        }));
        cases.push(Box::new(|v| v["bots"][0]["skills"] = json!([{"name": "ok", "enabled": false, "definition": {"name": "ok", "instructions": ""}}])));
        cases.push(Box::new(|v| v["bots"].as_array_mut().unwrap().clear()));
        for (index, mutate) in cases.iter().enumerate() {
            let mut value = base.clone();
            mutate(&mut value);
            assert!(
                parse(&value.to_string()).is_err(),
                "invalid case {index} should be rejected: {value}"
            );
        }
    }

    #[test]
    fn templates_with_secret_like_text_are_rejected_on_import_but_redacted_on_export() {
        let base = json!({
            "format": FORMAT,
            "version": VERSION,
            "name": "Unsafe",
            "bots": [{
                "name": "Atlas",
                "mascot": "cat",
                "color": 0x112233,
                "soul": "# Soul"
            }]
        });
        for (path, secret) in [
            ("soul", format!("Token: {}", fixture_sk())),
            ("memorySeeds", fixture_ghp()),
            ("habits", format!("api_key = {}", fixture_sk())),
            (
                "skills",
                "Bearer abcdefghijklmnopqrstuvwxyz0123456789".to_string(),
            ),
        ] {
            let mut value = base.clone();
            match path {
                "soul" => value["bots"][0]["soul"] = json!(secret),
                "memorySeeds" => value["bots"][0]["memorySeeds"] = json!([secret]),
                "habits" => {
                    value["bots"][0]["habits"] = json!([{
                        "name": "Leaky",
                        "instructions": secret,
                        "schedule": {"scheduleKind": "daily", "time": "09:00", "minute": 0, "dayOfWeek": 1}
                    }]);
                }
                "skills" => {
                    value["bots"][0]["skills"] = json!([{
                        "name": "leaky",
                        "version": "1.0.0",
                        "definition": {"name": "leaky", "version": "1.0.0", "instructions": secret}
                    }]);
                }
                _ => unreachable!(),
            }
            let error = parse(&value.to_string()).unwrap_err().to_string();
            assert!(
                error.contains("secret") || error.contains("credential"),
                "expected secret rejection for {path}, got {error}"
            );
            assert!(!error.contains(&fixture_sk()));
        }
    }

    #[test]
    fn disabled_skill_assignment_normalizes_and_persists_in_the_roster() {
        let mut roster = Roster::default();
        let id = roster.create(Vec::new()).id.clone();
        {
            let bot = roster.get_mut(&id).unwrap();
            bot.name = "Atlas".into();
            bot.disabled_skills = vec![
                " Review-PR ".into(),
                "review-pr".into(),
                "bad name".into(),
                "".into(),
                "".into(),
            ];
        }
        roster.normalize();
        assert_eq!(roster.get(&id).unwrap().disabled_skills, vec!["review-pr"]);
        let json = serde_json::to_string(&roster).unwrap();
        let parsed: Roster = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.get(&id).unwrap().disabled_skills, vec!["review-pr"]);
        // Older rosters without the field still load with nothing disabled.
        let legacy: Roster =
            serde_json::from_str(&json.replace(",\"disabledSkills\":[\"review-pr\"]", "")).unwrap();
        assert!(legacy.get(&id).unwrap().disabled_skills.is_empty());
    }

    #[test]
    fn curated_seeds_replace_memory_and_redact_duplicates() {
        let dir = tmp("seeds");
        let root = root_for(&dir);
        std::fs::create_dir_all(&root).unwrap();
        let mut roster = Roster::default();
        let id = seed_bot(&root, &mut roster, "Atlas");
        let template = export_bot(
            &root,
            &roster,
            &id,
            &ExportOptions {
                seeds: HashMap::from([(
                    id.clone(),
                    vec![
                        "  Same   fact  ".into(),
                        "same fact".into(),
                        format!("Leaked {}", fixture_sk()),
                    ],
                )]),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(template.bots[0].memory_seeds.len(), 1);
        assert_eq!(template.bots[0].memory_seeds[0], "Same fact");
        assert!(!template.to_json().unwrap().contains(&fixture_sk()));
        // Explicit empty curation exports no seeds at all.
        let empty = export_bot(
            &root,
            &roster,
            &id,
            &ExportOptions {
                seeds: HashMap::from([(id.clone(), Vec::new())]),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(empty.bots[0].memory_seeds.is_empty());
    }
}
