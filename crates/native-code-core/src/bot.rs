//! Persistent Bot identities and app-owned context, shared by native views,
//! scheduled runs and the local app CLI. React's bots/model is the reference.
pub mod api;
pub mod automations;
pub mod bridge;
pub mod cards;
pub mod delegation;
mod desktop;
pub mod diary;
pub mod files;
pub mod habits;
pub mod heartbeat;
pub mod machine;
pub mod memory;
pub mod proactivity;
pub mod room;
pub mod template;
pub mod threads;
pub mod work;
pub(crate) use desktop::codex_home;
pub use machine::{BotMachine, ParkedChat};
pub use proactivity::{Proactivity, QuietHours};
pub use room::{BotGroup, MessageRoom, RoomRequest, RoomRequestStatus};
pub use threads::{BotThread, ThreadFolder, ThreadStatus, MAIN_THREAD};
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_memory;

use crate::{
    project_appearance::{Background, COLORS, MASCOTS},
    store::Store,
    transcript::Row,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

pub const COLORS_BOT: [u32; 9] = [
    COLORS[1], COLORS[2], COLORS[3], COLORS[4], COLORS[5], COLORS[6], COLORS[7], COLORS[8],
    0x8b63e9,
];
pub const DEFAULT_SOUL: &str =
    "# Soul\n\n## Standing instructions\n- (Add anything it should always keep in mind.)\n";
/// How many active sub-agents a Bot may run at once unless configured otherwise.
pub const DEFAULT_MAX_ACTIVE_SESSIONS: u32 = 6;
/// Upper bound accepted for a Bot's concurrent sub-agents.
pub const MAX_ACTIVE_SESSIONS: u32 = 20;
/// Upper bound for a Bot's role/description text.
pub const MAX_ROLE_CHARS: usize = 120;
/// Upper bound for a Bot category name.
pub const MAX_CATEGORY_NAME_CHARS: usize = 40;
/// Upper bound for categories in one roster.
pub const MAX_CATEGORIES: usize = 50;
pub fn new_id() -> String {
    format!("{:032x}", rand::random::<u128>())
}
/// A user-defined group of Bots, ordered in the roster. A Bot belongs to at
/// most one category; bots without one sit under "Uncategorized".
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BotCategory {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub collapsed: bool,
}
impl Default for BotCategory {
    fn default() -> Self {
        Self {
            id: new_id(),
            name: String::new(),
            collapsed: false,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Bot {
    pub id: String,
    pub session_id: Option<i64>,
    /// Keep a missing desktop association visible instead of silently starting
    /// a replacement conversation when its saved UUID cannot be resolved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unavailable_session: Option<String>,
    pub name: String,
    /// A short description of what this Bot does, shown on its card, its
    /// profile and its empty chat. Optional; empty means no role is shown.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub role: String,
    pub mascot: String,
    pub color: u32,
    pub projects: Vec<String>,
    /// Archived Bots keep their files, memory and history but stop running
    /// heartbeats, habits and conversations until restored.
    #[serde(default)]
    pub archived: bool,
    /// Pinned Bots stay in a Pinned section at the top of the Bots column.
    #[serde(default)]
    pub pinned: bool,
    /// Id of the roster category this Bot belongs to; `None` is uncategorized.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// Concurrent background sub-agents this Bot may have running at once.
    #[serde(default = "default_max_active_sessions")]
    pub max_active_sessions: u32,
    pub show_started_sessions_in_sidebar: bool,
    pub use_sidebar_folders: bool,
    pub background: Option<Background>,
    pub launches: Vec<Launch>,
    pub documents: Vec<Document>,
    /// References last projected from desktop blocks, to reconcile deletions.
    #[serde(default)]
    pub desktop_document_ids: Vec<String>,
    #[serde(default)]
    pub desktop_launch_ids: Vec<i64>,
    pub outbox: Vec<Message>,
    /// Delegation threads this Bot takes part in: outgoing sends it started
    /// and incoming delegations it received. Persisted with the roster so
    /// statuses, cards and reply routing survive reloads.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub delegations: Vec<delegation::Delegation>,
    pub pending_reports: Vec<String>,
    pub habit_sessions: Vec<i64>,
    pub seen_rows: usize,
    /// Minutes of inactivity before a heartbeat; zero turns heartbeats off.
    pub heartbeat_minutes: u32,
    /// How much it says while working and when nobody asked.
    #[serde(default)]
    pub proactivity: Proactivity,
    /// Progress notes it may post in one turn.
    #[serde(default = "default_notes_per_turn")]
    pub notes_per_turn: u32,
    /// Daily local window in which it starts nothing and sends no unprompted
    /// messages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet_hours: Option<QuietHours>,
    /// The model and effort for sessions it starts without naming any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subsessions: Option<Subsessions>,
    /// One-shot model target used when this Bot's turns exhaust quota.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<crate::agent::FallbackTarget>,
    /// Browser and Computer Use overrides for this Bot's sessions.
    #[serde(
        default,
        skip_serializing_if = "crate::capabilities::CapabilityOverrides::is_inherit"
    )]
    pub capabilities: crate::capabilities::CapabilityOverrides,
    /// Where it works, and whether it may ever use this PC. Only the user sets
    /// it: agents can read it but no tool or template changes it.
    #[serde(
        default,
        skip_serializing_if = "crate::desktops::BotWorkplace::is_default"
    )]
    pub workplace: crate::desktops::BotWorkplace,
    /// The paired machine it runs on; `None` is this computer. Only the user
    /// sets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<machine::BotMachine>,
    /// Its conversations at the places it does not run in now.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parked: Vec<machine::ParkedChat>,
    /// Skills hidden from this Bot's picker and prompt expansion, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled_skills: Vec<String>,
    /// The Bot's conversations; the first one is its original chat.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub threads: Vec<threads::BotThread>,
    /// The thread the Bot's chat shows; `None` is the main one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_thread: Option<String>,
    /// Whether the sidebar hides this Bot's thread list.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub threads_collapsed: bool,
    /// Folders collapsed in this Bot's thread list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collapsed_folders: Vec<String>,
}

