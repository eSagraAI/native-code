//! First-run onboarding: a one-time modal that walks through provider/model,
//! connecting apps and starting a first thread or Bot. It never shows when the
//! store marks it done or when there is prior usage/preferences.
use crate::{
    cloud_ui::{self, CloudState},
    input::Input,
    malibu_ui::{self, CardStyle, HarnessInfo, MalibuHost, MalibuUi},
    modal,
    primitives::{action_button, focus_ring},
    provider_runtimes::{self, InstallMessage, RuntimePhase},
    settings::{
        Preferences,
        widgets::{field, form, form_actions, labelled},
    },
    theme::*,
};
use gpui::{
    AnyElement, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    MouseButton, Role, SharedString, Task, Window, div, prelude::*, px,
};
use native_code_core::{
    accounts::Profile,
    catalog,
    cloud::CloudStatus,
    engines::{self, Engine, EngineType, LOCAL_PROBE_TIMEOUT, LocalServer},
    provider::{self, Kind, RuntimeSource},
    runtimes::{self as cli_runtimes, Entry, UpdateCache},
};
use std::{collections::BTreeMap, collections::HashMap, path::PathBuf};

/// Store setting written once onboarding is skipped, completed or leads to a
/// destination. Its presence is the single source of truth across launches.
pub(crate) const STORE_KEY: &str = "onboarding-v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Account,
    Provider,
    Apps,
    Start,
}

impl Step {
    const ALL: [Self; 4] = [Self::Account, Self::Provider, Self::Apps, Self::Start];

    fn index(self) -> usize {
        match self {
            Self::Account => 0,
            Self::Provider => 1,
            Self::Apps => 2,
            Self::Start => 3,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Account => "Account",
            Self::Provider => "Provider & model",
            Self::Apps => "Connect apps",
            Self::Start => "Start",
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Account => Self::Provider,
            Self::Provider => Self::Apps,
            Self::Apps => Self::Start,
            Self::Start => Self::Start,
        }
    }

