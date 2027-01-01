//! Port of src/features/settings/ui/SettingsView.tsx and
//! src/app/shell/SettingsRail.tsx: the Settings pages, their rail and the
//! breadcrumb, search and actions the inset layout puts in its title bar.
mod data;
mod keymap;
#[cfg(test)]
mod layout_tests;
mod management;
mod model;
mod notification_preferences;
mod pages;
mod palettes;
mod preferences;
pub(crate) mod skill_document;
pub(crate) mod theme_file;
pub(crate) use palettes::{PALETTES, palette};
pub(crate) mod widgets;

pub(crate) use keymap::apply as apply_keybindings;
pub(crate) use model::Section;
pub(crate) use pages::{ACCENTS, command_shortcut, swatch};
pub(crate) use preferences::{
    CHAT_TEXT_SCALE_PERCENTS, ModelChoice, Preferences, UI_SCALE_PERCENTS,
};

use crate::{
    input::{self, Input},
    popover::{Align, Anchor, AnchorSlot, Side, popover},
    theme::*,
};
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, MouseButton,
    MouseMoveEvent, Role, ScrollHandle, SharedString, Subscription, Task, Window, div, prelude::*,
    px,
};
use std::{cell::RefCell, collections::HashMap, time::Duration};

/// A session the Archive page lists.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ArchivedSession {
    pub id: i64,
    pub title: String,
    pub provider: String,
    pub updated_at: u64,
}