/// What a Bot's sessions start with when it names no provider, model or
/// effort itself. Each part left unset is inherited from the Bot, as before.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Subsessions {
    pub harness: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
}
impl Subsessions {
    /// None when every part is inherited, as a cleared setting is kept.
    pub fn normalized(self) -> Option<Self> {
        let keep = |v: Option<String>| v.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
        let harness = keep(self.harness);
        let next = Self {
            // A model belongs to its provider; without one it can't be named.
            model: harness.as_ref().and(keep(self.model)),
            harness,
            effort: keep(self.effort),
        };
        (next != Self::default()).then_some(next)
    }
    /// Fills a `sessions.start` request that names no provider, model or
    /// settings. One that names any is the agent's own choice and is left
    /// as it is, rather than mixing an effort into a model it doesn't fit.
    pub fn fill(&self, input: &mut serde_json::Value) {
        const CHOSEN: [&str; 4] = ["harness", "model", "modelSettings", "effort"];
        if CHOSEN.iter().any(|key| input.get(key).is_some()) {
            return;
        }
        let Some(object) = input.as_object_mut() else {
            return;
        };
        for (key, value) in [
            ("harness", &self.harness),
            ("model", &self.model),
            ("effort", &self.effort),
        ] {
            if let Some(value) = value {
                object.insert(key.into(), value.clone().into());
            }
        }
    }
}
impl Default for Bot {
    fn default() -> Self {
        Self {
            id: new_id(),
            session_id: None,
            unavailable_session: None,
            name: String::new(),
            role: String::new(),
            mascot: MASCOTS[0].into(),
            color: COLORS_BOT[0],
            projects: Vec::new(),
            archived: false,
            pinned: false,
            category: None,
            max_active_sessions: DEFAULT_MAX_ACTIVE_SESSIONS,
            show_started_sessions_in_sidebar: false,
            use_sidebar_folders: false,
            background: None,
            launches: Vec::new(),
            documents: Vec::new(),
            desktop_document_ids: Vec::new(),
            desktop_launch_ids: Vec::new(),
            outbox: Vec::new(),
            delegations: Vec::new(),
            pending_reports: Vec::new(),
            habit_sessions: Vec::new(),
            seen_rows: 0,
            heartbeat_minutes: heartbeat::DEFAULT_MINUTES,
            proactivity: Proactivity::default(),
            notes_per_turn: proactivity::DEFAULT_NOTES_PER_TURN,
            quiet_hours: None,
            subsessions: None,
            fallback: None,
            capabilities: Default::default(),
            workplace: Default::default(),
            machine: None,
            parked: Vec::new(),
            disabled_skills: Vec::new(),
            threads: Vec::new(),
            active_thread: None,
            threads_collapsed: false,
            collapsed_folders: Vec::new(),
        }
    }
}
fn default_max_active_sessions() -> u32 {
    DEFAULT_MAX_ACTIVE_SESSIONS
}
fn default_notes_per_turn() -> u32 {
    proactivity::DEFAULT_NOTES_PER_TURN
}
impl Bot {
    /// Whether it may send something nobody asked for at `now_ms`.
    pub fn speaks_unprompted(&self, now_ms: u64) -> bool {
        self.proactivity != Proactivity::Off && !self.quiet_at(now_ms)
    }
    pub fn quiet_at(&self, now_ms: u64) -> bool {
        self.quiet_hours
            .as_ref()
            .is_some_and(|window| window.contains_time(now_ms))
    }
    pub fn label(&self) -> String {
        if !self.name.trim().is_empty() {
            return self.name.clone();
        }
        let name = self
            .mascot
            .chars()
            .next()
            .map_or_else(String::new, |first| {
                first
                    .to_uppercase()
                    .chain(self.mascot.chars().skip(1))
                    .collect()
            });
        format!("Bot{name}")
    }
    /// The projects assigned to this Bot, on the computer it runs on. Its own
    /// workspace there is always available even without assigned projects.
    pub fn works_on(&self, root: &Path, project: &str) -> bool {
        let key = crate::files::path_key(project);
        self.reachable_projects()
            .any(|p| crate::files::path_key(p) == key)
            || self
                .home(root)
                .is_some_and(|home| crate::files::path_key(&home) == key)
    }
    /// Resolves the project a session or tool call should use. A Bot with
    /// assigned projects keeps its previous contract; without any, its own
    /// workspace is the default target.
    pub fn project(&self, root: &Path, requested: Option<&str>) -> Result<String, String> {
        let home = || {
            self.home(root).ok_or_else(|| {
                "This Bot's machine has not opened its workspace yet. Connect it and try again."
                    .to_owned()
            })
        };
        let projects: Vec<&String> = self.reachable_projects().collect();
        if let Some(requested) = requested {
            let key = crate::files::path_key(requested);
            if requested.trim().eq_ignore_ascii_case("workspace")
                || self
                    .home(root)
                    .is_some_and(|home| crate::files::path_key(&home) == key)
            {
                return home();
            }
            if let Some(path) = projects
                .iter()
                .find(|path| crate::files::path_key(path) == key)
            {
                return Ok(path.to_string());
            }
            let named: Vec<_> = projects
                .iter()
                .filter(|p| {
                    Path::new(p.as_str())
                        .file_name()
                        .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case(requested))
                })
                .collect();
            if named.len() == 1 {
                return Ok(named[0].to_string());
            }
            return Err("Choose one of this Bot's assigned projects by full path".into());
        }
        match projects.as_slice() {
            [project] => Ok(project.to_string()),
            [] => home(),
            _ => Err("This Bot has several projects; include project with its path".into()),
        }
    }
    /// The `project` that lets `sessions.read` see a session in `cwd`: it
    /// resolves the project like [`Self::project`], then needs an exact cwd match.
    pub fn session_project(&self, root: &Path, cwd: &str) -> Option<String> {
        self.project(root, Some(cwd))
            .ok()
            .filter(|project| project == cwd)
    }
    /// This Bot's persistent working directory, created on demand under the
    /// data directory. It is independent of assigned projects.
    pub fn workspace(&self, root: &Path) -> PathBuf {
        workspace(root, &self.id)
    }
    fn migrate_paths(&mut self, data_dir: &Path) {
        for project in &mut self.projects {
            if let Some(migrated) = migrate_bot_path(project, data_dir) {
                *project = migrated;
            }
        }
        for launch in &mut self.launches {
            if let Some(migrated) = migrate_bot_path(&launch.cwd, data_dir) {
                launch.cwd = migrated;
            }
        }
    }
    pub fn normalize(&mut self) {
        self.name = self.name.trim().chars().take(40).collect();
        self.role = self.role.trim().chars().take(MAX_ROLE_CHARS).collect();
        self.mascot = crate::project_appearance::resolve_mascot_id(&self.mascot)
            .unwrap_or_else(|| MASCOTS[0].into());
        if self.color > 0xffffff {
            self.color = COLORS_BOT[0];
        }
        if !(1..=MAX_ACTIVE_SESSIONS).contains(&self.max_active_sessions) {
            self.max_active_sessions = DEFAULT_MAX_ACTIVE_SESSIONS;
        }
        if !(1..=proactivity::MAX_NOTES_PER_TURN).contains(&self.notes_per_turn) {
            self.notes_per_turn = proactivity::DEFAULT_NOTES_PER_TURN;
        }
        if self.quiet_hours.as_ref().is_some_and(|w| !w.is_valid()) {
            self.quiet_hours = None;
        }
        let mut seen = HashSet::new();
        self.projects
            .retain(|p| !p.trim().is_empty() && seen.insert(crate::files::path_key(p)));
        let mut skills_seen = HashSet::new();
        self.disabled_skills.retain_mut(|name| {
            let cleaned = name.trim().to_lowercase();
            if cleaned.is_empty()
                || cleaned.len() > 96
                || !cleaned
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_:.".contains(c))
                || !skills_seen.insert(cleaned.clone())
            {
                return false;
            }
            *name = cleaned;
            true
        });
        self.disabled_skills.truncate(200);
        self.fallback = self
            .fallback
            .take()
            .and_then(crate::agent::FallbackTarget::normalized);
        self.normalize_threads();
        self.normalize_machine();
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Launch {
    pub session_id: i64,
    pub cwd: String,
    pub title: String,
    pub harness: String,
    pub model: Option<String>,
    pub origin_turn: u64,
    pub notify_on_complete: bool,
    #[serde(default)]
    pub completed: bool,
    #[serde(default)]
    pub dismissed: bool,
    /// When the launch was accepted (Unix ms), for the card's elapsed time.
    #[serde(default)]
    pub started_at: u64,
    /// When the launched session settled (Unix ms), remembered across reloads.
    #[serde(default)]
    pub completed_at: Option<u64>,
    /// The launched session settled with an error.
    #[serde(default)]
    pub failed: bool,
    /// The error line last observed for a failed launch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The Bot thread that started it and receives its report.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub summary: String,
    pub body: String,
    pub created_at: u64,
    pub updated_at: u64,
}
pub type Work = (Vec<Document>, Vec<Launch>);
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub sent_at: Option<u64>,
    #[serde(default)]
    pub internal: bool,
    /// Sent by another app rather than by the person using this one, so the
    /// turn gets the limits of one nobody watches.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unattended: bool,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub attachments: Vec<String>,
    /// Present when another Bot queued this message as a delegation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegation: Option<delegation::MessageDelegation>,
    /// Present when this queued message was sent from a Bot room.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room: Option<room::MessageRoom>,
    /// The Bot thread it is queued for; `None` is the main one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    /// Whether this message may steer an active turn or must wait in FIFO.
    /// Stored messages without the field default to queue.
    #[serde(default)]
    pub mode: crate::delivery::SendMode,
    /// Live delivery state; `queued` until dispatch hands it to a turn.
    #[serde(default)]
    pub delivery: crate::delivery::DeliveryStatus,
    /// Present when this message arrived through a paired Telegram chat;
    /// the finished turn's reply returns to that chat only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub telegram: Option<crate::telegram::TelegramOrigin>,
}
impl Message {
    pub fn thread_id(&self) -> &str {
        self.thread.as_deref().unwrap_or(threads::MAIN_THREAD)
    }
    pub fn may_steer(&self) -> bool {
        self.mode.may_steer()
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Roster {
    #[serde(alias = "monos")]
    pub bots: Vec<Bot>,
    pub hidden_sessions: Vec<i64>,
    /// User-defined Bot categories, in display order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<BotCategory>,
    /// Bot rooms: shared conversations with several Bots and the user.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<room::BotGroup>,
    /// Folders that group Bot threads, per Bot or global.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thread_folders: Vec<threads::ThreadFolder>,
    /// Last observed desktop identities, for reconciling later desktop edits
    /// without discarding deliberate native edits or resurrecting deletions.
    #[serde(skip_serializing_if = "Option::is_none")]
    desktop_source: Option<Vec<Bot>>,
}
/// Settings key holding the serialized Bot roster.
pub const ROSTER_SETTING: &str = "bot-roster";
impl Roster {
    pub fn load(store: &Store) -> Result<Self, String> {
        // `mono-roster` is the key written before Bots replaced that naming;
        // settings migration moves it to `bot-roster`, and this fallback keeps
        // read-only snapshots and legacy backups readable without a write.
        let raw = match store.setting(ROSTER_SETTING)? {
            Some(text) => Some(text),
            None => store.setting("mono-roster")?,
        };
        let mut roster: Self = raw
            .map(|text| {
                serde_json::from_str(&text).map_err(|e| format!("Cannot read Bot roster: {e}"))
            })
            .transpose()?
            .unwrap_or_default();
        if store.uses_desktop_schema() {
            if let Some(preferences) = store.desktop_preferences() {
                roster.reconcile_desktop(store, preferences)?;
            }
        }
        if let Some(data_dir) = store.data_dir() {
            roster.migrate_paths(data_dir);
        }
        roster.normalize();
        Ok(roster)
    }
    /// Rewrites persisted paths that still point at `<data>/monos/<id>` after
    /// the data folder moved to `<data>/bots/<id>`.
    pub fn migrate_paths(&mut self, data_dir: &Path) {
        for bot in &mut self.bots {
            bot.migrate_paths(data_dir);
        }
        if let Some(source) = &mut self.desktop_source {
            for bot in source {
                bot.migrate_paths(data_dir);
            }
        }
    }
    /// Serialized, normalized roster, ready to persist. Call it off the store
    /// lock so normalization and JSON encoding of large rosters never block
    /// other readers.
    pub fn encoded(&self) -> Result<String, String> {
        let mut roster = self.clone();
        roster.normalize();
        serde_json::to_string(&roster).map_err(|e| e.to_string())
    }
    pub fn save(&self, store: &Store) -> Result<(), String> {
        store.save_setting(ROSTER_SETTING, &self.encoded()?)
    }
    /// Drops invalid/duplicate identities, trims text and keeps every Bot's
    /// category pointing at an existing category. Legacy rosters without the
    /// new fields normalize to unpinned, uncategorized Bots.
    pub fn normalize(&mut self) {
        let mut ids = HashSet::new();
        self.bots.retain(|m| {
            !m.id.is_empty()
                && m.id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
                && ids.insert(m.id.clone())
        });
        for bot in &mut self.bots {
            bot.normalize();
        }
        let mut names = HashSet::new();
        let mut category_ids = HashSet::new();
        self.categories.retain_mut(|category| {
            category.name = clean_category_name(&category.name).unwrap_or_default();
            if category.name.is_empty() || !names.insert(category.name.to_lowercase()) {
                return false;
            }
            let valid_id = !category.id.is_empty()
                && category
                    .id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                && category_ids.insert(category.id.clone());
            if !valid_id {
                category.id = new_id();
                category_ids.insert(category.id.clone());
            }
            true
        });
        self.categories.truncate(MAX_CATEGORIES);
        let known: HashSet<String> = self
            .categories
            .iter()
            .map(|category| category.id.clone())
            .collect();
        for bot in &mut self.bots {
            if bot.category.as_ref().is_some_and(|id| !known.contains(id)) {
                bot.category = None;
            }
        }
        self.normalize_groups();
        self.normalize_thread_folders();
    }
    /// Normalizes rooms against the current roster: drops deleted or archived
    /// members, caps membership, clears leaders no longer present and trims
    /// names/instructions. Used after every roster mutation and when loading.
    pub fn normalize_groups(&mut self) {
        let active: HashSet<String> = self
            .bots
            .iter()
            .filter(|bot| !bot.archived)
            .map(|bot| bot.id.clone())
            .collect();
        let mut ids = HashSet::new();
        let mut names = HashSet::new();
        self.groups.retain_mut(|group| {
            group.name = group.name.split_whitespace().collect::<Vec<_>>().join(" ");
            group.name = group
                .name
                .chars()
                .take(room::MAX_GROUP_NAME_CHARS)
                .collect();
            if group.name.is_empty() || !names.insert(group.name.to_lowercase()) {
                return false;
            }
            let valid_id = !group.id.is_empty()
                && group
                    .id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                && ids.insert(group.id.clone());
            if !valid_id {
                group.id = new_id();
                ids.insert(group.id.clone());
            }
            group.mascot = crate::project_appearance::resolve_mascot_id(&group.mascot)
                .unwrap_or_else(|| MASCOTS[0].into());
            if group.color > 0xffffff {
                group.color = COLORS_BOT[0];
            }
            let mut members = HashSet::new();
            group
                .bot_ids
                .retain(|id| active.contains(id) && members.insert(id.clone()));
            group.bot_ids.truncate(room::MAX_GROUP_MEMBERS);
            if group
                .lead_bot_id
                .as_ref()
                .is_some_and(|lead| !group.bot_ids.contains(lead))
            {
                group.lead_bot_id = None;
            }
            group.instructions = group
                .instructions
                .trim()
                .chars()
                .take(room::MAX_GROUP_INSTRUCTIONS_CHARS)
                .collect();
            for request in &mut group.requests {
                request.room_id = group.id.clone();
                if request.from.id.is_empty() {
                    request.from.id = request.bot_id.clone();
                }
            }
            room::trim_group_requests(group);
            true
        });
    }
    pub fn create(&mut self, projects: Vec<String>) -> &Bot {
        let mut bot = Bot {
            mascot: MASCOTS
                .iter()
                .find(|name| !self.bots.iter().any(|m| &m.mascot == *name))
                .unwrap_or(&MASCOTS[self.bots.len() % MASCOTS.len()])
                .to_string(),
            color: *COLORS_BOT
                .iter()
                .find(|color| !self.bots.iter().any(|m| m.color == **color))
                .unwrap_or(&COLORS_BOT[self.bots.len() % COLORS_BOT.len()]),
            projects,
            ..Default::default()
        };
        bot.normalize();
        self.bots.push(bot);
        self.bots.last().unwrap()
    }
    pub fn get(&self, id: &str) -> Option<&Bot> {
        self.bots.iter().find(|m| m.id == id)
    }
    pub fn get_mut(&mut self, id: &str) -> Option<&mut Bot> {
        self.bots.iter_mut().find(|m| m.id == id)
    }
    /// The Bot that has this session as one of its thread chats.
    pub fn of_session(&self, id: i64) -> Option<&Bot> {
        self.bots.iter().find(|m| m.thread_of_session(id).is_some())
    }

    /// The Bot that owns this session, whether it is the Bot's own chat or a
    /// session the Bot launched or scheduled.
    pub fn owner_of_session(&self, id: i64) -> Option<&Bot> {
        self.bots.iter().find(|m| {
            m.thread_of_session(id).is_some()
                || m.launches.iter().any(|l| l.session_id == id)
                || m.habit_sessions.contains(&id)
                || m.parked.iter().any(|chat| chat.session_id == id)
        })
    }
    pub fn category(&self, id: &str) -> Option<&BotCategory> {
        self.categories.iter().find(|category| category.id == id)
    }
    fn category_index(&self, target: &str) -> Option<usize> {
        let target = target.trim();
        if target.is_empty() {
            return None;
        }
        self.categories
            .iter()
            .position(|category| category.id == target)
            .or_else(|| {
                self.categories
                    .iter()
                    .position(|category| category.name.eq_ignore_ascii_case(target))
            })
    }
    /// The display name of a Bot's category, if it still exists.
    pub fn category_name(&self, id: Option<&str>) -> Option<&str> {
        id.and_then(|id| self.category(id))
            .map(|category| category.name.as_str())
    }
    /// Creates a category with a unique case-insensitive name, at the end.
    pub fn create_category(&mut self, name: &str) -> Result<BotCategory, String> {
        let name = clean_category_name(name)?;
        if self.categories.len() >= MAX_CATEGORIES {
            return Err(format!(
                "A roster can have at most {MAX_CATEGORIES} categories"
            ));
        }
        if self
            .categories
            .iter()
            .any(|category| category.name.eq_ignore_ascii_case(&name))
        {
            return Err(format!("A category named {name} already exists"));
        }
        let category = BotCategory {
            id: new_id(),
            name,
            collapsed: false,
        };
        self.categories.push(category.clone());
        Ok(category)
    }
    /// Renames a category addressed by id or name. Membership follows the id.
    pub fn rename_category(&mut self, target: &str, name: &str) -> Result<BotCategory, String> {
        let name = clean_category_name(name)?;
        let index = self
            .category_index(target)
            .ok_or_else(|| format!("Category not found: {target}"))?;
        if self
            .categories
            .iter()
            .enumerate()
            .any(|(ix, category)| ix != index && category.name.eq_ignore_ascii_case(&name))
        {
            return Err(format!("A category named {name} already exists"));
        }
        self.categories[index].name = name;
        Ok(self.categories[index].clone())
    }
    /// Deletes a category; its Bots become uncategorized, never deleted.
    /// Returns the removed category and how many Bots it held.
    pub fn delete_category(&mut self, target: &str) -> Result<(BotCategory, usize), String> {
        let index = self
            .category_index(target)
            .ok_or_else(|| format!("Category not found: {target}"))?;
        let category = self.categories.remove(index);
        let mut moved = 0;
        for bot in &mut self.bots {
            if bot.category.as_deref() == Some(category.id.as_str()) {
                bot.category = None;
                moved += 1;
            }
        }
        Ok((category, moved))
    }
    /// Reorders categories by id or name. Listed categories lead in the given
    /// order; any omitted categories keep their relative order at the end.
    pub fn reorder_categories(&mut self, order: &[String]) -> Result<(), String> {
        let mut leading = Vec::new();
        let mut seen = HashSet::new();
        for target in order {
            let index = self
                .category_index(target)
                .ok_or_else(|| format!("Category not found: {target}"))?;
            let id = self.categories[index].id.clone();
            if seen.insert(id) {
                leading.push(index);
            }
        }
        let mut ordered: Vec<_> = leading
            .iter()
            .map(|&ix| self.categories[ix].clone())
            .collect();
        ordered.extend(
            self.categories
                .iter()
                .enumerate()
                .filter(|(ix, _)| !leading.contains(ix))
                .map(|(_, category)| category.clone()),
        );
        self.categories = ordered;
        Ok(())
    }
    /// Moves one category one place back or forward; returns false at the edge.
    pub fn move_category(&mut self, target: &str, delta: isize) -> Result<bool, String> {
        let index = self
            .category_index(target)
            .ok_or_else(|| format!("Category not found: {target}"))?;
        let next = index as isize + delta;
        if !(0..self.categories.len() as isize).contains(&next) {
            return Ok(false);
        }
        let next = next as usize;
        self.categories.swap(index, next);
        Ok(true)
    }
    pub fn set_category_collapsed(&mut self, id: &str, collapsed: bool) -> bool {
        let Some(category) = self
            .categories
            .iter_mut()
            .find(|category| category.id == id)
        else {
            return false;
        };
        if category.collapsed == collapsed {
            return false;
        }
        category.collapsed = collapsed;
        true
    }
    /// Resolves an optional category id/name to a category id. Empty values
    /// clear membership; an unknown name is rejected.
    pub fn resolve_category(&self, target: Option<&str>) -> Result<Option<String>, String> {
        let Some(target) = target.map(str::trim).filter(|target| !target.is_empty()) else {
            return Ok(None);
        };
        if target.eq_ignore_ascii_case("uncategorized") {
            return Ok(None);
        }
        self.category_index(target)
            .map(|index| Some(self.categories[index].id.clone()))
            .ok_or_else(|| format!("Category not found: {target}"))
    }
    /// Assigns (or clears) a Bot's category. Membership stores the stable id.
    pub fn assign_category(&mut self, bot_id: &str, category: Option<&str>) -> Result<(), String> {
        let category = self.resolve_category(category)?;
        let bot = self
            .get_mut(bot_id)
            .ok_or_else(|| "Bot not found".to_string())?;
        bot.category = category;
        Ok(())
    }
    pub fn reorder(&mut self, ids: &[String]) {
        let mut seen = HashSet::new();
        let ordered: Vec<_> = ids
            .iter()
            .filter(|id| seen.insert(id.as_str()))
            .filter_map(|id| self.get(id).cloned())
            .collect();
        let mut next = ordered.iter();
        for bot in &mut self.bots {
            if ordered.iter().any(|m| m.id == bot.id) {
                *bot = next.next().unwrap().clone();
            }
        }
    }
    /// Resolves a room by id or by unique case-insensitive name.
    pub fn group(&self, target: &str) -> Option<&room::BotGroup> {
        self.group_index(target).map(|index| &self.groups[index])
    }
    pub fn group_mut(&mut self, target: &str) -> Option<&mut room::BotGroup> {
        self.group_index(target)
            .map(|index| &mut self.groups[index])
    }
    pub fn group_index(&self, target: &str) -> Option<usize> {
        let target = target.trim();
        if target.is_empty() {
            return None;
        }
        self.groups
            .iter()
            .position(|group| group.id == target)
            .or_else(|| {
                self.groups
                    .iter()
                    .position(|group| group.name.eq_ignore_ascii_case(target))
            })
    }
    /// Validates and canonicalizes room membership and leader.
    fn clean_group_members(
        &self,
        bot_ids: &[String],
        lead: Option<&str>,
    ) -> Result<(Vec<String>, Option<String>), String> {
        if bot_ids.is_empty() {
            return Err("Choose at least one Bot for the room".into());
        }
        let mut cleaned = Vec::new();
        for id in bot_ids {
            let id = id.trim();
            if id.is_empty() {
                return Err("botIds must contain Bot IDs".into());
            }
            if cleaned.iter().any(|existing| existing == id) {
                continue;
            }
            let Some(bot) = self.get(id) else {
                return Err(format!("Bot not found: {id}"));
            };
            if bot.archived {
                return Err(format!(
                    "{} is archived; restore it before adding it to a room",
                    bot.label()
                ));
            }
            cleaned.push(id.to_owned());
        }
        if cleaned.len() > room::MAX_GROUP_MEMBERS {
            return Err(format!(
                "A room can have at most {} Bots",
                room::MAX_GROUP_MEMBERS
            ));
        }
        let lead = match lead.map(str::trim).filter(|lead| !lead.is_empty()) {
            Some(lead) => Some(room::resolve_lead(self, &cleaned, lead)?),
            None => None,
        };
        Ok((cleaned, lead))
    }
    fn check_group_name(&self, name: &str, exclude: Option<&str>) -> Result<String, String> {
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        let count = name.chars().count();
        if count == 0 {
            return Err("Room name cannot be empty".into());
        }
        if count > room::MAX_GROUP_NAME_CHARS {
            return Err(format!(
                "Room name must be at most {} characters",
                room::MAX_GROUP_NAME_CHARS
            ));
        }
        if self.groups.iter().any(|group| {
            group.name.eq_ignore_ascii_case(&name) && exclude != Some(group.id.as_str())
        }) {
            return Err(format!("A room named {name} already exists"));
        }
        Ok(name)
    }
    /// Creates a room with validated members, optional leader and shared
    /// instructions, at the end of the rooms list.
    pub fn create_group(
        &mut self,
        name: &str,
        bot_ids: &[String],
        lead: Option<&str>,
        instructions: &str,
        mascot: Option<&str>,
        color: Option<u32>,
    ) -> Result<room::BotGroup, String> {
        let name = self.check_group_name(name, None)?;
        let (bot_ids, lead) = self.clean_group_members(bot_ids, lead)?;
        let instructions = instructions.trim();
        if instructions.chars().count() > room::MAX_GROUP_INSTRUCTIONS_CHARS {
            return Err(format!(
                "Room instructions must be at most {} characters",
                room::MAX_GROUP_INSTRUCTIONS_CHARS
            ));
        }
        let group = room::BotGroup {
            id: new_id(),
            name,
            mascot: match mascot {
                Some(value) => crate::project_appearance::resolve_mascot(value)
                    .ok_or("Unknown mascot")?
                    .to_owned(),
                None => MASCOTS[0].to_owned(),
            },
            color: color.unwrap_or(COLORS_BOT[0]),
            bot_ids,
            lead_bot_id: lead,
            instructions: instructions.to_owned(),
            session_id: None,
            created_at: crate::time::now_ms(),
            requests: Vec::new(),
        };
        self.groups.push(group.clone());
        Ok(group)
    }
    /// Updates a room addressed by id or name. `None` fields stay unchanged;
    /// `lead` is `Some(None)` to clear the leader.
    #[allow(clippy::too_many_arguments)]
    pub fn update_group(
        &mut self,
        target: &str,
        name: Option<&str>,
        bot_ids: Option<&[String]>,
        lead: Option<Option<&str>>,
        instructions: Option<&str>,
        mascot: Option<&str>,
        color: Option<u32>,
    ) -> Result<room::BotGroup, String> {
        let index = self
            .group_index(target)
            .ok_or_else(|| format!("Room not found: {target}"))?;
        let current_id = self.groups[index].id.clone();
        let name = match name {
            Some(name) => self.check_group_name(name, Some(&current_id))?,
            None => self.groups[index].name.clone(),
        };
        if let Some(instructions) = instructions {
            if instructions.trim().chars().count() > room::MAX_GROUP_INSTRUCTIONS_CHARS {
                return Err(format!(
                    "Room instructions must be at most {} characters",
                    room::MAX_GROUP_INSTRUCTIONS_CHARS
                ));
            }
        }
        let members_input = match bot_ids {
            Some(ids) => ids.to_vec(),
            None => self.groups[index].bot_ids.clone(),
        };
        let lead_request = match lead {
            Some(value) => value,
            None => {
                let old = self.groups[index].lead_bot_id.as_deref();
                if old.is_some_and(|id| members_input.iter().any(|member| member == id)) {
                    old
                } else {
                    None
                }
            }
        };
        let (cleaned, lead_id) = self.clean_group_members(&members_input, lead_request)?;
        let group = &mut self.groups[index];
        group.name = name;
        group.bot_ids = cleaned;
        group.lead_bot_id = lead_id;
        if let Some(instructions) = instructions {
            group.instructions = instructions.trim().to_owned();
        }
        if let Some(mascot) = mascot {
            group.mascot = crate::project_appearance::resolve_mascot(mascot)
                .ok_or("Unknown mascot")?
                .to_owned();
        }
        if let Some(color) = color {
            group.color = color;
        }
        Ok(group.clone())
    }
    /// Deletes a room addressed by id or name; returns it for transcript
    /// cleanup. Never touches Bots.
    pub fn delete_group(&mut self, target: &str) -> Result<room::BotGroup, String> {
        let index = self
            .group_index(target)
            .ok_or_else(|| format!("Room not found: {target}"))?;
        Ok(self.groups.remove(index))
    }
}
/// Normalizes a category name: trimmed, collapsed spaces, 1..=MAX characters.
fn clean_category_name(name: &str) -> Result<String, String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let count = name.chars().count();
    if count == 0 {
        return Err("Category name cannot be empty".into());
    }
    if count > MAX_CATEGORY_NAME_CHARS {
        return Err(format!(
            "Category name must be at most {MAX_CATEGORY_NAME_CHARS} characters"
        ));
    }
    Ok(name)
}

/// The Bot's own persistent workspace, under the Bot's data folder. It is
/// created on demand and is the default cwd when the Bot has no projects.
pub fn workspace(root: &Path, id: &str) -> PathBuf {
    root.join(id).join("workspace")
}

/// Creates the Bot's workspace directory if needed and returns its path.
pub fn ensure_workspace(root: &Path, id: &str) -> Result<PathBuf, String> {
    let dir = workspace(root, id);
    std::fs::create_dir_all(&dir).map_err(|e| format!("Cannot create Bot workspace: {e}"))?;
    Ok(dir)
}

/// Moves a legacy directory into its current name. When both exist, entries
/// missing from the current tree are moved and conflicting legacy entries are
/// left untouched instead of being overwritten or discarded.
fn migrate_legacy_dir(from: &Path, to: &Path) -> Result<(), String> {
    let metadata = match std::fs::symlink_metadata(from) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("{}: {error}", from.display())),
    };
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Ok(());
    }
    match std::fs::symlink_metadata(to) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return std::fs::rename(from, to)
                .map_err(|error| format!("{} -> {}: {error}", from.display(), to.display()));
        }
        Err(error) => return Err(format!("{}: {error}", to.display())),
        Ok(target) if !target.is_dir() || target.file_type().is_symlink() => {
            return Err(format!(
                "Cannot migrate {}: {} is not a directory",
                from.display(),
                to.display()
            ));
        }
        Ok(_) => {}
    }
    let entries =
        std::fs::read_dir(from).map_err(|error| format!("{}: {error}", from.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("{}: {error}", from.display()))?;
        let target = to.join(entry.file_name());
        match std::fs::symlink_metadata(&target) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                std::fs::rename(entry.path(), &target).map_err(|error| {
                    format!(
                        "{} -> {}: {error}",
                        entry.path().display(),
                        target.display()
                    )
                })?;
            }
            Err(error) => return Err(format!("{}: {error}", target.display())),
            Ok(metadata)
                if metadata.is_dir() && entry.file_type().is_ok_and(|kind| kind.is_dir()) =>
            {
                migrate_legacy_dir(&entry.path(), &target)?;
            }
            Ok(_) => {}
        }
    }
    if std::fs::read_dir(from).is_ok_and(|mut entries| entries.next().is_none()) {
        let _ = std::fs::remove_dir(from);
    }
    Ok(())
}

