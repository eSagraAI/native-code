//! Product Proactivity: a selectable lead agent, or several agents, write to
//! the user on their own with a question, a heads-up or a draft. This module
//! owns the global policy (master switch, topics, notice window and level,
//! sources, selected agents), the follow-up board (pending and history) and
//! the deterministic coordination that keeps several agents from repeating
//! each other. Per-Bot narration (`bot::proactivity`) stays separate: it
//! controls progress notes inside a running turn and is not changed here.
use crate::bot::proactivity::QuietHours;
use crate::bot::Roster;
use chrono::{Local, TimeZone, Timelike};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

/// Hidden run id used by the app scheduler for one proactivity check.
pub const RUN_ID: &str = "proactivity";
/// Exact reply that means "nothing is worth proposing this round".
pub const PROACTIVITY_NONE: &str = "PROACTIVITY_NONE";
/// Base minutes between checks for one agent; quiet rounds back off like
/// heartbeats, up to four hours.
pub const CHECK_MINUTES: u32 = 30;
pub const DEFAULT_FROM: &str = "09:00";
pub const DEFAULT_TO: &str = "19:00";
pub const MAX_HISTORY: usize = 100;
pub const MAX_PENDING: usize = 60;
pub const MAX_TITLE_CHARS: usize = 120;
pub const MAX_DETAIL_CHARS: usize = 400;
pub const MAX_SOURCE_CHARS: usize = 120;
/// Proposals one agent may submit in a single check, and how many a check may
/// collect in total.
pub const MAX_RAWS: usize = 4;
pub const MAX_PER_CYCLE: usize = 6;
/// Same follow-up proposed again inside this window is not admitted.
pub const DEDUPE_MS: u64 = 3 * 24 * 60 * 60 * 1000;
pub const DAY_MS: u64 = 24 * 60 * 60 * 1000;
pub const SETTING_KEY: &str = "proactivity";
pub const BOARD_KEY: &str = "proactivity-board";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Topic {
    Deadlines,
    Replies,
    NextSteps,
    Ideas,
}

impl Topic {
    pub const ALL: [Self; 4] = [Self::Deadlines, Self::Replies, Self::NextSteps, Self::Ideas];

    pub fn id(self) -> &'static str {
        match self {
            Self::Deadlines => "deadlines",
            Self::Replies => "replies",
            Self::NextSteps => "nextSteps",
            Self::Ideas => "ideas",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        let key: String = value
            .trim()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        match key.as_str() {
            "deadline" | "deadlines" | "fechaslimite" | "fechaslimites" => Some(Self::Deadlines),
            "reply" | "replies" | "respuestas" => Some(Self::Replies),
            "nextstep" | "nextsteps" | "proximospasos" => Some(Self::NextSteps),
            "idea" | "ideas" => Some(Self::Ideas),
            _ => None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Deadlines => "Deadlines",
            Self::Replies => "Replies",
            Self::NextSteps => "Next steps",
            Self::Ideas => "Ideas",
        }
    }
    /// A concrete example shown under the topic's name.
    pub fn example(self) -> &'static str {
        match self {
            Self::Deadlines => "The release checklist is due at 15:00. Want a draft?",
            Self::Replies => "Did the reviewer answer your question about the build?",
            Self::NextSteps => "Want a task list for the launch?",
            Self::Ideas => "Keep a suggestion for later without sending a notice.",
        }
    }
    /// Ideas are saved for later and never send a notice or a chat message.
    pub fn is_quiet(self) -> bool {
        self == Self::Ideas
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Topics {
    pub deadlines: bool,
    pub replies: bool,
    pub next_steps: bool,
    pub ideas: bool,
}

impl Default for Topics {
    fn default() -> Self {
        Self {
            deadlines: true,
            replies: true,
            next_steps: true,
            ideas: true,
        }
    }
}

impl Topics {
    pub fn enabled(self, topic: Topic) -> bool {
        match topic {
            Topic::Deadlines => self.deadlines,
            Topic::Replies => self.replies,
            Topic::NextSteps => self.next_steps,
            Topic::Ideas => self.ideas,
        }
    }
    pub fn set(&mut self, topic: Topic, on: bool) {
        match topic {
            Topic::Deadlines => self.deadlines = on,
            Topic::Replies => self.replies = on,
            Topic::NextSteps => self.next_steps = on,
            Topic::Ideas => self.ideas = on,
        }
    }
    pub fn any(self) -> bool {
        self.deadlines || self.replies || self.next_steps || self.ideas
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NoticeLevel {
    /// Only what is due right now or waiting on the user.
    Quiet,
    /// Notices arrive near the deadline.
    #[default]
    Normal,
    /// Earlier heads-up and next-step ideas.
    Frequent,
}

impl NoticeLevel {
    pub const ALL: [Self; 3] = [Self::Quiet, Self::Normal, Self::Frequent];

    pub fn id(self) -> &'static str {
        match self {
            Self::Quiet => "quiet",
            Self::Normal => "normal",
            Self::Frequent => "frequent",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|level| level.id() == value.trim())
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Quiet => "Quiet",
            Self::Normal => "Normal",
            Self::Frequent => "Frequent",
        }
    }
    pub fn description(self) -> &'static str {
        match self {
            Self::Quiet => "Only what is due right now or waiting on you.",
            Self::Normal => "Notices arrive near the deadline.",
            Self::Frequent => "Earlier heads-up and next-step ideas.",
        }
    }
    /// Notices one agent may send inside a rolling day.
    pub fn max_notices_per_day(self) -> u32 {
        match self {
            Self::Quiet => 1,
            Self::Normal => 3,
            Self::Frequent => 6,
        }
    }
    /// Minimum wait after a notice from the same agent.
    pub fn cooldown_ms(self) -> u64 {
        match self {
            Self::Quiet => 6 * 60 * 60 * 1000,
            Self::Normal => 2 * 60 * 60 * 1000,
            Self::Frequent => 45 * 60 * 1000,
        }
    }
    /// Pending follow-ups kept for one agent before older ones stop admitting.
    pub fn max_pending_per_agent(self) -> u32 {
        match self {
            Self::Quiet => 3,
            Self::Normal => 6,
            Self::Frequent => 10,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Notices {
    /// `Avisarme`: whether admitted follow-ups may become chat notices.
    pub enabled: bool,
    /// Local `HH:MM` where notices may arrive (start included, end excluded).
    pub from: String,
    /// Local `HH:MM` where notices stop (may cross midnight).
    pub to: String,
    pub level: NoticeLevel,
}

impl Default for Notices {
    fn default() -> Self {
        Self {
            enabled: true,
            from: DEFAULT_FROM.into(),
            to: DEFAULT_TO.into(),
            level: NoticeLevel::Normal,
        }
    }
}

impl Notices {
    pub fn window(&self) -> Option<QuietHours> {
        QuietHours::new(&self.from, &self.to).ok()
    }
    /// Repairs malformed hand-edited values instead of rejecting the config.
    pub fn normalize(&mut self) {
        if self.window().is_none() {
            self.from = DEFAULT_FROM.into();
            self.to = DEFAULT_TO.into();
        }
    }
    /// Whether the global notice window covers `now_ms` in local wall time.
    /// `chrono::Local` follows the OS rules, so DST shifts move the window
    /// with the clock instead of drifting an hour.
    pub fn is_open_at(&self, now_ms: u64) -> bool {
        let minute = local_minute(now_ms);
        minute.is_some_and(|minute| {
            QuietHours::new(&self.from, &self.to).is_ok_and(|window| window.contains(minute))
        })
    }
    pub fn nudged(&self, start: bool, minutes: i32) -> Self {
        let Ok(window) = QuietHours::new(&self.from, &self.to) else {
            return self.clone();
        };
        let next = window.nudged(start, minutes);
        Self {
            from: next.from,
            to: next.to,
            ..self.clone()
        }
    }
}

/// Local minute of the day for `now_ms`.
pub fn local_minute(now_ms: u64) -> Option<u32> {
    Local
        .timestamp_millis_opt(now_ms as i64)
        .single()
        .map(|time| time.hour() * 60 + time.minute())
}

/// The system's IANA time zone name when the platform reports one, else a
/// readable UTC offset. Windows and Unix both resolve `Europe/Madrid`-style
/// names for the local zone.
pub fn timezone_label() -> String {
    if let Ok(name) = iana_time_zone::get_timezone() {
        let name = name.trim();
        if !name.is_empty() {
            return name.to_owned();
        }
    }
    let secs = Local::now().offset().local_minus_utc();
    let sign = if secs < 0 { '-' } else { '+' };
    let secs = secs.abs();
    format!("UTC{sign}{:02}:{:02}", secs / 3600, (secs % 3600) / 60)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    Chats,
    Memory,
    Email,
    Automations,
}

impl Source {
    pub const ALL: [Self; 4] = [Self::Chats, Self::Memory, Self::Email, Self::Automations];

    pub fn id(self) -> &'static str {
        match self {
            Self::Chats => "chats",
            Self::Memory => "memory",
            Self::Email => "email",
            Self::Automations => "automations",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Chats => "Chats and threads",
            Self::Memory => "Memory, notes and to-dos",
            Self::Email => "Email",
            Self::Automations => "Automations and connectors",
        }
    }
    pub fn description(self) -> &'static str {
        match self {
            Self::Chats => "Your Bot chats and project threads in its assigned projects.",
            Self::Memory => "Saved facts, notes and open to-dos tied to its projects.",
            Self::Email => "Recent unread messages, only while an account is connected.",
            Self::Automations => "Enabled automations and their recent runs.",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Sources {
    pub chats: bool,
    pub memory: bool,
    pub email: bool,
    pub automations: bool,
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            chats: true,
            memory: true,
            email: true,
            automations: true,
        }
    }
}

impl Sources {
    pub fn enabled(self, source: Source) -> bool {
        match source {
            Source::Chats => self.chats,
            Source::Memory => self.memory,
            Source::Email => self.email,
            Source::Automations => self.automations,
        }
    }
    pub fn set(&mut self, source: Source, on: bool) {
        match source {
            Source::Chats => self.chats = on,
            Source::Memory => self.memory = on,
            Source::Email => self.email = on,
            Source::Automations => self.automations = on,
        }
    }
}

/// Global Proactivity policy, persisted under [`SETTING_KEY`]. Every field has
/// a serde default and an absent setting reads as the explicit opt-in default
/// (master switch off), so old app data loads without a migration.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// Master switch. Off until the user turns it on.
    pub enabled: bool,
    pub topics: Topics,
    pub notices: Notices,
    pub sources: Sources,
    /// Selected agent ids with the lead first. Empty means no agent opts in.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub selected: Vec<String>,
    /// Lead agent id; always one of `selected` after normalize.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lead: Option<String>,
}

impl Settings {
    /// Drops archived or deleted agents and keeps the lead inside the
    /// selection, first in order. Deterministic for every roster.
    pub fn normalize(&mut self, roster: &Roster) {
        self.notices.normalize();
        let live: HashSet<&str> = roster
            .bots
            .iter()
            .filter(|bot| !bot.archived)
            .map(|bot| bot.id.as_str())
            .collect();
        let mut seen = HashSet::new();
        self.selected
            .retain(|id| live.contains(id.as_str()) && seen.insert(id.clone()));
        self.lead_first();
    }
    fn lead_first(&mut self) {
        if self.selected.is_empty() {
            self.lead = None;
            return;
        }
        match self
            .lead
            .as_ref()
            .filter(|lead| self.selected.iter().any(|id| id == *lead))
            .cloned()
        {
            Some(lead) => {
                self.selected.retain(|id| id != &lead);
                self.selected.insert(0, lead);
            }
            None => self.lead = Some(self.selected[0].clone()),
        }
    }
    /// Effective agents in coordination order: the lead first, then the other
    /// selected agents in the order they were chosen. Archived or missing ones
    /// are ignored even if the stored selection was not normalized yet.
    pub fn agents(&self, roster: &Roster) -> Vec<String> {
        let live = |id: &String| roster.bots.iter().any(|bot| !bot.archived && &bot.id == id);
        let mut out = Vec::new();
        if let Some(lead) = self
            .lead
            .as_ref()
            .filter(|lead| live(lead) && (self.selected.contains(lead) || self.selected.is_empty()))
        {
            out.push(lead.clone());
        }
        for id in self.selected.iter().filter(|id| live(id)) {
            if !out.contains(id) {
                out.push(id.clone());
            }
        }
        out
    }
    pub fn is_selected(&self, id: &str) -> bool {
        self.selected.iter().any(|selected| selected == id)
    }
    pub fn is_lead(&self, id: &str) -> bool {
        self.lead.as_deref() == Some(id)
    }
    /// Makes `id` the lead and includes it in the selection.
    pub fn set_lead(&mut self, id: &str) {
        let id = id.trim();
        if id.is_empty() {
            return;
        }
        self.selected.retain(|selected| selected != id);
        self.selected.insert(0, id.to_owned());
        self.lead = Some(id.to_owned());
    }
    /// Adds or removes a member. The lead can be removed like any agent; the
    /// next selected agent becomes lead, or none when the last one leaves.
    pub fn set_agent(&mut self, id: &str, on: bool) {
        let id = id.trim();
        if id.is_empty() {
            return;
        }
        if on {
            if !self.selected.iter().any(|selected| selected == id) {
                self.selected.push(id.to_owned());
            }
            if self.lead.is_none() {
                self.lead = Some(id.to_owned());
            }
        } else {
            self.selected.retain(|selected| selected != id);
            if self.lead.as_deref() == Some(id) {
                self.lead = self.selected.first().cloned();
            }
        }
        self.lead_first();
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    #[default]
    Pending,
    Done,
    Dismissed,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pending => "Pending",
            Self::Done => "Done",
            Self::Dismissed => "Dismissed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Proposal {
    pub id: String,
    pub agent_id: String,
    pub topic: Topic,
    pub title: String,
    pub detail: String,
    /// Fingerprint derived from topic and title, used against repeats.
    pub key: String,
    /// Where the follow-up came from: a chat, note, e-mail or automation.
    pub source: String,
    /// Session to open when the follow-up points at a thread.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<i64>,
    /// Explicit thread id when the source is a Bot thread.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    pub created_at: u64,
    pub updated_at: u64,
    /// Whether the chat message and its notice were already delivered.
    pub notified: bool,
    pub status: Status,
}

impl Default for Proposal {
    fn default() -> Self {
        Self {
            id: String::new(),
            agent_id: String::new(),
            topic: Topic::Deadlines,
            title: String::new(),
            detail: String::new(),
            key: String::new(),
            source: String::new(),
            session: None,
            thread: None,
            created_at: 0,
            updated_at: 0,
            notified: false,
            status: Status::Pending,
        }
    }
}

impl Proposal {
    /// Text the Bot posts in its chat when this follow-up is delivered.
    pub fn message(&self) -> String {
        let detail = self.detail.trim();
        if detail.is_empty() {
            self.title.clone()
        } else {
            format!("{}\n\n{detail}", self.title)
        }
    }
    pub fn agent_matches(&self, agent: Option<&str>) -> bool {
        agent.is_none_or(|agent| agent == self.agent_id)
    }
}

/// One raw proposal an agent (or app action) submits before admission.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Raw {
    pub topic: String,
    pub title: String,
    pub detail: String,
    pub source: String,
    pub session: Option<i64>,
}

/// Per-agent scheduling and notice history, persisted with the board.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AgentState {
    pub agent_id: String,
    pub last_run_at: u64,
    /// Model runs in a row that proposed nothing; the check interval backs off.
    pub quiet_streak: u32,
    /// Recent notice timestamps for cooldown and daily caps.
    pub notices: Vec<u64>,
}