/// What Settings shows about the workspace around it.
#[derive(Clone, Default)]
pub(crate) struct SettingsContext {
    /// The desktop's shared remote connection and SSH setup service.
    pub remote: Option<std::sync::Arc<native_code_core::remote::Connections>>,
    /// App data folder holding the installed skills library and other data.
    pub data_dir: Option<std::path::PathBuf>,
    /// The native store shared with the Shell for budgets and pricing edits.
    pub store: Option<crate::runtime::Database>,
    /// The shared incoming-webhooks service, when the app initialized it.
    pub webhooks: Option<std::sync::Arc<native_code_core::webhooks::WebhookService>>,
    /// The shared encrypted vault service, when the app initialized it.
    pub vault: Option<std::sync::Arc<native_code_core::vault::VaultService>>,
    /// The shared per-Bot Telegram service.
    pub telegram: Option<std::sync::Arc<native_code_core::telegram::TelegramService>>,
    pub bots: Vec<BotSetting>,
    /// Global Proactivity policy and its pending/history follow-ups.
    pub proactivity: native_code_core::proactivity::Settings,
    pub proactivity_board: native_code_core::proactivity::Board,
    pub classic: bool,
    pub new_layout_boxy: bool,
    /// The selected project, or empty outside one.
    pub cwd: String,
    pub project_label: String,
    pub archived: Vec<ArchivedSession>,
    /// Projects archived from the rail, as (path, label).
    pub archived_projects: Vec<(String, String)>,
    /// Projects the Worktrees, Providers and Inbox pages offer.
    pub projects: Vec<(String, String)>,
    pub sessions: Vec<(i64, String, bool)>,
    pub quick_error: Option<String>,
    pub ask_screen_error: Option<String>,
    pub catalogs: HashMap<String, Vec<(String, String)>>,
    pub inbox_connections: HashMap<String, (bool, String)>,
    /// Mobile access, or `None` when this desktop cannot offer it.
    pub mobile: Option<native_code_core::mobile::Status>,
    /// The pairing code on show.
    pub mobile_invite: Option<native_code_core::mobile::Invite>,
    /// The shared Native Code account state (onboarding, sidebar, Settings).
    pub cloud: Option<Entity<crate::cloud_ui::CloudState>>,
}
impl PartialEq for SettingsContext {
    fn eq(&self, other: &Self) -> bool {
        match (&self.remote, &other.remote) {
            (Some(a), Some(b)) if !std::sync::Arc::ptr_eq(a, b) => return false,
            (None, Some(_)) | (Some(_), None) => return false,
            _ => {}
        }
        match (&self.webhooks, &other.webhooks) {
            (Some(a), Some(b)) if !std::sync::Arc::ptr_eq(a, b) => return false,
            (None, Some(_)) | (Some(_), None) => return false,
            _ => {}
        }
        match (&self.telegram, &other.telegram) {
            (Some(a), Some(b)) if !std::sync::Arc::ptr_eq(a, b) => return false,
            (None, Some(_)) | (Some(_), None) => return false,
            _ => {}
        }
        match (&self.vault, &other.vault) {
            (Some(a), Some(b)) if !std::sync::Arc::ptr_eq(a, b) => return false,
            (None, Some(_)) | (Some(_), None) => return false,
            _ => {}
        }
        match (&self.store, &other.store) {
            (Some(a), Some(b)) if !std::sync::Arc::ptr_eq(a, b) => return false,
            (None, Some(_)) | (Some(_), None) => return false,
            _ => {}
        }
        match (&self.cloud, &other.cloud) {
            (Some(a), Some(b)) if a != b => return false,
            (None, Some(_)) | (Some(_), None) => return false,
            _ => {}
        }
        self.data_dir == other.data_dir
            && self.bots == other.bots
            && self.proactivity == other.proactivity
            && self.proactivity_board == other.proactivity_board
            && self.classic == other.classic
            && self.new_layout_boxy == other.new_layout_boxy
            && self.cwd == other.cwd
            && self.project_label == other.project_label
            && self.archived == other.archived
            && self.archived_projects == other.archived_projects
            && self.projects == other.projects
            && self.sessions == other.sessions
            && self.quick_error == other.quick_error
            && self.ask_screen_error == other.ask_screen_error
            && self.catalogs == other.catalogs
            && self.inbox_connections == other.inbox_connections
            && self.mobile == other.mobile
            && self.mobile_invite == other.mobile_invite
    }
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BotSetting {
    pub id: String,
    pub name: String,
    pub mascot: String,
    pub color: u32,
    pub projects: Vec<String>,
    pub show: bool,
    pub folders: bool,
    pub archived: bool,
    pub heartbeat_minutes: u32,
    pub max_active_sessions: u32,
}

pub(crate) enum SettingsEvent {
    WhatsNew,
    CheckAppUpdates,
    CheckHarnessUpdates,
    ManageInboxProvider(String),
    Changed(Box<Preferences>),
    /// The Appearance page's Layout picker: true for Focused, false for Classic.
    NewLayout(bool),
    NewLayoutBoxy(bool),
    Section(Section),
    /// Navigate out of Settings to the Marketplace workspace destination.
    OpenMarketplace,
    OpenSession(i64),
    Archive(i64, bool),
    Delete(i64),
    UnarchiveProject(String),
    DeleteProject(String),
    ChooseBackground,
    /// Appearance's theme file actions: save the current theme as JSON, or
    /// load and validate one.
    ExportTheme,
    ImportTheme,
    RemoveWorktree {
        cwd: String,
        path: String,
        delete_sessions: bool,
    },
    ResetBot(String),
    /// Proactivity settings changed on its Settings page.
    Proactivity(Box<native_code_core::proactivity::Settings>),
    /// A follow-up on the board was completed, dismissed or cleared.
    ProactivityAction(crate::bots::ProactivityAction),
    /// Open the chat or source behind one follow-up.
    ProactivityOpen(String),
    /// Open the voluntary feedback dialog from Settings.
    SendFeedback,
    BotSidebar(String, bool, bool),
    BotArchive(String, bool),
    /// Portable Bot/team templates: save one Bot or the whole roster, or open
    /// the native picker to preview and import a template.
    ExportBotTemplate(String),
    ExportTeamTemplate,
    ImportBotTemplate,
    /// Open the "Describe your Bot" draft flow or the ready-made team packs.
    DescribeBot,
    TeamPacks,
    /// Read mobile access again: the router and pairing change on their own.
    MobileRefresh,
    MobileConfigure {
        enabled: bool,
        open_router: bool,
        remote_address: String,
    },
    /// Retry registering the Ask the screen global shortcut.
    RetryAskScreen,
    /// Start listening when needed, then make a new pairing code.
    MobilePair,
    MobileCancelInvite,
    MobileRevoke(String),
    /// Webhook definitions, secrets or receiver settings changed: the shell
    /// re-applies the local receiver lifecycle.
    WebhooksChanged,
    /// Telegram connection or chats changed: the shell reconciles runners.
    TelegramChanged,
    /// A spending budget was created, edited, removed or resumed.
    BudgetsChanged,
    /// A managed provider CLI finished installing or updating.
    RuntimeInstalled(native_code_core::provider::Kind),
    /// Apply a staged backup restore by restarting the app.
    RestartApp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum SliderKind {
    Hue,
    Saturation,
    DarkLightness,
    SidebarOpacity,
    BackgroundEmpty,
    BackgroundSession,
    ChatBackdropIntensity,
    ChatBackgroundDim,
}
impl SliderKind {
    fn id(self) -> &'static str {
        match self {
            SliderKind::Hue => "hue",
            SliderKind::Saturation => "saturation",
            SliderKind::DarkLightness => "dark-lightness",
            SliderKind::SidebarOpacity => "sidebar-opacity",
            SliderKind::BackgroundEmpty => "background-empty",
            SliderKind::BackgroundSession => "background-session",
            SliderKind::ChatBackdropIntensity => "chat-backdrop-intensity",
            SliderKind::ChatBackgroundDim => "chat-background-dim",
        }
    }
    fn label(self) -> &'static str {
        match self {
            SliderKind::Hue => "Hue",
            SliderKind::Saturation => "Saturation",
            SliderKind::DarkLightness => "Dark-mode lightness",
            SliderKind::SidebarOpacity => "Sidebar opacity",
            SliderKind::BackgroundEmpty => "Empty chat background visibility",
            SliderKind::BackgroundSession => "Session background visibility",
            SliderKind::ChatBackdropIntensity => "Chat backdrop intensity",
            SliderKind::ChatBackgroundDim => "Chat background dim",
        }
    }
    fn range(self) -> (u32, u32) {
        match self {
            SliderKind::Hue => (0, 360),
            SliderKind::Saturation => (0, 100),
            SliderKind::DarkLightness => (0, 30),
            SliderKind::SidebarOpacity => (15, 100),
            SliderKind::BackgroundEmpty | SliderKind::BackgroundSession => (5, 65),
            SliderKind::ChatBackdropIntensity | SliderKind::ChatBackgroundDim => (0, 100),
        }
    }
    fn get(self, p: &Preferences) -> u32 {
        match self {
            SliderKind::Hue => p.theme_hue,
            SliderKind::Saturation => p.theme_saturation,
            SliderKind::DarkLightness => p.theme_dark_lightness,
            SliderKind::SidebarOpacity => p.sidebar_opacity,
            SliderKind::BackgroundEmpty => p.chat_background_empty,
            SliderKind::BackgroundSession => p.chat_background_session,
            SliderKind::ChatBackdropIntensity => p.chat_backdrop_intensity,
            SliderKind::ChatBackgroundDim => p.chat_background_dim,
        }
    }
    fn set(self, p: &mut Preferences, value: u32) {
        match self {
            SliderKind::Hue => p.theme_hue = value,
            SliderKind::Saturation => p.theme_saturation = value,
            SliderKind::DarkLightness => p.theme_dark_lightness = value,
            SliderKind::SidebarOpacity => p.sidebar_opacity = value,
            SliderKind::BackgroundEmpty => p.chat_background_empty = value,
            SliderKind::BackgroundSession => p.chat_background_session = value,
            SliderKind::ChatBackdropIntensity => p.chat_backdrop_intensity = value,
            SliderKind::ChatBackgroundDim => p.chat_background_dim = value,
        }
    }
}