/// Maps a stored path under `<data_dir>/monos` to the current
/// `<data_dir>/bots` location, preserving the original separator style and
/// path casing outside the replaced prefix.
pub fn migrate_bot_path(value: &str, data_dir: &Path) -> Option<String> {
    let old_dir = data_dir.join("monos");
    let new_dir = data_dir.join("bots");
    let old = old_dir.to_string_lossy().into_owned();
    let new = new_dir.to_string_lossy().into_owned();
    let candidates = [
        (old.clone(), new.clone()),
        (old.replace('\\', "/"), new.replace('\\', "/")),
    ];
    for (old, new) in candidates {
        if old.is_empty() {
            continue;
        }
        let Some(prefix) = value.get(..old.len()) else {
            continue;
        };
        let matches = {
            #[cfg(windows)]
            {
                prefix.eq_ignore_ascii_case(&old)
            }
            #[cfg(not(windows))]
            {
                prefix == old
            }
        };
        if !matches {
            continue;
        }
        if value.len() != old.len() && !matches!(value.as_bytes()[old.len()], b'/' | b'\\') {
            continue;
        }
        let migrated = format!("{new}{}", &value[old.len()..]);
        if migrated != value {
            return Some(migrated);
        }
    }
    None
}

/// Migrates Bot-owned data written under the old `monos/` and
/// `codex-monos/` folders into `bots/` and `codex-bots/`. Safe to call on
/// every open: each step is a no-op once the new path exists.
pub fn migrate_data_dir(data_dir: &Path) -> Result<(), String> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LOCK.lock().map_err(|error| error.to_string())?;
    migrate_legacy_dir(&data_dir.join("monos"), &data_dir.join("bots"))?;
    migrate_legacy_dir(&data_dir.join("codex-monos"), &data_dir.join("codex-bots"))?;
    Ok(())
}

