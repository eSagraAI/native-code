use crate::{
    input::Input,
    provider_runtimes::{InstallMessage, RuntimePhase},
    settings::{
        ModelChoice, Section, SettingsView,
        widgets::{
            accent, note, primary_button, secondary_button, secondary_button_with_leading,
            secondary_icon_button, status_badge,
        },
    },
    theme::*,
};
use gpui::{AnyElement, Context, Div, Entity, FontWeight, SharedString, div, prelude::*, px};
use native_code_core::{
    engines::{self, Engine, EngineType, LOCAL_PROBE_TIMEOUT, LocalServer},
    provider::{Kind, RuntimeSource},
    runtimes::{self as cli_runtimes, Entry},
};
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EngineTest {
    Testing,
    Ok(String),
    Error(String),
}

#[derive(Debug, Clone, Default)]
pub(crate) struct EngineForm {
    pub original: Option<String>,
    pub id: String,
    pub name: String,
    pub kind: EngineType,
    pub command: String,
    pub args: String,
    pub env: String,
    pub base_url: String,
    pub model: String,
    pub api_key_ref: String,
}

fn quote_arg(arg: &str) -> String {
    if arg.is_empty()
        || arg.chars().any(char::is_whitespace)
        || arg.contains('"')
        || arg.contains('\'')
    {
        format!("\"{}\"", arg.replace('"', "\\\""))
    } else {
        arg.to_owned()
    }
}

impl EngineForm {
    fn from_engine(engine: &Engine) -> Self {
        Self {
            original: Some(engine.id.clone()),
            id: engine.id.clone(),
            name: engine.name.clone(),
            kind: engine.kind,
            command: engine.command.clone().unwrap_or_default(),
            args: engine
                .args
                .iter()
                .map(|arg| quote_arg(arg))
                .collect::<Vec<_>>()
                .join(" "),
            env: engine
                .env
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect::<Vec<_>>()
                .join("; "),
            base_url: engine.base_url.clone().unwrap_or_default(),
            model: engine.model.clone().unwrap_or_default(),
            api_key_ref: engine.api_key_ref.clone().unwrap_or_default(),
        }
    }

    fn to_engine(&self) -> Result<Engine, String> {
        let optional = |value: &str| {
            let value = value.trim();
            (!value.is_empty()).then(|| value.to_owned())
        };
        let args = if self.kind == EngineType::Acp {
            engines::split_args(&self.args)?
        } else {
            Vec::new()
        };
        let env = if self.kind == EngineType::Acp {
            let mut map = BTreeMap::new();
            for entry in self.env.split(';') {
                let entry = entry.trim();
                if entry.is_empty() {
                    continue;
                }
                let (key, value) = entry
                    .split_once('=')
                    .ok_or("Environment entries must be KEY=value pairs separated by ';'.")?;
                map.insert(key.trim().to_owned(), value.trim().to_owned());
            }
            map
        } else {
            BTreeMap::new()
        };
        let engine = Engine {
            id: self.id.trim().to_owned(),
            name: self.name.trim().to_owned(),
            kind: self.kind,
            command: (self.kind == EngineType::Acp)
                .then(|| optional(&self.command))
                .flatten(),
            args,
            env,
            base_url: (self.kind == EngineType::OpenAi)
                .then(|| optional(&self.base_url))
                .flatten(),
            model: (self.kind == EngineType::OpenAi)
                .then(|| optional(&self.model))
                .flatten(),
            api_key_ref: (self.kind == EngineType::OpenAi)
                .then(|| optional(&self.api_key_ref))
                .flatten(),
        };
        engine.validate()?;
        Ok(engine)
    }
}

#[derive(Debug, Default)]
pub(crate) struct CustomEnginesState {
    pub loaded: bool,
    pub load_error: Option<String>,
    pub engines: Vec<Engine>,
    pub form: Option<EngineForm>,
    pub form_error: Option<String>,
    pub tests: HashMap<String, EngineTest>,
    pub confirm_remove: Option<String>,
    pub detecting: bool,
    pub scan_done: bool,
    pub local: Vec<LocalServer>,
}

fn engine_field_spec(key: &str) -> (&'static str, &'static str) {
    match key {
        "engine-id" => ("Engine id (slug)", "e.g. vibe-local"),
        "engine-name" => ("Display name", "e.g. Vibe local"),
        "engine-command" => (
            "Command",
            "e.g. vibe-acp, or an absolute path to the executable",
        ),
        "engine-args" => ("Arguments", "Space-separated; quote arguments with spaces"),
        "engine-env" => (
            "Environment",
            "KEY=value; KEY2=value2 (secrets: vault:<entry>)",
        ),
        "engine-base-url" => ("Base URL", "http://127.0.0.1:11434/v1"),
        "engine-model" => ("Model", "e.g. qwen2.5-coder"),
        "engine-api-key" => ("API key (Vault reference)", "vault:<entry>"),
        _ => ("Value", "Value"),
    }
}

impl SettingsView {
    fn engine_root(&self) -> Result<std::path::PathBuf, String> {
        self.ctx
            .data_dir
            .clone()
            .ok_or_else(|| "The settings data folder is unavailable on this machine.".to_string())
    }

    fn engine_input(&mut self, key: &'static str, cx: &mut Context<Self>) -> Entity<Input> {
        if let Some(input) = self.fields.get(key) {
            return input.clone();
        }
        let (label, placeholder) = engine_field_spec(key);
        let input = cx.new(|cx| {
            let mut input = Input::field(label, placeholder, content(0.35), cx);
            input.set_font_size(12.);
            input
        });
        self.fields.insert(key.to_owned(), input.clone());
        input
    }

    fn engine_field(
        &mut self,
        key: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let input = self.engine_input(key, cx);
        div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .text_size(px(12.))
            .text_color(content(0.65))
            .child(label)
            .child(
                div()
                    .min_h(px(34.))
                    .rounded_lg()
                    .border_1()
                    .border_color(content(0.12))
                    .bg(content(0.03))
                    .px_3()
                    .flex()
                    .items_center()
                    .child(input),
            )
    }

    fn engine_set_field(&mut self, key: &'static str, value: &str, cx: &mut Context<Self>) {
        let input = self.engine_input(key, cx);
        input.update(cx, |input, cx| input.set_text(value.to_owned(), cx));
    }

    fn engine_text(&mut self, key: &'static str, cx: &mut Context<Self>) -> String {
        let input = self.engine_input(key, cx);
        input.read(cx).content.to_string()
    }