    fn previous(self) -> Self {
        match self {
            Self::Account => Self::Account,
            Self::Provider => Self::Account,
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
    DescribeBot,
    TeamPacks,
    ProviderChanged(String),
    ModelChanged(String, String),
    ProviderInstalled(Kind),
    MalibuDisconnected,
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

struct FreeApiForm {
    name: Entity<Input>,
    id: Entity<Input>,
    base_url: Entity<Input>,
    model: Entity<Input>,
    headers: Entity<Input>,
    key_input: Entity<Input>,
    error: Option<String>,
}

pub(crate) struct Onboarding {
    step: Step,
    cloud: Option<Entity<CloudState>>,
    _cloud_watch: Option<gpui::Subscription>,
    provider: String,
    model: Option<String>,
    models: Vec<ModelOption>,
    models_state: ModelsState,
    models_error: Option<String>,
    models_generation: u64,
    _models_task: Option<Task<()>>,
    preferences: Preferences,
    cwd: String,
    runtime_data_dir: Option<PathBuf>,
    engines: Vec<Engine>,
    engines_error: Option<String>,
    local_servers: Vec<LocalServer>,
    local_scanning: bool,
    _local_task: Option<Task<()>>,
    free_form: Option<FreeApiForm>,
    malibu: MalibuUi,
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

fn engine_by_harness<'a>(engines: &'a [Engine], harness: &str) -> Option<&'a Engine> {
    engines.iter().find(|engine| engine.harness() == harness)
}

fn selectable_provider(engines: &[Engine], id: &str) -> bool {
    Kind::parse(id).is_some() || engine_by_harness(engines, id).is_some()
}

fn initial_provider(preferences: &Preferences, engines: &[Engine]) -> String {
    preferences
        .default_provider
        .as_deref()
        .filter(|id| selectable_provider(engines, id))
        .map(str::to_owned)
        .or_else(|| {
            preferences
                .recent_models
                .iter()
                .map(|choice| choice.provider.as_str())
                .find(|id| selectable_provider(engines, id))
                .map(str::to_owned)
        })
        .unwrap_or_else(|| Kind::Codex.id().to_owned())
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
        cloud: Option<Entity<CloudState>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let (engines, engines_error) = match runtime_data_dir
            .as_deref()
            .map(engines::load_at)
            .unwrap_or_else(engines::catalog)
        {
            Ok(list) => (list, None),
            Err(error) => (Vec::new(), Some(error)),
        };
        let provider = initial_provider(&preferences, &engines);
        let model = preferences
            .default_models
            .get(&provider)
            .cloned()
            .or_else(|| {
                engine_by_harness(&engines, &provider)
                    .filter(|engine| engine.kind == EngineType::OpenAi)
                    .and_then(|engine| engine.model.clone())
            });
        let models = model_options(&preferences, &provider, &engines, &cwd, 12, cx);
        let cloud_watch = cloud
            .as_ref()
            .map(|cloud| cx.observe(cloud, |_, _, cx| cx.notify()));
        let mut this = Self {
            step: Step::Account,
            cloud,
            _cloud_watch: cloud_watch,
            provider,
            model,
            models,
            models_state: ModelsState::Idle,
            models_error: None,
            models_generation: 0,
            _models_task: None,
            preferences,
            cwd,
            malibu: MalibuUi::new(runtime_data_dir.clone()),
            runtime_data_dir,
            engines,
            engines_error,
            local_servers: Vec::new(),
            local_scanning: false,
            _local_task: None,
            free_form: None,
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
            this.scan_local_servers(cx);
        }
        malibu_ui::maybe_refresh_on_open(&mut this, cx);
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
                    if this.provider == kind.id() && this.models_state != ModelsState::Loading {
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

    fn scan_local_servers(&mut self, cx: &mut Context<Self>) {
        if self.local_scanning {
            return;
        }
        self.local_scanning = true;
        let work = cx
            .background_executor()
            .spawn(async move { engines::detect_local(LOCAL_PROBE_TIMEOUT) });
        self._local_task = Some(cx.spawn(async move |this, cx| {
            let found = work.await;
            let _ = this.update(cx, |this, cx| {
                this.local_servers = found;
                this.local_scanning = false;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn select_provider(&mut self, provider: String, cx: &mut Context<Self>) {
        if self.provider == provider {
            return;
        }
        self.provider = provider.clone();
        self.preferences.default_provider = Some(provider.clone());
        self.model = self
            .preferences
            .default_models
            .get(&provider)
            .cloned()
            .or_else(|| {
                engine_by_harness(&self.engines, &provider)
                    .filter(|engine| engine.kind == EngineType::OpenAi)
                    .and_then(|engine| engine.model.clone())
            });
        self.models = model_options(
            &self.preferences,
            &provider,
            &self.engines,
            &self.cwd,
            12,
            cx,
        );
        self.models_state = ModelsState::Idle;
        self.models_error = None;
        self.models_generation = self.models_generation.wrapping_add(1);
        self._models_task = None;
        cx.emit(Event::ProviderChanged(provider));
        cx.notify();
    }

    fn select_model(&mut self, id: String, cx: &mut Context<Self>) {
        let provider = self.provider.clone();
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
        let provider = self.provider.clone();
        let custom = engine_by_harness(&self.engines, &provider).cloned();
        let account = Kind::parse(&provider)
            .map(|kind| selected_account(kind, &self.cwd, cx))
            .unwrap_or_default();
        let fetch_provider = provider.clone();
        let work = cx.background_executor().spawn(async move {
            match custom {
                Some(engine) => catalog::models_for_engine(&engine),
                None => match Kind::parse(&fetch_provider) {
                    Some(kind) => catalog::models_for(kind, &account),
                    None => Err(format!("Unknown provider: {fetch_provider}")),
                },
            }
        });
        self._models_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.models_generation != generation || this.provider != provider {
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
                            let name = Kind::parse(&provider)
                                .and_then(|kind| catalog::cached_name(kind, selected))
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

    fn select_saved_engine(&mut self, engine: Engine, list: Vec<Engine>, cx: &mut Context<Self>) {
        self.engines = list;
        self.engines_error = None;
        self.free_form = None;
        let provider = engine.harness();
        self.provider = provider.clone();
        self.preferences.default_provider = Some(provider.clone());
        let model = engine.model.clone();
        if let Some(model) = &model {
            self.preferences
                .default_models
                .insert(provider.clone(), model.clone());
        }
        self.model = model;
        self.models = model_options(
            &self.preferences,
            &provider,
            &self.engines,
            &self.cwd,
            12,
            cx,
        );
        self.models_state = ModelsState::Idle;
        self.models_error = None;
        self.models_generation = self.models_generation.wrapping_add(1);
        self._models_task = None;
        cx.emit(Event::ProviderChanged(provider.clone()));
        if let Some(model) = self.model.clone() {
            cx.emit(Event::ModelChanged(provider, model));
        }
        cx.notify();
    }

    fn onboarding_input(
        label: &'static str,
        placeholder: &'static str,
        initial: &str,
        cx: &mut impl AppContext,
    ) -> Entity<Input> {
        cx.new(|cx| {
            let mut input = Input::field(label, placeholder, content(0.35), cx);
            input.set_font_size(12.);
            if !initial.is_empty() {
                input.set_text(initial.to_owned(), cx);
            }
            input
        })
    }

    fn open_free_api_form(&mut self, cx: &mut Context<Self>) {
        if self.free_form.is_some() {
            return;
        }
        self.free_form = Some(FreeApiForm {
            name: Self::onboarding_input("Free API tier name", "Free API", "", cx),
            id: Self::onboarding_input("Engine id", "free-api", "free-api", cx),
            base_url: Self::onboarding_input("Base URL", "https://api.example.com/v1", "", cx),
            model: Self::onboarding_input("Model", "deepseek-v4.1-flash", "", cx),
            headers: Self::onboarding_input(
                "Headers",
                "X-CE-Free-Only=true; X-CE-Pin-Offer=offer-123",
                "",
                cx,
            ),
            key_input: Self::onboarding_input("Vault key", "vault:my-key (optional)", "", cx),
            error: None,
        });
        cx.notify();
    }

    fn close_free_api_form(&mut self, cx: &mut Context<Self>) {
        self.free_form = None;
        cx.notify();
    }

    pub(crate) fn save_free_api_form(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.free_form.as_ref() else {
            return;
        };
        let value =
            |input: &Entity<Input>, cx: &gpui::App| input.read(cx).content.trim().to_owned();
        let name = value(&form.name, cx);
        let id = value(&form.id, cx);
        let base_url = value(&form.base_url, cx);
        let model = value(&form.model, cx);
        let headers_raw = value(&form.headers, cx);
        let key_reference = value(&form.key_input, cx);
        let root = self.runtime_data_dir.clone();
        let result = (|| -> Result<(Engine, Vec<Engine>), String> {
            let headers = engines::parse_header_pairs(&headers_raw)?;
            let engine = Engine {
                id,
                name,
                kind: EngineType::OpenAi,
                command: None,
                args: Vec::new(),
                env: BTreeMap::new(),
                base_url: Some(base_url),
                model: Some(model),
                api_key_ref: (!key_reference.is_empty()).then_some(key_reference),
                headers,
            };
            engine.validate()?;
            let root = root.ok_or("The app data folder is unavailable.")?;
            let mut list = engines::load_at(&root)?;
            if list.iter().any(|entry| entry.id == engine.id) {
                return Err(format!(
                    "An engine with id \"{}\" already exists. Change the id.",
                    engine.id
                ));
            }
            list.push(engine.clone());
            engines::save_at(&root, &list)?;
            Ok((engine, list))
        })();
        match result {
            Ok((engine, list)) => self.select_saved_engine(engine, list, cx),
            Err(error) => {
                if let Some(form) = self.free_form.as_mut() {
                    form.error = Some(error);
                }
                cx.notify();
            }
        }
    }

    fn add_local_free_engine(&mut self, server: LocalServer, cx: &mut Context<Self>) {
        let Some(root) = self.runtime_data_dir.clone() else {
            self.engines_error = Some("The app data folder is unavailable.".into());
            cx.notify();
            return;
        };
        let result = (|| -> Result<(Engine, Vec<Engine>), String> {
            let mut list = engines::load_at(&root)?;
            let slug = engines::unique_slug(&server.id, &list);
            let candidate = Engine {
                id: slug,
                name: server.name.clone(),
                kind: EngineType::OpenAi,
                command: None,
                args: Vec::new(),
                env: BTreeMap::new(),
                base_url: Some(server.base_url.clone()),
                model: server.models.first().cloned(),
                api_key_ref: None,
                headers: BTreeMap::new(),
            };
            candidate.validate()?;
            let engine = if let Some(existing) = list
                .iter()
                .find(|entry| entry.base_url == candidate.base_url)
                .cloned()
            {
                existing
            } else {
                list.push(candidate.clone());
                engines::save_at(&root, &list)?;
                candidate
            };
            Ok((engine, list))
        })();
        match result {
            Ok((engine, list)) => {
                self.local_servers
                    .retain(|local| local.base_url != server.base_url);
                self.select_saved_engine(engine, list, cx);
            }
            Err(error) => {
                self.engines_error = Some(error);
                cx.notify();
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn seed_local_for_test(&mut self, server: LocalServer) {
        self.local_servers.push(server);
    }

    #[cfg(test)]
    pub(crate) fn malibu_seed_for_test(
        &mut self,
        connected: bool,
        account: Option<native_code_core::malibu::AccountStatus>,
        catalog: Option<native_code_core::malibu::Catalog>,
        selected_model: Option<String>,
    ) {
        self.malibu
            .seed_for_test(connected, account, catalog, selected_model);
    }

    #[cfg(test)]
    pub(crate) fn malibu_seed_login_for_test(
        &mut self,
        auth: native_code_core::malibu::DeviceAuth,
    ) {
        self.malibu.seed_login_for_test(auth);
    }

    fn apply_malibu_model(&mut self, model_id: String, cx: &mut Context<Self>) {
        let provider_id = Kind::Pi.id().to_owned();
        let full_model = format!("{}/{model_id}", native_code_core::malibu::HARNESS_PROVIDER);
        let provider_changed = self.provider != provider_id;
        self.provider = provider_id.clone();
        self.preferences.default_provider = Some(provider_id.clone());
        self.preferences
            .default_models
            .insert(provider_id.clone(), full_model.clone());
        self.model = Some(full_model.clone());
        self.models_state = ModelsState::Idle;
        self.models_error = None;
        self.models_generation = self.models_generation.wrapping_add(1);
        self._models_task = None;
        self.models = model_options(
            &self.preferences,
            &provider_id,
            &self.engines,
            &self.cwd,
            12,
            cx,
        );
        if provider_changed {
            cx.emit(Event::ProviderChanged(provider_id.clone()));
        }
        cx.emit(Event::ModelChanged(provider_id, full_model));
        if !cx.is_test() && provider::resolve(Kind::Pi).is_some() {
            self.load_models(cx);
        }
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn seed_free_api_form_for_test(
        &mut self,
        [name, id, base_url, model, headers, key_reference]: [&str; 6],
        cx: &mut Context<Self>,
    ) {
        self.open_free_api_form(cx);
        let Some(form) = self.free_form.as_ref() else {
            return;
        };
        let values = [
            (&form.name, name),
            (&form.id, id),
            (&form.base_url, base_url),
            (&form.model, model),
            (&form.headers, headers),
            (&form.key_input, key_reference),
        ];
        for (input, value) in values {
            input.update(cx, |input, cx| input.set_text(value.to_owned(), cx));
        }
    }

    fn account_begin(&mut self, cx: &mut Context<Self>) {
        if let Some(cloud) = self.cloud.clone() {
            cloud.update(cx, |cloud, cx| cloud.begin_sign_in(cx));
        }
    }

    fn account_cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(cloud) = self.cloud.clone() {
            cloud.update(cx, |cloud, cx| cloud.cancel_sign_in(cx));
        }
    }

    fn account_sign_out(&mut self, cx: &mut Context<Self>) {
        if let Some(cloud) = self.cloud.clone() {
            cloud.update(cx, |cloud, cx| cloud.sign_out(cx));
        }
    }

    fn account_step(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let status = self
            .cloud
            .as_ref()
            .map(|cloud| cloud.read(cx).status().clone())
            .unwrap_or(CloudStatus::SignedOut);
        let mut panel = div()
            .id("onboarding-account")
            .debug_selector(|| "onboarding-account".into())
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(step_heading(
                "Your account, optional.",
                "Sign in to connect your machines and use the Native Code relay — or keep everything local.",
            ));
        match status {
            CloudStatus::SignedOut => {
                panel = panel.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .rounded(px(14.))
                        .border_1()
                        .border_color(content(0.08))
                        .bg(content(0.03))
                        .p(px(16.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(12.))
                                .child(
                                    div()
                                        .size(px(38.))
                                        .flex_shrink_0()
                                        .rounded(px(10.))
                                        .bg(content(0.07))
                                        .border_1()
                                        .border_color(content(0.08))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(icon("account-user", 19.).text_color(content(0.75))),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .text_size(px(12.5))
                                        .line_height(px(18.))
                                        .text_color(content(0.6))
                                        .child(
                                            "Continue with Google or GitHub on the Native Code login page. Your identity comes from the self-hosted identity provider; nothing about your chats or usage is sent.",
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(8.))
                                .pt(px(2.))
                                .child(
                                    action_button(
                                        "onboarding-account-signin",
                                        "Sign in",
                                        true,
                                        cx.listener(|this, _, _, cx| this.account_begin(cx)),
                                    )
                                    .debug_selector(|| "onboarding-account-signin".into()),
                                )
                                .child(
                                    action_button(
                                        "onboarding-account-local",
                                        "Continue in local",
                                        false,
                                        cx.listener(|this, _, window, cx| {
                                            this.next_step(window, cx)
                                        }),
                                    )
                                    .debug_selector(|| "onboarding-account-local".into()),
                                ),
                        ),
                );
            }
            CloudStatus::SigningIn => {
                panel = panel.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .rounded(px(14.))
                        .border_1()
                        .border_color(content(0.08))
                        .bg(content(0.03))
                        .p(px(16.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .child(crate::primitives::working_dots(
                                    "onboarding-account-dots",
                                    content(0.7),
                                    3.,
                                    3.,
                                ))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .text_size(px(13.))
                                        .line_height(px(18.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(content(0.92))
                                        .child("Waiting for your browser…"),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .line_height(px(18.))
                                .text_color(content(0.52))
                                .child(
                                    "Finish signing in on the page that opened in your browser. This window updates on its own; you can close the tab when you return.",
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    action_button(
                                        "onboarding-account-cancel",
                                        "Cancel",
                                        false,
                                        cx.listener(|this, _, _, cx| this.account_cancel(cx)),
                                    )
                                    .debug_selector(|| "onboarding-account-cancel".into()),
                                )
                                .child(
                                    action_button(
                                        "onboarding-account-local",
                                        "Continue in local",
                                        false,
                                        cx.listener(|this, _, window, cx| {
                                            this.next_step(window, cx)
                                        }),
                                    )
                                    .debug_selector(|| "onboarding-account-local".into()),
                                ),
                        ),
                );
            }
            CloudStatus::Error(message) => {
                panel = panel.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .rounded(px(14.))
                        .border_1()
                        .border_color(content(0.08))
                        .bg(content(0.03))
                        .p(px(16.))
                        .child(
                            div()
                                .id("onboarding-account-error")
                                .debug_selector(|| "onboarding-account-error".into())
                                .role(Role::Alert)
                                .flex()
                                .items_start()
                                .gap(px(8.))
                                .rounded(px(10.))
                                .bg(status_fail().opacity(0.09))
                                .px(px(12.))
                                .py(px(10.))
                                .text_size(px(12.))
                                .line_height(px(17.))
                                .text_color(status_fail())
                                .child(icon("alert-circle", 14.).text_color(status_fail()))
                                .child(div().min_w_0().flex_1().child(message)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    action_button(
                                        "onboarding-account-retry",
                                        "Retry",
                                        true,
                                        cx.listener(|this, _, _, cx| this.account_begin(cx)),
                                    )
                                    .debug_selector(|| "onboarding-account-retry".into()),
                                )
                                .child(
                                    action_button(
                                        "onboarding-account-local",
                                        "Continue in local",
                                        false,
                                        cx.listener(|this, _, window, cx| {
                                            this.next_step(window, cx)
                                        }),
                                    )
                                    .debug_selector(|| "onboarding-account-local".into()),
                                ),
                        ),
                );
            }
            CloudStatus::SignedIn(profile, _expires_at) => {
                let avatar = cloud_ui::profile_avatar(&profile, 44., window, cx);
                let email = profile.email.trim();
                let details = if email.is_empty() {
                    format!("Subject {}", profile.sub)
                } else {
                    format!("{email} · Subject {}", profile.short_sub())
                };
                panel = panel.child(
                    div()
                        .id("onboarding-account-profile")
                        .debug_selector(|| "onboarding-account-profile".into())
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .rounded(px(14.))
                        .border_1()
                        .border_color(content(0.08))
                        .bg(content(0.03))
                        .p(px(16.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(12.))
                                .child(avatar)
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.))
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(px(15.))
                                                .line_height(px(20.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(content(0.96))
                                                .child(profile.display_name()),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(px(12.))
                                                .line_height(px(17.))
                                                .text_color(content(0.5))
                                                .child(details),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .line_height(px(18.))
                                .text_color(content(0.52))
                                .child(
                                    "Signed in. Your account lets you connect your machines and use the Native Code relay when it arrives.",
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    action_button(
                                        "onboarding-account-continue",
                                        "Continue",
                                        true,
                                        cx.listener(|this, _, window, cx| {
                                            this.next_step(window, cx)
                                        }),
                                    )
                                    .debug_selector(|| "onboarding-account-continue".into()),
                                )
                                .child(
                                    action_button(
                                        "onboarding-account-signout",
                                        "Sign out",
                                        false,
                                        cx.listener(|this, _, _, cx| this.account_sign_out(cx)),
                                    )
                                    .debug_selector(|| "onboarding-account-signout".into()),
                                ),
                        ),
                );
            }
        }
        panel
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .text_size(px(11.5))
                    .line_height(px(17.))
                    .text_color(content(0.42))
                    .child(icon("shield", 13.).text_color(content(0.35)))
                    .child(
                        "Local features never depend on an account. Tokens stay in the encrypted Vault; you can sign in or out later in Settings → Account.",
                    ),
            )
            .into_any_element()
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

    fn free_api_form(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(open_form) = self.free_form.as_ref() {
            let (name, id, base_url, model, headers, key_input, error) = (
                open_form.name.clone(),
                open_form.id.clone(),
                open_form.base_url.clone(),
                open_form.model.clone(),
                open_form.headers.clone(),
                open_form.key_input.clone(),
                open_form.error.clone(),
            );
            let mut fields = vec![
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(content(0.9))
                    .child("Free API tier")
                    .into_any_element(),
                div()
                    .text_size(px(11.5))
                    .line_height(px(16.))
                    .text_color(content(0.5))
                    .child("OpenAI-compatible endpoint that needs no paid CLI. Leave the API key empty for free tiers; custom headers such as X-CE-Free-Only=true or X-CE-Pin-Offer are sent with every request. Secrets must use vault:<entry>.")
                    .into_any_element(),
                labelled("Name", field(name)).into_any_element(),
                labelled("Id", field(id)).into_any_element(),
                labelled("Base URL", field(base_url)).into_any_element(),
                labelled("Model", field(model)).into_any_element(),
                labelled("Headers (optional)", field(headers)).into_any_element(),
                labelled("Vault key (optional)", field(key_input)).into_any_element(),
            ];
            if let Some(error) = error {
                fields.push(
                    div()
                        .debug_selector(|| "onboarding-free-api-error".into())
                        .text_size(px(11.5))
                        .line_height(px(16.))
                        .text_color(status_fail())
                        .child(error)
                        .into_any_element(),
                );
            }
            fields.push(form_actions(vec![
                action_button(
                    "onboarding-free-api-cancel",
                    "Cancel",
                    false,
                    cx.listener(|this, _, _, cx| this.close_free_api_form(cx)),
                )
                .debug_selector(|| "onboarding-free-api-cancel".into())
                .into_any_element(),
                action_button(
                    "onboarding-free-api-save",
                    "Save free tier",
                    true,
                    cx.listener(|this, _, _, cx| this.save_free_api_form(cx)),
                )
                .debug_selector(|| "onboarding-free-api-save".into())
                .into_any_element(),
            ]));
            return div()
                .debug_selector(|| "onboarding-free-api-form".into())
                .rounded(px(10.))
                .border_1()
                .border_color(content(0.08))
                .bg(content(0.025))
                .child(form(fields))
                .into_any_element();
        }
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(10.))
            .border_1()
            .border_color(content(0.08))
            .bg(content(0.025))
            .px(px(10.))
            .py(px(8.))
            .child(icon("sparkles", 14.).text_color(content(0.5)))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(px(15.))
                            .text_color(content(0.75))
                            .child("Free API tier"),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .line_height(px(14.))
                            .text_color(content(0.42))
                            .child("OpenAI-compatible gateway or server without a paid CLI. Supports custom headers and Vault secrets."),
                    ),
            )
            .child(
                action_button(
                    "onboarding-free-api-toggle",
                    "Set up free API",
                    false,
                    cx.listener(|this, _, _, cx| this.open_free_api_form(cx)),
                )
                .debug_selector(|| "onboarding-free-api-toggle".into()),
            )
            .into_any_element()
    }

    fn free_engines_section(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut section = div().flex().flex_col().gap(px(6.));
        if let Some(error) = self.engines_error.clone() {
            section = section.child(
                div()
                    .debug_selector(|| "onboarding-engines-error".into())
                    .text_size(px(11.))
                    .line_height(px(15.))
                    .text_color(status_warn())
                    .child(error.chars().take(200).collect::<String>()),
            );
        }
        section = section.child(
            div()
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(content(0.38))
                .child("FREE PRESETS & CUSTOM ENGINES"),
        );
        section = section.child(malibu_ui::render_card(self, cx, CardStyle::onboarding()));
        let mut rows = Vec::new();
        for engine in self.engines.clone() {
            let harness = engine.harness();
            let selected = self.provider == harness;
            let (detail, free) = match engine.kind {
                EngineType::Acp => (
                    format!("ACP · {}", engine.command.clone().unwrap_or_default()),
                    false,
                ),
                EngineType::OpenAi => (
                    format!(
                        "{} · {}",
                        engine.model.clone().unwrap_or_default(),
                        engine.base_url.clone().unwrap_or_default()
                    ),
                    engine.api_key_ref.is_none(),
                ),
            };
            let click_id = harness.clone();
            let icon_id = harness.clone();
            let debug_id = harness.clone();
            rows.push(
                div()
                    .id(SharedString::from(format!("onboarding-provider-{harness}")))
                    .debug_selector(move || format!("onboarding-provider-{debug_id}"))
                    .role(Role::RadioButton)
                    .aria_label(engine.name.clone())
                    .aria_selected(selected)
                    .tab_index(0)
                    .focus(focus_ring)
                    .h(px(44.))
                    .px(px(10.))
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
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .hover(|s| s.bg(content(0.07)).text_color(content(0.95)))
                    .child(provider_icon(&icon_id, 15.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.5))
                                    .line_height(px(15.))
                                    .text_color(if selected { content(1.) } else { content(0.75) })
                                    .child(engine.name.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(10.5))
                                    .line_height(px(14.))
                                    .text_color(content(0.42))
                                    .child(detail),
                            ),
                    )
                    .when(free, |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .rounded_full()
                                .px(px(7.))
                                .py(px(2.))
                                .text_size(px(10.))
                                .line_height(px(13.))
                                .text_color(status_ok())
                                .bg(status_ok().opacity(0.12))
                                .child("Free tier"),
                        )
                    })
                    .on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.select_provider(click_id.clone(), cx)
                        }),
                    )
                    .into_any_element(),
            );
        }
        if !rows.is_empty() {
            section = section.children(rows);
        } else {
            section = section.child(
                div()
                    .text_size(px(11.5))
                    .line_height(px(17.))
                    .text_color(content(0.48))
                    .child("No custom engines yet. Set up a free API tier below for an OpenAI-compatible endpoint, or add an ACP agent in Provider settings."),
            );
        }
        let unconfigured: Vec<LocalServer> = self
            .local_servers
            .iter()
            .filter(|server| {
                !self
                    .engines
                    .iter()
                    .any(|engine| engine.base_url.as_deref() == Some(server.base_url.as_str()))
            })
            .cloned()
            .collect();
        if self.local_scanning && self.local_servers.is_empty() {
            section = section.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(11.))
                    .line_height(px(15.))
                    .text_color(content(0.45))
                    .child(icon("loader", 12.).text_color(content(0.45)))
                    .child("Looking for local free models…"),
            );
        }
        for server in unconfigured {
            let row_id = format!("onboarding-local-{}", server.id);
            let button_id = SharedString::from(format!("onboarding-local-use-{}", server.id));
            let debug_button = format!("onboarding-local-use-{}", server.id);
            let models = if server.models.is_empty() {
                "no models listed".to_owned()
            } else {
                server
                    .models
                    .iter()
                    .take(4)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let server_click = server.clone();
            section = section.child(
                div()
                    .debug_selector(move || row_id.clone())
                    .min_h(px(40.))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(content(0.08))
                    .bg(content(0.025))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon("terminal", 15.).text_color(content(0.55)))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.5))
                                    .line_height(px(15.))
                                    .text_color(content(0.78))
                                    .child(format!("{} · local free tier", server.name)),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(10.5))
                                    .line_height(px(14.))
                                    .text_color(content(0.42))
                                    .child(format!("{} · {models}", server.base_url)),
                            ),
                    )
                    .child(
                        action_button(
                            button_id,
                            "Use",
                            false,
                            cx.listener(move |this, _, _, cx| {
                                this.add_local_free_engine(server_click.clone(), cx)
                            }),
                        )
                        .debug_selector(move || debug_button.clone()),
                    ),
            );
        }
        section = section.child(self.free_api_form(cx));
        section.into_any_element()
    }

    fn custom_engine_panel(&self, engine: &Engine) -> AnyElement {
        let detail = match engine.kind {
            EngineType::Acp => format!(
                "ACP agent · {} {}",
                engine.command.clone().unwrap_or_default(),
                engine.args.join(" ")
            )
            .trim()
            .to_owned(),
            EngineType::OpenAi => format!(
                "{} · {}",
                engine.model.clone().unwrap_or_default(),
                engine.base_url.clone().unwrap_or_default()
            ),
        };
        let free = engine.kind == EngineType::OpenAi && engine.api_key_ref.is_none();
        let mut facts = Vec::new();
        if free {
            facts.push("No API key · free tier".to_owned());
        } else if engine.api_key_ref.is_some() {
            facts.push("API key from Vault".to_owned());
        }
        if !engine.headers.is_empty() {
            let names: Vec<_> = engine.headers.keys().cloned().collect();
            facts.push(format!(
                "{} custom header{}: {}",
                names.len(),
                if names.len() == 1 { "" } else { "s" },
                names.join(", ")
            ));
        }
        facts.push("No paid CLI required".to_owned());
        div()
            .debug_selector(|| "onboarding-custom-engine-panel".into())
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
                    .gap(px(8.))
                    .child(provider_icon(&engine.harness(), 14.).text_color(content(0.6)))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_size(px(11.5))
                            .line_height(px(16.))
                            .text_color(content(0.78))
                            .child(format!("{} · ready", engine.name)),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .line_height(px(15.))
                    .text_color(content(0.5))
                    .child(detail),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .line_height(px(15.))
                    .text_color(content(0.42))
                    .child(facts.join(" · ")),
            )
            .into_any_element()
    }

    fn provider_step(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let selected_provider = self.provider.clone();
        let providers: Vec<AnyElement> =
            Kind::ALL
                .into_iter()
                .map(|kind| {
                    let selected = selected_provider == kind.id();
                    let provider_id = kind.id().to_owned();
                    let click_id = provider_id.clone();
                    let debug_id = provider_id.clone();
                    div()
                        .id(SharedString::from(format!(
                            "onboarding-provider-{}",
                            provider_id
                        )))
                        .debug_selector(move || format!("onboarding-provider-{debug_id}"))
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
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_provider(click_id.clone(), cx)
                        }))
                        .into_any_element()
                })
                .collect();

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
        let custom_selected = engine_by_harness(&self.engines, &self.provider).is_some();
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
                    .child(if custom_selected {
                        "No models listed yet. Use Load models to query the engine, or set its default model in Provider settings."
                    } else {
                        "No cached models yet. Load the catalog from the installed CLI, or set a default model in Provider settings."
                    })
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

        let selected_panel = if let Some(kind) = Kind::parse(&self.provider) {
            self.runtime_panel(kind, cx)
        } else if let Some(engine) = engine_by_harness(&self.engines, &self.provider).cloned() {
            self.custom_engine_panel(&engine)
        } else {
            div().into_any_element()
        };
        let free_section = self.free_engines_section(cx);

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
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .children(crate::primitives::grid_rows(providers, 3, px(6.))),
            )
            .child(free_section)
            .child(selected_panel)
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
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(8.))
                            .child(
                                action_button(
                                    "onboarding-describe-bot",
                                    "Describe your Bot",
                                    false,
                                    cx.listener(|_, _, _, cx| cx.emit(Event::DescribeBot)),
                                )
                                .debug_selector(|| "onboarding-describe-bot".into()),
                            )
                            .child(
                                action_button(
                                    "onboarding-team-packs",
                                    "Team packs",
                                    false,
                                    cx.listener(|_, _, _, cx| cx.emit(Event::TeamPacks)),
                                )
                                .debug_selector(|| "onboarding-team-packs".into()),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .text_size(px(11.))
                                    .line_height(px(16.))
                                    .text_color(content(0.42))
                                    .child(
                                        "Describe it in your words, or start from a ready-made crew with its own room.",
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }
}