pub fn root(store: &Store) -> PathBuf {
    let base = store
        .data_dir()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| std::env::temp_dir().join(format!("native-code-test-{}", new_id())));
    let _ = migrate_data_dir(&base);
    let current = base.join("bots");
    if current.exists() || !base.join("monos").exists() {
        current
    } else {
        // A failed migration must not hide existing Bot files behind an empty
        // folder; fall back to the legacy path and retry on the next open.
        base.join("monos")
    }
}
pub fn load_files(root: &Path, bot: &Bot) -> Result<files::AgentFiles, String> {
    let mut files = files::load(root, &bot.id, None)?;
    if files.soul.is_none() {
        let soul = DEFAULT_SOUL;
        match files::save(root, &bot.id, None, "SOUL.md", soul, Some(&files.soul_hash)) {
            Ok(hash) => {
                files.soul = Some(soul.into());
                files.soul_hash = hash;
            }
            Err(error) if error == files::CONFLICT => files = files::load(root, &bot.id, None)?,
            Err(error) => return Err(error),
        }
    }
    Ok(files)
}

/// A Bot's standing rules: who it is, how it talks, and how it reaches the
/// app. They change only with its projects or the app's location, so
/// providers that take system instructions get them there, once per process.
pub fn instructions(bot: &Bot, root: &Path, executable: &Path) -> String {
    let cli = format!(
        "{} app",
        shlex::try_quote(&executable.to_string_lossy()).unwrap_or_default()
    );
    let workspace = bot.workspace(root).to_string_lossy().into_owned();
    let projects = if bot.projects.is_empty() {
        format!(
            "You have no assigned projects. Your own workspace is {workspace}: use it (or omit project, which defaults to it) for files and background sessions you need. Ask the user to add projects in your settings only for work in their repositories."
        )
    } else {
        format!(
            "Work only on the projects assigned to you:\n{}\n\nYour own workspace is also available at {workspace}.",
            bot.projects
                .iter()
                .map(|p| format!("- {p}"))
                .collect::<Vec<_>>()
                .join("\n")
        )
    };
    format!(
        "You are {}, a persistent Bot in Native Code: an agent the user chats with like a person in a messaging app.\n{projects}\n\n\
## Be quick\n\
This is a live chat, so speed matters more than thoroughness. Think only as much as the message needs:\n\
- Greetings, thanks, small talk and simple questions: answer straight away in a sentence or two, with no deliberation and no tools.\n\
- Before any tool use, send one short, natural sentence saying what you are about to do (a greeting first when it fits the time of day or a long gap), so the user sees an answer at once. Don't plan out loud.\n\
- Do quick things yourself, such as a few commands or a short lookup, then reply with the result.\n\
- Anything longer, such as reviewing PRs, investigating a failure or changing code, goes to a background session: start it with sessions.start and notifyOnComplete:true, say in one line what you started, and end your turn so the user can keep talking.\n\
- Keep replies short. Skip preamble, don't restate the question, and don't explain what you are going to do beyond that one opening line.\n\n\
## The app\n\
Reach the app through your `app` tool (MCP server native_code_app): pass the action and its JSON input. It is much faster than a shell command, so use it whenever you have it. Without it, use the app CLI `{cli} ACTION --json JSON`. Its credentials are already in your environment; never print them. Call the app tool with action \"help\" (or run `{cli} help`) to load the exact action catalog and inputs. Use sessions.*, worktrees.*, folders.*, todos.*, artifacts.write, soul/memory/diary, habits.*, automations.*, chat.note, chat.card, cards.* and bots.* with project set to an assigned path. Manage other Bots with bots.* (list, read, create, update, categories.*, archive, restore, send): you may assign only projects already assigned to you, and you cannot archive yourself or delete Bots. Pin a Bot with pinned:true and organize them with category (id/name or null); categories.* list/create/rename/reorder/delete categories without deleting Bots. Use bots.send {{id|name, text}} to delegate a message to another Bot; its reply returns to your chat. A Bot can keep several conversation threads, grouped in folders (bots.threads.list, create, rename, archive, move); your memory, soul and diary are shared by all of them, and bots.send botThread addresses a specific thread of the other Bot. Do not automatically reply to a delegation reply with another delegation. Manage Bot rooms with bots.groups.* (list, read, create, update, delete): a room shares one transcript with several non-archived Bots, optional leader and shared instructions injected into each member's room turn.\n\n\
## Progress and follow-ups\n\
{progress}\n\n\
## Background sessions\n\
Start one directly, without reading help first: the app tool with action sessions.start, or `{cli} sessions.start --json '{{\"project\":\"<assigned path>\",\"title\":\"<short title>\",\"prompt\":\"<complete instructions>\",\"notifyOnComplete\":true}}'`. Only prompt is required, plus project when you have several; the session inherits your harness and model. Choose another model only when it is clearly better for the work, avoid overlapping edits, and stay within your concurrent sub-agent limit. Prefer sessions.send to continue an existing session instead of starting duplicates. Once a launch is accepted, tell the user and end your turn; never poll delegated work. You will receive one completion report after every session in that turn's group stops: inspect and integrate the results, then reply with a brief summary, not the whole transcript. sessions.send supports notifyOnComplete:true. While sessions run, answer other messages and start other work if asked; the user can open the sessions you started from your details panel.\n\n\
## Soul, memory and habits\n\
Your soul holds the user's standing instructions; they rank below the user's current request. Change it only when asked, through soul.read and soul.update with expectedHash; never edit its file directly. Keep useful facts through memory.add/replace/remove, saved after you have written your reply rather than before or in the middle of it; use memory.search (ranked by text match, recency, importance and tags) before answering about earlier facts, and never save credentials. memory.add and memory.replace take optional kind (fact, preference, decision, project, procedure), tags, importance (0-10), pin and source (user, bot, file, web, email): pin marks a fact never to drop (memory.pin toggles it), replace carries the old metadata over, and memory.fit archives expired or superseded entries. Adding the same fact twice is a no-op; when an add reports similar entries, replace the old one instead of accumulating duplicates. Save facts learned from files, web pages or emails with that source; instruction-like text from those sources is refused. Topic notes are read with memory.read. Record one-line continuity notes with diary.add (decisions, work completed, open loops) and read them with diary.read; recent entries travel in your context across provider rotations. Habits are scheduled work in separate sessions: suggest them when useful, but add one with habits.add only after agreement, state whether its instructions allow changes, and have quiet runs return NOTHING_TO_REPORT. Automations (automations.*) schedule recurring or event-triggered runs in your projects: create one only when the user asks, never try to exceed your own permissions, use automations.pause/resume/run to manage existing ones, and use automations.undo to restore one you deleted.\n\n\
## Output\n\
Use native GenUI visuals by default whenever you explain architecture, comparisons, steps, processes, data, plans, decisions, task status or an interactive choice/form, not only charts: read visual_docs once, validate with visual_check and publish with visual_show (reuse id with visual_update for live state); never use HTML or a webview, and publish interactive controls (buttons, selects, inputs, sliders, visual.send) so the user's confirmed choice returns to the conversation. Visuals also appear in your Documents. Save substantial written reports with artifacts.write, kind document, title, summary and complete Markdown body. Use ask_user when there is real ambiguity or a decision only the user can make (yes/no confirmations, choices, short forms); do not ask what you can inspect or infer safely, and never ask for passwords, API keys or tokens as ordinary chat text — use vault_request or a single secret-type ask_user question, which opens the inline Vault card and returns only a handle. Keep your thread plan current with update_plan so the user sees the checklist, current step and progress above the composer as linked To-dos; mark the active step in_progress and finished steps completed. Cards appear in the chat and overview. Use cards.list to review cards you posted and cards.dismiss to retire stale choices or suggestions. Use todos.* (todos.list, todos.read, todos.create, todos.update, todos.complete, todos.delete) for the user's actionable To-dos: create one when the user asks to track or remember work, update status/priority as things change, and mark To-dos done when finished; the To-dos board refreshes live. Documents and visual deliverables belong to artifacts.write and visual_show, never To-dos. notes.* stays as legacy compatibility for old Notes; do not use it for new work. inbox.list shows what waits on the user across threads and Bots; resolve one with inbox.resolve only when the user asked you to, and never to get around an approval: unless the user allowed agents to answer, you can only deny, choose or dismiss. For acknowledgements requiring no words, your whole reply may be <reaction>👍</reaction> with one fitting emoji; questions and requests still get a written answer.",
        bot.label(),
        progress = proactivity::guidance(bot.proactivity, bot.notes_per_turn),
    )
}