impl AgentState {
    /// First check after opting in runs right away; later ones respect the
    /// interval and quiet backoff.
    pub fn due(&self, now: u64) -> bool {
        self.last_run_at == 0
            || now.saturating_sub(self.last_run_at)
                >= crate::bot::heartbeat::interval_ms(CHECK_MINUTES, self.quiet_streak)
    }
}

/// Pending follow-ups, history and per-agent pacing. Persisted under
/// [`BOARD_KEY`] with serde defaults for forward/backward compatibility.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Board {
    /// Newest first. Ideas and waiting notices stay here until handled.
    pub pending: Vec<Proposal>,
    /// Handled or discarded items, newest first.
    pub history: Vec<Proposal>,
    pub agents: Vec<AgentState>,
}

impl Board {
    pub fn normalize(&mut self) {
        self.pending.retain(|p| p.status == Status::Pending);
        let mut pending_ids = HashSet::new();
        let mut pending_keys = HashSet::new();
        self.pending
            .retain(|p| pending_ids.insert(p.id.clone()) && pending_keys.insert(p.key.clone()));
        self.pending.truncate(MAX_PENDING);
        let mut seen = pending_ids;
        self.history
            .retain(|p| p.status != Status::Pending && p.id != "…" && seen.insert(p.id.clone()));
        self.history.truncate(MAX_HISTORY);
        let mut agents = HashSet::new();
        self.agents
            .retain(|state| !state.agent_id.is_empty() && agents.insert(state.agent_id.clone()));
        for state in &mut self.agents {
            state.notices.sort_unstable();
            state.notices.dedup();
            if state.notices.len() > 64 {
                let excess = state.notices.len() - 64;
                state.notices.drain(0..excess);
            }
        }
    }
    pub fn agent(&self, agent_id: &str) -> Option<&AgentState> {
        self.agents.iter().find(|state| state.agent_id == agent_id)
    }
    pub fn agent_mut(&mut self, agent_id: &str) -> &mut AgentState {
        if let Some(index) = self
            .agents
            .iter()
            .position(|state| state.agent_id == agent_id)
        {
            return &mut self.agents[index];
        }
        self.agents.push(AgentState {
            agent_id: agent_id.to_owned(),
            ..Default::default()
        });
        self.agents.last_mut().expect("just pushed")
    }
    /// Marks a check as running so the next tick does not claim the same
    /// agent again before its model answer settles.
    pub fn mark_started(&mut self, agent_id: &str, now: u64) {
        self.agent_mut(agent_id).last_run_at = now;
    }
    /// Records one check for `agent_id`. A round that admitted nothing backs
    /// off the next interval; any admitted follow-up resets the streak.
    pub fn mark_check(&mut self, agent_id: &str, now: u64, found: bool) {
        let state = self.agent_mut(agent_id);
        state.last_run_at = now;
        if found {
            state.quiet_streak = 0;
        } else {
            state.quiet_streak = state.quiet_streak.saturating_add(1);
        }
    }
    pub fn agents_due(&self, settings: &Settings, roster: &Roster, now: u64) -> Vec<String> {
        settings
            .agents(roster)
            .into_iter()
            .filter(|id| self.agent(id).is_none_or(|state| state.due(now)))
            .collect()
    }
    pub fn pending_for(&self, agent: Option<&str>) -> Vec<&Proposal> {
        self.pending
            .iter()
            .filter(|p| p.agent_matches(agent))
            .collect()
    }
    pub fn history_for(&self, agent: Option<&str>) -> Vec<&Proposal> {
        self.history
            .iter()
            .filter(|p| p.agent_matches(agent))
            .collect()
    }
    pub fn pending_count(&self, agent_id: &str) -> usize {
        self.pending
            .iter()
            .filter(|p| p.agent_id == agent_id)
            .count()
    }
    /// A key already pending, or handled/discarded inside [`DEDUPE_MS`], is a
    /// duplicate. Old history stops blocking a genuinely new follow-up.
    pub fn is_duplicate(&self, key: &str, now: u64) -> bool {
        self.pending.iter().any(|p| p.key == key)
            || self
                .history
                .iter()
                .any(|p| p.key == key && now.saturating_sub(p.updated_at) < DEDUPE_MS)
    }
    pub fn recent_titles(&self, limit: usize) -> Vec<String> {
        self.pending
            .iter()
            .chain(self.history.iter())
            .take(limit.max(1))
            .map(|p| p.title.clone())
            .collect()
    }
    fn settle(&mut self, id: &str, status: Status, now: u64) -> Option<Proposal> {
        let index = self.pending.iter().position(|p| p.id == id)?;
        let mut item = self.pending.remove(index);
        item.status = status;
        item.updated_at = now;
        self.history.insert(0, item.clone());
        self.history.truncate(MAX_HISTORY);
        Some(item)
    }
    /// Moves a pending follow-up to history as done.
    pub fn complete(&mut self, id: &str, now: u64) -> Option<Proposal> {
        self.settle(id, Status::Done, now)
    }
    /// Moves a pending follow-up to history as dismissed.
    pub fn dismiss(&mut self, id: &str, now: u64) -> Option<Proposal> {
        self.settle(id, Status::Dismissed, now)
    }
    /// Removes pending and/or history for one agent, or every agent when
    /// `agent` is `None`. Returns how many entries were removed.
    pub fn clear(&mut self, agent: Option<&str>, pending: bool, history: bool) -> usize {
        let mut removed = 0;
        if pending {
            let before = self.pending.len();
            self.pending.retain(|p| !p.agent_matches(agent));
            removed += before - self.pending.len();
        }
        if history {
            let before = self.history.len();
            self.history.retain(|p| !p.agent_matches(agent));
            removed += before - self.history.len();
        }
        removed
    }
    /// Whether one more notice may go out for `agent_id` at `now`: after the
    /// level's cooldown and under its rolling-day cap.
    pub fn can_notify(&self, level: NoticeLevel, agent_id: &str, now: u64) -> bool {
        let Some(state) = self.agent(agent_id) else {
            return true;
        };
        let last = state.notices.iter().copied().max().unwrap_or(0);
        if last > 0 && now.saturating_sub(last) < level.cooldown_ms() {
            return false;
        }
        let recent = state
            .notices
            .iter()
            .filter(|&&at| at <= now && now.saturating_sub(at) < DAY_MS)
            .count();
        recent < level.max_notices_per_day() as usize
    }
    pub fn record_notice(&mut self, agent_id: &str, now: u64) {
        let state = self.agent_mut(agent_id);
        state.notices.push(now);
        state
            .notices
            .retain(|&at| at <= now && now.saturating_sub(at) < DAY_MS);
        if state.notices.len() > 64 {
            let excess = state.notices.len() - 64;
            state.notices.drain(0..excess);
        }
    }
    /// Pending follow-ups that may become chat notices at `now`, marking them
    /// notified and recording each agent's notice. Respects the master and
    /// notices switches, global window, each topic, each Bot's quiet hours,
    /// the notice level cooldown and daily cap. Ideas never qualify.
    pub fn mark_delivered(
        &mut self,
        settings: &Settings,
        roster: &Roster,
        now: u64,
    ) -> Vec<Proposal> {
        if !settings.enabled || !settings.notices.enabled || !settings.notices.is_open_at(now) {
            return Vec::new();
        }
        let level = settings.notices.level;
        let mut picked = Vec::new();
        for agent_id in settings.agents(roster) {
            let Some(bot) = roster.bots.iter().find(|bot| bot.id == agent_id) else {
                continue;
            };
            if bot.quiet_at(now) {
                continue;
            }
            let mut indices: Vec<usize> = self
                .pending
                .iter()
                .enumerate()
                .filter(|(_, p)| {
                    p.agent_id == agent_id
                        && !p.notified
                        && !p.topic.is_quiet()
                        && settings.topics.enabled(p.topic)
                })
                .map(|(index, _)| index)
                .collect();
            // Oldest pending first, so a window held during quiet hours drains
            // in the order the follow-ups were raised.
            indices.sort_by_key(|&index| self.pending[index].created_at);
            for index in indices {
                if !self.can_notify(level, &agent_id, now) {
                    break;
                }
                let proposal = &mut self.pending[index];
                proposal.notified = true;
                proposal.updated_at = now;
                picked.push(proposal.clone());
                self.record_notice(&agent_id, now);
            }
        }
        picked
    }
}