impl MalibuHost for Onboarding {
    fn malibu_ui(&self) -> &MalibuUi {
        &self.malibu
    }
    fn malibu_ui_mut(&mut self) -> &mut MalibuUi {
        &mut self.malibu
    }
    fn malibu_apply_model(&mut self, model_id: String, cx: &mut Context<Self>) {
        self.apply_malibu_model(model_id, cx);
    }
    fn malibu_cleared(&mut self, cx: &mut Context<Self>) {
        let malibu_default = self
            .preferences
            .default_models
            .get(Kind::Pi.id())
            .is_some_and(|model| model.starts_with("malibu/"));
        if malibu_default {
            self.preferences.default_models.remove(Kind::Pi.id());
        }
        cx.emit(Event::MalibuDisconnected);
        if self.provider == Kind::Pi.id()
            && self
                .model
                .as_deref()
                .is_some_and(|model| model.starts_with("malibu/"))
        {
            self.select_provider(Kind::Codex.id().to_owned(), cx);
        }
    }
    fn malibu_install_harness(&mut self, cx: &mut Context<Self>) {
        if provider::resolve(Kind::Pi).is_some() {
            return;
        }
        if self
            .runtime_phases
            .get(&Kind::Pi)
            .is_some_and(RuntimePhase::busy)
        {
            return;
        }
        if let Some(entry) = cli_runtimes::entry(Kind::Pi) {
            self.install_runtime(Kind::Pi, entry, cx);
        }
    }
    fn malibu_harness(&self) -> HarnessInfo {
        let status = self.runtimes.get(&Kind::Pi);
        let status_known = status.is_some();
        let status_installed = status
            .and_then(|status| status.resolved.path.as_ref())
            .is_some();
        let managed_version = status.and_then(|status| match &status.resolved.source {
            RuntimeSource::Managed { version } => Some(version.clone()),
            _ => None,
        });
        let phase = self.runtime_phases.get(&Kind::Pi).cloned();
        HarnessInfo::new(status_known, status_installed, managed_version, phase)
    }
}