    fn seed_engine_fields(&mut self, form: &EngineForm, cx: &mut Context<Self>) {
        let values = [
            ("engine-id", form.id.clone()),
            ("engine-name", form.name.clone()),
            ("engine-command", form.command.clone()),
            ("engine-args", form.args.clone()),
            ("engine-env", form.env.clone()),
            ("engine-base-url", form.base_url.clone()),
            ("engine-model", form.model.clone()),
            ("engine-api-key", form.api_key_ref.clone()),
        ];
        for (key, value) in values {
            self.engine_set_field(key, &value, cx);
        }
    }

    fn current_engine_form(&mut self, cx: &mut Context<Self>) -> EngineForm {
        let mut form = self.engines.form.clone().unwrap_or_default();
        form.id = self.engine_text("engine-id", cx).trim().to_owned();
        form.name = self.engine_text("engine-name", cx).trim().to_owned();
        form.command = self.engine_text("engine-command", cx).trim().to_owned();
        form.args = self.engine_text("engine-args", cx).trim().to_owned();
        form.env = self.engine_text("engine-env", cx).trim().to_owned();
        form.base_url = self.engine_text("engine-base-url", cx).trim().to_owned();
        form.model = self.engine_text("engine-model", cx).trim().to_owned();
        form.api_key_ref = self.engine_text("engine-api-key", cx).trim().to_owned();
        form
    }

    pub(crate) fn leave_engines(&mut self, cx: &mut Context<Self>) {
        self.engines = CustomEnginesState::default();
        let keys: Vec<String> = self
            .fields
            .keys()
            .filter(|key| key.starts_with("engine-"))
            .cloned()
            .collect();
        for key in keys {
            if let Some(input) = self.fields.get(&key) {
                input.update(cx, |input, cx| input.set_text(String::new(), cx));
            }
        }
    }

    pub(crate) fn watch_engines(&mut self, cx: &mut Context<Self>) {
        if self.section != Section::Providers {
            return;
        }
        if !self.engines.loaded {
            self.engines.loaded = true;
            self.engines.load_error = None;
            match self.engine_root().and_then(|root| engines::load_at(&root)) {
                Ok(list) => self.engines.engines = list,
                Err(error) => self.engines.load_error = Some(error),
            }
        }
        if !cfg!(test) && !self.engines.scan_done && !self.engines.detecting {
            self.scan_local_engines(cx);
        }
        cx.notify();
    }

