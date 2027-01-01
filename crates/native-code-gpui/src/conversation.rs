mod accounts;
mod approvals;
mod artifacts;
mod attachment_drop;
mod background_tasks;
mod bot;
mod btw;
mod changes_shelf;
mod commands;
pub(crate) mod composer_features;
mod composer_shelf;
mod edit_last_turn;
pub(crate) mod environment;
mod follow_up;
pub(crate) mod git_actions;
mod history;
pub(crate) mod interaction;
mod mobile;
mod needs_you;
mod notifications;
mod plan;
mod remote;
pub(crate) mod remote_plans;
mod response_menu;
#[cfg(test)]
mod submission_tests;
mod title;
mod worktree_naming;
use crate::{
    composer_motion::ComposerMotion,
    git_picker::{GitPicker, Mode as GitMode, Picked as GitPicked},
    input,
    pickers::{
        ModelList, ModelPicked, cached_model_name_for, model_display_name_for, model_name_for,
        provider_label, remember_model_for,
    },
    popover::{
        Align, Anchor, AnchorSlot, Flyout, Menu, MenuAction, MenuEvent, MenuItem, MenuStyle, Side,
        menu_popover, popover,
    },
    response_actions::{Request as ResponseRequest, Transfer},
    runtime::{Database, RowWriteQueue, locked, read_store, run_turn},
    theme::*,
    transcript::TranscriptView,
};
pub(crate) use accounts::UsageResumed;
pub(crate) use bot::QueueChanged as BotQueueChanged;
pub(crate) use bot::Submitted as BotSubmitted;
use gpui::{
    AnyElement, Context, CursorStyle, Entity, EventEmitter, Focusable, MouseButton, Role,
    SharedString, StyleRefinement, Subscription, Window, canvas, div, img, prelude::*, px,
};
pub(crate) use mobile::{
    Waiting as MobileWaiting, mobile_access_modes, usage_state as mobile_usage_state,
};
use native_code_core::{
    agent::{AccessMode, Approval, Control, Decision, Settings},
    catalog::{self, Model},
};
use native_code_core::{provider::Kind, store::Session};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
// Keep empty and docked composers aligned with the transcript column. Below
// this width the empty session drops its title.
const COMPOSER_COLUMN: f32 = COLUMN;
pub(crate) const COMPOSER_RADIUS: f32 = crate::tokens::radius::XL;
// RUNTIME_MODE_LABEL and RUNTIME_MODE_HINT from the React session model,
// with AccessPicker's icons; Full access is amber.
const ACCESS_MODES: &[(&str, &str, &str, &str)] = &[
    (
        "supervised",
        "Supervised",
        "Ask before commands and file changes.",
        "square-lock",
    ),
    (
        "auto-accept-edits",
        "Auto-accept edits",
        "Auto-approve edits, ask before other actions.",
        "pencil-edit",
    ),
    (
        "auto",
        "Auto",
        "An AI reviewer can approve or deny actions.",
        "sparkles",
    ),
    (
        "full-access",
        "Full access",
        "Allow commands, edits, and supported MCP confirmations in non-plan turns without prompts.",
        "shield-alert",
    ),
];
// Tailwind v4 accents the composer menus tint their icons with.
const YELLOW_300: u32 = 0xffdf20;
const SKY_300: u32 = 0x74d4ff;
const FUCHSIA_300: u32 = 0xf4a8ff;
const AMBER_400: u32 = 0xffb900;
fn tint(color: u32, alpha: f32) -> gpui::Hsla {
    let mut c: gpui::Hsla = gpui::rgb(color).into();
    c.a = alpha;
    c
}
/// A decorative accent tint: quiet ink in the strictly monochrome default,
/// the Tailwind hue while an opt-in color palette is active. Semantic
/// warnings keep using `tint` directly.
pub(super) fn menu_tint(color: u32, alpha: f32) -> gpui::Hsla {
    chrome(content(alpha), tint(color, alpha))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ComposerMenu {
    Add,
    Model,
    /// ModelPicker's recent models, on right-click or `App: Switch Model`.
    Recent,
    Access,
    /// The cloud sandbox this thread's tools target, or none.
    Environment,
    Account,
    Workspace,
    /// A Bot's model setting pill: 0 is effort, then each model control.
    Setting(usize),
    /// The commit pill's chevron above the composer.
    GitActions,
    /// Thread tools: per-thread On/Off switches for Browser, Computer Use and
    /// Cloud Sandboxes, each row showing the effective state and its source.
    Capabilities,
}
struct OpenMenu {
    kind: ComposerMenu,
    menu: Entity<Menu>,
    _events: Vec<Subscription>,
}
use response_menu::ResponseMenu;
pub(crate) struct SessionChanged;
pub(crate) struct ChooseFolder(pub(crate) AnchorSlot);
/// The review card asked to open the session's recorded changes.
pub(crate) struct OpenSessionChanges(pub(crate) crate::review::ReviewTab);
/// A branched conversation was created in the store; the shell owns opening it.
#[derive(Clone)]
pub(crate) struct BranchCreated {
    pub(crate) summary: Session,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExportFormat {
    Markdown,
    Json,
}
impl ExportFormat {
    fn extension(self) -> &'static str {
        match self {
            Self::Markdown => "md",
            Self::Json => "json",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Markdown => "Markdown",
            Self::Json => "JSON",
        }
    }
}
pub(crate) struct Conversation {
    editing_last_turn: edit_last_turn::State,
    btw: Option<Entity<btw::Btw>>,
    /// The composer box the /btw sheet morphs out of, and how visible the
    /// composer is under the sheet.
    btw_home: (AnchorSlot, f32),
    _btw_observer: Option<Subscription>,
    pub(crate) summary: Session,
    remote_state: remote::State,
    remote_plans: remote_plans::State,
    store: Database,
    /// Serializes card row updates for this conversation off the UI thread.
    card_writes: RowWriteQueue,
    /// The last card persistence failure, shown until a retry succeeds.
    card_save_error: Option<String>,
    pub(crate) transcript: Entity<TranscriptView>,
    chat_meta: native_code_core::transcript::ChatMeta,
    _chat_meta_changed: Subscription,
    pub(crate) review: Entity<crate::session_review::SessionReview>,
    artifacts: Entity<crate::artifacts::Artifacts>,
    artifact_count: usize,
    _artifact_open: Subscription,
    _artifact_changes: Subscription,
    _review_events: Subscription,
    _review_observation: Subscription,
    pub(crate) input: Entity<input::Input>,
    completion: Entity<crate::composer_completion::Completion>,
    _completion_event: Subscription,
    _command_removal: Subscription,
    _draft_observation: Subscription,
    _input_focus: Option<[Subscription; 2]>,
    draft_has_value: bool,
    folder_selected: bool,
    follow_ups: follow_up::FollowUps,
    background: background_tasks::BackgroundTasks,
    changes: changes_shelf::ChangesShelf,
    attachments: Vec<std::path::PathBuf>,
    pending_attachments: Vec<std::path::PathBuf>,
    attachment_photos: std::collections::HashMap<
        std::path::PathBuf,
        Entity<crate::transcript::attachments::Photo>,
    >,
    attaching: bool,
    file_drag: bool,
    attachment_error: Option<String>,
    pub(crate) dictation: crate::dictation::DictationState,
    app_environment: std::collections::HashMap<String, String>,
    /// The running turn's policy, independent of the next composer's mode.
    pub(crate) app_read_only: bool,
    planning_orchestration: bool,
    pub(crate) orchestration_plan: Option<native_code_core::orchestration::Plan>,
    orchestration_error: Option<String>,
    pub(crate) orchestration_progress: Option<String>,
    status: String,
    loaded: bool,
    history_unloaded: bool,
    history_actions: std::collections::VecDeque<history::HistoryAction>,
    pending_search: Option<(usize, String)>,
    loading: bool,
    pub(crate) busy: bool,
    /// When the last turn finished, cleared on the next turn or reset.
    finished_at: Option<std::time::Instant>,
    /// The UI is idle; serialize the next launch behind the worker's last save.
    stopping: bool,
    notification_cancelled: bool,
    /// The store's saved-draft flag, until the conversation loads its own.
    pub(crate) draft_hint: bool,
    /// The provider model for the next turn; `None` uses its configured default.
    model: Option<String>,
    resolved_model: Option<String>,
    pub(crate) settings: Settings,
    pub(crate) bot_turn: u64,
    pub(crate) submission_generation: u64,
    bot_ui: bot::ChatState,
    project_appearance: native_code_core::project_appearance::ProjectAppearance,
    classic_layout: bool,
    catalog: Vec<Model>,
    catalog_epoch: u64,
    account_switching: bool,
    _usage_clock: gpui::Task<()>,
    _account_usage: Option<Subscription>,
    approvals: std::collections::VecDeque<Approval>,
    approval_ui: approvals::State,
    questions:
        std::collections::VecDeque<(Entity<crate::questions::QuestionCard>, Vec<Subscription>)>,
    question_overlay: crate::questions::Overlay,
    /// Pending native ask/vault card anchored above the composer; only one is
    /// shown at a time and the queue is ordered by arrival.
    interaction_card: Option<(Entity<interaction::InteractionCard>, Vec<Subscription>)>,
    _interaction_poll: gpui::Task<()>,
    /// The per-thread plan shown above the composer, mirrored from To-dos.
    session_plan: Option<native_code_core::session_plan::SessionPlanView>,
    plan_revision: u64,
    plan_collapsed: bool,
    plan_closed_sections: std::collections::HashSet<String>,
    plan_error: Option<String>,
    _plan_watch: gpui::Task<()>,
    controls: Option<std::sync::mpsc::Sender<Control>>,
    branch: Option<String>,
    git: Option<native_code_core::git::Snapshot>,
    git_picker: Option<Entity<GitPicker>>,
    git_events: Option<Subscription>,
    preparing_worktree: bool,
    context: Option<native_code_core::context::Usage>,
    context_hovered: bool,
    /// The submit button's morph between square and labelled pill.
    send_morph: std::cell::RefCell<crate::send_morph::Morph>,
    /// ⌘ (Ctrl elsewhere) as last seen, which flips Queue and Steer.
    send_alternate: bool,
    menu: Option<OpenMenu>,
    add_anchor: AnchorSlot,
    model_anchor: AnchorSlot,
    access_anchor: AnchorSlot,
    account_anchor: AnchorSlot,
    workspace_anchor: AnchorSlot,
    git_action_anchor: AnchorSlot,
    capabilities_anchor: AnchorSlot,
    environment_anchor: AnchorSlot,
    machines: Entity<crate::machines::Machines>,
    _machines_changed: Subscription,
    /// The folders opened on machines, as the Environment menu lists them.
    remote_projects: Vec<native_code_core::store::RemoteProject>,
    /// What the Environment pill last said, to redraw only when it changes.
    environment_shown: Option<String>,
    /// The sandboxes the Environment menu offers, once loaded.
    sandbox_choices: Option<Vec<native_code_core::sandbox::Sandbox>>,
    sandbox_loading: bool,
    sandbox_loaded_at: Option<std::time::Instant>,
    /// Why the last sandbox listing failed, shown inside the Environment menu.
    sandbox_error: Option<String>,
    /// A provider is connected, so the Environment pill has something to show.
    sandbox_offer: bool,
    /// Test seam: the shared sandbox service is process-wide, so a test that
    /// checks the visibility rules must not depend on whether another test
    /// already initialized it.
    #[cfg(test)]
    sandbox_offer_override: Option<bool>,
    /// Cloud sandbox tools are on for this thread.
    sandbox_capable: bool,
    /// This thread's capability overrides, loaded with the session and kept
    /// current from the Thread tools menu so rendering never reads the store.
    thread_capabilities: native_code_core::capabilities::CapabilityOverrides,
    /// This thread's ambient backdrop override; empty fields inherit the
    /// global Appearance default. Loaded with the session, saved from the
    /// thread menu.
    backdrop_override: native_code_core::backdrop::BackdropOverride,
    /// The cached existence of the custom background image's file, so a
    /// missing image degrades to the plain canvas without a per-frame stat.
    backdrop_image_missing: bool,
    /// Files this session's edit tools changed, across its whole history.
    session_edits: Vec<String>,
    /// Where `session_edits` stand in Git: uncommitted ones show the pill.
    session_git: native_code_core::git::SessionChanges,
    /// The session's latest action commit is on no remote yet: the pill offers Push.
    session_unpushed: bool,
    session_edits_generation: u64,
    branch_anchor: AnchorSlot,
    context_anchor: AnchorSlot,
    composer_anchor: AnchorSlot,
    composer_motion: ComposerMotion,
    narrow: bool,
    // A split or review pane sits beside this chat; only then does a narrow
    // pane rest the composer where it docks.
    beside_pane: bool,
    arcade: Option<Entity<crate::arcade::Arcade>>,
    ink: Option<Entity<crate::ink_field::InkField>>,
    runner: Option<Entity<crate::composer_runner::Runner>>,
    cancel: Arc<AtomicBool>,
    title_cancel: Option<Arc<AtomicBool>>,
    worktree_name_cancel: Option<Arc<AtomicBool>>,
    _submission: Subscription,
    _alternate_submission: Subscription,
    response_events: Option<Subscription>,
    response_menu: Option<ResponseMenu>,
    response_request: Option<(usize, native_code_core::response::TransferKind, Instant)>,
}
impl Drop for Conversation {
    fn drop(&mut self) {
        self.dictation.cancel_silently();
        if let Some(cancel) = self.worktree_name_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        if !self.summary.cwd.starts_with("remote://") {
            self.cancel.store(true, Ordering::Relaxed);
        }
        self.cancel_title_generation();
    }
}
impl Conversation {
    /// Seed workspace metadata before an unloaded blank can render or submit.
    /// Loaded/running conversations keep their current agent settings.
    pub(crate) fn restore_worktree(
        &mut self,
        path: Option<String>,
        branch: Option<String>,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        if !self.loaded && self.settings.revision == 0 && self.settings.worktree_cwd != path {
            self.settings.worktree_cwd = path;
            self.git = self
                .settings
                .worktree_cwd
                .as_deref()
                .and_then(crate::git_cache::get);
            self.branch = branch.or_else(|| self.git.as_ref().and_then(|s| s.current.clone()));
            self.sync_tool_paths(cx);
            cx.notify();
        } else if !self.loaded && branch.is_some() && self.branch != branch {
            self.branch = branch;
            cx.notify();
        }
        self.settings.worktree_cwd.clone()
    }
    pub(crate) fn settings_models(&self) -> Vec<(String, String)> {
        self.catalog
            .iter()
            .map(|model| {
                (
                    model.id.clone(),
                    model_display_name_for(&self.summary.provider, &model.id, &model.name)
                        .to_string(),
                )
            })
            .collect()
    }
    pub(crate) fn set_classic_layout(&mut self, classic: bool, cx: &mut Context<Self>) {
        if self.classic_layout != classic {
            self.classic_layout = classic;
            cx.notify();
        }
    }
    pub(crate) fn set_beside_pane(&mut self, beside: bool, cx: &mut Context<Self>) {
        if self.beside_pane != beside {
            self.beside_pane = beside;
            cx.notify();
        }
    }
    pub(crate) fn set_project_appearance(
        &mut self,
        appearance: native_code_core::project_appearance::ProjectAppearance,
        cx: &mut Context<Self>,
    ) {
        if self.project_appearance != appearance {
            // Cache the image file's existence once per appearance change:
            // a missing file degrades to the plain canvas instead of leaving
            // the chat without its base tone. Never stat per frame.
            self.backdrop_image_missing =
                appearance.background.as_ref().is_some_and(|background| {
                    !background.path.trim().is_empty() && !Path::new(&background.path).is_file()
                });
            self.project_appearance = appearance;
            cx.notify();
        }
    }
    /// Whether a custom project background is leading this chat: the warm
    /// canvas then paints only its air (glows and lattice) over the artwork.
    /// A missing image file lets the full canvas lead again.
    fn custom_background_leads(&self) -> bool {
        !self.backdrop_image_missing
            && self
                .project_appearance
                .background
                .as_ref()
                .is_some_and(|background| background.opacity(!self.summary.has_messages) > 0.)
    }

    /// The ambient backdrop this thread paints: the global Appearance default
    /// with the thread's override applied, combined at half strength when a
    /// custom image background leads.
    fn effective_backdrop(&self, cx: &gpui::App) -> native_code_core::backdrop::EffectiveBackdrop {
        use native_code_core::backdrop::{combined_intensity, resolve};
        let (kind, intensity) = cx
            .try_global::<crate::settings::Preferences>()
            .map(|p| (p.chat_backdrop_kind(), p.chat_backdrop_intensity))
            .unwrap_or_default();
        let effective = resolve(kind, intensity, self.backdrop_override);
        native_code_core::backdrop::EffectiveBackdrop {
            kind: effective.kind,
            intensity: combined_intensity(effective.intensity, self.custom_background_leads()),
        }
    }

    /// The backdrop element to paint above the chat canvas, if any.
    fn ambient_backdrop(&self, cx: &gpui::App) -> Option<gpui::AnyElement> {
        let effective = self.effective_backdrop(cx);
        crate::backdrops::ambient(
            effective.kind,
            native_code_core::backdrop::seed_for(self.summary.id, effective.kind),
            effective.intensity,
        )
    }

    /// The readability veil over a leading custom image background, if any.
    fn background_dim_veil(&self, cx: &gpui::App) -> Option<gpui::AnyElement> {
        if !self.custom_background_leads() {
            return None;
        }
        let dim = cx
            .try_global::<crate::settings::Preferences>()
            .map(|p| p.chat_background_dim)
            .unwrap_or(0);
        crate::backdrops::dim_veil(dim)
    }
    /// SessionCardPreview.tsx's compact model/status header and workspace details.
    /// Its latest message is saved as a draft, not sent (`session.draft`).
    pub(crate) fn has_saved_draft(&self) -> bool {
        if self.loaded {
            self.follow_ups.state.draft.is_some()
        } else {
            self.draft_hint
        }
    }
    pub(crate) fn archive_shortcut_blocked(&self, cx: &gpui::App) -> bool {
        self.menu.is_some()
            || self.response_menu.is_some()
            || self.git_picker.is_some()
            || self.needs_approval()
            || self.input.read(cx).is_composing()
    }
    /// The dock fixture's thread waiting on the user.
    #[cfg(debug_assertions)]
    pub(crate) fn fixture_approval(&mut self) {
        self.approvals.push_back(Approval {
            id: "dock-fixture".into(),
            title: "Run command".into(),
            detail: "npm run check:fast".into(),
            can_remember: true,
        });
    }
    /// Screenshots' fixture: live background work plus the composer shelf.
    #[cfg(debug_assertions)]
    pub(crate) fn fixture_preview_running(&mut self, cx: &mut Context<Self>) {
        self.load(cx);
        self.busy = true;
        self.status = "Trabajando…".into();
        let now = native_code_core::time::now_ms();
        self.set_background(
            vec![
                native_code_core::provider::BackgroundTask {
                    id: "preview-check".into(),
                    description: "cargo test -p native-code-core".into(),
                    agent: false,
                    command: Some("cargo test -p native-code-core -- --test-threads=1".into()),
                    started_at: now.saturating_sub(8_000),
                },
                native_code_core::provider::BackgroundTask {
                    id: "preview-agent".into(),
                    description: "Revisar el plan de release".into(),
                    agent: true,
                    command: None,
                    started_at: now.saturating_sub(3_000),
                },
            ],
            cx,
        );
        cx.emit(SessionChanged);
        cx.notify();
    }
    /// Screenshots' fixture: a provider permission request in the composer.
    #[cfg(debug_assertions)]
    pub(crate) fn fixture_preview_approval(&mut self, cx: &mut Context<Self>) {
        self.load(cx);
        self.busy = true;
        self.status = "Waiting for approval".into();
        self.fixture_approval();
        cx.emit(SessionChanged);
        cx.notify();
    }
    /// Screenshots' fixture: the provider question card over the composer.
    #[cfg(debug_assertions)]
    pub(crate) fn fixture_preview_question(&mut self, cx: &mut Context<Self>) {
        self.load(cx);
        let question = native_code_core::agent::Question {
            id: "preview-question".into(),
            title: "Publicar la release 0.8.3".into(),
            items: vec![
                native_code_core::agent::QuestionItem {
                    id: "env".into(),
                    prompt: "¿A qué entorno publicamos?".into(),
                    multiple: false,
                    allow_custom: true,
                    options: vec![
                        native_code_core::agent::QuestionOption {
                            id: "staging".into(),
                            label: "Staging".into(),
                            description: "Datos de ejemplo durante 24 h".into(),
                        },
                        native_code_core::agent::QuestionOption {
                            id: "prod".into(),
                            label: "Producción".into(),
                            description: "Disponible para todos los usuarios".into(),
                        },
                    ],
                },
                native_code_core::agent::QuestionItem {
                    id: "notify".into(),
                    prompt: "¿Qué canales avisamos al terminar?".into(),
                    multiple: true,
                    allow_custom: false,
                    options: vec![
                        native_code_core::agent::QuestionOption {
                            id: "team".into(),
                            label: "Equipo".into(),
                            description: "#releases".into(),
                        },
                        native_code_core::agent::QuestionOption {
                            id: "email".into(),
                            label: "Clientes".into(),
                            description: "Resumen por correo".into(),
                        },
                    ],
                },
            ],
            auto_resolve_at: None,
        };
        let card = cx.new(|cx| crate::questions::QuestionCard::new(question, cx));
        self.questions.push_back((card, Vec::new()));
        self.status = "Waiting for your answer".into();
        cx.emit(SessionChanged);
        cx.notify();
    }
    pub(crate) fn needs_approval(&self) -> bool {
        !self.approvals.is_empty() || !self.questions.is_empty() || self.interaction_card.is_some()
    }
    pub(crate) fn responding(&self) -> bool {
        self.busy && !self.stopping
    }
    pub(crate) fn sidebar_details(&self) -> Option<(SharedString, Option<String>)> {
        self.loaded
            .then(|| (self.model_label(), self.branch.clone()))
    }
    pub(crate) fn preview(&self, done: bool) -> AnyElement {
        let model = self.resolved_model.as_deref().or(self.model.as_deref());
        let name = self
            .catalog
            .iter()
            .find(|entry| Some(entry.id.as_str()) == model)
            .map(|entry| model_display_name_for(&self.summary.provider, &entry.id, &entry.name))
            .unwrap_or_else(|| model_name_for(&self.summary.provider, model));
        let cwd = self
            .settings
            .worktree_cwd
            .as_deref()
            .unwrap_or(&self.summary.cwd);
        let directory = std::env::var_os("HOME")
            .and_then(|home| {
                Path::new(cwd).strip_prefix(home).ok().map(|path| {
                    if path.as_os_str().is_empty() {
                        "~".to_owned()
                    } else {
                        format!("~/{}", path.display())
                    }
                })
            })
            .unwrap_or_else(|| cwd.to_owned());
        let linked =
            self.settings.worktree_cwd.is_some() || self.git.as_ref().is_some_and(|git| git.linked);
        let detail = |label: &'static str, value: String| {
            div()
                .flex()
                .gap_2()
                .child(
                    div()
                        .w(px(72.))
                        .flex_shrink_0()
                        .text_color(content(0.45))
                        .child(label),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(content(0.8))
                        .child(value),
                )
        };
        div()
            .px_3()
            .py_2p5()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .text_size(px(11.))
                            .text_color(content(0.55))
                            .child(provider_icon(&self.summary.provider, 14.))
                            .child(div().min_w_0().truncate().child(name)),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .text_color(if self.needs_approval() {
                                gpui::rgb(0xfbbf24).into()
                            } else if self.responding() {
                                accent_color()
                            } else if done {
                                gpui::rgb(0x34d399).into()
                            } else {
                                content(0.45)
                            })
                            .child(if self.needs_approval() {
                                "Needs approval".to_owned()
                            } else if self.busy {
                                "Working…".to_owned()
                            } else if done {
                                "Done".to_owned()
                            } else if self.loading {
                                "Loading…".to_owned()
                            } else {
                                native_code_core::time::relative(
                                    self.summary.updated_at,
                                    native_code_core::time::now_ms(),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .mt_1p5()
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(content(1.))
                    .child(self.display_title()),
            )
            .child(
                div()
                    .mt_2()
                    .pt_2()
                    .border_t_1()
                    .border_color(content(0.08))
                    .text_size(px(11.))
                    .line_height(px(16.))
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .when_some(self.branch.clone(), |d, branch| {
                        d.child(detail("Branch", branch))
                    })
                    .child(detail(
                        if linked { "Worktree" } else { "Directory" },
                        directory,
                    )),
            )
            .into_any_element()
    }

    pub(crate) fn new(summary: Session, store: Database, cx: &mut Context<Self>) -> Self {
        let input = cx.new(input::Input::session_composer);
        // A new tab shows its folder's checkout from the first frame; the
        // load below confirms it rather than popping it in.
        let git = (!summary.has_messages)
            .then(|| crate::git_cache::get(&summary.cwd))
            .flatten();
        let completion = cx.new(|cx| {
            crate::composer_completion::Completion::new(input.clone(), summary.cwd.clone(), cx)
                .with_store(store.clone())
        });
        completion.update(cx, |completion, cx| {
            completion.set_provider(&summary.provider, cx)
        });
        let completion_event = cx.subscribe(
            &completion,
            |this, _, event: &crate::composer_completion::ModePicked, cx| {
                if event.0 == "add-to-folder" {
                    this.request_folder(cx);
                } else {
                    this.enable_mode(event.0, cx);
                }
            },
        );
        let command_removal = cx.subscribe(&input, |this, _, event: &input::CommandRemoved, cx| {
            this.clear_mode(event.0, cx)
        });
        let draft_observation = cx.observe(&input, |this, input, cx| {
            let content = input.read(cx).content.clone();
            let folder = native_code_core::composer::consume_command(&content, "add-to-folder");
            if folder.is_none() {
                this.folder_selected = false;
            }
            if !this.folder_selected
                && folder == Some("")
                && content.ends_with(' ')
                && !input.read(cx).is_composing()
            {
                input.update(cx, |input, cx| {
                    input.set_text(content.trim_end().into(), cx)
                });
                this.request_folder(cx);
            }
            let has_value = input.read(cx).has_message_text();
            if this.draft_has_value != has_value {
                this.draft_has_value = has_value;
                cx.notify();
            }
            this.open_typed_btw(cx);
        });
        input.update(cx, |input, _| input.set_alternate_submit(true));
        let submission = cx.subscribe(&input, |this, _, _: &input::Submitted, cx| this.send(cx));
        let alternate_submission = cx
            .subscribe(&input, |this, _, _: &input::AlternateSubmitted, cx| {
                this.send_follow_up(true, cx)
            });
        let review =
            cx.new(|_| crate::session_review::SessionReview::new(summary.id, summary.cwd.clone()));
        let review_events = cx.subscribe(&review, |this, review, event, cx| match event {
            crate::session_review::SessionReviewEvent::Open { path } => {
                let (session, cwd) = review.read(cx).session();
                cx.emit(OpenSessionChanges(crate::review::ReviewTab::Session {
                    cwd: cwd.to_owned(),
                    session,
                    path: path.clone(),
                }));
            }
            // Undo and Keep may rewrite files; the checkout's views reread.
            crate::session_review::SessionReviewEvent::Changed => {
                this.refresh_git(cx);
                cx.emit(SessionChanged);
            }
        });
        // The changes pill and its ledge card read the review's files. Files
        // the recorded turns changed, also through shell commands, count as
        // this session's edits for the commit pill.
        let review_observation = cx.observe(&review, |this, review, cx| {
            let paths = review.read(cx).paths();
            let known = this.session_edits.len();
            this.remember_session_edits(paths);
            if this.session_edits.len() != known {
                this.refresh_git_actions(cx);
            }
            cx.notify();
        });
        let transcript = cx.new(|cx| {
            let mut view = TranscriptView::new();
            view.identity(&summary.provider, &provider_label(&summary.provider));
            view.file_link_base = Some(summary.cwd.clone());
            view.set_store(store.clone());
            // A conversation opened after startup still starts at the saved
            // chat text scale; later changes arrive through apply_preferences.
            if let Some(p) = cx.try_global::<crate::settings::Preferences>() {
                view.text_scale = p.chat_text_scale_factor();
            }
            view
        });
        let artifacts = cx.new(|cx| {
            crate::artifacts::Artifacts::new(store.clone(), summary.id, summary.cwd.clone(), cx)
        });
        let artifact_open = cx.subscribe(
            &transcript,
            |this: &mut Conversation, _, event: &crate::transcript::OpenArtifact, cx| {
                this.open_artifact(event.0.clone(), cx);
            },
        );
        let artifact_changes = cx.subscribe(
            &artifacts,
            |this: &mut Conversation, _, _: &crate::artifacts::viewer::Changed, cx| {
                this.transcript
                    .update(cx, |view, cx| view.reload_artifact_cards(cx));
                this.refresh_artifacts(cx);
            },
        );
        let chat_meta_changed = cx.subscribe(
            &transcript,
            |this: &mut Conversation, _, event: &crate::transcript::ChatMetaChanged, cx| {
                this.chat_meta = event.0.clone();
                let store = this.store.clone();
                let id = this.summary.id;
                let meta = event.0.clone();
                cx.background_executor()
                    .spawn(async move {
                        let _ = locked(&store).and_then(|s| s.save_chat_meta(id, &meta));
                    })
                    .detach();
                cx.notify();
            },
        );
        let account = crate::accounts::get(cx)
            .map(|center| {
                Kind::parse(&summary.provider)
                    .map(|kind| center.read(cx).selected(kind, &summary.cwd))
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        let usage_clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(30))
                    .await;
                if this.update(cx, |this, cx| this.tick_usage(cx)).is_err() {
                    break;
                }
            }
        });
        let account_usage = crate::accounts::get(cx).map(|center| {
            cx.observe(&center, |this, _, cx| {
                if this.settings.usage_limit.is_some() {
                    this.tick_usage(cx);
                }
            })
        });
        perf_prompt(cx);
        let interaction_session = summary.id;
        // The broker's change channels are process-wide. In tests several apps
        // share one process and scheduler, so a worker in another test must not
        // wake this task from its thread; the timer is enough there.
        let interaction_changes =
            (!cx.is_test()).then(native_code_core::interact::watch_pending_changes);
        let interaction_poll = cx.spawn(async move |this, cx| {
            loop {
                let visible = this
                    .update(cx, |this, cx| this.transcript.read(cx).is_visible())
                    .unwrap_or(false);
                let snapshot = cx
                    .background_executor()
                    .spawn(async move { interaction::pending_snapshot(interaction_session) })
                    .await;
                if this
                    .update(cx, |this, cx| {
                        this.sync_interaction(snapshot, cx);
                    })
                    .is_err()
                {
                    break;
                }
                // Ask/Vault requests wake every conversation immediately; the
                // timer is only the safety net for other pending changes.
                let timeout = Duration::from_millis(if visible { 2_000 } else { 30_000 });
                match &interaction_changes {
                    Some(changes) => {
                        interaction::wait_for_changes(changes, timeout, cx.background_executor())
                            .await;
                    }
                    None => cx.background_executor().timer(timeout).await,
                }
            }
        });
        let plan_store = store.clone();
        let plan_session = summary.id;
        let plan_watch = cx.spawn(async move |this, cx| {
            // Register off the interface thread so a save in progress cannot
            // hold up opening a thread.
            let store = plan_store.clone();
            let changes = cx
                .background_executor()
                .spawn(async move {
                    locked(&store)
                        .ok()
                        .map(|guard| guard.subscribe_todo_changes())
                })
                .await;
            let Some(changes) = changes else {
                return;
            };
            loop {
                let store = plan_store.clone();
                let plan = cx
                    .background_executor()
                    .spawn(async move {
                        let reader = read_store(&store);
                        let guard = reader.lock()?;
                        native_code_core::session_plan::load(&guard, plan_session)
                    })
                    .await
                    .ok()
                    .flatten();
                if this
                    .update(cx, |this, cx| this.apply_session_plan(plan, cx))
                    .is_err()
                {
                    break;
                }
                if changes.recv().await.is_err() {
                    break;
                }
            }
        });
        let machines = crate::machines::get(cx);
        machines.update(cx, |machines, cx| machines.know(cx));
        let machines_changed = cx.observe(&machines, |this, _, cx| this.machines_changed(cx));
        Self {
            editing_last_turn: Default::default(),
            btw: None,
            btw_home: (AnchorSlot::default(), 1.),
            _btw_observer: None,
            card_writes: RowWriteQueue::new(store.clone()),
            card_save_error: None,
            store,
            bot_turn: 0,
            submission_generation: 0,
            bot_ui: bot::ChatState::default(),
            transcript,
            chat_meta: Default::default(),
            _chat_meta_changed: chat_meta_changed,
            review,
            artifacts,
            artifact_count: 0,
            _artifact_open: artifact_open,
            _artifact_changes: artifact_changes,
            _review_events: review_events,
            _review_observation: review_observation,
            input,
            completion,
            _completion_event: completion_event,
            _command_removal: command_removal,
            _draft_observation: draft_observation,
            _input_focus: None,
            draft_has_value: false,
            folder_selected: false,
            follow_ups: Default::default(),
            background: Default::default(),
            changes: Default::default(),
            attachments: Vec::new(),
            pending_attachments: Vec::new(),
            attachment_photos: Default::default(),
            attaching: false,
            file_drag: false,
            attachment_error: None,
            dictation: Default::default(),
            app_environment: Default::default(),
            app_read_only: false,
            planning_orchestration: false,
            orchestration_plan: None,
            orchestration_error: None,
            orchestration_progress: None,
            status: "Loading conversation…".into(),
            loaded: false,
            history_unloaded: false,
            history_actions: Default::default(),
            pending_search: None,
            loading: false,
            busy: false,
            finished_at: None,
            stopping: false,
            notification_cancelled: false,
            draft_hint: false,
            model: std::env::var(format!(
                "NATIVE_CODE_{}_MODEL",
                summary.provider.to_uppercase().replace('-', "_")
            ))
            .ok(),
            resolved_model: None,
            settings: Settings {
                account,
                access: default_access(cx),
                effort: preferred_effort(&summary.provider, cx),
                ..Default::default()
            },
            project_appearance: Default::default(),
            classic_layout: false,
            catalog: Vec::new(),
            catalog_epoch: 0,
            account_switching: false,
            _usage_clock: usage_clock,
            _account_usage: account_usage,
            approvals: Default::default(),
            approval_ui: Default::default(),
            questions: Default::default(),
            question_overlay: Default::default(),
            interaction_card: None,
            _interaction_poll: interaction_poll,
            session_plan: None,
            plan_revision: 0,
            plan_collapsed: false,
            plan_closed_sections: std::collections::HashSet::new(),
            plan_error: None,
            _plan_watch: plan_watch,
            controls: None,
            branch: git.as_ref().and_then(|s| s.current.clone()),
            git,
            git_picker: None,
            git_events: None,
            preparing_worktree: false,
            context: None,
            context_hovered: false,
            send_morph: Default::default(),
            send_alternate: false,
            menu: None,
            add_anchor: AnchorSlot::default(),
            model_anchor: AnchorSlot::default(),
            access_anchor: AnchorSlot::default(),
            account_anchor: AnchorSlot::default(),
            workspace_anchor: AnchorSlot::default(),
            git_action_anchor: AnchorSlot::default(),
            capabilities_anchor: AnchorSlot::default(),
            environment_anchor: AnchorSlot::default(),
            machines,
            _machines_changed: machines_changed,
            remote_projects: Vec::new(),
            environment_shown: None,
            sandbox_choices: None,
            sandbox_loading: false,
            sandbox_loaded_at: None,
            sandbox_error: None,
            sandbox_offer: false,
            #[cfg(test)]
            sandbox_offer_override: None,
            sandbox_capable: false,
            thread_capabilities: Default::default(),
            backdrop_override: Default::default(),
            backdrop_image_missing: false,
            session_edits: Vec::new(),
            session_git: Default::default(),
            session_unpushed: false,
            session_edits_generation: 0,
            branch_anchor: AnchorSlot::default(),
            context_anchor: AnchorSlot::default(),
            composer_anchor: AnchorSlot::default(),
            composer_motion: ComposerMotion::default(),
            narrow: false,
            beside_pane: false,
            arcade: None,
            ink: None,
            runner: None,
            cancel: Arc::new(AtomicBool::new(false)),
            title_cancel: None,
            worktree_name_cancel: None,
            _submission: submission,
            _alternate_submission: alternate_submission,
            response_events: None,
            response_menu: None,
            response_request: None,
            summary,
            remote_state: remote::State::default(),
            remote_plans: remote_plans::State::default(),
        }
    }
    pub(crate) fn reveal_search(&mut self, row: usize, query: String, cx: &mut Context<Self>) {
        if !self.loaded || self.history_unloaded {
            self.pending_search = Some((row, query));
            self.load(cx);
            return;
        }
        self.transcript
            .update(cx, |view, cx| view.reveal_saved_search(row, &query, cx));
    }
    /// Reads this conversation's older turns for the transcript as it scrolls.
    pub(crate) fn history_pager(&self) -> crate::transcript::HistoryPager {
        let store = self.store.clone();
        let id = self.summary.id;
        Arc::new(move |before, all| read_store(&store).lock()?.load_before(id, before, all))
    }
    pub(crate) fn load(&mut self, cx: &mut Context<Self>) {
        if self.is_remote() {
            self.load_remote(cx);
            return;
        }
        if self.history_unloaded {
            self.reload_history(cx);
            return;
        }
        if self.loaded || self.loading {
            return;
        }
        self.loading = true;
        self.refresh_catalog(cx);
        let store = self.store.clone();
        let id = self.summary.id;
        let bot = self.settings.bot.is_some();
        let bot_caps = self
            .settings
            .bot
            .as_ref()
            .map(|context| context.bot.capabilities);
        let work = cx.background_executor().spawn(async move {
            let sandbox_offer = native_code_core::sandbox::global()
                .map(|service| service.providers().iter().any(|provider| provider.has_key))
                .unwrap_or(false);
            let reader = read_store(&store);
            match reader.lock() {
                Ok(store) => {
                    let settings = store.agent_settings(id);
                    let result = store
                        .load(id)
                        .and_then(|history| {
                            let edits = if bot {
                                Vec::new()
                            } else {
                                git_actions::restored_session_edits(&store, id, &history.rows)?
                            };
                            Ok((history, edits))
                        })
                        .map(|(history, edits)| {
                            (
                                crate::transcript::PreparedHistory::new(history.rows, bot),
                                edits,
                            )
                        });
                    let context = store.context_usage(id);
                    let follow_ups = store.follow_ups(id);
                    let before = store.history_before(id);
                    let thread_capabilities = store.session_capabilities(id).unwrap_or_default();
                    let sandbox_capable = {
                        use native_code_core::capabilities::{Capability, resolve};
                        resolve(
                            native_code_core::capabilities::global(),
                            thread_capabilities,
                            bot_caps,
                        )
                        .get(Capability::Sandbox)
                    };
                    let backdrop = store.session_backdrop(id).unwrap_or_default();
                    let meta = store.chat_meta(id).unwrap_or_default();
                    (
                        result,
                        settings,
                        context,
                        follow_ups,
                        before,
                        sandbox_offer,
                        sandbox_capable,
                        thread_capabilities,
                        backdrop,
                        meta,
                    )
                }
                Err(error) => (
                    Err(error.clone()),
                    Err(error.clone()),
                    Err(error.clone()),
                    Err(error.clone()),
                    Err(error),
                    sandbox_offer,
                    false,
                    Default::default(),
                    Default::default(),
                    Default::default(),
                ),
            }
        });
        cx.spawn(async move |this, cx| {
            let (
                result,
                settings,
                context,
                follow_ups,
                before,
                sandbox_offer,
                sandbox_capable,
                thread_capabilities,
                backdrop,
                meta,
            ) = work.await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                this.sandbox_offer = sandbox_offer;
                this.sandbox_capable = sandbox_capable;
                this.thread_capabilities = thread_capabilities;
                this.backdrop_override = backdrop;
                this.chat_meta = meta.clone();
                this.transcript
                    .update(cx, |view, cx| view.set_chat_meta(meta, cx));
                this.context = context.ok().flatten();
                match follow_ups {
                    Ok(state) => {
                        this.follow_ups.persisted = state.revision;
                        this.follow_ups.state = state;
                        let draft = this.follow_ups.state.draft.clone();
                        if draft.is_some() {
                            this.summary.has_messages = true;
                        }
                        this.transcript
                            .update(cx, |view, cx| view.set_saved_draft(draft, cx));
                    }
                    Err(error) => {
                        this.status = error;
                        this.load_git(cx);
                        return;
                    }
                }
                // The composer may have a newer revision while history loads;
                // historical turn provenance still belongs to the loaded rows.
                if let Ok(Some(settings)) = &settings {
                    this.transcript
                        .update(cx, |view, _| view.set_turns(settings.turns.clone()));
                    this.settings.turns = settings.turns.clone();
                }
                if let Ok(Some(mut settings)) = settings
                    && settings.revision >= this.settings.revision
                {
                    if !this.summary.has_messages
                        && settings.revision == 0
                        && settings.account.id == native_code_core::accounts::DEFAULT
                    {
                        settings.account = crate::accounts::get(cx)
                            .map(|center| {
                                Kind::parse(&this.summary.provider)
                                    .map(|kind| center.read(cx).selected(kind, &this.summary.cwd))
                                    .unwrap_or_default()
                            })
                            .unwrap_or_default();
                    }
                    this.model = settings.model.clone();
                    let bot = this.settings.bot.take();
                    let environment = std::mem::take(&mut this.settings.environment);
                    this.settings = settings;
                    this.attach_account(cx);
                    this.settings.bot = bot;
                    this.settings.environment = environment;
                }
                match result {
                    Ok((history, edits)) => {
                        this.remember_session_edits(edits);
                        let pager = this.history_pager();
                        let unread_from = this.bot_ui.unread_from.take();
                        this.transcript.update(cx, |v, cx| {
                            v.install_prepared_history(history, cx);
                            v.set_history_pager(before.ok().flatten(), Some(pager));
                            if let Some(rows) = unread_from {
                                v.set_unread_from(Some(rows), cx);
                            }
                        });
                        this.status = "Ready".into();
                        this.loaded = true;
                        this.refresh_artifacts(cx);
                        if let Some((row, query)) = this.pending_search.take() {
                            this.reveal_search(row, query, cx);
                        }
                        this.sync_review(cx);
                        this.run_history_actions(cx);
                        this.pump_follow_ups(cx);
                    }
                    Err(e) => this.status = e,
                }
                // Git can take tens of milliseconds; history shows first.
                if let Some(git) = crate::git_cache::get(this.execution_cwd()) {
                    this.branch = git.current.clone();
                    this.git = Some(git);
                }
                this.load_git(cx);
                this.bot_flush_external(cx);
                cx.emit(SessionChanged);
                cx.notify();
            });
        })
        .detach();
    }
    /// Attaches a cropped browser annotation and its context to the composer
    /// draft so the user can review it and send it in this thread.
    pub(crate) fn attach_browser_annotation(
        &mut self,
        path: std::path::PathBuf,
        prompt: String,
        cx: &mut Context<Self>,
    ) {
        self.add_attachments(vec![path], cx);
        let input = self.input.clone();
        let draft = input.read(cx).content.to_string();
        let separator = if draft.is_empty() || draft.ends_with("\n\n") {
            ""
        } else if draft.ends_with('\n') {
            "\n"
        } else {
            "\n\n"
        };
        input.update(cx, |input, cx| {
            input.set_text(format!("{draft}{separator}{}\n\n", prompt.trim()), cx);
        });
        cx.notify();
    }
    /// Last painted bounds of the composer, used to park the floating browser
    /// preview directly above it on first open.
    pub(crate) fn composer_bounds(&self) -> Option<gpui::Bounds<gpui::Pixels>> {
        self.composer_anchor.get()
    }
    /// The quick composer's files, sent with its prompt.
    /// The quick composer already validated and adopted these files; install
    /// them synchronously so the turn submitted right after them sees them.
    pub(crate) fn quick_attach(&mut self, paths: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        for path in paths {
            if !self.attachments.contains(&path) {
                self.attachments.push(path);
            }
        }
        if !self.attachments.is_empty() {
            self.attachment_error = None;
            cx.notify();
        }
    }
    pub(crate) fn quick_submit(
        &mut self,
        prompt: String,
        settings: Settings,
        cx: &mut Context<Self>,
    ) {
        if self.editing_last_turn.pending() {
            self.defer_edit_transfer(settings, Some(prompt), cx);
            return;
        }
        if self.needs_history_restore() || self.stopping {
            self.defer_history_action(
                move |this, cx| {
                    if this.preserve_new_composer(cx) {
                        this.install_transfer(settings, None, cx);
                        this.enqueue_restored_prompt(prompt, cx);
                    } else {
                        this.quick_submit(prompt, settings, cx);
                    }
                },
                cx,
            );
            return;
        }
        self.loaded = true;
        self.model = settings.model.clone();
        self.settings = settings;
        self.input
            .update(cx, |input, cx| input.set_text(prompt, cx));
        self.send(cx);
    }
    /// Ask the screen: sends a cropped image and an optional note from outside
    /// the composer. Waits for history restoration so the thread's saved
    /// settings are used, and refuses to overwrite an unsent draft.
    pub(crate) fn ask_screen_submit(
        &mut self,
        prompt: String,
        attachment: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.settings.bot.is_some() {
            return Err("Bot chats are messaged through their Bot.".into());
        }
        if self.is_remote() {
            return Err("Ask the screen is not available for remote threads.".into());
        }
        if !attachment.is_file() {
            return Err("The captured image is no longer available.".into());
        }
        if self.stopping || self.needs_history_restore() || !self.loaded {
            let replay = attachment.clone();
            let replay_prompt = prompt.clone();
            self.defer_history_action(
                move |this, cx| {
                    let _ = this.ask_screen_submit(replay_prompt, replay, cx);
                },
                cx,
            );
            return Ok(());
        }
        if !self.input.read(cx).content.trim().is_empty() || self.draft_active(cx) {
            return Err(
                "That thread has an unsent draft. Clear it or choose another target.".into(),
            );
        }
        if !self.attachments.contains(&attachment) {
            self.attachments.push(attachment);
        }
        self.input
            .update(cx, |input, cx| input.set_text(prompt, cx));
        self.send(cx);
        Ok(())
    }
    fn send(&mut self, cx: &mut Context<Self>) {
        self.send_follow_up(false, cx);
    }
    /// `invert` sends a mid-turn message the opposite way from the follow-up
    /// preference: queued when it steers, steering when it queues.
    /// Spending budget gate for this chat: a Bot chat checks global + its own
    /// override; any other local chat checks the global cap. Remote threads
    /// are not captured by the local ledger, so they are not budgeted here.
    fn budget_block_for_send(&self) -> Option<native_code_core::usage_ledger::BudgetBlock> {
        if self.is_remote() {
            return None;
        }
        let bot = self
            .settings
            .bot
            .as_ref()
            .map(|context| context.bot.id.as_str());
        crate::runtime::budget_block_for(&self.store, bot)
    }
    fn reject_budget(
        &mut self,
        block: native_code_core::usage_ledger::BudgetBlock,
        cx: &mut Context<Self>,
    ) {
        self.status = block.message.clone();
        cx.emit(BudgetBlocked(block.message));
        cx.notify();
    }
    fn send_follow_up(&mut self, invert: bool, cx: &mut Context<Self>) {
        if self.is_remote() && self.settings.bot.is_none() && self.remote_send_guard(cx) {
            return;
        }
        if self.needs_history_restore() {
            self.defer_history_action(move |this, cx| this.send_follow_up(invert, cx), cx);
            return;
        }
        if self.submit_edited(cx) {
            return;
        }
        if self.handle_local_command(cx) {
            return;
        }
        if self.settings.bot.is_some() {
            if self.attaching || self.input.read(cx).is_composing() {
                return;
            }
            if let Some(block) = self.budget_block_for_send() {
                self.reject_budget(block, cx);
                return;
            }
            let text = self
                .input
                .update(cx, |input, cx| input.take(cx))
                .unwrap_or_default();
            let attachments = std::mem::take(&mut self.attachments);
            if !text.trim().is_empty() || !attachments.is_empty() {
                let previews_steer = cx
                    .try_global::<crate::settings::Preferences>()
                    .is_none_or(|prefs| prefs.follow_up == "steer");
                let prefers_steer = previews_steer != invert;
                let steer = self.busy
                    && prefers_steer
                    && native_code_core::engines::can_steer_harness(&self.summary.provider);
                let mode = if steer {
                    native_code_core::delivery::SendMode::Steer
                } else {
                    native_code_core::delivery::SendMode::Queue
                };
                cx.emit(bot::Submitted {
                    text,
                    attachments,
                    mode,
                });
                cx.notify();
            }
            return;
        }
        if self.settings.worktree_removed {
            self.status = "Select a branch or worktree to continue this conversation.".into();
            cx.notify();
            return;
        }
        if !self.loaded || (self.preparing_worktree && !self.busy && !self.stopping) {
            return;
        }
        if self.draft_active(cx) {
            self.save_message_draft(cx);
            return;
        }
        if !self.folder_selected
            && native_code_core::composer::consume_command(
                &self.input.read(cx).content,
                "add-to-folder",
            )
            .is_some()
        {
            self.request_folder(cx);
            return;
        }
        if self.attaching
            || (!self.input.read(cx).has_message_text() && self.attachments.is_empty())
        {
            return;
        }
        if self.input.read(cx).is_composing() {
            return;
        }
        if let Some(block) = self.budget_block_for_send() {
            self.reject_budget(block, cx);
            return;
        }
        let raw = self
            .input
            .update(cx, |i, cx| i.take(cx))
            .unwrap_or_default();
        let raw = native_code_core::composer::consume_command(&raw, "add-to-folder")
            .map(str::to_owned)
            .unwrap_or(raw);
        self.folder_selected = false;
        let prompt = self.consume_mode_command(raw, cx);
        if prompt.trim().is_empty() && self.attachments.is_empty() {
            return;
        }
        self.completion
            .update(cx, |completion, cx| completion.dismiss(cx));
        let mode = if self.settings.orchestrator {
            Some("orchestrator")
        } else if self.settings.plan {
            Some("plan")
        } else if self.settings.operator {
            Some("operator")
        } else {
            None
        };
        if self.settings.pending_provider_switch.is_some() && self.busy {
            // Picking a provider only arms the change. Sending is what stops
            // the outgoing provider and commits the handoff.
            self.stop(cx);
        }
        if self.sends_as_follow_up() {
            self.enqueue_follow_up_inverted(prompt, mode.map(str::to_owned), invert, cx);
            if self.stopping || self.settings.pending_provider_switch.is_some() {
                // A fresh Send continues the conversation, while older queued
                // messages remain paused after Stop.
                if let Some(id) = self
                    .follow_ups
                    .state
                    .messages
                    .last()
                    .map(|message| message.id.clone())
                {
                    self.follow_ups.continuations.push_back(id);
                    if self.follow_ups.requested.is_none() {
                        self.follow_ups.requested = self.follow_ups.continuations.front().cloned();
                    }
                }
            }
            if mode.is_some() {
                self.clear_submitted_mode(cx);
            }
            return;
        }
        self.planning_orchestration = self.settings.orchestrator;
        self.orchestration_plan = None;
        self.orchestration_error = None;
        self.launch_prompt(prompt, cx);
        if self.busy && mode.is_some() {
            self.clear_submitted_mode(cx);
        }
    }
    /// A message sent now joins the follow-ups instead of starting a turn.
    fn sends_as_follow_up(&self) -> bool {
        self.stopping
            || self.busy
            || self.settings.pending_provider_switch.is_some()
            || (!self.follow_ups.state.messages.is_empty() && !self.follow_ups.state.paused)
    }
    /// The submit icon for a message that will steer or queue, if it will.
    fn follow_up_action(
        &self,
        alternate: bool,
        cx: &gpui::App,
    ) -> Option<(&'static str, &'static str)> {
        // Stop and provider switches send the message as the next turn.
        if (self.is_remote() && !self.remote_follow_ups())
            || self.stopping
            || self.settings.pending_provider_switch.is_some()
            || !self.sends_as_follow_up()
        {
            return None;
        }
        let mode = self.settings.orchestrator || self.settings.plan || self.settings.operator;
        Some(
            if self.busy && !mode && self.steers_follow_up(alternate, cx) {
                ("Steer", "queue-steer")
            } else {
                ("Queue", "queue-list")
            },
        )
    }
    fn launch_prompt(&mut self, prompt: String, cx: &mut Context<Self>) {
        if self.stopping {
            let mode = if self.settings.orchestrator {
                Some("orchestrator")
            } else if self.settings.plan {
                Some("plan")
            } else if self.settings.operator {
                Some("operator")
            } else {
                None
            };
            self.enqueue_follow_up(prompt, mode.map(str::to_owned), cx);
            if let Some(id) = self
                .follow_ups
                .state
                .messages
                .last()
                .map(|message| message.id.clone())
            {
                self.follow_ups.continuations.push_back(id);
                if self.follow_ups.requested.is_none() {
                    self.follow_ups.requested = self.follow_ups.continuations.front().cloned();
                }
            }
            return;
        }
        if !self.history_ready() {
            self.defer_history_action(move |this, cx| this.launch_prompt(prompt, cx), cx);
            return;
        }
        if self.account_switching {
            return;
        }
        if let Some(kind) = Kind::parse(&self.summary.provider)
            && self.settings.account.id != native_code_core::accounts::DEFAULT
            && crate::accounts::get(cx)
                .is_some_and(|center| !center.read(cx).book.exists(kind, &self.settings.account.id))
        {
            self.account_unavailable(cx);
            return;
        }
        self.settings.usage_limit = None;
        self.attach_account(cx);
        let worktree_message = if prompt.trim().is_empty() {
            self.settings
                .attachments
                .iter()
                .chain(&self.attachments)
                .filter_map(|path| path.file_name())
                .map(|name| name.to_string_lossy())
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            prompt.clone()
        };
        if !self.is_remote() {
            if !self.summary.has_messages {
                self.generate_worktree_branch(&worktree_message, cx);
            }
            self.generate_title(&prompt, cx);
        }
        let model_label = self.model_label();
        self.sync_tool_paths(cx);
        self.transcript
            .update(cx, |v, _| v.identity(&self.summary.provider, &model_label));
        self.begin_turn(cx);
        let generation = self.submission_generation;
        let source_provider = self.summary.provider.clone();
        let source_account = self.settings.account.id.clone();
        self.status = if self.settings.pending_provider_switch.is_some() {
            "Preparing handoff…"
        } else {
            "Connecting…"
        }
        .into();
        self.cancel = Arc::new(AtomicBool::new(false));
        let summary = self.summary.clone();
        let store = self.store.clone();
        let cancel = self.cancel.clone();
        // Composer modes reset after Send; the thread grant and running turn's
        // access policy must outlive that reset and edits to the next draft.
        self.settings.operator_enabled |= self.settings.operator;
        self.app_read_only = self.settings.plan
            || self.settings.orchestrator
            || self.settings.access == AccessMode::ReadOnly;
        let mut settings = self.settings.clone();
        if let Some(model) = self.model_info() {
            for control in &model.controls {
                settings
                    .model_settings
                    .entry(control.id.clone())
                    .or_insert_with(|| control.current.clone());
            }
        }
        settings.turn_model = Some(native_code_core::agent::TurnInfo {
            provider: self.summary.provider.clone(),
            model: model_label.to_string(),
            model_id: self
                .model_info()
                .map(|model| model.id.clone())
                .or(self.model.clone()),
            started_at: Some(native_code_core::time::now_ms()),
            ..Default::default()
        });
        if !self.is_remote() && settings.prepared_prompt.is_none() {
            let prepared = self.completion.read(cx).prepare_prompt(&prompt);
            if prepared != prompt {
                settings.prepared_prompt = Some(prepared);
            }
        }
        settings.disable_claude_hooks = cx
            .try_global::<crate::settings::Preferences>()
            .is_some_and(|p| !p.claude_hooks);
        settings.model = self.model.clone();
        // A Bot's turn takes progress notes while it runs.
        self.bot_ui.notes = (settings.bot.is_some() && !self.is_remote())
            .then(native_code_core::bot::proactivity::NoteInbox::default);
        settings.notes = self.bot_ui.notes.clone();
        settings.environment.extend(self.app_environment.clone());
        if settings.remote_action.as_ref().is_none_or(|action| {
            (action["type"] == "send"
                && action["draftBlockId"].is_null()
                && action["planBlockId"].is_null())
                || action["type"] == "draft"
        }) {
            settings
                .attachments
                .extend(std::mem::take(&mut self.attachments));
        }
        if settings
            .remote_action
            .as_ref()
            .is_some_and(|action| action["planBlockId"].is_string())
        {
            settings.attachments.clear();
        }
        self.preparing_worktree = settings.new_worktree && settings.worktree_cwd.is_none();
        if self.preparing_worktree {
            settings.worktree_base = settings.worktree_base.or(self.branch.clone());
            self.status = "Creating worktree…".into();
        }
        if settings.bot.is_none()
            && settings
                .remote_action
                .as_ref()
                .is_none_or(|action| action["type"] == "send")
        {
            self.transcript
                .update(cx, |view, cx| view.submit_prompt(&prompt, &settings, cx));
        }
        if settings.orchestrator {
            settings.plan = true;
            settings.operator = false;
            self.settings.orchestrator = false;
        }
        // On another machine it stays until the message is known to be there.
        if !self.is_remote() && self.settings.handoff.take().is_some() {
            self.save_settings(cx);
        }
        let (controls, control_rx) = std::sync::mpsc::channel();
        self.controls = Some(controls);
        self.approvals.clear();
        self.questions.clear();
        let (tx, rx) = async_channel::bounded(8);
        let mut turn_model_id = settings
            .turn_model
            .as_ref()
            .and_then(|turn| turn.model_id.clone())
            .or_else(|| settings.model.clone());
        let remote_client = self
            .is_remote()
            .then(|| self.remote_state.client.clone())
            .flatten();
        cx.background_executor()
            .spawn(async move {
                if let Some(client) = remote_client {
                    crate::runtime::remote::run_with_client(
                        client, summary, prompt, settings, control_rx, store, cancel, tx,
                    );
                } else {
                    run_turn(summary, prompt, settings, control_rx, store, cancel, tx);
                }
            })
            .detach();
        cx.spawn(async move |this, cx| {
            let mut pending = None;
            loop {
                let first = match pending.take() {
                    Some(update) => update,
                    None => match rx.recv().await {
                        Ok(update) => update,
                        Err(_) => break,
                    },
                };
                // Fold everything queued for this frame into one patch; stop
                // at any update that carries a boundary of its own.
                let mut update = first;
                if crate::runtime::can_coalesce(&update) {
                    while let Ok(next) = rx.try_recv() {
                        if let Err(next) = crate::runtime::coalesce_into(&mut update, next) {
                            pending = Some(next);
                            break;
                        }
                    }
                }
                gpui::frame_stats::count("stream:update");
                let finished = update.finished;
                if this
                    .update(cx, |this, cx| {
                        if this.submission_generation != generation {
                            return;
                        }
                        let stopping = this.stopping;
                        // The final update settles accepted rows and storage.
                        // Ignore streaming notifications after the user stops.
                        if stopping && !finished {
                            return;
                        }
                        let source_selected = this.summary.provider == source_provider
                            && this.settings.account.id == source_account;
                        if let Some(cwd) = update.worktree_cwd
                            && (this.settings.worktree_cwd.as_ref() != Some(&cwd)
                                || this.settings.new_worktree)
                        {
                            this.preparing_worktree = false;
                            this.settings.worktree_cwd = Some(cwd);
                            this.settings.new_worktree = false;
                            this.save_settings(cx);
                            this.generate_worktree_branch(&worktree_message, cx);
                            this.refresh_git(cx);
                        }
                        // The host renamed the conversation; it is not sent back.
                        if let Some(title) = update.title
                            && this.summary.title != title
                        {
                            this.summary.title = title;
                            cx.emit(SessionChanged);
                        }
                        if let Some(commands) = update.commands.filter(|_| source_selected) {
                            this.completion.update(cx, |completion, cx| {
                                completion.set_native_commands(commands, cx)
                            });
                        }
                        let needed_approval = this.needs_approval();
                        let incoming_notification_input = !stopping
                            && (!update.approvals.is_empty() || !update.questions.is_empty());
                        let bot_queue_changed = this.settings.bot.is_some()
                            && (update.turn_ready
                                || update.delivered.is_some()
                                || !update.follow_up_delivered.is_empty()
                                || !update.follow_up_errors.is_empty());
                        let artifacts_changed = update
                            .rows
                            .iter()
                            .any(|row| row.role == native_code_core::artifacts::ROLE);
                        let behind = update.start > this.transcript.read(cx).source_rows().len();
                        if behind {
                            // The worker started after rows this view never
                            // received (a stale or parallel turn wrote them).
                            // Reload the window from storage instead of
                            // patching past its end.
                            this.resync_history(cx);
                        } else {
                            this.transcript.update(cx, |v, cx| {
                                v.patch(update.start, update.rows, cx);
                                if stopping {
                                    v.stop_streaming(cx);
                                }
                            });
                        }
                        if finished {
                            this.transcript
                                .update(cx, |view, cx| view.reload_artifact_cards(cx));
                        }
                        if artifacts_changed || finished {
                            this.refresh_artifacts(cx);
                        }
                        if let Some(id) = update.provider_turn_id {
                            this.transcript
                                .update(cx, |view, _| view.record_provider_turn(id));
                        }
                        if let Some(id) = update.provider_id {
                            if let Some(pending) = this.settings.pending_provider_switch.as_mut()
                                && pending.from == source_provider
                                && pending.account.id == source_account
                            {
                                pending.provider_id = Some(id);
                            } else if source_selected {
                                this.summary.provider_id = Some(id);
                            }
                        }
                        if let Some(handoff) = update.handoff {
                            this.settings.pending_provider_switch = None;
                            this.settings.handoff = handoff;
                            this.save_settings(cx);
                        }
                        if let Some(model) = update.config_model {
                            if let Some(pending) = this.settings.pending_provider_switch.as_mut()
                                && pending.from == source_provider
                                && pending.account.id == source_account
                            {
                                pending.model = Some(model);
                            } else if source_selected {
                                this.model = Some(model.clone());
                                this.settings.model = Some(model);
                            }
                        }
                        if let Some(settings) = update.config_settings {
                            if let Some(pending) = this.settings.pending_provider_switch.as_mut()
                                && pending.from == source_provider
                                && pending.account.id == source_account
                            {
                                pending.model_settings.extend(settings);
                            } else if source_selected {
                                this.settings.model_settings.extend(settings);
                            }
                            this.save_settings(cx);
                        }
                        if let Some((provider, label, model_id)) = update.turn_identity {
                            turn_model_id = model_id.clone();
                            this.transcript.update(cx, |view, _| {
                                view.identity(&provider, &label);
                                if let Some(turn) = view.active_turn()
                                    && let Some(info) = view.turns.get_mut(&turn)
                                {
                                    info.provider = provider;
                                    info.model = label;
                                    info.model_id = model_id;
                                }
                            });
                        }
                        if let Some(model) = update.model {
                            turn_model_id = Some(model.clone());
                            let name: SharedString = this
                                .catalog
                                .iter()
                                .find(|entry| source_selected && entry.id == model)
                                .map(|entry| {
                                    let name = model_display_name_for(
                                        &source_provider,
                                        &entry.id,
                                        &entry.name,
                                    );
                                    name.strip_prefix("Claude ")
                                        .unwrap_or(&name)
                                        .to_owned()
                                        .into()
                                })
                                .unwrap_or_else(|| model_name_for(&source_provider, Some(&model)));
                            if source_selected {
                                this.resolved_model = Some(model);
                            }
                            this.transcript
                                .update(cx, |v, _| v.identity(&source_provider, &name));
                        }
                        if let Some(context) = update.context.filter(|_| source_selected) {
                            this.context = Some(context);
                        }
                        if let Some(metrics) = update.metrics {
                            this.transcript.update(cx, |v, _| v.metrics(metrics));
                        }
                        if update.turn_ready && !stopping {
                            this.follow_ups.ready = true;
                        }
                        for id in update.follow_up_delivered {
                            if this.is_remote() && this.settings.bot.is_some() {
                                this.bot_accepted(std::iter::once(id.as_str()), cx);
                            } else if this.settings.bot.is_some() {
                                this.bot_message_delivered(id, cx);
                            } else {
                                this.follow_up_delivered(&id, cx);
                            }
                        }
                        for (id, error) in update.follow_up_errors {
                            if this.settings.bot.is_some() {
                                this.bot_message_failed(id, error);
                            } else {
                                this.fail_follow_up(&id, error, cx);
                            }
                        }
                        if let Some(id) = update.delivered {
                            if this.is_remote() && this.settings.handoff.take().is_some() {
                                this.save_settings(cx);
                            }
                            if this.settings.bot.is_some() {
                                this.bot_message_delivered(id, cx);
                            } else {
                                this.follow_up_delivered(&id, cx);
                            }
                        }
                        if !stopping || finished {
                            this.status = update.status;
                        }
                        if let Some(tasks) = update.background.filter(|_| !stopping) {
                            this.set_background(tasks, cx);
                        }
                        if !stopping {
                            this.approvals.extend(update.approvals);
                        }
                        for id in update.approvals_resolved {
                            this.approvals.retain(|approval| approval.id != id);
                        }
                        for id in update.questions_resolved {
                            this.questions.retain(|(card, _)| card.read(cx).id() != id);
                        }
                        for request in update.questions.into_iter().filter(|_| !stopping) {
                            let card =
                                cx.new(|cx| crate::questions::QuestionCard::new(request, cx));
                            let events = cx.subscribe(
                                &card,
                                |this, _, reply: &crate::questions::Answered, cx| {
                                    this.answer_question(&reply.id, reply.answers.clone(), cx);
                                },
                            );
                            let keep_open = cx.subscribe(
                                &card,
                                |this, _, request: &crate::questions::KeptOpen, cx| {
                                    if let Some(controls) = &this.controls {
                                        let _ = controls.send(Control {
                                            id: request.id.clone(),
                                            decision: Decision::KeepOpen,
                                        });
                                    }
                                    cx.emit(SessionChanged);
                                    cx.notify();
                                },
                            );
                            this.questions.push_back((card, vec![events, keep_open]));
                            this.status = "Waiting for your answer".into();
                        }
                        if !finished && !this.approvals.is_empty() {
                            this.status = "Waiting for approval".into();
                        } else if !finished && !this.questions.is_empty() {
                            this.status = "Waiting for your answer".into();
                        }
                        if finished {
                            if this.is_remote() {
                                this.settings.remote_action = None;
                                this.remote_state.refreshing = false;
                                if native_code_core::remote::unreachable(&this.status) {
                                    this.remote_state.online = false;
                                }
                            }
                            this.summary.updated_at = native_code_core::time::now_ms();
                            this.busy = false;
                            this.finished_at = if stopping {
                                None
                            } else {
                                Some(std::time::Instant::now())
                            };
                            this.stopping = false;
                            this.clear_background(cx);
                            if this.is_remote() {
                                this.refresh_remote_snapshot(cx);
                            }
                            this.preparing_worktree = false;
                            if !stopping && let Some(limit) = update.usage_limit {
                                this.settings.usage_limit = Some(limit);
                            }
                            if !this.is_remote() {
                                this.detect_usage_limit(cx);
                            }
                            this.review
                                .update(cx, |review, cx| review.set_busy(false, cx));
                            this.follow_ups.ready = false;
                            if this.follow_ups.resuming {
                                this.follow_ups.resuming = false;
                                if !stopping && this.status == "Ready" {
                                    this.follow_ups.state.paused = false;
                                    for message in &mut this.follow_ups.state.messages {
                                        message.error = None;
                                    }
                                    this.save_follow_ups(cx);
                                }
                            }
                            if let Some(id) = this.follow_ups.sending.clone() {
                                this.fail_follow_up(
                                    &id,
                                    "The turn ended before this message was accepted".into(),
                                    cx,
                                );
                            }
                            if this.status != "Ready" && !this.follow_ups.state.messages.is_empty()
                            {
                                this.follow_ups.state.paused = true;
                                this.save_follow_ups(cx);
                            }
                            this.approvals.clear();
                            this.questions.clear();
                            this.controls = None;
                            this.transcript.update(cx, |v, cx| v.streaming(false, cx));
                            let model_id = turn_model_id.clone();
                            // The runtime saved the receipt's stop; settings save the
                            // view's copy next, so it must agree.
                            let stopped = stopping || this.notification_cancelled;
                            this.transcript.update(cx, |view, _| {
                                if let Some(turn) = view.active_turn()
                                    && let Some(info) = view.turns.get_mut(&turn)
                                {
                                    info.model_id = model_id;
                                    info.stopped = stopped;
                                }
                            });
                            if stopping {
                                this.planning_orchestration = false;
                                this.orchestration_progress = None;
                            } else {
                                this.finish_orchestration_plan(cx);
                            }
                            this.settings.turns = this.transcript.read(cx).window_turns();
                            this.save_settings(cx);
                            this.refresh_git(cx);
                            this.run_history_actions(cx);
                            this.bot_flush_external(cx);
                            cx.emit(SessionChanged);
                        } else if incoming_notification_input
                            || bot_queue_changed
                            || needed_approval != this.needs_approval()
                        {
                            cx.emit(SessionChanged);
                        }
                        this.pump_follow_ups(cx);
                        // Advance the shared clock's loops and stream callbacks
                        // inside this content frame instead of adding a frame.
                        // Tests park the executor without advancing the clock.
                        if !cfg!(test) {
                            crate::pulse::ride(cx);
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.emit(SessionChanged);
        cx.notify();
    }
    fn begin_turn(&mut self, cx: &mut Context<Self>) {
        self.submission_generation = self.submission_generation.wrapping_add(1);
        if !self.summary.has_messages {
            self.composer_motion.capture(self.composer_anchor.get());
        }
        self.busy = true;
        self.finished_at = None;
        self.stopping = false;
        self.notification_cancelled = false;
        self.review
            .update(cx, |review, cx| review.set_busy(true, cx));
        self.follow_ups.ready = false;
        self.bot_turn = self
            .bot_turn
            .wrapping_add(1)
            .max(native_code_core::time::now_ms() & 0xffff_ffff);
        self.summary.updated_at = native_code_core::time::now_ms();
        self.transcript.update(cx, |v, cx| v.streaming(true, cx));
        self.summary.has_messages = true;
    }
}

/// A send was rejected because a spending budget is paused/exhausted.
pub(crate) struct BudgetBlocked(pub String);
impl EventEmitter<BudgetBlocked> for Conversation {}
impl EventEmitter<SessionChanged> for Conversation {}
impl EventEmitter<ChooseFolder> for Conversation {}
impl EventEmitter<OpenSessionChanges> for Conversation {}
impl EventEmitter<BranchCreated> for Conversation {}
impl EventEmitter<Transfer> for Conversation {}
impl EventEmitter<composer_features::StartOrchestration> for Conversation {}
impl EventEmitter<composer_features::StopOrchestration> for Conversation {}

impl Conversation {
    pub(crate) fn install_transfer(
        &mut self,
        settings: Settings,
        prompt: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.editing_last_turn.pending() {
            self.defer_edit_transfer(settings, prompt, cx);
            return;
        }
        if self.needs_history_restore() || self.stopping {
            self.defer_history_action(
                move |this, cx| {
                    // Bot callers may configure their live context immediately
                    // after installing a transfer. Keep that context at replay.
                    let bot = this.settings.bot.take();
                    let environment = std::mem::take(&mut this.settings.environment);
                    let mut settings = settings;
                    if settings.bot.is_none() {
                        settings.bot = bot;
                    }
                    settings.environment.extend(environment);
                    match prompt {
                        Some(prompt) if this.preserve_new_composer(cx) => {
                            this.install_transfer(settings, None, cx);
                            this.enqueue_restored_prompt(prompt, cx);
                        }
                        prompt => this.install_transfer(settings, prompt, cx),
                    }
                },
                cx,
            );
            return;
        }
        self.model = settings.model.clone();
        self.settings = settings;
        self.attach_account(cx);
        // A remote conversation is ready when its machine says so.
        if !self.is_remote() || self.remote_state.online {
            self.loaded = true;
            self.status = "Ready".into();
            self.refresh_catalog(cx);
            self.refresh_git(cx);
        }
        if let Some(prompt) = prompt {
            self.input.update(cx, |i, cx| i.set_text(prompt, cx));
            self.send(cx);
        } else {
            cx.notify();
        }
    }
    fn close_response_menu(&mut self, cx: &mut Context<Self>) {
        self.response_menu = None;
        self.response_request = None;
        self.transcript.update(cx, |view, cx| {
            view.target_action = None;
            cx.notify();
        });
        cx.notify();
    }
    fn response_request(
        &mut self,
        request: &ResponseRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match request {
            ResponseRequest::Branch { message, through } => {
                self.branch_conversation(*message, *through, cx)
            }
            ResponseRequest::RemotePlan { id, text, build } => {
                self.remote_plan_request(id, text, *build, cx)
            }
            ResponseRequest::QuoteSelection { text } => self.bot_quote(text, window, cx),
            ResponseRequest::EditLastTurn { turn } => self.begin_edit_last_turn(*turn, window, cx),
            ResponseRequest::Draft { send } => self.draft_action(*send, cx),
            ResponseRequest::SendText { text } => {
                if self.input.read(cx).is_composing() {
                    return;
                }
                self.input
                    .update(cx, |input, cx| input.set_text(text.clone(), cx));
                self.send(cx);
            }
            ResponseRequest::SaveTodo {
                turn,
                text,
                selection,
            } => {
                let turn = *turn;
                let title = {
                    let title = self.display_title();
                    if *selection || title.trim().is_empty() || title == "New session" {
                        native_code_core::notes::title(text)
                    } else {
                        title
                    }
                };
                let body = text.clone();
                let session_id = self.summary.id;
                let cwd = self.summary.cwd.clone();
                let store = self.store.clone();
                let work = cx.background_executor().spawn(async move {
                    let store = locked(&store)?;
                    let source_session_id = store.persisted_session_id(session_id).ok();
                    store
                        .create_todo(&native_code_core::todos::TodoCreate {
                            title,
                            body,
                            project: Some(cwd)
                                .filter(|path| native_code_core::notes::is_project(path)),
                            source_session_id,
                            ..Default::default()
                        })
                        .map(|_| ())
                });
                cx.spawn(async move |this, cx| {
                    let result = work.await;
                    let _ = this.update(cx, |this, cx| {
                        this.transcript
                            .update(cx, |view, cx| view.todo_result(turn, result, cx));
                        cx.emit(SessionChanged);
                    });
                })
                .detach();
            }
            ResponseRequest::Target { turn, kind, anchor } => {
                if self
                    .response_request
                    .is_some_and(|(at, k, _)| at == *turn && k == *kind)
                {
                    self.close_response_menu(cx);
                    return;
                }
                let turn = *turn;
                let kind = *kind;
                let token = Instant::now();
                let anchor = anchor.clone();
                self.menu = None;
                self.git_picker = None;
                self.response_request = Some((turn, kind, token));
                self.transcript.update(cx, |view, cx| {
                    view.target_action = Some((turn, kind));
                    cx.notify();
                });
                self.open_response_menu(turn, kind, token, anchor, window, cx);
                cx.notify();
            }
        }
    }
    fn branch_conversation(&mut self, message: usize, through: usize, cx: &mut Context<Self>) {
        if self.is_remote() {
            self.status = "Branching remote conversations is not supported yet.".into();
            cx.notify();
            return;
        }
        let store = self.store.clone();
        let source = self.summary.id;
        let work = cx.background_executor().spawn(async move {
            let mut store = locked(&store)?;
            store.branch_session(source, message, through)
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(branch) => {
                    this.status = "Branched conversation".into();
                    cx.emit(BranchCreated {
                        summary: branch.summary,
                    });
                    cx.notify();
                }
                Err(error) => {
                    this.status = format!("Could not branch conversation: {error}");
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn export_conversation(&mut self, format: ExportFormat, cx: &mut Context<Self>) {
        let directory = {
            let cwd = std::path::PathBuf::from(&self.summary.cwd);
            if cwd.is_dir() { cwd } else { crate::data_dir() }
        };
        let filename = native_code_core::transcript::export::suggested_filename(
            &self.summary.title,
            self.summary.id,
            format.extension(),
        );
        let prompt = cx.prompt_for_new_path(&directory, Some(&filename));
        let store = self.store.clone();
        let id = self.summary.id;
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = prompt.await else {
                return;
            };
            let work = cx.background_executor().spawn(async move {
                let export = locked(&store)?.export_conversation(id)?;
                let content = match format {
                    ExportFormat::Markdown => export.to_markdown(),
                    ExportFormat::Json => export.to_json_pretty()?,
                };
                std::fs::write(&path, content).map_err(|error| error.to_string())
            });
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    this.status = format!(
                        "Could not export conversation as {}: {error}",
                        format.label()
                    );
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn copy_conversation(&mut self, format: ExportFormat, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let id = self.summary.id;
        let work = cx.background_executor().spawn(async move {
            let export = locked(&store)?.export_conversation(id)?;
            match format {
                ExportFormat::Markdown => Ok::<_, String>(export.to_markdown()),
                ExportFormat::Json => export.to_json_pretty(),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(text) => {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                    this.status = format!("Copied conversation as {}", format.label());
                    cx.notify();
                }
                Err(error) => {
                    this.status =
                        format!("Could not copy conversation as {}: {error}", format.label());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn conversation_action(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        match id {
            "export-markdown" => self.export_conversation(ExportFormat::Markdown, cx),
            "export-json" => self.export_conversation(ExportFormat::Json, cx),
            "copy-markdown" => self.copy_conversation(ExportFormat::Markdown, cx),
            "copy-json" => self.copy_conversation(ExportFormat::Json, cx),
            _ => return false,
        }
        true
    }

    /// The pinned strip above the transcript: one jump button per pinned message.
    fn pinned_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.chat_meta.pinned.is_empty() {
            return None;
        }
        let rows = self.transcript.read(cx).history_rows();
        let entries: Vec<(usize, String)> = self
            .chat_meta
            .pinned
            .iter()
            .map(|&start| {
                let end = rows
                    .get(start + 1..)
                    .and_then(|tail| tail.iter().position(|row| row.first))
                    .map_or(rows.len(), |offset| start + 1 + offset);
                let text: String = rows
                    .get(start..end)
                    .unwrap_or(&[])
                    .iter()
                    .filter(|row| {
                        row.role != native_code_core::transcript::attachments::ROLE
                            && row.role != "bot-system"
                    })
                    .map(|row| row.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                let label = if text.is_empty() {
                    "Pinned message".to_owned()
                } else {
                    let mut preview: String = text.chars().take(64).collect();
                    if text.chars().count() > 64 {
                        preview.push('…');
                    }
                    preview
                };
                (start, label)
            })
            .collect();
        let transcript = self.transcript.clone();
        Some(
            div()
                .id("pinned-messages-bar")
                .debug_selector(|| "pinned-messages-bar".into())
                .w_full()
                .flex()
                .justify_center()
                .pb(px(6.))
                .child(
                    div()
                        .w_full()
                        .max_w(px(COMPOSER_COLUMN))
                        .mx(px(16.))
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px(6.))
                        .rounded(px(12.))
                        .border_1()
                        .border_color(content(0.1))
                        .bg(content(0.045))
                        .px_2()
                        .py_1p5()
                        .text_size(px(12.))
                        .text_color(content(0.72))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .flex_shrink_0()
                                .text_color(content(0.55))
                                .child(icon("pin", 12.))
                                .child("Pinned"),
                        )
                        .children(entries.into_iter().map(|(start, label)| {
                            let selector = format!("pinned-message-{start}");
                            let transcript = transcript.clone();
                            div()
                                .id(("pinned-message", start))
                                .debug_selector(move || selector.clone())
                                .role(Role::Button)
                                .aria_label(format!("Jump to pinned message: {label}"))
                                .cursor_pointer()
                                .max_w(px(220.))
                                .truncate()
                                .px(px(7.))
                                .h(px(24.))
                                .rounded(px(8.))
                                .flex()
                                .items_center()
                                .bg(content(0.06))
                                .text_color(content(0.85))
                                .hover(|style| style.bg(content(0.14)).text_color(content(1.)))
                                .focus_visible(|style| style.border_2().border_color(content(0.65)))
                                .child(label)
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    transcript
                                        .update(cx, |view, cx| view.jump_to_message(start, cx));
                                }))
                        })),
                )
                .into_any_element(),
        )
    }

    fn finish_response_target(
        &mut self,
        turn: usize,
        kind: native_code_core::response::TransferKind,
        id: &str,
        cx: &mut Context<Self>,
    ) {
        let Ok(target) = serde_json::from_str::<native_code_core::response::Target>(id) else {
            return;
        };
        let from = self
            .transcript
            .read(cx)
            .turns
            .get(&turn)
            .map(|t| t.provider.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.summary.provider)
            .to_owned();
        let (rows, through) = self.transcript.read(cx).response_rows(turn);
        let transfer = Transfer {
            kind,
            target,
            from,
            turn: rows,
            through,
            cwd: self.summary.cwd.clone(),
            title: self.summary.title.clone(),
            settings: self.settings.clone(),
        };
        self.close_response_menu(cx);
        cx.emit(transfer);
    }
    pub(crate) fn worktree_deleted(
        &mut self,
        summary: Session,
        settings: Settings,
        cx: &mut Context<Self>,
    ) {
        self.summary = summary;
        self.settings = settings;
        self.context = None;
        self.status = "Worktree deleted".into();
        self.refresh_git(cx);
        cx.emit(SessionChanged);
        cx.notify();
    }
    /// App data folder (parent of the open store), matching Settings.
    pub(crate) fn data_folder(&self) -> Option<std::path::PathBuf> {
        crate::runtime::locked(&self.store)
            .ok()
            .and_then(|store| store.data_dir().map(std::path::Path::to_path_buf))
    }
    fn execution_cwd(&self) -> &str {
        if self.settings.worktree_removed {
            return &self.summary.cwd;
        }
        self.settings
            .worktree_cwd
            .as_deref()
            .unwrap_or(&self.summary.cwd)
    }
    fn sync_tool_paths(&mut self, cx: &mut Context<Self>) {
        let cwd = self.execution_cwd().to_owned();
        self.transcript.update(cx, |view, cx| {
            if view.file_link_base.as_deref() != Some(cwd.as_str()) {
                view.file_link_base = Some(cwd);
                cx.notify();
            }
        });
    }
    /// The review card follows the checkout and rereads its recorded turn.
    pub(crate) fn sync_review(&mut self, cx: &mut Context<Self>) {
        self.sync_tool_paths(cx);
        if self.settings.bot.is_some() || self.is_remote() {
            return;
        }
        self.collect_session_edits(cx);
        let cwd = self.execution_cwd().to_owned();
        self.review.update(cx, |review, cx| {
            if review.session().1 == cwd {
                review.refresh(cx);
            } else {
                review.set_cwd(cwd, cx);
            }
        });
    }
    fn refresh_git(&mut self, cx: &mut Context<Self>) {
        self.sync_review(cx);
        self.load_git(cx);
    }
    fn load_git(&mut self, cx: &mut Context<Self>) {
        let cwd = self.execution_cwd().to_owned();
        let work_cwd = cwd.clone();
        let work = cx
            .background_executor()
            .spawn(async move { crate::git_cache::load(Path::new(&work_cwd)).ok() });
        cx.spawn(async move |this, cx| {
            let git = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.execution_cwd() == cwd {
                    this.branch = git.as_ref().and_then(|s| s.current.clone());
                    this.git = git;
                    cx.notify();
                }
            });
        })
        .detach();
    }
    fn prepare_worktree(&mut self, cx: &mut Context<Self>) {
        self.preparing_worktree = true;
        self.status = "Creating worktree…".into();
        let cwd = self.summary.cwd.clone();
        let base = self
            .settings
            .worktree_base
            .clone()
            .or(self.branch.clone())
            .unwrap_or_else(|| "HEAD".into());
        let id = self.summary.id;
        let work = cx.background_executor().spawn(async move {
            native_code_core::git::create_worktree(Path::new(&cwd), &base, id)
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.preparing_worktree = false;
                match result {
                    Ok(path) => {
                        this.settings.worktree_cwd = Some(path.to_string_lossy().into_owned());
                        this.settings.new_worktree = false;
                        this.save_settings(cx);
                        this.refresh_git(cx);
                        if this.follow_ups.state.messages.is_empty() {
                            this.send(cx);
                        } else {
                            this.pump_follow_ups(cx);
                        }
                    }
                    Err(error) => {
                        this.status = error.clone();
                        if let Some(message) = this.follow_ups.state.messages.first() {
                            let id = message.id.clone();
                            this.fail_follow_up(&id, error, cx);
                        }
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }
    fn open_git(&mut self, mode: GitMode, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.preparing_worktree {
            return;
        }
        if self.git_picker.take().is_some() {
            self.git_events = None;
            window.focus(&self.input.focus_handle(cx), cx);
            cx.notify();
            return;
        }
        self.menu = None;
        let cwd = self.execution_cwd().into();
        let selected = if mode == GitMode::Base {
            self.settings.worktree_base.clone().or(self.branch.clone())
        } else {
            self.branch.clone()
        };
        let picker = cx.new(|cx| GitPicker::new(cwd, mode, selected, cx));
        self.git_events =
            Some(
                cx.subscribe_in(&picker, window, |this, _, event: &GitPicked, window, cx| {
                    match event {
                        GitPicked::Changed => {
                            if this.settings.worktree_removed {
                                this.settings.worktree_removed = false;
                                this.settings.worktree_cwd = None;
                                this.save_settings(cx);
                            }
                            this.refresh_git(cx);
                        }
                        GitPicked::Base(base) => {
                            this.settings.worktree_base = Some(base.clone());
                            this.save_settings(cx);
                        }
                        GitPicked::Worktree(path) => {
                            if !this.use_existing_worktree(path, cx) {
                                return;
                            }
                        }
                        GitPicked::Dismissed => {}
                    }
                    this.git_picker = None;
                    this.git_events = None;
                    window.focus(&this.input.focus_handle(cx), cx);
                    cx.notify();
                }),
            );
        window.focus(&picker.read(cx).focus(cx), cx);
        self.git_picker = Some(picker);
        cx.notify();
    }
    fn use_existing_worktree(&mut self, path: &str, cx: &mut Context<Self>) -> bool {
        if self.summary.has_messages && !self.settings.worktree_removed {
            return false;
        }
        self.settings.worktree_removed = false;
        self.settings.worktree_cwd = (native_code_core::files::path_key(path)
            != native_code_core::files::path_key(&self.summary.cwd))
        .then(|| path.to_owned());
        self.settings.new_worktree = false;
        self.save_settings(cx);
        self.refresh_git(cx);
        true
    }
    fn refresh_catalog(&mut self, cx: &mut Context<Self>) {
        if cfg!(test) {
            return;
        }
        let provider = self.summary.provider.clone();
        self.attach_account(cx);
        self.catalog_epoch += 1;
        let epoch = self.catalog_epoch;
        let account = self.settings.account.clone();
        let remote_project = self.is_remote().then(|| self.summary.cwd.clone());
        let lookup_provider = provider.clone();
        let work = cx.background_executor().spawn(async move {
            if let Some(project) = remote_project {
                native_code_core::catalog::remote_models(&project, &lookup_provider)
            } else if native_code_core::engines::is_custom_harness(&lookup_provider) {
                native_code_core::engines::find_checked(&lookup_provider)
                    .and_then(|engine| catalog::models_for_engine(&engine))
            } else {
                let kind = Kind::parse(&lookup_provider)
                    .ok_or_else(|| format!("Unknown provider: {lookup_provider}"))?;
                catalog::models_for(kind, &account)
            }
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.summary.provider == provider && this.catalog_epoch == epoch {
                    match result {
                        Ok(models) => {
                            this.catalog = models;
                            if this.is_remote() && this.model.is_none() {
                                this.model = this
                                    .catalog
                                    .iter()
                                    .find(|m| m.default)
                                    .or_else(|| this.catalog.first())
                                    .map(|m| m.id.clone());
                                this.settings.model = this.model.clone();
                                this.save_settings(cx);
                            }
                        }
                        Err(_) => {
                            if native_code_core::engines::is_custom_harness(&provider) {
                                this.catalog.clear();
                            }
                        }
                    }
                    cx.emit(SessionChanged);
                    cx.notify();
                }
            });
        })
        .detach();
    }
    fn model_info(&self) -> Option<&Model> {
        match self.model.as_deref().or(self.resolved_model.as_deref()) {
            Some(id) => self.catalog.iter().find(|m| m.id == id),
            None => self
                .catalog
                .iter()
                .find(|m| m.default)
                .or_else(|| self.catalog.first()),
        }
    }
    /// A new tab shows the model and access it was created with from its
    /// first frame instead of flipping when the stored settings load.
    pub(crate) fn seed_new_settings(&mut self, settings: Settings, cx: &mut Context<Self>) {
        if self.loaded || self.settings.revision != 0 {
            return;
        }
        if settings.model.is_some() {
            self.model = settings.model.clone();
        }
        self.settings = settings;
        cx.notify();
    }
    fn save_settings(&mut self, cx: &mut Context<Self>) {
        self.settings.revision = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos() as u64;
        let mut settings = self.settings.clone();
        settings.model = self.model.clone();
        let store = self.store.clone();
        let id = self.summary.id;
        let provider = self.summary.provider.clone();
        let remote = self.is_remote();
        let title = (!self.summary.has_messages).then(|| self.summary.title.clone());
        cx.background_executor()
            .spawn(async move {
                let saved = locked(&store).and_then(|s| {
                    s.configure_agent(id, &provider, &settings)?;
                    if let Some(title) = title
                        && s.agent_settings(id)?
                            .is_some_and(|saved| saved.revision == settings.revision)
                    {
                        s.title(id, &title)?;
                    }
                    Ok(())
                });
                if saved.is_ok() && remote {
                    let _ = crate::runtime::remote::configure_saved(store, id);
                }
            })
            .detach();
    }
    fn menu_choice(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.git_action_choice(id, cx) {
            return;
        }
        if self.conversation_action(id, cx) {
            return;
        }
        if let Some(rest) = id.strip_prefix("capability:") {
            use native_code_core::capabilities::{Capability, CapabilityOverride, resolve};
            let parts: Vec<&str> = rest.split(':').collect();
            if parts.len() == 3
                && parts[0] == "thread"
                && let Some(capability) = Capability::from_id(parts[1])
            {
                let store = self.store.clone();
                let session = self.summary.id;
                let bot = self
                    .settings
                    .bot
                    .as_ref()
                    .map(|context| context.bot.capabilities);
                // A switch flips the effective state; a named value sets it.
                let choice = parts[2].to_owned();
                let work = cx.background_executor().spawn(async move {
                    let store = crate::runtime::locked(&store)?;
                    let mut caps = store.session_capabilities(session)?;
                    let value = if choice == "toggle" {
                        let effective =
                            resolve(native_code_core::capabilities::global(), caps, bot);
                        if effective.get(capability) {
                            CapabilityOverride::Off
                        } else {
                            CapabilityOverride::On
                        }
                    } else {
                        CapabilityOverride::from_id(&choice)
                    };
                    caps.set(capability, value);
                    store.save_session_capabilities(session, &caps)?;
                    Ok::<_, String>(caps)
                });
                cx.spawn(async move |this, cx| {
                    let result = work.await;
                    let _ = this.update(cx, |this, cx| {
                        match result {
                            Ok(caps) => this.thread_capabilities = caps,
                            Err(error) => this.status = error,
                        }
                        this.refresh_sandbox_capable();
                        cx.emit(SessionChanged);
                        cx.notify();
                    });
                })
                .detach();
            }
            return;
        }
        if let Some(rest) = id.strip_prefix("backdrop:thread:") {
            use native_code_core::backdrop::BackdropKind;
            // "inherit" clears the thread's kind; a known id pins it.
            let kind = if rest == "inherit" {
                None
            } else {
                BackdropKind::from_id(rest)
            };
            if rest == "inherit" || kind.is_some() {
                let previous = self.backdrop_override;
                let mut override_ = self.backdrop_override;
                override_.kind = kind;
                if override_ != previous {
                    self.backdrop_override = override_;
                    let store = self.store.clone();
                    let session = self.summary.id;
                    let work = cx.background_executor().spawn(async move {
                        let store = crate::runtime::locked(&store)?;
                        store.save_session_backdrop(session, &override_)
                    });
                    cx.spawn(async move |this, cx| {
                        let result = work.await;
                        if let Err(error) = result {
                            let _ = this.update(cx, |this, cx| {
                                this.backdrop_override = previous;
                                this.status = error;
                                cx.notify();
                            });
                        }
                    })
                    .detach();
                }
                cx.emit(SessionChanged);
                cx.notify();
            }
            return;
        }
        if let Some(choice) = id.strip_prefix("environment:") {
            self.choose_environment(choice, cx);
            return;
        }
        if let Some(choice) = id.strip_prefix("recent-model:") {
            if let Ok((provider, model)) = serde_json::from_str::<(String, Option<String>)>(choice)
                && native_code_core::engines::provider_known(&provider)
            {
                let picked = ModelPicked(provider, model);
                if self.apply_model_pick(&picked, cx) {
                    remember_model_for(&picked.0, picked.1, cx);
                }
            }
            return;
        }
        if let Some(id) = id.strip_prefix("usage-account:") {
            if let Some(center) = crate::accounts::get(cx)
                && let Some(kind) = Kind::parse(&self.summary.provider)
                && center.read(cx).book.exists(kind, id)
            {
                let profile = center.read(cx).profile(id);
                self.switch_account(profile, cx);
            }
            return;
        }
        if id == "fallback-clear" {
            if self.settings.fallback.take().is_some() {
                self.save_settings(cx);
                cx.emit(SessionChanged);
                cx.notify();
            }
            return;
        }
        if let Some(effort) = id.strip_prefix("fallback-effort:") {
            if let Some(target) = &mut self.settings.fallback {
                target.effort = (!effort.is_empty()).then(|| effort.to_owned());
                self.save_settings(cx);
                cx.emit(SessionChanged);
                cx.notify();
            }
            return;
        }
        if std::env::var_os("NATIVE_CODE_NATIVE_TRACE").is_some() {
            eprintln!("native settings session={} action={id}", self.summary.id);
        }
        if let Some(mode) = id.strip_prefix("access:") {
            self.settings.access = AccessMode::from_id(mode);
            remember_access(self.settings.access, cx);
        } else if let Some(effort) = id.strip_prefix("effort:") {
            self.set_effort_choice(effort, cx);
        } else if let Some(tier) = id.strip_prefix("tier:") {
            self.settings.service_tier = (!tier.is_empty()).then(|| tier.to_owned());
            self.settings.model_settings.remove("serviceTier");
        } else if let Some(setting) = id.strip_prefix("model-setting:") {
            if let Ok((key, value)) = serde_json::from_str::<(String, String)>(setting) {
                if is_effort_key(&key)
                    && (!self.is_remote() || matches!(key.as_str(), "effort" | "reasoningEffort"))
                {
                    self.set_effort_choice(&value, cx);
                }
                self.settings.model_settings.insert(key, value);
            }
        } else if let Some(key) = id.strip_prefix("model-toggle:") {
            let current = self
                .settings
                .model_settings
                .get(key)
                .map(String::as_str)
                .or_else(|| {
                    self.model_info()
                        .and_then(|model| model.controls.iter().find(|c| c.id == key))
                        .map(|c| c.current.as_str())
                });
            let value = if current == Some("true") {
                "false"
            } else {
                "true"
            };
            self.settings
                .model_settings
                .insert(key.to_owned(), value.to_owned());
        } else {
            match id {
                "workspace:current" => {
                    self.settings.worktree_removed = false;
                    self.settings.new_worktree = false;
                    self.settings.worktree_cwd = None;
                    self.refresh_git(cx);
                }
                "workspace:new" => {
                    self.settings.worktree_removed = false;
                    self.settings.new_worktree = true;
                    self.settings.worktree_cwd = None;
                    self.settings.worktree_base =
                        self.settings.worktree_base.clone().or(self.branch.clone());
                    self.refresh_git(cx);
                }
                "fast" => self.settings.fast = !self.settings.fast,
                "fast:on" => self.settings.fast = true,
                "fast:off" => self.settings.fast = false,
                "thinking" => {
                    self.settings.thinking = Some(!self.settings.thinking.unwrap_or(false))
                }
                "plan" | "operator" | "orchestrator" | "draft" => {
                    self.toggle_mode(id, cx);
                    return;
                }
                _ => return,
            }
        }
        self.save_settings(cx);
        cx.notify();
    }
    fn set_effort_choice(&mut self, effort: &str, cx: &mut Context<Self>) {
        self.settings
            .model_settings
            .retain(|key, _| !is_effort_key(key));
        self.settings.effort = (!effort.is_empty()).then(|| effort.to_owned());
        let provider = self.summary.provider.clone();
        if cx.has_global::<crate::settings::Preferences>() {
            cx.update_global::<crate::settings::Preferences, _>(|prefs, _| {
                if effort.is_empty() {
                    prefs.provider_efforts.remove(&provider);
                } else {
                    prefs.provider_efforts.insert(provider, effort.to_owned());
                }
            });
        }
    }
    fn selected_effort(&self) -> Option<&str> {
        self.settings
            .effort
            .as_deref()
            .or_else(|| {
                [
                    "effort",
                    "reasoning",
                    "reasoningEffort",
                    "reasoning_effort",
                    "variant",
                ]
                .into_iter()
                .find_map(|key| self.settings.model_settings.get(key).map(String::as_str))
            })
            .or_else(|| self.model_info().and_then(|m| m.default_effort.as_deref()))
            .or_else(|| {
                self.model_info()
                    .and_then(|m| m.efforts.first().map(String::as_str))
            })
    }
    fn effort_label(&self) -> SharedString {
        effort_name(self.selected_effort().unwrap_or("default")).into()
    }
    fn effort_setting_label(&self) -> &'static str {
        if Kind::parse(&self.summary.provider) == Some(Kind::Codex) {
            "Reasoning"
        } else {
            "Effort"
        }
    }
    fn selected_tier(&self) -> Option<&str> {
        self.settings
            .service_tier
            .as_deref()
            .or_else(|| {
                self.settings
                    .model_settings
                    .get("serviceTier")
                    .map(String::as_str)
            })
            .filter(|value| !value.is_empty() && *value != "default")
    }
    /// The model trigger's fast-mode bolt: shown while fast mode is on,
    /// unless beside mode already has its own Fast pill.
    fn trigger_fast(&self, beside: bool) -> bool {
        self.model_info().is_some_and(|model| {
            model.fast
                && self.settings.fast
                && !(beside && model.efforts.is_empty() && model.tiers.is_empty())
        })
    }
    /// Combined ModelPicker trigger; beside mode renders these as separate pills.
    fn trigger_effort_label(&self) -> Option<SharedString> {
        if let Some(model) = self.model_info() {
            if let Some(control) = model.controls.iter().find(|control| {
                !model_control_toggle(control)
                    && matches!(
                        control.id.as_str(),
                        "effort"
                            | "reasoning"
                            | "reasoningEffort"
                            | "reasoning_effort"
                            | "thinking"
                            | "variant"
                    )
            }) {
                let selected = self
                    .settings
                    .model_settings
                    .get(&control.id)
                    .unwrap_or(&control.current);
                return Some(
                    control
                        .choices
                        .iter()
                        .find(|(value, _)| value == selected)
                        .map(|(_, label)| label)
                        .unwrap_or(selected)
                        .clone()
                        .into(),
                );
            }
            return (!model.efforts.is_empty()).then(|| self.effort_label());
        }
        // Keep the saved effort visible while the live catalog is loading.
        self.settings.effort.as_ref().map(|_| self.effort_label())
    }
    fn effort_items(&self) -> Vec<MenuAction> {
        self.model_info().map_or_else(Vec::new, |model| {
            model
                .efforts
                .iter()
                .map(|effort| {
                    MenuAction::new(format!("effort:{effort}"), effort_name(effort))
                        .checked(self.selected_effort() == Some(effort.as_str()))
                })
                .collect()
        })
    }
    /// The pill's label, which drops the catalog names' "Claude " prefix.
    fn model_label(&self) -> SharedString {
        let name = self
            .model_info()
            .map(|m| model_display_name_for(&self.summary.provider, &m.id, &m.name))
            .unwrap_or_else(|| {
                model_name_for(
                    &self.summary.provider,
                    self.model.as_deref().or(self.resolved_model.as_deref()),
                )
            });
        if self.summary.provider == Kind::Claude.id() {
            name.strip_prefix("Claude ")
                .map_or(name.clone(), |short| short.to_owned().into())
        } else {
            name
        }
    }
    /// A different provider is armed for the next submission. The running
    /// provider retains its controls, account and immutable turn identity.
    pub(super) fn apply_model_pick(
        &mut self,
        picked: &ModelPicked,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.editing_last_turn.pending() || self.status == "Preparing handoff…" {
            return false;
        }
        let target = picked.0.clone();
        let changed_model = self.summary.provider != target || self.model != picked.1;
        if std::env::var_os("NATIVE_CODE_NATIVE_TRACE").is_some() {
            eprintln!(
                "native model session={} provider={target} model={:?}",
                self.summary.id, picked.1
            );
        }
        if self.summary.provider != target {
            let reverting = self
                .settings
                .pending_provider_switch
                .as_ref()
                .is_some_and(|pending| pending.from == target);
            let restored = reverting
                .then(|| self.settings.pending_provider_switch.clone())
                .flatten();
            let changed = locked(&self.store).and_then(|store| {
                store.change_provider(self.summary.id, &target)?;
                if let Some(id) = restored
                    .as_ref()
                    .and_then(|pending| pending.provider_id.as_deref())
                {
                    store.provider_id(self.summary.id, id)?;
                }
                Ok(())
            });
            if let Err(error) = changed {
                self.status = error;
                cx.notify();
                return false;
            }
            if let Some(pending) = restored {
                self.settings.account = pending.account;
                self.summary.provider_id = pending.provider_id;
                self.settings.pending_provider_switch = None;
                self.settings.handoff = None;
            } else {
                let has_history = self.busy
                    || self
                        .transcript
                        .read(cx)
                        .source_rows()
                        .iter()
                        .any(|row| row.is_prompt());
                if has_history && self.settings.pending_provider_switch.is_none() {
                    self.settings.pending_provider_switch =
                        Some(native_code_core::agent::ProviderSwitch {
                            from: self.summary.provider.clone(),
                            model_label: self.model_label().to_string(),
                            cwd: self.execution_cwd().to_owned(),
                            model: self.model.clone(),
                            model_settings: self.settings.model_settings.clone(),
                            effort: self.settings.effort.clone(),
                            fast: self.settings.fast,
                            service_tier: self.settings.service_tier.clone(),
                            thinking: self.settings.thinking,
                            skip_outgoing_recap: self.settings.usage_limit.is_some(),
                            account: self.settings.account.clone(),
                            provider_id: self.summary.provider_id.clone(),
                        });
                }
                self.settings.account = crate::accounts::get(cx)
                    .map(|center| {
                        Kind::parse(&target)
                            .map(|kind| center.read(cx).selected(kind, &self.summary.cwd))
                            .unwrap_or_default()
                    })
                    .unwrap_or_default();
                self.summary.provider_id = None;
                if let Some(pending) = &self.settings.pending_provider_switch {
                    self.settings.handoff = Some(native_code_core::agent::Handoff {
                        from: pending.from.clone(),
                        brief: native_code_core::response::handoff(
                            self.transcript.read(cx).source_rows(),
                        ),
                        ..Default::default()
                    });
                }
            }
            self.summary.provider = target.clone();
            self.completion
                .update(cx, |completion, cx| completion.set_provider(&target, cx));
            self.catalog.clear();
            if !self.summary.has_messages {
                self.summary.title = format!("New {} session", provider_label(&target));
            }
        }
        self.model = picked.1.clone();
        if let Some(context) = &mut self.context {
            context.window = None;
        }
        let store = self.store.clone();
        let id = self.summary.id;
        let context = self.context;
        cx.background_executor()
            .spawn(async move {
                if let Some(context) = context {
                    let _ = locked(&store).and_then(|s| s.save_context_usage(id, &context));
                }
            })
            .detach();
        self.resolved_model = None;
        self.settings.effort = preferred_effort(&self.summary.provider, cx);
        self.settings.fast = false;
        self.settings.thinking = None;
        self.settings.service_tier = None;
        self.settings.model_settings.clear();
        if changed_model && self.settings.usage_limit.is_some() && !self.busy {
            self.recover_usage_after_model_change(cx);
        }
        self.refresh_catalog(cx);
        self.save_settings(cx);
        cx.emit(SessionChanged);
        true
    }
    /// Applies a fallback model from the existing harness+model picker. The
    /// effort resets when the target changes.
    fn set_fallback_model(&mut self, picked: &ModelPicked, cx: &mut Context<Self>) -> bool {
        let profile = if picked.0 == self.summary.provider {
            self.settings.account.clone()
        } else {
            Default::default()
        };
        let model = picked.1.clone().or_else(|| {
            if let Some(kind) = Kind::parse(&picked.0) {
                native_code_core::catalog::cached_models_for(kind, &profile).and_then(|models| {
                    models
                        .iter()
                        .find(|model| model.default)
                        .or_else(|| models.first())
                        .map(|model| model.id.clone())
                })
            } else {
                native_code_core::engines::find_checked(&picked.0)
                    .ok()
                    .and_then(|engine| engine.model)
            }
        });
        let Some(model) = model else {
            self.status = "Choose a specific model for the fallback.".into();
            cx.notify();
            return false;
        };
        let previous = self.settings.fallback.clone();
        let same = previous
            .as_ref()
            .is_some_and(|target| target.harness == picked.0 && target.model == model);
        let next = native_code_core::agent::FallbackTarget {
            harness: picked.0.clone(),
            model,
            model_settings: if same {
                previous
                    .as_ref()
                    .map(|target| target.model_settings.clone())
                    .unwrap_or_default()
            } else {
                Default::default()
            },
            effort: if same {
                previous.as_ref().and_then(|target| target.effort.clone())
            } else {
                None
            },
        }
        .normalized();
        if let Some(target) = next {
            self.settings.fallback = Some(target);
            self.save_settings(cx);
            cx.emit(SessionChanged);
            cx.notify();
            true
        } else {
            false
        }
    }
    fn menu_is(&self, kind: ComposerMenu) -> bool {
        self.menu.as_ref().is_some_and(|open| open.kind == kind)
    }
    fn anchor(&self, kind: ComposerMenu) -> &AnchorSlot {
        match kind {
            ComposerMenu::Add => &self.add_anchor,
            ComposerMenu::Model | ComposerMenu::Recent => &self.model_anchor,
            ComposerMenu::Access => &self.access_anchor,
            ComposerMenu::Account => &self.account_anchor,
            ComposerMenu::Workspace => &self.workspace_anchor,
            ComposerMenu::GitActions => &self.git_action_anchor,
            ComposerMenu::Capabilities => &self.capabilities_anchor,
            ComposerMenu::Environment => &self.environment_anchor,
            ComposerMenu::Setting(ix) => self
                .bot_ui
                .setting_anchors
                .get(ix)
                .unwrap_or(&self.model_anchor),
        }
    }
    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        window.focus(&self.input.focus_handle(cx), cx);
        cx.notify();
    }
    fn toggle_menu(&mut self, kind: ComposerMenu, window: &mut Window, cx: &mut Context<Self>) {
        if kind == ComposerMenu::Model
            && cx
                .try_global::<crate::settings::Preferences>()
                .is_some_and(|p| p.model_controls == "beside")
        {
            self.toggle_bot_models(window, cx);
            return;
        }
        self.bot_ui.models = None;
        if self.menu.as_ref().is_some_and(|open| open.kind == kind) {
            self.close_menu(window, cx);
            return;
        }
        // Another menu gives way at once rather than overlapping this one.
        self.menu = None;
        self.completion
            .update(cx, |completion, cx| completion.dismiss(cx));
        self.git_picker = None;
        self.git_events = None;
        if kind == ComposerMenu::Environment {
            self.open_environment(cx);
        }
        let mut events = Vec::new();
        let (label, items, width, style) = self.menu_items(kind, &mut events, window, cx);
        // The recent models open on the current one.
        let current = (kind == ComposerMenu::Recent)
            .then(|| {
                items.iter().find_map(|item| match item {
                    MenuItem::Action(action) if action.checked => Some(action.id.clone()),
                    _ => None,
                })
            })
            .flatten();
        let menu = cx.new(|cx| {
            let menu = Menu::new(label, items, window, cx)
                .width(width)
                .style(style);
            match current {
                Some(id) => menu.select_value(&id),
                None => menu,
            }
        });
        events.push(
            cx.subscribe_in(&menu, window, |this, menu, event: &MenuEvent, _, cx| {
                if let MenuEvent::Picked(id, _) = event {
                    if id.starts_with("capability:") || id.starts_with("backdrop:") {
                        // Thread tool switches keep the menu open; rebuild its
                        // rows so the effective state and its source follow
                        // the override just saved.
                        this.menu_choice(id, cx);
                        let items = this.thread_tools_menu_items();
                        menu.update(cx, |menu, cx| menu.replace_items(items, cx));
                        cx.notify();
                        return;
                    }
                    let toggle = menu.read(cx).toggle_state(id);
                    if id.as_ref() == "upload" {
                        this.choose_attachments(cx);
                    } else {
                        this.menu_choice(id, cx);
                    }
                    if let Some(on) = toggle {
                        menu.update(cx, |menu, cx| menu.set_toggle(id, !on, cx));
                        cx.notify();
                        return;
                    }
                }
                this.menu = None;
                cx.notify();
            }),
        );
        self.menu = Some(OpenMenu {
            kind,
            menu,
            _events: events,
        });
        cx.notify();
    }
    fn menu_items(
        &self,
        kind: ComposerMenu,
        events: &mut Vec<Subscription>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (&'static str, Vec<MenuItem>, f32, MenuStyle) {
        let provider_id = self.summary.provider.clone();
        let provider = Kind::parse(&provider_id);
        match kind {
            ComposerMenu::Environment => (
                "Environment",
                self.environment_items(cx),
                280.,
                MenuStyle::Recent,
            ),
            ComposerMenu::Account => {
                let items = provider
                    .and_then(|provider| {
                        crate::accounts::get(cx).map(|center| {
                            center
                                .read(cx)
                                .book
                                .list(provider)
                                .into_iter()
                                .map(|account| {
                                    MenuAction::new(
                                        format!("usage-account:{}", account.id),
                                        account.label,
                                    )
                                    .checked(account.id == self.settings.account.id)
                                    .into()
                                })
                                .collect::<Vec<MenuItem>>()
                        })
                    })
                    .unwrap_or_default();
                ("Switch account", items, 250., MenuStyle::Explorer)
            }
            ComposerMenu::Workspace => {
                let picker = cx.new(|cx| {
                    GitPicker::new(
                        self.summary.cwd.clone().into(),
                        GitMode::Worktree,
                        Some(self.execution_cwd().to_owned()),
                        cx,
                    )
                    .existing_worktrees()
                });
                events.push(cx.subscribe_in(
                    &picker,
                    window,
                    |this, _, picked: &GitPicked, window, cx| match picked {
                        GitPicked::Worktree(path) => {
                            if this.use_existing_worktree(path, cx) {
                                this.close_menu(window, cx);
                            }
                        }
                        GitPicked::Dismissed => this.close_menu(window, cx),
                        _ => {}
                    },
                ));
                let focus = picker.read(cx).focus(cx);
                (
                    "Workspace",
                    vec![
                        MenuItem::Header("Workspace".into()),
                        MenuAction::new("workspace:current", "Current checkout")
                            .icon("folder")
                            .checked(
                                !self.settings.new_worktree && self.settings.worktree_cwd.is_none(),
                            )
                            .into(),
                        MenuAction::new("workspace:new", "New worktree")
                            .icon("folder-tree")
                            .checked(self.settings.new_worktree)
                            .into(),
                        MenuItem::Separator,
                        MenuAction::new("workspace:existing", "Existing worktrees")
                            .icon("folder-tree")
                            .flyout(Flyout {
                                view: picker.into(),
                                width: 300.,
                                padding: 0.,
                                height: None,
                                max_height: Some(320.),
                                focus: Some(focus),
                                surface: None,
                            })
                            .into(),
                    ],
                    240.,
                    MenuStyle::Settings,
                )
            }
            // Composer.tsx's plus menu with native mode and attachment actions.
            ComposerMenu::Add => {
                let mut items = vec![MenuItem::Header("Add to message".into())];
                items.extend(
                    [
                        MenuAction::new("upload", "Upload file")
                            .icon("file-add")
                            .description("Attach files or images"),
                        MenuAction::new("plan", "Plan mode")
                            .icon("ai-idea")
                            .icon_color(menu_tint(YELLOW_300, 0.8))
                            .description("Review a plan before building"),
                        MenuAction::new("operator", "Operator")
                            .disabled(self.is_remote())
                            .icon("cursor-magic")
                            .icon_color(menu_tint(SKY_300, 0.8))
                            .description("Give this thread access to Native Code"),
                        MenuAction::new("orchestrator", "Orchestrator")
                            .disabled(self.is_remote())
                            .icon("share")
                            .icon_color(menu_tint(FUCHSIA_300, 0.65))
                            .badge("v1")
                            .description("Plan and coordinate agent work"),
                        MenuAction::new("draft", "Draft")
                            .icon("circle-dashed-hi")
                            .description("Save this message without starting the agent")
                            .disabled(self.busy || self.follow_ups.state.draft.is_some()),
                    ]
                    .into_iter()
                    .map(|action| {
                        let checked = match action.id.as_ref() {
                            "plan" => self.settings.plan,
                            "draft" => self.draft_active(cx),
                            "operator" => self.settings.operator,
                            "orchestrator" => self.settings.orchestrator,
                            _ => false,
                        };
                        action.checked(checked).into()
                    }),
                );
                ("Add to message", items, 250., MenuStyle::Composer)
            }
            ComposerMenu::GitActions => (
                "Git actions",
                self.git_action_menu_items(cx),
                250.,
                MenuStyle::Composer,
            ),
            // ModelPicker: a "Model" row whose flyout lists the models.
            ComposerMenu::Model => {
                let list = cx.new(|cx| {
                    let hidden = cx
                        .try_global::<crate::settings::Preferences>()
                        .map(|p| p.hidden_for(&self.summary.cwd))
                        .unwrap_or_default();
                    ModelList::new_for(
                        provider_id.clone(),
                        self.model.clone(),
                        &self.summary.cwd,
                        self.settings.account.clone(),
                        cx,
                    )
                    .hide_providers(hidden)
                    .allow_provider_switch(true)
                });
                events.push(cx.subscribe_in(
                    &list,
                    window,
                    |this, _, picked: &ModelPicked, window, cx| {
                        if this.apply_model_pick(picked, cx) {
                            this.close_menu(window, cx);
                        }
                    },
                ));
                let focus = list.read(cx).search_focus(cx);
                let mut items = if cx
                    .try_global::<crate::settings::Preferences>()
                    .is_none_or(|p| p.model_controls != "beside")
                {
                    self.bot_model_options()
                } else {
                    Vec::new()
                };
                let mut action = MenuAction::new("model", "Model");
                if let Some(image) = provider.map(Kind::id) {
                    action = action.value_image(image);
                }
                items.push(
                    action
                        .value(self.model_info().map_or_else(
                            || model_name_for(&provider_id, self.model.as_deref()),
                            |model| model_display_name_for(&provider_id, &model.id, &model.name),
                        ))
                        .flyout(Flyout {
                            view: list.into(),
                            width: 310.,
                            padding: 0.,
                            height: Some(442.),
                            max_height: None,
                            focus: Some(focus),
                            surface: None,
                        })
                        .into(),
                );
                if self.settings.bot.is_none() {
                    // Thread fallback: harness + model in the existing ModelList,
                    // effort in a submenu. Bot fallback lives on the Bot panel.
                    let fallback = self.settings.fallback.clone();
                    let fallback_provider = fallback
                        .as_ref()
                        .map(|target| target.harness.clone())
                        .unwrap_or_else(|| provider_id.clone());
                    let fallback_profile = if fallback
                        .as_ref()
                        .is_some_and(|target| target.harness == provider_id)
                    {
                        self.settings.account.clone()
                    } else {
                        Default::default()
                    };
                    let list = cx.new(|cx| {
                        let hidden = cx
                            .try_global::<crate::settings::Preferences>()
                            .map(|p| p.hidden_for(&self.summary.cwd))
                            .unwrap_or_default();
                        ModelList::new_for(
                            fallback_provider,
                            fallback.as_ref().map(|target| target.model.clone()),
                            &self.summary.cwd,
                            fallback_profile.clone(),
                            cx,
                        )
                        .hide_providers(hidden)
                        .allow_provider_switch(true)
                    });
                    events.push(cx.subscribe_in(
                        &list,
                        window,
                        |this, _, picked: &ModelPicked, window, cx| {
                            if this.set_fallback_model(picked, cx) {
                                this.close_menu(window, cx);
                            }
                        },
                    ));
                    let focus = list.read(cx).search_focus(cx);
                    let summary = fallback
                        .as_ref()
                        .map(|target| {
                            let name = cached_model_name_for(&target.harness, Some(&target.model));
                            let mut label = format!(
                                "{} · {name}",
                                native_code_core::engines::harness_label(&target.harness)
                            );
                            if let Some(effort) = target.effort.as_deref() {
                                label.push_str(" · ");
                                label.push_str(&effort_name(effort));
                            }
                            label
                        })
                        .unwrap_or_else(|| "Off".into());
                    items.push(
                        MenuAction::new("fallback", "Fallback on quota limit")
                            .value(summary)
                            .flyout(Flyout {
                                view: list.into(),
                                width: 310.,
                                padding: 0.,
                                height: Some(442.),
                                max_height: None,
                                focus: Some(focus),
                                surface: None,
                            })
                            .into(),
                    );
                    if let Some(target) = &fallback {
                        let profile = if target.harness == provider_id {
                            self.settings.account.clone()
                        } else {
                            Default::default()
                        };
                        let efforts = Kind::parse(&target.harness)
                            .and_then(|kind| {
                                native_code_core::catalog::cached_models_for(kind, &profile)
                                    .and_then(|models| {
                                        models.into_iter().find(|m| m.id == target.model)
                                    })
                                    .map(|model| {
                                        native_code_core::app_access::effort_choices(kind, &model)
                                    })
                            })
                            .unwrap_or_default();
                        if !efforts.is_empty() {
                            let mut choices = vec![
                                MenuAction::new("fallback-effort:", "Model default")
                                    .checked(target.effort.is_none()),
                            ];
                            choices.extend(efforts.iter().map(|(value, _)| {
                                MenuAction::new(
                                    format!("fallback-effort:{value}"),
                                    effort_name(value),
                                )
                                .checked(target.effort.as_deref() == Some(value.as_str()))
                            }));
                            items.push(
                                MenuAction::new("fallback-effort", "Fallback effort")
                                    .value(
                                        target
                                            .effort
                                            .as_deref()
                                            .map(effort_name)
                                            .unwrap_or_else(|| "Model default".into()),
                                    )
                                    .submenu(choices)
                                    .into(),
                            );
                        }
                        items.push(MenuAction::new("fallback-clear", "Remove fallback").into());
                    } else {
                        items.push(MenuItem::Note(
                            "Retries this turn once with another model when quota runs out.".into(),
                        ));
                    }
                }
                ("Model and settings", items, 250., MenuStyle::Settings)
            }
            ComposerMenu::Recent => (
                "Recently used models",
                self.recent_model_items(cx),
                250.,
                MenuStyle::Recent,
            ),
            ComposerMenu::Access => {
                let items = self.bot_access_options();
                ("Access", items, 288., MenuStyle::Access)
            }
            ComposerMenu::Capabilities => {
                let items = self.thread_tools_menu_items();
                ("Thread tools", items, 280., MenuStyle::Settings)
            }
            ComposerMenu::Setting(ix) => self.bot_setting_menu(ix),
        }
    }

    /// Menu for Browser / Computer Use overrides: thread override, plus Bot
    /// default when this conversation belongs to a Bot. Effective values follow
    /// thread → Bot → global and are shown in each section header.
    /// Re-reads the thread's effective cloud sandbox capability after a change.
    fn refresh_sandbox_capable(&mut self) {
        use native_code_core::capabilities::{Capability, resolve};
        let bot = self
            .settings
            .bot
            .as_ref()
            .map(|context| context.bot.capabilities);
        self.sandbox_capable = resolve(
            native_code_core::capabilities::global(),
            self.thread_capabilities,
            bot,
        )
        .get(Capability::Sandbox);
    }

    fn sandbox_offer_from(providers: &[native_code_core::sandbox::ProviderView]) -> bool {
        providers
            .iter()
            .any(|provider| provider.has_key && provider.enabled)
    }

    /// Whether any connected provider currently offers sandboxes. Reads the
    /// shared service directly so connecting or disconnecting in Settings
    /// shows or hides the Environment pill without reopening the thread.
    fn connected_sandbox_offer() -> Option<bool> {
        native_code_core::sandbox::global()
            .map(|service| Self::sandbox_offer_from(&service.providers()))
    }

    /// Lists the connected providers' sandboxes off the UI thread. A short
    /// cache keeps reopening the menu cheap; `force` is the Refresh row.
    fn load_sandboxes(&mut self, force: bool, cx: &mut Context<Self>) {
        if self.sandbox_loading {
            return;
        }
        let fresh = self
            .sandbox_loaded_at
            .is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(60));
        if !force && fresh && self.sandbox_choices.is_some() {
            return;
        }
        let Some(service) = native_code_core::sandbox::global() else {
            return;
        };
        self.sandbox_offer = Self::sandbox_offer_from(&service.providers());
        self.sandbox_loading = true;
        cx.notify();
        let work = cx.background_executor().spawn(async move {
            let mut sandboxes = Vec::new();
            let mut errors = Vec::new();
            for (provider, result) in service.list_all() {
                match result {
                    Ok(mut list) => sandboxes.append(&mut list),
                    Err(error) => errors.push(format!("{}: {error}", provider.label())),
                }
            }
            (sandboxes, errors)
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.sandbox_loading = false;
                this.sandbox_loaded_at = Some(std::time::Instant::now());
                this.sandbox_choices = Some(result.0);
                this.sandbox_error = (!result.1.is_empty()).then(|| result.1.join(" · "));
                this.sync_environment_menu(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Thread tools: one switch per capability flips this thread's override
    /// between On and Off. Each row names the effective state and its source
    /// (thread, bot or global); the Bot and global defaults themselves are
    /// edited in Settings, not duplicated here.
    fn capability_menu_items(&self) -> Vec<MenuItem> {
        use native_code_core::capabilities::{Capability, resolve};
        let global = native_code_core::capabilities::global();
        let bot = self
            .settings
            .bot
            .as_ref()
            .map(|context| context.bot.capabilities);
        let effective = resolve(global, self.thread_capabilities, bot);
        let mut items = vec![MenuItem::Header("This thread".into())];
        for capability in Capability::THREAD {
            let on = effective.get(capability);
            items.push(
                MenuAction::new(
                    format!("capability:thread:{}:toggle", capability.id()),
                    capability.label(),
                )
                .value(format!(
                    "{} · {}",
                    if on { "On" } else { "Off" },
                    effective.source(capability).label()
                ))
                .toggle(on)
                .into(),
            );
        }
        items.push(MenuItem::Note(
            "Switches override this thread only. Bot and global defaults live in Settings.".into(),
        ));
        items
    }

    /// The Thread tools menu: the capability switches plus this thread's
    /// ambient backdrop picker. The backdrop rows keep the menu open and
    /// rebuild, like the capability switches.
    fn thread_tools_menu_items(&self) -> Vec<MenuItem> {
        use native_code_core::backdrop::BackdropKind;
        let mut items = self.capability_menu_items();
        // The closing note moves below the backdrop section.
        let note = items.pop();
        items.push(MenuItem::Separator);
        items.push(MenuItem::Header("Chat backdrop".into()));
        let override_ = self.backdrop_override;
        items.push(
            MenuAction::new("backdrop:thread:inherit", "Inherit global")
                .value("Settings › Appearance")
                .checked(override_.kind.is_none())
                .keep_open()
                .into(),
        );
        for kind in BackdropKind::ALL
            .into_iter()
            .filter(|kind| *kind != BackdropKind::None)
        {
            items.push(
                MenuAction::new(format!("backdrop:thread:{}", kind.id()), kind.label())
                    .checked(override_.kind == Some(kind))
                    .keep_open()
                    .into(),
            );
        }
        items.push(MenuItem::Separator);
        items.push(MenuItem::Header("Conversation".into()));
        items.push(
            MenuAction::new("export-markdown", "Export as Markdown…")
                .icon("share")
                .into(),
        );
        items.push(
            MenuAction::new("export-json", "Export as JSON…")
                .icon("share")
                .into(),
        );
        items.push(
            MenuAction::new("copy-markdown", "Copy as Markdown")
                .icon("response-copy")
                .into(),
        );
        items.push(
            MenuAction::new("copy-json", "Copy as JSON")
                .icon("response-copy")
                .into(),
        );
        items.extend(note);
        items
    }
    /// The model trigger: the composer's model menu.
    #[cfg(test)]
    pub(crate) fn toggle_model_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.bot.is_some() {
            self.toggle_bot_models(window, cx);
            return;
        }
        self.toggle_menu(ComposerMenu::Model, window, cx);
    }
    /// `App: Switch Model` (Cmd+.): toggles the recent models, as ModelPicker's
    /// hotkey does.
    pub(crate) fn toggle_recent_models(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.bot_ui.models = None;
        self.toggle_menu(ComposerMenu::Recent, window, cx);
    }
    /// Right-clicking the model trigger opens the recent models over any menu.
    fn open_recent_models(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.menu_is(ComposerMenu::Recent) {
            self.toggle_recent_models(window, cx);
        }
    }
    /// recentMenuModels: up to six remembered choices, with the current model
    /// added when it is not among them.
    fn recent_model_items(&self, cx: &gpui::App) -> Vec<MenuItem> {
        let provider = self.summary.provider.clone();
        let current = (provider.clone(), self.model.clone());
        let hidden = cx
            .try_global::<crate::settings::Preferences>()
            .map(|p| p.hidden_for(&self.summary.cwd))
            .unwrap_or_default();
        let mut choices: Vec<(String, Option<String>)> = cx
            .try_global::<crate::settings::Preferences>()
            .into_iter()
            .flat_map(|p| &p.recent_models)
            .filter_map(|choice| {
                let kind = choice.provider.clone();
                if !native_code_core::engines::provider_known(&kind) {
                    return None;
                }
                choice.model.as_ref()?;
                (kind == provider || !hidden.iter().any(|id| id == &kind))
                    .then(|| (kind, choice.model.clone()))
            })
            .collect();
        choices.dedup();
        if !choices.contains(&current) {
            choices.push(current.clone());
        }
        choices.truncate(6);
        choices
            .into_iter()
            .map(|(kind, model)| {
                let selected = (kind.clone(), model.clone()) == current;
                let name = if selected {
                    self.model_label()
                } else {
                    let name = cached_model_name_for(&kind, model.as_deref());
                    match name.strip_prefix("Claude ") {
                        Some(short) if kind == Kind::Claude.id() => short.to_owned().into(),
                        _ => name,
                    }
                };
                let image = Kind::parse(&kind).map(Kind::id);
                let id = serde_json::to_string(&(kind.as_str(), &model)).unwrap_or_default();
                let action = MenuAction::new(format!("recent-model:{id}"), name)
                    .description(provider_label(&kind))
                    .checked(selected);
                let action = if let Some(image) = image {
                    action.image(image)
                } else {
                    action
                };
                action.into()
            })
            .collect()
    }
    /// `Session: Stop` on Escape: cancels a running turn.
    pub(crate) fn stop_if_busy(&mut self, cx: &mut Context<Self>) {
        if self.cancel_edit_last_turn(cx) {
            return;
        }
        if self.busy {
            self.stop(cx);
        }
    }
    fn stop(&mut self, cx: &mut Context<Self>) {
        if !self.busy || self.stopping {
            return;
        }
        self.stopping = true;
        self.busy = false;
        self.finished_at = None;
        self.follow_ups.resuming = false;
        self.follow_ups.continuations.clear();
        self.notification_cancelled = true;
        self.cancel.store(true, Ordering::Relaxed);
        if !self.follow_ups.state.messages.is_empty() {
            self.follow_ups.state.paused = true;
            self.follow_ups.requested = None;
            self.save_follow_ups(cx);
        }
        self.follow_ups.ready = false;
        self.clear_background(cx);
        self.approvals.clear();
        self.questions.clear();
        self.controls = None;
        self.status = "Ready".into();
        self.transcript
            .update(cx, |view, cx| view.stop_streaming(cx));
        self.review
            .update(cx, |review, cx| review.set_busy(false, cx));
        cx.emit(SessionChanged);
        cx.notify();
    }
    // Composer.tsx in the inset layout: a frosted, rounded box holding the
    // field and its toolbar, with the workspace bar sitting under it.
    fn composer_runner(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<Entity<crate::composer_runner::Runner>> {
        // A Bot already signs its turns with its own mascot.
        if self.settings.bot.is_some()
            || cx
                .try_global::<crate::settings::Preferences>()
                .is_some_and(|p| !p.composer_mascot)
        {
            return None;
        }
        if self.busy && self.runner.is_none() {
            let transcript = self.transcript.clone();
            self.runner = Some(cx.new(|cx| crate::composer_runner::Runner::new(transcript, cx)));
        }
        let runner = self.runner.clone()?;
        let name = native_code_core::project_appearance::MASCOTS
            [self.project_appearance.mascot(&self.summary.cwd)];
        let color = self.project_appearance.color(&self.summary.cwd);
        runner.update(cx, |r, cx| r.configure(self.busy, name, color, cx));
        Some(runner)
    }
    fn composer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let radius = COMPOSER_RADIUS;
        let focused = self.input.focus_handle(cx).is_focused(window);
        let command = if self.follow_ups.draft_selected {
            Some(input::Command::Draft)
        } else if self.settings.orchestrator {
            Some(input::Command::Orchestrator)
        } else if self.settings.plan {
            Some(input::Command::Plan)
        } else if self.settings.operator {
            Some(input::Command::Operator)
        } else {
            None
        };
        self.input
            .update(cx, |input, cx| input.selected_command(command, cx));
        // The classic composer keeps its generic prompt; a Bot chat signs
        // its own `Send a message to <Bot>` placeholder in render_bot.
        self.input.update(cx, |field, cx| {
            field.set_placeholder(crate::input::SESSION_PLACEHOLDER, cx)
        });
        let runner = self.composer_runner(cx);
        let beside = cx
            .try_global::<crate::settings::Preferences>()
            .is_some_and(|p| p.model_controls == "beside");
        let trigger_effort = (!beside).then(|| self.trigger_effort_label()).flatten();
        let trigger_fast = self.trigger_fast(beside);
        let controls = if beside {
            self.model_controls(cx)
        } else {
            Vec::new()
        };
        let input = self.input.read(cx);
        let has_value = input.has_message_text() || !self.attachments.is_empty();
        self.completion.update(cx, |completion, cx| {
            completion.set_cwd(
                self.settings
                    .worktree_cwd
                    .as_deref()
                    .unwrap_or(&self.summary.cwd),
                cx,
            )
        });
        let dictation_enabled = cx
            .try_global::<crate::settings::Preferences>()
            .is_none_or(|p| p.dictation);
        let dictation_button = dictation_enabled.then(|| self.dictation_button(cx));
        let dictation_status = self.dictation_status(cx);
        let menu: Vec<_> = self
            .menu
            .as_ref()
            .map(|open| {
                menu_popover(&open.menu, Anchor::Slot(self.anchor(open.kind).clone()), cx)
                    .side(Side::Top)
                    .when(open.kind == ComposerMenu::Account, |p| {
                        p.width(250.).max_height(260.)
                    })
            })
            .into_iter()
            .collect();
        div()
            .relative()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .child(self.composer_anchor.probe())
            .children(menu)
            .children(self.model_list_popover(cx))
            .children(self.session_plan_card(cx))
            .children(self.orchestration_card(cx))
            .children(if self.is_remote() { None } else { self.usage_notice(false, cx) })
            .child(self.changes_shelf(window, cx))
            .child(self.background_shelf(window, cx))
            .child(self.message_queue(window, cx))
            .children(if self.is_remote() { None } else { self.auth_notice(cx) })
            .when(self.settings.worktree_removed,|d|d.child(div().mb_2().p_3().rounded_lg().border_1().border_color(content(0.1)).flex().items_center().gap_3().text_size(px(12.)).child(div().flex_1().child("Worktree deleted. Select a branch or worktree to continue this conversation.")).child(tool_pill("reattach-worktree","Select worktree").child("Select worktree").on_click(cx.listener(|this,_,window,cx|this.open_git(GitMode::Worktree,window,cx))))))
            .when_some(self.settings.handoff.clone(), |d, handoff| {
                d.child(
                    div()
                        .mb(px(6.))
                        .px(px(12.))
                        .py(px(8.))
                        .rounded(px(10.))
                        .bg(content(0.05))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_size(px(12.))
                        .text_color(content(0.7))
                        .child(icon("response-handoff", 14.))
                        .child(div().min_w_0().flex_1().child(format!(
                            "Handoff from {} · Add your next instruction below",
                            provider_label(&handoff.from)
                        )))
                        .child(
                            tool_pill("dismiss-handoff", "Dismiss handoff")
                                .child(icon("close", 12.))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings.handoff = None;
                                    this.save_settings(cx);
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when_some(self.git_picker.clone(), |d, picker| {
                let anchor = if picker.read(cx).mode() == GitMode::Worktree {
                    self.workspace_anchor.clone()
                } else {
                    self.branch_anchor.clone()
                };
                let weak = cx.entity().downgrade();
                d.child(
                    popover("composer-git-picker", Anchor::Slot(anchor))
                        .side(Side::Top)
                        .width(300.)
                        .height(320.)
                        .on_dismiss(move |window, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                this.git_picker = None;
                                this.git_events = None;
                                window.focus(&this.input.focus_handle(cx), cx);
                                cx.notify();
                            });
                        })
                        .child(picker),
                )
            })
            .child(self.approval_shelf(window, cx))
            .child(
                div()
                    .id("composer-box")
                    .debug_selector(|| "composer-box".into())
                    .capture_action(cx.listener(|this, _: &input::Paste, _, cx| {
                        if this.paste_attachments(cx) {
                            cx.stop_propagation();
                        }
                    }))
                    .on_action(cx.listener(
                        |this, _: &crate::shell::ToggleDictation, _, cx| {
                            this.toggle_dictation(cx);
                            cx.stop_propagation();
                        },
                    ))
                    .when(self.dictation_active(), |d| {
                        d.capture_key_down(cx.listener(
                            |this, event: &gpui::KeyDownEvent, _, cx| {
                                if event.keystroke.key == "escape" {
                                    cx.stop_propagation();
                                    this.cancel_dictation(cx);
                                }
                            },
                        ))
                    })
                    .relative()
                    .rounded(px(radius))
                    .border_1()
                    .border_color(composer_border(focused))
                    .shadow(composer_lift(focused, self.busy))
                    .when(self.file_drag, |d| d.border_color(accent_color().opacity(0.6)))
                    .flex()
                    .flex_col()
                    .on_mouse_down(
                        MouseButton::Left,
                        // Keep a focus-tracking ancestor from taking focus back.
                        cx.listener(|this, _, window, cx| {
                            window.focus(&this.input.focus_handle(cx), cx);
                            window.prevent_default();
                        }),
                    )
                    .child(self.completion.read(cx).composer_probe())
                    .child(self.btw_home.0.probe())
                    .child(composer_surface(radius, focused))
                    .children(self.attachment_chips(cx))
                    .children(dictation_status)
                    .child(
                        div()
                            .px_3()
                            .pt(px(10.))
                            .pb(px(14.))
                            .child(self.completion.clone()),
                    )
                    .child(
                        div()
                            .debug_selector(|| "composer-toolbar".into())
                            .flex()
                            .items_center()
                            .gap_1()
                            .px_2()
                            .pb(px(10.))
                            .child(
                                tool_pill("composer-add", "Add files or choose a mode")
                                    .bg(content(0.05))
                                    .rounded_full()
                                    .aria_expanded(self.menu_is(ComposerMenu::Add))
                                    .when(self.menu_is(ComposerMenu::Add), |d| d.bg(content(0.2)))
                                    .child(self.add_anchor.probe())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_menu(ComposerMenu::Add, window, cx)
                                    }))
                                    .w(px(26.))
                                    .justify_center()
                                    .text_color(content(0.5))
                                    .child(
                                        icon("plus", 14.)
                                            .text_color(content(0.5))
                                            .group_hover("composer-add", |s| {
                                                s.text_color(content(1.))
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        tool_pill("composer-model", "Model")
                                            .bg(gpui::transparent_black())
                                            .px(px(8.))
                                            .min_w_0()
                                            .max_w(px(220.))
                                            .flex_shrink(1.)
                                            .aria_label(format!(
                                                "{}, {}{}",
                                                native_code_core::engines::harness_label(
                                                    &self.summary.provider
                                                ),
                                                self.model_label(),
                                                trigger_effort
                                                    .as_ref()
                                                    .map(|effort| format!(", effort {effort}"))
                                                    .unwrap_or_default()
                                            ))
                                            .child(self.model_anchor.probe())
                                            .aria_expanded(self.menu_is(ComposerMenu::Model) || self.menu_is(ComposerMenu::Recent) || self.bot_ui.models.is_some())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.toggle_menu(ComposerMenu::Model, window, cx)
                                            }))
                                            .on_mouse_down(
                                                MouseButton::Right,
                                                cx.listener(|this, _, window, cx| {
                                                    cx.stop_propagation();
                                                    this.open_recent_models(window, cx)
                                                }),
                                            )
                                            .child(provider_icon(&self.summary.provider, 16.))
                                            .child(pill_label(self.model_label()))
                                            .when_some(trigger_effort, |d, effort| {
                                                d.child(
                                                    div()
                                                        .debug_selector(|| "composer-model-effort".into())
                                                        .flex_shrink_0()
                                                        .text_size(px(11.))
                                                        .text_color(content(0.5))
                                                        .child(effort),
                                                )
                                            })
                                            .when(trigger_fast, |d| {
                                                d.child(fast_bolt())
                                            })
                                            .child(icon("chevron-down", 12.)),
                                    )
                                    .children(controls)
                                    .child(
                                        tool_pill("composer-access", "Access")
                                            .bg(gpui::transparent_black())
                                            .px(px(8.))
                                            .aria_label(format!(
                                                "Access, {}",
                                                self.settings.access.label()
                                            ))
                                            .aria_expanded(self.menu_is(ComposerMenu::Access))
                                            .child(self.access_anchor.probe())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.toggle_menu(ComposerMenu::Access, window, cx)
                                            }))
                                            .child(
                                                icon(
                                                    match self.settings.access {
                                                        AccessMode::FullAccess => "shield-alert",
                                                        AccessMode::AutoAcceptEdits => {
                                                            "pencil-edit"
                                                        }
                                                        AccessMode::Auto => "sparkles",
                                                        _ => "square-lock",
                                                    },
                                                    14.,
                                                )
                                                .text_color(
                                                    if self.settings.access
                                                        == AccessMode::FullAccess
                                                    {
                                                        tint(AMBER_400, 0.9)
                                                    } else {
                                                        content(1.)
                                                    },
                                                ),
                                            )
                                            .child(pill_label(self.settings.access.label()))
                                            .child(icon("chevron-down", 12.)),
                                    )
                                    .children(self.environment_pill(cx))
                                    .child(
                                        tool_pill("composer-tools", "Tools")
                                            .debug_selector(|| "composer-tools".into())
                                            .bg(gpui::transparent_black())
                                            .px(px(8.))
                                            .aria_label("Thread tools: Browser, Computer Use and Cloud Sandboxes")
                                            .aria_expanded(self.menu_is(ComposerMenu::Capabilities))
                                            .child(self.capabilities_anchor.probe())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.toggle_menu(ComposerMenu::Capabilities, window, cx)
                                            }))
                                            .child(icon("cursor-magic", 14.).text_color(content(0.55)))
                                            .child(pill_label("Tools"))
                                            .child(icon("chevron-down", 12.)),
                                    )
                                    .child(
                                        tool_pill("composer-artifacts", "Open artifacts")
                                            .debug_selector(|| "composer-artifacts".into())
                                            .bg(gpui::transparent_black())
                                            .px(px(7.))
                                            .aria_label(format!(
                                                "Open artifacts, {} published in this thread",
                                                self.artifact_count
                                            ))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.toggle_artifacts(window, cx)
                                            }))
                                            .child(
                                                icon("sticky-note", 14.)
                                                    .text_color(content(0.55)),
                                            )
                                            .when(self.artifact_count > 0, |d| {
                                                d.child(
                                                    div()
                                                        .debug_selector(|| {
                                                            "composer-artifacts-count".into()
                                                        })
                                                        .flex_shrink_0()
                                                        .text_size(px(11.))
                                                        .text_color(content(0.62))
                                                        .child(self.artifact_count.to_string()),
                                                )
                                            }),
                                    ),
                            )
                            .children(dictation_button)
                            .child(self.action(has_value, window, cx)),
                    )
                    .children(self.attachment_drop_overlay(12.)),
            )
            .children(runner.map(|runner| {
                runner.cached(crate::composer_runner::Runner::placement())
            }))
            .children(self.remote_notice(cx))
            .child(self.workspace_bar(cx))
            .into_any_element()
    }
    fn workspace_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let draft = !self.summary.has_messages;
        let linked =
            self.git.as_ref().is_some_and(|s| s.linked) || self.settings.worktree_cwd.is_some();
        let new = draft && self.settings.new_worktree;
        let label = if new {
            "New worktree"
        } else if linked {
            "Worktree"
        } else {
            "Current checkout"
        };
        let enabled = !self.busy && !self.preparing_worktree && self.git.is_some();
        // Still reading git is not unavailable: don't dim, then brighten.
        let dimmed = !enabled && (self.loaded || self.busy || self.preparing_worktree);
        let workspace = if draft {
            bar_trigger(
                "composer-workspace",
                if new || linked {
                    "folder-tree"
                } else {
                    "folder"
                },
                label.into(),
            )
            .aria_label(format!("Workspace {label}"))
            .aria_expanded(self.menu_is(ComposerMenu::Workspace))
            .child(self.workspace_anchor.probe())
            .when(dimmed, |d| d.opacity(0.4))
            .on_click(cx.listener(move |this, _, window, cx| {
                if enabled {
                    this.refresh_git(cx);
                    this.toggle_menu(ComposerMenu::Workspace, window, cx);
                }
            }))
            .into_any_element()
        } else {
            // WorkspaceIdentity: a started conversation owns this working copy.
            div()
                .id("composer-workspace")
                .role(Role::Group)
                .aria_label(format!("Workspace {label}"))
                .flex_shrink_0()
                .h(px(24.))
                .ml(px(-6.))
                .px(px(6.))
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.))
                .text_color(content(0.55 * 0.4))
                .child(
                    icon(if linked { "folder-tree" } else { "folder" }, 14.)
                        .text_color(content(0.55 * 0.4)),
                )
                .child(label)
                .into_any_element()
        };
        let branch = if new {
            self.settings.worktree_base.clone().or(self.branch.clone())
        } else {
            self.branch.clone()
        };
        let ratio = self.context.and_then(|usage| usage.ratio());
        let show_context = ratio.is_some() || draft;
        let headline = ratio
            .map(|r| format!("{:.0}% context used", r * 100.))
            .unwrap_or_else(|| "No context used yet".into());
        let detail = self.context.map(|usage| {
            format!(
                "{} / {} tokens",
                native_code_core::context::format_tokens(usage.used),
                native_code_core::context::format_tokens(usage.window.unwrap_or(0))
            )
        });
        div()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(10.))
            .pt(px(6.))
            .px(px(15.))
            .child(workspace)
            .when_some(branch, |d, branch| {
                let detached = !new && self.git.as_ref().is_some_and(|s| s.detached);
                let label = if detached {
                    format!("detached {branch}")
                } else {
                    branch
                };
                d.child(
                    bar_trigger("composer-branch", "git-branch", label.clone().into())
                        .aria_label(format!(
                            "{} {label}",
                            if new { "Worktree base" } else { "Branch" }
                        ))
                        .aria_description(self.execution_cwd().to_owned())
                        .max_w(px(256.))
                        .child(self.branch_anchor.probe())
                        .when(dimmed, |d| d.opacity(0.4))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if enabled {
                                this.open_git(
                                    if new { GitMode::Base } else { GitMode::Branch },
                                    window,
                                    cx,
                                );
                            }
                        })),
                )
            })
            .child(
                div()
                    .ml_auto()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(self.editing_last_turn.pending(), |d| {
                        d.child(
                            div()
                                .id("cancel-edit-last-turn")
                                .role(Role::Button)
                                .aria_label("Cancel editing")
                                .text_size(px(11.))
                                .text_color(content(0.6))
                                .child("Cancel edit")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_edit_last_turn(cx);
                                })),
                        )
                    })
                    .when(
                        self.status != "Ready"
                            && !self.busy
                            && !self.loading
                            && self.settings.usage_limit.is_none(),
                        |d| {
                            d.child(
                                div()
                                    .id("provider-status")
                                    .debug_selector(|| "provider-status".into())
                                    .role(Role::Status)
                                    .aria_label(self.status.clone())
                                    .max_w(px(220.))
                                    .truncate()
                                    .text_size(px(11.))
                                    .text_color(content(0.45))
                                    .child(self.status.clone()),
                            )
                        },
                    )
                    .when_some(self.card_save_error.clone(), |d, error| {
                        d.child(
                            div()
                                .id("card-save-error")
                                .debug_selector(|| "card-save-error".into())
                                .role(Role::Status)
                                .aria_label(error.clone())
                                .max_w(px(220.))
                                .truncate()
                                .text_size(px(11.))
                                .text_color(content(0.45))
                                .child(error),
                        )
                    })
                    .when(show_context, |d| {
                        d.child(
                            div()
                                .id("context-meter")
                                .role(Role::Image)
                                .aria_label(format!(
                                    "{headline}{}",
                                    detail
                                        .as_ref()
                                        .map(|s| format!(", {s}"))
                                        .unwrap_or_default()
                                ))
                                .child(self.context_anchor.probe())
                                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                    this.context_hovered = *hovered;
                                    cx.notify();
                                }))
                                .child(crate::context_meter::ring(ratio.unwrap_or(0.)))
                                .when(self.context_hovered, |d| {
                                    d.child(
                                        popover(
                                            "context-tooltip",
                                            Anchor::Slot(self.context_anchor.clone()),
                                        )
                                        .side(Side::Top)
                                        .align(Align::End)
                                        .max_width(240.)
                                        .padding(10.)
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .text_size(px(12.))
                                                .line_height(px(16.))
                                                .text_color(content(1.))
                                                .child(headline)
                                                .when_some(detail, |d, detail| {
                                                    d.child(
                                                        div()
                                                            .text_size(px(11.))
                                                            .text_color(content(0.5))
                                                            .child(detail),
                                                    )
                                                }),
                                        ),
                                    )
                                }),
                        )
                    }),
            )
    }

    // ComposerAction: a solid submit, dimmed while empty; Stop while busy.
    /// The composer's send/stop control. A Bot's pill keeps it a compact
    /// circular white arrow; the session composer may grow it into a labelled
    /// pill while there is something to send.
    fn action_circle(
        &self,
        has_value: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.action_shape(has_value, window, cx, false)
    }
    fn action(&self, has_value: bool, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.action_shape(has_value, window, cx, true)
    }
    fn action_shape(
        &self,
        has_value: bool,
        window: &Window,
        cx: &mut Context<Self>,
        expand: bool,
    ) -> impl IntoElement {
        let busy = self.responding() && !has_value;
        let draft = self.draft_active(cx);
        let modifiers = window.modifiers();
        let alternate = if cfg!(target_os = "macos") {
            modifiers.platform
        } else {
            modifiers.control
        };
        let follow_up = (has_value && !draft)
            .then(|| self.follow_up_action(alternate, cx))
            .flatten();
        let enabled = !self.attaching
            && (!self.preparing_worktree || self.busy || self.stopping)
            && (busy || (has_value && self.loaded))
            && (busy || !draft || (!self.busy && self.follow_ups.state.draft.is_none()));
        // Something to send grows the button into a pill naming the action;
        // empty or stopping, it rests as a square.
        let face = crate::send_morph::Face {
            label: if busy {
                "Stop"
            } else if draft {
                "Save draft"
            } else {
                follow_up.map_or("Send", |(label, _)| label)
            },
            glyph: if expand {
                follow_up.map_or("send", |(_, glyph)| glyph)
            } else {
                follow_up.map_or("arrow-up", |(_, glyph)| glyph)
            },
            stop: busy,
            expanded: expand && !busy && has_value,
        };
        let frame = self.send_morph.borrow_mut().frame(
            face,
            crate::send_morph::expanded_width(face.label, window),
            !cx.reduce_motion(),
        );
        if frame.moving {
            window.request_animation_frame();
        }
        crate::send_morph::button("send-or-stop", face, &frame, enabled)
            // Press feedback: the painted surface shrinks to PRESS_SCALE while
            // held and eases back on release; the layout box never moves. The
            // down handler also keeps the click from reaching the box below.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if enabled {
                        this.send_morph
                            .borrow_mut()
                            .press(true, !cx.reduce_motion());
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.send_morph
                        .borrow_mut()
                        .press(false, !cx.reduce_motion());
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.send_morph
                        .borrow_mut()
                        .press(false, !cx.reduce_motion());
                    cx.notify();
                }),
            )
            // Holding ⌘ (Ctrl elsewhere) flips Queue and Steer; redraw so the
            // label rolls to it while the key is down.
            // Only ⌘'s own changes matter, and only while it changes the action.
            .on_modifiers_changed(cx.listener(
                |this, event: &gpui::ModifiersChangedEvent, _, cx| {
                    let alternate = if cfg!(target_os = "macos") {
                        event.modifiers.platform
                    } else {
                        event.modifiers.control
                    };
                    if std::mem::replace(&mut this.send_alternate, alternate) != alternate
                        && this.follow_up_action(alternate, cx).is_some()
                    {
                        cx.notify();
                    }
                },
            ))
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                if !enabled {
                    return;
                }
                if busy {
                    this.stop(cx);
                } else {
                    let modifiers = event.modifiers();
                    let alternate = if cfg!(target_os = "macos") {
                        modifiers.platform
                    } else {
                        modifiers.control
                    };
                    this.send_follow_up(alternate, cx);
                }
            }))
    }
    // EmptySession.tsx: the composer centred under its question, or resting
    // where it will dock once a neighbouring pane squeezes it narrower than
    // the column. A narrow window alone keeps it centred.
    fn empty(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // A chat background replaces the canvas; the ink only lives in motion.
        let fill = cx
            .try_global::<crate::settings::Preferences>()
            .map_or("ink", |p| {
                if p.chat_background.is_some() {
                    "none"
                } else {
                    p.empty_session.as_str()
                }
            });
        let canvas_fill: Option<AnyElement> = match fill {
            "games" => Some(
                self.arcade
                    .get_or_insert_with(|| cx.new(crate::arcade::Arcade::new))
                    .clone()
                    .into_any_element(),
            ),
            "ink" if !cx.reduce_motion() => Some(
                self.ink
                    .get_or_insert_with(|| cx.new(crate::ink_field::InkField::new))
                    .clone()
                    .into_any_element(),
            ),
            _ => None,
        };
        let this = cx.entity().downgrade();
        let narrow = self.narrow;
        let docked = narrow && self.beside_pane;
        self.attachment_drop_target("empty-session", cx)
            .relative()
            .size_full()
            .flex()
            .justify_center()
            .child(crate::atmosphere::chat_canvas(
                !self.custom_background_leads(),
            ))
            .when_some(self.background_dim_veil(cx), |d, veil| d.child(veil))
            .when_some(self.ambient_backdrop(cx), |d, backdrop| d.child(backdrop))
            .child(crate::atmosphere::constellation())
            .children(canvas_fill)
            .child(
                canvas(
                    move |bounds, _, cx| {
                        let now = bounds.size.width < px(COMPOSER_COLUMN);
                        if now != narrow {
                            cx.defer(move |cx| {
                                let _ = this.update(cx, |this, cx| {
                                    this.narrow = now;
                                    cx.notify();
                                });
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(
                div()
                    .w_full()
                    .max_w(px(COMPOSER_COLUMN))
                    .flex()
                    .flex_col()
                    .px(px(10.))
                    .pt(px(24.))
                    .pb(px(6.))
                    .child(div().flex_grow(1.).flex_basis(px(0.)))
                    .when(!docked, |d| {
                        d.child(
                            div().w_full().flex().justify_center().mb_4().child(
                                div()
                                    .id("empty-session-brand")
                                    .debug_selector(|| "empty-session-brand".into())
                                    .relative()
                                    .size(px(104.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        // A soft bloom behind the mark, not a card.
                                        div()
                                            .absolute()
                                            .size(px(96.))
                                            .rounded_full()
                                            .bg(brand_cyan(0.025))
                                            .shadow(vec![
                                                gpui::BoxShadow::new(
                                                    px(0.),
                                                    px(0.),
                                                    brand_cyan(0.16),
                                                )
                                                .blur_radius(px(64.))
                                                .spread_radius(px(6.)),
                                                gpui::BoxShadow::new(
                                                    px(0.),
                                                    px(0.),
                                                    brand_azure(0.12),
                                                )
                                                .blur_radius(px(26.))
                                                .spread_radius(px(-4.)),
                                            ]),
                                    )
                                    .child(
                                        // One thin orbit; the light does the rest.
                                        div()
                                            .absolute()
                                            .size(px(96.))
                                            .rounded_full()
                                            .border_1()
                                            .border_color(brand_cyan(0.2)),
                                    )
                                    .child(
                                        div()
                                            .absolute()
                                            .size(px(76.))
                                            .rounded_full()
                                            .border_1()
                                            .border_color(content(0.05)),
                                    )
                                    .child(
                                        div()
                                            .absolute()
                                            .top(px(9.))
                                            .right(px(15.))
                                            .size(px(5.))
                                            .rounded_full()
                                            .bg(brand_cyan(0.9))
                                            .shadow(vec![
                                                gpui::BoxShadow::new(
                                                    px(0.),
                                                    px(0.),
                                                    brand_cyan(0.55),
                                                )
                                                .blur_radius(px(6.)),
                                            ]),
                                    )
                                    .child(img("native-code.png").size(px(56.))),
                            ),
                        )
                        .child(
                            div().flex().items_center().justify_center().mb_2().child(
                                div()
                                    .font_family(crate::fonts::mono())
                                    .text_size(px(10.))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    // AA: brand cyan on dark, a darkened
                                    // action accent on paper.
                                    .text_color(if is_light() {
                                        accent_text()
                                    } else {
                                        brand_cyan(0.9)
                                    })
                                    .child(self.workspace_caption(cx)),
                            ),
                        )
                        .child(
                            div()
                                .id("empty-session-title")
                                .role(Role::Heading)
                                .flex_shrink_0()
                                .mb_2()
                                .px(px(10.))
                                .text_center()
                                .text_size(px(22.))
                                .line_height(px(30.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(content(1.))
                                .truncate()
                                .child(format!(
                                    "What should we work on in {}?",
                                    self.project_appearance.label(&self.summary.cwd)
                                )),
                        )
                        .child(
                            div()
                                .id("empty-session-subtitle")
                                .flex_shrink_0()
                                .mb_5()
                                .px(px(10.))
                                .text_center()
                                .text_size(px(13.))
                                .line_height(px(20.))
                                .text_color(content(0.5))
                                .truncate()
                                .child("Describe a task, attach files, or pick a mode to begin."),
                        )
                    })
                    .child(self.composer(window, cx))
                    .when(!docked, |d| {
                        d.child(div().flex_grow(1.).flex_shrink(1.).flex_basis(px(18.)))
                    }),
            )
            .into_any()
    }
}

/// For profiling without clicking: with `NATIVE_CODE_PERF_PROMPT=<text>`, the
/// first chat created switches to Claude and sends that text once, a few
/// seconds after launch. scripts/perf/frame-run.sh sets it. It only runs
/// while `NATIVE_CODE_CLAUDE_BINARY` replaces `claude`, so it never reaches a
/// real provider.
fn perf_prompt(cx: &mut Context<Conversation>) {
    static SENT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let Some(prompt) = std::env::var("NATIVE_CODE_PERF_PROMPT")
        .ok()
        .filter(|prompt| !prompt.is_empty())
    else {
        return;
    };
    if std::env::var_os("NATIVE_CODE_CLAUDE_BINARY").is_none()
        || SENT.swap(true, std::sync::atomic::Ordering::Relaxed)
    {
        return;
    }
    cx.spawn(async move |this, cx| {
        cx.background_executor()
            .timer(std::time::Duration::from_secs(3))
            .await;
        this.update(cx, |this, cx| {
            if this.summary.has_messages {
                return;
            }
            let claude = native_code_core::provider::Kind::Claude.id();
            if this.summary.provider != claude {
                this.summary.provider = claude.into();
                this.summary.provider_id = None;
                this.model = None;
                this.completion
                    .update(cx, |completion, cx| completion.set_provider(claude, cx));
                this.catalog.clear();
            }
            this.launch_prompt(prompt, cx);
        })
        .ok();
    })
    .detach();
}

/// The access mode the last composer pick left as the default for new chats.
pub(crate) fn default_access(cx: &gpui::App) -> AccessMode {
    cx.try_global::<crate::settings::Preferences>()
        .and_then(|prefs| prefs.default_access.as_deref())
        .map(AccessMode::from_id)
        .unwrap_or_default()
}
pub(crate) fn remember_access(mode: AccessMode, cx: &mut gpui::App) {
    if cx.has_global::<crate::settings::Preferences>() {
        cx.update_global::<crate::settings::Preferences, _>(|prefs, _| {
            prefs.default_access = Some(mode.id().into());
        });
    }
}
fn is_effort_key(key: &str) -> bool {
    matches!(
        key,
        "effort" | "reasoning" | "reasoningEffort" | "reasoning_effort"
    )
}
pub(crate) fn preferred_effort(provider: &str, cx: &gpui::App) -> Option<String> {
    cx.try_global::<crate::settings::Preferences>()
        .and_then(|prefs| prefs.provider_efforts.get(provider).cloned())
}
pub(crate) fn effort_name(value: &str) -> String {
    match value {
        "default" => "Default",
        "none" => "None",
        "minimal" => "Minimal",
        "low" => "Low",
        "medium" => "Medium",
        "high" => "High",
        "xhigh" => "Extra High",
        "max" => "Max",
        "ultra" => "Ultra",
        "ultracode" => "Ultracode",
        "ultrathink" => "Ultrathink",
        other => other,
    }
    .into()
}

fn model_control_toggle(control: &catalog::ModelControl) -> bool {
    control.choices.len() == 2
        && control.choices.iter().any(|(value, _)| value == "true")
        && control.choices.iter().any(|(value, _)| value == "false")
}

#[cfg(test)]
mod composer_motion_tests {
    use super::*;
    use gpui::{
        Bounds, EntityInputHandler, TestAppContext, WindowBounds, WindowOptions, point, size,
    };
    use native_code_core::store::Store;
    use std::{sync::Mutex, time::Duration};

    fn window(cx: &mut TestAppContext, width: f32) -> gpui::WindowHandle<Conversation> {
        let store = Store::open(Path::new(":memory:")).unwrap();
        let summary = store.create("codex", "/work/native-code").unwrap();
        let store = Arc::new(Mutex::new(store));
        let window = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(width), px(700.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| cx.new(|cx| Conversation::new(summary, store, cx)),
            )
            .unwrap()
        });
        window
            .update(cx, |c, w, cx| {
                c.loaded = true;
                c.status = "Ready".into();
                w.focus(&c.input.focus_handle(cx), cx);
                c.input.update(cx, |i, cx| {
                    i.replace_text_in_range(None, "First message", w, cx)
                });
                cx.notify();
            })
            .unwrap();
        cx.refresh().unwrap();
        cx.run_until_parked();
        window
    }
    fn begin(
        window: gpui::WindowHandle<Conversation>,
        cx: &mut TestAppContext,
    ) -> Bounds<gpui::Pixels> {
        let from = window
            .update(cx, |c, _, cx| {
                let from = c.composer_anchor.get().unwrap();
                // Use the first-send presentation path without a provider request.
                c.input.update(cx, |i, cx| {
                    i.take(cx);
                });
                c.begin_turn(cx);
                cx.notify();
                from
            })
            .unwrap();
        cx.refresh().unwrap();
        cx.run_until_parked();
        from
    }
    #[gpui::test]
    fn composer_placeholder_stays_still_at_fractional_scale(cx: &mut TestAppContext) {
        let window = window(cx, 1000.);
        window
            .update(cx, |c, w, cx| {
                c.input.update(cx, |i, cx| i.take(cx));
                w.set_scale_factor(2.2);
                cx.notify();
            })
            .unwrap();
        let mut initial_position = None;
        for _ in 0..8 {
            cx.refresh().unwrap();
            let geometry = window
                .update(cx, |c, _, cx| c.input.read(cx).diagnostic_geometry())
                .unwrap();
            let bounds = geometry.0.unwrap();
            assert!(bounds.size.height < px(22.));
            assert_eq!(geometry.1, px(0.));
            let position = bounds.top() - geometry.1;
            assert_eq!(*initial_position.get_or_insert(position), position);
        }
    }
    #[gpui::test]
    fn composer_uses_react_surface_and_equal_text_padding_with_attachments(
        cx: &mut TestAppContext,
    ) {
        let preferences = crate::settings::Preferences::default();
        crate::theme::configure(&preferences, false);
        cx.update(|cx| {
            cx.set_global(preferences);
            cx.set_reduce_motion(true);
        });
        for width in [480., 1000.] {
            let window = window(cx, width);
            let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
            for docked in [false, true] {
                for attached in [false, true] {
                    window
                        .update(visual, |c, _, cx| {
                            c.summary.has_messages = docked;
                            c.attachments = if attached {
                                vec![std::path::PathBuf::from("/work/notes.txt")]
                            } else {
                                Vec::new()
                            };
                            c.input.update(cx, |input, cx| {
                                input.set_text(
                                    "First typed line\nSecond typed line\nThird typed line".into(),
                                    cx,
                                );
                            });
                            cx.notify();
                        })
                        .unwrap();
                    visual.run_until_parked();
                    visual.refresh().unwrap();
                    let composer = visual.debug_bounds("composer-box").unwrap();
                    let field = visual.debug_bounds("composer-text-field").unwrap();
                    let toolbar = visual.debug_bounds("composer-toolbar").unwrap();
                    let top = if attached {
                        visual
                            .debug_bounds("composer-attachments")
                            .unwrap()
                            .bottom()
                    } else {
                        composer.top() + px(1.)
                    };
                    assert_eq!(field.top() - top, px(10.));
                    assert_eq!(toolbar.top() - field.bottom(), px(14.));
                    assert_eq!(field.size.height, px(66.));
                    window
                        .update(visual, |_, window, _| {
                            let scale = window.scale_factor();
                            let surface = window
                                .painted_quads()
                                .into_iter()
                                .find(|quad| {
                                    (quad.corner_radii.top_left.0 / scale - (COMPOSER_RADIUS - 1.))
                                        .abs()
                                        < 0.1
                                        && quad.background.as_solid() == Some(content(0.03))
                                        && (quad.bounds.size.width.0 / scale
                                            - f32::from(composer.size.width))
                                        .abs()
                                            <= 2.
                                })
                                .expect("the composer paints React's content-3% surface");
                            #[cfg(any(target_os = "macos", target_os = "windows"))]
                            assert_eq!(
                                surface.border_color,
                                gpui::backdrop_blur_marker(24. * scale)
                            );
                            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                            let _ = surface;
                            assert!(window.painted_quads().iter().any(|quad| {
                                quad.border_color == composer_border(true)
                                    && (quad.bounds.size.width.0 / scale
                                        - f32::from(composer.size.width))
                                    .abs()
                                        < 0.1
                            }));
                        })
                        .unwrap();
                }
            }
        }
    }

    #[gpui::test]
    fn first_submit_moves_the_painted_composer_down_without_resizing_chat(cx: &mut TestAppContext) {
        let window = window(cx, 1000.);
        let from = begin(window, cx);
        let (initial, transcript) = window
            .update(cx, |c, _, cx| {
                (
                    c.composer_anchor.get().unwrap(),
                    c.transcript.read(cx).list.viewport_bounds(),
                )
            })
            .unwrap();
        assert!(
            (initial.top() - from.top()).abs() < px(1.),
            "the first docked frame must stay at the empty-session slot"
        );
        window
            .update(cx, |c, _, cx| {
                c.composer_motion.elapsed(Duration::from_millis(120));
                cx.notify();
            })
            .unwrap();
        cx.refresh().unwrap();
        cx.run_until_parked();
        let middle = window
            .update(cx, |c, w, cx| {
                let bounds = c.composer_anchor.get().unwrap();
                let painted = w
                    .painted_quads()
                    .into_iter()
                    .find(|q| {
                        (q.corner_radii.top_left.0 / w.scale_factor() - COMPOSER_RADIUS).abs() < 0.1
                            && q.bounds.size.width.0 / w.scale_factor() > 500.
                    })
                    .expect("the composer box must be painted at its animated position");
                assert!(
                    (painted.bounds.top().0 / w.scale_factor() - f32::from(bounds.top())).abs()
                        < 1.
                );
                assert!(c.input.focus_handle(cx).is_focused(w));
                c.composer_motion.elapsed(Duration::from_millis(480));
                cx.notify();
                bounds
            })
            .unwrap();
        cx.refresh().unwrap();
        cx.run_until_parked();
        let docked = window
            .update(cx, |c, _, _| c.composer_anchor.get().unwrap())
            .unwrap();
        assert!(
            middle.top() > from.top() + px(30.),
            "the composer must slide down"
        );
        assert!(
            middle.top() < docked.top() - px(5.),
            "an intermediate frame must not already be docked"
        );
        assert!((docked.bottom() - px(694.)).abs() < px(1.));
        assert_eq!(
            window
                .update(cx, |c, _, cx| c.transcript.read(cx).list.viewport_bounds())
                .unwrap(),
            transcript,
            "composer motion must not relayout the transcript"
        );
    }
    #[gpui::test]
    fn narrow_layout_and_opening_history_do_not_slide(cx: &mut TestAppContext) {
        let narrow = window(cx, 820.);
        narrow
            .update(cx, |c, _, cx| c.set_beside_pane(true, cx))
            .unwrap();
        cx.refresh().unwrap();
        cx.run_until_parked();
        let from = begin(narrow, cx);
        narrow
            .update(cx, |c, _, _| {
                assert!((c.composer_anchor.get().unwrap().top() - from.top()).abs() < px(1.));
            })
            .unwrap();
        let history = window(cx, 1000.);
        let from = history
            .update(cx, |c, _, cx| {
                let from = c.composer_anchor.get().unwrap();
                c.summary.has_messages = true;
                cx.notify();
                from
            })
            .unwrap();
        cx.refresh().unwrap();
        cx.run_until_parked();
        history
            .update(cx, |c, _, _| {
                assert!(c.composer_anchor.get().unwrap().top() > from.top() + px(100.));
            })
            .unwrap();
    }
    #[gpui::test]
    fn reduced_motion_docks_the_first_submit_immediately(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let window = window(cx, 1000.);
        let from = begin(window, cx);
        window
            .update(cx, |c, _, _| {
                assert!(c.composer_anchor.get().unwrap().top() > from.top() + px(100.));
            })
            .unwrap();
    }
}
impl Render for Conversation {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        gpui::frame_stats::count("render:conversation");
        if self._input_focus.is_none() {
            let focus = self.input.focus_handle(cx);
            self._input_focus = Some([
                cx.on_focus(&focus, window, |_, _, cx| cx.notify()),
                cx.on_blur(&focus, window, |_, _, cx| cx.notify()),
            ]);
        }
        if self.response_events.is_none() {
            self.response_events = Some(cx.subscribe_in(
                &self.transcript,
                window,
                |this, _, request: &ResponseRequest, window, cx| {
                    this.response_request(request, window, cx)
                },
            ));
        }
        // Approval cards take the keyboard only while the composer is idle,
        // and hand it back once resolved; both chat layouts share this.
        self.sync_approval_focus(window, cx);
        if self.settings.bot.is_some() {
            return self.render_bot(window, cx);
        }
        if !self.summary.has_messages {
            return self.empty(window, cx);
        }
        self.attachment_drop_target("session-chat", cx)
            .relative()
            .child(crate::atmosphere::chat_canvas(
                !self.custom_background_leads(),
            ))
            .when_some(self.background_dim_veil(cx), |d, veil| d.child(veil))
            .when_some(self.ambient_backdrop(cx), |d, backdrop| d.child(backdrop))
            .capture_action(
                cx.listener(|this, _: &crate::shell::DismissMenu, window, cx| {
                    if this.close_artifacts(cx) {
                        cx.stop_propagation();
                        return;
                    }
                    if this.close_remote_plan(cx) {
                        cx.stop_propagation();
                        return;
                    }
                    // BtwSheet: Esc anywhere in this pane folds an open sheet away.
                    if let Some(btw) = this.btw.clone()
                        && btw.update(cx, |btw, cx| btw.dismiss(window, cx))
                    {
                        cx.stop_propagation();
                    }
                }),
            )
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .when_some(self.response_menu.as_ref(), |d, menu| {
                let panel =
                    menu_popover(&menu.menu, Anchor::Slot(menu.anchor.clone()), cx).side(Side::Top);
                d.child(
                    menu.regions
                        .iter()
                        .fold(panel, |panel, region| panel.ignore(region.clone())),
                )
            })
            .children(self.pinned_bar(cx))
            .child({
                let git = self.git_action_pill(cx);
                let changes = self.changes_pill(cx);
                let beside = git.is_some() || changes.is_some();
                let pill = beside.then(|| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .children(git)
                        .children(changes)
                });
                self.transcript
                    .update(cx, |t, cx| t.set_jump_beside_pill(beside, cx));
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        self.transcript
                            .clone()
                            .cached(StyleRefinement::default().size_full()),
                    )
                    // Level with the transcript's jump button, which moves to
                    // the column's other end.
                    .children(pill.map(|pill| {
                        div()
                            .absolute()
                            .bottom(px(8.))
                            .left_0()
                            .w_full()
                            .flex()
                            .justify_center()
                            .child(
                                div()
                                    .w_full()
                                    .max_w(px(COMPOSER_COLUMN))
                                    .px(px(16.))
                                    .flex()
                                    .child(pill),
                            )
                    }))
            })
            .child(
                div()
                    .flex_shrink_0()
                    .w_full()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(COMPOSER_COLUMN))
                            .opacity(self.btw_home.1)
                            .flex()
                            .flex_col()
                            .px(px(10.))
                            .pb(px(6.))
                            .when_some(self.interaction_overlay(), |d, card| d.child(card))
                            .child({
                                let composer = self
                                    .composer_motion
                                    .clone()
                                    .wrap(self.composer(window, cx))
                                    .into_any_element();
                                let focus = self.input.focus_handle(cx);
                                let card = self.questions.front().map(|(card, _)| card);
                                self.question_overlay
                                    .wrap(composer, card, &focus, window, cx)
                            }),
                    ),
            )
            .when_some(self.btw.as_ref(), |d, sheet| d.child(sheet.clone()))
            .children(self.remote_plan_reader(cx))
            .child(self.artifact_viewer())
            .into_any()
    }
}

// The composer's `h-6.5` toolbar pills share `bg-selection` and its hover.
fn tool_pill(id: &'static str, label: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .group(id)
        .cursor_pointer()
        .relative()
        .flex_shrink_0()
        .h(px(26.))
        .px(px(6.))
        .rounded_md()
        .flex()
        .items_center()
        .gap_1()
        .bg(content(0.08))
        .text_color(content(1.))
        .hover(|s| s.bg(picked_accent().opacity(if is_light() { 0.14 } else { 0.18 })))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}
/// `[data-composer-box]::before`: the frosted (or, in light themes, solid)
/// surface inside the composer's border, with a cool sheen at the top and a
/// luminous hairline that brightens while the field holds focus.
fn composer_surface(radius: f32, focused: bool) -> impl IntoElement {
    let blur = composer_blur();
    let fill = composer_fill();
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let surface = gpui::fill(bounds, fill).corner_radii(px(radius - 1.));
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            let surface = if blur > 0. {
                surface.border_color(gpui::backdrop_blur_marker(blur * window.scale_factor()))
            } else {
                surface
            };
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            let _ = blur;
            // A deeper ink base under the frosted wash keeps the field legible
            // over the luminous atmosphere.
            if !is_light() {
                window.paint_quad(gpui::fill(bounds, black(0.22)).corner_radii(px(radius - 1.)));
            }
            window.paint_quad(surface);
            // A shallow brand sheen across the top of the glass.
            let sheen = gpui::Bounds::new(
                bounds.origin,
                gpui::size(
                    bounds.size.width,
                    px((f32::from(bounds.size.height) * 0.42).min(52.)),
                ),
            );
            window.paint_quad(
                gpui::fill(
                    sheen,
                    gpui::linear_gradient(
                        180.,
                        gpui::linear_color_stop(
                            brand_cyan(if focused { 0.035 } else { 0.015 }),
                            0.,
                        ),
                        gpui::linear_color_stop(brand_cyan(0.), 1.),
                    ),
                )
                .corner_radii(gpui::Corners {
                    top_left: px(radius - 1.),
                    top_right: px(radius - 1.),
                    bottom_left: px(0.),
                    bottom_right: px(0.),
                }),
            );
            // A hairline of light along the top rim, stronger under focus.
            let rim_inset = radius.min(f32::from(bounds.size.width) / 4.);
            let rim_width = (f32::from(bounds.size.width) - rim_inset * 2.).max(0.);
            if rim_width > 0. {
                window.paint_quad(gpui::fill(
                    gpui::Bounds::new(
                        bounds.origin + gpui::point(px(rim_inset), px(1.)),
                        gpui::size(px(rim_width), px(1.)),
                    ),
                    gpui::linear_gradient(
                        90.,
                        gpui::linear_color_stop(brand_cyan(if focused { 0.6 } else { 0.2 }), 0.),
                        gpui::linear_color_stop(brand_cyan(0.), 1.),
                    ),
                ));
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}
/// ComposerAction: the brand-accent send button, or a stop square while busy.
fn send_button(
    id: &'static str,
    label: &'static str,
    busy: bool,
    glyph: &'static str,
    enabled: bool,
) -> gpui::Stateful<gpui::Div> {
    let (fill, ink) = primary_action(enabled);
    div()
        .id(id)
        .debug_selector(|| id.into())
        .role(Role::Button)
        .aria_label(label)
        .cursor_pointer()
        .flex_shrink_0()
        .size(px(26.))
        .rounded_md()
        .flex()
        .items_center()
        .justify_center()
        .bg(fill)
        .when(enabled, |d| d.hover(|s| s.bg(fill.blend(content(0.12)))))
        .map(|d| {
            if busy {
                d.child(div().size(px(10.)).rounded(px(2.)).bg(ink))
            } else {
                d.child(icon(glyph, 14.).text_color(ink))
            }
        })
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}
// GitPickerTrigger: the quiet `h-6` controls in the bar under the box.
fn bar_trigger(
    id: &'static str,
    path: &'static str,
    label: SharedString,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .role(Role::Button)
        .group(id)
        .cursor_pointer()
        .min_w_0()
        .h(px(24.))
        .ml(px(-6.))
        .px(px(6.))
        .rounded_md()
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(12.))
        .text_color(content(0.55))
        .hover(|s| {
            s.bg(picked_accent().opacity(if is_light() { 0.1 } else { 0.12 }))
                .text_color(content(1.))
        })
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            icon(path, 14.)
                .text_color(content(0.55))
                .group_hover(id, |s| s.text_color(content(1.))),
        )
        .child(div().min_w_0().truncate().child(label))
}
fn pill_label(label: impl Into<SharedString>) -> impl IntoElement {
    div()
        .min_w_0()
        .truncate()
        .text_size(px(11.))
        .child(label.into())
}