pub(crate) struct SettingsView {
    pub(crate) section: Section,
    prefs: Preferences,
    notification_state: notification_preferences::State,
    pub(crate) ctx: SettingsContext,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// The sidebar's page list, which keeps the open page's group in view.
    pub(crate) nav_scroll: ScrollHandle,
    /// The row or group search just landed on, flashing for 1.8s.
    revealed: Option<String>,
    pending_scroll: bool,
    _reveal: Option<Task<()>>,
    targets: RefCell<HashMap<&'static str, AnchorSlot>>,
    /// Where each windowed list starts in its page.
    list_tops: RefCell<HashMap<&'static str, std::rc::Rc<std::cell::Cell<Option<f32>>>>>,
    slider_tracks: RefCell<HashMap<SliderKind, AnchorSlot>>,
    slider_drag: Option<SliderKind>,
    select_open: Option<&'static str>,
    select_active: usize,
    select_focus: FocusHandle,
    /// Filter field atop long selects, and the open select's list scroll.
    select_filter: Entity<Input>,
    select_query: String,
    select_scroll: ScrollHandle,
    select_anchors: RefCell<HashMap<&'static str, AnchorSlot>>,
    /// The project's instruction files, read once: its path and their text.
    instructions_preview: Option<(String, Option<SharedString>)>,
    latest_log: Option<Option<std::path::PathBuf>>,
    /// The open "more" menu of a row.
    row_menu: Option<widgets::RowMenu>,
    search: Entity<Input>,
    search_query: String,
    search_active: usize,
    search_anchor: AnchorSlot,
    /// Where the search last drew, so its text follows the nav rows' size.
    search_in_nav: Option<bool>,
    keybinding_filter: Entity<Input>,
    keybinding_query: String,
    /// The Keybindings row recording new keys.
    recording: Option<String>,
    recording_preview: String,
    recorder_focus: FocusHandle,
    recording_error: Option<String>,
    management: Option<management::Editor>,
    management_generation: u64,
    binary_anchors: RefCell<HashMap<native_code_core::provider::Kind, AnchorSlot>>,
    mcp: pages::McpState,
    engines: pages::CustomEnginesState,
    pub(crate) malibu: crate::malibu_ui::MalibuUi,
    /// The Native Code account entity shared by the shell, onboarding and the
    /// sidebar; `None` when Settings runs without a shell context.
    pub(crate) cloud: Option<Entity<crate::cloud_ui::CloudState>>,
    _cloud_watch: Option<Subscription>,
    discovery: data::Discovery,
    discovery_loading: bool,
    discovery_task: Option<Task<()>>,
    selected_project: String,
    provider_scope: String,
    fields: HashMap<String, Entity<Input>>,
    connections: pages::ConnectionsState,
    skill_preview: Option<std::path::PathBuf>,
    skill_preview_text: Option<Result<std::sync::Arc<skill_document::DocumentData>, String>>,
    skill_preview_generation: u64,
    skill_preview_task: Option<Task<()>>,
    skill_documents: HashMap<(std::path::PathBuf, bool), Entity<skill_document::SkillDocument>>,
    skill_surface: AnchorSlot,
    skill_filter: Entity<Input>,
    skill_query: String,
    pub(super) skill_library: pages::SkillsLibraryState,
    accent_custom: Entity<Input>,
    accent_custom_open: bool,
    accent_anchor: AnchorSlot,
    /// Collapsed-by-default "Advanced" disclosures, keyed by page section.
    disclosures: HashMap<&'static str, bool>,
    diagnostics_copied: bool,
    diagnostics_feedback: Option<String>,
    /// The install id shown on Privacy & feedback, read once per visit.
    privacy_install_id: Option<Result<String, String>>,
    mobile: pages::MobileState,
    computer: pages::ComputerState,
    desktops: pages::DesktopsState,
    images: pages::ImagesState,
    web: pages::WebState,
    pub(super) usage: pages::UsageBudgetState,
    proactivity: pages::ProactivityState,
    sandbox: pages::SandboxState,
    vault: pages::VaultState,
    backup: pages::BackupState,
    pub(super) account: pages::AccountState,
    voice: pages::VoiceState,
    pub(super) webhooks: pages::WebhooksState,
    pub(super) telegram: pages::TelegramState,
    runtime_data_dir: Option<std::path::PathBuf>,
    runtime_phases:
        HashMap<native_code_core::provider::Kind, crate::provider_runtimes::RuntimePhase>,
    runtime_checking: bool,
    _subscriptions: Vec<Subscription>,
}
impl EventEmitter<SettingsEvent> for SettingsView {}
impl Focusable for SettingsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl SettingsView {
    pub(crate) fn new(
        section: Section,
        prefs: Preferences,
        ctx: SettingsContext,
        cx: &mut Context<Self>,
    ) -> Self {
        if let Some(center) = crate::accounts::get(cx) {
            center.update(cx, |center, _| center.hide_emails());
        }
        let search = cx.new(|cx| {
            let mut input = Input::field("Search settings", "Search settings", content(0.35), cx);
            input.set_font_size(12.);
            input
        });
        let keybinding_filter = cx.new(|cx| {
            let mut input = Input::field("Filter keybindings", "Filter", content(0.35), cx);
            input.set_font_size(12.);
            input
        });
        let accent_custom = cx.new(|cx| {
            let mut input = Input::field("Custom accent color", "#4da3f5", content(0.35), cx);
            input.set_font_size(12.);
            input
        });
        let skill_filter = cx.new(|cx| {
            let mut input = Input::field("Filter skills", "Filter", content(0.35), cx);
            input.set_font_size(12.);
            input
        });
        let select_filter = cx.new(|cx| {
            let mut input = Input::field("Filter options", "Search", content(0.35), cx);
            input.set_font_size(12.);
            input
        });
        let mut subscriptions = vec![
            cx.subscribe(&select_filter, |this, input, _: &input::Changed, cx| {
                this.select_query = input.read(cx).content.to_string();
                this.select_active = 0;
                this.select_scroll.scroll_to_item(0);
                cx.notify();
            }),
            cx.subscribe(&skill_filter, |this, input, _: &input::Changed, cx| {
                this.skill_query = input.read(cx).content.to_string();
                cx.notify();
            }),
            cx.subscribe(&search, |this, input, _: &input::Changed, cx| {
                this.search_query = input.read(cx).content.to_string();
                this.search_active = 0;
                cx.notify();
            }),
            cx.subscribe(&search, |this, _, _: &input::Submitted, cx| {
                let results = model::search(&this.search_query, cx.compositor_name());
                if let Some(result) = results.get(this.search_active).cloned() {
                    this.go(result, cx);
                }
            }),
            cx.subscribe(&keybinding_filter, |this, input, _: &input::Changed, cx| {
                this.keybinding_query = input.read(cx).content.to_string();
                cx.notify();
            }),
            cx.subscribe(&accent_custom, |this, input, _: &input::Changed, cx| {
                let text = input.read(cx).content.trim().to_owned();
                if pages::parse_hex(&text).is_some() {
                    this.update(cx, |p| p.accent_color = Some(text.to_lowercase()));
                }
            }),
        ];
        if let Some(center) = crate::accounts::get(cx) {
            subscriptions.push(cx.observe(&center, |_, _, cx| cx.notify()));
        }
        let recorder = cx.weak_entity();
        subscriptions.push(cx.intercept_keystrokes(move |event, window, cx| {
            let _ = recorder.update(cx, |this, cx| {
                if this.recording.is_some() && this.recorder_focus.is_focused(window) {
                    this.record_key(&event.keystroke, cx);
                    if this.recording.is_none() {
                        window.focus(&this.focus, cx);
                    }
                }
            });
        }));
        let selected_project = ctx.cwd.clone();
        let cloud = ctx.cloud.clone();
        let cloud_watch = cloud
            .as_ref()
            .map(|cloud| cx.observe(cloud, |_, _, cx| cx.notify()));
        let runtime_data_dir = ctx
            .data_dir
            .clone()
            .or_else(|| (!cx.is_test()).then(crate::data_dir));
        let mut this = Self {
            section,
            prefs,
            notification_state: notification_preferences::State::default(),
            ctx,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            nav_scroll: nav_scroll(section),
            revealed: None,
            pending_scroll: false,
            _reveal: None,
            targets: Default::default(),
            list_tops: Default::default(),
            slider_tracks: Default::default(),
            slider_drag: None,
            select_open: None,
            select_active: 0,
            select_focus: cx.focus_handle(),
            select_filter,
            select_query: String::new(),
            select_scroll: ScrollHandle::new(),
            select_anchors: Default::default(),
            instructions_preview: None,
            latest_log: None,
            row_menu: None,
            search,
            search_query: String::new(),
            search_active: 0,
            search_anchor: AnchorSlot::default(),
            search_in_nav: None,
            keybinding_filter,
            keybinding_query: String::new(),
            recording: None,
            recording_preview: String::new(),
            recorder_focus: cx.focus_handle(),
            recording_error: None,
            management: None,
            management_generation: 0,
            binary_anchors: RefCell::default(),
            mcp: pages::McpState::default(),
            malibu: crate::malibu_ui::MalibuUi::new(runtime_data_dir.clone()),
            cloud,
            _cloud_watch: cloud_watch,
            discovery: data::Discovery::default(),
            discovery_loading: false,
            discovery_task: None,
            selected_project,
            provider_scope: "global".into(),
            fields: HashMap::new(),
            connections: pages::ConnectionsState::default(),
            engines: pages::CustomEnginesState::default(),
            skill_preview: None,
            skill_preview_text: None,
            skill_preview_generation: 0,
            skill_preview_task: None,
            skill_documents: HashMap::new(),
            skill_surface: AnchorSlot::default(),
            skill_filter,
            skill_query: String::new(),
            skill_library: pages::SkillsLibraryState::default(),
            accent_custom,
            accent_custom_open: false,
            accent_anchor: AnchorSlot::default(),
            disclosures: HashMap::new(),
            diagnostics_copied: false,
            diagnostics_feedback: None,
            privacy_install_id: None,
            mobile: pages::MobileState::default(),
            computer: pages::ComputerState::default(),
            desktops: pages::DesktopsState::default(),
            images: pages::ImagesState::default(),
            web: pages::WebState::default(),
            usage: pages::UsageBudgetState::default(),
            proactivity: pages::ProactivityState::default(),
            sandbox: pages::SandboxState::default(),
            vault: pages::VaultState::default(),
            backup: pages::BackupState::default(),
            account: pages::AccountState::default(),
            voice: pages::VoiceState::default(),
            webhooks: pages::WebhooksState::default(),
            telegram: pages::TelegramState::default(),
            runtime_data_dir,
            runtime_phases: HashMap::new(),
            runtime_checking: false,
            _subscriptions: subscriptions,
        };
        this.watch_mobile(cx);
        this.watch_connections(cx);
        this.watch_computer(cx);
        this.watch_desktops(cx);
        this.watch_images(cx);
        this.watch_web(cx);
        this.watch_usage(cx);
        this.watch_sandbox(cx);
        this.watch_vault(cx);
        this.watch_backup(cx);
        this.watch_webhooks(cx);
        this.watch_telegram(cx);
        this.watch_engines(cx);
        this.watch_malibu(cx);
        this.watch_account(cx);
        if this.prefs.notifications {
            this.probe_notification_permission(false, cx);
        }
        this.notification_deadline(cx);
        this.refresh(cx);
        if this.section == Section::Providers {
            this.check_runtime_updates(false, cx);
        }
        this
    }
    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.section == Section::Providers
            && let Some(center) = crate::accounts::get(cx)
        {
            center.update(cx, |center, cx| {
                for kind in native_code_core::accounts::PROVIDERS {
                    center.load_provider(kind, true, cx);
                }
            });
        }
        if self.section == Section::Providers {
            self.watch_engines(cx);
        }
        let cwd = self.selected_project.clone();
        let library_root = self.skill_library_root();
        let data_dir = self.runtime_data_dir.clone();
        self.discovery_loading = true;
        let work = cx
            .background_executor()
            .spawn(async move { data::discover(&cwd, library_root, data_dir.as_deref()) });
        self.discovery_task = Some(cx.spawn(async move |this, cx| {
            let data = work.await;
            let _ = this.update(cx, |this, cx| {
                this.skill_documents.clear();
                this.discovery = data;
                this.discovery_loading = false;
                if this.section == Section::Mcp {
                    this.refresh_mcp_registry(cx);
                }
                cx.notify();
            });
        }));
        self.refresh_library(cx);
        cx.notify();
    }
    pub(crate) fn set_context(&mut self, ctx: SettingsContext, cx: &mut Context<Self>) {
        if self.ctx != ctx {
            let remote_changed = match (&self.ctx.remote, &ctx.remote) {
                (Some(a), Some(b)) => !std::sync::Arc::ptr_eq(a, b),
                (None, None) => false,
                _ => true,
            };
            self.ctx = ctx;
            if self.cloud != self.ctx.cloud {
                self.cloud = self.ctx.cloud.clone();
                self._cloud_watch = self
                    .cloud
                    .as_ref()
                    .map(|cloud| cx.observe(cloud, |_, _, cx| cx.notify()));
                if self.section == Section::Account {
                    self.watch_account(cx);
                }
            }
            self.mobile_context_changed(cx);
            if remote_changed {
                self.leave_connections(cx);
                self.watch_connections(cx);
            }
            cx.notify();
        }
    }
    pub(crate) fn set_preferences(&mut self, prefs: &Preferences, cx: &mut Context<Self>) {
        if &self.prefs != prefs {
            self.prefs = prefs.clone();
            self.notification_deadline(cx);
            cx.notify();
        }
    }
    pub(crate) fn select_section(&mut self, section: Section, cx: &mut Context<Self>) {
        if self.section != section {
            if let Some(center) = crate::accounts::get(cx) {
                center.update(cx, |center, _| center.hide_emails());
            }
            self.management = None;
            self.management_generation += 1;
            self.leave_mobile(cx);
            self.leave_connections(cx);
            self.leave_images(cx);
            self.leave_web(cx);
            self.leave_usage(cx);
            self.leave_sandbox(cx);
            self.leave_vault(cx);
            self.leave_backup(cx);
            self.leave_account(cx);
            self.leave_webhooks(cx);
            self.leave_telegram(cx);
            self.leave_engines(cx);
            self.section = section;
            self.nav_scroll.scroll_to_item(model::group_of(section));
            self.watch_mobile(cx);
            self.watch_connections(cx);
            self.watch_computer(cx);
            self.watch_desktops(cx);
            self.watch_images(cx);
            self.watch_web(cx);
            self.watch_usage(cx);
            self.watch_sandbox(cx);
            self.watch_vault(cx);
            self.watch_backup(cx);
            self.watch_webhooks(cx);
            self.watch_telegram(cx);
            self.watch_engines(cx);
            self.watch_malibu(cx);
            self.watch_account(cx);
            if section == Section::Voice {
                self.voice.loaded = false;
                self.refresh_voice(cx);
            }
            if section == Section::Mcp {
                self.refresh_mcp_registry(cx);
            }
            if section == Section::Skills || section == Section::Providers {
                self.refresh(cx);
            }
            if section == Section::Providers {
                self.check_runtime_updates(false, cx);
            }
            self.select_open = None;
            self.row_menu = None;
            self.instructions_preview = None;
            self.latest_log = None;
            self.recording = None;
            self.diagnostics_copied = false;
            self.diagnostics_feedback = None;
            self.privacy_install_id = None;
            self.proactivity.reset_transient();
            self.scroll.set_offset(gpui::point(px(0.), px(0.)));
            cx.notify();
        }
    }
    /// Consume Escape at the innermost Settings surface before the shell closes Settings.
    pub(crate) fn dismiss_transient(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // A menu is always the topmost thing on a page.
        if self.row_menu.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
            return true;
        }
        if self.dismiss_notification_transient(window, cx) {
            return true;
        }
        if self.dismiss_mobile(cx) {
            return true;
        }
        if self.dismiss_connections(cx) {
            return true;
        }
        if self.dismiss_webhooks_transient(cx) {
            return true;
        }
        if self.dismiss_telegram_transient(cx) {
            return true;
        }
        if self.dismiss_vault_transient(cx) {
            return true;
        }
        if self.dismiss_backup_transient(cx) {
            return true;
        }
        if self.dismiss_mcp_transient(window, cx) {
            return true;
        }
        if self.recording.take().is_some() {
            self.recording_preview.clear();
            window.focus(&self.focus, cx);
            cx.notify();
            return true;
        }
        if self.select_open.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
            return true;
        }
        if !self.search_query.is_empty() {
            self.search_query.clear();
            self.search
                .update(cx, |i, cx| i.set_text(String::new(), cx));
            window.focus(&self.focus, cx);
            cx.notify();
            return true;
        }
        if self.management.is_some() {
            self.close_management(window, cx);
            return true;
        }
        if self.skill_library.preview.take().is_some()
            || self.skill_library.preview_error.take().is_some()
        {
            window.focus(&self.skill_filter.read(cx).focus_handle(cx), cx);
            cx.notify();
            return true;
        }
        if self.skill_preview.take().is_some() {
            window.focus(&self.skill_filter.read(cx).focus_handle(cx), cx);
            cx.notify();
            return true;
        }
        false
    }
    /// Change preferences and tell the shell to keep them.
    fn update(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Preferences)) {
        change(&mut self.prefs);
        self.notification_deadline(cx);
        cx.emit(SettingsEvent::Changed(Box::new(self.prefs.clone())));
        cx.notify();
    }
    fn restore_defaults(&mut self, cx: &mut Context<Self>) {
        self.accent_custom_open = false;
        self.update(cx, |p| p.restore_appearance());
        // onInsetLayout(INSET_LAYOUT_DEFAULT): React's default is the classic layout.
        cx.emit(SettingsEvent::NewLayout(false));
    }
    /// Jump to one setting, opening whatever hides it.
    pub(crate) fn reveal(
        &mut self,
        section: Section,
        setting: &'static str,
        cx: &mut Context<Self>,
    ) {
        self.go(
            model::SearchResult {
                section,
                setting: Some(setting),
                label: "",
            },
            cx,
        );
    }
    /// Jump to a search result, on this page or another.
    fn go(&mut self, result: model::SearchResult, cx: &mut Context<Self>) {
        if result.section != self.section {
            self.select_section(result.section, cx);
            cx.emit(SettingsEvent::Section(result.section));
        }
        if let Some(setting) = result.setting
            && let Some(disclosure) = widgets::disclosure_for(setting)
        {
            self.disclosures.insert(disclosure, true);
        }
        self.revealed = result.setting.map(str::to_owned);
        if let Some(setting) = self.revealed.as_deref() {
            self.proactivity.reveal(setting);
        }
        self.pending_scroll = self.revealed.is_some();
        self.search_query.clear();
        self.search
            .update(cx, |input, cx| input.set_text(String::new(), cx));
        self._reveal = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1800))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.revealed = None;
                this.pending_scroll = false;
                cx.notify();
            });
        }));
        cx.notify();
    }
    /// Centre the revealed row in the page once it has been laid out.
    fn scroll_to_revealed(&mut self) {
        let Some(id) = self.revealed.clone() else {
            self.pending_scroll = false;
            return;
        };
        let target = self.targets.borrow().get(id.as_str()).and_then(|s| s.get());
        let viewport = self.scroll.bounds();
        self.pending_scroll = false;
        let Some(target) = target else {
            return;
        };
        let offset = self.scroll.offset();
        let delta = target.center().y - viewport.center().y;
        let max = self.scroll.max_offset().y;
        let y = (offset.y - delta).clamp(-max, px(0.));
        self.scroll.set_offset(gpui::point(offset.x, y));
    }

    /// The breadcrumb and Restore defaults: in the inset title bar, or the
    /// page's own 40px header row in the classic layout. Search joins them
    /// only while the settings nav, its usual home, is collapsed.
    pub(crate) fn header(
        &mut self,
        in_title_bar: bool,
        with_search: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let search = with_search.then(|| self.search_field(false, cx));
        div()
            .id("settings-header")
            .debug_selector(|| "settings-header".into())
            .h_full()
            .min_w_0()
            .flex_1()
            .flex()
            .items_center()
            .child(
                crate::shell::titlebar_drag_area()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(13.))
                    .map(|d| {
                        if in_title_bar {
                            d.pr_3().pl_1()
                        } else {
                            d.px_3()
                        }
                    })
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(content(0.45))
                            .child("Settings"),
                    )
                    .child(div().flex_shrink_0().text_color(content(0.25)).child("/"))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(content(1.))
                            .child(self.section.label()),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .map(|d| if in_title_bar { d.pr_4() } else { d.pr_2() })
                    .when(self.section == Section::Appearance, |d| {
                        d.child(
                            div()
                                .id("restore-defaults")
                                .role(Role::Button)
                                .aria_label("Restore defaults")
                                .flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap(px(6.))
                                .rounded_md()
                                .px_2()
                                .py_1()
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .text_color(content(0.5))
                                .cursor_pointer()
                                .hover(|s| s.bg(content(0.1)).text_color(content(1.)))
                                .child(
                                    icon("rotate-ccw", 14.)
                                        .text_color(gpui::transparent_black())
                                        .map(|i| i.text_color(content(0.5))),
                                )
                                .child("Restore defaults")
                                .on_click(cx.listener(|this, _, _, cx| this.restore_defaults(cx))),
                        )
                    })
                    .children(search),
            )
            .into_any_element()
    }

    /// The newest log file, looked up once per visit rather than per frame.
    fn latest_log(&mut self) -> Option<std::path::PathBuf> {
        self.latest_log
            .get_or_insert_with(crate::app_log::latest_log_path)
            .clone()
    }

    /// Whether the page is a slim column, as beside a wide sidebar.
    fn narrow(&self) -> bool {
        let width = self.scroll.bounds().size.width;
        width > px(0.) && width < px(560.)
    }

    /// The page's name, its caption and its main action.
    fn page_title(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let action = self.page_action(cx);
        widgets::page_header(self.section.label(), self.section.caption(), action)
    }

    /// Moves the highlighted search result; false while no results show.
    fn step_search(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        if self.search_query.trim().is_empty() {
            return false;
        }
        let count = model::search(&self.search_query, cx.compositor_name()).len();
        let last = count.saturating_sub(1);
        self.search_active = self.search_active.saturating_add_signed(delta).min(last);
        cx.notify();
        true
    }

    /// Types in the search for the Settings profile.
    pub(crate) fn type_search(&mut self, text: &str, cx: &mut Context<Self>) {
        self.search
            .update(cx, |input, cx| input.set_text(text.to_owned(), cx));
        self.search_query = text.to_owned();
        self.search_active = 0;
        cx.notify();
    }

    /// Drags the tint for the Settings profile, as the Appearance slider does.
    pub(crate) fn nudge_tint(&mut self, value: u32, cx: &mut Context<Self>) {
        self.update(cx, |p| SliderKind::Saturation.set(p, value));
    }

    /// Opens or closes every disclosure, for the Settings tour.
    pub(crate) fn open_disclosures(&mut self, open: bool, cx: &mut Context<Self>) {
        for id in [
            "general-advanced",
            "appearance-advanced",
            "chat-advanced",
            "providers-advanced",
            "more-agents",
            "instructions-preview",
            "mcp-discovered",
            "bots-advanced",
            "desktops-activity",
            "computer-advanced",
            "backup-scope",
            "mobile-away",
            "machine-guide",
        ] {
            self.disclosures.insert(id, open);
        }
        self.open_first_machine(open, cx);
        cx.notify();
    }

    /// Scrolls the page by `by` for the Settings tour; false at its end.
    pub(crate) fn scroll_page(&mut self, by: f32, cx: &mut Context<Self>) -> bool {
        let offset = self.scroll.offset();
        let end = -self.scroll.max_offset().y;
        if offset.y <= end + px(1.) {
            return false;
        }
        let y = (offset.y - px(by)).max(end);
        self.scroll.set_offset(gpui::point(offset.x, y));
        cx.notify();
        true
    }

    /// What the search field shows, so a cached rail can tell it changed.
    pub(crate) fn search_state(&self) -> (String, usize) {
        (self.search_query.clone(), self.search_active)
    }

    /// The settings search: atop the settings nav, or in the header while
    /// the nav is collapsed.
    pub(crate) fn search_field(&mut self, in_nav: bool, cx: &mut Context<Self>) -> AnyElement {
        let results = model::search(&self.search_query, cx.compositor_name());
        let open = !self.search_query.trim().is_empty();
        let weak = cx.weak_entity();
        if self.search_in_nav != Some(in_nav) {
            self.search_in_nav = Some(in_nav);
            self.search.update(cx, |i, cx| {
                i.set_font_size(if in_nav { 14. } else { 12. });
                cx.notify();
            });
        }
        div()
            .id("settings-search")
            .debug_selector(|| "settings-search".into())
            .relative()
            .flex_shrink_0()
            .when(in_nav, |d| d.w_full())
            .child(self.search_anchor.probe())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_md()
                    .border_1()
                    .border_color(content(0.1))
                    .px_2()
                    // In the nav it lines up with its rows; the
                    // border takes one pixel of their inset.
                    .map(|d| {
                        if in_nav {
                            d.w_full().h(px(30.)).pl(px(7.))
                        } else {
                            d.w(px(192.)).h(px(28.))
                        }
                    })
                    .child(
                        icon("search-01", if in_nav { 16. } else { 14. })
                            .flex_shrink_0()
                            .text_color(content(0.45)),
                    )
                    .child(div().min_w_0().flex_1().child(self.search.clone()))
                    .when(!self.search_query.is_empty(), |d| {
                        d.child(
                            div()
                                .id("clear-settings-search")
                                .role(Role::Button)
                                .aria_label("Clear settings search")
                                .tab_index(0)
                                .focus_visible(crate::primitives::focus_ring)
                                .size_4()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_sm()
                                .cursor_pointer()
                                .child(icon("x", 12.).text_color(content(0.45)))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.search
                                        .update(cx, |i, cx| i.set_text(String::new(), cx));
                                    this.search_query.clear();
                                    window.focus(&this.search.focus_handle(cx), cx);
                                    cx.notify();
                                })),
                        )
                    }),
            )
            // The field binds up/down to its own cursor
            // actions, which run before key listeners, so
            // the results take them first.
            .capture_action(cx.listener(|this, _: &input::Up, _, cx| {
                if this.step_search(-1, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &input::Down, _, cx| {
                if this.step_search(1, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if this.search_query.trim().is_empty() {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "down" => {
                        this.step_search(1, cx);
                    }
                    "up" => {
                        this.step_search(-1, cx);
                    }
                    "escape" => {
                        this.search_query.clear();
                        this.search
                            .update(cx, |i, cx| i.set_text(String::new(), cx));
                    }
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .when(open, |d| {
                let active = self.search_active;
                d.child(
                    popover(
                        "settings-search-results",
                        Anchor::Slot(self.search_anchor.clone()),
                    )
                    .side(Side::Bottom)
                    .align(if in_nav { Align::Start } else { Align::End })
                    .width(300.)
                    .max_height(320.)
                    .padding(4.)
                    .on_dismiss(move |_, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.search_query.clear();
                            this.search
                                .update(cx, |i, cx| i.set_text(String::new(), cx));
                            cx.notify();
                        });
                    })
                    .child(
                        div()
                            .id("settings-search-list")
                            .role(Role::ListBox)
                            .aria_label("Settings search results")
                            .flex()
                            .flex_col()
                            .when(results.is_empty(), |d| {
                                d.child(
                                    div()
                                        .px_2()
                                        .py(px(6.))
                                        .text_size(px(12.))
                                        .line_height(px(16.))
                                        .text_color(content(0.45))
                                        .child("No matching settings"),
                                )
                            })
                            .children(results.into_iter().enumerate().map(|(ix, result)| {
                                let tag = if result.setting.is_some() {
                                    result.section.label()
                                } else {
                                    "Page"
                                };
                                let label = result.label;
                                div()
                                    .id(("settings-result", ix))
                                    .debug_selector(move || format!("settings-result-{ix}"))
                                    .role(Role::ListBoxOption)
                                    .aria_label(label)
                                    .aria_selected(ix == active)
                                    .tab_index(0)
                                    .focus_visible(crate::primitives::focus_ring)
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .rounded_lg()
                                    .px_2()
                                    .py(px(6.))
                                    .text_size(px(12.))
                                    .line_height(px(16.))
                                    .text_color(content(1.))
                                    .cursor_pointer()
                                    .map(|d| {
                                        if ix == active {
                                            d.bg(content(0.1))
                                        } else {
                                            d.hover(|s| s.bg(content(0.05)))
                                        }
                                    })
                                    .child(div().min_w_0().flex_1().truncate().child(label))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(px(11.))
                                            .text_color(content(0.4))
                                            .child(tag),
                                    )
                                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                                        if this.search_active != ix {
                                            this.search_active = ix;
                                            cx.notify();
                                        }
                                    }))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.go(result.clone(), cx)
                                    }))
                            })),
                    ),
                )
            })
            .into_any_element()
    }
}

