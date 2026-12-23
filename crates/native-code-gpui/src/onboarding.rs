//! First-run onboarding: a one-time modal that walks through provider/model,
//! connecting apps and starting a first thread or Bot. It never shows when the
//! store marks it done or when there is prior usage/preferences.
use crate::{
    modal,
    primitives::{action_button, focus_ring},
    provider_runtimes::{self, InstallMessage, RuntimePhase},
    settings::Preferences,
    theme::*,
};
use gpui::{
    AnyElement, Context, EventEmitter, FocusHandle, Focusable, FontWeight, MouseButton, Role,
    SharedString, Task, Window, div, prelude::*, px,
};
use native_code_core::{
    accounts::Profile,
    catalog,
    provider::{self, Kind, RuntimeSource},
    runtimes::{self as cli_runtimes, Entry, UpdateCache},
};
use std::{collections::HashMap, path::PathBuf};

/// Store setting written once onboarding is skipped, completed or leads to a
/// destination. Its presence is the single source of truth across launches.
pub(crate) const STORE_KEY: &str = "onboarding-v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Provider,
    Apps,
    Start,
}

impl Step {
    const ALL: [Self; 3] = [Self::Provider, Self::Apps, Self::Start];

    fn index(self) -> usize {
        match self {
            Self::Provider => 0,
            Self::Apps => 1,
            Self::Start => 2,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Provider => "Provider & model",
            Self::Apps => "Connect apps",
            Self::Start => "Start",
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Provider => Self::Apps,
            Self::Apps => Self::Start,
            Self::Start => Self::Start,
        }
    }

    fn previous(self) -> Self {
        match self {
            Self::Provider => Self::Provider,
            Self::Apps => Self::Provider,
            Self::Start => Self::Apps,
        }
    }
}

pub(crate) enum Event {
    Dismiss,
    OpenProviders,
    OpenMarketplace,
    NewThread,
    NewBot,
    ProviderChanged(String),
    ModelChanged(String, String),
    ProviderInstalled(Kind),
}

#[derive(Clone)]
struct ModelOption {
    id: String,
    name: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ModelsState {
    Idle,
    Loading,
    Loaded,
    Error,
}

pub(crate) struct Onboarding {
    step: Step,
    provider: Kind,
    model: Option<String>,
    models: Vec<ModelOption>,
    models_state: ModelsState,
    models_error: Option<String>,
    models_generation: u64,
    _models_task: Option<Task<()>>,
    preferences: Preferences,
    cwd: String,
    runtime_data_dir: Option<PathBuf>,
    runtimes: HashMap<Kind, provider::ProviderRuntimeStatus>,
    runtime_phases: HashMap<Kind, RuntimePhase>,
    runtime_updates: UpdateCache,
    runtimes_loading: bool,
    runtime_checking: bool,
    runtime_generation: u64,
    _runtime_task: Option<Task<()>>,
    focus: FocusHandle,
    focus_pending: bool,
}

impl EventEmitter<Event> for Onboarding {}
impl Focusable for Onboarding {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

fn initial_provider(preferences: &Preferences) -> Kind {
    preferences
        .default_provider
        .as_deref()
        .and_then(Kind::parse)
        .or_else(|| {
            preferences
                .recent_models
                .first()
                .and_then(|choice| Kind::parse(&choice.provider))
        })
        .unwrap_or(Kind::Codex)
}

fn selected_account(kind: Kind, cwd: &str, cx: &gpui::App) -> Profile {
    crate::accounts::get(cx)
        .map(|center| center.read(cx).selected(kind, cwd))
        .unwrap_or_default()
}

impl Onboarding {
    pub(crate) fn new(
        preferences: Preferences,
        cwd: String,
        runtime_data_dir: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Self {
        let provider = initial_provider(&preferences);
        let model = preferences.default_models.get(provider.id()).cloned();
        let models = model_options(&preferences, provider, &cwd, 12, cx);
        let mut this = Self {
            step: Step::Provider,
            provider,
            model,
            models,
            models_state: ModelsState::Idle,
            models_error: None,
            models_generation: 0,
            _models_task: None,
            preferences,
            cwd,
            runtime_data_dir,
            runtimes: HashMap::new(),
            runtime_phases: HashMap::new(),
            runtime_updates: UpdateCache::default(),
            runtimes_loading: false,
            runtime_checking: false,
            runtime_generation: 0,
            _runtime_task: None,
            focus: cx.focus_handle(),
            focus_pending: true,
        };
        if !cx.is_test() && this.runtime_data_dir.is_some() {
            this.refresh_runtimes(cx);
            this.check_runtime_updates(false, cx);
        }
        this
    }

    fn refresh_runtimes(&mut self, cx: &mut Context<Self>) {
        let Some(data_dir) = self.runtime_data_dir.clone() else {
            return;
        };
        self.runtimes_loading = true;
        self.runtime_generation += 1;
        let generation = self.runtime_generation;
        let work = cx
            .background_executor()
            .spawn(async move { provider_runtimes::snapshot(Some(&data_dir)) });
        self._runtime_task = Some(cx.spawn(async move |this, cx| {
            let (runtimes, updates) = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.runtime_generation != generation {
                    return;
                }
                this.runtimes = runtimes;
                this.runtime_updates = updates;
                this.runtimes_loading = false;
                cx.notify();
            });
        }));
    }