    fn scan_local_engines(&mut self, cx: &mut Context<Self>) {
        if self.engines.detecting {
            return;
        }
        self.engines.detecting = true;
        self.engines.scan_done = true;
        self.engines.local.clear();
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { engines::detect_local(LOCAL_PROBE_TIMEOUT) });
        cx.spawn(async move |this, cx| {
            let found = work.await;
            let _ = this.update(cx, |this, cx| {
                this.engines.local = found;
                this.engines.detecting = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn open_engine_form(&mut self, form: EngineForm, cx: &mut Context<Self>) {
        self.engines.form_error = None;
        self.seed_engine_fields(&form, cx);
        self.engines.form = Some(form);
        self.engines.confirm_remove = None;
        cx.notify();
    }

    fn open_add_engine_form(&mut self, cx: &mut Context<Self>) {
        self.open_engine_form(EngineForm::default(), cx);
    }

    fn open_edit_engine_form(&mut self, engine: &Engine, cx: &mut Context<Self>) {
        self.open_engine_form(EngineForm::from_engine(engine), cx);
    }

    fn close_engine_form(&mut self, cx: &mut Context<Self>) {
        self.engines.form = None;
        self.engines.form_error = None;
        self.engines.tests.remove("__form__");
        cx.notify();
    }

    fn save_engine_form(&mut self, cx: &mut Context<Self>) {
        let form = self.current_engine_form(cx);
        let engine = match form.to_engine() {
            Ok(engine) => engine,
            Err(error) => {
                self.engines.form_error = Some(error);
                cx.notify();
                return;
            }
        };
        let root = match self.engine_root() {
            Ok(root) => root,
            Err(error) => {
                self.engines.form_error = Some(error);
                cx.notify();
                return;
            }
        };
        let mut list = match engines::load_at(&root) {
            Ok(list) => list,
            Err(error) => {
                self.engines.form_error = Some(error);
                cx.notify();
                return;
            }
        };
        if let Some(original) = form.original.as_deref() {
            if let Some(index) = list.iter().position(|entry| entry.id == original) {
                if engine.id != original
                    && list
                        .iter()
                        .enumerate()
                        .any(|(other, entry)| other != index && entry.id == engine.id)
                {
                    self.engines.form_error = Some(format!(
                        "An engine with id \"{}\" already exists.",
                        engine.id
                    ));
                    cx.notify();
                    return;
                }
                list[index] = engine.clone();
            } else {
                if list.iter().any(|entry| entry.id == engine.id) {
                    self.engines.form_error = Some(format!(
                        "An engine with id \"{}\" already exists.",
                        engine.id
                    ));
                    cx.notify();
                    return;
                }
                list.push(engine.clone());
            }
        } else {
            if list.iter().any(|entry| entry.id == engine.id) {
                self.engines.form_error = Some(format!(
                    "An engine with id \"{}\" already exists.",
                    engine.id
                ));
                cx.notify();
                return;
            }
            list.push(engine.clone());
        }
        if let Err(error) = engines::save_at(&root, &list) {
            self.engines.form_error = Some(error);
            cx.notify();
            return;
        }
        if let Some(original) = form.original.as_deref() {
            self.engines.tests.remove(original);
        }
        self.engines.tests.remove(&engine.id);
        self.engines.tests.remove("__form__");
        self.engines.engines = list;
        self.engines.form = None;
        self.engines.form_error = None;
        self.engines.load_error = None;
        cx.notify();
    }

    fn start_engine_test(&mut self, key: String, engine: Engine, cx: &mut Context<Self>) {
        self.engines.tests.insert(key.clone(), EngineTest::Testing);
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { engine.test_connection() });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.engines.tests.insert(
                    key.clone(),
                    match result {
                        Ok(message) => EngineTest::Ok(message),
                        Err(error) => EngineTest::Error(error),
                    },
                );
                cx.notify();
            });
        })
        .detach();
    }

    fn test_saved_engine(&mut self, slug: String, cx: &mut Context<Self>) {
        let Some(engine) = self
            .engines
            .engines
            .iter()
            .find(|engine| engine.id == slug)
            .cloned()
        else {
            return;
        };
        self.start_engine_test(engine.id.clone(), engine, cx);
    }

    fn test_engine_form(&mut self, cx: &mut Context<Self>) {
        let form = self.current_engine_form(cx);
        match form.to_engine() {
            Ok(engine) => {
                self.engines.form = Some(form);
                self.engines.form_error = None;
                self.start_engine_test("__form__".into(), engine, cx);
            }
            Err(error) => {
                self.engines.form = Some(form);
                self.engines.form_error = Some(error);
                cx.notify();
            }
        }
    }

    fn remove_engine(&mut self, slug: String, cx: &mut Context<Self>) {
        let Ok(root) = self.engine_root() else {
            return;
        };
        let mut list = match engines::load_at(&root) {
            Ok(list) => list,
            Err(error) => {
                self.engines.load_error = Some(error);
                cx.notify();
                return;
            }
        };
        list.retain(|entry| entry.id != slug);
        match engines::save_at(&root, &list) {
            Ok(()) => {
                self.engines.engines = list;
                self.engines.tests.remove(&slug);
                self.engines.confirm_remove = None;
                if self
                    .engines
                    .form
                    .as_ref()
                    .and_then(|form| form.original.as_deref())
                    == Some(slug.as_str())
                {
                    self.engines.form = None;
                    self.engines.form_error = None;
                }
            }
            Err(error) => self.engines.load_error = Some(error),
        }
        cx.notify();
    }

    fn add_local_engine(&mut self, server: LocalServer, cx: &mut Context<Self>) {
        let Ok(root) = self.engine_root() else {
            return;
        };
        let mut list = match engines::load_at(&root) {
            Ok(list) => list,
            Err(error) => {
                self.engines.load_error = Some(error);
                cx.notify();
                return;
            }
        };
        let slug = engines::unique_slug(&server.id, &list);
        let Some(model) = server.models.first().cloned() else {
            let form = EngineForm {
                original: None,
                id: slug,
                name: server.name,
                kind: EngineType::OpenAi,
                base_url: server.base_url,
                ..Default::default()
            };
            self.open_engine_form(form, cx);
            return;
        };
        let engine = Engine {
            id: slug,
            name: server.name,
            kind: EngineType::OpenAi,
            command: None,
            args: Vec::new(),
            env: BTreeMap::new(),
            base_url: Some(server.base_url.clone()),
            model: Some(model),
            api_key_ref: None,
        };
        if let Err(error) = engine.validate() {
            self.engines.load_error = Some(error);
            cx.notify();
            return;
        }
        if !list.iter().any(|entry| entry.base_url == engine.base_url) {
            list.push(engine);
        }
        match engines::save_at(&root, &list) {
            Ok(()) => {
                self.engines.engines = list;
                self.engines.load_error = None;
                self.engines
                    .local
                    .retain(|local| local.base_url != server.base_url);
            }
            Err(error) => self.engines.load_error = Some(error),
        }
        cx.notify();
    }

    fn custom_engines_section(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut cards: Vec<AnyElement> = Vec::new();
        if let Some(error) = self.engines.load_error.clone() {
            cards.push(
                div()
                    .rounded_xl()
                    .border_1()
                    .border_color(content(0.12))
                    .bg(content(0.03))
                    .p(px(11.))
                    .text_size(px(12.))
                    .text_color(status_fail())
                    .child(error)
                    .into_any_element(),
            );
        }
        if self.engines.engines.is_empty() && self.engines.load_error.is_none() {
            cards.push(
                div()
                    .rounded_xl()
                    .border_1()
                    .border_color(content(0.1))
                    .bg(content(0.03))
                    .child(note("No custom engines yet. Add an ACP server or an OpenAI-compatible endpoint; API keys stay in Vault."))
                    .into_any_element(),
            );
        }
        let engine_list = self.engines.engines.clone();
        for engine in engine_list {
            let slug = engine.id.clone();
            let harness = engine.harness();
            let detail = match engine.kind {
                EngineType::Acp => {
                    let command = engine.command.clone().unwrap_or_default();
                    let args = if engine.args.is_empty() {
                        String::new()
                    } else {
                        format!(" {}", engine.args.join(" "))
                    };
                    format!("{command}{args}")
                }
                EngineType::OpenAi => format!(
                    "{} · {}",
                    engine.base_url.clone().unwrap_or_default(),
                    engine.model.clone().unwrap_or_default()
                ),
            };
            let testing = matches!(self.engines.tests.get(&slug), Some(EngineTest::Testing));
            let test_state = self.engines.tests.get(&slug).cloned();
            let test_badge = match &test_state {
                Some(EngineTest::Testing) => Some(status_badge("Testing…", content(0.55), false)),
                Some(EngineTest::Ok(message)) => {
                    Some(status_badge(message.clone(), status_ok(), true))
                }
                Some(EngineTest::Error(_)) => {
                    Some(status_badge("Connection failed", status_fail(), true))
                }
                None => None,
            };
            let confirming = self.engines.confirm_remove.as_deref() == Some(slug.as_str());
            let mut controls: Vec<AnyElement> = Vec::new();
            let test_id = SharedString::from(format!("engine-test-{slug}"));
            controls.push(
                secondary_button(
                    test_id,
                    if testing { "Testing…" } else { "Test" },
                    false,
                    testing,
                )
                .when(!testing, |d| {
                    let slug = slug.clone();
                    d.on_click(
                        cx.listener(move |this, _, _, cx| this.test_saved_engine(slug.clone(), cx)),
                    )
                })
                .into_any_element(),
            );
            let edit_slug = slug.clone();
            controls.push(
                secondary_button(
                    SharedString::from(format!("engine-edit-{slug}")),
                    "Edit",
                    false,
                    false,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(engine) = this
                        .engines
                        .engines
                        .iter()
                        .find(|engine| engine.id == edit_slug)
                        .cloned()
                    {
                        this.open_edit_engine_form(&engine, cx);
                    }
                }))
                .into_any_element(),
            );
            if confirming {
                let confirm_slug = slug.clone();
                controls.push(
                    secondary_button(
                        SharedString::from(format!("engine-remove-confirm-{slug}")),
                        "Confirm remove",
                        true,
                        false,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.remove_engine(confirm_slug.clone(), cx)
                    }))
                    .into_any_element(),
                );
                controls.push(
                    secondary_button(
                        SharedString::from(format!("engine-remove-cancel-{slug}")),
                        "Cancel",
                        false,
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.engines.confirm_remove = None;
                        cx.notify();
                    }))
                    .into_any_element(),
                );
            } else {
                let remove_slug = slug.clone();
                controls.push(
                    secondary_button(
                        SharedString::from(format!("engine-remove-{slug}")),
                        "Remove",
                        true,
                        false,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.engines.confirm_remove = Some(remove_slug.clone());
                        cx.notify();
                    }))
                    .into_any_element(),
                );
            }
            let header = div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .size(px(34.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(9.))
                        .border_1()
                        .border_color(content(0.12))
                        .bg(content(0.05))
                        .child(provider_icon(&harness, 18.)),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .line_height(px(19.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(content(1.))
                                        .child(engine.name.clone()),
                                )
                                .child(status_badge(engine.kind.label(), content(0.55), false))
                                .child(status_badge(harness.clone(), content(0.45), false))
                                .when_some(test_badge, |d, badge| d.child(badge)),
                        )
                        .child(
                            div()
                                .mt_1()
                                .text_size(px(12.))
                                .line_height(px(19.))
                                .text_color(content(0.45))
                                .child(detail),
                        ),
                );
            let card_slug = slug.clone();
            let card_probe = move || format!("custom-engine-{card_slug}");
            if let Some(EngineTest::Error(error)) = &test_state {
                cards.push(
                    div()
                        .debug_selector(card_probe.clone())
                        .rounded_xl()
                        .border_1()
                        .border_color(content(0.1))
                        .bg(content(0.03))
                        .flex()
                        .flex_col()
                        .gap_3()
                        .px_4()
                        .py(px(11.))
                        .child(header)
                        .child(
                            div()
                                .text_size(px(11.5))
                                .line_height(px(17.))
                                .text_color(status_fail())
                                .child(error.clone()),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .children(controls),
                        )
                        .into_any_element(),
                );
            } else {
                cards.push(
                    div()
                        .debug_selector(card_probe)
                        .rounded_xl()
                        .border_1()
                        .border_color(content(0.1))
                        .bg(content(0.03))
                        .flex()
                        .flex_col()
                        .gap_3()
                        .px_4()
                        .py(px(11.))
                        .child(header)
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .children(controls),
                        )
                        .into_any_element(),
                );
            }
        }

        // Local detection: only shown while/after scanning; never blocks startup.
        if self.engines.detecting {
            cards.push(
                div()
                    .rounded_xl()
                    .border_1()
                    .border_color(content(0.1))
                    .bg(content(0.03))
                    .child(note(
                        "Scanning local ports 127.0.0.1:11434 and 127.0.0.1:1234…",
                    ))
                    .into_any_element(),
            );
        } else if !self.engines.local.is_empty() {
            let local = self.engines.local.clone();
            cards.push(
                div()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(content(0.55))
                    .pt_1()
                    .child("Local servers detected")
                    .into_any_element(),
            );
            for server in local {
                let already = self
                    .engines
                    .engines
                    .iter()
                    .any(|engine| engine.base_url.as_deref() == Some(server.base_url.as_str()));
                let models = if server.models.is_empty() {
                    "No models advertised".to_owned()
                } else {
                    server
                        .models
                        .iter()
                        .take(4)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                let label = if already {
                    "Added"
                } else if server.models.is_empty() {
                    "Configure"
                } else {
                    "Add local engine"
                };
                let id = SharedString::from(format!("local-engine-add-{}", server.id));
                let server_for_click = server.clone();
                cards.push(
                    div()
                        .rounded_xl()
                        .border_1()
                        .border_color(content(0.1))
                        .bg(content(0.03))
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_4()
                        .py(px(11.))
                        .child(
                            div()
                                .size(px(34.))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(9.))
                                .border_1()
                                .border_color(content(0.12))
                                .bg(content(0.05))
                                .child(icon("terminal", 18.)),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(content(1.))
                                        .child(server.name.clone()),
                                )
                                .child(
                                    div()
                                        .mt_1()
                                        .text_size(px(11.5))
                                        .text_color(content(0.45))
                                        .child(format!("{} · {}", server.base_url, models)),
                                ),
                        )
                        .child(
                            secondary_button(id, label, false, already).when(!already, |d| {
                                d.on_click(cx.listener(move |this, _, _, cx| {
                                    this.add_local_engine(server_for_click.clone(), cx)
                                }))
                            }),
                        )
                        .into_any_element(),
                );
            }
        } else if self.engines.scan_done {
            cards.push(
                div()
                    .rounded_xl()
                    .border_1()
                    .border_color(content(0.1))
                    .bg(content(0.03))
                    .child(note("No local servers detected on 127.0.0.1:11434 (Ollama) or 127.0.0.1:1234 (LM Studio)."))
                    .into_any_element(),
            );
        }

        // Add/Edit form.
        if let Some(form) = self.engines.form.clone() {
            let editing = form.original.is_some();
            let mut fields: Vec<AnyElement> = Vec::new();
            let kind_segmented = self.segmented(
                "engine-kind",
                "Engine type",
                form.kind.id(),
                &[("acp", "ACP"), ("openai", "OpenAI-compatible")],
                cx,
                |this, value, cx| {
                    if let Some(form) = &mut this.engines.form {
                        form.kind = if value == "openai" {
                            EngineType::OpenAi
                        } else {
                            EngineType::Acp
                        };
                        this.engines.form_error = None;
                        this.engines.tests.remove("__form__");
                    }
                    cx.notify();
                },
            );
            fields.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .text_size(px(12.))
                    .text_color(content(0.65))
                    .child("Engine type")
                    .child(kind_segmented)
                    .into_any_element(),
            );
            fields.push(
                self.engine_field("engine-id", "Engine id (slug)", cx)
                    .into_any_element(),
            );
            fields.push(
                self.engine_field("engine-name", "Display name", cx)
                    .into_any_element(),
            );
            if form.kind == EngineType::Acp {
                fields.push(
                    self.engine_field("engine-command", "Command", cx)
                        .into_any_element(),
                );
                fields.push(
                    self.engine_field("engine-args", "Arguments", cx)
                        .into_any_element(),
                );
                fields.push(
                    self.engine_field("engine-env", "Environment", cx)
                        .into_any_element(),
                );
            } else {
                fields.push(
                    self.engine_field("engine-base-url", "Base URL", cx)
                        .into_any_element(),
                );
                fields.push(
                    self.engine_field("engine-model", "Model", cx)
                        .into_any_element(),
                );
                fields.push(
                    self.engine_field("engine-api-key", "API key (Vault reference)", cx)
                        .into_any_element(),
                );
            }
            let form_test = self.engines.tests.get("__form__").cloned();
            let testing = matches!(form_test, Some(EngineTest::Testing));
            let mut form_controls: Vec<AnyElement> = Vec::new();
            form_controls.push(
                primary_button("engine-save", "Save", false)
                    .on_click(cx.listener(|this, _, _, cx| this.save_engine_form(cx)))
                    .into_any_element(),
            );
            form_controls.push(
                secondary_button(
                    "engine-form-test",
                    if testing {
                        "Testing…"
                    } else {
                        "Test connection"
                    },
                    false,
                    testing,
                )
                .when(!testing, |d| {
                    d.on_click(cx.listener(|this, _, _, cx| this.test_engine_form(cx)))
                })
                .into_any_element(),
            );
            form_controls.push(
                secondary_button("engine-cancel", "Cancel", false, false)
                    .on_click(cx.listener(|this, _, _, cx| this.close_engine_form(cx)))
                    .into_any_element(),
            );
            let mut form_card = div()
                .rounded_xl()
                .border_1()
                .border_color(accent(0.35))
                .bg(content(0.04))
                .flex()
                .flex_col()
                .gap_3()
                .p(px(14.))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(content(1.))
                        .child(if editing {
                            "Edit custom engine"
                        } else {
                            "Add custom engine"
                        }),
                )
                .child(div().flex().flex_col().gap(px(10.)).children(fields));
            if let Some(error) = self.engines.form_error.clone() {
                form_card = form_card.child(
                    div()
                        .text_size(px(11.5))
                        .line_height(px(17.))
                        .text_color(status_fail())
                        .child(error),
                );
            }
            if let Some(EngineTest::Ok(message)) = &form_test {
                form_card = form_card.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(status_ok())
                        .child(message.clone()),
                );
            }
            if let Some(EngineTest::Error(error)) = &form_test {
                form_card = form_card.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(status_fail())
                        .child(error.clone()),
                );
            }
            form_card = form_card.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .children(form_controls),
            );
            cards.push(form_card.into_any_element());
        }

        let mut header_actions: Vec<AnyElement> = Vec::new();
        header_actions.push(
            secondary_button(
                "engine-scan-local",
                if self.engines.detecting {
                    "Scanning…"
                } else {
                    "Scan local"
                },
                false,
                self.engines.detecting,
            )
            .when(!self.engines.detecting, |d| {
                d.on_click(cx.listener(|this, _, _, cx| this.scan_local_engines(cx)))
            })
            .into_any_element(),
        );
        header_actions.push(
            primary_button("engine-add", "Add engine", false)
                .on_click(cx.listener(|this, _, _, cx| this.open_add_engine_form(cx)))
                .into_any_element(),
        );
        div()
            .relative()
            .pt_6()
            .debug_selector(|| "custom-engines-section".into())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .pb(px(7.))
                    .px(px(2.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .line_height(px(16.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(content(0.55))
                                    .child("Custom engines"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .line_height(px(16.))
                                    .text_color(content(0.4))
                                    .child("ACP servers and OpenAI-compatible endpoints from engines.json. API keys and secret environment values must be vault:<entry> references."),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_2()
                            .children(header_actions),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .children(cards),
            )
            .into_any_element()
    }
}
impl SettingsView {
    fn runtime_root_data_dir(&self) -> Option<std::path::PathBuf> {
        self.runtime_data_dir
            .clone()
            .or_else(|| self.ctx.data_dir.clone())
    }

    pub(crate) fn check_runtime_updates(&mut self, force: bool, cx: &mut Context<Self>) {
        if self.runtime_checking {
            return;
        }
        let Some(data_dir) = self.runtime_root_data_dir() else {
            return;
        };
        self.runtime_checking = true;
        crate::provider_runtimes::check_in_background(cx, data_dir, force, |this, cx, cache| {
            this.runtime_checking = false;
            this.discovery.updates = cache;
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
        let Some(data_dir) = self.runtime_root_data_dir() else {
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
        crate::provider_runtimes::install_in_background(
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
                            version: installed.version,
                        },
                    );
                    this.refresh(cx);
                    cx.emit(crate::settings::SettingsEvent::RuntimeInstalled(kind));
                }
                InstallMessage::Done(Err(error)) => {
                    this.runtime_phases
                        .insert(kind, RuntimePhase::Failed { error });
                }
            },
        );
        cx.notify();
    }
    pub(super) fn providers_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.prefs.clone();
        let updates = self.discovery.updates.clone();
        let runtime_checking = self.runtime_checking;
        let accounts = if let Some(center) = crate::accounts::get(cx) {
            center.update(cx, |center, cx| {
                center.mask_emails = p.mask_emails;
                center.show_remaining = p.show_remaining_usage;
                for kind in native_code_core::accounts::PROVIDERS {
                    center.load_provider(kind, false, cx);
                }
                center.settings_rows(cx)
            })
        } else {
            vec![note("Provider accounts load with the workspace.")]
        };
        let usage = vec![
            self.row(
                Some("show-remaining-usage"),
                true,
                "Show remaining usage",
                None,
                vec![self.toggle(
                    "show-remaining-usage",
                    "Show remaining usage",
                    p.show_remaining_usage,
                    false,
                    cx,
                    |this, on, cx| this.update(cx, |p| p.show_remaining_usage = on),
                )],
            ),
            self.row(
                Some("mask-emails"),
                false,
                "Mask account emails",
                None,
                vec![self.toggle(
                    "mask-emails",
                    "Mask account emails",
                    p.mask_emails,
                    false,
                    cx,
                    |this, on, cx| this.update(cx, |p| p.mask_emails = on),
                )],
            ),
        ];
        let mut options = vec![(
            "global".into(),
            SharedString::from("Global"),
            Some(icon("globe", 14.).into_any_element()),
        )];
        options.extend(self.ctx.projects.iter().map(|(path, label)| {
            (
                path.clone(),
                SharedString::from(label.clone()),
                Some(icon("folder", 14.).into_any_element()),
            )
        }));
        let scope = self.provider_scope.clone();
        let action = self.select(
            "provider-scope",
            "Provider defaults scope",
            &scope,
            options,
            None,
            cx,
            |this, value, cx| {
                this.provider_scope = value;
                cx.notify();
            },
        );
        let binaries = self.discovery.binaries.clone();
        let runtime_statuses = self.discovery.runtimes.clone();
        let flash = self.flashing(Some("agent-clis"));
        let mut clis = Vec::new();
        for kind in Kind::ALL {
            let runtime_status = runtime_statuses.get(&kind).cloned();
            let installed = runtime_status
                .as_ref()
                .and_then(|status| status.resolved.path.as_ref())
                .or_else(|| {
                    binaries
                        .iter()
                        .find(|(k, _)| *k == kind)
                        .and_then(|(_, p)| p.as_ref())
                });
            let is_installed = installed.is_some();
            let locked_entry = runtime_status
                .as_ref()
                .and_then(|status| status.locked.clone());
            let update_available = runtime_status
                .as_ref()
                .is_some_and(|status| status.update_available);
            let resolved_source = runtime_status
                .as_ref()
                .map(|status| status.resolved.source.clone())
                .unwrap_or(RuntimeSource::Missing);
            let phase = self.runtime_phases.get(&kind).cloned();
            let project = if scope == "global" {
                None
            } else {
                p.project_providers.get(&scope)
            };
            let selected = project
                .and_then(|p| p.provider.as_deref())
                .or(p.default_provider.as_deref())
                == Some(kind.id());
            let globally_hidden = p.hidden_providers.iter().any(|id| id == kind.id());
            let locked = scope != "global" && globally_hidden;
            let visible = !globally_hidden
                && !project.is_some_and(|p| p.hidden.iter().any(|id| id == kind.id()));
            let models = self
                .ctx
                .catalogs
                .get(kind.id())
                .cloned()
                .unwrap_or_default();
            let selected_model = project
                .and_then(|p| p.models.get(kind.id()))
                .or(p.default_models.get(kind.id()))
                .cloned()
                .or_else(|| models.first().map(|m| m.0.clone()));
            let description: SharedString = if is_installed {
                let base = format!(
                    "{} {}",
                    models.len(),
                    if models.len() == 1 { "model" } else { "models" }
                );
                let source = match &resolved_source {
                    RuntimeSource::Managed { version } => format!("Managed CLI v{version}"),
                    RuntimeSource::Configured => "Custom path".into(),
                    RuntimeSource::Environment => "Environment override".into(),
                    RuntimeSource::System | RuntimeSource::Missing => "System CLI".into(),
                };
                if kind == Kind::MistralVibe {
                    format!("{source} · {base} · sign-in via `vibe --setup`").into()
                } else if update_available && let Some(entry) = &locked_entry {
                    format!("{source} · update to v{} verified · {base}", entry.version).into()
                } else {
                    format!("{source} · {base}").into()
                }
            } else if let Some(entry) = &locked_entry {
                format!(
                    "Not installed · verified download v{} available, installed under Native Code data",
                    entry.version
                )
                .into()
            } else {
                kind.unavailable_hint().into()
            };
            let upstream_note: Option<SharedString> = locked_entry.as_ref().and_then(|entry| {
                let latest = updates.latest(kind)?;
                cli_runtimes::upstream_newer(Some(latest), entry).then(|| {
                    SharedString::from(format!(
                        "Upstream v{latest} released; pinned v{} remains the verified build.",
                        entry.version
                    ))
                })
            });
            // (a) The provider's mark on a tile: brand-tinted while the CLI
            // is installed, neutral and dimmed when it is not.
            let brand = provider_tile(kind.id()).filter(|_| is_installed);
            let tile = div()
                .size(px(34.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(9.))
                .border_1()
                .border_color(brand.map_or(content(0.1), |(top, _)| top.opacity(0.35)))
                .bg(brand.map_or(content(0.05), |(top, _)| {
                    top.opacity(if is_light() { 0.1 } else { 0.16 })
                }))
                .when(!is_installed, |d| d.opacity(0.55))
                .child(provider_icon(kind.id(), 18.));
            // (b) Name, description and (c) the shared status badge; the
            // folder button keeps its anchor slot and management action.
            let header = div()
                .flex()
                .items_center()
                .gap_3()
                .child(tile)
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .line_height(px(19.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(content(1.))
                                        .child(kind.label()),
                                )
                                .child(status_badge(
                                    if is_installed {
                                        "Available"
                                    } else {
                                        "Not installed"
                                    },
                                    if is_installed {
                                        status_ok()
                                    } else {
                                        content(0.5)
                                    },
                                    is_installed,
                                ))
                                .when(update_available, |d| {
                                    d.child(status_badge("Update available", status_warn(), true))
                                }),
                        )
                        .child(
                            div()
                                .mt_1()
                                .text_size(px(12.))
                                .line_height(px(19.5))
                                .text_color(content(0.45))
                                .child(description),
                        )
                        .when_some(upstream_note, |d, note| {
                            d.child(
                                div()
                                    .mt_1()
                                    .text_size(px(11.))
                                    .line_height(px(16.))
                                    .text_color(content(0.38))
                                    .child(note),
                            )
                        }),
                )
                .child({
                    let slot = self
                        .binary_anchors
                        .borrow_mut()
                        .entry(kind)
                        .or_default()
                        .clone();
                    secondary_icon_button(
                        SharedString::from(format!("binary-{}", kind.id())),
                        format!("Show {} CLI details", kind.label()),
                        "folder-open",
                        14.,
                        false,
                        false,
                    )
                    .relative()
                    .size_6()
                    .p_0()
                    .justify_center()
                    .child(slot.probe())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_management(
                            super::super::management::Target::Cli(kind),
                            window,
                            cx,
                        )
                    }))
                });
            let mut controls = vec![
                secondary_button(
                    SharedString::from(format!("default-provider-{}", kind.id())),
                    if selected {
                        "Default"
                    } else {
                        "Use by default"
                    },
                    false,
                    selected || selected_model.is_none() || installed.is_none(),
                )
                .when(
                    !selected && selected_model.is_some() && installed.is_some(),
                    |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            let scope = this.provider_scope.clone();
                            this.update(cx, |p| {
                                if scope == "global" {
                                    p.default_provider = Some(kind.id().into());
                                } else {
                                    p.project_providers.entry(scope).or_default().provider =
                                        Some(kind.id().into());
                                }
                            })
                        }))
                    },
                )
                .into_any_element(),
            ];
            if let Some(model) = &selected_model {
                controls.insert(
                    0,
                    self.select(
                        kind.id(),
                        kind.label(),
                        model,
                        models
                            .iter()
                            .map(|(id, name)| (id.clone(), SharedString::from(name.clone()), None))
                            .collect(),
                        None,
                        cx,
                        move |this, model, cx| {
                            let scope = this.provider_scope.clone();
                            this.update(cx, |p| {
                                if scope == "global" {
                                    p.default_models.insert(kind.id().into(), model);
                                } else {
                                    p.project_providers
                                        .entry(scope)
                                        .or_default()
                                        .models
                                        .insert(kind.id().into(), model);
                                }
                            });
                        },
                    ),
                );
            }
            if installed.is_some() {
                controls.push(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(content(0.5))
                                .child(if locked {
                                    "Hidden globally"
                                } else {
                                    "Show in picker"
                                }),
                        )
                        .child(self.toggle(
                            kind.id(),
                            "Show provider in the model picker",
                            visible,
                            locked,
                            cx,
                            move |this, on, cx| {
                                let scope = this.provider_scope.clone();
                                this.update(cx, |p| {
                                    let hidden = if scope == "global" {
                                        &mut p.hidden_providers
                                    } else {
                                        &mut p.project_providers.entry(scope).or_default().hidden
                                    };
                                    hidden.retain(|id| id != kind.id());
                                    if !on {
                                        hidden.push(kind.id().into());
                                    }
                                })
                            },
                        ))
                        .into_any_element(),
                );
            }
            let busy_phase = phase.as_ref().is_some_and(RuntimePhase::busy);
            let finished_phase = matches!(&phase, Some(RuntimePhase::Installed { .. }));
            if !busy_phase
                && !finished_phase
                && let Some(entry) = locked_entry.clone()
                && (update_available || !is_installed)
            {
                let label = if matches!(&phase, Some(RuntimePhase::Failed { .. })) {
                    "Retry"
                } else if update_available {
                    "Update"
                } else {
                    "Install"
                };
                let kind_id = kind.id();
                controls.push(
                    primary_button(
                        SharedString::from(format!("runtime-action-{}", kind.id())),
                        label,
                        false,
                    )
                    .debug_selector(move || format!("runtime-action-{kind_id}"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.install_runtime(kind, entry.clone(), cx);
                    }))
                    .into_any_element(),
                );
            }
            let mut runtime_feedback = Vec::new();
            if let Some(phase) = &phase {
                runtime_feedback.push(runtime_feedback_row(kind, phase));
            }
            // (d) The existing controls, unchanged, in a wrapping row under
            // the header. The card itself is not clickable, so the hover
            // affordance stays on the controls.
            let mut card = div()
                .rounded_xl()
                .border_1()
                .border_color(if flash { accent(0.6) } else { content(0.1) })
                .bg(content(0.03))
                .flex()
                .flex_col()
                .gap_3()
                .px_4()
                .py(px(11.))
                .child(header)
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .children(controls),
                );
            if !runtime_feedback.is_empty() {
                card = card.child(div().flex().flex_col().gap_2().children(runtime_feedback));
            }
            clis.push(card.into_any_element());
        }
        if self.discovery_loading {
            clis.insert(
                0,
                div()
                    .rounded_xl()
                    .border_1()
                    .border_color(content(0.1))
                    .bg(content(0.03))
                    .child(note("Checking installed CLIs…"))
                    .into_any_element(),
            );
        }
        // Any installed harness that can write one-off text, with the models
        // its sessions have listed; the harness default when none are loaded.
        let mut background = vec![(
            "auto".to_owned(),
            SharedString::from("Automatic"),
            None::<AnyElement>,
        )];
        for kind in Kind::ALL {
            let installed = binaries.iter().any(|(k, p)| *k == kind && p.is_some());
            if !installed || !native_code_core::session_title::supports(kind) {
                continue;
            }
            match self.ctx.catalogs.get(kind.id()).filter(|m| !m.is_empty()) {
                Some(models) => background.extend(models.iter().map(|(id, name)| {
                    (
                        format!("{}:{id}", kind.id()),
                        SharedString::from(format!("{} · {name}", kind.label())),
                        Some(provider_icon(kind.id(), 14.).into_any_element()),
                    )
                })),
                None => background.push((
                    format!("{}:", kind.id()),
                    SharedString::from(format!("{} · Default model", kind.label())),
                    Some(provider_icon(kind.id(), 14.).into_any_element()),
                )),
            }
        }
        let background_value = p
            .background_model
            .as_ref()
            .map(|c| format!("{}:{}", c.provider, c.model.as_deref().unwrap_or_default()))
            .unwrap_or_else(|| "auto".into());
        if !background.iter().any(|(v, _, _)| *v == background_value) {
            // A saved pick whose catalog is not loaded keeps its own label.
            let choice = p.background_model.clone().unwrap_or(ModelChoice {
                provider: String::new(),
                model: None,
            });
            background.push((
                background_value.clone(),
                SharedString::from(format!(
                    "{} · {}",
                    native_code_core::engines::harness_label(&choice.provider),
                    choice.model.as_deref().unwrap_or("Default model")
                )),
                Some(provider_icon(&choice.provider, 14.).into_any_element()),
            ));
        }
        let background = vec![self.row(
            Some("background-model"),
            true,
            "Background model",
            Some("Titles, branches, commits and pull requests.".into()),
            vec![self.select(
                "background-model",
                "Background model",
                &background_value,
                background,
                Some(240.),
                cx,
                |this, value, cx| {
                    this.update(cx, |p| {
                        p.background_model =
                            value.split_once(':').map(|(provider, model)| ModelChoice {
                                provider: provider.into(),
                                model: (!model.is_empty()).then(|| model.into()),
                            });
                    })
                },
            )],
        )];
        let advanced = vec![
            self.row(
                Some("idle-agents"),
                true,
                "Keep idle agents ready",
                Some("Faster follow-ups; uses more memory.".into()),
                vec![self.segmented(
                    "idle-agents",
                    "Keep idle agents ready",
                    &p.idle_agents.to_string(),
                    &[
                        ("0", "None"),
                        ("1", "1"),
                        ("2", "2"),
                        ("3", "3"),
                        ("5", "5"),
                    ],
                    cx,
                    |this, value, cx| {
                        if let Ok(value) = value.parse() {
                            this.update(cx, |p| p.idle_agents = value)
                        }
                    },
                )],
            ),
            self.row(
                Some("claude-hooks"),
                false,
                "Claude Code hooks",
                Some("Run your configured hooks.".into()),
                vec![self.toggle(
                    "claude-hooks",
                    "Claude Code hooks",
                    p.claude_hooks,
                    false,
                    cx,
                    |this, on, cx| this.update(cx, |p| p.claude_hooks = on),
                )],
            ),
            self.row(
                Some("claude-entrypoint"),
                false,
                "Identify as Native Code to Claude (experimental)",
                Some("Experimental client identity; applies to new sessions.".into()),
                vec![self.toggle(
                    "claude-entrypoint",
                    "Identify as Native Code to Claude",
                    p.claude_entrypoint,
                    false,
                    cx,
                    |this, on, cx| this.update(cx, |p| p.claude_entrypoint = on),
                )],
            ),
        ];
        // Agent CLIs renders as a header plus one card per provider: the
        // cards sit as siblings under the same title block `group` draws,
        // each card keeping the group card's metrics (rounded_xl, hairline
        // border, content(0.03) fill) and the row's inner padding.
        let check_label = if runtime_checking {
            "Checking…"
        } else {
            "Check for updates"
        };
        let check_button = secondary_button_with_leading(
            "runtime-check-updates",
            check_label,
            icon(
                if runtime_checking {
                    "loader"
                } else {
                    "refresh-cw"
                },
                14.,
            )
            .text_color(content(0.7)),
            false,
            runtime_checking,
        )
        .debug_selector(|| "runtime-check-updates".into())
        .aria_label("Check for verified CLI updates")
        .on_click(cx.listener(|this, _, _, cx| this.check_runtime_updates(true, cx)));
        let checked_status = if runtime_checking {
            Some(("Checking upstream releases…".to_owned(), content(0.42)))
        } else {
            crate::provider_runtimes::human_checked(&updates, native_code_core::time::now_ms()).map(
                |text| {
                    let tint = if updates.offline() {
                        status_warn()
                    } else {
                        content(0.38)
                    };
                    (text, tint)
                },
            )
        };
        let clis_header = div()
            .relative()
            .pt_6()
            .child(self.reveal_probe("agent-clis"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .pb(px(7.))
                    .px(px(2.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .line_height(px(16.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(content(0.55))
                                    .child("Agent CLIs"),
                            )
                            .when_some(checked_status, |d, (text, tint)| {
                                d.child(
                                    div()
                                        .text_size(px(11.))
                                        .line_height(px(15.))
                                        .text_color(tint)
                                        .child(text),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(check_button)
                            .child(action),
                    ),
            )
            .into_any_element();
        let clis_cards = div()
            .flex()
            .flex_col()
            .gap_3()
            .children(clis)
            .into_any_element();
        let custom_engines = self.custom_engines_section(cx);
        vec![
            self.group(
                Some("provider-accounts"),
                true,
                "Accounts",
                None,
                Some(self.refresh_button("refresh-provider-accounts", "Refresh", cx)),
                accounts,
            ),
            self.group(None, false, "Usage and privacy", None, None, usage),
            clis_header,
            clis_cards,
            custom_engines,
            self.group(None, false, "Background tasks", None, None, background),
            self.disclosure("providers-advanced", "Advanced", None, advanced, cx),
        ]
    }
}

fn runtime_feedback_row(kind: Kind, phase: &RuntimePhase) -> AnyElement {
    match phase {
        RuntimePhase::Downloading { .. } | RuntimePhase::Verifying | RuntimePhase::Extracting => {
            let selector = format!("runtime-progress-{}", kind.id());
            let label = phase.label();
            let width = phase
                .percent()
                .map(|pct| (pct / 100.0).clamp(0.02, 1.0))
                .unwrap_or(0.35);
            div()
                .debug_selector(move || selector)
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
                                .text_size(px(11.5))
                                .line_height(px(16.))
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
                .into_any_element()
        }
        RuntimePhase::Failed { error } => {
            let selector = format!("runtime-error-{}", kind.id());
            div()
                .debug_selector(move || selector)
                .text_size(px(11.5))
                .line_height(px(16.))
                .text_color(status_fail())
                .child(format!("Couldn’t install {}: {error}", kind.label()))
                .into_any_element()
        }
        RuntimePhase::Installed { version } => {
            let selector = format!("runtime-ok-{}", kind.id());
            div()
                .debug_selector(move || selector)
                .flex()
                .items_center()
                .gap_2()
                .text_size(px(11.5))
                .line_height(px(16.))
                .text_color(status_ok())
                .child(icon("check", 12.).text_color(status_ok()))
                .child(format!("{} installed v{version}", kind.label()))
                .into_any_element()
        }
    }
}

#[cfg(test)]
mod engine_form_tests {
    use super::*;
    use crate::settings::{Preferences, SettingsContext};
    use gpui::{
        Bounds, TestAppContext, VisualTestContext, WindowBounds, WindowOptions, point, px, size,
    };

    #[gpui::test]
    fn custom_engines_section_lists_and_saves_engines(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!(
            "nc-engines-ui-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        engines::save_at(
            &dir,
            &[Engine {
                id: "mock-acp".into(),
                name: "Mock ACP".into(),
                kind: EngineType::Acp,
                command: Some("mock-engine".into()),
                args: vec!["--stdio".into()],
                env: BTreeMap::new(),
                base_url: None,
                model: None,
                api_key_ref: None,
            }],
        )
        .unwrap();
        let context = SettingsContext {
            data_dir: Some(dir.clone()),
            ..Default::default()
        };
        let window = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(1200.), px(3200.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| {
                    cx.new(|cx| {
                        let mut view = SettingsView::new(
                            Section::Providers,
                            Preferences::default(),
                            context.clone(),
                            cx,
                        );
                        view.discovery_task = None;
                        view.discovery_loading = false;
                        view
                    })
                },
            )
            .unwrap()
        });
        cx.refresh().unwrap();
        cx.run_until_parked();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        assert!(visual.debug_bounds("custom-engines-section").is_some());
        assert!(visual.debug_bounds("custom-engine-mock-acp").is_some());
        assert!(
            visual
                .debug_bounds("settings-button-label-Add engine")
                .is_some()
        );
        window
            .update(visual, |view, _, cx| {
                view.open_add_engine_form(cx);
                view.engine_set_field("engine-id", "new-engine", cx);
                view.engine_set_field("engine-name", "New engine", cx);
                view.engine_set_field("engine-command", "mock-engine", cx);
                view.engine_set_field("engine-args", "--stdio --flag", cx);
                view.save_engine_form(cx);
            })
            .unwrap();
        visual.run_until_parked();
        let saved = engines::load_at(&dir).unwrap();
        assert_eq!(saved.len(), 2);
        assert_eq!(saved[1].id, "new-engine");
        assert_eq!(saved[1].args, vec!["--stdio", "--flag"]);
        assert!(visual.debug_bounds("custom-engine-new-engine").is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn form_round_trips_arguments_environment_and_vault_references() {
        let form = EngineForm {
            original: None,
            id: "vibe-local".into(),
            name: "Vibe local".into(),
            kind: EngineType::Acp,
            command: "vibe-acp".into(),
            args: r#"--stdio --label "two words""#.into(),
            env: "MISTRAL_HOME=/work; MISTRAL_API_KEY=vault:vibe-key".into(),
            base_url: "ignored".into(),
            model: "ignored".into(),
            api_key_ref: "ignored".into(),
        };
        let engine = form.to_engine().unwrap();
        assert_eq!(engine.kind, EngineType::Acp);
        assert_eq!(engine.args, vec!["--stdio", "--label", "two words"]);
        assert_eq!(engine.env["MISTRAL_HOME"], "/work");
        assert_eq!(engine.env["MISTRAL_API_KEY"], "vault:vibe-key");
        assert!(engine.base_url.is_none() && engine.api_key_ref.is_none());
        let round_trip = EngineForm::from_engine(&engine);
        assert_eq!(round_trip.to_engine().unwrap(), engine);
    }

    #[test]
    fn form_rejects_literal_secrets_and_cross_fields_are_dropped() {
        let form = EngineForm {
            id: "local-llm".into(),
            name: "Local LLM".into(),
            kind: EngineType::OpenAi,
            command: "ignored".into(),
            args: "ignored".into(),
            env: "TOKEN=ignored".into(),
            base_url: "http://127.0.0.1:1234/v1".into(),
            model: "qwen".into(),
            api_key_ref: "sk-literal".into(),
            ..Default::default()
        };
        assert!(form.to_engine().unwrap_err().contains("vault:"));
        let mut safe = form;
        safe.api_key_ref = "vault:local-llm".into();
        let engine = safe.to_engine().unwrap();
        assert_eq!(engine.kind, EngineType::OpenAi);
        assert!(engine.command.is_none());
        assert!(engine.args.is_empty());
        assert!(engine.env.is_empty());
        assert_eq!(engine.api_key_ref.as_deref(), Some("vault:local-llm"));
    }
}