fn nav_scroll(section: Section) -> ScrollHandle {
    let scroll = ScrollHandle::new();
    scroll.scroll_to_item(model::group_of(section));
    scroll
}

/// SettingsNav: the rail body while Settings is open. The search heads it,
/// the pages scroll beneath, and Back to app sits at the bottom.
pub(crate) fn nav(
    section: Section,
    scroll: &ScrollHandle,
    search: AnyElement,
    select: impl Fn(Section, &mut Window, &mut App) + Clone + 'static,
    back: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let row = |id: SharedString, label: &'static str, path: &'static str, active: bool| {
        div()
            .id(id.clone())
            .debug_selector(move || id.to_string())
            .role(Role::Button)
            .aria_label(label)
            .aria_selected(active)
            .w_full()
            .flex()
            .items_center()
            .gap(px(9.))
            .rounded_lg()
            // Room for the focus ring, so gaining it moves nothing.
            .border_1()
            .border_color(gpui::transparent_black())
            .px(px(7.))
            .py(px(5.))
            .tab_index(0)
            .focus_visible(crate::primitives::focus_ring)
            .cursor_pointer()
            .map(|d| {
                if active {
                    // The same hover either way: a row that stops tracking it
                    // while selected would stay lit after the next click.
                    d.bg(content(0.09))
                        .text_color(content(1.))
                        .hover(|s| s.bg(content(0.09)).text_color(content(1.)))
                } else {
                    d.text_color(content(0.65))
                        .hover(|s| s.bg(content(0.05)).text_color(content(1.)))
                }
            })
            .child(
                gpui::svg()
                    .path(path)
                    .size(px(16.))
                    .flex_shrink_0()
                    .text_color(content(if active { 0.9 } else { 0.5 })),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_size(px(13.))
                    .line_height(px(17.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(label),
            )
    };
    div()
        .id("settings-nav")
        .debug_selector(|| "settings-nav".into())
        .role(Role::Navigation)
        .aria_label("Settings")
        .size_full()
        .flex()
        .flex_col()
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .px_2()
                .pt_2()
                .pb_2()
                .child(search),
        )
        .child(
            div()
                .id("settings-nav-scroll")
                .min_h_0()
                .flex_1()
                .overflow_y_scroll()
                .track_scroll(scroll)
                .flex()
                .flex_col()
                .gap(px(18.))
                .px_2()
                .pt_1()
                .pb_3()
                .children(model::GROUPS.iter().map(|(group, sections)| {
                    div()
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .gap_px()
                        .when(!group.is_empty(), |d| {
                            d.child(
                                div()
                                    .px_2()
                                    .pb(px(5.))
                                    .text_size(px(12.))
                                    .line_height(px(16.))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(content(0.4))
                                    .child(*group),
                            )
                        })
                        .children(sections.iter().map(|&item| {
                            let select = select.clone();
                            row(
                                format!("settings-nav-{}", item.id()).into(),
                                item.label(),
                                item.icon(),
                                item == section,
                            )
                            .on_click(move |_, window, cx| select(item, window, cx))
                        }))
                }))
                .into_any_element(),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .items_start()
                .px_2()
                .pt_1()
                .pb_2()
                .child(
                    div()
                        .id("settings-nav-back")
                        .debug_selector(|| "settings-nav-back".into())
                        .group("settings-nav-back")
                        .role(Role::Button)
                        .aria_label("Back to app")
                        .tab_index(0)
                        .focus_visible(crate::primitives::focus_ring)
                        .flex()
                        .items_center()
                        // The nav rows' inset, icon column and gap, so the
                        // chevron and label line up with theirs.
                        .gap_2()
                        .h(px(30.))
                        .px_2()
                        .rounded_full()
                        .text_color(content(0.35))
                        .cursor_pointer()
                        .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
                        .child(
                            div()
                                .size(px(16.))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    icon("chevron-left", 14.)
                                        .text_color(content(0.35))
                                        .group_hover("settings-nav-back", |s| {
                                            s.text_color(content(1.))
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .pr_1()
                                .text_size(px(13.))
                                .line_height(px(16.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child("Back to app"),
                        )
                        .on_click(move |_, window, cx| back(window, cx)),
                ),
        )
        .into_any_element()
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_scroll {
            let weak = cx.weak_entity();
            window.on_next_frame(move |_, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.scroll_to_revealed();
                    cx.notify();
                });
            });
        }
        self.notification_window_state(window, cx);
        self.connections_window_state(window, cx);
        self.mcp_window_state(window, cx);
        let page = self.page(window, cx);
        // Skills sets its own title, inside the half that scrolls.
        let header = (self.section != Section::Skills).then(|| self.page_title(cx));
        let narrow = self.narrow();
        div()
            .id("settings-view")
            .debug_selector(|| "settings-view".into())
            .role(Role::Region)
            .aria_label("Settings")
            .track_focus(if self.recording.is_some() {
                &self.recorder_focus
            } else {
                &self.focus
            })
            .key_context("SettingsView")
            .size_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .text_color(content(1.))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if let Some(kind) = this.slider_drag {
                    if event.pressed_button == Some(MouseButton::Left) {
                        this.slide(kind, event.position.x, cx);
                    } else {
                        this.slider_drag = None;
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.slider_drag = None),
            )
            .children(if self.section == Section::Skills {
                page
            } else {
                vec![
                    div()
                        .id("settings-scroll")
                        .min_h_0()
                        .flex_1()
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .child(
                            div()
                                .mx_auto()
                                .w_full()
                                .max_w(px(widgets::COLUMN))
                                .map(|d| {
                                    if narrow {
                                        d.px_4().pt_5().pb(px(40.))
                                    } else {
                                        d.px_7().pt(px(36.)).pb(px(72.))
                                    }
                                })
                                .children(header)
                                .children(page),
                        )
                        .into_any_element(),
                ]
            })
            .children(self.management_overlay(window, cx))
            .children(self.notification_overlay(cx))
            .children(self.webhooks_overlay(window, cx))
            .children(self.backup_overlay(window, cx))
            .children(self.row_menu_overlay(cx))
    }
}