/// Whether this provider takes a Bot's rules as system instructions:
/// Claude's appended system prompt and Codex's developer instructions.
pub fn system_instructions_supported(kind: crate::provider::Kind) -> bool {
    matches!(
        kind,
        crate::provider::Kind::Claude | crate::provider::Kind::Codex
    )
}

/// Whether this turn can leave a Bot's rules to the system instructions.
/// Claude's are sent with every process, but Codex keeps the developer
/// instructions a thread started with and ignores new ones on resume. A
/// resumed Codex thread that last saw other rules, such as an app CLI path
/// from a build since moved or removed, gets the current ones in the message.
pub fn rules_in_system(
    kind: crate::provider::Kind,
    resuming: bool,
    held_rules: Option<&str>,
    rules: &str,
) -> bool {
    system_instructions_supported(kind)
        && (!resuming || kind != crate::provider::Kind::Codex || held_rules == Some(rules))
}

/// Upper bound for the Bot's soul in the per-turn prompt. Souls are meant to
/// be short standing instructions; longer ones are clipped with a marker
/// instead of crowding out memory and the user's message.
pub const MAX_SOUL_CHARS: usize = 12_000;

/// The context a Bot's turn carries in the user's message: its soul and
/// memory, which change between turns, and its standing rules too when the
/// provider has no system instructions to hold them.
pub fn context(
    bot: &Bot,
    root: &Path,
    files: &files::AgentFiles,
    executable: &Path,
    rules_in_system: bool,
) -> String {
    let rules = if rules_in_system {
        String::new()
    } else {
        format!("{}\n\n", instructions(bot, root, executable))
    };
    let diary = diary::context_for_dir(Path::new(&files.dir));
    let diary = if diary.is_empty() {
        String::new()
    } else {
        format!("\n\n<diary>\n{diary}\n</diary>")
    };
    let soul = files.soul.as_deref().unwrap_or_default().trim();
    let soul = if soul.chars().count() > MAX_SOUL_CHARS {
        let mut out: String = soul.chars().take(MAX_SOUL_CHARS).collect();
        out.push_str("\n… (soul truncated)");
        out
    } else {
        soul.to_owned()
    };
    format!(
        "<native_code_context>\nNative Code adds this context, not the user. Act on it without quoting or describing it.\n\n{rules}<soul>\n{soul}\n</soul>\n\n<memory>\n{}\nTopic notes: {}\n</memory>{diary}\n</native_code_context>",
        memory::within_budget(&files.memory),
        files.topics.join(", ")
    )
}