    fn check_runtime_updates(&mut self, force: bool, cx: &mut Context<Self>) {
        if self.runtime_checking {
            return;
        }
        let Some(data_dir) = self.runtime_data_dir.clone() else {
            return;
        };
        self.runtime_checking = true;
        provider_runtimes::check_in_background(cx, data_dir, force, |this, cx, cache| {
            this.runtime_checking = false;
            this.runtime_updates = cache;
            cx.notify();
        })
        .detach();
        cx.notify();
    }

    fn install_runtime(&mut self, kind: Kind, entry: Entry, cx: &mut Context<Self>) {
        if self
            .runtime_phases
            .get(&kind)
            .is_some_and(RuntimePhase::busy)
        {
            return;
        }
        let Some(data_dir) = self.runtime_data_dir.clone() else {
            self.runtime_phases.insert(
                kind,
                RuntimePhase::Failed {
                    error: "The app data folder is unavailable.".into(),
                },
            );
            cx.notify();
            return;
        };
        self.runtime_phases.insert(
            kind,
            RuntimePhase::Downloading {
                downloaded: 0,
                total: Some(entry.size),
            },
        );
        provider_runtimes::install_in_background(
            cx,
            data_dir,
            kind,
            entry,
            move |this, cx, message| match message {
                InstallMessage::Phase(phase) => {
                    this.runtime_phases.insert(kind, phase);
                }
                InstallMessage::Done(Ok(installed)) => {
                    this.runtime_phases.insert(
                        kind,
                        RuntimePhase::Installed {
                            version: installed.version.clone(),
                        },
                    );
                    let status = this
                        .runtimes
                        .entry(kind)
                        .or_insert_with(|| provider::runtime_status(kind));
                    let locked = status.locked.clone();
                    let update_available = locked
                        .as_ref()
                        .is_some_and(|entry| cli_runtimes::update_available(&installed, entry));
                    status.resolved = provider::ResolvedRuntime {
                        path: Some(installed.path.clone()),
                        source: RuntimeSource::Managed {
                            version: installed.version.clone(),
                        },
                    };
                    status.managed = Some(installed);
                    status.update_available = update_available;
                    cx.emit(Event::ProviderInstalled(kind));
                    if this.provider == kind && this.models_state != ModelsState::Loading {
                        this.load_models(cx);
                    }
                }
                InstallMessage::Done(Err(error)) => {
                    this.runtime_phases
                        .insert(kind, RuntimePhase::Failed { error });
                }
            },
        );
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn seed_runtime_for_test(
        &mut self,
        kind: Kind,
        status: provider::ProviderRuntimeStatus,
        phase: Option<RuntimePhase>,
    ) {
        self.runtimes.insert(kind, status);
        if let Some(phase) = phase {
            self.runtime_phases.insert(kind, phase);
        }
    }

    fn select_provider(&mut self, kind: Kind, cx: &mut Context<Self>) {
        if self.provider == kind {
            return;
        }
        self.provider = kind;
        self.preferences.default_provider = Some(kind.id().into());
        self.model = self.preferences.default_models.get(kind.id()).cloned();
        self.models = model_options(&self.preferences, kind, &self.cwd, 12, cx);
        self.models_state = ModelsState::Idle;
        self.models_error = None;
        self.models_generation = self.models_generation.wrapping_add(1);
        self._models_task = None;
        cx.emit(Event::ProviderChanged(kind.id().to_owned()));
        cx.notify();
    }

    fn select_model(&mut self, id: String, cx: &mut Context<Self>) {
        let provider = self.provider.id().to_owned();
        self.preferences
            .default_models
            .insert(provider.clone(), id.clone());
        self.model = Some(id.clone());
        cx.emit(Event::ModelChanged(provider, id));
        cx.notify();
    }

    fn load_models(&mut self, cx: &mut Context<Self>) {
        if self.models_state == ModelsState::Loading {
            return;
        }
        self.models_state = ModelsState::Loading;
        self.models_error = None;
        self.models_generation = self.models_generation.wrapping_add(1);
        let generation = self.models_generation;
        let kind = self.provider;
        let account = selected_account(kind, &self.cwd, cx);
        let work = cx
            .background_executor()
            .spawn(async move { catalog::models_for(kind, &account) });
        self._models_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.models_generation != generation || this.provider != kind {
                    return;
                }
                match result {
                    Ok(models) => {
                        this.models_state = ModelsState::Loaded;
                        this.models = models
                            .into_iter()
                            .take(12)
                            .map(|model| ModelOption {
                                id: model.id,
                                name: model.name,
                            })
                            .collect();
                        if let Some(selected) = &this.model
                            && !this.models.iter().any(|model| &model.id == selected)
                        {
                            let name = catalog::cached_name(kind, selected)
                                .unwrap_or_else(|| selected.clone());
                            this.models.insert(
                                0,
                                ModelOption {
                                    id: selected.clone(),
                                    name,
                                },
                            );
                            this.models.truncate(12);
                        }
                    }
                    Err(error) => {
                        this.models_state = ModelsState::Error;
                        this.models_error = Some(error);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn next_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.step.next();
        if next != self.step {
            self.step = next;
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    fn previous_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let previous = self.step.previous();
        if previous != self.step {
            self.step = previous;
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    fn runtime_panel(&self, kind: Kind, cx: &mut Context<Self>) -> AnyElement {
        let status = self.runtimes.get(&kind);
        let locked = status.and_then(|status| status.locked.clone());
        let update_available = status.is_some_and(|status| status.update_available);
        let phase = self.runtime_phases.get(&kind).cloned();
        let busy = phase.as_ref().is_some_and(RuntimePhase::busy);
        let installed = status.is_some_and(|status| status.resolved.path.is_some());
        let source = status
            .map(|status| status.resolved.source.clone())
            .unwrap_or(RuntimeSource::Missing);
        let status_text = if self.runtimes_loading && status.is_none() {
            "Checking installed CLIs…".to_owned()
        } else if installed {
            match &source {
                RuntimeSource::Managed { version } => format!("CLI ready · Managed v{version}"),
                RuntimeSource::Configured => "CLI ready · Custom path".to_owned(),
                RuntimeSource::Environment => "CLI ready · Environment override".to_owned(),
                RuntimeSource::System => "CLI ready · System".to_owned(),
                RuntimeSource::Missing => "CLI ready".to_owned(),
            }
        } else if let Some(entry) = &locked {
            format!(
                "CLI not installed · verified download v{} available",
                entry.version
            )
        } else {
            "CLI not installed · use the provider guide to install it".to_owned()
        };
        let phase_failed = matches!(&phase, Some(RuntimePhase::Failed { .. }));
        let phase_installed = matches!(&phase, Some(RuntimePhase::Installed { .. }));
        let mut actions = Vec::new();
        if !busy
            && !phase_installed
            && let Some(entry) = locked.clone()
            && (update_available || !installed)
        {
            let label = if phase_failed {
                "Retry"
            } else if update_available {
                "Update"
            } else {
                "Install"
            };
            let kind_id = kind.id();
            actions.push(
                action_button(
                    SharedString::from(format!("onboarding-runtime-action-{}", kind.id())),
                    label,
                    true,
                    cx.listener(move |this, _, _, cx| {
                        this.install_runtime(kind, entry.clone(), cx);
                    }),
                )
                .debug_selector(move || format!("onboarding-runtime-action-{kind_id}"))
                .into_any_element(),
            );
        }
        actions.push(
            action_button(
                "onboarding-runtime-check",
                if self.runtime_checking {
                    "Checking…"
                } else {
                    "Check for updates"
                },
                false,
                cx.listener(|this, _, _, cx| this.check_runtime_updates(true, cx)),
            )
            .debug_selector(|| "onboarding-runtime-check".into())
            .into_any_element(),
        );
        let mut detail = Vec::new();
        if let Some(phase) = &phase {
            match phase {
                RuntimePhase::Downloading { .. }
                | RuntimePhase::Verifying
                | RuntimePhase::Extracting => {
                    let label = phase.label();
                    let width = phase
                        .percent()
                        .map(|pct| (pct / 100.0).clamp(0.02, 1.0))
                        .unwrap_or(0.35);
                    let kind_id = kind.id();
                    detail.push(
                        div()
                            .debug_selector(move || {
                                format!("onboarding-runtime-progress-{kind_id}")
                            })
                            .flex()
                            .flex_col()
                            .gap_1()
                            .w_full()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(icon("loader", 12.).text_color(content(0.55)))
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .line_height(px(15.))
                                            .text_color(content(0.55))
                                            .child(label),
                                    ),
                            )
                            .child(
                                div()
                                    .h(px(3.))
                                    .w_full()
                                    .rounded_full()
                                    .bg(content(0.08))
                                    .child(
                                        div()
                                            .h_full()
                                            .rounded_full()
                                            .bg(content(0.6))
                                            .w(gpui::relative(width)),
                                    ),
                            )
                            .into_any_element(),
                    );
                }
                RuntimePhase::Failed { error } => {
                    let kind_id = kind.id();
                    detail.push(
                        div()
                            .debug_selector(move || format!("onboarding-runtime-error-{kind_id}"))
                            .text_size(px(11.))
                            .line_height(px(15.))
                            .text_color(status_fail())
                            .child(format!("Couldn’t install {}: {error}", kind.label()))
                            .into_any_element(),
                    );
                }
                RuntimePhase::Installed { .. } => {}
            }
        }
        if let Some(entry) = &locked
            && let Some(latest) = self.runtime_updates.latest(kind)
            && cli_runtimes::upstream_newer(Some(latest), entry)
        {
            detail.push(
                div()
                    .text_size(px(10.5))
                    .line_height(px(15.))
                    .text_color(content(0.42))
                    .child(format!(
                        "Upstream v{latest} released; pinned v{} remains the verified build.",
                        entry.version
                    ))
                    .into_any_element(),
            );
        }
        if self.runtime_updates.offline() && !self.runtimes.is_empty() {
            detail.push(
                div()
                    .text_size(px(10.5))
                    .line_height(px(15.))
                    .text_color(status_warn())
                    .child("Offline · showing cached release info")
                    .into_any_element(),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .rounded(px(10.))
            .border_1()
            .border_color(content(0.08))
            .bg(content(0.025))
            .px(px(11.))
            .py(px(9.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(icon("terminal", 14.).text_color(content(0.5)))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_size(px(11.5))
                            .line_height(px(16.))
                            .text_color(if installed {
                                content(0.72)
                            } else {
                                content(0.5)
                            })
                            .child(status_text),
                    )
                    .children(actions),
            )
            .children(detail)
            .into_any_element()
    }

    fn provider_step(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let selected_provider = self.provider;
        let providers = Kind::ALL.into_iter().map(|kind| {
            let selected = selected_provider == kind;
            div()
                .id(SharedString::from(format!(
                    "onboarding-provider-{}",
                    kind.id()
                )))
                .debug_selector(move || format!("onboarding-provider-{}", kind.id()))
                .role(Role::RadioButton)
                .aria_label(kind.label())
                .aria_selected(selected)
                .tab_index(0)
                .focus(focus_ring)
                .h(px(36.))
                .px(px(8.))
                .rounded(px(8.))
                .border_1()
                .border_color(if selected {
                    accent_color().opacity(0.7)
                } else {
                    content(0.08)
                })
                .bg(if selected {
                    content(0.1)
                } else {
                    content(0.025)
                })
                .text_color(if selected { content(1.) } else { content(0.65) })
                .cursor_pointer()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(11.5))
                .line_height(px(15.))
                .hover(|s| s.bg(content(0.07)).text_color(content(0.95)))
                .child(provider_icon(kind.id(), 15.))
                .child(div().min_w_0().flex_1().truncate().child(kind.label()))
                .on_click(cx.listener(move |this, _, _, cx| this.select_provider(kind, cx)))
                .into_any_element()
        });

        let selected_model = self.model.clone();
        let models: Vec<_> = self
            .models
            .iter()
            .map(|option| {
                let id = option.id.clone();
                let selected = selected_model.as_deref() == Some(option.id.as_str());
                div()
                    .id(SharedString::from(format!(
                        "onboarding-model-{}",
                        option.id
                    )))
                    .debug_selector({
                        let id = option.id.clone();
                        move || format!("onboarding-model-{id}")
                    })
                    .role(Role::RadioButton)
                    .aria_label(option.name.clone())
                    .aria_selected(selected)
                    .tab_index(0)
                    .focus(focus_ring)
                    .h(px(28.))
                    .px(px(9.))
                    .rounded(px(7.))
                    .border_1()
                    .border_color(if selected {
                        accent_color().opacity(0.7)
                    } else {
                        content(0.08)
                    })
                    .bg(if selected {
                        content(0.1)
                    } else {
                        content(0.025)
                    })
                    .text_color(if selected { content(1.) } else { content(0.65) })
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .text_size(px(11.5))
                    .line_height(px(15.))
                    .hover(|s| s.bg(content(0.07)).text_color(content(0.95)))
                    .child(div().max_w(px(210.)).truncate().child(option.name.clone()))
                    .on_click(cx.listener(move |this, _, _, cx| this.select_model(id.clone(), cx)))
                    .into_any_element()
            })
            .collect();

        let mut model_area = div().flex().flex_col().gap(px(7.));
        if !models.is_empty() {
            model_area = model_area.child(div().flex().flex_wrap().gap(px(6.)).children(models));
        }
        let loading = self.models_state == ModelsState::Loading;
        let model_status = match self.models_state {
            ModelsState::Loading => Some(div()
                .text_size(px(11.5))
                .line_height(px(16.))
                .text_color(content(0.5))
                .child("Loading models from the provider…")
                .into_any_element()),
            ModelsState::Error => Some(div()
                .text_size(px(11.5))
                .line_height(px(16.))
                .text_color(status_warn())
                .child(
                    self.models_error
                        .as_deref()
                        .map(|error| error.chars().take(160).collect::<String>())
                        .unwrap_or_else(|| "Could not load models from this provider.".into()),
                )
                .into_any_element()),
            _ if self.models.is_empty() => Some(
                div()
                    .text_size(px(11.5))
                    .line_height(px(17.))
                    .text_color(content(0.48))
                    .child(
                        "No cached models yet. Load the catalog from the installed CLI, or set a default model in Provider settings.",
                    )
                    .into_any_element(),
            ),
            _ => None,
        };
        if let Some(status) = model_status {
            model_area = model_area.child(status);
        }
        let model_actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .child(
                action_button(
                    "onboarding-load-models",
                    if loading { "Loading…" } else { "Load models" },
                    false,
                    cx.listener(|this, _, _, cx| this.load_models(cx)),
                )
                .debug_selector(|| "onboarding-load-models".into()),
            )
            .child(
                action_button(
                    "onboarding-open-providers",
                    "Open provider settings",
                    false,
                    cx.listener(|_, _, _, cx| cx.emit(Event::OpenProviders)),
                )
                .debug_selector(|| "onboarding-open-providers".into()),
            );

        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(step_heading(
                "Choose provider and model",
                "Pick the harness and default model new threads start with. You can change them anytime from the composer or Providers settings.",
            ))
            .child(
                div()
                    .grid()
                    .grid_cols(3)
                    .gap(px(6.))
                    .children(providers),
            )
            .child(self.runtime_panel(selected_provider, cx))
            .child(
                div()
                    .text_size(px(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(content(0.38))
                    .child("DEFAULT MODEL"),
            )
            .child(model_area)
            .child(model_actions)
            .into_any_element()
    }

    fn apps_step(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(step_heading(
                "Connect the apps your agents use",
                "Connectors let agents work with GitHub, Slack, Notion, Gmail and more. Add them in Marketplace → Apps whenever you are ready.",
            ))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(10.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(content(0.08))
                    .bg(content(0.03))
                    .px(px(14.))
                    .py(px(12.))
                    .child(icon("globe", 16.).text_color(content(0.5)))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(content(0.85))
                                    .child("Marketplace → Apps"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .line_height(px(17.))
                                    .text_color(content(0.48))
                                    .child("Each app stays disconnected until you connect it. Connectors are opt-in per thread or Bot from Computer Use settings."),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .children(["GitHub", "Slack", "Notion", "Gmail", "Google Drive"].map(|app| {
                        div()
                            .rounded_full()
                            .border_1()
                            .border_color(content(0.08))
                            .bg(content(0.025))
                            .px(px(9.))
                            .py(px(3.))
                            .text_size(px(11.))
                            .text_color(content(0.55))
                            .child(app)
                    })),
            )
            .child(
                div().flex().flex_wrap().gap(px(6.)).child(
                    action_button(
                        "onboarding-open-marketplace",
                        "Open Marketplace apps",
                        true,
                        cx.listener(|_, _, _, cx| cx.emit(Event::OpenMarketplace)),
                    )
                    .debug_selector(|| "onboarding-open-marketplace".into()),
                ),
            )
            .into_any_element()
    }

    fn start_step(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(step_heading(
                "Start your first thread or Bot",
                "Threads are focused coding sessions in a project. Bots are persistent teammates with their own memory and workspace.",
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .rounded(px(12.))
                            .border_1()
                            .border_color(content(0.08))
                            .bg(content(0.03))
                            .px(px(12.))
                            .py(px(10.))
                            .child(icon("message-square", 16.).text_color(content(0.5)))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .text_size(px(11.5))
                                    .line_height(px(17.))
                                    .text_color(content(0.55))
                                    .child("A thread starts in the current project. Ask, build and review in one place."),
                            )
                            .child(
                                action_button(
                                    "onboarding-new-thread",
                                    "New thread",
                                    true,
                                    cx.listener(|_, _, _, cx| cx.emit(Event::NewThread)),
                                )
                                .debug_selector(|| "onboarding-new-thread".into()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .rounded(px(12.))
                            .border_1()
                            .border_color(content(0.08))
                            .bg(content(0.03))
                            .px(px(12.))
                            .py(px(10.))
                            .child(icon("bot", 16.).text_color(content(0.5)))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .text_size(px(11.5))
                                    .line_height(px(17.))
                                    .text_color(content(0.55))
                                    .child("A Bot gets its own workspace, memory and habits."),
                            )
                            .child(
                                action_button(
                                    "onboarding-new-bot",
                                    "New Bot",
                                    false,
                                    cx.listener(|_, _, _, cx| cx.emit(Event::NewBot)),
                                )
                                .debug_selector(|| "onboarding-new-bot".into()),
                            ),
                    ),
            )
            .into_any_element()
    }
}

fn model_options(
    preferences: &Preferences,
    kind: Kind,
    cwd: &str,
    limit: usize,
    cx: &gpui::App,
) -> Vec<ModelOption> {
    let account = selected_account(kind, cwd, cx);
    let mut options = Vec::new();
    let mut push = |id: String, name: Option<String>| {
        if id.trim().is_empty() || options.iter().any(|option: &ModelOption| option.id == id) {
            return;
        }
        let name = name
            .or_else(|| catalog::cached_name(kind, &id))
            .unwrap_or_else(|| id.clone());
        options.push(ModelOption { id, name });
    };
    if let Some(default) = preferences.default_models.get(kind.id()) {
        push(default.clone(), None);
    }
    for choice in preferences
        .recent_models
        .iter()
        .chain(preferences.favorite_models.iter())
    {
        if choice.provider == kind.id()
            && let Some(model) = &choice.model
        {
            push(model.clone(), None);
        }
    }
    if let Some(cached) = catalog::cached_models_for(kind, &account) {
        for model in cached {
            push(model.id, Some(model.name));
        }
    }
    options.truncate(limit);
    options
}

fn step_heading(title: &'static str, body: &'static str) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .text_size(px(15.))
                .line_height(px(20.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(content(0.95))
                .child(title),
        )
        .child(
            div()
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(content(0.52))
                .child(body),
        )
        .into_any_element()
}

impl Render for Onboarding {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.focus_pending {
            self.focus_pending = false;
            let weak = cx.weak_entity();
            window.defer(cx, move |window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    window.focus(&this.focus, cx);
                    cx.notify();
                });
            });
        }
        let reduce_motion = cx.reduce_motion();
        let step = self.step;
        let step_content = match step {
            Step::Provider => self.provider_step(cx),
            Step::Apps => self.apps_step(cx),
            Step::Start => self.start_step(cx),
        };
        let step_index = step.index();

        let header = div()
            .flex_shrink_0()
            .flex()
            .items_start()
            .gap(px(12.))
            .px(px(24.))
            .pt(px(22.))
            .pb(px(14.))
            .child(
                div()
                    .size(px(36.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(content(0.08))
                    .bg(content(0.05))
                    .child(icon("sparkles", 18.).text_color(content(0.8))),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(17.))
                            .line_height(px(22.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(0.97))
                            .child("Welcome to Native Code"),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(content(0.5))
                            .child("Three short steps to get your workspace ready. This guide only appears once."),
                    ),
            )
            .child(
                div()
                    .id("onboarding-close")
                    .debug_selector(|| "onboarding-close".into())
                    .role(Role::Button)
                    .aria_label("Close onboarding")
                    .tab_index(0)
                    .focus(focus_ring)
                    .size(px(28.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(content(0.))
                    .text_color(content(0.5))
                    .cursor_pointer()
                    .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
                    .child(icon("close", 14.))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::Dismiss))),
            );

        let progress = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(24.))
            .pb(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .children(Step::ALL.into_iter().map(|item| {
                        let active = item == step;
                        let done = item.index() < step_index;
                        div()
                            .h(px(3.))
                            .w(px(if active { 20. } else { 10. }))
                            .rounded_full()
                            .bg(content(if active {
                                0.9
                            } else if done {
                                0.45
                            } else {
                                0.14
                            }))
                    })),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(content(0.42))
                    .child(format!("Step {} of 3 · {}", step_index + 1, step.label())),
            );

        let footer = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .border_t_1()
            .border_color(content(0.07))
            .px(px(24.))
            .py(px(14.))
            .child(
                action_button(
                    "onboarding-skip",
                    "Skip setup",
                    false,
                    cx.listener(|_, _, _, cx| cx.emit(Event::Dismiss)),
                )
                .debug_selector(|| "onboarding-skip".into()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .when(step != Step::Provider, |d| {
                        d.child(
                            action_button(
                                "onboarding-back",
                                "Back",
                                false,
                                cx.listener(|this, _, window, cx| this.previous_step(window, cx)),
                            )
                            .debug_selector(|| "onboarding-back".into()),
                        )
                    })
                    .child(if step == Step::Start {
                        action_button(
                            "onboarding-done",
                            "Done",
                            true,
                            cx.listener(|_, _, _, cx| cx.emit(Event::Dismiss)),
                        )
                        .debug_selector(|| "onboarding-done".into())
                    } else {
                        action_button(
                            "onboarding-next",
                            "Next",
                            true,
                            cx.listener(|this, _, window, cx| this.next_step(window, cx)),
                        )
                        .debug_selector(|| "onboarding-next".into())
                    }),
            );

        let light = is_light();
        let body = div()
            .id("onboarding-body")
            .min_h_0()
            .overflow_y_scroll()
            .px(px(24.))
            .pb(px(18.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(step_content);
        let card = div()
            .id("onboarding-card")
            .debug_selector(|| "onboarding-card".into())
            .role(Role::Dialog)
            .aria_label("Welcome to Native Code")
            .track_focus(&self.focus)
            .key_context("Onboarding")
            .relative()
            .w(px(560.))
            .max_w(gpui::relative(0.94))
            .max_h(gpui::relative(0.9))
            .rounded(px(modal::RADIUS))
            .border_1()
            .border_color(content(modal::BORDER))
            .shadow(vec![
                gpui::BoxShadow::new(px(0.), px(24.), black(if light { 0.14 } else { 0.34 }))
                    .blur_radius(px(56.))
                    .spread_radius(px(-14.)),
            ])
            .child(modal::surface(modal::RADIUS - 1.))
            .text_color(content(1.))
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|_, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.emit(Event::Dismiss);
                    cx.stop_propagation();
                }
            }))
            .child(header)
            .child(progress)
            .child(body)
            .child(footer);
        let card: AnyElement = if reduce_motion {
            card.into_any_element()
        } else {
            modal::enter("onboarding-card-enter", card).into_any_element()
        };
        div()
            .id("onboarding-modal")
            .debug_selector(|| "onboarding-modal".into())
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .when(reduce_motion, |d| d.bg(modal::scrim_color()))
            .when(!reduce_motion, |d| {
                d.child(modal::scrim("onboarding-scrim"))
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(card)
    }
}
