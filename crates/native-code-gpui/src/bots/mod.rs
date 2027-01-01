//! Bot workspaces: one runtime per identity, shared by the rail, title tabs,
//! overview, settings and floating windows.
pub(crate) mod avatar;
mod budgets;
pub(crate) mod cards;
mod categories;
mod changes;
mod color_picker;
pub(crate) use creator::CreatorTab;
mod creator;
mod dashboard;
mod delegation;
mod external;
mod files;
mod filters;
mod floating;
mod host;
mod html;
mod look;
mod machine;
mod memory_ui;
mod mobile;
mod needs_you;
pub(crate) use needs_you::BotCards;
#[cfg(test)]
mod creator_tests;
mod notifications;
mod overview;
mod panel_stack;
mod panels;
mod proactive;
mod proactivity;
mod profile;
mod rooms;
mod scheduler;
mod search;
mod skills;
mod template;
#[cfg(test)]
mod tests;
mod thread_ui;
mod threads;
mod work;
mod workplace;
use crate::{
    conversation::{BotSubmitted, BranchCreated, Conversation, SessionChanged},
    input::{self, Input},
    popover::{Anchor, AnchorSlot, Menu, MenuEvent, menu_popover, popover},
    runtime::{Database, locked},
    shell::Shell,
    theme::*,
};
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, Focusable, MouseButton, Role, SharedString,
    Subscription, WeakEntity, Window, div, prelude::*, px, rgb,
};
use native_code_core::{
    agent::{AccessMode, Settings},
    bot::{
        self, Bot, MAIN_THREAD, Message, Roster,
        files::AgentFiles,
        habits::{self, Habit},
        threads::{chat_key, split_key, stored_thread},
    },
    provider::Kind,
    store::Session,
    usage_ledger::{BudgetOverview, BudgetTarget},
};
use panels::{OpenPicker, OverviewTab, PanelView, Route, SettingsSection};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    time::Duration,
};
pub(crate) struct Changed;
pub(crate) struct TabOpened(pub String);
pub(crate) struct ShowDetails(pub String);
/// The sidebar's search/filter hid every Bot; clear it from the empty state.
pub(crate) struct ClearSearch;
/// A finished turn that started in Telegram, ready for the shell to send.
#[derive(Clone, Debug)]
pub(crate) struct TelegramOutbound(pub native_code_core::telegram::TelegramReply);
pub(crate) use notifications::{
    NotificationChanged, NotificationFinished, NotificationPosted, ProactivityChanged,
    ProactivityPosted,
};
pub(crate) use proactivity::ProactivityAction;
// Re-exported so the theme's presentation tests can assert Bot chrome
// parity without widening the module itself.
#[cfg(test)]
pub(crate) use floating::{status_fill, status_ink};
#[derive(Clone, PartialEq)]
pub(crate) struct OverviewChrome {
    active: Option<String>,
    tab: OverviewTab,
    routed: bool,
    counts: (usize, usize, usize, usize),
}
struct RunningHabit {
    bot: String,
    habit: String,
    view: Entity<Conversation>,
    started: u64,
    launched: u64,
    failure: Option<String>,
    waiting_since: Option<u64>,
    cards: Vec<serde_json::Value>,
    mailbox: Vec<String>,
    /// Its task, until the conversation is open and takes it.
    opening: Option<Message>,
}
pub(crate) struct Bots {
    parent_window: Option<gpui::AnyWindowHandle>,
    owner: WeakEntity<Shell>,
    store: Database,
    root: PathBuf,
    prefs: crate::settings::Preferences,
    pub(crate) roster: Roster,
    pub(crate) budget_overview: BudgetOverview,
    pub(crate) budget_error: Option<String>,
    /// Usage-ledger epoch last read or requested, to refresh budgets after a
    /// turn records its spend.
    pub(crate) budget_spend_epoch: u64,
    pub(crate) active: Option<String>,
    chats: HashMap<String, Entity<Conversation>>,
    browser_service: native_code_core::browser::BrowserService,
    browser_view: Option<Entity<crate::browser::BrowserView>>,
    bridge: Option<bot::bridge::Server>,
    observations: Vec<Subscription>,
    _bridge_task: Option<gpui::Task<()>>,
    _clock: Option<gpui::Task<()>>,
    writes: Option<gpui::Task<()>>,
    loading_chats: HashSet<String>,
    work: work::Cache,
    pub(crate) error: Option<String>,
    notice_region: AnchorSlot,
    pub(crate) details: Entity<overview::Overview>,
    original_chrome: bool,
    overview_tab: OverviewTab,
    /// When the Overview tab last appeared for a Bot, so its graph draws in.
    dashboard_shown: Option<(String, std::time::Instant)>,
    /// Each Bot's contributions as last loaded, and those loading now.
    contributions: HashMap<String, dashboard::Loaded>,
    contributions_loading: HashSet<String>,
    overview_reveal: Option<crate::project_tabs::TabReveal<OverviewTab>>,
    route: Option<Route>,
    /// Each Bot's details-panel tab and open page, restored when it is
    /// opened again.
    panel_views: HashMap<String, PanelView>,
    /// Drops a restored session page once it proves archived or deleted;
    /// explicit navigation cancels it.
    panel_check: Option<gpui::Task<()>>,
    settings: Option<SettingsSection>,
    settings_focus: gpui::FocusHandle,
    fields: HashMap<String, Entity<Input>>,
    memory_edit: Option<String>,
    memory_adding: bool,
    memory_pending: HashSet<String>,
    memory_tab: memory_ui::MemoryTab,
    memory_history: Vec<bot::memory::Revision>,
    memory_history_total: usize,
    memory_history_loading: bool,
    memory_reverting: HashSet<String>,
    field_blurs: HashSet<gpui::EntityId>,
    file_versions: HashMap<String, (String, String)>,
    saving_files: HashSet<String>,
    file_load_revision: u64,
    files: Option<AgentFiles>,
    habits: Vec<Habit>,
    habit_ui: scheduler::HabitUi,
    picker: Option<OpenPicker>,
    settings_anchor: AnchorSlot,
    /// The header's chat switcher.
    thread_anchor: AnchorSlot,
    /// The header's Workers & background jobs popover.
    workers_anchor: AnchorSlot,
    model_anchor: AnchorSlot,
    subsession_model_anchor: AnchorSlot,
    subsession_effort_anchor: AnchorSlot,
    fallback_model_anchor: AnchorSlot,
    fallback_effort_anchor: AnchorSlot,
    projects_anchor: AnchorSlot,
    access_anchor: AnchorSlot,
    menu: Option<(String, Entity<Menu>, Vec<Subscription>)>,
    menu_anchor: Anchor,
    /// The open Bot profile popover: the Bot it belongs to, its editor and
    /// the subscriptions that apply its edits to the roster.
    profile: Option<(String, Entity<profile::ProfileEditor>, Vec<Subscription>)>,
    profile_restore: Option<gpui::FocusHandle>,
    profile_anchor: Anchor,
    /// Installed skills library snapshot (metadata + definitions) shown in the
    /// Bot profile/settings and refreshed after install/import actions.
    skill_library: Vec<native_code_core::skills::library::InstalledSkill>,
    skill_library_error: Option<String>,
    /// Detailed preview of a Bot template import waiting for confirmation.
    template_import: Option<template::TemplateImport>,
    /// Open "Describe your Bot" / "Team packs" creation flow.
    creator: Option<creator::Creator>,
    documents: HashMap<String, Entity<crate::transcript::TranscriptView>>,
    html_documents: HashMap<String, Entity<html::Html>>,
    /// Native visuals the Bot published in its chat, opened as documents.
    visual_documents: HashMap<String, Entity<crate::visuals::VisualView>>,
    project_changes: changes::ProjectChanges,
    review: Option<Entity<crate::review::ReviewPane>>,
    rail_ids: Vec<String>,
    running: HashMap<i64, RunningHabit>,
    active_run: Option<i64>,
    completion_work: HashSet<(String, u64)>,
    /// The open background dialog, centred in the window it opened in.
    background: Option<(
        Entity<crate::project_settings::BackgroundDialog>,
        Subscription,
        gpui::Point<gpui::Pixels>,
    )>,
    backgrounds: HashMap<String, Entity<crate::project_background::ProjectBackground>>,
    drag: Option<(String, gpui::Point<gpui::Pixels>, Option<String>)>,
    rail_bounds: HashMap<String, AnchorSlot>,
    category_bounds: HashMap<String, AnchorSlot>,
    skip_click: bool,
    floating: Vec<gpui::AnyWindowHandle>,
    scheduling: bool,
    persisted_messages: HashSet<String>,
    failed_reports: HashSet<String>,
    inflight: HashMap<String, Message>,
    card_refresh: HashMap<String, u64>,
    /// When each proactive source last had a message, per Bot.
    announced: HashMap<String, u64>,
    /// Product Proactivity: global policy and the pending/history board.
    pub(crate) proactivity: native_code_core::proactivity::Settings,
    pub(crate) proactivity_board: native_code_core::proactivity::Board,
    /// Bumped when a stored chat's card changes, so "Needs you" reads it again.
    pub(crate) cards_revision: u64,
    session_filters: filters::Filters,
    session_filter_anchor: AnchorSlot,
    app_results: HashMap<(i64, String), (String, Result<serde_json::Value, String>)>,
    app_pending: HashSet<(i64, String)>,
    /// Prevents re-entrant card synchronization while patching a transcript.
    delegation_sync: HashSet<String>,
    /// Prevents a synchronous conversation notification from re-entering its
    /// own dispatch loop while a card or pending report is being patched.
    dispatch_guard: HashSet<String>,
    /// Seen-row boundaries captured for Bots whose chat was not loaded yet;
    /// applied once the conversation exists so the NEW divider survives.
    pending_unread: HashMap<String, usize>,
    /// Room currently shown in the main pane, if any.
    pub(crate) active_room: Option<String>,
    /// Cached transcript rows of the active room.
    room_rows: Option<(String, Vec<native_code_core::transcript::Row>)>,
    /// Room whose transcript rows are being loaded off the UI thread.
    room_loading: Option<String>,
    /// Room whose hidden session is being created off the UI thread.
    room_creating: Option<String>,
    /// One serial row-write queue per room session.
    room_writers: crate::runtime::RowWriters,
    room_composer: Entity<Input>,
    /// Whether a room message prefers steering busy members when allowed.
    room_steer: bool,
    room_scroll: gpui::ScrollHandle,
    settings_scroll: gpui::ScrollHandle,
    /// The next General settings page scrolls to where the Bot works.
    settings_to_workplace: bool,
    room_editor: Option<rooms::RoomEditor>,
    room_delete: Option<String>,
    room_error: Option<String>,
}
impl EventEmitter<Changed> for Bots {}
impl EventEmitter<TabOpened> for Bots {}
impl EventEmitter<ShowDetails> for Bots {}
impl EventEmitter<ClearSearch> for Bots {}
impl EventEmitter<TelegramOutbound> for Bots {}
impl Bots {
    pub(crate) fn resource_sessions(
        &self,
        cx: &App,
    ) -> Vec<(i64, crate::resource_pressure::SessionInfo)> {
        self.chats
            .values()
            .chain(self.running.values().map(|r| &r.view))
            .map(|v| {
                let s = &v.read(cx).summary;
                (
                    s.id,
                    crate::resource_pressure::SessionInfo {
                        title: s.title.clone().into(),
                        provider: s.provider.clone(),
                    },
                )
            })
            .collect()
    }
    pub(crate) fn stop_session(&mut self, id: i64, cx: &mut Context<Self>) {
        if let Some(view) = self
            .chats
            .values()
            .chain(self.running.values().map(|r| &r.view))
            .find(|v| v.read(cx).summary.id == id)
        {
            view.update(cx, |v, cx| v.stop_if_busy(cx));
        }
    }
    pub(crate) fn bind_window(&mut self, window: &Window) {
        self.parent_window = Some(window.window_handle());
    }
    /// Screenshots' fixture: Bots that only exist in a throwaway dev database.
    #[cfg(debug_assertions)]
    pub(crate) fn seed_fixture(&mut self, cx: &mut Context<Self>) {
        for name in ["Atlas", "Marea", "Nube"] {
            if !self.roster.bots.iter().any(|bot| bot.name == name) {
                let id = self.roster.create(Vec::new()).id.clone();
                if let Some(bot) = self.roster.get_mut(&id) {
                    bot.name = name.to_owned();
                }
            }
        }
        for (name, prompt, reply, working) in [
            (
                "Atlas",
                "Resume el estado del dock y dime qué falta para cerrar la sesión.",
                "Estoy revisando los hilos activos y la conversación del Bot. En cuanto termine el turno te dejo el resumen con los cambios y las capturas.",
                true,
            ),
            (
                "Marea",
                "¿Cómo va la release?",
                "La release está **lista para revisar**:\n\n- Los checks han pasado\n- Falta la firma del instalador\n\n```sh\nnpm run check:fast\n```\n\n¿Quieres que prepare las notas?",
                false,
            ),
        ] {
            self.seed_fixture_chat(name, prompt, reply, working, cx);
        }
        self.save(cx);
        self.changed(cx);
    }
    /// One fixture Bot with an unread answer, mid-turn for a while if `working`.
    #[cfg(debug_assertions)]
    fn seed_fixture_chat(
        &mut self,
        name: &str,
        prompt: &str,
        reply: &str,
        working: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(bot) = self.roster.bots.iter().find(|bot| bot.name == name) else {
            return;
        };
        let (id, session) = (bot.id.clone(), bot.session_id);
        if session.is_none() {
            let home = std::env::var("HOME")
                .or_else(|_| std::env::var("USERPROFILE"))
                .unwrap_or_else(|_| ".".into());
            let created = locked(&self.store).and_then(|mut db| {
                let summary = db.create("codex", &home)?;
                db.title(summary.id, name)?;
                let mut transcript = native_code_core::transcript::Transcript::default();
                let sent = transcript.begin("user");
                transcript.append(prompt);
                transcript.begin("assistant");
                transcript.append(reply);
                if let Some(row) = transcript.rows.get_mut(sent) {
                    row.sent_at = Some(native_code_core::time::now_ms().saturating_sub(18_000));
                }
                db.write_rows(summary.id, 0, &transcript.rows)?;
                Ok::<_, String>(summary.id)
            });
            let Ok(session) = created else {
                return;
            };
            if let Some(bot) = self.roster.get_mut(&id) {
                bot.session_id = Some(session);
            }
            if !self.roster.hidden_sessions.contains(&session) {
                self.roster.hidden_sessions.push(session);
            }
        }
        if let Some(bot) = self.roster.get_mut(&id) {
            // The answer stays unread across runs, until its chat opens.
            bot.seen_rows = 1;
        }
        self.ensure_chat(&id, cx);
        if !working {
            return;
        }
        cx.spawn(async move |this, cx| {
            // Mid-reply first, then done: the chat needs a moment to load.
            for (wait, busy) in [(600, true), (20_000, false)] {
                cx.background_executor()
                    .timer(Duration::from_millis(wait))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(chat) = this.chats.get(&id).cloned() {
                        chat.update(cx, |chat, cx| {
                            chat.busy = busy;
                            cx.notify();
                        });
                        this.changed(cx);
                    }
                });
            }
        })
        .detach();
    }
    pub(crate) fn hide_html(&self, cx: &App) {
        for view in self.html_documents.values() {
            view.read(cx).hide();
        }
    }
    /// Persists a capability override for one Bot and refreshes its chat's Bot
    /// context so the next turn resolves the new capability.
    pub(crate) fn set_bot_capability(
        &mut self,
        bot_id: &str,
        capability: native_code_core::capabilities::Capability,
        value: native_code_core::capabilities::CapabilityOverride,
        cx: &mut Context<Self>,
    ) {
        if let Some(bot) = self.roster.get_mut(bot_id) {
            bot.capabilities.set(capability, value);
        }
        self.configure_chat(bot_id, cx);
        self.save(cx);
        self.changed(cx);
    }
    pub(crate) fn sidebar_preferences(
        &mut self,
        id: &str,
        show: bool,
        folders: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(m) = self.roster.get_mut(id) {
            m.show_started_sessions_in_sidebar = show;
            m.use_sidebar_folders = folders;
        }
        let sessions = self
            .roster
            .get(id)
            .map(|m| m.launches.iter().map(|l| l.session_id).collect::<Vec<_>>())
            .unwrap_or_default();
        for session in sessions {
            self.group_launch(id, session, cx);
        }
        self.configure_chat(id, cx);
        self.save(cx);
    }
    pub(crate) fn new(
        store: Database,
        owner: WeakEntity<Shell>,
        prefs: crate::settings::Preferences,
        active: Option<String>,
        browser_service: native_code_core::browser::BrowserService,
        notice_region: AnchorSlot,
        cx: &mut Context<Self>,
    ) -> Self {
        let (proactivity, proactivity_board) = match locked(&store) {
            Ok(db) => (
                native_code_core::proactivity::load(&db),
                native_code_core::proactivity::load_board(&db),
            ),
            Err(_) => Default::default(),
        };
        let (roster, root, roster_error) = match locked(&store) {
            Ok(db) => match Roster::load(&db) {
                Ok(roster) => (roster, bot::root(&db), None),
                Err(error) => (Roster::default(), bot::root(&db), Some(error)),
            },
            Err(error) => (
                Roster::default(),
                std::env::temp_dir().join(bot::new_id()),
                Some(error),
            ),
        };
        let (bridge, rx) = if cx.is_test() {
            (None, None)
        } else {
            match bot::bridge::Server::start() {
                Ok((server, rx)) => (Some(server), Some(rx)),
                Err(_) => (None, None),
            }
        };
        let skills_root = locked(&store).ok().and_then(|db| {
            db.data_dir()
                .map(native_code_core::skills::library::root_for_data)
        });
        let (skill_library, skill_library_error) = match skills_root {
            Some(root) => match native_code_core::skills::library::list(&root) {
                Ok(items) => (items, None),
                Err(error) => (Vec::new(), Some(error)),
            },
            None => (Vec::new(), None),
        };
        let persisted_messages = roster
            .bots
            .iter()
            .flat_map(|m| m.outbox.iter().map(|q| q.id.clone()))
            .collect();
        let budget_bots: Vec<(String, String)> = roster
            .bots
            .iter()
            .map(|m| (m.id.clone(), m.label()))
            .collect();
        let budget_overview = locked(&store)
            .ok()
            .and_then(|db| {
                let now = native_code_core::time::now_ms().min(i64::MAX as u64) as i64;
                db.usage_budget_overview(&budget_bots, now).ok()
            })
            .unwrap_or_default();
        crate::runtime::publish_budget_overview(&store, &budget_overview);
        let session_filters = locked(&store)
            .ok()
            .and_then(|s| s.setting("bot-session-filters").ok().flatten())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let manager = cx.entity();
        let details = cx.new(|cx| overview::Overview::new(manager, cx));
        let room_composer = cx.new(|cx| {
            let mut input = Input::session_composer(cx);
            input.set_placeholder("Message room — @name to direct a message", cx);
            input
        });
        let mut this = Self {
            parent_window: None,
            owner,
            room_writers: crate::runtime::RowWriters::new(store.clone()),
            store,
            root,
            prefs,
            roster,
            budget_overview,
            budget_error: None,
            budget_spend_epoch: crate::runtime::usage_epoch(),
            active: None,
            chats: HashMap::new(),
            browser_service,
            browser_view: None,
            bridge,
            observations: Vec::new(),
            _bridge_task: None,
            _clock: None,
            writes: None,
            loading_chats: HashSet::new(),
            work: work::Cache::default(),
            error: roster_error,
            notice_region,
            details,
            original_chrome: false,
            overview_tab: OverviewTab::Overview,
            dashboard_shown: None,
            contributions: HashMap::new(),
            contributions_loading: HashSet::new(),
            overview_reveal: None,
            route: None,
            panel_views: HashMap::new(),
            panel_check: None,
            settings: None,
            settings_focus: cx.focus_handle(),
            fields: HashMap::new(),
            memory_edit: None,
            memory_adding: false,
            memory_pending: HashSet::new(),
            memory_tab: memory_ui::MemoryTab::Facts,
            memory_history: Vec::new(),
            memory_history_total: 0,
            memory_history_loading: false,
            memory_reverting: HashSet::new(),
            field_blurs: HashSet::new(),
            file_versions: HashMap::new(),
            saving_files: HashSet::new(),
            file_load_revision: 0,
            files: None,
            habits: Vec::new(),
            habit_ui: scheduler::HabitUi::default(),
            picker: None,
            settings_anchor: AnchorSlot::default(),
            thread_anchor: AnchorSlot::default(),
            workers_anchor: AnchorSlot::default(),
            model_anchor: AnchorSlot::default(),
            subsession_model_anchor: AnchorSlot::default(),
            subsession_effort_anchor: AnchorSlot::default(),
            fallback_model_anchor: AnchorSlot::default(),
            fallback_effort_anchor: AnchorSlot::default(),
            projects_anchor: AnchorSlot::default(),
            access_anchor: AnchorSlot::default(),
            menu: None,
            menu_anchor: Anchor::Point(gpui::Point::default()),
            profile: None,
            profile_restore: None,
            profile_anchor: Anchor::Point(gpui::Point::default()),
            skill_library,
            skill_library_error,
            template_import: None,
            creator: None,
            documents: HashMap::new(),
            html_documents: HashMap::new(),
            visual_documents: HashMap::new(),
            project_changes: Default::default(),
            review: None,
            rail_ids: Vec::new(),
            running: HashMap::new(),
            active_run: None,
            completion_work: HashSet::new(),
            background: None,
            backgrounds: HashMap::new(),
            drag: None,
            rail_bounds: HashMap::new(),
            category_bounds: HashMap::new(),
            skip_click: false,
            floating: Vec::new(),
            scheduling: false,
            persisted_messages,
            failed_reports: HashSet::new(),
            inflight: HashMap::new(),
            card_refresh: HashMap::new(),
            announced: HashMap::new(),
            proactivity,
            proactivity_board,
            cards_revision: 0,
            session_filters,
            session_filter_anchor: AnchorSlot::default(),
            app_results: HashMap::new(),
            app_pending: HashSet::new(),
            delegation_sync: HashSet::new(),
            dispatch_guard: HashSet::new(),
            pending_unread: HashMap::new(),
            active_room: None,
            room_rows: None,
            room_loading: None,
            room_creating: None,
            room_composer: room_composer.clone(),
            room_steer: true,
            room_scroll: gpui::ScrollHandle::new(),
            settings_scroll: gpui::ScrollHandle::new(),
            settings_to_workplace: false,
            room_editor: None,
            room_delete: None,
            room_error: None,
        };
        this.observations
            .push(cx.subscribe(&room_composer, |_, _, _: &input::Changed, cx| cx.notify()));
        this.observations.push(
            cx.subscribe(&room_composer, |this, _, _: &input::Submitted, cx| {
                this.submit_room_message(cx)
            }),
        );
        let desktops = crate::desktop_view::get(cx);
        this.observations
            .push(cx.observe(&desktops, |_, _, cx| cx.notify()));
        this.follow_machines(cx);
        if let Some(rx) = rx {
            this._bridge_task = Some(cx.spawn(async move |this, cx| {
                while let Ok(call) = rx.recv().await {
                    if this
                        .update_in(cx, |this, window, cx| this.app_call(call, window, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            }));
        }
        this._clock = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(10))
                    .await;
                if this
                    .update_in(cx, |this, window, cx| this.tick(window, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
        if this.prefs.bots
            && let Some(id) =
                active.filter(|id| this.roster.get(id).is_some_and(|bot| !bot.archived))
        {
            this.active = Some(id.clone());
            this.ensure_chat(&id, cx);
            this.reload_files(&id, cx);
        }
        // Profiling without clicking: `NATIVE_CODE_PERF_BOT=1` opens a Bot
        // chat at launch so a replay exercises the Bot transcript.
        #[cfg(debug_assertions)]
        if std::env::var_os("NATIVE_CODE_PERF_BOT").is_some() && this.active.is_none() {
            let existing = this
                .roster
                .bots
                .iter()
                .find(|bot| !bot.archived)
                .map(|bot| bot.id.clone());
            let id = existing.unwrap_or_else(|| this.roster.create(Vec::new()).id.clone());
            this.active = Some(id.clone());
            this.ensure_chat(&id, cx);
            this.reload_files(&id, cx);
        }
        this
    }
    #[cfg(test)]
    pub(crate) fn rail_ids_for_test(&self) -> Vec<String> {
        self.rail_ids.clone()
    }
    pub(crate) fn is_bot_session(&self, id: i64) -> bool {
        self.roster.hidden_sessions.contains(&id)
            || self.roster.of_session(id).is_some()
            || self
                .roster
                .groups
                .iter()
                .any(|group| group.session_id == Some(id))
            || self
                .roster
                .bots
                .iter()
                .any(|m| m.habit_sessions.contains(&id))
    }
    /// Whether the Bots surface owns the main pane: a Bot chat or a room.
    pub(crate) fn showing_view(&self) -> bool {
        self.active_room.is_some() || self.active.is_some()
    }
    /// Every session hidden from the project/thread lists, computed in one
    /// roster pass. Callers filtering many ids must not re-walk the roster per
    /// session.
    pub(crate) fn hidden_sessions(&self) -> HashSet<i64> {
        let mut hidden: HashSet<i64> = self.roster.hidden_sessions.iter().copied().collect();
        for bot in &self.roster.bots {
            hidden.extend(bot.thread_sessions());
            hidden.extend(bot.habit_sessions.iter().copied());
            if !bot.show_started_sessions_in_sidebar {
                hidden.extend(bot.launches.iter().map(|launch| launch.session_id));
            }
        }
        hidden.extend(
            self.roster
                .groups
                .iter()
                .filter_map(|group| group.session_id),
        );
        hidden
    }
    pub(crate) fn hidden_session(&self, id: i64) -> bool {
        self.is_bot_session(id)
            || self.roster.bots.iter().any(|m| {
                !m.show_started_sessions_in_sidebar && m.launches.iter().any(|l| l.session_id == id)
            })
    }
    /// Every session that belongs to a Bot: its own chat, its habit runs and
    /// the sessions it launched. Bot work never counts as a plain working
    /// thread in the dock or the sidebar's activity card; the Bot's own state
    /// carries it, so a busy Bot reads "1 Bot working", never "1 thread".
    pub(crate) fn owns_session(&self, id: i64) -> bool {
        self.is_bot_session(id)
            || self
                .roster
                .bots
                .iter()
                .any(|m| m.launches.iter().any(|l| l.session_id == id))
    }
    pub(crate) fn set_preferences(
        &mut self,
        prefs: crate::settings::Preferences,
        cx: &mut Context<Self>,
    ) {
        let was = self.prefs.bots;
        let changed = self.prefs != prefs;
        self.prefs = prefs;
        if was && !self.prefs.bots {
            self.active = None;
        }
        if changed {
            let prefs = self.prefs.clone();
            for chat in self.chats.values() {
                chat.update(cx, |chat, cx| {
                    chat.transcript.update(cx, |transcript, cx| {
                        transcript.apply_preferences(&prefs, cx)
                    })
                });
            }
        }
        cx.notify();
    }
    pub(crate) fn set_original_chrome(&mut self, original: bool, cx: &mut Context<Self>) {
        if self.original_chrome == original {
            return;
        }
        self.original_chrome = original;
        self.details
            .update(cx, |view, cx| view.set_original_chrome(original, cx));
        cx.notify();
    }
    /// The session the details panel shows as a page, if any.
    pub(crate) fn routed_session(&self) -> Option<i64> {
        match self.route {
            Some(Route::Session(id)) => Some(id),
            _ => None,
        }
    }
    pub(crate) fn overview_chrome(&self) -> OverviewChrome {
        let counts = self.current().map_or((0, 0, 0, 0), |bot| {
            (
                bot.launches.len(),
                bot.documents.len(),
                self.habits.len(),
                self.project_changes.count(&bot.id),
            )
        });
        OverviewChrome {
            active: self.active.clone(),
            tab: self.overview_tab,
            routed: self.route.is_some(),
            counts,
        }
    }
    fn show_overview(&self, cx: &mut Context<Self>) {
        if let Some(id) = self.active.clone() {
            cx.emit(ShowDetails(id));
        }
    }
    /// TitleBar.tsx's BotTitle, used by the original full-width Bot view.
    pub(crate) fn original_title(&self, inset: f32, cx: &App) -> AnyElement {
        let Some(bot) = self.current() else {
            return div().flex_1().min_w_0().into_any_element();
        };
        let state = self
            .selected_chat(&bot.id)
            .map(|chat| chat.read(cx).bot_state())
            .unwrap_or("idle");
        let status = match state {
            "thinking" => "Thinking",
            "working" => "Working",
            "waiting" => "Waiting",
            "blocked" => "Blocked",
            "done" => "Done",
            _ => "Idle",
        };
        div()
            .id("original-bot-title")
            .debug_selector(|| "original-bot-title".into())
            .flex_1()
            .min_w_0()
            .h_full()
            .pl(px(inset))
            .pr_4()
            .flex()
            .items_center()
            .gap_2()
            .child(avatar::avatar(
                &bot.mascot,
                bot.color,
                state,
                16.,
                state == "idle",
            ))
            .child(
                div()
                    .debug_selector(|| "original-bot-name".into())
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(content(1.))
                    .child(bot.label()),
            )
            .child(
                div()
                    .debug_selector(|| "original-bot-status".into())
                    .flex_shrink_0()
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::NORMAL)
                    .text_color(floating::status_ink(state, 0.45))
                    .child(status),
            )
            .into_any_element()
    }
    pub(crate) fn open_current_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.active.clone() else {
            return;
        };
        self.settings = Some(SettingsSection::General);
        window.focus(&self.settings_focus, cx);
        self.reload_files(&id, cx);
        cx.notify();
    }
    pub(crate) fn current(&self) -> Option<&Bot> {
        self.active.as_deref().and_then(|id| self.roster.get(id))
    }
    /// Whether the integrated browser capability is on for this Bot (thread
    /// override of its own chat → Bot override → global).
    pub(crate) fn browser_enabled_for(&self, bot: &Bot) -> bool {
        locked(&self.store)
            .map(|store| store.resolve_bot_capabilities(bot).browser)
            .unwrap_or_else(|_| {
                native_code_core::capabilities::resolve(
                    native_code_core::capabilities::global(),
                    Default::default(),
                    Some(bot.capabilities),
                )
                .browser
            })
    }
    pub(crate) fn chat(&self) -> Option<Entity<Conversation>> {
        self.active.as_deref().and_then(|id| self.selected_chat(id))
    }
    /// A Bot's chat when it is open, without opening it.
    pub(crate) fn open_chat(&self, id: &str) -> Option<Entity<Conversation>> {
        self.chats.get(id).cloned()
    }
    /// A Bot's chat for a paired phone, opening it in the background when
    /// it is not open yet.
    pub(crate) fn mobile_chat(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Conversation>> {
        // Paired phones know one chat per Bot: its main thread.
        self.ensure_chat(id, cx);
        self.chats.get(id).cloned()
    }
    /// A Bot's chat for a split pane, loading it when it is not open yet.
    pub(crate) fn pane_chat(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Conversation>> {
        let key = self.selected_key(id);
        self.ensure_chat(&key, cx);
        self.chats.get(&key).cloned()
    }
    /// A phone's message to a Bot, queued as one typed in its chat.
    pub(crate) fn mobile_send(
        &mut self,
        id: &str,
        text: String,
        attachments: Vec<String>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let bot = split_key(id).0;
        if self.roster.get(bot).is_none() {
            return Err("Bot is no longer available".into());
        }
        if let Some(block) = self.budget_block_for(Some(bot)) {
            self.error = Some(block.message.clone());
            cx.notify();
            return Err(block.message);
        }
        self.ensure_chat(id, cx);
        let _ = self.enqueue_user(
            id,
            text,
            attachments,
            native_code_core::delivery::SendMode::Auto,
            cx,
        );
        Ok(())
    }
    /// Posts an app-event delivery card in a Bot's chat without starting a turn.
    /// The automation run itself is launched separately by the shell, so this
    /// notification is informational and respects the Bot's archived state.
    pub(crate) fn deliver_app_event_card(
        &mut self,
        bot_id: &str,
        card: serde_json::Value,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(bot) = self.roster.get(bot_id).cloned() else {
            return Err("The Bot that owns this automation no longer exists.".into());
        };
        if bot.archived {
            return Err(
                "The Bot that owns this automation is archived; restore it to receive event cards."
                    .into(),
            );
        }
        let card_id = card["id"].as_str().unwrap_or_default().to_string();
        self.ensure_chat(bot_id, cx);
        let report = format!("bot-card:{card}");
        if !self.has_card(bot_id, &card_id, cx) {
            self.queue_announcement(bot_id, &card, true);
        }
        if let Some(bot) = self.roster.get_mut(bot_id) {
            let previous = bot.pending_reports.iter_mut().find(|report| {
                report
                    .strip_prefix("bot-card:")
                    .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok())
                    .is_some_and(|value| value["id"].as_str() == Some(card_id.as_str()))
            });
            if let Some(previous) = previous {
                *previous = report;
            } else {
                bot.pending_reports.push(report);
            }
        }
        self.save(cx);
        self.dispatch(bot_id, cx);
        Ok(())
    }

    /// Whether a card with this id is already in the Bot's chat or on its way.
    fn has_card(&self, bot_id: &str, card_id: &str, cx: &App) -> bool {
        let same = |text: &str| {
            serde_json::from_str::<serde_json::Value>(text)
                .is_ok_and(|value| value["id"].as_str() == Some(card_id))
        };
        self.roster.get(bot_id).is_some_and(|bot| {
            bot.pending_reports
                .iter()
                .filter_map(|report| report.strip_prefix("bot-card:"))
                .any(same)
        }) || self.chats.get(bot_id).is_some_and(|chat| {
            chat.read(cx)
                .bot_rows(cx)
                .iter()
                .any(|row| row.role == "bot-card" && same(&row.text))
        })
    }

    /// Delivers a verified incoming webhook to a Bot: queues an internal turn
    /// carrying the untrusted-data envelope and a visible delivery card in the
    /// Bot's chat. The turn runs with the Bot chat's own permissions, produces
    /// the usual completion notification and cannot trigger another turn.
    pub(crate) fn deliver_webhook(
        &mut self,
        webhook: &native_code_core::webhooks::Webhook,
        delivery_id: &str,
        message: String,
        card: serde_json::Value,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let target = webhook.target.trim().to_owned();
        let Some(bot) = self.roster.get(&target).cloned() else {
            return Err("The Bot assigned to this webhook no longer exists.".into());
        };
        if bot.archived {
            return Err(
                "The Bot assigned to this webhook is archived; restore it to receive events."
                    .into(),
            );
        }
        if let Some(block) = self.budget_block_for(Some(&target)) {
            return Err(block.message);
        }
        self.ensure_chat(&target, cx);
        self.queue_announcement(&target, &card, false);
        if let Some(bot) = self.roster.get_mut(&target) {
            bot.pending_reports.push(format!("bot-card:{card}"));
        }
        let id = native_code_core::bot::files::content_hash(&format!(
            "bot-webhook:{}:{}",
            webhook.id, delivery_id
        ));
        let message = Message {
            id,
            text: message,
            sent_at: Some(native_code_core::time::now_ms()),
            internal: true,
            unattended: false,
            error: None,
            attachments: Vec::new(),
            delegation: None,
            room: None,
            thread: None,
            mode: native_code_core::delivery::SendMode::Queue,
            delivery: native_code_core::delivery::DeliveryStatus::Queued,
            telegram: None,
        };
        let _ = self.enqueue_message(&target, message, cx);
        Ok(())
    }
    /// Delivers an authorized Telegram message to a Bot: a visible Telegram
    /// card in the bound thread, then an internal turn wrapped as untrusted
    /// external data. The reply returns only because the queued message keeps
    /// its Telegram origin.
    pub(crate) fn deliver_telegram(
        &mut self,
        incoming: &native_code_core::telegram::TelegramIncoming,
        message: String,
        card: serde_json::Value,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let target = incoming.bot_id.trim().to_owned();
        let Some(bot) = self.roster.get(&target).cloned() else {
            return Err("The Bot linked to this Telegram connection no longer exists.".into());
        };
        if bot.archived {
            return Err(
                "The Bot linked to this Telegram connection is archived; restore it to receive messages."
                    .into(),
            );
        }
        if let Some(block) = self.budget_block_for(Some(&target)) {
            return Err(block.message);
        }
        let thread = bot.route_thread(Some(&incoming.thread_id)).to_owned();
        let key = chat_key(&target, &thread);
        self.ensure_chat(&key, cx);
        if let Some(bot) = self.roster.get_mut(&target) {
            bot.thread_reports_mut(&thread)
                .push(format!("bot-card:{card}"));
        }
        let id = native_code_core::bot::files::content_hash(&format!(
            "bot-telegram:{}:{}:{}",
            target, incoming.chat_id, incoming.update_id
        ));
        let message = Message {
            id,
            text: message,
            sent_at: Some(native_code_core::time::now_ms()),
            internal: true,
            unattended: false,
            error: None,
            attachments: Vec::new(),
            delegation: None,
            room: None,
            thread: stored_thread(&thread),
            mode: native_code_core::delivery::SendMode::Queue,
            delivery: native_code_core::delivery::DeliveryStatus::Queued,
            telegram: Some(incoming.origin()),
        };
        let _ = self.enqueue_message(&key, message, cx);
        Ok(())
    }
    /// Sends a message to a Bot from the dock's chat. It goes to the chat the
    /// Bot shows, and nothing else moves.
    pub(crate) fn dock_send(
        &mut self,
        id: &str,
        text: String,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let key = self.selected_key(id);
        self.mobile_send(&key, text, Vec::new(), cx)
    }
    /// Ask the screen: queues a cropped image + optional note for a Bot,
    /// adopting the temporary PNG into its chat's attachments directory (or a
    /// stable Bot folder before the Bot's first chat session exists).
    pub(crate) fn ask_screen_send(
        &mut self,
        id: &str,
        text: String,
        attachment: PathBuf,
        staging: &std::path::Path,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(bot) = self.roster.get(id).cloned() else {
            return Err("That Bot is no longer available. Choose another target.".into());
        };
        if bot.archived {
            return Err("That Bot is archived. Restore it or choose another target.".into());
        }
        let key = bot.selected_key();
        let stored = if let Some(session) = bot.thread_session(bot.selected_thread()) {
            locked(&self.store)?
                .adopt_attachments(
                    session,
                    staging,
                    vec![attachment.clone()],
                    std::slice::from_ref(&attachment),
                )?
                .into_iter()
                .next()
                .unwrap_or(attachment)
        } else {
            let dir = self.root.join(&bot.id).join("attachments");
            std::fs::create_dir_all(&dir)
                .map_err(|e| format!("Could not store the captured image: {e}"))?;
            let name = attachment
                .file_name()
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("ask-screen.png"));
            let target = dir.join(name);
            if std::fs::rename(&attachment, &target).is_err() {
                std::fs::copy(&attachment, &target)
                    .map_err(|e| format!("Could not store the captured image: {e}"))?;
                let _ = std::fs::remove_file(&attachment);
            }
            target
        };
        let result = self.mobile_send(&key, text, vec![stored.to_string_lossy().into_owned()], cx);
        if result.is_err() {
            let _ = std::fs::remove_file(&stored);
        }
        result
    }
    pub(crate) fn account_changed(
        &mut self,
        kind: Kind,
        id: &str,
        removed: bool,
        cx: &mut Context<Self>,
    ) {
        for view in self.chats.values() {
            if view.read(cx).summary.provider == kind.id()
                && view.read(cx).settings.account.id == id
            {
                view.update(cx, |view, cx| {
                    if removed {
                        view.account_unavailable(cx)
                    } else {
                        view.account_authenticated(cx)
                    }
                });
            }
        }
    }
    fn changed(&mut self, cx: &mut Context<Self>) {
        cx.emit(Changed);
        cx.notify();
    }
    fn save(&mut self, cx: &mut Context<Self>) {
        native_code_core::capabilities::invalidate();
        let roster = self.roster.clone();
        let store = self.store.clone();
        let queued = roster
            .bots
            .iter()
            .flat_map(|m| {
                // The main thread always runs a dispatch pass; other threads
                // only when something waits for them.
                let mut keys = vec![(m.id.clone(), Vec::new())];
                let mut add = |thread: &str, id: Option<String>| {
                    let key = chat_key(&m.id, thread);
                    let index = keys.iter().position(|(k, _)| k == &key).unwrap_or_else(|| {
                        keys.push((key, Vec::new()));
                        keys.len() - 1
                    });
                    keys[index].1.extend(id);
                };
                for message in &m.outbox {
                    add(m.message_thread(message), Some(message.id.clone()));
                }
                for thread in m.live_threads() {
                    if !thread.pending_reports.is_empty() {
                        add(&thread.id, None);
                    }
                }
                keys
            })
            .collect::<Vec<_>>();
        let previous = self.writes.take();
        self.writes = Some(cx.spawn(async move |this, cx| {
            if let Some(previous) = previous {
                previous.await;
            }
            let work = cx.background_executor().spawn(async move {
                // Normalize and encode before taking the shared store lock.
                let encoded = roster.encoded()?;
                let db = locked(&store)?;
                db.save_setting(native_code_core::bot::ROSTER_SETTING, &encoded)
            });
            let result = work.await;
            let _ = this.update(cx, |this, cx| match result {
                Err(error) => {
                    this.error = Some(error);
                    cx.notify();
                }
                Ok(()) => {
                    for (id, messages) in queued {
                        this.persisted_messages.extend(messages);
                        this.dispatch(&id, cx);
                    }
                }
            });
        }));
        self.changed(cx);
    }
    /// Loads the chat of one thread; `key` is a Bot id for its main thread.
    fn ensure_chat(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.chats.contains_key(key) || !self.loading_chats.insert(key.into()) {
            return;
        }
        let (bot_id, thread) = split_key(key);
        let Some(bot) = self.roster.get(bot_id).cloned() else {
            return;
        };
        if !bot.is_live_thread(thread) {
            self.loading_chats.remove(key);
            return;
        }
        let workspace = bot::workspace(&self.root, &bot.id);
        let environment = bot.environment().map(str::to_owned);
        let store = self.store.clone();
        let prefs = self.prefs.clone();
        let id = key.to_string();
        let (bot_id, thread) = (bot_id.to_string(), thread.to_string());
        let target = thread.clone();
        let work = cx.background_executor().spawn(async move {
            // Another machine is asked before taking the store.
            let home = match bot.thread_session(&target) {
                Some(_) => None,
                None => machine::open_home(&store, &bot)?,
            };
            let db = locked(&store)?;
            if let Some(missing) = bot.thread_unavailable(&target) {
                return Err(format!("This Bot's saved conversation ({missing}) is unavailable. Its identity and history have been preserved."));
            }
            if let Some(session) = bot.thread_session(&target) {
                let summary = db.bot_session(session)?
                    .ok_or("This Bot's saved conversation is unavailable. Reset its conversation explicitly to start a new one.")?;
                let delivered = bot
                    .outbox
                    .iter()
                    .filter(|q| bot.message_thread(q) == target)
                    .filter(|q| {
                        db.setting(&format!("bot-delivered:{}:{}", summary.id, q.id))
                            .ok()
                            .flatten()
                            .is_some()
                    })
                    .map(|q| q.id.clone())
                    .collect::<Vec<_>>();
                if let Some(handoff) = bot.handed_over(&target) {
                    machine::hand_over(&db, summary.id, handoff.clone())?;
                }
                return Ok::<_, String>((summary, None, delivered, None));
            }
            // A new Bot chat starts in the Bot's own persistent workspace,
            // created on demand (existing chats keep their saved cwd).
            let cwd = match &home {
                Some(home) => home.project.key.clone(),
                None => {
                    std::fs::create_dir_all(&workspace)
                        .map_err(|e| format!("Cannot create Bot workspace: {e}"))?;
                    workspace.to_string_lossy().into_owned()
                }
            };
            // A new thread talks like the Bot's main chat, here or where it
            // ran before: same harness, model and, above all, access.
            let model = bot
                .session_id
                .filter(|_| target != MAIN_THREAD)
                .or_else(|| {
                    [target.as_str(), MAIN_THREAD].into_iter().find_map(|thread| {
                        bot.parked
                            .iter()
                            .rfind(|chat| chat.thread == thread)
                            .map(|chat| chat.session_id)
                    })
                });
            let main = match model {
                Some(session) => db.bot_session(session)?.map(|summary| {
                    Ok::<_, String>((summary.provider, db.agent_settings(session)?))
                }),
                None => None,
            }
            .transpose()?;
            let provider = main
                .as_ref()
                .and_then(|(provider, _)| Kind::parse(provider))
                .or_else(|| prefs.default_provider.as_deref().and_then(Kind::parse));
            let same_provider = main
                .as_ref()
                .is_some_and(|(main, _)| provider.is_some_and(|kind| kind.id() == main));
            let provider = match &home {
                Some(home) => home.provider(provider)?,
                None => provider.unwrap_or(Kind::Codex),
            };
            let same_provider = same_provider
                && main.as_ref().is_some_and(|(main, _)| main == provider.id());
            let mut summary = db.create(provider.id(), &cwd)?;
            summary.title = threads::session_title(&bot, &target);
            db.title(summary.id, &summary.title)?;
            let mut settings = match main.and_then(|(_, settings)| settings) {
                Some(main) => Settings {
                    account: main.account,
                    fallback: main.fallback,
                    model: main.model,
                    effort: main.effort,
                    access: main.access,
                    sandbox: main.sandbox,
                    fast: main.fast,
                    service_tier: main.service_tier,
                    thinking: main.thinking,
                    model_settings: main.model_settings,
                    plan: main.plan,
                    orchestrator: main.orchestrator,
                    ..Default::default()
                },
                // A Bot's chat is conversation: it answers quickly at low
                // effort and hands heavy work to background sessions. Only new
                // chats get this; existing Bots keep their effort.
                None => Settings {
                    access: AccessMode::Auto,
                    model: prefs
                        .default_models
                        .get(provider.id())
                        .filter(|_| home.is_none())
                        .cloned(),
                    effort: Some("low".into()),
                    ..Default::default()
                },
            };
            if home.is_some() {
                settings = machine::settings_there(settings, same_provider);
            }
            settings.handoff = bot.handed_over(&target).cloned();
            db.configure_agent(summary.id, provider.id(), &settings)?;
            Ok((
                summary,
                Some(settings),
                Vec::new(),
                home.map(|home| home.project.key),
            ))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.loading_chats.remove(&id);
                // It moved to another computer while this chat was opening.
                if this
                    .roster
                    .get(&bot_id)
                    .is_none_or(|bot| bot.environment() != environment.as_deref())
                {
                    return;
                }
                let (summary, settings, delivered, home) = match result {
                    Ok(value) => value,
                    Err(e) => {
                        this.error = Some(e);
                        this.changed(cx);
                        return;
                    }
                };
                if !this.roster.hidden_sessions.contains(&summary.id) {
                    this.roster.hidden_sessions.push(summary.id);
                }
                let Some(bot) = this.roster.get_mut(&bot_id) else {
                    return;
                };
                // Archived while it loaded: nothing to show.
                if !bot.is_live_thread(&thread) {
                    return;
                }
                bot.set_thread_session(&thread, Some(summary.id));
                bot.take_over(&thread);
                if let (Some(home), Some(machine)) = (home, bot.machine.as_mut()) {
                    machine.workspace = Some(home);
                }
                bot.outbox.retain(|q| !delivered.contains(&q.id));
                for queued in &mut bot.outbox {
                    if queued.error.is_none()
                        && matches!(
                            queued.delivery,
                            native_code_core::delivery::DeliveryStatus::Delivered
                                | native_code_core::delivery::DeliveryStatus::Steered
                        )
                    {
                        queued.delivery = native_code_core::delivery::DeliveryStatus::Queued;
                    }
                }
                let bot = bot.for_thread(&thread);
                let view = cx.new(|cx| Conversation::new(summary, this.store.clone(), cx));
                let root = this.root.clone();
                let env = this
                    .bridge
                    .as_ref()
                    .map(|b| b.environment(view.read(cx).summary.id))
                    .unwrap_or_default();
                let prefs = this.prefs.clone();
                view.update(cx, |view, cx| {
                    view.configure_bot(bot, root, env, cx);
                    if let Some(rows) = this.pending_unread.remove(&id) {
                        view.bot_unread_after(rows, cx);
                    }
                    view.transcript.update(cx, |transcript, cx| {
                        transcript.apply_preferences(&prefs, cx)
                    });
                    if let Some(settings) = settings {
                        let config = view.settings.bot.take();
                        let env = std::mem::take(&mut view.settings.environment);
                        view.install_transfer(settings, None, cx);
                        view.settings.bot = config;
                        view.settings.environment = env;
                    }
                    view.load(cx);
                });
                let source = id.clone();
                this.observations.push(cx.subscribe(
                    &view,
                    move |this, _, event: &BotSubmitted, cx| {
                        let _ = this.enqueue_user(
                            &source,
                            event.text.clone(),
                            event
                                .attachments
                                .iter()
                                .map(|p| p.to_string_lossy().to_string())
                                .collect(),
                            event.mode,
                            cx,
                        );
                    },
                ));
                let source = id.clone();
                this.observations.push(cx.subscribe(
                    &view,
                    move |this, _, _: &SessionChanged, cx| {
                        this.chat_changed(&source, cx);
                    },
                ));
                this.observations.push(cx.subscribe(
                    &view,
                    move |this, _, event: &crate::conversation::BudgetBlocked, cx| {
                        this.error = Some(event.0.clone());
                        cx.notify();
                    },
                ));
                this.observations.push(cx.subscribe(
                    &view,
                    |this, _, event: &BranchCreated, cx| {
                        let event = event.clone();
                        let owner = this.owner.clone();
                        cx.defer(move |cx| {
                            let _ = owner.update(cx, |shell, cx| shell.branch_created(event, cx));
                        });
                    },
                ));
                let source = id.clone();
                this.observations.push(cx.subscribe(
                    &view,
                    move |this, _, _: &crate::conversation::UsageResumed, cx| {
                        let (bot, thread) = split_key(&source);
                        let empty = this.roster.get(bot).is_none_or(|m| {
                            !m.outbox.iter().any(|q| m.message_thread(q) == thread)
                        });
                        if empty {
                            this.enqueue(
                                &source,
                                "Continue from where you left off.".into(),
                                Vec::new(),
                                false,
                                cx,
                            );
                        } else {
                            if let Some(bot) = this.roster.get_mut(bot) {
                                let view = bot.clone();
                                for message in &mut bot.outbox {
                                    if view.message_thread(message) == thread {
                                        message.error = None;
                                    }
                                }
                            }
                            this.save(cx);
                            this.configure_chat(&source, cx);
                        }
                    },
                ));
                let source = id.clone();
                this.observations
                    .push(cx.observe(&view, move |this, _, cx| {
                        let in_room = this.active_room.as_deref().is_some_and(|room| {
                            this.roster
                                .group(room)
                                .is_some_and(|group| group.bot_ids.iter().any(|bot| bot == &source))
                        });
                        if this.active.as_deref() == Some(split_key(&source).0) || in_room {
                            cx.notify();
                        }
                        this.dispatch(&source, cx);
                    }));
                let source = id.clone();
                this.observations.push(cx.subscribe(
                    &view,
                    move |this, _, event: &crate::conversation::BotQueueChanged, cx| {
                        this.queue_changed(&source, &event.id, event.remove, cx)
                    },
                ));
                let transcript = view.read(cx).transcript.clone();
                let target = view.clone();
                let source = id.clone();
                this.observations.push(cx.subscribe(
                    &transcript,
                    move |this, _, event: &crate::transcript::BotResponseAction, cx| match event {
                        crate::transcript::BotResponseAction::Queue { id, remove } => {
                            this.queue_changed(&source, id, *remove, cx)
                        }
                        crate::transcript::BotResponseAction::Quote { text, window } => {
                            let target = target.clone();
                            let text = text.clone();
                            let handle = *window;
                            let app: &mut App = cx;
                            app.defer(move |cx| {
                                let _ = handle.update(cx, |_, window, cx| {
                                    target.update(cx, |v, cx| v.bot_quote(&text, window, cx))
                                });
                            });
                        }
                    },
                ));
                let source = id.clone();
                this.observations.push(cx.subscribe(
                    &transcript,
                    move |this, _, event: &cards::CardAction, cx| {
                        this.card_action(&source, &event.0, cx)
                    },
                ));
                this.chats.insert(id.clone(), view);
                // Launched threads may be hidden from the Shell's session
                // summaries on startup. Track them as soon as the Bot chat
                // loads so its cards can derive live/persisted state.
                if let Some(bot) = this.roster.get(&bot_id) {
                    let launches = bot.launches.iter().map(|l| l.session_id).collect();
                    let owner = this.owner.clone();
                    cx.defer(move |cx| {
                        let _ =
                            owner.update(cx, |shell, cx| shell.bot_track_sessions(launches, cx));
                    });
                }
                if let Some(handle) = this.parent_window {
                    let owner = cx.weak_entity();
                    let id = bot_id.clone();
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, cx| {
                            let _ = owner.update(cx, |this, cx| {
                                if this.active.as_deref() == Some(&id)
                                    && this.settings_focus.is_focused(window)
                                {
                                    this.focus_active(window, cx);
                                }
                            });
                        });
                    });
                }
                this.save(cx);
                this.dispatch(&id, cx);
            });
        })
        .detach();
    }
    /// Retry clears a queued message's error; discard drops it and settles
    /// any delegation/room request it carried.
    fn queue_changed(&mut self, source: &str, id: &str, remove: bool, cx: &mut Context<Self>) {
        if remove {
            self.discard_message_metadata(source, id, cx);
            return;
        }
        self.retry_message_metadata(source, id);
        self.save(cx);
        self.configure_chat(source, cx);
        self.dispatch(source, cx);
    }
    /// Refreshes the Bot context of chats: every loaded thread for a Bot id,
    /// just that one for a thread's key.
    fn configure_chat(&mut self, id: &str, cx: &mut Context<Self>) {
        let (bot_id, thread) = split_key(id);
        let bot_id = bot_id.to_owned();
        self.refresh_work(&bot_id, cx);
        if let Some(bot) = self.roster.get(&bot_id) {
            // The shell may be mid-update when this runs; reach it afterwards.
            let launches = bot.launches.iter().map(|l| l.session_id).collect();
            let owner = self.owner.clone();
            cx.defer(move |cx| {
                let _ = owner.update(cx, |shell, cx| shell.bot_track_sessions(launches, cx));
            });
        }
        let Some(bot) = self.roster.get(&bot_id).cloned() else {
            return;
        };
        let keys: Vec<String> = if thread == MAIN_THREAD {
            self.bot_chats(&bot_id)
                .map(|(key, _)| key.clone())
                .collect()
        } else {
            vec![id.to_owned()]
        };
        for key in keys {
            let Some(view) = self.chats.get(&key).cloned() else {
                continue;
            };
            let env = self
                .bridge
                .as_ref()
                .map(|b| b.environment(view.read(cx).summary.id))
                .unwrap_or_default();
            let root = self.root.clone();
            let prefs = self.prefs.clone();
            let bot = bot.for_thread(split_key(&key).1);
            view.update(cx, |view, cx| {
                view.configure_bot(bot, root, env, cx);
                view.transcript.update(cx, |transcript, cx| {
                    transcript.apply_preferences(&prefs, cx)
                });
            });
        }
    }
    /// Queues an internal message (completion report, webhook, habit, room or
    /// delegation metadata default): stored messages wait in FIFO order.
    fn enqueue(
        &mut self,
        id: &str,
        text: String,
        attachments: Vec<String>,
        internal: bool,
        cx: &mut Context<Self>,
    ) {
        let _ = self.enqueue_from(
            id,
            text,
            attachments,
            internal,
            native_code_core::delivery::SendMode::Queue,
            cx,
        );
    }
    /// A user message from outside the chat, with an explicit steering mode.
    fn enqueue_user(
        &mut self,
        id: &str,
        text: String,
        attachments: Vec<String>,
        mode: native_code_core::delivery::SendMode,
        cx: &mut Context<Self>,
    ) -> native_code_core::delivery::DeliveryStatus {
        self.enqueue_from(id, text, attachments, false, mode, cx).0
    }
    fn enqueue_from(
        &mut self,
        id: &str,
        text: String,
        attachments: Vec<String>,
        internal: bool,
        mode: native_code_core::delivery::SendMode,
        cx: &mut Context<Self>,
    ) -> (native_code_core::delivery::DeliveryStatus, Option<String>) {
        use native_code_core::delivery::{DeliveryStatus, SendMode};
        let bot = split_key(id).0;
        if let Some(block) = self.budget_block_for(Some(bot)) {
            let reason = block.message;
            self.error = Some(reason.clone());
            cx.notify();
            return (DeliveryStatus::Failed, Some(reason));
        }
        let message = Message {
            id: bot::new_id(),
            text,
            sent_at: Some(native_code_core::time::now_ms()),
            internal,
            unattended: false,
            error: None,
            attachments,
            delegation: None,
            room: None,
            thread: None,
            mode: if internal { SendMode::Queue } else { mode },
            delivery: DeliveryStatus::Queued,
            telegram: None,
        };
        self.enqueue_message(id, message, cx)
    }
    /// Queues an already built message (including delegation metadata),
    /// persists the roster and lets the normal dispatch path pick it up.
    /// Returns the planned acceptance state and why steering (if requested)
    /// was unavailable.
    pub(super) fn enqueue_message(
        &mut self,
        key: &str,
        mut message: Message,
        cx: &mut Context<Self>,
    ) -> (native_code_core::delivery::DeliveryStatus, Option<String>) {
        use native_code_core::delivery::{DeliveryStatus, SendMode};
        let (bot_id, thread) = split_key(key);
        if let Some(block) = self.budget_block_for(Some(bot_id)) {
            let reason = block.message;
            self.error = Some(reason.clone());
            cx.notify();
            return (DeliveryStatus::Failed, Some(reason));
        }
        let thread = self
            .roster
            .get(bot_id)
            .map(|bot| bot.route_thread(Some(thread)).to_owned())
            .unwrap_or_else(|| MAIN_THREAD.to_owned());
        let mut planned_message = message.clone();
        if planned_message.internal
            && planned_message.delegation.is_none()
            && planned_message.room.is_none()
        {
            planned_message.mode = SendMode::Queue;
        }
        let plan = self.plan_bot_delivery(bot_id, &thread, &planned_message, cx);
        message.thread = stored_thread(&thread);
        if let Some(bot) = self.roster.get_mut(bot_id) {
            bot.outbox.push(message);
            let key = chat_key(bot_id, &thread);
            self.save(cx);
            if thread != MAIN_THREAD {
                self.ensure_chat(&key, cx);
            }
            self.configure_chat(&key, cx);
            self.dispatch(&key, cx);
        }
        plan
    }
    /// Why a steer into `thread` must queue instead of joining the active
    /// turn. Coordination requests may only steer into their own active
    /// delegation thread or room; plain user messages only steer turns that
    /// are not serving another Bot or room.
    fn coordination_steer_policy(
        &self,
        bot_id: &str,
        thread: &str,
        message: &Message,
    ) -> Result<(), String> {
        #[derive(Clone, Debug, PartialEq, Eq)]
        enum Active {
            Delegation { thread_id: String },
            Room { room_id: String },
        }
        let active = {
            let key = chat_key(bot_id, thread);
            let from_inflight = self.inflight.get(&key).and_then(|message| {
                message
                    .delegation
                    .as_ref()
                    .map(|delegation| Active::Delegation {
                        thread_id: delegation.thread_id.clone(),
                    })
                    .or_else(|| {
                        message.room.as_ref().map(|room| Active::Room {
                            room_id: room.room_id.clone(),
                        })
                    })
            });
            from_inflight.or_else(|| {
                self.roster.get(bot_id).and_then(|bot| {
                    bot.delegations
                        .iter()
                        .rev()
                        .find(|record| {
                            record.side == native_code_core::bot::delegation::DelegationSide::Incoming
                                && record.status
                                    == native_code_core::bot::delegation::DelegationStatus::Working
                                && record.bot_thread_id() == thread
                        })
                        .map(|record| Active::Delegation {
                            thread_id: record.thread_id.clone(),
                        })
                })
            })
            .or_else(|| {
                (thread == MAIN_THREAD).then(|| {
                    self.roster.groups.iter().rev().find_map(|group| {
                        group
                            .requests
                            .iter()
                            .rev()
                            .find(|request| {
                                request.bot_id == bot_id
                                    && request.status
                                        == native_code_core::bot::room::RoomRequestStatus::Working
                            })
                            .map(|request| Active::Room {
                                room_id: request.room_id.clone(),
                            })
                    })
                })?
            })
        };
        if message.internal && message.delegation.is_none() && message.room.is_none() {
            return Err("Background updates wait for the next turn.".into());
        }
        match active {
            None => {
                if message.delegation.is_some() || message.room.is_some() {
                    Err("The active turn belongs to the user; queued for the next turn.".into())
                } else {
                    Ok(())
                }
            }
            Some(Active::Delegation { thread_id }) => match &message.delegation {
                Some(delegation) if delegation.thread_id == thread_id => Ok(()),
                _ => Err(
                    "The Bot is answering another coordination request; queued for the next turn."
                        .into(),
                ),
            },
            Some(Active::Room { room_id }) => match &message.room {
                Some(room) if room.room_id == room_id => Ok(()),
                _ => Err(
                    "The Bot is answering another coordination request or the user; queued for the next turn."
                        .into(),
                ),
            },
        }
    }
    /// Planned acceptance state for a Bot message, including the steering
    /// policy for coordination messages and the reason a requested steer
    /// degrades to a queue.
    pub(super) fn plan_bot_delivery(
        &self,
        bot_id: &str,
        thread: &str,
        message: &Message,
        cx: &gpui::App,
    ) -> (native_code_core::delivery::DeliveryStatus, Option<String>) {
        use native_code_core::delivery::DeliveryStatus;
        let Some(chat) = self.chats.get(&chat_key(bot_id, thread)) else {
            let reason = message.mode.may_steer().then(|| {
                if message.internal {
                    "The chat is loading; queued for the next turn.".into()
                } else {
                    "The chat is loading; queued.".into()
                }
            });
            return (DeliveryStatus::Queued, reason);
        };
        let (status, mut reason) = chat.read(cx).bot_delivery_plan(message, cx);
        if status == DeliveryStatus::Steered
            && let Err(policy) = self.coordination_steer_policy(bot_id, thread, message)
        {
            return (DeliveryStatus::Queued, Some(policy));
        }
        if status == DeliveryStatus::Queued
            && message.mode.may_steer()
            && chat.read(cx).busy
            && reason.is_none()
        {
            reason = Some("Queued for the next turn.".into());
        }
        (status, reason)
    }
    fn dispatch(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.dispatch_guard.insert(id.to_string()) {
            return;
        }
        self.dispatch_inner(id, cx);
        self.dispatch_guard.remove(id);
    }
    fn dispatch_inner(&mut self, id: &str, cx: &mut Context<Self>) {
        let delivered = self
            .chats
            .get(id)
            .map(|v| v.read(cx).bot_delivered().clone())
            .unwrap_or_default();
        let failures = self
            .chats
            .get(id)
            .cloned()
            .map(|view| view.update(cx, |view, _| view.bot_take_failures()))
            .unwrap_or_default();
        let (bot, thread) = split_key(id);
        let mut changed = false;
        let mut delivered_rooms: Vec<(String, String)> = Vec::new();
        if let Some(bot) = self.roster.get_mut(bot) {
            let removed: Vec<Message> = bot
                .outbox
                .iter()
                .filter(|message| delivered.contains(&message.id))
                .cloned()
                .collect();
            let before = bot.outbox.len();
            bot.outbox
                .retain(|message| !delivered.contains(&message.id));
            if before != bot.outbox.len() {
                changed = true;
            }
            for message in &removed {
                for record in &mut bot.delegations {
                    if (record.message_id == message.id
                        || record.reply_message_id.as_deref() == Some(message.id.as_str()))
                        && record.delivery != native_code_core::delivery::DeliveryStatus::Delivered
                    {
                        record.delivery = native_code_core::delivery::DeliveryStatus::Delivered;
                        changed = true;
                    }
                }
                if let Some(room) = &message.room {
                    delivered_rooms.push((room.room_id.clone(), room.message_id.clone()));
                }
            }
            for (message_id, error) in failures {
                if let Some(message) = bot.outbox.iter_mut().find(|m| m.id == message_id) {
                    message.error = Some(error.clone());
                    message.delivery = native_code_core::delivery::DeliveryStatus::Failed;
                    changed = true;
                }
                for record in &mut bot.delegations {
                    if record.message_id == message_id && !record.status.terminal() {
                        record.delivery = native_code_core::delivery::DeliveryStatus::Failed;
                        record.error = Some(error.clone());
                        changed = true;
                    }
                }
            }
        }
        for (room_id, message_id) in delivered_rooms {
            let mut updated = false;
            if let Some(group) = self.roster.group_mut(&room_id)
                && let Some(request) = group.request_for_mut(&message_id, bot)
            {
                request.delivery = native_code_core::delivery::DeliveryStatus::Delivered;
                updated = true;
            }
            if updated {
                self.sync_room_cards(&room_id, cx);
            }
        }
        if changed {
            self.save(cx);
            self.configure_chat(id, cx);
        }

        if let Some(view) = self
            .chats
            .get(id)
            .cloned()
            .filter(|v| !self.failed_reports.contains(id) && v.read(cx).ready_for_external(cx))
        {
            let reports = self
                .roster
                .get_mut(bot)
                .map(|m| std::mem::take(m.thread_reports_mut(thread)))
                .unwrap_or_default();
            if !reports.is_empty() {
                let mut failed = Vec::new();
                for report in reports {
                    if self.failed_reports.contains(id) {
                        failed.push(report);
                        continue;
                    }
                    let proactive_report = report
                        .strip_prefix(proactivity::PROACTIVE_REPORT)
                        .and_then(|rest| rest.split_once('\n'));
                    let quiet = report
                        .strip_prefix(proactive::QUIET_MESSAGE)
                        .or_else(|| report.strip_prefix("mono-announce:"));
                    let (role, text, proactive) = if let Some((_, body)) = proactive_report {
                        ("assistant", body.to_string(), true)
                    } else if let Some(card) = report
                        .strip_prefix("bot-card:")
                        .or_else(|| report.strip_prefix("mono-card:"))
                    {
                        ("bot-card", card.to_string(), false)
                    } else {
                        ("assistant", quiet.unwrap_or(&report).to_string(), false)
                    };
                    let body = (role == "assistant" && quiet.is_none()).then(|| {
                        text.strip_prefix("**Habit report**")
                            .unwrap_or(&text)
                            .trim()
                            .to_owned()
                    });
                    if role == "bot-card" {
                        retire_older_automation_cards(&view, &text, cx);
                    }
                    if let Err(error) = view.update(cx, |v, cx| v.bot_post(role, text, cx)) {
                        self.error = Some(error);
                        self.failed_reports.insert(id.into());
                        failed.push(report);
                    } else if let Some(body) = body {
                        let session = view.read(cx).summary.id;
                        cx.emit(NotificationPosted {
                            session,
                            body: body.clone(),
                        });
                        if proactive {
                            cx.emit(ProactivityPosted { session, body });
                        }
                    }
                }
                if let Some(bot) = self.roster.get_mut(bot) {
                    bot.thread_reports_mut(thread).extend(failed);
                }
                self.save(cx);
            }
        }
        let Some(view) = self.chats.get(id).cloned() else {
            return;
        };
        let busy = view.read(cx).busy;
        let unattended_allowed = view.read(cx).settings.unattended;
        let Some(message) = self
            .roster
            .get(bot)
            .and_then(|m| {
                m.outbox
                    .iter()
                    .filter(|message| {
                        m.message_thread(message) == thread
                            && message.error.is_none()
                            && self.persisted_messages.contains(&message.id)
                    })
                    .find(|message| {
                        if busy {
                            message.mode.may_steer()
                                && message.delivery
                                    == native_code_core::delivery::DeliveryStatus::Queued
                                && !(message.unattended && !unattended_allowed)
                                && view.read(cx).bot_can_steer(message, cx)
                                && self.coordination_steer_policy(bot, thread, message).is_ok()
                        } else {
                            message.delivery
                                != native_code_core::delivery::DeliveryStatus::Delivered
                        }
                    })
            })
            .cloned()
        else {
            return;
        };
        if let Some(block) = self.budget_block_for(Some(bot)) {
            let changed = self.roster.get_mut(bot).is_some_and(|bot| {
                bot.outbox
                    .iter_mut()
                    .find(|queued| queued.id == message.id)
                    .filter(|queued| queued.error.as_deref() != Some(block.message.as_str()))
                    .map(|queued| {
                        queued.error = Some(block.message.clone());
                        queued.delivery = native_code_core::delivery::DeliveryStatus::Failed;
                    })
                    .is_some()
            });
            self.error = Some(block.message);
            if changed {
                self.save(cx);
                self.configure_chat(id, cx);
            }
            cx.notify();
            return;
        }
        if message.delegation.is_some() {
            // Cards may only be appended while idle; dispatching a queued
            // message is exactly that point for the recipient's incoming card
            // (or the initiator's reply-arrival card).
            self.sync_delegation_cards(id, cx);
        }
        if message
            .room
            .as_ref()
            .is_some_and(|room| !native_code_core::bot::room::hop_allowed(room.hop))
        {
            self.reject_room_hop(id, &message, cx);
            return;
        }
        let accepted = view.update(cx, |v, cx| v.bot_dispatch(&message, cx));
        if accepted {
            use native_code_core::delivery::DeliveryStatus;
            let status = if busy {
                DeliveryStatus::Steered
            } else {
                DeliveryStatus::Delivered
            };
            if let Some(bot) = self.roster.get_mut(bot)
                && let Some(queued) = bot.outbox.iter_mut().find(|m| m.id == message.id)
            {
                queued.delivery = status;
            }
            if busy {
                if message.delegation.is_some() {
                    self.supersede_delegation(bot, thread, &message, cx);
                    self.mark_delegation_dispatched(id, &message, status, cx);
                }
                if message.room.is_some() {
                    self.supersede_room(bot, &message, cx);
                    self.mark_room_dispatched(id, &message, status, cx);
                }
            } else {
                self.inflight.insert(id.into(), message.clone());
                if message.room.is_some() {
                    self.mark_room_dispatched(id, &message, status, cx);
                }
                if message.delegation.is_some() {
                    self.mark_delegation_dispatched(id, &message, status, cx);
                }
            }
            self.save(cx);
            self.configure_chat(id, cx);
        }
    }
    /// Clears a queued message's failure and makes it eligible again.
    pub(super) fn retry_message_metadata(&mut self, source: &str, id: &str) {
        use native_code_core::delivery::DeliveryStatus;
        let (bot, _) = split_key(source);
        let Some(bot_record) = self.roster.get_mut(bot) else {
            return;
        };
        if let Some(message) = bot_record.outbox.iter_mut().find(|m| m.id == id) {
            message.error = None;
            message.delivery = if message.delivery == DeliveryStatus::Failed {
                DeliveryStatus::Queued
            } else {
                message.delivery
            };
        }
        for record in &mut bot_record.delegations {
            if record.message_id == id && !record.status.terminal() {
                record.delivery = DeliveryStatus::Queued;
                record.error = None;
            }
        }
    }
    /// Removes a queued message and settles any delegation/room request it
    /// carried so senders and room cards never wait forever.
    pub(super) fn discard_message_metadata(
        &mut self,
        source: &str,
        id: &str,
        cx: &mut Context<Self>,
    ) {
        use native_code_core::delivery::DeliveryStatus;
        let (bot, thread) = split_key(source);
        let removed = self.roster.get_mut(bot).and_then(|record| {
            let index = record.outbox.iter().position(|m| m.id == id)?;
            Some(record.outbox.remove(index))
        });
        let Some(message) = removed else {
            return;
        };
        let now = native_code_core::time::now_ms();
        let mut room_id = None;
        if let Some(delegation) = &message.delegation {
            for record in &mut self.roster.get_mut(bot).unwrap().delegations {
                if record.message_id == id
                    && (record.side == native_code_core::bot::delegation::DelegationSide::Incoming
                        || record.side
                            == native_code_core::bot::delegation::DelegationSide::Outgoing)
                {
                    record.status = native_code_core::bot::delegation::DelegationStatus::Failed;
                    record.delivery = DeliveryStatus::Failed;
                    record.error = Some("Removed from the queue.".into());
                    record.replied_at = Some(now);
                }
            }
            let sender_id = delegation.from.id.as_str();
            if sender_id != bot
                && let Some(sender) = self.roster.get_mut(sender_id)
            {
                for record in &mut sender.delegations {
                    if record.thread_id == delegation.thread_id
                        && record.side
                            == native_code_core::bot::delegation::DelegationSide::Outgoing
                        && record.hop == delegation.hop
                    {
                        record.status = native_code_core::bot::delegation::DelegationStatus::Failed;
                        record.delivery = DeliveryStatus::Failed;
                        record.error = Some("Removed from the recipient's queue.".into());
                        record.replied_at = Some(now);
                    }
                }
            }
        }
        if let Some(room) = &message.room {
            room_id = Some(room.room_id.clone());
            if let Some(group) = self.roster.group_mut(&room.room_id)
                && let Some(request) = group.request_for_mut(&room.message_id, bot)
            {
                request.status = native_code_core::bot::room::RoomRequestStatus::Stopped;
                request.delivery = DeliveryStatus::Failed;
                request.error = Some("Removed from the queue.".into());
                request.replied_at = Some(now);
            }
        }
        self.save(cx);
        self.configure_chat(source, cx);
        if message.delegation.is_some() {
            self.sync_delegation_cards(source, cx);
            if let Some(delegation) = &message.delegation {
                let sender = &delegation.from.id;
                if sender != bot {
                    let sender_thread = self
                        .roster
                        .get(sender)
                        .and_then(|record| {
                            record
                                .delegations
                                .iter()
                                .rev()
                                .find(|r| {
                                    r.thread_id == delegation.thread_id
                                        && r.side
                                            == native_code_core::bot::delegation::DelegationSide::Outgoing
                                })
                                .map(|r| r.bot_thread_id().to_owned())
                        })
                        .unwrap_or_else(|| MAIN_THREAD.to_owned());
                    let key = chat_key(sender, &sender_thread);
                    self.sync_delegation_cards(&key, cx);
                }
            }
        }
        if let Some(room_id) = room_id {
            self.sync_room_cards(&room_id, cx);
        }
        let _ = thread;
    }
    fn chat_changed(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(view) = self.chats.get(id) else {
            return;
        };
        let view = view.read(cx);
        let row_count = view.bot_rows(cx).len();
        let finished = !view.busy;
        let completion =
            (finished && self.inflight.contains_key(id)).then(|| NotificationFinished {
                summary: view.summary.clone(),
                body: view.notification_reply_body(cx),
                habit: false,
                was_cancelled: view.notification_was_cancelled(),
            });
        cx.emit(NotificationChanged);
        if let Some(completion) = completion {
            cx.emit(completion);
        }
        let (bot, thread) = split_key(id);
        let floating = self.floating_active(bot, cx);
        let viewing = self.roster.get(bot).is_some_and(|bot| {
            self.viewing_thread(bot, thread) || (floating && bot.selected_thread() == thread)
        });
        if viewing && let Some(bot) = self.roster.get_mut(bot) {
            bot.set_thread_seen_rows(thread, row_count);
        }
        if finished {
            let mut had_inflight = false;
            let mut room_turn = false;
            if let Some(mut sent) = self.inflight.remove(id) {
                had_inflight = true;
                room_turn = sent.room.is_some();
                let (ok, status) = self.chats[id].read(cx).external_outcome(cx);
                if sent.telegram.is_some() {
                    let reply = if ok {
                        self.chats[id].read(cx).final_reply(cx)
                    } else if status.starts_with("Stopped") {
                        String::new()
                    } else {
                        "The Bot could not complete that turn. Check Native Code for details."
                            .to_owned()
                    };
                    if let Some(outbound) =
                        native_code_core::telegram::telegram_reply(bot, &sent, &reply)
                    {
                        cx.emit(TelegramOutbound(outbound));
                    }
                }
                let waiting = self.chats[id].read(cx).remote_waiting()
                    && self
                        .roster
                        .get(bot)
                        .is_some_and(|bot| bot.outbox.iter().any(|m| m.id == sent.id));
                if !ok && !waiting && !status.starts_with("Stopped") {
                    if let Some(bot) = self.roster.get_mut(bot) {
                        if let Some(queued) = bot.outbox.iter_mut().find(|m| m.id == sent.id) {
                            queued.error = Some(status);
                            queued.delivery = native_code_core::delivery::DeliveryStatus::Failed;
                        } else {
                            sent.id = bot::new_id();
                            sent.error = Some(status);
                            sent.delivery = native_code_core::delivery::DeliveryStatus::Failed;
                            bot.outbox.insert(0, sent);
                        }
                    }
                    self.save(cx);
                    self.configure_chat(id, cx);
                }
            }
            self.finish_delegation_turn(id, had_inflight, cx);
            // Rooms talk to a Bot's main thread.
            let room_working = thread == MAIN_THREAD
                && self.roster.groups.iter().any(|group| {
                    group.requests.iter().any(|request| {
                        request.bot_id == bot
                            && request.status
                                == native_code_core::bot::room::RoomRequestStatus::Working
                    })
                });
            if thread == MAIN_THREAD && (room_turn || !had_inflight || room_working) {
                self.finish_room_turn(id, had_inflight, cx);
            }
            self.sync_delegation_cards(id, cx);
            self.check_completions(cx);
            self.reload_files(bot, cx);
            self.refresh_cards(cx);
        }
        if self.sync_thread_meta(id, cx) {
            self.save(cx);
        }
        self.dispatch(id, cx);
        self.changed(cx);
    }
    pub(crate) fn open(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.prefs.bots || self.roster.get(id).is_none_or(|bot| bot.archived) {
            return;
        }
        // A floating panel may own this Bot's chat; opening the Bot always
        // lands in its real conversation here, never in the placeholder.
        if self.floating_shows(id, cx) {
            self.hide_floating(id, cx);
        }
        let Some((thread, previous_seen)) = self.roster.get(id).map(|bot| {
            let thread = bot.selected_thread().to_owned();
            let seen = bot.thread_seen_rows(&thread);
            (thread, seen)
        }) else {
            return;
        };
        let key = chat_key(id, &thread);
        self.make_active(id, cx);
        self.ensure_chat(&key, cx);
        cx.emit(TabOpened(id.into()));
        self.focus_active(window, cx);
        if let Some(view) = self.chats.get(&key).cloned() {
            let count = view.read(cx).bot_rows(cx).len();
            if previous_seen > 0 {
                view.update(cx, |chat, cx| chat.bot_unread_after(previous_seen, cx));
            } else {
                view.update(cx, |chat, cx| chat.bot_clear_unread(cx));
            }
            self.pending_unread.remove(&key);
            if (count > 0 || previous_seen == 0)
                && let Some(bot) = self.roster.get_mut(id)
            {
                bot.set_thread_seen_rows(&thread, count);
                if let Some(thread) = bot.thread_mut(&thread) {
                    thread.unread = 0;
                }
            }
        } else if previous_seen > 0 {
            self.pending_unread.insert(key, previous_seen);
        }
        self.save(cx);
    }
    /// Makes `id` the active Bot: on a switch, saves the previous Bot's
    /// state, restores `id`'s panel view, and drops the previous Bot's files
    /// and habits so nothing acts on them while `id`'s reload.
    pub(super) fn make_active(&mut self, id: &str, cx: &mut Context<Self>) {
        self.active_room = None;
        self.room_editor = None;
        self.room_delete = None;
        self.room_error = None;
        let switched = self.active.as_deref() != Some(id);
        if switched {
            self.save_open_file(cx);
            self.pause_changes(cx);
            self.remember_panel_view();
            self.restore_panel_view(id, cx);
            self.details.update(cx, |details, cx| details.reset(cx));
            self.fields.retain(|k, _| k.starts_with("file:"));
            self.files = None;
            self.habits.clear();
            self.memory_adding = false;
            self.memory_edit = None;
            self.memory_tab = memory_ui::MemoryTab::Facts;
            self.memory_history.clear();
            self.memory_history_total = 0;
            self.memory_history_loading = false;
            self.memory_reverting.clear();
            self.settings = None;
            self.profile = None;
            self.profile_restore = None;
        }
        self.active = Some(id.into());
        // A refresh may have evicted a restored document's body meanwhile.
        if switched
            && let Some(Route::Document(document)) = self.route.clone()
            && !self.work.documents.contains_key(&document)
        {
            self.open_document(&document, cx);
        }
        self.reload_files(id, cx);
    }
    pub(crate) fn focus_active(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_room.is_some() && self.settings.is_none() {
            let focus = self.room_composer.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        } else if self.settings.is_none()
            && let Some(chat) = self.chat()
        {
            window.focus(&chat.read(cx).input.focus_handle(cx), cx);
        } else {
            window.focus(&self.settings_focus, cx);
        }
    }
    pub(crate) fn close(&mut self, cx: &mut Context<Self>) {
        self.save_open_file(cx);
        self.pause_changes(cx);
        self.hide_html(cx);
        self.remember_panel_view();
        self.active_room = None;
        self.room_rows = None;
        self.room_loading = None;
        self.room_editor = None;
        self.room_delete = None;
        self.room_error = None;
        if self.active.take().is_some() {
            self.details.update(cx, |details, cx| details.reset(cx));
            self.settings = None;
            self.profile = None;
            self.profile_restore = None;
            self.picker = None;
            self.save(cx);
        }
    }
    pub(crate) fn dismiss_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.template_import.take().is_some() {
            cx.notify();
            return true;
        }
        if self.profile.is_some() {
            self.close_profile(window, cx);
            return true;
        }
        if self.picker.take().is_some() || self.menu.take().is_some() {
            cx.notify();
            return true;
        }
        if self.settings.take().is_none() {
            return false;
        }
        self.save_open_file(cx);
        if let Some(chat) = self.chat() {
            window.focus(&chat.read(cx).input.focus_handle(cx), cx);
        }
        cx.notify();
        true
    }
    /// Creates a new Bot. New Bots are born without assigned projects and
    /// start in their own workspace; projects can be added later from the
    /// Bot's settings or patch.
    pub(crate) fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.roster.create(Vec::new()).id.clone();
        self.save(cx);
        self.open(&id, window, cx);
        self.settings = Some(SettingsSection::General);
        window.focus(&self.settings_focus, cx);
        self.changed(cx);
    }
    /// Stands in for a chat that is still loading or failed to open, so
    /// opening a Bot never lands on a blank pane: its avatar and name breathe
    /// as skeletons while the history loads, and a failure offers a retry.
    fn chat_pending(&self, bot: &Bot, cx: &mut Context<Self>) -> AnyElement {
        let id = bot.selected_key();
        let loading = self.loading_chats.contains(&id);
        let problem = self.machine_problem(bot, cx);
        let selector = if problem.is_some() {
            "bot-chat-machine-problem"
        } else {
            "bot-chat-pending"
        };
        let error = problem.or(self.error.clone());
        div()
            .flex_1()
            .min_h_0()
            .px_8()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .child(avatar::avatar(&bot.mascot, bot.color, "idle", 48., false))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(content(0.8))
                    .child(bot.label()),
            )
            .when(loading, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(8.))
                        .child(crate::primitives::skeleton("bot-chat-loading-a", 280., 12.))
                        .child(crate::primitives::skeleton("bot-chat-loading-b", 216., 12.)),
                )
            })
            .when(!loading, |d| {
                let mut d = d.child(
                    div()
                        .debug_selector(move || selector.into())
                        .max_w(px(384.))
                        .text_center()
                        .text_size(px(13.))
                        .line_height(px(21.))
                        .text_color(content(0.5))
                        .child(
                            error
                                .clone()
                                .unwrap_or_else(|| "Opening the conversation…".into()),
                        ),
                );
                if error.is_some() {
                    d = d.child(
                        crate::settings::widgets::secondary_button(
                            "bot-chat-retry",
                            "Try again",
                            false,
                            false,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.error = None;
                            this.ensure_chat(&id, cx);
                            cx.notify();
                        })),
                    );
                }
                d
            })
            .into_any_element()
    }
    fn reload_files(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.active.as_deref() != Some(id) {
            return;
        }
        self.file_load_revision += 1;
        let revision = self.file_load_revision;
        let Some(bot) = self.roster.get(id).cloned() else {
            return;
        };
        let root = self.root.clone();
        let id = id.to_string();
        let work = cx.background_executor().spawn(async move {
            let files = bot::load_files(&root, &bot)?;
            let habits = habits::load(&root, &bot.id)?;
            let history = bot::memory::history(&root, &bot.id, None, 50).unwrap_or_default();
            Ok::<_, String>((files, habits, history))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.active.as_deref() == Some(&id) && this.file_load_revision == revision {
                    match result {
                        Ok((files, habits, history)) => {
                            this.files = Some(files);
                            this.habits = habits;
                            this.memory_history = history.revisions;
                            this.memory_history_total = history.total;
                            this.memory_history_loading = false;
                        }
                        Err(error) => this.error = Some(error),
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }
    /// Original navigation lists every Bot, before the projects. The unified
    /// sidebar lists every Bot too, through `sidebar_rail`; project
    /// assignment stays internal Bot data and never filters the navigation.
    pub(crate) fn project_navigation_rail(
        &mut self,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.rail_impl(None, true, compact, true, "", false, cx)
    }
    /// The unified sidebar lists every Bot regardless of the active project;
    /// the Shell renders the section heading itself. The column's search
    /// field and Unread tab filter the roster like they filter threads.
    pub(crate) fn sidebar_rail(
        &mut self,
        query: &str,
        unread_only: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.rail_impl(None, false, false, false, query, unread_only, cx)
    }

    /// A Bot's unseen assistant replies. Like BotRailSection, an open Bot
    /// has already seen them; activity belongs on the mascot, rather than an
    /// idle dot at the end of every row.
    pub(crate) fn bot_unread(&self, bot: &Bot, cx: &App) -> usize {
        bot.live_threads()
            .map(|thread| self.thread_unread(bot, &thread.id, cx))
            .sum()
    }

    /// Bots with unseen replies, summed for the sidebar's Unread badge.
    pub(crate) fn unread_count(&self, cx: &App) -> usize {
        if !self.prefs.bots {
            return 0;
        }
        self.roster
            .bots
            .iter()
            .filter(|m| !m.archived)
            .map(|m| self.bot_unread(m, cx))
            .sum()
    }

    #[allow(clippy::too_many_arguments)]
    fn rail_impl(
        &mut self,
        project: Option<String>,
        original: bool,
        compact: bool,
        show_heading: bool,
        query: &str,
        unread_only: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.prefs.bots {
            return div().into_any_element();
        }
        if !original {
            return self.unified_rails(query, unread_only, cx);
        }
        let query = query.trim().to_lowercase();
        let filtering = !query.is_empty() || unread_only;
        let roster: Vec<_> = self
            .roster
            .bots
            .iter()
            .filter(|m| !m.archived && project.as_ref().is_none_or(|p| m.works_on(&self.root, p)))
            .filter(|m| query.is_empty() || m.label().to_lowercase().contains(&query))
            .filter(|m| !unread_only || self.bot_unread(m, cx) > 0)
            .cloned()
            .collect();
        self.rail_ids = roster.iter().map(|m| m.id.clone()).collect();
        for bot in &roster {
            self.rail_bounds.entry(bot.id.clone()).or_default();
        }
        let count = roster.len();
        let has = count > 0;
        if !has && compact {
            return div().into_any_element();
        }
        if filtering && !has {
            // The column's filter hid every Bot; the section heading above
            // still offers New bot.
            return div().into_any_element();
        }
        let heading = div()
            .h(px(30.))
            .pl(px(10.))
            .pr_3()
            .pt_1()
            .pb(px(6.))
            .flex()
            .items_center()
            .gap_1()
            .when(compact, |d| d.px(px(14.)))
            .when(!compact, |d| {
                d.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px_1()
                        .text_size(px(12.))
                        .line_height(px(20.))
                        .text_color(content(0.5))
                        .child("Bots"),
                )
            })
            .when(has, |d| {
                d.when(!compact, |d| {
                    d.child(
                        icon_button("team-packs-button", "Team packs", "package")
                            .debug_selector(|| "sidebar-team-packs".into())
                            .size(px(20.))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|this, _, w, cx| {
                                cx.stop_propagation();
                                this.open_creator(CreatorTab::Packs, w, cx);
                            })),
                    )
                    .child(
                        icon_button("describe-bot-button", "Describe your Bot", "sparkles")
                            .debug_selector(|| "sidebar-describe-bot".into())
                            .size(px(20.))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|this, _, w, cx| {
                                cx.stop_propagation();
                                this.open_creator(CreatorTab::Describe, w, cx);
                            })),
                    )
                })
                .child(
                    icon_button("new-bot", "New bot", "plus")
                        .debug_selector(|| "sidebar-bot-button".into())
                        .size(px(20.))
                        .on_click(cx.listener(move |this, _, w, cx| this.create(w, cx))),
                )
            });
        div()
            .when(!compact, |d| d.pb_2())
            .when(compact, |d| {
                d.w_full().flex().flex_col().items_center().gap(px(6.))
            })
            .when(!compact, |d| {
                d.child(self.rooms_section(&query, unread_only, cx))
            })
            .when(!compact && show_heading, |d| d.child(heading))
            .when(!has && filtering, |d| {
                // Unified only: the classic rail returned early above. The
                // section heading still offers New bot.
                d.child(
                    crate::primitives::EmptyState::new(
                        "search",
                        "No bots match",
                        "Try another name or clear the search and activity filters.",
                    )
                    .compact()
                    .action(
                        crate::primitives::action_button(
                            "bots-empty-clear",
                            "Clear filters",
                            true,
                            cx.listener(|_, _, _, cx| cx.emit(ClearSearch)),
                        )
                        .debug_selector(|| "bots-empty-clear".into()),
                    )
                    .build(),
                )
            })
            .when(!has && !filtering, |d| {
                d.child(
                    crate::primitives::EmptyState::new(
                        "bot",
                        "No bots yet",
                        "Create a Bot to keep a teammate with its own memory and workspace.",
                    )
                    .compact()
                    .action(
                        crate::primitives::action_button(
                            "new-bot-row",
                            "New Bot",
                            true,
                            cx.listener(move |this, _, w, cx| this.create(w, cx)),
                        )
                        .debug_selector(|| "new-bot".into()),
                    )
                    .action(
                        crate::primitives::action_button(
                            "describe-bot-row",
                            "Describe your Bot",
                            false,
                            cx.listener(|this, _, w, cx| {
                                this.open_creator(CreatorTab::Describe, w, cx)
                            }),
                        )
                        .debug_selector(|| "describe-bot".into()),
                    )
                    .action(
                        crate::primitives::action_button(
                            "team-packs-row",
                            "Team packs",
                            false,
                            cx.listener(|this, _, w, cx| {
                                this.open_creator(CreatorTab::Packs, w, cx)
                            }),
                        )
                        .debug_selector(|| "team-packs".into()),
                    )
                    .build(),
                )
            })
            .children(roster.into_iter().enumerate().map(|(index, bot)| {
                let row = self.rail_row(&bot, index, count, compact, cx);
                // The icon-only rail has no room for a chat list.
                match (!compact)
                    .then(|| self.chat_list(&bot, &query, cx))
                    .flatten()
                {
                    Some(chats) => div().child(row).child(chats).into_any_element(),
                    None => row,
                }
            }))
            .when(self.current().is_none(), |d| {
                d.children(self.options_surface(cx))
                    .children(self.background_modal())
            })
            .into_any_element()
    }

    /// The pinned Bot shown in the centred hero card above the roster,
    /// matching the column's current search and Unread filter.
    fn hero_bot(&self, query: &str, unread_only: bool, cx: &App) -> Option<Bot> {
        let category_names: HashMap<&str, String> = self
            .roster
            .categories
            .iter()
            .map(|category| (category.id.as_str(), category.name.to_lowercase()))
            .collect();
        self.roster
            .bots
            .iter()
            .filter(|m| !m.archived && m.pinned)
            .filter(|m| {
                if query.is_empty() {
                    return true;
                }
                let category = m
                    .category
                    .as_deref()
                    .and_then(|id| category_names.get(id))
                    .map(String::as_str)
                    .unwrap_or_default();
                m.label().to_lowercase().contains(query)
                    || m.role.to_lowercase().contains(query)
                    || category.contains(query)
                    || Self::chat_matches(m, query)
            })
            .find(|m| !unread_only || self.bot_unread(m, cx) > 0)
            .cloned()
    }

    /// The centred pinned Bot hero card, if any pinned Bot matches.
    pub(super) fn pinned_hero_for(
        &mut self,
        query: &str,
        unread_only: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let bot = self.hero_bot(query, unread_only, cx)?;
        let hero = self.rail_hero(&bot, cx);
        let chats = self.chat_list(&bot, &query.trim().to_lowercase(), cx);
        Some(match chats {
            Some(chats) => div()
                .child(hero)
                .child(div().px_2().child(chats))
                .into_any_element(),
            None => hero,
        })
    }

    /// Clean one-line preview of the Bot's latest message for its sidebar row.
    fn rail_preview(&self, bot: &Bot, cx: &App) -> Option<String> {
        let view = self.selected_chat(&bot.id)?;
        let chat = view.read(cx);
        let preview = chat.bot_rows(cx).iter().rev().find_map(|row| {
            if row.role == "bot-card" {
                let value: serde_json::Value = serde_json::from_str(&row.text).ok()?;
                let text = match value["type"].as_str() {
                    Some("delegation") => value["text"].as_str().map(str::to_owned),
                    Some("delegation-reply") => {
                        value["text"].as_str().map(|text| format!("↩ {text}"))
                    }
                    _ => None,
                }?;
                return Some(text);
            }
            if matches!(
                row.role.as_str(),
                "bot-card"
                    | "bot-system"
                    | "bot-launch"
                    | "bot-document"
                    | "bot-note"
                    | "tool"
                    | "reasoning"
            ) || row.text.trim().is_empty()
            {
                return None;
            }
            Some(row.text.clone())
        });
        preview
            .map(|text| crate::preview_text::plain_preview(&text, 120))
            .filter(|text| !text.is_empty())
    }

    /// The pinned Bot's centred hero card: a 112px graphite tile with the
    /// 64px live avatar and the Bot's name under it. Hover exposes the
    /// same pin/options actions as the compact rows; clicking opens the chat.
    fn rail_hero(&mut self, bot: &Bot, cx: &mut Context<Self>) -> AnyElement {
        let active = self.active.as_deref() == Some(&bot.id);
        let state = self.bot_state_of(&bot.id, cx);
        let unread = self.bot_unread(bot, cx);
        let avatar_state = if state == "idle" && unread > 0 {
            "unread"
        } else {
            state
        };
        let role = bot.role.trim().to_string();
        let mut label = format!("{}, {state}", bot.label());
        if bot.pinned {
            label.push_str(", pinned");
        }
        if unread > 0 {
            label.push_str(&format!(
                ", {unread} new {}",
                if unread == 1 { "reply" } else { "replies" }
            ));
        }
        let id = bot.id.clone();
        let options = id.clone();
        let context = id.clone();
        let drag = id.clone();
        let open_id = id.clone();
        let pin_id = id.clone();
        let key_id = id.clone();
        let key_pin_id = id.clone();
        let slot = self.rail_bounds.entry(id.clone()).or_default().clone();
        div()
            .id(SharedString::from(format!("bot-hero-{id}")))
            .debug_selector({
                let id = id.clone();
                move || format!("bot-rail-{id}")
            })
            .group("bot-rail-row")
            .role(Role::Button)
            .aria_label(label)
            .aria_selected(active)
            .focusable()
            .tab_stop(true)
            .relative()
            .mx_2()
            .mb_2()
            .rounded_2xl()
            .hover(|s| s.bg(content(0.035)))
            .child(
                div()
                    .debug_selector(|| "bot-pinned-hero".into())
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .pt_1()
                    .pb_2()
                    .child(
                        div()
                            .debug_selector(|| "bot-rail-pinned".into())
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .debug_selector(|| "bot-hero-tile".into())
                                    .size(px(112.))
                                    .relative()
                                    .rounded(px(16.))
                                    .bg(content(0.07))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(avatar::avatar(
                                        &bot.mascot,
                                        bot.color,
                                        avatar_state,
                                        64.,
                                        false,
                                    ))
                                    .when(bot.pinned, |d| {
                                        d.child(
                                            div()
                                                .debug_selector({
                                                    let id = id.clone();
                                                    move || format!("bot-rail-pin-{id}")
                                                })
                                                .absolute()
                                                .top(px(8.))
                                                .right(px(8.))
                                                .flex()
                                                .items_center()
                                                .child(icon("pin", 11.).text_color(content(0.55))),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .debug_selector({
                                        let id = id.clone();
                                        move || format!("bot-hero-name-{id}")
                                    })
                                    .max_w(px(180.))
                                    .truncate()
                                    .text_size(px(13.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(content(1.))
                                    .child(bot.label()),
                            )
                            .when(!role.is_empty(), |d| {
                                d.child(
                                    div()
                                        .debug_selector({
                                            let id = id.clone();
                                            move || format!("bot-hero-role-{id}")
                                        })
                                        .h(px(18.))
                                        .max_w(px(150.))
                                        .px(px(7.))
                                        .rounded_full()
                                        .bg(content(0.07))
                                        .flex()
                                        .items_center()
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(px(10.5))
                                                .text_color(content(0.55))
                                                .child(role.clone()),
                                        ),
                                )
                            })
                            .children(self.computer_mark(bot, cx)),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .top(px(8.))
                    .right(px(8.))
                    .invisible()
                    .group_hover("bot-rail-row", |s| s.visible())
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(
                        div()
                            .id(SharedString::from(format!("bot-pin-toggle-{id}")))
                            .debug_selector({
                                let id = id.clone();
                                move || format!("bot-rail-pin-toggle-{id}")
                            })
                            .role(Role::Button)
                            .aria_label("Unpin bot")
                            .cursor_pointer()
                            .size(px(24.))
                            .rounded_md()
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|s| s.bg(content(0.1)))
                            .child(icon("pin-off", 13.).text_color(content(0.55)))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.toggle_pin(&pin_id, cx);
                            })),
                    )
                    .child(
                        icon_button("bot-options", "Bot options", "more-horizontal")
                            .debug_selector({
                                let id = id.clone();
                                move || format!("bot-rail-options-{id}")
                            })
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, w, cx| {
                                cx.stop_propagation();
                                this.open_options(&options, None, w, cx);
                            })),
                    ),
            )
            .child(slot.probe())
            .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, w, cx| {
                let key = event.keystroke.key.to_ascii_lowercase();
                if key == "enter" || key == "space" {
                    this.open(&key_id, w, cx);
                    cx.stop_propagation();
                } else if key == "p" {
                    this.toggle_pin(&key_pin_id, cx);
                    cx.stop_propagation();
                } else if key == "f10" || key == "contextmenu" {
                    this.open_options(&key_id, None, w, cx);
                    cx.stop_propagation();
                }
            }))
            .on_click(cx.listener(move |this, _, w, cx| {
                if std::mem::take(&mut this.skip_click) {
                    return;
                }
                this.open(&open_id, w, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, w, cx| {
                    this.open_options(&context, Some(event.position), w, cx)
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, _| {
                    this.skip_click = false;
                    this.drag = Some((drag.clone(), event.position, None));
                }),
            )
            .into_any_element()
    }

    /// The Bots column in the unified sidebar: pinned Bots first, then each
    /// category (collapsible, persisted in the roster) and Uncategorized last.
    fn unified_rails(
        &mut self,
        query: &str,
        unread_only: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let query = query.trim().to_lowercase();
        let filtering = !query.is_empty() || unread_only;
        let categories = self.roster.categories.clone();
        let category_names: HashMap<String, String> = categories
            .iter()
            .map(|category| (category.id.clone(), category.name.to_lowercase()))
            .collect();
        let roster: Vec<Bot> = self
            .roster
            .bots
            .iter()
            .filter(|m| !m.archived)
            .filter(|m| {
                if query.is_empty() {
                    return true;
                }
                let category = m
                    .category
                    .as_deref()
                    .and_then(|id| category_names.get(id))
                    .map(String::as_str)
                    .unwrap_or_default();
                m.label().to_lowercase().contains(&query)
                    || m.role.to_lowercase().contains(&query)
                    || category.contains(&query)
                    || Self::chat_matches(m, &query)
            })
            .filter(|m| !unread_only || self.bot_unread(m, cx) > 0)
            .cloned()
            .collect();
        self.rail_ids = roster.iter().map(|m| m.id.clone()).collect();
        for bot in &roster {
            self.rail_bounds.entry(bot.id.clone()).or_default();
        }
        let has = !roster.is_empty();
        let hero_id = self.hero_bot(&query, unread_only, cx).map(|m| m.id);
        let pinned: Vec<Bot> = roster
            .iter()
            .filter(|m| m.pinned && Some(&m.id) != hero_id.as_ref())
            .cloned()
            .collect();
        let unpinned: Vec<Bot> = roster.iter().filter(|m| !m.pinned).cloned().collect();
        let mut groups: Vec<(bot::BotCategory, Vec<Bot>)> = Vec::new();
        for category in &categories {
            let members: Vec<Bot> = unpinned
                .iter()
                .filter(|m| m.category.as_deref() == Some(category.id.as_str()))
                .cloned()
                .collect();
            if filtering && members.is_empty() {
                continue;
            }
            groups.push((category.clone(), members));
        }
        let known: HashSet<&str> = categories.iter().map(|c| c.id.as_str()).collect();
        let uncategorized: Vec<Bot> = unpinned
            .iter()
            .filter(|m| m.category.as_deref().is_none_or(|id| !known.contains(id)))
            .cloned()
            .collect();
        let show_uncategorized =
            !categories.is_empty() && (!uncategorized.is_empty() || !filtering);
        let mut column = div().px_2().pb_3();
        // Rooms sit alongside Pinned and the categories, above the Bot list.
        column = column.child(self.rooms_section(&query, unread_only, cx));
        if !has {
            if filtering {
                column = column.child(
                    crate::primitives::EmptyState::new(
                        "search",
                        "No bots match",
                        "Try another name or clear the search and activity filters.",
                    )
                    .compact()
                    .action(
                        crate::primitives::action_button(
                            "bots-empty-clear",
                            "Clear filters",
                            true,
                            cx.listener(|_, _, _, cx| cx.emit(ClearSearch)),
                        )
                        .debug_selector(|| "bots-empty-clear".into()),
                    )
                    .build(),
                );
            } else {
                column = column.child(
                    crate::primitives::EmptyState::new(
                        "bot",
                        "No bots yet",
                        "Create a Bot to keep a teammate with its own memory and workspace.",
                    )
                    .compact()
                    .action(
                        crate::primitives::action_button(
                            "new-bot-row",
                            "New Bot",
                            true,
                            cx.listener(move |this, _, w, cx| this.create(w, cx)),
                        )
                        .debug_selector(|| "new-bot".into()),
                    )
                    .action(
                        crate::primitives::action_button(
                            "describe-bot-row",
                            "Describe your Bot",
                            false,
                            cx.listener(|this, _, w, cx| {
                                this.open_creator(CreatorTab::Describe, w, cx)
                            }),
                        )
                        .debug_selector(|| "describe-bot".into()),
                    )
                    .action(
                        crate::primitives::action_button(
                            "team-packs-row",
                            "Team packs",
                            false,
                            cx.listener(|this, _, w, cx| {
                                this.open_creator(CreatorTab::Packs, w, cx)
                            }),
                        )
                        .debug_selector(|| "team-packs".into()),
                    )
                    .build(),
                );
            }
        }
        if !pinned.is_empty() {
            column = column
                .child(
                    div()
                        .debug_selector(|| "bot-rail-pinned".into())
                        .h(px(26.))
                        .px_2()
                        .mt(px(2.))
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_size(px(11.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(content(0.5))
                        .child(icon("pin", 12.).text_color(content(0.45)))
                        .child(div().flex_1().child("Pinned"))
                        .child(
                            div()
                                .debug_selector(|| "bot-rail-pinned-count".into())
                                .font_weight(gpui::FontWeight::NORMAL)
                                .text_color(content(0.35))
                                .child(pinned.len().to_string()),
                        ),
                )
                .children(pinned.iter().map(|bot| self.rail_entry(bot, &query, cx)));
        }
        for (category, members) in groups {
            let collapsed = category.collapsed && !filtering;
            column = column
                .child(self.category_header(&category, members.len(), collapsed, cx))
                .children(
                    members
                        .iter()
                        .filter(|_| !collapsed)
                        .map(|bot| self.rail_entry(bot, &query, cx)),
                );
        }
        if categories.is_empty() {
            // Without categories every unpinned Bot is simply listed; the
            // Uncategorized header only carries meaning once groups exist.
            column = column.children(unpinned.iter().map(|bot| self.rail_entry(bot, &query, cx)));
        } else if show_uncategorized {
            column = column
                .child(
                    div()
                        .debug_selector(|| "bot-rail-uncategorized".into())
                        .h(px(26.))
                        .px_2()
                        .mt(px(2.))
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_size(px(11.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(content(0.5))
                        .child(icon("folder-01", 13.).text_color(content(0.45)))
                        .child(div().flex_1().child("Uncategorized"))
                        .child(
                            div()
                                .debug_selector(|| "bot-rail-uncategorized-count".into())
                                .font_weight(gpui::FontWeight::NORMAL)
                                .text_color(content(0.35))
                                .child(uncategorized.len().to_string()),
                        ),
                )
                .children(
                    uncategorized
                        .iter()
                        .map(|bot| self.rail_entry(bot, &query, cx)),
                );
        }
        column
            .when(self.current().is_none(), |d| {
                d.children(self.options_surface(cx))
                    .children(self.picker_surface(cx))
                    .children(self.background_modal())
            })
            .into_any_element()
    }

    /// One category header in the Bots column: a collapse toggle with its
    /// count, a hover options menu and right-click/keyboard access to rename,
    /// reorder and delete.
    fn category_header(
        &mut self,
        category: &bot::BotCategory,
        count: usize,
        collapsed: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = category.id.clone();
        let name = category.name.clone();
        let label = format!(
            "{name}, {count} {}",
            if count == 1 { "bot" } else { "bots" }
        );
        let slot = self.category_bounds.entry(id.clone()).or_default().clone();
        let toggle_id = id.clone();
        let menu_id = id.clone();
        let key_id = id.clone();
        let menu_button_id = id.clone();
        let add_id = id.clone();
        let count_selector = format!("bot-category-count-{id}");
        let menu_selector = format!("bot-category-menu-{id}");
        div()
            .id(SharedString::from(format!("bot-category-{id}")))
            .debug_selector({
                let id = id.clone();
                move || format!("bot-category-{id}")
            })
            .group("bot-category-header")
            .mt(px(2.))
            .mb(px(4.))
            .h(px(28.))
            .rounded_md()
            .flex()
            .items_center()
            .hover(|s| s.bg(content(0.05)))
            .child(
                div()
                    .id(SharedString::from(format!("bot-category-toggle-{id}")))
                    .debug_selector({
                        let id = id.clone();
                        move || format!("bot-category-toggle-{id}")
                    })
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .aria_expanded(!collapsed)
                    .focusable()
                    .tab_stop(true)
                    .cursor_pointer()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pl(px(6.))
                    .pr_1()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(content(0.58))
                    .hover(|s| s.text_color(content(0.95)))
                    .child(
                        icon(
                            if collapsed {
                                "chevron-right"
                            } else {
                                "chevron-down"
                            },
                            12.,
                        )
                        .text_color(content(0.4)),
                    )
                    .child(icon("folder-01", 13.).text_color(content(0.45)))
                    .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                    .child(
                        div()
                            .debug_selector(move || count_selector.clone())
                            .text_size(px(11.))
                            .font_weight(gpui::FontWeight::NORMAL)
                            .text_color(content(0.35))
                            .child(count.to_string()),
                    )
                    .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, w, cx| {
                        let key = event.keystroke.key.to_ascii_lowercase();
                        if key == "enter" || key == "space" {
                            this.toggle_category_collapsed(&key_id, cx);
                            cx.stop_propagation();
                        } else if key == "f10"
                            || key == "contextmenu"
                            || (key == "m" && event.keystroke.modifiers.shift)
                        {
                            this.open_category_menu(&key_id, None, w, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_category_collapsed(&toggle_id, cx);
                    })),
            )
            .child(
                div()
                    .id(SharedString::from(format!("bot-category-add-{id}")))
                    .debug_selector({
                        let id = id.clone();
                        move || format!("bot-category-add-{id}")
                    })
                    .role(Role::Button)
                    .aria_label(format!("New bot in {name}"))
                    .cursor_pointer()
                    .size(px(22.))
                    .rounded_md()
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|s| s.bg(content(0.1)))
                    .child(icon("plus", 12.).text_color(content(0.45)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, w, cx| {
                        cx.stop_propagation();
                        this.create_in_category(&add_id, w, cx);
                    })),
            )
            .child(
                icon_button("bot-category-menu", "Category options", "more-horizontal")
                    .debug_selector(move || menu_selector.clone())
                    .size(px(22.))
                    .mr(px(2.))
                    .invisible()
                    .group_hover("bot-category-header", |s| s.visible())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, e: &gpui::ClickEvent, w, cx| {
                        cx.stop_propagation();
                        let at = e.position();
                        this.open_category_menu(&menu_button_id, Some(at), w, cx);
                    })),
            )
            .child(slot.probe())
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, w, cx| {
                    this.open_category_menu(&menu_id, Some(event.position), w, cx);
                }),
            )
            .into_any_element()
    }

    /// The context line under a Bot card's name: what the Bot is doing right
    /// now wins; otherwise its last activity, then the project it works on.
    /// OpenBot's rows read at a glance because the second line always answers
    /// "what is this Bot up to?".
    fn rail_subtitle(state: &str, preview: Option<&str>, project: Option<&str>) -> String {
        match state {
            "thinking" => "Thinking…".into(),
            "working" => "Responding…".into(),
            "waiting" => "Needs your approval".into(),
            "blocked" => "Usage limit reached".into(),
            _ => preview
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
                .or_else(|| project.map(str::to_owned))
                .unwrap_or_else(|| "No activity yet".into()),
        }
    }

    /// One Bot row in the original (classic) project rail: a compact 32px
    /// row with a 16px avatar, the name, and the unread count swapped for
    /// the options action on hover. Compact mode keeps the row at icon
    /// size; the unified sidebar leads with [`Bots::rail_card`] instead.
    fn rail_row(
        &mut self,
        bot: &Bot,
        index: usize,
        count: usize,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = self.active.as_deref() == Some(&bot.id);
        let state = self.bot_state_of(&bot.id, cx);
        let unread = self.bot_unread(bot, cx);
        let label = if unread == 0 {
            format!("{}, {state}", bot.label())
        } else {
            format!(
                "{}, {state}, {unread} new {}",
                bot.label(),
                if unread == 1 { "reply" } else { "replies" }
            )
        };
        let id = bot.id.clone();
        let options = id.clone();
        let context = id.clone();
        let drag = id.clone();
        let slot = self.rail_bounds[&id].clone();
        div()
            .id(SharedString::from(format!("bot-rail-{id}")))
            .debug_selector({
                let id = id.clone();
                move || format!("bot-rail-{id}")
            })
            .group("bot-rail-row")
            .role(Role::Button)
            .aria_label(label)
            .h(px(32.))
            .when(!compact, |d| d.ml(px(6.)).mr_2())
            .when(!compact && index + 1 < count, |d| d.mb_px())
            .when(compact, |d| d.w(px(32.)))
            .px_2()
            .rounded_md()
            .relative()
            .flex()
            .items_center()
            .gap_2()
            .opacity(if active { 1. } else { 0.65 })
            .when(active, |d| d.bg(content(0.1)))
            .hover(|s| s.bg(content(0.08)).opacity(1.))
            .child(
                div()
                    .size(px(16.))
                    .relative()
                    .flex_shrink_0()
                    .child(avatar::avatar(&bot.mascot, bot.color, state, 16., false))
                    .child(
                        div()
                            .absolute()
                            .right(px(-2.))
                            .top(px(-2.))
                            .size(px(6.))
                            .rounded_full()
                            .border_1()
                            .border_color(rgb(crate::right_panel::BACKGROUND_BASE))
                            .bg(floating::status_fill(state, bot.color)),
                    ),
            )
            .when(!compact, |d| {
                d.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .when(unread > 0, |d| d.pr(px(24.)))
                        .group_hover("bot-rail-row", |s| s.pr(px(24.)))
                        .text_size(px(14.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(bot.label()),
                )
                .children(self.computer_mark(bot, cx))
            })
            .when(unread > 0 && !compact, |d| {
                d.child(
                    div()
                        .absolute()
                        .right_1()
                        .top(px(4.))
                        .size(px(24.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .group_hover("bot-rail-row", |s| s.invisible())
                        .child(
                            div()
                                .debug_selector({
                                    let id = bot.id.clone();
                                    move || format!("bot-rail-unread-{id}")
                                })
                                .h(px(16.))
                                .min_w(px(16.))
                                .px_1()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(10.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(rgb(0xffffff))
                                .child(if unread > 99 {
                                    "99+".into()
                                } else {
                                    unread.to_string()
                                })
                                .rounded_full()
                                .bg(accent_color()),
                        ),
                )
            })
            .when(!compact, |d| {
                d.child(
                    div()
                        .absolute()
                        .right_1()
                        .top(px(4.))
                        .invisible()
                        .group_hover("bot-rail-row", |s| s.visible())
                        .child(
                            icon_button("bot-options", "Bot options", "more-horizontal")
                                .debug_selector({
                                    let id = bot.id.clone();
                                    move || format!("bot-rail-options-{id}")
                                })
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    cx.stop_propagation();
                                    this.open_options(&options, None, w, cx);
                                })),
                        ),
                )
            })
            .child(slot.probe())
            .on_click(cx.listener(move |this, _, w, cx| {
                if std::mem::take(&mut this.skip_click) {
                    return;
                }
                this.open(&id, w, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, w, cx| {
                    this.open_options(&context, Some(event.position), w, cx)
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, _| {
                    this.skip_click = false;
                    this.drag = Some((drag.clone(), event.position, None));
                }),
            )
            .into_any_element()
    }

    /// A Bot's card with its chats under it.
    fn rail_entry(&mut self, bot: &Bot, query: &str, cx: &mut Context<Self>) -> AnyElement {
        let card = self.rail_card(bot, cx);
        match self.chat_list(bot, query, cx) {
            Some(chats) => div().w_full().child(card).child(chats).into_any_element(),
            None => card,
        }
    }

    /// One Bot card in the unified sidebar, OpenBot-style: Bots are the
    /// section's protagonists. A 38px avatar leads a two-line row —
    /// the name in bold ink over a muted context line (what the Bot is
    /// doing, its last activity or its project) — with the relative time
    /// and the unread count at the trailing edge; hover swaps the count
    /// for the options action. The classic rail keeps [`Bots::rail_row`].
    fn rail_card(&mut self, bot: &Bot, cx: &mut Context<Self>) -> AnyElement {
        let active = self.active.as_deref() == Some(&bot.id);
        let state = self.bot_state_of(&bot.id, cx);
        let updated_at = self
            .bot_chats(&bot.id)
            .map(|(_, chat)| chat.read(cx).summary.updated_at)
            .max()
            .unwrap_or(0);
        let preview = self.rail_preview(bot, cx);
        let unread = self.bot_unread(bot, cx);
        let avatar_state = if state == "idle" && unread > 0 {
            "unread"
        } else {
            state
        };
        let mut label = format!("{}, {state}", bot.label());
        if bot.pinned {
            label.push_str(", pinned");
        }
        if unread > 0 {
            label.push_str(&format!(
                ", {unread} new {}",
                if unread == 1 { "reply" } else { "replies" }
            ));
        }
        let category = self
            .roster
            .category_name(bot.category.as_deref())
            .map(str::to_owned);
        let project = bot.projects.first().and_then(|path| {
            std::path::Path::new(path)
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_owned)
        });
        let role = bot.role.trim().to_owned();
        let fallback = category.as_deref().or(project.as_deref());
        let subtitle = Self::rail_subtitle(state, preview.as_deref(), fallback);
        let time = (updated_at > 0)
            .then(|| crate::status::relative_time(updated_at, native_code_core::time::now_ms()));
        let semantic = crate::status::State::from_bot_state(state);
        let working = semantic.is_active();
        let reduced = cx.reduce_motion();
        let id = bot.id.clone();
        let options = id.clone();
        let context = id.clone();
        let drag = id.clone();
        let open_id = id.clone();
        let pin_id = id.clone();
        let key_id = id.clone();
        let key_pin_id = id.clone();
        let slot = self.rail_bounds[&id].clone();
        div()
            .id(SharedString::from(format!("bot-rail-{id}")))
            .debug_selector({
                let id = id.clone();
                move || format!("bot-rail-{id}")
            })
            .group("bot-rail-row")
            .role(Role::Button)
            .aria_label(label)
            .aria_selected(active)
            .focusable()
            .tab_stop(true)
            .mb(px(4.))
            .h(px(56.))
            .px(px(8.))
            .rounded_lg()
            .relative()
            .flex()
            .items_center()
            .gap(px(10.))
            .when(active, |d| d.bg(content(0.1)))
            .hover(|s| s.bg(content(if active { 0.12 } else { 0.05 })))
            .child(
                div()
                    .debug_selector({
                        let id = id.clone();
                        move || format!("bot-rail-avatar-{id}")
                    })
                    .size(px(38.))
                    .relative()
                    .flex_shrink_0()
                    .child(avatar::avatar(
                        &bot.mascot,
                        bot.color,
                        avatar_state,
                        38.,
                        false,
                    ))
                    .when(working, |d| {
                        d.child(
                            div()
                                .debug_selector({
                                    let id = id.clone();
                                    move || format!("bot-rail-status-{id}")
                                })
                                .absolute()
                                .right(px(-1.))
                                .bottom(px(-1.))
                                .size(px(10.))
                                .rounded_full()
                                .border_2()
                                .border_color(sidebar_surface())
                                .bg(floating::status_fill(state, bot.color)),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .debug_selector({
                                        let id = id.clone();
                                        move || format!("bot-rail-name-{id}")
                                    })
                                    .min_w_0()
                                    .flex_shrink_1()
                                    .truncate()
                                    .text_size(px(13.))
                                    .line_height(px(18.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(content(if active { 1. } else { 0.9 }))
                                    .child(bot.label()),
                            )
                            .when(!role.is_empty(), |d| {
                                d.child(
                                    div()
                                        .debug_selector({
                                            let id = id.clone();
                                            move || format!("bot-rail-role-{id}")
                                        })
                                        .h(px(16.))
                                        .max_w(px(88.))
                                        .min_w_0()
                                        .flex_shrink_1()
                                        .px(px(6.))
                                        .rounded_full()
                                        .bg(content(0.08))
                                        .flex()
                                        .items_center()
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(px(10.))
                                                .line_height(px(14.))
                                                .text_color(content(0.52))
                                                .child(role.clone()),
                                        ),
                                )
                            })
                            .children(self.computer_mark(bot, cx)),
                    )
                    .child(
                        div()
                            .debug_selector({
                                let id = id.clone();
                                move || format!("bot-rail-subtitle-{id}")
                            })
                            .truncate()
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(content(0.43))
                            .child(subtitle),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .h_full()
                    .w(px(54.))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(2.))
                    .child(
                        div()
                            .w_full()
                            .h(px(14.))
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(4.))
                            .when(bot.pinned, |d| {
                                d.child(
                                    div()
                                        .debug_selector({
                                            let id = id.clone();
                                            move || format!("bot-rail-pin-{id}")
                                        })
                                        .flex()
                                        .items_center()
                                        .child(icon("pin", 11.).text_color(content(0.55))),
                                )
                            })
                            .when_some(time, |d, time| {
                                d.child(
                                    div()
                                        .debug_selector({
                                            let id = id.clone();
                                            move || format!("bot-rail-time-{id}")
                                        })
                                        .text_size(px(10.5))
                                        .line_height(px(14.))
                                        .font_features(crate::status::tabular())
                                        .text_color(content(0.35))
                                        .child(time),
                                )
                            })
                            .when(working, |d| {
                                let dot_id =
                                    SharedString::from(format!("bot-rail-working-dot-{id}"));
                                d.child(
                                    div()
                                        .debug_selector({
                                            let id = id.clone();
                                            move || format!("bot-rail-working-{id}")
                                        })
                                        .child(crate::status::pulse_dot(
                                            dot_id,
                                            floating::status_fill(state, bot.color),
                                            true,
                                            reduced,
                                            6.,
                                        )),
                                )
                            }),
                    )
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(24.))
                            .when(unread > 0, |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .right(px(0.))
                                        .top(px(4.))
                                        .group_hover("bot-rail-row", |s| s.invisible())
                                        .child(
                                            div()
                                                .debug_selector({
                                                    let id = bot.id.clone();
                                                    move || format!("bot-rail-unread-{id}")
                                                })
                                                .h(px(16.))
                                                .min_w(px(16.))
                                                .px_1()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_size(px(10.))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(rgb(0xffffff))
                                                .child(if unread > 99 {
                                                    "99+".into()
                                                } else {
                                                    unread.to_string()
                                                })
                                                .rounded_full()
                                                .bg(accent_color()),
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .absolute()
                                    .right(px(0.))
                                    .top(px(0.))
                                    .invisible()
                                    .group_hover("bot-rail-row", |s| s.visible())
                                    .flex()
                                    .items_center()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("bot-pin-toggle-{id}")))
                                            .debug_selector({
                                                let id = id.clone();
                                                move || format!("bot-rail-pin-toggle-{id}")
                                            })
                                            .role(Role::Button)
                                            .aria_label(if bot.pinned {
                                                "Unpin bot"
                                            } else {
                                                "Pin bot"
                                            })
                                            .cursor_pointer()
                                            .size(px(24.))
                                            .rounded_md()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .hover(|s| s.bg(content(0.1)))
                                            .child(
                                                icon(
                                                    if bot.pinned { "pin-off" } else { "pin" },
                                                    13.,
                                                )
                                                .text_color(content(0.55)),
                                            )
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation()
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.toggle_pin(&pin_id, cx);
                                            })),
                                    )
                                    .child(
                                        icon_button(
                                            "bot-options",
                                            "Bot options",
                                            "more-horizontal",
                                        )
                                        .debug_selector({
                                            let id = bot.id.clone();
                                            move || format!("bot-rail-options-{id}")
                                        })
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .on_click(
                                            cx.listener(move |this, _, w, cx| {
                                                cx.stop_propagation();
                                                this.open_options(&options, None, w, cx);
                                            }),
                                        ),
                                    ),
                            ),
                    ),
            )
            .child(slot.probe())
            .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, w, cx| {
                let key = event.keystroke.key.to_ascii_lowercase();
                if key == "enter" || key == "space" {
                    this.open(&key_id, w, cx);
                    cx.stop_propagation();
                } else if key == "p" {
                    this.toggle_pin(&key_pin_id, cx);
                    cx.stop_propagation();
                } else if key == "f10" || key == "contextmenu" {
                    this.open_options(&key_id, None, w, cx);
                    cx.stop_propagation();
                }
            }))
            .on_click(cx.listener(move |this, _, w, cx| {
                if std::mem::take(&mut this.skip_click) {
                    return;
                }
                this.open(&open_id, w, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, w, cx| {
                    this.open_options(&context, Some(event.position), w, cx)
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, _| {
                    this.skip_click = false;
                    this.drag = Some((drag.clone(), event.position, None));
                }),
            )
            .into_any_element()
    }

    pub(crate) fn title_tab(&self, id: &str, width: f32, cx: &Context<Self>) -> Option<AnyElement> {
        self.roster.get(id).map(|bot| {
            let id = bot.id.clone();
            let close = id.clone();
            let active = self.active.as_deref() == Some(&id);
            let selector = format!("bot-title-tab-{id}");
            let group: SharedString = selector.clone().into();
            div()
                .id(SharedString::from(format!("bot-title-{id}")))
                .debug_selector(move || selector.clone())
                .role(Role::Tab)
                .aria_label(bot.label())
                .aria_selected(active)
                .h(px(TITLE_BAR_HEIGHT))
                .w(px(width))
                .flex_shrink_0()
                .relative()
                .flex()
                .items_center()
                .group(group.clone())
                .child(
                    title_tab_plate(active, false)
                        .w_full()
                        .min_w_0()
                        .pr_7()
                        .gap(px(crate::tab_tile::TAB_TILE_GAP))
                        .group_hover(group.clone(), move |s| {
                            s.opacity(1.).bg(title_tab_fill(active, true))
                        })
                        .child(crate::tab_tile::mark_tile(
                            &crate::tab_tile::TAB_TILE,
                            crate::tab_tile::Face::Neutral,
                            avatar::avatar(&bot.mascot, bot.color, "idle", 14., true),
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .h(px(20.))
                                .text_size(px(TITLE_TAB_TEXT_SIZE))
                                .text_color(content(if active { 1. } else { 0.5 }))
                                .group_hover(group.clone(), |s| s.text_color(content(1.)))
                                .child(crate::tab_label::tab_label(bot.label())),
                        ),
                )
                .child(
                    div()
                        .id("close-bot-tab")
                        .debug_selector(|| "close-bot-tab-button".into())
                        .role(Role::Button)
                        .aria_label("Close Bot tab")
                        .absolute()
                        .right_1()
                        .top(px(10.))
                        .size(px(20.))
                        .rounded_sm()
                        .flex()
                        .items_center()
                        .justify_center()
                        .opacity(0.)
                        .group_hover(group, |s| s.opacity(1.))
                        .hover(|s| s.bg(content(0.1)))
                        .child(icon("close", 12.))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            let owner = this.owner.clone();
                            let close = close.clone();
                            window.defer(cx, move |window, cx| {
                                let _ = owner.update(cx, |shell, cx| {
                                    shell.close_bot_tab(&close, window, cx)
                                });
                            });
                        })),
                )
                .on_mouse_up(
                    MouseButton::Middle,
                    cx.listener({
                        let id = id.clone();
                        move |this, _, window, cx| {
                            cx.stop_propagation();
                            let owner = this.owner.clone();
                            let id = id.clone();
                            window.defer(cx, move |window, cx| {
                                let _ = owner
                                    .update(cx, |shell, cx| shell.close_bot_tab(&id, window, cx));
                            });
                        }
                    }),
                )
                .on_click(cx.listener(move |this, _, w, cx| {
                    let owner = this.owner.clone();
                    let id = id.clone();
                    w.defer(cx, move |w, cx| {
                        let _ = owner.update(cx, |shell, cx| shell.click_bot_tab(&id, w, cx));
                    });
                }))
                .into_any_element()
        })
    }
}
impl gpui::Render for Bots {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.hide_html(cx);
        if let Some(room_id) = self.active_room.clone() {
            if let Some(group) = self.roster.group(&room_id).cloned() {
                return self.render_room(&group, window, cx);
            }
            self.active_room = None;
        }
        let Some(bot) = self.current().cloned() else {
            return div().into_any_element();
        };
        let room_editor = self.room_editor_overlay(cx);
        let room_delete = self.room_delete_overlay(cx);
        self.ensure_changes_summary(&bot, cx);
        let bg = self
            .backgrounds
            .entry(bot.id.clone())
            .or_insert_with(|| cx.new(|_| crate::project_background::ProjectBackground::default()))
            .clone();
        let empty = self.chat().is_none_or(|v| !v.read(cx).summary.has_messages);
        bg.update(cx, |bg, cx| {
            bg.configure(bot.background.clone(), empty, None, cx)
        });
        div()
            .size_full()
            .min_w_0()
            .flex()
            .relative()
            .bg(chat_surface())
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape"
                    && this
                        .template_import
                        .as_ref()
                        .is_some_and(|state| !state.busy)
                {
                    this.template_import = None;
                    cx.stop_propagation();
                    cx.notify();
                } else if event.keystroke.key == "escape" && this.room_editor.is_some() {
                    this.room_editor = None;
                    cx.stop_propagation();
                    cx.notify();
                } else if event.keystroke.key == "escape" && this.room_delete.is_some() {
                    this.room_delete = None;
                    cx.stop_propagation();
                    cx.notify();
                } else if event.keystroke.key == "escape"
                    && this.settings.is_some()
                    && this.picker.is_none()
                    && this.menu.is_none()
                    && this.profile.is_none()
                {
                    this.save_open_file(cx);
                    this.settings = None;
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .capture_any_mouse_down(|_, window, _| {
                #[cfg(target_os = "macos")]
                crate::traffic_lights::focus_content(window);
                #[cfg(not(target_os = "macos"))]
                let _ = window;
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .relative()
                    .child(bg)
                    .children(
                        self.attention_views(&bot.id, cx)
                            .into_iter()
                            .map(|view| view.update(cx, |v, cx| v.bot_attention(window, cx))),
                    )
                    .map(|d| {
                        if self.floating_shows(&bot.id, cx) {
                            d.child(self.floating_placeholder(&bot, cx))
                        } else if let Some(chat) = self.chat() {
                            d.child(div().flex_1().min_h_0().child(chat))
                        } else {
                            // Loading or failed to open: never a blank pane.
                            d.child(self.chat_pending(&bot, cx))
                        }
                    })
                    .when(!self.original_chrome, |d| d.child(self.topbar(&bot, cx))),
            )
            .children(self.settings_modal(&bot, window, cx))
            .children(self.template_modal(window, cx))
            .children(self.picker_surface(cx))
            .children(self.options_surface(cx))
            .children(self.profile_surface(cx))
            .children(self.background_modal())
            .children(room_editor)
            .children(room_delete)
            .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, _| {
                if let Some((_, start, over)) = &mut this.drag
                    && (event.position - *start).magnitude() > 5.
                {
                    this.skip_click = true;
                    *over = this.rail_bounds.iter().find_map(|(id, s)| {
                        s.get()
                            .filter(|b| b.contains(&event.position))
                            .map(|_| id.clone())
                    });
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.finish_reorder(cx);
                }),
            )
            .into_any_element()
    }
}

/// An automation keeps one card in a chat: when a fresh one is posted lower
/// down, the earlier ones leave.
fn retire_older_automation_cards(view: &Entity<Conversation>, card: &str, cx: &mut App) {
    let Ok(card) = serde_json::from_str::<serde_json::Value>(card) else {
        return;
    };
    if card["type"] != "automation" {
        return;
    }
    let Some(id) = card["id"].as_str().map(str::to_owned) else {
        return;
    };
    let older: Vec<(usize, serde_json::Value)> = view
        .read(cx)
        .bot_rows(cx)
        .iter()
        .enumerate()
        .filter(|(_, row)| row.role == "bot-card")
        .filter_map(|(index, row)| {
            let value: serde_json::Value = serde_json::from_str(&row.text).ok()?;
            (value["id"].as_str() == Some(id.as_str()) && value["dismissed"] != true)
                .then_some((index, value))
        })
        .collect();
    for (index, mut value) in older {
        value["dismissed"] = true.into();
        view.update(cx, |view, cx| {
            let _ = view.bot_patch_card(index, &id, value, cx);
        });
    }
}