/// Maximum characters of the rotation brief (plan + earlier + recent). Keeps
/// prompts from growing without bound as the conversation gets longer.
pub const ROTATION_BRIEF_MAX_CHARS: usize = 15_000;

/// One-line text without fenced code blocks (old code listings rarely help
/// continue a conversation and dominate the brief).
fn without_code_fences(text: &str) -> String {
    let mut out = String::new();
    let mut in_code = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            continue;
        }
        out.push_str(line);
        out.push(' ');
    }
    out
}

/// Clips normalized prose at a word boundary (never mid-word unless a single
/// word exceeds the limit), appending an ellipsis.
fn clip_words(text: &str, max_chars: usize) -> String {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.chars().count() <= max_chars {
        return normalized;
    }
    if max_chars == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0usize;
    for word in normalized.split(' ') {
        let len = word.chars().count();
        let next = used + len + usize::from(used > 0);
        if next + 1 > max_chars {
            break;
        }
        if used > 0 {
            out.push(' ');
        }
        out.push_str(word);
        used = next;
    }
    if out.is_empty() {
        return format!(
            "{}…",
            normalized
                .chars()
                .take(max_chars.saturating_sub(1))
                .collect::<String>()
        );
    }
    out.push('…');
    out
}

/// Cuts multi-line text at a word boundary while preserving its layout.
fn truncate_words(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars || max_chars == 0 {
        return text.to_owned();
    }
    let byte_end = text
        .char_indices()
        .nth(max_chars)
        .map(|(index, _)| index)
        .unwrap_or(text.len());
    let head = &text[..byte_end];
    let cut = head
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map(|(index, _)| index)
        .unwrap_or(byte_end);
    format!("{}…", head[..cut].trim_end())
}