/// Why a follow-up was not admitted. Messages are user-facing and stable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejection {
    Disabled,
    NotSelected,
    Archived,
    Invalid,
    TopicOff,
    Empty,
    Duplicate,
    Full,
}

impl Rejection {
    pub fn message(self) -> &'static str {
        match self {
            Self::Disabled => "Proactivity is off. Turn it on in Settings → Proactivity first.",
            Self::NotSelected => "That agent is not selected for Proactivity.",
            Self::Archived => "That agent is archived.",
            Self::Invalid => "topic must be deadlines, replies, nextSteps or ideas",
            Self::TopicOff => "That topic is turned off in Proactivity.",
            Self::Empty => "A follow-up needs a short title.",
            Self::Duplicate => "That follow-up is already pending or was handled recently.",
            Self::Full => {
                "That agent already has as many pending follow-ups as its notice level allows."
            }
        }
    }
}

fn clean(text: &str, max: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let redacted = crate::bot::memory::redact(&collapsed);
    let mut out = String::new();
    for (count, ch) in redacted.chars().enumerate() {
        if count >= max {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

const STOPWORDS: &[&str] = &[
    "the", "a", "an", "to", "for", "of", "and", "or", "your", "you", "is", "are", "on", "in", "at",
    "did", "do", "with", "about", "de", "la", "el", "que", "y", "tu", "tus", "un", "una", "por",
    "para", "con", "en", "lo", "los", "las",
];

/// Stable dedupe fingerprint for a topic and title: case and punctuation
/// ignored, filler words dropped, so "Did Maya approve the budget?" and
/// "did maya approve the budget" are the same follow-up.
pub fn fingerprint(topic: Topic, title: &str) -> String {
    let words: Vec<String> = title
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty() && !STOPWORDS.contains(word))
        .map(str::to_owned)
        .collect();
    let signature = if words.is_empty() {
        title
            .to_lowercase()
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
    } else {
        words.join(" ")
    };
    format!("{}:{signature}", topic.id())
}

/// Admits one raw proposal into the board when policy allows. Deterministic:
/// the same settings, board and time always give the same outcome.
pub fn admit(
    settings: &Settings,
    roster: &Roster,
    board: &mut Board,
    agent_id: &str,
    raw: &Raw,
    now: u64,
) -> Result<Proposal, Rejection> {
    if !settings.enabled {
        return Err(Rejection::Disabled);
    }
    let Some(bot) = roster.bots.iter().find(|bot| bot.id == agent_id) else {
        return Err(Rejection::NotSelected);
    };
    if bot.archived {
        return Err(Rejection::Archived);
    }
    if !settings.is_selected(agent_id) && !settings.is_lead(agent_id) {
        return Err(Rejection::NotSelected);
    }
    let topic = Topic::parse(&raw.topic).ok_or(Rejection::Invalid)?;
    if !settings.topics.enabled(topic) {
        return Err(Rejection::TopicOff);
    }
    let title = clean(&raw.title, MAX_TITLE_CHARS);
    if title.is_empty() {
        return Err(Rejection::Empty);
    }
    let key = fingerprint(topic, &title);
    if board.is_duplicate(&key, now) {
        return Err(Rejection::Duplicate);
    }
    if board.pending.len() >= MAX_PENDING
        || board.pending_count(agent_id) >= settings.notices.level.max_pending_per_agent() as usize
    {
        return Err(Rejection::Full);
    }
    let thread = raw
        .session
        .and_then(|session| bot.thread_of_session(session))
        .map(str::to_owned);
    let proposal = Proposal {
        id: format!("followup-{}", crate::bot::new_id()),
        agent_id: agent_id.to_owned(),
        topic,
        title,
        detail: clean(&raw.detail, MAX_DETAIL_CHARS),
        key,
        source: clean(&raw.source, MAX_SOURCE_CHARS),
        session: raw.session,
        thread,
        created_at: now,
        updated_at: now,
        notified: false,
        status: Status::Pending,
    };
    board.pending.insert(0, proposal.clone());
    board.agent_mut(agent_id);
    Ok(proposal)
}

/// Coordinates a whole check across agents. Agents are visited in effective
/// order (lead first, then selection order) and the first one to claim a
/// fingerprint wins it, so a duplicate proposed by several agents is kept once
/// — the lead's when the lead also proposed it — regardless of output order.
pub fn plan(
    settings: &Settings,
    roster: &Roster,
    board: &mut Board,
    outputs: &[(String, Vec<Raw>)],
    now: u64,
) -> Vec<Proposal> {
    let mut claimed = HashSet::new();
    let mut admitted = Vec::new();
    for agent in settings.agents(roster) {
        let raws: Vec<&Raw> = outputs
            .iter()
            .filter(|(id, _)| *id == agent)
            .flat_map(|(_, raws)| raws.iter())
            .take(MAX_RAWS)
            .collect();
        for raw in raws {
            if admitted.len() >= MAX_PER_CYCLE {
                return admitted;
            }
            let Some(topic) = Topic::parse(&raw.topic) else {
                continue;
            };
            let title = clean(&raw.title, MAX_TITLE_CHARS);
            if title.is_empty() {
                continue;
            }
            let key = fingerprint(topic, &title);
            if !claimed.insert(key) {
                continue;
            }
            if let Ok(proposal) = admit(settings, roster, board, &agent, raw, now) {
                admitted.push(proposal);
            }
        }
    }
    admitted
}

/// Reads the JSON-only reply a proactivity check asks for. Invalid or empty
/// replies produce no proposals (a noisy model must not become spam). Titles,
/// details and sources are clipped and redacted like every other admission.
pub fn parse_output(text: &str) -> Vec<Raw> {
    let text = text.trim();
    if text.is_empty() {
        return Vec::new();
    }
    let json = if (text.starts_with('[') && text.ends_with(']'))
        || (text.starts_with('{') && text.ends_with('}'))
    {
        Some(text.to_owned())
    } else if let (Some(start), Some(end)) = (text.find('['), text.rfind(']')) {
        (start <= end).then(|| text[start..=end].to_owned())
    } else {
        None
    };
    let Some(json) = json else {
        return Vec::new();
    };
    let values: Vec<Value> = match serde_json::from_str::<Value>(&json) {
        Ok(Value::Array(items)) => items,
        Ok(Value::Object(mut object)) => object
            .remove("proposals")
            .and_then(|value| value.as_array().cloned())
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    let mut out = Vec::new();
    for value in values.into_iter().take(MAX_RAWS) {
        let Some(topic) = value
            .get("topic")
            .and_then(Value::as_str)
            .and_then(Topic::parse)
        else {
            continue;
        };
        let title = clean(value["title"].as_str().unwrap_or_default(), MAX_TITLE_CHARS);
        if title.is_empty() {
            continue;
        }
        let session = value
            .get("session")
            .or_else(|| value.get("sessionId"))
            .and_then(Value::as_i64);
        out.push(Raw {
            topic: topic.id().to_owned(),
            title,
            detail: clean(
                value["detail"].as_str().unwrap_or_default(),
                MAX_DETAIL_CHARS,
            ),
            source: clean(
                value["source"].as_str().unwrap_or_default(),
                MAX_SOURCE_CHARS,
            ),
            session,
        });
    }
    out
}

/// Validates an app-action `proactivity.propose` payload into a [`Raw`].
pub fn raw_from_value(value: &Value) -> Result<Raw, String> {
    let topic = value
        .get("topic")
        .and_then(Value::as_str)
        .and_then(Topic::parse)
        .ok_or_else(|| Rejection::Invalid.message().to_owned())?;
    let title = value
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if clean(title, MAX_TITLE_CHARS).trim().is_empty() {
        return Err(Rejection::Empty.message().into());
    }
    let session = match value.get("session").or_else(|| value.get("sessionId")) {
        None | Some(Value::Null) => None,
        Some(session) => Some(
            session
                .as_i64()
                .ok_or_else(|| "session must be a numeric session ID".to_owned())?,
        ),
    };
    Ok(Raw {
        topic: topic.id().to_owned(),
        title: title.trim().to_owned(),
        detail: value
            .get("detail")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned(),
        source: value
            .get("source")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned(),
        session,
    })
}

/// Short excerpts gathered for one proactivity check. Only the enabled sources
/// carry lines; nothing here is the full conversation.
#[derive(Clone, Debug, Default)]
pub struct CheckInput {
    pub now: u64,
    pub standing: Option<String>,
    pub brief: String,
    pub sessions: Vec<String>,
    pub notes: Vec<String>,
    pub todos: Vec<String>,
    pub emails: Vec<String>,
    pub automations: Vec<String>,
    pub recent: Vec<String>,
}

/// The side-session prompt for one proactivity check. Disabled topics and
/// sources are not offered to the model; the reply format is strict JSON.
pub fn check_message(settings: &Settings, bot_label: &str, input: &CheckInput) -> String {
    let mut out = String::from(
        "[Proactivity check] An app-owned check from Native Code, not a user message. You run in a side session; the user only sees the follow-ups you propose, as messages from you in your chat.\n\n",
    );
    out.push_str("Look for real follow-ups the user would want now: open commitments, deadlines, unanswered questions, next steps or quiet ideas. Only use the sources below and never invent facts.\n\n");
    let active: Vec<Topic> = Topic::ALL
        .into_iter()
        .filter(|topic| settings.topics.enabled(*topic))
        .collect();
    out.push_str("Topics you may propose now:\n");
    for topic in &active {
        out.push_str(&format!(
            "- {} ({}): \"{}\"\n",
            topic.label(),
            topic.id(),
            topic.example()
        ));
    }
    let off: Vec<Topic> = Topic::ALL
        .into_iter()
        .filter(|topic| !settings.topics.enabled(*topic))
        .collect();
    if !off.is_empty() {
        out.push_str("Disabled topics (never propose these): ");
        out.push_str(
            &off.iter()
                .map(|topic| topic.label())
                .collect::<Vec<_>>()
                .join(", "),
        );
        out.push_str(".\n");
    }
    if active.contains(&Topic::Ideas) {
        out.push_str("Ideas are saved for later and never send a notice.\n");
    }
    out.push_str(&format!(
        "\nAgent: {bot_label}. Current local time: {} ({}).\n",
        Local
            .timestamp_millis_opt(input.now as i64)
            .single()
            .map(|t| t.format("%Y-%m-%d %H:%M").to_string())
            .unwrap_or_else(|| "unknown".into()),
        timezone_label()
    ));
    if let Some(standing) = input
        .standing
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        out.push_str("\nStanding instructions (from your soul):\n");
        out.push_str(standing);
        out.push('\n');
    }
    fn section(out: &mut String, title: &str, lines: &[String]) {
        if !lines.is_empty() {
            out.push_str(&format!("\n{title}:\n"));
            for line in lines.iter().take(6) {
                out.push_str(&format!("- {}\n", line.replace('\n', " ")));
            }
        }
    }
    if settings.sources.chats {
        if !input.brief.trim().is_empty() {
            out.push_str("\nRecent chat with the user (short excerpt):\n");
            out.push_str(input.brief.trim());
            out.push('\n');
        }
        section(
            &mut out,
            "Threads left idle in your projects",
            &input.sessions,
        );
    }
    if settings.sources.memory {
        section(&mut out, "Notes", &input.notes);
        section(&mut out, "Open to-dos", &input.todos);
    }
    if settings.sources.email {
        section(
            &mut out,
            "Unread email (only if an account is connected)",
            &input.emails,
        );
    }
    if settings.sources.automations {
        section(&mut out, "Automations", &input.automations);
    }
    if !input.recent.is_empty() {
        out.push_str("\nYou already proposed these (do not repeat):\n");
        for title in input.recent.iter().take(8) {
            out.push_str(&format!("- {}\n", title.replace('\n', " ")));
        }
    }
    let limit = settings
        .notices
        .level
        .max_pending_per_agent()
        .min(MAX_RAWS as u32);
    out.push_str(&format!(
        "\nReply with only a JSON array of at most {limit} objects, in the user's language. Each object: {{\"topic\":\"deadlines|replies|nextSteps|ideas\",\"title\":\"one short question or headline\",\"detail\":\"the concrete fact and why now\",\"source\":\"where you saw it, e.g. Chat: thread title\",\"session\":123}}. Quote at most a short fragment; never include secrets, credentials or whole messages. If nothing is genuinely worth raising, reply exactly {PROACTIVITY_NONE}."
    ));
    out
}

pub fn load(store: &crate::store::Store) -> Settings {
    let mut settings: Settings = store
        .setting(SETTING_KEY)
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    settings.notices.normalize();
    settings
}

pub fn save(store: &crate::store::Store, settings: &Settings) -> Result<(), String> {
    let mut normalized = settings.clone();
    normalized.notices.normalize();
    store.save_setting(
        SETTING_KEY,
        &serde_json::to_string(&normalized).map_err(|error| error.to_string())?,
    )
}

pub fn load_board(store: &crate::store::Store) -> Board {
    let mut board: Board = store
        .setting(BOARD_KEY)
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    board.normalize();
    board
}

pub fn save_board(store: &crate::store::Store, board: &Board) -> Result<(), String> {
    let mut normalized = board.clone();
    normalized.normalize();
    store.save_setting(
        BOARD_KEY,
        &serde_json::to_string(&normalized).map_err(|error| error.to_string())?,
    )
}

/// Saves the policy and board in one write so a partial failure cannot leave
/// the persisted settings and follow-up board out of sync.
pub fn save_all(
    store: &crate::store::Store,
    settings: &Settings,
    board: &Board,
) -> Result<(), String> {
    let mut settings_normalized = settings.clone();
    settings_normalized.notices.normalize();
    let mut board_normalized = board.clone();
    board_normalized.normalize();
    let settings_json =
        serde_json::to_string(&settings_normalized).map_err(|error| error.to_string())?;
    let board_json = serde_json::to_string(&board_normalized).map_err(|error| error.to_string())?;
    store.save_settings(&[(SETTING_KEY, &settings_json), (BOARD_KEY, &board_json)])
}

pub fn local_label(now: u64) -> String {
    let Some(time) = Local.timestamp_millis_opt(now as i64).single() else {
        return "unknown".into();
    };
    time.format("%Y-%m-%d %H:%M").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::{Bot, Roster};
    use crate::store::Store;
    use chrono::NaiveDate;
    use serde_json::json;

    fn mk_roster(ids: &[(&str, bool)]) -> Roster {
        let mut roster = Roster::default();
        roster.bots = ids
            .iter()
            .map(|(id, archived)| Bot {
                id: (*id).into(),
                name: (*id).into(),
                archived: *archived,
                ..Default::default()
            })
            .collect();
        roster
    }

    fn local_ms(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> u64 {
        Local
            .with_ymd_and_hms(year, month, day, hour, minute, 0)
            .single()
            .expect("local time")
            .timestamp_millis() as u64
    }

    fn enabled_roster() -> (Settings, Roster) {
        let roster = mk_roster(&[("lead", false), ("second", false), ("third", false)]);
        let mut settings = Settings {
            enabled: true,
            ..Default::default()
        };
        settings.normalize(&roster);
        settings.set_lead("lead");
        settings.set_agent("second", true);
        (settings, roster)
    }

    fn raw(topic: Topic, title: &str) -> Raw {
        Raw {
            topic: topic.id().into(),
            title: title.into(),
            detail: "The budget is due at 15:00.".into(),
            source: "Note: Q4 budget".into(),
            session: None,
        }
    }

    #[test]
    fn defaults_are_explicit_opt_in_with_sensible_window() {
        let settings = Settings::default();
        assert!(!settings.enabled, "master switch must be opt-in");
        assert!(settings.topics.deadlines && settings.topics.replies);
        assert!(settings.topics.next_steps && settings.topics.ideas);
        assert!(settings.notices.enabled);
        assert_eq!(settings.notices.from, "09:00");
        assert_eq!(settings.notices.to, "19:00");
        assert_eq!(settings.notices.level, NoticeLevel::Normal);
        assert!(settings.notices.is_open_at(local_ms(2026, 12, 28, 9, 0)));
        assert!(!settings.notices.is_open_at(local_ms(2026, 12, 28, 8, 59)));
        assert!(settings.notices.is_open_at(local_ms(2026, 12, 28, 18, 59)));
        assert!(!settings.notices.is_open_at(local_ms(2026, 12, 28, 19, 0)));
        assert!(Source::ALL.iter().all(|s| settings.sources.enabled(*s)));
        assert!(settings.selected.is_empty() && settings.lead.is_none());
        assert!(
            settings.notices.enabled && settings.notices.level.description().contains("deadline")
        );
        assert_eq!(NoticeLevel::parse("quiet"), Some(NoticeLevel::Quiet));
        assert_eq!(NoticeLevel::parse("normal"), Some(NoticeLevel::Normal));
        assert_eq!(NoticeLevel::parse("frequent"), Some(NoticeLevel::Frequent));
    }

    #[test]
    fn topics_toggle_independently_and_fingerprints_ignore_case_and_filler() {
        let mut topics = Topics::default();
        for topic in Topic::ALL {
            assert!(topics.enabled(topic));
            topics.set(topic, false);
            assert!(!topics.enabled(topic));
            for other in Topic::ALL {
                assert_eq!(topics.enabled(other), other != topic);
            }
            topics.set(topic, true);
        }
        assert_eq!(
            fingerprint(Topic::Replies, "Did Maya approve the budget?"),
            fingerprint(Topic::Replies, "maya approve budget")
        );
        assert_ne!(
            fingerprint(Topic::Replies, "Did Maya approve the budget?"),
            fingerprint(Topic::NextSteps, "Did Maya approve the budget?")
        );
        assert_eq!(
            fingerprint(Topic::NextSteps, "¿Quieres una lista?"),
            "nextSteps:quieres lista"
        );
        assert_ne!(
            fingerprint(Topic::Deadlines, "the"),
            fingerprint(Topic::Deadlines, "a"),
            "stopword-only titles must not collapse to one empty fingerprint"
        );
        assert_eq!(fingerprint(Topic::Deadlines, "A"), "deadlines:a");
        assert_eq!(Topic::parse("next_steps"), Some(Topic::NextSteps));
        assert_eq!(Topic::parse("nextSteps"), Some(Topic::NextSteps));
        assert_eq!(Topic::parse("bogus"), None);
    }

    #[test]
    fn window_crosses_midnight_nudges_and_follows_local_dst_wall_clock() {
        let late = Notices {
            from: "22:00".into(),
            to: "08:00".into(),
            ..Default::default()
        };
        assert!(late.is_open_at(local_ms(2026, 12, 28, 23, 0)));
        assert!(late.is_open_at(local_ms(2026, 12, 28, 7, 59)));
        assert!(!late.is_open_at(local_ms(2026, 12, 28, 8, 0)));
        assert!(!late.is_open_at(local_ms(2026, 12, 28, 12, 0)));
        let moved = late.nudged(true, 30);
        assert_eq!(moved.from, "22:30");
        let wrapped = late.nudged(false, 30);
        assert_eq!(wrapped.to, "08:30");
        let skipped = Notices {
            from: "22:00".into(),
            to: "22:30".into(),
            ..Default::default()
        }
        .nudged(false, 30);
        assert_eq!(
            skipped.to, "23:00",
            "nudging onto the other end steps past it"
        );
        // Winter and summer local wall-clock times are both inside 09:00–19:00
        // even where a DST shift happens between them.
        let winter = local_ms(2026, 1, 15, 10, 0);
        let summer = local_ms(2026, 7, 15, 10, 0);
        let notices = Notices::default();
        assert!(notices.is_open_at(winter));
        assert!(notices.is_open_at(summer));
        let dst_day = NaiveDate::from_ymd_opt(2026, 3, 29).unwrap();
        let midday = Local
            .from_local_datetime(&dst_day.and_hms_opt(12, 0, 7).unwrap())
            .earliest()
            .unwrap()
            .timestamp_millis() as u64;
        assert!(
            notices.is_open_at(midday),
            "local wall clock decides across DST"
        );
        assert_eq!(local_minute(midday), Some(12 * 60));
        // Malformed windows fall back to the defaults instead of breaking.
        let mut broken = Notices {
            from: "25:00".into(),
            to: "09:00".into(),
            ..Default::default()
        };
        broken.normalize();
        assert_eq!(
            (broken.from.as_str(), broken.to.as_str()),
            (DEFAULT_FROM, DEFAULT_TO)
        );
        assert!(!timezone_label().trim().is_empty());
    }

    #[test]
    fn lead_and_members_normalize_archived_and_keep_lead_first() {
        let mut settings = Settings::default();
        let roster = mk_roster(&[("a", false), ("b", false), ("c", true)]);
        settings.set_agent("b", true);
        assert_eq!(settings.lead.as_deref(), Some("b"));
        assert!(settings.is_lead("b") && settings.is_selected("b"));
        settings.set_agent("a", true);
        assert_eq!(settings.selected, ["b", "a"], "first chosen stays lead");
        settings.set_lead("a");
        assert_eq!(settings.selected, ["a", "b"]);
        assert_eq!(settings.agents(&roster), ["a", "b"]);
        settings.set_agent("c", true);
        settings.set_agent("unknown", true);
        settings.normalize(&roster);
        assert_eq!(
            settings.selected,
            ["a", "b"],
            "archived or unknown agents drop out"
        );
        settings.set_agent("a", false);
        assert_eq!(
            settings.lead.as_deref(),
            Some("b"),
            "removing the lead promotes the next one"
        );
        settings.set_agent("b", false);
        assert!(settings.lead.is_none() && settings.selected.is_empty());
        // A stored lead outside the selection is repaired deterministically.
        let mut odd = Settings {
            selected: vec!["b".into(), "a".into()],
            lead: Some("ghost".into()),
            ..Default::default()
        };
        odd.normalize(&roster);
        assert_eq!(odd.lead.as_deref(), Some("b"));
        let mut no_lead = Settings {
            selected: vec!["b".into(), "a".into()],
            lead: None,
            ..Default::default()
        };
        no_lead.normalize(&roster);
        assert_eq!(no_lead.agents(&roster), ["b", "a"]);
    }

    #[test]
    fn admission_enforces_master_topic_selection_and_agent_state() {
        let (settings, roster) = enabled_roster();
        let mut board = Board::default();
        // Off master switch rejects everything.
        let mut off = settings.clone();
        off.enabled = false;
        assert_eq!(
            admit(
                &off,
                &roster,
                &mut board,
                "lead",
                &raw(Topic::Deadlines, "Ship it?"),
                10
            ),
            Err(Rejection::Disabled)
        );
        // Unselected agent is rejected.
        assert_eq!(
            admit(
                &settings,
                &roster,
                &mut board,
                "third",
                &raw(Topic::Deadlines, "Ship it?"),
                10
            ),
            Err(Rejection::NotSelected)
        );
        // Archived selected agent is rejected.
        let archived = mk_roster(&[("lead", true), ("second", false)]);
        assert_eq!(
            admit(
                &settings,
                &archived,
                &mut board,
                "lead",
                &raw(Topic::Deadlines, "Ship it?"),
                10
            ),
            Err(Rejection::Archived)
        );
        // Invalid/empty values are rejected, not saved.
        let mut bad_topic = raw(Topic::Deadlines, "x");
        bad_topic.topic = "nope".into();
        assert_eq!(
            admit(&settings, &roster, &mut board, "lead", &bad_topic, 10),
            Err(Rejection::Invalid)
        );
        let blank = raw(Topic::Deadlines, "   ");
        assert_eq!(
            admit(&settings, &roster, &mut board, "lead", &blank, 10),
            Err(Rejection::Empty)
        );
        // A disabled topic is respected.
        let mut no_ideas = settings.clone();
        no_ideas.topics.ideas = false;
        assert_eq!(
            admit(
                &no_ideas,
                &roster,
                &mut board,
                "lead",
                &raw(Topic::Ideas, "Try X later"),
                10
            ),
            Err(Rejection::TopicOff)
        );
        let first = admit(
            &settings,
            &roster,
            &mut board,
            "lead",
            &raw(Topic::Deadlines, "Ship it?"),
            10,
        )
        .expect("admitted");
        assert_eq!(first.status, Status::Pending);
        assert!(!first.notified);
        assert_eq!(board.pending.len(), 1);
        assert_eq!(board.pending_for(Some("lead")).len(), 1);
        assert_eq!(board.pending_for(Some("second")).len(), 0);
        // Same fingerprint while pending is a duplicate, even by another agent.
        let dup = raw(Topic::Deadlines, "ship it");
        assert_eq!(
            admit(&settings, &roster, &mut board, "lead", &dup, 11),
            Err(Rejection::Duplicate)
        );
        assert_eq!(
            admit(&settings, &roster, &mut board, "second", &dup, 11),
            Err(Rejection::Duplicate)
        );
        // Per-agent pending cap follows the notice level.
        let mut quiet = settings.clone();
        quiet.notices.level = NoticeLevel::Quiet;
        let mut capped = Board::default();
        for n in 0..3 {
            admit(
                &quiet,
                &roster,
                &mut capped,
                "lead",
                &raw(Topic::NextSteps, &format!("step {n}")),
                10,
            )
            .expect("under quiet cap");
        }
        assert_eq!(
            admit(
                &quiet,
                &roster,
                &mut capped,
                "lead",
                &raw(Topic::NextSteps, "step 4"),
                10
            ),
            Err(Rejection::Full)
        );
        assert!(
            quiet.notices.level.max_pending_per_agent()
                < NoticeLevel::Frequent.max_pending_per_agent()
        );
        assert!(quiet.notices.level.cooldown_ms() > NoticeLevel::Frequent.cooldown_ms());
        assert!(
            quiet.notices.level.max_notices_per_day() < NoticeLevel::Normal.max_notices_per_day()
        );
    }

    #[test]
    fn ideas_stay_quiet_and_notices_respect_window_quiet_hours_cooldown_and_level() {
        let (settings, mut roster) = enabled_roster();
        let mut board = Board::default();
        let now = local_ms(2026, 12, 28, 10, 0);
        let idea = admit(
            &settings,
            &roster,
            &mut board,
            "lead",
            &raw(Topic::Ideas, "Try a changelog"),
            now,
        )
        .expect("idea admitted");
        assert_eq!(
            board.mark_delivered(&settings, &roster, now),
            Vec::<Proposal>::new()
        );
        assert_eq!(board.pending[0].id, idea.id);
        assert!(!board.pending[0].notified, "ideas never notify");
        // A deadline during the window is delivered once and marked notified.
        let deadline = admit(
            &settings,
            &roster,
            &mut board,
            "lead",
            &raw(Topic::Deadlines, "Pay invoice"),
            now,
        )
        .expect("deadline admitted");
        let delivered = board.mark_delivered(&settings, &roster, now);
        assert_eq!(delivered.len(), 1);
        assert_eq!(delivered[0].id, deadline.id);
        assert!(board
            .pending
            .iter()
            .any(|p| p.id == deadline.id && p.notified));
        assert!(
            board.mark_delivered(&settings, &roster, now).is_empty(),
            "not delivered twice"
        );
        // Outside the global window nothing is delivered and stays pending.
        let before = local_ms(2026, 12, 28, 8, 0);
        let step = admit(
            &settings,
            &roster,
            &mut board,
            "second",
            &raw(Topic::Replies, "Did Maya answer?"),
            before,
        )
        .expect("admitted while closed");
        assert!(board.mark_delivered(&settings, &roster, before).is_empty());
        assert!(
            !board
                .pending
                .iter()
                .find(|p| p.id == step.id)
                .unwrap()
                .notified
        );
        // The Bot's own quiet hours hold its notice too.
        roster.bots[1].quiet_hours = Some(QuietHours::new("09:30", "11:00").unwrap());
        assert!(board
            .mark_delivered(&settings, &roster, local_ms(2026, 12, 28, 10, 0))
            .is_empty());
        // When the window opens and quiet hours end it drains.
        let open = local_ms(2026, 12, 28, 11, 5);
        let delivered = board.mark_delivered(&settings, &roster, open);
        assert_eq!(delivered.len(), 1);
        assert_eq!(delivered[0].id, step.id);
        // Turning notices off keeps follow-ups pending instead of losing them.
        let mut silent = settings.clone();
        silent.notices.enabled = false;
        let held = admit(
            &silent,
            &roster,
            &mut board,
            "lead",
            &raw(Topic::NextSteps, "Plan launch"),
            open,
        )
        .expect("admitted silently");
        assert!(board.mark_delivered(&silent, &roster, open).is_empty());
        assert!(
            !board
                .pending
                .iter()
                .find(|p| p.id == held.id)
                .unwrap()
                .notified
        );
        // Cooldown blocks a second notice from the same agent too soon.
        let mut two = Board::default();
        admit(
            &settings,
            &roster,
            &mut two,
            "lead",
            &raw(Topic::Deadlines, "One"),
            open,
        )
        .unwrap();
        admit(
            &settings,
            &roster,
            &mut two,
            "lead",
            &raw(Topic::Deadlines, "Two"),
            open,
        )
        .unwrap();
        let first = two.mark_delivered(&settings, &roster, open);
        assert_eq!(first.len(), 1, "cooldown after the first notice");
        let later = open + NoticeLevel::Normal.cooldown_ms();
        let second = two.mark_delivered(&settings, &roster, later);
        assert_eq!(second.len(), 1);
        // Daily cap stops further notices even after the cooldown.
        let mut three = Board::default();
        for n in 0..4 {
            admit(
                &settings,
                &roster,
                &mut three,
                "lead",
                &raw(Topic::Deadlines, &format!("Due {n}")),
                open,
            )
            .unwrap();
        }
        let mut at = open;
        let mut sent = 0;
        for _ in 0..4 {
            sent += three.mark_delivered(&settings, &roster, at).len();
            at += NoticeLevel::Normal.cooldown_ms();
        }
        assert_eq!(sent, NoticeLevel::Normal.max_notices_per_day() as usize);
        // A pending item whose topic was later turned off waits.
        let mut off_topic = settings.clone();
        off_topic.topics.deadlines = false;
        assert!(two
            .mark_delivered(&off_topic, &roster, later + DAY_MS)
            .is_empty());
        // Disabled master delivers nothing.
        let mut off = settings.clone();
        off.enabled = false;
        assert!(two.mark_delivered(&off, &roster, later + DAY_MS).is_empty());
    }

    #[test]
    fn dedupe_expires_after_the_window_and_history_settles() {
        let (settings, roster) = enabled_roster();
        let now = local_ms(2026, 12, 28, 10, 0);
        let mut board = Board::default();
        let first = admit(
            &settings,
            &roster,
            &mut board,
            "lead",
            &raw(Topic::NextSteps, "Prepare launch"),
            now,
        )
        .expect("first");
        assert!(board.dismiss(&first.id, now + 10).is_some());
        assert!(board.pending.is_empty());
        assert_eq!(board.history.len(), 1);
        assert_eq!(board.history[0].status, Status::Dismissed);
        assert!(
            board.complete(&first.id, now + 20).is_none(),
            "already settled"
        );
        assert_eq!(
            admit(
                &settings,
                &roster,
                &mut board,
                "lead",
                &raw(Topic::NextSteps, "Prepare launch"),
                now + 30
            ),
            Err(Rejection::Duplicate)
        );
        let second = admit(
            &settings,
            &roster,
            &mut board,
            "lead",
            &raw(Topic::NextSteps, "Prepare launch"),
            now + DEDUPE_MS + 100,
        )
        .expect("after the window a new follow-up is allowed");
        assert!(board.complete(&second.id, now + DEDUPE_MS + 101).is_some());
        assert_eq!(board.history.len(), 2);
        assert_eq!(board.history[0].status, Status::Done);
        assert_eq!(board.history[1].status, Status::Dismissed);
        // History is bounded.
        for n in 0..(MAX_HISTORY + 10) {
            board.history.push(Proposal {
                id: format!("old-{n}"),
                status: Status::Done,
                ..Default::default()
            });
        }
        board.normalize();
        assert_eq!(board.history.len(), MAX_HISTORY);
    }

    #[test]
    fn multiple_agents_coordinate_with_the_lead_first_deterministically() {
        let (mut settings, roster) = enabled_roster();
        settings.set_agent("third", true);
        let now = local_ms(2026, 12, 28, 10, 0);
        // Output order does not matter: lead wins the shared fingerprint and
        // members keep their unique ones.
        let shared_lead = raw(Topic::Deadlines, "Submit the report");
        let shared_second = raw(Topic::Deadlines, "submit the report?");
        let outputs = vec![
            (
                "second".to_string(),
                vec![shared_second.clone(), raw(Topic::Replies, "Ask Maya")],
            ),
            (
                "third".to_string(),
                vec![raw(Topic::NextSteps, "List launch tasks")],
            ),
            ("lead".to_string(), vec![shared_lead.clone()]),
        ];
        let mut board = Board::default();
        let admitted = plan(&settings, &roster, &mut board, &outputs, now);
        assert_eq!(admitted.len(), 3);
        let shared: Vec<&Proposal> = admitted
            .iter()
            .filter(|p| p.key == fingerprint(Topic::Deadlines, "Submit the report"))
            .collect();
        assert_eq!(shared.len(), 1);
        assert_eq!(
            shared[0].agent_id, "lead",
            "lead wins duplicates across agents"
        );
        assert!(admitted
            .iter()
            .any(|p| p.agent_id == "second" && p.topic == Topic::Replies));
        assert!(admitted
            .iter()
            .any(|p| p.agent_id == "third" && p.topic == Topic::NextSteps));
        // Without the lead proposing it, the first selected member wins.
        let outputs = vec![
            (
                "third".to_string(),
                vec![raw(Topic::Deadlines, "Submit the report")],
            ),
            (
                "second".to_string(),
                vec![raw(Topic::Deadlines, "Submit the report")],
            ),
        ];
        let mut board = Board::default();
        let admitted = plan(&settings, &roster, &mut board, &outputs, now);
        assert_eq!(admitted.len(), 1);
        assert_eq!(admitted[0].agent_id, "second");
        // Unselected agents' output is ignored entirely.
        let outputs = vec![("ghost".to_string(), vec![raw(Topic::Ideas, "Secret idea")])];
        let mut board = Board::default();
        assert!(plan(&settings, &roster, &mut board, &outputs, now).is_empty());
        // A topic switched off produces nothing from any agent.
        settings.topics.replies = false;
        let outputs = vec![
            ("lead".to_string(), vec![raw(Topic::Replies, "Ask Maya")]),
            ("second".to_string(), vec![raw(Topic::Replies, "Ask Maya")]),
        ];
        let mut board = Board::default();
        assert!(plan(&settings, &roster, &mut board, &outputs, now).is_empty());
    }

    #[test]
    fn parse_output_is_strict_and_redacts_and_clips() {
        assert!(parse_output("").is_empty());
        assert!(parse_output(PROACTIVITY_NONE).is_empty());
        assert!(parse_output("I think maybe you should call Maya").is_empty());
        let good = parse_output(&format!(
            "```json\n{}\n```",
            json!([
                {"topic": "deadlines", "title": "  Pay the   invoice  ", "detail": "Due at 15:00", "source": "Note: Q4", "session": 42},
                {"topic": "nextSteps", "title": "Plan launch"},
                {"topic": "bogus", "title": "Ignored"},
                {"topic": "ideas", "title": "   "},
            ])
        ));
        assert_eq!(good.len(), 2);
        assert_eq!(good[0].topic, "deadlines");
        assert_eq!(good[0].title, "Pay the invoice");
        assert_eq!(good[0].session, Some(42));
        assert_eq!(good[1].topic, "nextSteps");
        let wrapper = parse_output(
            "{\"proposals\":[{\"topic\":\"replies\",\"title\":\"Did Maya approve?\"}]}",
        );
        assert_eq!(wrapper.len(), 1);
        let sample = ["api", "_", "key=", "notreal123"].concat();
        let long = parse_output(&format!(
            "[{{\"topic\":\"ideas\",\"title\":\"{}\",\"detail\":\"{}\"}}]",
            "x".repeat(300),
            sample
        ));
        assert_eq!(long.len(), 1);
        assert_eq!(long[0].title.chars().count(), MAX_TITLE_CHARS + 1);
        assert!(
            long[0].detail.contains("redacted"),
            "secrets are redacted at parse"
        );
        assert!(!long[0].detail.contains("notreal123"));
        let many = parse_output(
            &json!((0..10)
                .map(|n| json!({"topic": "ideas", "title": format!("Idea {n}")}))
                .collect::<Vec<_>>())
            .to_string(),
        );
        assert_eq!(many.len(), MAX_RAWS);
    }

    #[test]
    fn check_message_only_offers_active_topics_and_enabled_sources() {
        let (mut settings, _) = enabled_roster();
        settings.topics.deadlines = false;
        settings.sources.email = false;
        let input = CheckInput {
            now: local_ms(2026, 12, 28, 10, 0),
            standing: Some("- Review open PRs".into()),
            brief: "User: Did the review finish?".into(),
            sessions: vec!["\"Release\" (sessionId 7) · idle 2h".into()],
            notes: vec!["\"Q4 budget\" · edited 1h ago".into()],
            todos: vec!["[todo] Prepare launch · high".into()],
            emails: vec!["From Maya: budget awaiting approval".into()],
            automations: vec!["Nightly CI · failed its last run".into()],
            recent: vec!["Already asked about the invoice".into()],
        };
        let message = check_message(&settings, "Lead Bot", &input);
        assert!(message.contains("Replies (replies)"));
        assert!(message.contains("Next steps (nextSteps)"));
        assert!(message.contains("Ideas (ideas)"));
        assert!(!message.contains("Deadlines (deadlines)"));
        assert!(message.contains("Disabled topics (never propose these): Deadlines."));
        assert!(message.contains("Ideas are saved for later and never send a notice"));
        assert!(message.contains("Review open PRs"));
        assert!(message.contains("Recent chat with the user"));
        assert!(message.contains("Threads left idle"));
        assert!(message.contains("Q4 budget"));
        assert!(message.contains("Prepare launch"));
        assert!(
            !message.contains("budget awaiting approval"),
            "email source is off"
        );
        assert!(message.contains("Nightly CI"));
        assert!(message.contains("do not repeat"));
        assert!(message.contains(PROACTIVITY_NONE));
        assert!(message.contains("\"topic\":\"deadlines|replies|nextSteps|ideas\""));
        assert!(message.contains("Quote at most a short fragment"));
        assert!(!message.contains("api_key"));
        // With everything off, no data sections are offered.
        let mut quiet = settings.clone();
        quiet.topics.replies = false;
        quiet.topics.next_steps = false;
        quiet.topics.ideas = false;
        quiet.sources.chats = false;
        quiet.sources.memory = false;
        quiet.sources.automations = false;
        let message = check_message(&quiet, "Lead Bot", &input);
        assert!(!message.contains("Q4 budget"));
        assert!(!message.contains("Nightly CI"));
        assert!(!message.contains("Recent chat"));
    }

    #[test]
    fn board_due_respects_interval_and_quiet_backoff() {
        let (settings, roster) = enabled_roster();
        let now = local_ms(2026, 12, 28, 10, 0);
        let mut board = Board::default();
        assert_eq!(
            board.agents_due(&settings, &roster, now),
            ["lead", "second"],
            "first check runs"
        );
        board.mark_check("lead", now, false);
        board.mark_check("second", now, true);
        assert!(!board
            .agents_due(&settings, &roster, now + 60_000)
            .contains(&"lead".into()));
        assert!(!board
            .agents_due(&settings, &roster, now + 60_000)
            .contains(&"second".into()));
        // Three quiet rounds double the wait (30m base -> 60m after streak 3).
        for _ in 0..2 {
            board.mark_check("lead", board.agent("lead").unwrap().last_run_at, false);
        }
        assert_eq!(board.agent("lead").unwrap().quiet_streak, 3);
        let last = board.agent("lead").unwrap().last_run_at;
        assert!(!board.agent("lead").unwrap().due(last + 59 * 60_000));
        assert!(board.agent("lead").unwrap().due(last + 60 * 60_000));
        board.mark_check("lead", last + 60 * 60_000, true);
        assert_eq!(board.agent("lead").unwrap().quiet_streak, 0);
    }

    #[test]
    fn following_board_clears_by_agent_and_keys_round_trip_with_defaults() {
        let (mut settings, roster) = enabled_roster();
        settings.set_agent("third", true);
        let now = local_ms(2026, 12, 28, 10, 0);
        let mut board = Board::default();
        let a = admit(
            &settings,
            &roster,
            &mut board,
            "lead",
            &raw(Topic::Deadlines, "Lead task"),
            now,
        )
        .unwrap();
        let b = admit(
            &settings,
            &roster,
            &mut board,
            "second",
            &raw(Topic::Replies, "Second task"),
            now,
        )
        .unwrap();
        let c = admit(
            &settings,
            &roster,
            &mut board,
            "third",
            &raw(Topic::NextSteps, "Third task"),
            now,
        )
        .unwrap();
        board.complete(&a.id, now + 1);
        board.dismiss(&b.id, now + 2);
        assert!(board.pending.iter().any(|p| p.id == c.id));
        assert_eq!(board.history_for(Some("lead")).len(), 1);
        assert_eq!(
            board.history_for(Some("second"))[0].status,
            Status::Dismissed
        );
        assert_eq!(board.history_for(None).len(), 2);
        // Clearing pending only touches the chosen agent.
        assert_eq!(board.clear(Some("third"), true, false), 1);
        assert!(board.pending.is_empty());
        assert_eq!(board.clear(Some("lead"), false, true), 1);
        assert_eq!(board.history.len(), 1);
        assert_eq!(board.history_for(Some("second")).len(), 1);
        assert_eq!(board.clear(None, false, true), 1);
        assert!(board.history.is_empty());
        // Normalize drops malformed entries and duplicate keys.
        let mut dirty = Board {
            pending: vec![
                Proposal {
                    id: "p1".into(),
                    key: "k1".into(),
                    ..Default::default()
                },
                Proposal {
                    id: "p1".into(),
                    key: "k2".into(),
                    ..Default::default()
                },
                Proposal {
                    id: "p2".into(),
                    key: "k1".into(),
                    ..Default::default()
                },
                Proposal {
                    id: "p3".into(),
                    key: "k3".into(),
                    status: Status::Done,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        dirty.normalize();
        assert_eq!(dirty.pending.len(), 1);
        assert_eq!(dirty.pending[0].id, "p1");
    }

    #[test]
    fn settings_and_board_persist_with_serde_defaults_and_survive_corruption() {
        let dir = std::env::temp_dir().join(format!("nc-proactivity-{}", crate::bot::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("native.sqlite")).unwrap();
        // Absent settings read as the opt-in default.
        assert_eq!(load(&store), Settings::default());
        // Legacy partial JSON fills defaults instead of failing.
        store
            .save_setting(
                SETTING_KEY,
                &json!({"enabled": true, "topics": {"ideas": false}}).to_string(),
            )
            .unwrap();
        let loaded = load(&store);
        assert!(loaded.enabled);
        assert!(!loaded.topics.ideas && loaded.topics.deadlines && loaded.topics.replies);
        assert_eq!(loaded.notices.from, "09:00");
        assert_eq!(loaded.notices.level, NoticeLevel::Normal);
        // Round trip of every setting, including structured agent selection.
        let (mut settings, roster) = enabled_roster();
        settings.notices.level = NoticeLevel::Frequent;
        settings.notices.from = "08:30".into();
        settings.notices.to = "20:00".into();
        settings.topics.ideas = false;
        settings.sources.email = false;
        save(&store, &settings).unwrap();
        let loaded = load(&store);
        assert_eq!(loaded, settings);
        let mut normalized = loaded.clone();
        normalized.normalize(&roster);
        assert_eq!(normalized, settings);
        // Corrupt settings fall back to defaults rather than making the app unusable.
        store.save_setting(SETTING_KEY, "not json").unwrap();
        assert_eq!(load(&store), Settings::default());
        // Board round trip, valid JSON, and corruption fallback.
        let mut board = Board::default();
        admit(
            &settings,
            &roster,
            &mut board,
            "lead",
            &raw(Topic::Deadlines, "Ship it?"),
            100,
        )
        .unwrap();
        save_board(&store, &board).unwrap();
        let text = store.setting(BOARD_KEY).unwrap().unwrap();
        let reloaded: Board = serde_json::from_str(&text).unwrap();
        assert_eq!(reloaded, board);
        assert_eq!(load_board(&store), board);
        store.save_setting(BOARD_KEY, "[]").unwrap();
        assert!(load_board(&store).pending.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_all_round_trips_settings_and_board() {
        let dir = std::env::temp_dir().join(format!("nc-proactivity-{}", crate::bot::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("native.sqlite")).unwrap();
        let (mut settings, roster) = enabled_roster();
        settings.notices.level = NoticeLevel::Frequent;
        let mut board = Board::default();
        admit(
            &settings,
            &roster,
            &mut board,
            "lead",
            &raw(Topic::Deadlines, "Ship it?"),
            100,
        )
        .unwrap();
        save_all(&store, &settings, &board).unwrap();
        assert_eq!(load(&store), settings);
        assert_eq!(load_board(&store), board);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn full_proposal_flow_from_model_reply_to_delivery_and_history() {
        let (settings, roster) = enabled_roster();
        let now = local_ms(2026, 12, 28, 10, 0);
        let reply = format!(
            "{}",
            json!([
                {"topic":"deadlines","title":"Budget due at 15:00 — want a draft?","detail":"The Q4 budget note says 15:00 today.","source":"Note: Q4 budget"},
                {"topic":"ideas","title":"Try a changelog section","detail":"Save for the next release."},
                {"topic":"ideas","title":"Automate release notes"}
            ])
        );
        let raws = parse_output(&reply);
        assert_eq!(raws.len(), 3);
        let mut board = Board::default();
        let admitted = plan(
            &settings,
            &roster,
            &mut board,
            &[("lead".into(), raws)],
            now,
        );
        assert_eq!(admitted.len(), 3);
        let delivered = board.mark_delivered(&settings, &roster, now);
        assert_eq!(delivered.len(), 1);
        assert_eq!(delivered[0].topic, Topic::Deadlines);
        assert!(delivered[0].message().contains("Budget due at 15:00"));
        assert_eq!(board.pending.len(), 3);
        assert_eq!(board.pending.iter().filter(|p| !p.notified).count(), 2);
        // The user handles the deadline: it moves to history as done.
        let done = board.complete(&delivered[0].id, now + 60_000).unwrap();
        assert_eq!(done.status, Status::Done);
        assert_eq!(board.pending.len(), 2);
        assert_eq!(board.history.len(), 1);
    }

    #[test]
    fn app_action_contract_accepts_proactivity_payloads_and_rejects_misuse() {
        use crate::bot::api::validate;
        assert!(validate("proactivity.list", &json!({})).is_ok());
        assert!(validate("proactivity.list", &json!({"extra": true})).is_err());
        assert!(validate(
            "proactivity.propose",
            &json!({
                "topic": "deadlines",
                "title": "Pay the invoice",
                "detail": "Due at 15:00",
                "source": "Note: Q4",
                "agent": "bot-a",
                "session": 7
            })
        )
        .is_ok());
        assert!(validate(
            "proactivity.propose",
            &json!({"topic": "deadlines", "title": "Pay", "extra": true})
        )
        .is_err());
        assert!(validate("proactivity.propose", &json!({"topic": 4, "title": "Pay"})).is_err());
        assert!(validate(
            "proactivity.propose",
            &json!({"topic": "deadlines", "title": "Pay", "session": "abc"})
        )
        .is_err());
        assert!(validate(
            "proactivity.propose",
            &json!({"topic": "deadlines", "title": "   "})
        )
        .is_err());
        assert!(validate(
            "proactivity.propose",
            &json!({"topic": "deadlines", "title": "Pay"})
        )
        .is_ok());
        assert!(validate("proactivity.complete", &json!({"id": ""})).is_err());
        assert!(validate("proactivity.complete", &json!({})).is_err());
        assert!(validate("proactivity.complete", &json!({"id": "   "})).is_err());
        assert!(validate("proactivity.dismiss", &json!({})).is_err());
        assert!(validate("proactivity.dismiss", &json!({"id": "followup-1"})).is_ok());
        assert!(validate(
            "proactivity.clear",
            &json!({"agent": "bot-a", "pending": true, "history": false})
        )
        .is_ok());
        assert!(validate("proactivity.clear", &json!({"pending": "yes"})).is_err());
        assert!(validate("proactivity.clear", &json!({})).is_err());
        assert!(validate("proactivity.clear", &json!({"agent": "bot-a"})).is_err());
        assert!(validate("proactivity.clear", &json!({"history": true})).is_ok());
        assert!(raw_from_value(&json!({"topic": "bogus", "title": "x"})).is_err());
        assert!(raw_from_value(&json!({"topic": "ideas", "title": "  "})).is_err());
        assert!(
            raw_from_value(&json!({"topic": "ideas", "title": "Ok", "session": "1; DROP"}))
                .is_err()
        );
        assert!(
            raw_from_value(&json!({"topic": "ideas", "title": "Ok", "sessionId": "abc"})).is_err()
        );
        let no_session = raw_from_value(&json!({"topic": "ideas", "title": "Ok", "session": null}))
            .expect("null session is allowed");
        assert_eq!(no_session.session, None);
        let raw = raw_from_value(&json!({"topic": "next_steps", "title": "Plan", "sessionId": 3}))
            .unwrap();
        assert_eq!(raw.topic, "nextSteps");
        assert_eq!(raw.session, Some(3));
    }

    #[test]
    fn roster_and_template_data_without_proactivity_keys_still_loads() {
        // Older rosters predate the global Proactivity setting: the roster and
        // its template export/import keep the same shape, and the absent
        // setting reads as the explicit opt-in default.
        let mut old = mk_roster(&[("legacy", false)]);
        old.bots[0].name = "Legacy".into();
        let text = serde_json::to_string(&old).unwrap();
        assert!(!text.contains("proactivityBoard"));
        let loaded: Roster = serde_json::from_str(&text).unwrap();
        assert_eq!(loaded.bots.len(), 1);
        let mut settings: Settings = serde_json::from_str("{}").unwrap();
        settings.normalize(&loaded);
        assert!(!settings.enabled);
        assert!(settings.agents(&loaded).is_empty());
        settings.set_lead("legacy");
        settings.normalize(&loaded);
        assert_eq!(settings.agents(&loaded), ["legacy"]);
    }
}