fn model_options(
    preferences: &Preferences,
    provider: &str,
    engines: &[Engine],
    cwd: &str,
    limit: usize,
    cx: &gpui::App,
) -> Vec<ModelOption> {
    let kind = Kind::parse(provider);
    let account = kind
        .map(|kind| selected_account(kind, cwd, cx))
        .unwrap_or_default();
    let mut options = Vec::new();
    let mut push = |id: String, name: Option<String>| {
        if id.trim().is_empty() || options.iter().any(|option: &ModelOption| option.id == id) {
            return;
        }
        let name = name
            .or_else(|| kind.and_then(|kind| catalog::cached_name(kind, &id)))
            .unwrap_or_else(|| id.clone());
        options.push(ModelOption { id, name });
    };
    if let Some(default) = preferences.default_models.get(provider) {
        push(default.clone(), None);
    }
    if let Some(engine) = engine_by_harness(engines, provider)
        && engine.kind == EngineType::OpenAi
        && let Some(model) = &engine.model
    {
        push(model.clone(), None);
    }
    for choice in preferences
        .recent_models
        .iter()
        .chain(preferences.favorite_models.iter())
    {
        if choice.provider == provider
            && let Some(model) = &choice.model
        {
            push(model.clone(), None);
        }
    }
    if let Some(kind) = kind
        && let Some(cached) = catalog::cached_models_for(kind, &account)
    {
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
            Step::Account => self.account_step(window, cx),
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
                            .child("Four short steps to get your workspace ready. This guide only appears once."),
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
                    .child(format!("Step {} of 4 · {}", step_index + 1, step.label())),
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
                    .when(step != Step::Account, |d| {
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