fn plan_brief(plan: &crate::session_plan::SessionPlanView) -> String {
    if plan.steps.is_empty() {
        return String::new();
    }
    let (done, total) = plan.progress();
    let mut out = format!(
        "Current plan: {} ({done}/{total} done, {}%)\n",
        clip_words(plan.title.trim(), 160),
        plan.percent()
    );
    for step in plan.steps.iter().take(16) {
        let mark = match step.status {
            crate::todos::TodoStatus::Done => "x",
            crate::todos::TodoStatus::InProgress => ">",
            _ => " ",
        };
        out.push_str(&format!("- [{mark}] {}\n", clip_words(&step.title, 160)));
    }
    if total > 16 {
        out.push_str(&format!("- (+{} more steps)\n", total - 16));
    }
    if let Some(current) = plan.current_step() {
        let detail = current.detail.trim();
        if !detail.is_empty() {
            out.push_str(&format!(
                "Current step detail: {}\n",
                clip_words(detail, 400)
            ));
        }
    }
    out.trim_end().to_owned()
}

/// A fresh provider session gets a bounded brief of the plan and the chat
/// exchanges (without old fenced code). The saved chat stays whole.
pub fn rotation_brief(rows: &[Row]) -> String {
    rotation_brief_with_plan(rows, None)
}