/// The checked-out branch (or short detached commit) for `cwd`, read from the
/// repository's HEAD, including linked worktrees whose `.git` is a file.
pub(crate) fn git_branch(cwd: &Path) -> Option<String> {
    let root = cwd.ancestors().find(|d| d.join(".git").exists())?;
    let dot = root.join(".git");
    let git = if dot.is_dir() {
        dot
    } else {
        let link = std::fs::read_to_string(&dot).ok()?;
        root.join(link.strip_prefix("gitdir:")?.trim())
    };
    let head = std::fs::read_to_string(git.join("HEAD")).ok()?;
    let head = head.trim();
    Some(match head.strip_prefix("ref: refs/heads/") {
        Some(branch) => branch.to_owned(),
        None => head.chars().take(7).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::git_branch;
    #[test]
    fn reads_branch_from_repositories_and_linked_worktrees() {
        let root = std::env::temp_dir().join(format!("native-code-branch-{}", std::process::id()));
        let repo = root.join("repo");
        let nested = repo.join("src/deep");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/feature/x\n").unwrap();
        assert_eq!(git_branch(&nested).as_deref(), Some("feature/x"));

        let linked = root.join("linked");
        let meta = repo.join(".git/worktrees/linked");
        std::fs::create_dir_all(&linked).unwrap();
        std::fs::create_dir_all(&meta).unwrap();
        std::fs::write(linked.join(".git"), format!("gitdir: {}\n", meta.display())).unwrap();
        std::fs::write(meta.join("HEAD"), "0123456789abcdef\n").unwrap();
        assert_eq!(git_branch(&linked).as_deref(), Some("0123456"));
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod menu_tests {
    use super::*;
    use gpui::{TestAppContext, WindowHandle, point};
    use native_code_core::store::Store;
    use std::sync::Mutex;
    #[gpui::test]
    fn combined_picker_paints_effort_and_beside_mode_moves_it_to_its_own_control(
        cx: &mut TestAppContext,
    ) {
        let window = conversation(cx);
        window
            .update(cx, |view, _, cx| {
                view.summary.provider = "codex".into();
                view.model = Some("gpt-6.1-sol".into());
                view.settings.effort = Some("xhigh".into());
                view.catalog = vec![Model {
                    alias_target: None,
                    id: "gpt-6.1-sol".into(),
                    name: "GPT-6.1 Sol".into(),
                    efforts: vec!["high".into(), "xhigh".into()],
                    default_effort: Some("high".into()),
                    fast: false,
                    thinking: false,
                    default: true,
                    tiers: Vec::new(),
                    controls: Vec::new(),
                }];
                cx.set_global(crate::settings::Preferences::default());
                cx.notify();
            })
            .unwrap();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();
        let effort = visual
            .debug_bounds("composer-model-effort")
            .expect("combined model picker includes effort");
        let model = window
            .update(visual, |view, _, _| view.model_anchor.get().unwrap())
            .unwrap();
        assert!(effort.left() > model.left() && effort.right() < model.right());
        window
            .update(visual, |_, _, cx| {
                cx.global_mut::<crate::settings::Preferences>()
                    .model_controls = "beside".into();
                cx.notify();
            })
            .unwrap();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("composer-model-effort").is_none());
        window
            .update(visual, |view, _, _| {
                assert!(
                    view.bot_ui.setting_anchors[0].get().is_some(),
                    "beside mode paints its effort control"
                );
            })
            .unwrap();
    }

    #[gpui::test]
    fn model_menu_saves_switches_and_clears_the_quota_fallback(cx: &mut TestAppContext) {
        let window = conversation(cx);
        window
            .update(cx, |view, _, cx| {
                view.summary.provider = "codex".into();
                assert!(view.set_fallback_model(
                    &ModelPicked("claude".into(), Some("claude-opus-5".into())),
                    cx
                ));
                let target = view.settings.fallback.clone().unwrap();
                assert_eq!(target.harness, "claude");
                assert_eq!(target.model, "claude-opus-5");
                assert_eq!(target.effort, None);
                view.menu_choice("fallback-effort:high", cx);
                assert_eq!(
                    view.settings.fallback.as_ref().unwrap().effort.as_deref(),
                    Some("high")
                );
                // Re-picking the same target preserves its effort; another
                // target starts without a stale effort.
                assert!(view.set_fallback_model(
                    &ModelPicked("claude".into(), Some("claude-opus-5".into())),
                    cx
                ));
                assert_eq!(
                    view.settings.fallback.as_ref().unwrap().effort.as_deref(),
                    Some("high")
                );
                assert!(view.set_fallback_model(
                    &ModelPicked("codex".into(), Some("gpt-6.1-sol".into())),
                    cx
                ));
                assert_eq!(view.settings.fallback.as_ref().unwrap().effort, None);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |view, _, _| {
                let saved = locked(&view.store)
                    .unwrap()
                    .agent_settings(view.summary.id)
                    .unwrap()
                    .unwrap();
                let fallback = saved.fallback.expect("fallback persisted with the thread");
                assert_eq!(fallback.harness, "codex");
                assert_eq!(fallback.model, "gpt-6.1-sol");
            })
            .unwrap();
        window
            .update(cx, |view, _, cx| {
                view.menu_choice("fallback-clear", cx);
                assert!(view.settings.fallback.is_none());
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |view, _, _| {
                let saved = locked(&view.store)
                    .unwrap()
                    .agent_settings(view.summary.id)
                    .unwrap()
                    .unwrap();
                assert!(saved.fallback.is_none());
            })
            .unwrap();
    }

    #[gpui::test]
    fn composer_labels_use_the_saved_model_effort_and_the_catalog_default(cx: &mut TestAppContext) {
        let window = conversation(cx);
        window
            .update(cx, |view, _, _| {
                view.summary.provider = "codex".into();
                view.model = Some("gpt-6.1-sol".into());
                view.settings.effort = Some("xhigh".into());
                view.catalog.clear();
                assert_eq!(view.model_label(), "GPT-6.1-Sol");
                assert_eq!(view.trigger_effort_label().as_deref(), Some("Extra High"));
                view.catalog.push(Model {
                    alias_target: None,
                    id: "gpt-6.1-sol".into(),
                    name: "GPT-6.1 Sol".into(),
                    efforts: vec!["high".into(), "xhigh".into()],
                    default_effort: Some("high".into()),
                    fast: false,
                    thinking: false,
                    default: true,
                    tiers: Vec::new(),
                    controls: Vec::new(),
                });
                assert_eq!(view.model_label(), "GPT-6.1 Sol");
                assert_eq!(view.trigger_effort_label().as_deref(), Some("Extra High"));
                view.model = None;
                view.settings.effort = None;
                assert_eq!(view.model_label(), "GPT-6.1 Sol");
                assert_eq!(view.trigger_effort_label().as_deref(), Some("High"));
                view.model = Some("gpt-custom-model".into());
                assert_eq!(view.model_label(), "GPT-custom-model");
                assert!(
                    view.model_info().is_none(),
                    "unknown saved models must not inherit a different model's controls"
                );
                assert!(view.trigger_effort_label().is_none());
            })
            .unwrap();
    }

    #[gpui::test]
    fn tool_paths_follow_restored_and_transferred_working_copies(cx: &mut TestAppContext) {
        let window = conversation(cx);
        window
            .update(cx, |view, _, cx| {
                view.loaded = false;
                view.settings.revision = 0;
                view.restore_worktree(Some("/work/feature".into()), None, cx);
                assert_eq!(
                    view.transcript.read(cx).file_link_base.as_deref(),
                    Some("/work/feature")
                );
                // History/transfer/workspace refreshes all pass through sync_review.
                view.settings.worktree_cwd = Some("/work/transferred".into());
                view.sync_review(cx);
                assert_eq!(
                    view.transcript.read(cx).file_link_base.as_deref(),
                    Some("/work/transferred")
                );
                view.settings.worktree_removed = true;
                view.sync_review(cx);
                assert_eq!(
                    view.transcript.read(cx).file_link_base.as_deref(),
                    Some("/work/native-code")
                );
            })
            .unwrap();
    }

    #[gpui::test]
    fn response_target_picker_preserves_model_effort_and_working_copy(cx: &mut TestAppContext) {
        let window = conversation(cx);
        let picked = std::rc::Rc::new(std::cell::RefCell::new(None));
        let result = picked.clone();
        let _subscription = window
            .update(cx, |view, window, cx| {
                let subscription = cx.subscribe(&cx.entity(), move |_, _, event: &Transfer, _| {
                    *result.borrow_mut() = Some(event.clone())
                });
                view.summary.has_messages = true;
                view.settings.worktree_cwd = Some("/work/isolated-copy".into());
                view.transcript.update(cx, |transcript, cx| {
                    transcript.patch(
                        0,
                        vec![
                            native_code_core::transcript::Row {
                                role: "user".into(),
                                text: "Review the footer".into(),
                                first: true,
                                sent_at: None,
                            },
                            native_code_core::transcript::Row {
                                role: "assistant".into(),
                                text: "The footer is ready.".into(),
                                first: true,
                                sent_at: None,
                            },
                        ],
                        cx,
                    )
                });
                let model = Model {
                    alias_target: None,
                    id: "gpt-review".into(),
                    name: "Review model".into(),
                    efforts: vec!["low".into(), "high".into()],
                    default_effort: Some("low".into()),
                    fast: false,
                    thinking: false,
                    default: true,
                    tiers: Vec::new(),
                    controls: vec![catalog::ModelControl {
                        id: "context".into(),
                        name: "Context".into(),
                        current: "1m".into(),
                        choices: vec![("1m".into(), "1M".into())],
                    }],
                };
                view.make_response_menu(
                    1,
                    native_code_core::response::TransferKind::Handoff,
                    AnchorSlot::default(),
                    Some(vec![(Kind::Codex, Some(Ok(vec![model])))]),
                    window,
                    cx,
                );
                cx.notify();
                subscription
            })
            .unwrap();
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "right right down enter");
        cx.run_until_parked();
        let result = picked.borrow();
        let result = result
            .as_ref()
            .expect("a target is picked through provider, model and effort");
        assert_eq!(result.target.provider, "codex");
        assert_eq!(result.target.model.as_deref(), Some("gpt-review"));
        assert_eq!(result.target.effort.as_deref(), Some("low"));
        assert_eq!(
            result.target.settings.get("context").map(String::as_str),
            Some("1m")
        );
        assert_eq!(
            result.settings.worktree_cwd.as_deref(),
            Some("/work/isolated-copy")
        );
        assert_eq!(
            native_code_core::response::request(&result.turn),
            "Review the footer"
        );
    }

    #[gpui::test]
    fn new_tab_shows_its_folders_branch_at_once_and_no_loading_status(cx: &mut TestAppContext) {
        crate::git_cache::remember(
            "/work/remembered",
            &native_code_core::git::Snapshot {
                current: Some("main".into()),
                ..Default::default()
            },
        );
        let store = Store::open(Path::new(":memory:")).unwrap();
        let summary = store.create("codex", "/work/remembered").unwrap();
        let store = Arc::new(Mutex::new(store));
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    let mut c = Conversation::new(summary, store, cx);
                    // The first frame of a tab whose history is still loading.
                    c.loading = true;
                    c
                })
            })
            .unwrap()
        });
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        window
            .update(visual, |c, _, _| {
                assert_eq!(c.branch.as_deref(), Some("main"));
                assert!(c.git.is_some());
            })
            .unwrap();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("provider-status").is_none());
        // Once loaded, a real status (an error here) still shows.
        window
            .update(visual, |c, _, cx| {
                c.loading = false;
                c.status = "Couldn't load".into();
                cx.notify();
            })
            .unwrap();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("provider-status").is_some());
    }

    #[test]
    fn sandbox_offer_follows_connected_and_enabled_providers() {
        use native_code_core::sandbox::{ConnectInput, ProviderId, SandboxService};
        let dir = std::env::temp_dir().join(format!(
            "native-code-sandbox-offer-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let vault = std::sync::Arc::new(
            native_code_core::vault::VaultService::start(dir.join("vault")).unwrap(),
        );
        vault
            .initialize(
                native_code_core::vault::KeyMode::Passphrase,
                Some("fixture-passphrase"),
            )
            .unwrap();
        let service = SandboxService::start_with(dir.join("sandbox"), Some(vault)).unwrap();
        assert!(!Conversation::sandbox_offer_from(&service.providers()));
        service
            .save(
                ProviderId::Instabox,
                &ConnectInput {
                    api_key: "ibk_example_123456".into(),
                    enabled: true,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(Conversation::sandbox_offer_from(&service.providers()));
        service
            .save(
                ProviderId::Instabox,
                &ConnectInput {
                    enabled: false,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(!Conversation::sandbox_offer_from(&service.providers()));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[gpui::test]
    fn the_environment_menu_binds_a_sandbox_to_the_thread(cx: &mut TestAppContext) {
        use native_code_core::sandbox::{Binding, ProviderId, Sandbox, SandboxState};
        let window = conversation(cx);
        window
            .update(cx, |c, _, cx| {
                c.sandbox_offer_override = Some(false);
                assert!(!c.environment_visible(cx));
                c.sandbox_capable = true;
                assert!(!c.environment_visible(cx), "no provider is connected yet");
                c.sandbox_offer_override = Some(true);
                assert!(c.environment_visible(cx));
                assert_eq!(c.environment_label(cx), "Local");
                assert_eq!(c.environment_items(cx).len(), 3);
                c.sandbox_loading = true;
                assert_eq!(c.environment_items(cx).len(), 4);
                c.sandbox_loading = false;
                c.sandbox_choices = Some(vec![
                    Sandbox::new(
                        ProviderId::Instabox,
                        "b-1",
                        SandboxState::Running,
                        "running",
                    )
                    .named(Some("api-debug".into())),
                ]);
                assert_eq!(c.environment_items(cx).len(), 6);
                c.menu_choice("environment:instabox:b-1", cx);
                assert_eq!(
                    c.settings.sandbox,
                    Some(Binding::new(ProviderId::Instabox, "b-1"))
                );
                assert_eq!(c.environment_label(cx), "Instabox · b-1");
                c.menu_choice("environment:nope:1", cx);
                assert_eq!(
                    c.settings.sandbox,
                    Some(Binding::new(ProviderId::Instabox, "b-1"))
                );
                c.menu_choice("environment:local", cx);
                assert!(c.settings.sandbox.is_none());
                assert!(c.environment_visible(cx), "the offer survives unbinding");
            })
            .unwrap();
        cx.run_until_parked();
    }

    #[gpui::test]
    fn picked_access_becomes_the_default_for_new_chats(cx: &mut TestAppContext) {
        let store = Store::open(Path::new(":memory:")).unwrap();
        let first = store.create("codex", "/work").unwrap();
        let second = store.create("codex", "/work").unwrap();
        let store = Arc::new(Mutex::new(store));
        cx.update(|cx| cx.set_global(crate::settings::Preferences::default()));
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| Conversation::new(first, store.clone(), cx))
            })
            .unwrap()
        });
        window
            .update(cx, |c, _, cx| {
                assert_eq!(c.settings.access, AccessMode::Supervised);
                c.menu_choice("access:auto", cx);
            })
            .unwrap();
        cx.update(|cx| {
            assert_eq!(
                cx.global::<crate::settings::Preferences>()
                    .default_access
                    .as_deref(),
                Some("auto")
            );
            let next = cx.new(|cx| Conversation::new(second, store, cx));
            assert_eq!(next.read(cx).settings.access, AccessMode::Auto);
        });
    }

    #[gpui::test]
    fn effort_choices_survive_provider_switches_and_new_projects(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(crate::settings::Preferences::default()));
        let window = conversation(cx);
        window
            .update(cx, |c, _, cx| {
                c.menu_choice("effort:medium", cx);
                c.apply_model_pick(&ModelPicked("codex".into(), Some("gpt-6.1-sol".into())), cx);
                c.menu_choice("effort:xhigh", cx);
                c.apply_model_pick(
                    &ModelPicked("claude".into(), Some("claude-opus-5-5".into())),
                    cx,
                );
                assert_eq!(c.settings.effort.as_deref(), Some("medium"));
                c.apply_model_pick(&ModelPicked("codex".into(), Some("gpt-6.1-sol".into())), cx);
                assert_eq!(c.settings.effort.as_deref(), Some("xhigh"));
                c.menu_choice("access:auto", cx);
                let encoded =
                    serde_json::to_string(cx.global::<crate::settings::Preferences>()).unwrap();
                let restored: crate::settings::Preferences =
                    serde_json::from_str(&encoded).unwrap();
                assert_eq!(restored.provider_efforts["claude"], "medium");
                assert_eq!(restored.provider_efforts["codex"], "xhigh");
                assert_eq!(restored.default_access.as_deref(), Some("auto"));
                let store = Store::open(Path::new(":memory:")).unwrap();
                let summary = store.create("codex", "/different/project").unwrap();
                let next = cx.new(|cx| Conversation::new(summary, Arc::new(Mutex::new(store)), cx));
                assert_eq!(next.read(cx).settings.effort.as_deref(), Some("xhigh"));
                assert_eq!(next.read(cx).settings.access, AccessMode::Auto);
            })
            .unwrap();
    }

    fn conversation(cx: &mut TestAppContext) -> WindowHandle<Conversation> {
        let store = Store::open(Path::new(":memory:")).unwrap();
        let summary = store.create("claude", "/work/native-code").unwrap();
        let store = Arc::new(Mutex::new(store));
        let window = cx.update(|cx| {
            input::bind(cx);
            crate::popover::bind(cx);
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| Conversation::new(summary, store, cx))
            })
            .unwrap()
        });
        window
            .update(cx, |c, w, cx| w.focus(&c.input.focus_handle(cx), cx))
            .unwrap();
        cx.run_until_parked();
        window
    }
    fn open(window: WindowHandle<Conversation>, kind: ComposerMenu, cx: &mut TestAppContext) {
        window
            .update(cx, |c, w, cx| c.toggle_menu(kind, w, cx))
            .unwrap();
        cx.run_until_parked();
    }
    fn input_focused(window: WindowHandle<Conversation>, cx: &mut TestAppContext) -> bool {
        window
            .update(cx, |c, w, cx| c.input.focus_handle(cx).is_focused(w))
            .unwrap()
    }

    #[gpui::test]
    fn workspace_existing_worktrees_open_as_a_submenu_and_preserve_the_draft(
        cx: &mut TestAppContext,
    ) {
        use native_code_core::git::{Snapshot, Worktree};
        cx.update(|cx| {
            input::bind(cx);
            crate::popover::bind(cx);
            cx.set_reduce_motion(true);
        });
        let cwd = "/nonexistent/native-code-composer-existing-submenu";
        let feature = format!("{cwd}-feature-b");
        crate::git_cache::remember(
            cwd,
            &Snapshot {
                current: Some("main".into()),
                worktrees: vec![
                    Worktree {
                        path: cwd.into(),
                        branch: Some("main".into()),
                        main: true,
                        ..Default::default()
                    },
                    Worktree {
                        path: format!("{cwd}-feature-a"),
                        branch: Some("feature-a".into()),
                        ..Default::default()
                    },
                    Worktree {
                        path: feature.clone(),
                        branch: Some("feature-b".into()),
                        ..Default::default()
                    },
                    Worktree {
                        path: format!("{cwd}-missing"),
                        branch: Some("missing".into()),
                        missing: true,
                        ..Default::default()
                    },
                    Worktree {
                        path: format!("{cwd}-detached"),
                        head: "123456789abc".into(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
        );
        let store = Store::open(Path::new(":memory:")).unwrap();
        let summary = store.create("claude", cwd).unwrap();
        let store = Arc::new(Mutex::new(store));
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| Conversation::new(summary, store, cx))
            })
            .unwrap()
        });
        window
            .update(cx, |c, w, cx| {
                c.input.update(cx, |input, cx| {
                    input.set_text("Keep my unsent draft".into(), cx)
                });
                c.settings.new_worktree = true;
                c.toggle_menu(ComposerMenu::Workspace, w, cx);
            })
            .unwrap();
        cx.run_until_parked();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.simulate_keystrokes("down down right");
        visual.run_until_parked();
        let parent = visual
            .debug_bounds("menu-action-workspace:existing")
            .unwrap();
        let submenu = visual
            .debug_bounds("existing-worktrees-submenu")
            .expect("existing copies open beside the workspace menu");
        assert!(submenu.left() >= parent.right());
        assert!(submenu.size.height > px(0.) && submenu.size.height <= px(320.));
        assert!(
            visual.debug_bounds("git-option-2").is_some(),
            "detached copies remain available"
        );
        assert!(
            visual.debug_bounds("git-option-3").is_none(),
            "main and missing copies are excluded"
        );
        window
            .update(visual, |c, _, _| {
                assert!(c.menu_is(ComposerMenu::Workspace));
                assert!(
                    c.git_picker.is_none(),
                    "the submenu never replaces its parent"
                );
            })
            .unwrap();

        visual.simulate_keystrokes("left");
        visual.run_until_parked();
        assert!(visual.debug_bounds("existing-worktrees-submenu").is_none());
        assert!(
            visual
                .debug_bounds("menu-action-workspace:existing")
                .is_some()
        );
        visual.simulate_keystrokes("right escape");
        visual.run_until_parked();
        window
            .update(visual, |c, w, cx| {
                assert!(c.menu.is_none());
                assert!(c.input.focus_handle(cx).is_focused(w));
                assert!(
                    c.settings.new_worktree,
                    "dismissal does not change workspace mode"
                );
                c.toggle_menu(ComposerMenu::Workspace, w, cx);
            })
            .unwrap();
        visual.run_until_parked();
        let existing = visual
            .debug_bounds("menu-action-workspace:existing")
            .unwrap();
        visual.simulate_mouse_move(existing.center(), None, Default::default());
        visual.run_until_parked();
        assert!(
            visual.debug_bounds("existing-worktrees-submenu").is_some(),
            "hover also opens the submenu"
        );
        visual.simulate_input("feature-b");
        visual.run_until_parked();
        assert!(visual.debug_bounds("git-option-0").is_some());
        assert!(visual.debug_bounds("git-option-1").is_none());
        visual.simulate_keystrokes("enter");
        visual.run_until_parked();
        window
            .update(visual, |c, w, cx| {
                assert!(c.menu.is_none());
                assert_eq!(c.execution_cwd(), feature);
                assert_eq!(
                    c.transcript.read(cx).file_link_base.as_deref(),
                    Some(feature.as_str())
                );
                assert!(!c.settings.new_worktree);
                assert!(!c.busy);
                assert_eq!(c.input.read(cx).content.as_ref(), "Keep my unsent draft");
                assert!(c.input.focus_handle(cx).is_focused(w));
                assert_eq!(
                    locked(&c.store)
                        .unwrap()
                        .agent_settings(c.summary.id)
                        .unwrap()
                        .unwrap()
                        .worktree_cwd
                        .as_deref(),
                    Some(feature.as_str())
                );
                c.toggle_menu(ComposerMenu::Workspace, w, cx);
            })
            .unwrap();
        visual.run_until_parked();
        let current = visual
            .debug_bounds("menu-action-workspace:current")
            .unwrap();
        visual.simulate_click(current.center(), Default::default());
        visual.run_until_parked();
        window
            .update(visual, |c, _, cx| {
                assert!(c.settings.worktree_cwd.is_none());
                assert_eq!(c.execution_cwd(), cwd);
                assert_eq!(c.input.read(cx).content.as_ref(), "Keep my unsent draft");
            })
            .unwrap();
    }

    #[gpui::test]
    fn mode_menu_edits_the_inline_prefix_and_removal_preserves_the_draft(cx: &mut TestAppContext) {
        use gpui::EntityInputHandler;
        let window = conversation(cx);
        window
            .update(cx, |c, _, cx| {
                c.input
                    .update(cx, |i, cx| i.set_text("Review this".into(), cx));
                c.toggle_mode("plan", cx);
                assert_eq!(c.input.read(cx).content, "/plan Review this");
                c.toggle_mode("operator", cx);
                assert_eq!(c.input.read(cx).content, "/operator Review this");
                c.toggle_mode("orchestrator", cx);
                assert_eq!(c.input.read(cx).content, "/orchestrator Review this");
                c.toggle_mode("orchestrator", cx);
                assert_eq!(c.input.read(cx).content, "Review this");
                c.toggle_mode("plan", cx);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |c, w, cx| {
                c.input.update(cx, |i, cx| {
                    i.select_range(0..i.content.len(), cx);
                    i.replace_text_in_range(None, "/operator New draft", w, cx);
                });
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |c, _, cx| {
                assert!(!c.settings.plan);
                assert_eq!(c.input.read(cx).content, "/operator New draft");
                c.enable_mode("operator", cx);
                c.input.update(cx, |i, cx| i.select_range(1..1, cx));
            })
            .unwrap();
        cx.simulate_keystrokes(window.into(), "backspace");
        cx.run_until_parked();
        window
            .update(cx, |c, _, cx| {
                assert!(!c.settings.operator);
                assert_eq!(c.input.read(cx).content, "operator New draft");
            })
            .unwrap();
    }

    #[gpui::test]
    fn submitted_modes_clear_for_a_started_turn_and_stay_cleared_after_completion(
        cx: &mut TestAppContext,
    ) {
        for mode in ["operator", "orchestrator", "plan"] {
            let window = conversation(cx);
            window
                .update(cx, |view, _, cx| {
                    // An unsupported synthetic provider stops before any CLI I/O.
                    view.summary.provider = "fixture".into();
                    view.loaded = true;
                    view.input
                        .update(cx, |i, cx| i.set_text("check the composer".into(), cx));
                    view.toggle_mode(mode, cx);
                    view.send(cx);
                    assert!(view.busy);
                    assert!(view.input.read(cx).content.is_empty());
                    assert!(
                        !view.settings.plan
                            && !view.settings.operator
                            && !view.settings.orchestrator
                    );
                })
                .unwrap();
            cx.run_until_parked();
            window
                .update(cx, |view, _, cx| {
                    let saved = locked(&view.store)
                        .unwrap()
                        .agent_settings(view.summary.id)
                        .unwrap()
                        .unwrap();
                    assert!(!saved.plan && !saved.operator && !saved.orchestrator);
                    assert!(view.input.read(cx).content.is_empty());
                })
                .unwrap();
        }
    }

    #[gpui::test]
    fn model_menu_picks_by_keyboard_and_returns_focus(cx: &mut TestAppContext) {
        let window = conversation(cx);
        open(window, ComposerMenu::Model, cx);
        assert!(
            !input_focused(window, cx),
            "the menu takes focus while open"
        );
        // Open the Model row's flyout, which focuses its search field with
        // Default highlighted, then take the first catalog model.
        cx.simulate_keystrokes(window.into(), "right down enter");
        cx.run_until_parked();
        window
            .update(cx, |c, _, _| {
                assert!(c.menu.is_none());
                assert_eq!(c.model.as_deref(), Some("sonnet"));
                // The pill drops the catalog's "Claude " prefix, as React's does.
                assert_eq!(c.model_label(), "Sonnet");
            })
            .unwrap();
        assert!(input_focused(window, cx));

        open(window, ComposerMenu::Model, cx);
        cx.simulate_keystrokes(window.into(), "escape");
        cx.run_until_parked();
        window
            .update(cx, |c, _, _| {
                assert!(c.menu.is_none());
                assert_eq!(c.model.as_deref(), Some("sonnet"));
            })
            .unwrap();
        assert!(input_focused(window, cx));
    }

    #[gpui::test]
    fn recent_models_open_on_right_click_and_pick_by_keyboard(cx: &mut TestAppContext) {
        let window = conversation(cx);
        window
            .update(cx, |c, _, cx| {
                c.model = Some("opus".into());
                let prefs = crate::settings::Preferences {
                    recent_models: [
                        ("codex", Some("gpt-6.1-sol")),
                        ("claude", Some("opus")),
                        ("claude", None),
                        ("codex", Some("gpt-6-luna")),
                    ]
                    .into_iter()
                    .map(|(provider, model)| crate::settings::ModelChoice {
                        provider: provider.into(),
                        model: model.map(Into::into),
                    })
                    .collect(),
                    ..Default::default()
                };
                cx.set_global(prefs);
                cx.notify();
            })
            .unwrap();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        let pill = window
            .update(visual, |c, _, _| c.model_anchor.get().unwrap())
            .unwrap()
            .center();
        visual.simulate_event(gpui::MouseDownEvent {
            position: pill,
            button: MouseButton::Right,
            modifiers: Default::default(),
            click_count: 1,
            first_mouse: false,
        });
        visual.run_until_parked();
        window
            .update(visual, |c, _, cx| {
                assert!(c.menu_is(ComposerMenu::Recent));
                // Recents with a model, in order; the default is not one.
                let items = c.recent_model_items(cx);
                let labels: Vec<_> = items
                    .iter()
                    .filter_map(|item| match item {
                        MenuItem::Action(a) => Some((a.label.to_string(), a.checked)),
                        _ => None,
                    })
                    .collect();
                assert_eq!(
                    labels,
                    [
                        ("GPT-6.1-Sol".to_string(), false),
                        ("Opus".to_string(), true),
                        ("GPT-6-luna".to_string(), false),
                    ]
                );
            })
            .unwrap();
        // The current model is highlighted; Down then Enter takes the next.
        visual.simulate_keystrokes("down enter");
        visual.run_until_parked();
        window
            .update(visual, |c, _, cx| {
                assert!(c.menu.is_none());
                assert_eq!(c.summary.provider, "codex");
                assert_eq!(c.model.as_deref(), Some("gpt-6-luna"));
                let recent = &cx.global::<crate::settings::Preferences>().recent_models[0];
                assert_eq!(recent.model.as_deref(), Some("gpt-6-luna"));
                // App: Switch Model toggles the same menu.
            })
            .unwrap();
        window
            .update(visual, |c, w, cx| c.toggle_recent_models(w, cx))
            .unwrap();
        window
            .update(visual, |c, _, _| assert!(c.menu_is(ComposerMenu::Recent)))
            .unwrap();
        window
            .update(visual, |c, w, cx| c.toggle_recent_models(w, cx))
            .unwrap();
        window
            .update(visual, |c, _, _| assert!(c.menu.is_none()))
            .unwrap();
    }

    #[gpui::test]
    fn pressing_outside_dismisses_and_the_trigger_toggles(cx: &mut TestAppContext) {
        let window = conversation(cx);
        open(window, ComposerMenu::Access, cx);
        cx.update_window(window.into(), |_, w, cx| {
            w.dispatch_event(
                gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                    position: point(px(1.), px(1.)),
                    button: MouseButton::Left,
                    modifiers: Default::default(),
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |c, _, _| assert!(c.menu.is_none()))
            .unwrap();
        open(window, ComposerMenu::Add, cx);
        open(window, ComposerMenu::Add, cx);
        window
            .update(cx, |c, _, _| assert!(c.menu.is_none()))
            .unwrap();
        assert!(input_focused(window, cx));
    }

    #[gpui::test]
    fn thread_tools_menu_offers_the_backdrop_picker_and_saves_the_override(
        cx: &mut TestAppContext,
    ) {
        use native_code_core::backdrop::BackdropKind;
        let window = conversation(cx);
        window
            .update(cx, |c, _, cx| {
                let items = c.thread_tools_menu_items();
                // The capability rows keep their shape; the backdrop section
                // adds a separator, a header, the inherit row and one row per
                // kind before the closing note.
                let backdrop_header = items
                    .iter()
                    .position(|item| {
                        matches!(item, MenuItem::Header(label) if label.as_ref() == "Chat backdrop")
                    })
                    .expect("the backdrop section header");
                let conversation_header = items
                    .iter()
                    .position(|item| {
                        matches!(item, MenuItem::Header(label) if label.as_ref() == "Conversation")
                    })
                    .expect("the conversation section header");
                assert!(backdrop_header > 1, "capabilities come first");
                assert!(conversation_header > backdrop_header);
                assert!(matches!(items[items.len() - 1], MenuItem::Note(_)));
                let rows: Vec<_> = items[backdrop_header + 1..conversation_header]
                    .iter()
                    .filter_map(|item| match item {
                        MenuItem::Action(action) => Some(action.id.to_string()),
                        _ => None,
                    })
                    .collect();
                assert_eq!(
                    rows,
                    vec![
                        "backdrop:thread:inherit".to_string(),
                        "backdrop:thread:grain".to_string(),
                        "backdrop:thread:starfield".to_string(),
                        "backdrop:thread:topography".to_string(),
                        "backdrop:thread:halftone".to_string(),
                        "backdrop:thread:mesh".to_string(),
                    ]
                );
                let conversation_rows: Vec<_> = items[conversation_header + 1..items.len() - 1]
                    .iter()
                    .filter_map(|item| match item {
                        MenuItem::Action(action) => Some(action.id.to_string()),
                        _ => None,
                    })
                    .collect();
                assert_eq!(
                    conversation_rows,
                    vec![
                        "export-markdown".to_string(),
                        "export-json".to_string(),
                        "copy-markdown".to_string(),
                        "copy-json".to_string(),
                    ]
                );
                // Inherit is checked while the thread has no override.
                let MenuItem::Action(inherit) = &items[backdrop_header + 1] else {
                    panic!("inherit row");
                };
                assert!(inherit.checked);

                // Picking a kind saves the thread override and checks its row.
                c.menu_choice("backdrop:thread:starfield", cx);
                assert_eq!(c.backdrop_override.kind, Some(BackdropKind::Starfield));
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |c, _, cx| {
                let saved = crate::runtime::locked(&c.store)
                    .unwrap()
                    .session_backdrop(c.summary.id)
                    .unwrap();
                assert_eq!(saved.kind, Some(BackdropKind::Starfield));
                let items = c.thread_tools_menu_items();
                let backdrop_header = items
                    .iter()
                    .position(|item| {
                        matches!(item, MenuItem::Header(label) if label.as_ref() == "Chat backdrop")
                    })
                    .expect("the backdrop section header");
                let MenuItem::Action(inherit) = &items[backdrop_header + 1] else {
                    panic!("inherit row");
                };
                assert!(!inherit.checked);

                // Inherit clears the override back to the global default.
                c.menu_choice("backdrop:thread:inherit", cx);
                assert_eq!(c.backdrop_override.kind, None);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |c, _, cx| {
                let saved = crate::runtime::locked(&c.store)
                    .unwrap()
                    .session_backdrop(c.summary.id)
                    .unwrap();
                assert!(saved.is_inherit());

                // Unknown kinds are ignored.
                c.menu_choice("backdrop:thread:aurora", cx);
                assert_eq!(c.backdrop_override.kind, None);
            })
            .unwrap();
    }

    #[gpui::test]
    fn thread_tools_menu_shows_one_switch_per_capability_with_the_effective_state(
        cx: &mut TestAppContext,
    ) {
        use native_code_core::capabilities::{Capability, GlobalCapabilities, set_global};
        set_global(GlobalCapabilities::default());
        let window = conversation(cx);
        window
            .update(cx, |c, _, _| {
                let items = c.capability_menu_items();
                // A header, one switch row per capability and the Settings note.
                assert_eq!(items.len(), 1 + Capability::THREAD.len() + 1);
                assert!(matches!(items[0], MenuItem::Header(_)));
                assert!(matches!(items[items.len() - 1], MenuItem::Note(_)));
                for (ix, capability) in Capability::THREAD.iter().enumerate() {
                    let MenuItem::Action(action) = &items[ix + 1] else {
                        panic!("row {ix} is a switch action");
                    };
                    let expected = format!("capability:thread:{}:toggle", capability.id());
                    assert_eq!(action.id.as_ref(), expected.as_str());
                    assert!(action.switch && action.keep_open);
                    // Global defaults: Browser and Cloud Sandboxes on; Vault,
                    // Email and Connectors off. Computer Use is global-only and
                    // never appears as a per-thread switch.
                    let on = !matches!(
                        capability,
                        Capability::Vault | Capability::Email | Capability::Connectors
                    );
                    assert_eq!(
                        action.checked, on,
                        "{capability:?} follows the global default"
                    );
                    assert_eq!(
                        action.value.as_deref(),
                        Some(if on { "On · global" } else { "Off · global" })
                    );
                }
            })
            .unwrap();
    }

    #[gpui::test]
    fn thread_tool_switches_save_the_override_and_flip_the_effective_state(
        cx: &mut TestAppContext,
    ) {
        use native_code_core::capabilities::{
            Capability, CapabilityOverride, GlobalCapabilities, set_global,
        };
        set_global(GlobalCapabilities::default());
        let window = conversation(cx);
        let saved = |c: &Conversation| {
            let store = crate::runtime::locked(&c.store).unwrap();
            store.session_capabilities(c.summary.id).unwrap()
        };
        // Browser defaults on: the switch overrides it off for this thread.
        window
            .update(cx, |c, _, cx| {
                c.menu_choice("capability:thread:browser:toggle", cx);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |c, _, cx| {
                assert_eq!(
                    c.thread_capabilities.get(Capability::Browser),
                    CapabilityOverride::Off
                );
                assert_eq!(saved(c).get(Capability::Browser), CapabilityOverride::Off);
                let items = c.capability_menu_items();
                let MenuItem::Action(action) = &items[1] else {
                    panic!("browser row");
                };
                assert!(!action.checked);
                assert_eq!(action.value.as_deref(), Some("Off · thread"));
                // Flipping again pins it on, still as a thread override.
                c.menu_choice("capability:thread:browser:toggle", cx);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |c, _, cx| {
                assert_eq!(
                    c.thread_capabilities.get(Capability::Browser),
                    CapabilityOverride::On
                );
                assert_eq!(saved(c).get(Capability::Browser), CapabilityOverride::On);
                let items = c.capability_menu_items();
                let MenuItem::Action(action) = &items[1] else {
                    panic!("browser row");
                };
                assert!(action.checked);
                assert_eq!(action.value.as_deref(), Some("On · thread"));
                // Computer Use is global-only: a legacy thread switch id is ignored.
                let before_computer = saved(c);
                c.menu_choice("capability:thread:computer:toggle", cx);
                assert_eq!(saved(c), before_computer);
                // The sandbox pill follows the override without reopening the thread.
                c.menu_choice("capability:thread:sandbox:toggle", cx);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |c, _, cx| {
                assert_eq!(saved(c).get(Capability::Sandbox), CapabilityOverride::Off);
                assert!(!c.sandbox_capable);
                c.menu_choice("capability:thread:sandbox:toggle", cx);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |c, _, cx| {
                assert_eq!(saved(c).get(Capability::Sandbox), CapabilityOverride::On);
                assert!(c.sandbox_capable);
                // Unknown scopes and capabilities are ignored.
                c.menu_choice("capability:bot:browser:off", cx);
                c.menu_choice("capability:thread:nope:toggle", cx);
                assert_eq!(saved(c).get(Capability::Browser), CapabilityOverride::On);
            })
            .unwrap();
        cx.run_until_parked();
    }

    fn seeded_conversation(cx: &mut TestAppContext) -> WindowHandle<Conversation> {
        use native_code_core::transcript::{ChatMeta, LOCAL_AUTHOR, Row};
        let mut store = Store::open(Path::new(":memory:")).unwrap();
        let mut summary = store.create("claude", "/work/native-code").unwrap();
        summary.title = "Seeded chat".into();
        summary.has_messages = true;
        store.title(summary.id, "Seeded chat").unwrap();
        store
            .save_agent_settings(
                summary.id,
                &native_code_core::agent::Settings {
                    model: Some("claude-sonnet-5".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .write_rows(
                summary.id,
                0,
                &[
                    Row {
                        role: "user".into(),
                        text: "First question".into(),
                        first: true,
                        sent_at: Some(1_700_000_000_000),
                    },
                    Row {
                        role: "assistant".into(),
                        text: "First answer".into(),
                        first: true,
                        sent_at: Some(1_700_000_010_000),
                    },
                    Row {
                        role: "user".into(),
                        text: "Second question".into(),
                        first: true,
                        sent_at: Some(1_700_000_020_000),
                    },
                    Row {
                        role: native_code_core::transcript::attachments::ROLE.into(),
                        text: serde_json::json!([
                            {"path":"/tmp/brief.pdf","name":"brief.pdf","mimeType":"application/pdf","kind":"file"}
                        ])
                        .to_string(),
                        first: true,
                        sent_at: None,
                    },
                    Row {
                        role: "assistant".into(),
                        text: "Second answer".into(),
                        first: true,
                        sent_at: Some(1_700_000_030_000),
                    },
                ],
            )
            .unwrap();
        let mut meta = ChatMeta::default();
        assert!(meta.toggle_reaction(0, "👍", LOCAL_AUTHOR));
        assert!(meta.toggle_pin(1));
        store.save_chat_meta(summary.id, &meta).unwrap();
        let store = Arc::new(Mutex::new(store));
        let window = cx.update(|cx| {
            input::bind(cx);
            crate::popover::bind(cx);
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| Conversation::new(summary, store, cx))
            })
            .unwrap()
        });
        window
            .update(cx, |c, w, cx| {
                w.focus(&c.input.focus_handle(cx), cx);
                c.load(cx);
            })
            .unwrap();
        cx.run_until_parked();
        cx.run_until_parked();
        window
    }

    #[gpui::test]
    fn message_reactions_and_pins_toggle_visibly_and_persist(cx: &mut TestAppContext) {
        let window = seeded_conversation(cx);
        window
            .update(cx, |c, _, _| assert!(c.loaded, "seeded history loads"))
            .unwrap();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();
        visual.run_until_parked();
        let hover = |visual: &mut gpui::VisualTestContext, selector: &'static str| {
            let bounds = visual
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("{selector} is rendered"));
            visual.simulate_mouse_move(bounds.center(), None, Default::default());
            visual.run_until_parked();
            visual.refresh().unwrap();
        };
        // Chips and the pinned badge stay visible at rest; the circular
        // controls wait for the message to be hovered.
        assert!(visual.debug_bounds("reaction-chip-0-0").is_some());
        assert!(visual.debug_bounds("message-pinned-1").is_some());
        assert!(visual.debug_bounds("pinned-messages-bar").is_some());
        assert!(visual.debug_bounds("message-reaction-add-0").is_none());
        assert!(visual.debug_bounds("message-pin-toggle-0").is_none());
        assert!(visual.debug_bounds("message-reaction-add-1").is_none());
        assert!(visual.debug_bounds("message-pin-toggle-1").is_none());

        // Assistant replies have the same hover reveal in the classic layout.
        hover(visual, "message-row-1");
        assert!(visual.debug_bounds("message-reaction-add-1").is_some());
        assert!(visual.debug_bounds("message-pin-toggle-1").is_some());
        let reply_pin = visual.debug_bounds("message-pin-toggle-1").unwrap();
        visual.simulate_mouse_move(reply_pin.center(), None, Default::default());
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(
            visual.debug_bounds("message-pin-toggle-1").is_some(),
            "moving from the reply onto its controls keeps them visible"
        );
        assert!(visual.debug_bounds("message-reaction-add-1").is_some());

        // Clicking the chip removes the local author's reaction and persists it.
        let chip = visual.debug_bounds("reaction-chip-0-0").unwrap();
        visual.simulate_mouse_move(chip.center(), None, Default::default());
        visual.run_until_parked();
        visual.refresh().unwrap();
        let chip = visual.debug_bounds("reaction-chip-0-0").unwrap();
        visual.simulate_click(chip.center(), Default::default());
        visual.run_until_parked();
        window
            .update(visual, |c, _, _| {
                let meta = crate::runtime::locked(&c.store)
                    .unwrap()
                    .chat_meta(c.summary.id)
                    .unwrap();
                assert!(!meta.has_reaction(0, "👍", "user"));
            })
            .unwrap();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("reaction-chip-0-0").is_none());

        // The reaction trigger opens the palette; picking 🎉 adds and persists it.
        hover(visual, "message-row-0");
        assert!(visual.debug_bounds("message-pin-toggle-0").is_some());
        let add = visual.debug_bounds("message-reaction-add-0").unwrap();
        visual.simulate_click(add.center(), Default::default());
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("message-reaction-palette").is_some());
        // The open palette anchors to the trigger, so leaving the message must
        // keep the trigger mounted until the palette picks or dismisses.
        visual.simulate_mouse_move(point(px(4.), px(4.)), None, Default::default());
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("message-reaction-palette").is_some());
        assert!(
            visual.debug_bounds("message-reaction-add-0").is_some(),
            "the open palette keeps its reaction trigger mounted"
        );
        let option = visual.debug_bounds("message-react-option-🎉").unwrap();
        visual.simulate_click(option.center(), Default::default());
        visual.run_until_parked();
        window
            .update(visual, |c, _, _| {
                let meta = crate::runtime::locked(&c.store)
                    .unwrap()
                    .chat_meta(c.summary.id)
                    .unwrap();
                assert!(meta.has_reaction(0, "🎉", "user"));
            })
            .unwrap();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("reaction-chip-0-0").is_some());

        // Pin a second message and jump to it from the pinned bar.
        hover(visual, "message-row-0");
        let pin = visual.debug_bounds("message-pin-toggle-0").unwrap();
        visual.simulate_click(pin.center(), Default::default());
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("pinned-message-0").is_some());
        let jump = visual.debug_bounds("pinned-message-0").unwrap();
        visual.simulate_click(jump.center(), Default::default());
        visual.run_until_parked();
        window
            .update(visual, |c, _, cx| {
                assert_eq!(
                    c.transcript.read(cx).highlighted_message(),
                    Some(0),
                    "pinned messages jump to and highlight their message"
                );
                let meta = crate::runtime::locked(&c.store)
                    .unwrap()
                    .chat_meta(c.summary.id)
                    .unwrap();
                assert!(meta.is_pinned(0));
            })
            .unwrap();
    }

    #[gpui::test]
    fn conversation_export_menu_copies_markdown_and_writes_json_and_markdown(
        cx: &mut TestAppContext,
    ) {
        let window = seeded_conversation(cx);
        window
            .update(cx, |c, _, cx| c.menu_choice("copy-markdown", cx))
            .unwrap();
        cx.run_until_parked();
        let copied = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .expect("copy-markdown writes to the clipboard");
        assert!(copied.contains("**Model:** claude-sonnet-5"));
        assert!(copied.contains("`brief.pdf` — `/tmp/brief.pdf`"));
        assert!(copied.contains("👍 ×1 (user)"));
        assert!(copied.contains("**Pinned:** yes"));

        let directory = std::env::temp_dir();
        let json_path = directory.join(format!("native-code-export-{}.json", std::process::id()));
        let markdown_path = directory.join(format!("native-code-export-{}.md", std::process::id()));
        let _ = std::fs::remove_file(&json_path);
        let _ = std::fs::remove_file(&markdown_path);

        window
            .update(cx, |c, _, cx| c.menu_choice("export-json", cx))
            .unwrap();
        cx.simulate_new_path_selection(|_| Some(json_path.clone()));
        cx.run_until_parked();
        cx.run_until_parked();
        let json = std::fs::read_to_string(&json_path).expect("JSON export is written");
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["session"]["model"], "claude-sonnet-5");
        assert_eq!(value["session"]["title"], "Seeded chat");
        assert_eq!(value["messages"][0]["reactions"][0]["emoji"], "👍");
        assert_eq!(value["messages"][1]["pinned"], true);
        assert_eq!(
            value["messages"][2]["attachments"][0]["path"],
            "/tmp/brief.pdf"
        );

        window
            .update(cx, |c, _, cx| {
                c.export_conversation(ExportFormat::Markdown, cx)
            })
            .unwrap();
        cx.simulate_new_path_selection(|_| Some(markdown_path.clone()));
        cx.run_until_parked();
        cx.run_until_parked();
        let markdown = std::fs::read_to_string(&markdown_path).expect("Markdown export is written");
        assert!(markdown.contains("# Seeded chat"));
        assert!(markdown.contains("**Pinned:** yes"));
        assert!(markdown.contains("/tmp/brief.pdf"));

        let _ = std::fs::remove_file(&json_path);
        let _ = std::fs::remove_file(&markdown_path);
    }

    #[gpui::test]
    fn message_context_menu_branches_from_the_selected_message(cx: &mut TestAppContext) {
        let window = seeded_conversation(cx);
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();
        visual.run_until_parked();
        let row = visual.debug_bounds("message-row-0").unwrap();
        visual.simulate_event(gpui::MouseDownEvent {
            position: row.center(),
            button: MouseButton::Right,
            modifiers: Default::default(),
            click_count: 1,
            first_mouse: false,
        });
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(
            visual.debug_bounds("message-reaction-add-0").is_some(),
            "the open message menu keeps the message controls anchored"
        );
        assert!(visual.debug_bounds("message-pin-toggle-0").is_some());
        let branch = visual
            .debug_bounds("menu-action-branch")
            .expect("message menu offers branch conversation from here");
        visual.simulate_click(branch.center(), Default::default());
        visual.run_until_parked();
        visual.run_until_parked();
        window
            .update(visual, |c, _, _| {
                let store = crate::runtime::locked(&c.store).unwrap();
                let branch = store
                    .sessions()
                    .unwrap()
                    .into_iter()
                    .find(|summary| summary.id != c.summary.id)
                    .expect("branch session was created");
                assert_eq!(branch.title, "(branch) Seeded chat");
                assert_eq!(branch.provider, c.summary.provider);
                assert_eq!(branch.cwd, c.summary.cwd);
                let rows = store.load(branch.id).unwrap().rows;
                assert_eq!(rows.len(), 2, "origin notice plus the selected prompt");
                assert_eq!(rows[0].role, "interjection");
                assert_eq!(rows[1].text, "First question");
                let settings = store.agent_settings(branch.id).unwrap().unwrap();
                assert_eq!(settings.model.as_deref(), Some("claude-sonnet-5"));
                assert!(branch.provider_id.is_none());
            })
            .unwrap();
    }

    #[gpui::test]
    fn thread_tools_switches_stay_open_and_refresh_the_rows(cx: &mut TestAppContext) {
        use native_code_core::capabilities::{
            Capability, CapabilityOverride, GlobalCapabilities, set_global,
        };
        cx.update(|cx| {
            set_global(GlobalCapabilities::default());
            cx.set_reduce_motion(true);
        });
        let window = conversation(cx);
        open(window, ComposerMenu::Capabilities, cx);
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        for selector in [
            "menu-action-capability:thread:browser:toggle",
            "menu-action-capability:thread:sandbox:toggle",
        ] {
            assert!(
                visual.debug_bounds(selector).is_some(),
                "{selector} has a switch row"
            );
        }
        assert!(
            visual
                .debug_bounds("menu-action-capability:bot:browser:on")
                .is_none(),
            "the Bot default block is gone"
        );
        assert!(
            visual
                .debug_bounds("menu-action-capability:thread:computer:toggle")
                .is_none(),
            "Computer Use has no per-thread switch"
        );
        let browser = visual
            .debug_bounds("menu-action-capability:thread:browser:toggle")
            .unwrap();
        visual.simulate_click(browser.center(), Default::default());
        visual.run_until_parked();
        window
            .update(visual, |c, _, _| {
                assert!(
                    c.menu_is(ComposerMenu::Capabilities),
                    "a switch keeps the menu open"
                );
                let caps = {
                    let store = crate::runtime::locked(&c.store).unwrap();
                    store.session_capabilities(c.summary.id).unwrap()
                };
                assert_eq!(caps.get(Capability::Browser), CapabilityOverride::Off);
                let items = c.capability_menu_items();
                let MenuItem::Action(action) = &items[1] else {
                    panic!("browser row");
                };
                assert!(!action.checked);
                assert_eq!(action.value.as_deref(), Some("Off · thread"));
            })
            .unwrap();
        // The refreshed row flips back on the next click.
        let browser = visual
            .debug_bounds("menu-action-capability:thread:browser:toggle")
            .unwrap();
        visual.simulate_click(browser.center(), Default::default());
        visual.run_until_parked();
        window
            .update(visual, |c, _, _| {
                let caps = {
                    let store = crate::runtime::locked(&c.store).unwrap();
                    store.session_capabilities(c.summary.id).unwrap()
                };
                assert_eq!(caps.get(Capability::Browser), CapabilityOverride::On);
                assert!(c.menu_is(ComposerMenu::Capabilities));
            })
            .unwrap();
    }
}

#[cfg(test)]
mod dictation_tests {
    use super::*;
    use gpui::{TestAppContext, WindowHandle};
    use native_code_core::store::Store;
    use native_code_core::stt::{DictationEvent, DictationPhase, SttError};
    use std::sync::Mutex;

    fn window(cx: &mut TestAppContext) -> WindowHandle<Conversation> {
        let store = Store::open(Path::new(":memory:")).unwrap();
        let summary = store.create("claude", "/work/native-code").unwrap();
        let store = Arc::new(Mutex::new(store));
        let window = cx.update(|cx| {
            input::bind(cx);
            crate::popover::bind(cx);
            let prefs = crate::settings::Preferences::default();
            crate::theme::configure(&prefs, false);
            cx.set_global(prefs);
            cx.set_reduce_motion(true);
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| Conversation::new(summary, store, cx))
            })
            .unwrap()
        });
        window
            .update(cx, |c, w, cx| {
                c.loaded = true;
                c.status = "Ready".into();
                c.summary.has_messages = true;
                w.focus(&c.input.focus_handle(cx), cx);
                cx.notify();
            })
            .unwrap();
        cx.refresh().unwrap();
        cx.run_until_parked();
        window
    }

    #[gpui::test]
    fn dictation_button_and_status_render_for_each_state(cx: &mut TestAppContext) {
        let window = window(cx);
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("composer-dictation").is_some());
        assert!(visual.debug_bounds("composer-dictation-status").is_none());

        // Recording + live partial.
        window
            .update(visual, |c, _, cx| {
                c.apply_dictation_event(DictationEvent::Phase(DictationPhase::Listening), cx);
                c.apply_dictation_event(DictationEvent::Partial("hello wor".into()), cx);
            })
            .unwrap();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("composer-dictation-status").is_some());
        window
            .update(visual, |c, _, _| {
                assert_eq!(
                    c.dictation.button_face(),
                    ("square", "Stop dictation", true)
                );
                assert!(c.dictation_active());
                assert_eq!(c.dictation.partial, "hello wor");
            })
            .unwrap();

        // Transcribing.
        window
            .update(visual, |c, _, cx| {
                c.apply_dictation_event(DictationEvent::Phase(DictationPhase::Transcribing), cx);
            })
            .unwrap();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("composer-dictation-status").is_some());
        window
            .update(visual, |c, _, _| {
                assert_eq!(c.dictation.button_face().0, "loader");
            })
            .unwrap();

        // Downloading shows a progress bar and cancels on click.
        window
            .update(visual, |c, _, cx| {
                c.dictation.ui = crate::dictation::DictationUi::Downloading {
                    label: "Downloading speech models".into(),
                    downloaded: 5,
                    total: 10,
                };
                cx.notify();
            })
            .unwrap();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("composer-dictation-progress").is_some());

        // Error state, microphone denied.
        window
            .update(visual, |c, _, cx| {
                c.apply_dictation_event(DictationEvent::Error(SttError::PermissionDenied), cx);
            })
            .unwrap();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("composer-dictation-status").is_some());
        window
            .update(visual, |c, _, _| {
                assert_eq!(
                    c.dictation.button_face(),
                    ("microphone", "Retry dictation", false)
                );
                assert!(!c.dictation_active());
            })
            .unwrap();
    }

    #[gpui::test]
    fn dictation_final_text_is_inserted_at_the_cursor_and_not_sent(cx: &mut TestAppContext) {
        let window = window(cx);
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        window
            .update(visual, |c, _, cx| {
                c.input.update(cx, |i, cx| i.set_text("Draft:".into(), cx));
                c.apply_dictation_event(DictationEvent::Phase(DictationPhase::Listening), cx);
                c.apply_dictation_event(
                    DictationEvent::Final {
                        text: "hello world".into(),
                        language: "en".into(),
                    },
                    cx,
                );
            })
            .unwrap();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("composer-dictation-status").is_none());
        window
            .update(visual, |c, _, cx| {
                assert_eq!(c.input.read(cx).content.as_ref(), "Draft: hello world");
                assert!(!c.busy, "dictation never sends the message");
                assert!(!c.dictation_active());
                // A second transcript gets a separating space.
                c.apply_dictation_event(
                    DictationEvent::Final {
                        text: "again".into(),
                        language: "en".into(),
                    },
                    cx,
                );
                assert_eq!(
                    c.input.read(cx).content.as_ref(),
                    "Draft: hello world again"
                );
                // Empty result shows a notice instead of touching the draft.
                c.apply_dictation_event(
                    DictationEvent::Final {
                        text: "  ".into(),
                        language: "en".into(),
                    },
                    cx,
                );
                assert_eq!(
                    c.input.read(cx).content.as_ref(),
                    "Draft: hello world again"
                );
                assert_eq!(c.dictation.notice.as_deref(), Some("No speech detected."));
            })
            .unwrap();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("composer-dictation-status").is_some());
    }

    #[gpui::test]
    fn escape_cancels_dictation_without_changing_the_draft(cx: &mut TestAppContext) {
        let window = window(cx);
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        window
            .update(visual, |c, _, cx| {
                c.input.update(cx, |i, cx| i.set_text("Keep me".into(), cx));
                c.apply_dictation_event(DictationEvent::Phase(DictationPhase::Listening), cx);
                c.apply_dictation_event(DictationEvent::Partial("discard".into()), cx);
            })
            .unwrap();
        visual.refresh().unwrap();
        visual.simulate_keystrokes("escape");
        visual.run_until_parked();
        window
            .update(visual, |c, _, cx| {
                assert_eq!(c.input.read(cx).content.as_ref(), "Keep me");
                assert_eq!(c.dictation.ui, crate::dictation::DictationUi::Idle);
                assert!(c.dictation.partial.is_empty());
            })
            .unwrap();
    }
}

/// The amber bolt the model trigger carries while fast mode is on.
pub(crate) fn fast_bolt() -> gpui::Div {
    div()
        .flex_shrink_0()
        .child(icon("zap", 12.).text_color(gpui::rgb(0xfbbf24)))
}