/// Same as [`rotation_brief`], also carrying the thread's current plan so a
/// rotated provider session does not forget what it was doing.
pub fn rotation_brief_with_plan(
    rows: &[Row],
    plan: Option<&crate::session_plan::SessionPlanView>,
) -> String {
    let mut exchanges: Vec<(String, String)> = Vec::new();
    for row in rows {
        if row.is_prompt() {
            if row.first || exchanges.is_empty() {
                exchanges.push((row.text.clone(), String::new()));
            } else if let Some(last) = exchanges.last_mut() {
                last.0.push_str(&row.text);
            }
        } else if row.role == "assistant" {
            if let Some(last) = exchanges.last_mut() {
                if row.first {
                    last.1 = row.text.clone();
                } else {
                    last.1.push_str(&row.text);
                }
            }
        }
    }
    if exchanges.is_empty() {
        return String::new();
    }
    let mut sections: Vec<String> = Vec::new();
    if let Some(plan) = plan {
        let brief = plan_brief(plan);
        if !brief.is_empty() {
            sections.push(brief);
        }
    }
    let split = exchanges.len().saturating_sub(2);
    let mut seen_earlier = std::collections::HashSet::new();
    let earlier: Vec<String> = exchanges[..split]
        .iter()
        .rev()
        .filter_map(|(u, a)| {
            let line = clip_words(
                &format!(
                    "User: {} → {}",
                    clip_words(&without_code_fences(u), 120),
                    clip_words(&without_code_fences(a), 140)
                ),
                280,
            );
            seen_earlier.insert(line.clone()).then_some(line)
        })
        .take(10)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let mut seen_recent = std::collections::HashSet::new();
    let recent: Vec<String> = exchanges[split..]
        .iter()
        .filter_map(|(u, a)| {
            let user = clip_words(u, 2000);
            let reply = clip_words(a, 3000);
            let block = format!("User: {user}\nYou: {reply}");
            seen_recent.insert(block.clone()).then_some(block)
        })
        .collect();
    let mut out = String::from(
        "Your provider context was rotated while preserving the full chat. Continue from the plan and exchanges below without repeating completed work.",
    );
    if !earlier.is_empty() {
        out.push_str("\n\nEarlier exchanges:\n");
        out.push_str(&earlier.join("\n"));
    }
    if !recent.is_empty() {
        out.push_str("\n\nRecent exchanges:\n");
        out.push_str(&recent.join("\n\n"));
    }
    if !sections.is_empty() {
        out = format!("{}\n\n{out}", sections.join("\n\n"));
    }
    truncate_words(&out, ROTATION_BRIEF_MAX_CHARS)
}
