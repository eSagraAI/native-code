use crate::{
    input::Input,
    malibu_ui::{self, CardStyle, HarnessInfo, MalibuHost, MalibuUi},
    provider_runtimes::{InstallMessage, RuntimePhase},
    settings::{
        ModelChoice, Section, SettingsView,
        widgets::{
            Choice, confirm, field, form, form_actions, help, labelled, loading, mark, note,
            primary_button, secondary_button, secondary_button_with_leading, status_badge, titled,
            tooltip,
        },
    },
    theme::*,
};
use gpui::{AnyElement, Context, Entity, FontWeight, SharedString, div, prelude::*, px};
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
    pub headers: String,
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
            headers: engines::header_pairs_text(&engine.headers),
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
        let headers = if self.kind == EngineType::OpenAi {
            engines::parse_header_pairs(&self.headers)?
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
            headers,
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
        "engine-id" => ("Id", "vibe-local"),
        "engine-name" => ("Name", "Vibe local"),
        "engine-command" => ("Command", "vibe-acp"),
        "engine-args" => ("Arguments", "--stdio"),
        "engine-env" => ("Environment", "KEY=value; TOKEN=vault:my-token"),
        "engine-base-url" => ("Base URL", "http://127.0.0.1:11434/v1"),
        "engine-model" => ("Model", "qwen2.5-coder"),
        "engine-headers" => ("Headers", "X-CE-Free-Only=true; X-Gateway-Key=vault:my-key"),
        "engine-api-key" => ("API key", "vault:my-key"),
        _ => ("Value", "Value"),
    }
}

/// What a field's name cannot say.
fn engine_field_help(key: &str) -> Option<&'static str> {
    Some(match key {
        "engine-id" => "Lowercase letters, numbers and dashes.",
        "engine-command" => "A command on your PATH or the full path of a program.",
        "engine-args" => "Separated by spaces. Quote the ones that contain spaces.",
        "engine-env" => "Separated by semicolons. For secrets use vault:<entry>.",
        "engine-headers" => {
            "Separated by semicolons as Name=value. Secrets must use vault:<entry>."
        }
        "engine-api-key" => "The name of a Vault entry. Keys written out are rejected.",
        _ => return None,
    })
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

    fn engine_field(&mut self, key: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let input = self.engine_input(key, cx);
        let (label, _) = engine_field_spec(key);
        let label = match engine_field_help(key) {
            Some(why) => titled(label, why).into_any_element(),
            None => label.into_any_element(),
        };
        labelled(label, field(input)).into_any_element()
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
            ("engine-headers", form.headers.clone()),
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
        form.headers = self.engine_text("engine-headers", cx).trim().to_owned();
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

    pub(crate) fn watch_malibu(&mut self, cx: &mut Context<Self>) {
        if self.section == Section::Providers {
            malibu_ui::maybe_refresh_on_open(self, cx);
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
            headers: BTreeMap::new(),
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
        let mut rows: Vec<AnyElement> = Vec::new();
        if let Some(error) = self.engines.load_error.clone() {
            rows.push(
                div()
                    .px_4()
                    .py_3()
                    .text_size(px(12.5))
                    .text_color(status_fail())
                    .child(error)
                    .into_any_element(),
            );
        }
        for engine in self.engines.engines.clone() {
            let row = self.engine_row(rows.is_empty(), engine, cx);
            rows.push(row);
        }
        // Local detection: only shown while/after scanning; never blocks startup.
        if self.engines.detecting {
            rows.push(loading("Looking for Ollama and LM Studio…"));
        } else if !self.engines.local.is_empty() {
            for server in self.engines.local.clone() {
                let already = self
                    .engines
                    .engines
                    .iter()
                    .any(|engine| engine.base_url.as_deref() == Some(server.base_url.as_str()));
                let models = if server.models.is_empty() {
                    "no models listed".to_owned()
                } else {
                    let first: Vec<_> = server.models.iter().take(4).cloned().collect();
                    first.join(", ")
                };
                let control = if already {
                    status_badge("Added", content(0.5), false)
                } else {
                    let id = SharedString::from(format!("local-engine-add-{}", server.id));
                    let label = if server.models.is_empty() {
                        "Set up"
                    } else {
                        "Add"
                    };
                    let server = server.clone();
                    secondary_button(id, label, false, false)
                        .aria_label(format!("{label} {}", server.name))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.add_local_engine(server.clone(), cx)
                        }))
                        .into_any_element()
                };
                rows.push(self.row_with(
                    None,
                    rows.is_empty(),
                    Some(mark(icon("terminal", 17.).text_color(content(0.7))).into_any_element()),
                    server.name.clone(),
                    Some(format!("{} · {models}", server.base_url).into()),
                    vec![control],
                ));
            }
        } else if self.engines.scan_done {
            rows.push(note("Neither Ollama nor LM Studio is running."));
        }
        if rows.is_empty() {
            rows.push(note("Bring your own agent or an OpenAI-compatible model."));
        }
        if self.engines.form.is_some() {
            rows.push(self.engine_form(cx));
        }
        let detecting = self.engines.detecting;
        let actions = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                secondary_button(
                    "engine-scan-local",
                    if detecting {
                        "Scanning…"
                    } else {
                        "Find local"
                    },
                    false,
                    detecting,
                )
                .aria_label("Find local model servers")
                .when(!detecting, |d| {
                    d.on_click(cx.listener(|this, _, _, cx| this.scan_local_engines(cx)))
                }),
            )
            .child(
                secondary_button("engine-add", "Add engine", false, false)
                    .on_click(cx.listener(|this, _, _, cx| this.open_add_engine_form(cx))),
            )
            .into_any_element();
        div()
            .debug_selector(|| "custom-engines-section".into())
            .child(self.group(
                None,
                false,
                titled(
                    "Custom engines",
                    "ACP agents and OpenAI-compatible servers. API keys stay in the Vault.",
                ),
                None,
                Some(actions),
                rows,
            ))
            .into_any_element()
    }

    fn engine_row(&self, first: bool, engine: Engine, cx: &mut Context<Self>) -> AnyElement {
        let slug = engine.id.clone();
        let detail = match engine.kind {
            EngineType::Acp => {
                let command = engine.command.clone().unwrap_or_default();
                format!("{command} {}", engine.args.join(" "))
                    .trim_end()
                    .to_owned()
            }
            EngineType::OpenAi => format!(
                "{} · {}",
                engine.model.clone().unwrap_or_default(),
                engine.base_url.clone().unwrap_or_default(),
            ),
        };
        let state = self.engines.tests.get(&slug).cloned();
        let testing = matches!(state, Some(EngineTest::Testing));
        let mut controls: Vec<AnyElement> = Vec::new();
        match &state {
            Some(EngineTest::Testing) => {
                controls.push(status_badge("Testing…", content(0.55), false))
            }
            Some(EngineTest::Ok(message)) => {
                controls.push(status_badge(message.clone(), status_ok(), false))
            }
            Some(EngineTest::Error(_)) => {
                controls.push(status_badge("Failed", status_fail(), false))
            }
            None => {}
        }
        let (test, edit, remove) = (slug.clone(), engine.clone(), slug.clone());
        controls.push(self.more_menu(
            SharedString::from(format!("engine-more-{slug}")),
            format!("More for {}", engine.name),
            false,
            vec![
                Choice::new(
                    format!("engine-test-{slug}"),
                    "Test connection",
                    "refresh-cw",
                    move |this, _, cx| this.test_saved_engine(test.clone(), cx),
                )
                .disabled(testing),
                Choice::new(
                    format!("engine-edit-{slug}"),
                    "Edit…",
                    "pencil",
                    move |this, _, cx| this.open_edit_engine_form(&edit, cx),
                ),
                Choice::new(
                    format!("engine-remove-{slug}"),
                    "Remove…",
                    "trash",
                    move |this, _, cx| {
                        this.engines.confirm_remove = Some(remove.clone());
                        cx.notify();
                    },
                )
                .danger(),
            ],
            cx,
        ));
        let confirming = self.engines.confirm_remove.as_deref() == Some(slug.as_str());
        let selector = format!("custom-engine-{slug}");
        div()
            .debug_selector(move || selector.clone())
            .child(self.row_with(
                None,
                first,
                Some(mark(provider_icon(&engine.harness(), 17.)).into_any_element()),
                engine.name.clone(),
                Some(detail.into()),
                controls,
            ))
            .when_some(
                match state {
                    Some(EngineTest::Error(error)) => Some(error),
                    _ => None,
                },
                |d, error| {
                    d.child(
                        div()
                            .pl(px(64.))
                            .pr_4()
                            .pb_3()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(status_fail())
                            .child(error),
                    )
                },
            )
            .when(confirming, |d| {
                let slug = slug.clone();
                d.child(confirm(
                    format!("Remove {}?", engine.name),
                    vec![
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
                        secondary_button(
                            SharedString::from(format!("engine-remove-confirm-{slug}")),
                            "Remove",
                            true,
                            false,
                        )
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.remove_engine(slug.clone(), cx)),
                        )
                        .into_any_element(),
                    ],
                ))
            })
            .into_any_element()
    }

    fn engine_form(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(open) = self.engines.form.clone() else {
            return div().into_any_element();
        };
        let kind = self.segmented(
            "engine-kind",
            "Engine type",
            open.kind.id(),
            &[("acp", "ACP agent"), ("openai", "OpenAI-compatible")],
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
        let mut fields: Vec<AnyElement> = vec![
            div()
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(if open.original.is_some() {
                    "Edit engine"
                } else {
                    "New engine"
                })
                .into_any_element(),
            labelled("Type", div().flex().child(kind)).into_any_element(),
        ];
        let keys: &[&'static str] = if open.kind == EngineType::Acp {
            &[
                "engine-name",
                "engine-id",
                "engine-command",
                "engine-args",
                "engine-env",
            ]
        } else {
            &[
                "engine-name",
                "engine-id",
                "engine-base-url",
                "engine-model",
                "engine-headers",
                "engine-api-key",
            ]
        };
        for key in keys {
            fields.push(self.engine_field(key, cx));
        }
        let test = self.engines.tests.get("__form__").cloned();
        let testing = matches!(test, Some(EngineTest::Testing));
        let said = self
            .engines
            .form_error
            .clone()
            .map(|error| (error, status_fail()))
            .or(match test {
                Some(EngineTest::Ok(message)) => Some((message, status_ok())),
                Some(EngineTest::Error(error)) => Some((error, status_fail())),
                _ => None,
            });
        if let Some((text, tint)) = said {
            fields.push(
                div()
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(tint)
                    .child(text)
                    .into_any_element(),
            );
        }
        fields.push(form_actions(vec![
            secondary_button("engine-cancel", "Cancel", false, false)
                .on_click(cx.listener(|this, _, _, cx| this.close_engine_form(cx)))
                .into_any_element(),
            secondary_button(
                "engine-form-test",
                if testing { "Testing…" } else { "Test" },
                false,
                testing,
            )
            .aria_label("Test connection")
            .when(!testing, |d| {
                d.on_click(cx.listener(|this, _, _, cx| this.test_engine_form(cx)))
            })
            .into_any_element(),
            primary_button("engine-save", "Save", false)
                .on_click(cx.listener(|this, _, _, cx| this.save_engine_form(cx)))
                .into_any_element(),
        ]));
        div()
            .border_t_1()
            .border_color(content(0.05))
            .child(form(fields))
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
            vec![loading("Loading accounts…")]
        };
        let mut options = vec![(
            "global".into(),
            SharedString::from("All projects"),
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
        let mut ready = Vec::new();
        let mut missing = Vec::new();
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
            let mut facts: Vec<String> = Vec::new();
            if is_installed {
                if !models.is_empty() {
                    facts.push(format!(
                        "{} {}",
                        models.len(),
                        if models.len() == 1 { "model" } else { "models" }
                    ));
                }
                facts.push(match &resolved_source {
                    RuntimeSource::Managed { version } => format!("v{version}"),
                    RuntimeSource::Configured => "Custom path".into(),
                    RuntimeSource::Environment => "Path from environment".into(),
                    RuntimeSource::System | RuntimeSource::Missing => "Your own CLI".into(),
                });
                if kind == Kind::MistralVibe {
                    facts.push("sign in with `vibe --setup`".into());
                }
                if update_available && let Some(entry) = &locked_entry {
                    facts.push(format!("v{} available", entry.version));
                }
            } else if let Some(entry) = &locked_entry {
                facts.push(format!("v{} ready to install", entry.version));
            } else {
                facts.push(kind.unavailable_hint().to_string());
            }
            let upstream: Option<String> = locked_entry.as_ref().and_then(|entry| {
                let latest = updates.latest(kind)?;
                cli_runtimes::upstream_newer(Some(latest), entry).then(|| {
                    format!(
                        "v{latest} is out. v{} is the latest one we have verified.",
                        entry.version
                    )
                })
            });
            // The provider's mark: brand-tinted while the CLI is installed,
            // neutral and dimmed when it is not.
            let brand = provider_tile(kind.id()).filter(|_| is_installed);
            let tile = mark(provider_icon(kind.id(), 17.))
                .when_some(brand, |d, (top, _)| {
                    d.bg(top.opacity(if is_light() { 0.1 } else { 0.16 }))
                })
                .when(!is_installed, |d| d.opacity(0.55))
                .into_any_element();
            let name = div()
                .flex()
                .items_center()
                .gap(px(5.))
                .child(kind.label())
                .when_some(upstream, |d, why| d.child(help(why)));
            let mut controls = Vec::new();
            if selected && is_installed {
                controls.push(status_badge("Default", content(0.6), false));
            }
            if let Some(model) = &selected_model {
                controls.push(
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
            if is_installed {
                controls.push(
                    div()
                        .id(SharedString::from(format!("picker-{}", kind.id())))
                        .tooltip(tooltip(if locked {
                            "Hidden for all projects"
                        } else {
                            "Show in the model picker"
                        }))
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
            // The CLI details open beside this button.
            let slot = self
                .binary_anchors
                .borrow_mut()
                .entry(kind)
                .or_default()
                .clone();
            let can_default = !selected && is_installed && selected_model.is_some();
            controls.push(
                div()
                    .relative()
                    .child(slot.probe())
                    .child(self.more_menu(
                        SharedString::from(format!("provider-more-{}", kind.id())),
                        format!("More for {}", kind.label()),
                        false,
                        vec![
                            Choice::new(
                                format!("default-provider-{}", kind.id()),
                                "Use by default",
                                "check",
                                move |this, _, cx| {
                                    let scope = this.provider_scope.clone();
                                    this.update(cx, |p| {
                                        if scope == "global" {
                                            p.default_provider = Some(kind.id().into());
                                        } else {
                                            p.project_providers
                                                .entry(scope)
                                                .or_default()
                                                .provider = Some(kind.id().into());
                                        }
                                    })
                                },
                            )
                            .disabled(!can_default),
                            Choice::new(
                                format!("binary-{}", kind.id()),
                                "CLI details…",
                                "terminal",
                                move |this, window, cx| {
                                    this.open_management(
                                        super::super::management::Target::Cli(kind),
                                        window,
                                        cx,
                                    )
                                },
                            ),
                        ],
                        cx,
                    ))
                    .into_any_element(),
            );
            let mut runtime_feedback = Vec::new();
            if let Some(phase) = &phase {
                runtime_feedback.push(runtime_feedback_row(kind, phase));
            }
            let working = phase.is_some();
            let list = if is_installed || working {
                &mut ready
            } else {
                &mut missing
            };
            list.push(
                div()
                    .when(!list.is_empty(), |d| {
                        d.border_t_1().border_color(content(0.05))
                    })
                    .child(self.row_with(
                        None,
                        true,
                        Some(tile),
                        name,
                        Some(facts.join(" · ").into()),
                        controls,
                    ))
                    .when(!runtime_feedback.is_empty(), |d| {
                        d.child(
                            div()
                                .pl(px(64.))
                                .pr_4()
                                .pb_3()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .children(runtime_feedback),
                        )
                    })
                    .into_any_element(),
            );
        }
        // Agents not installed wait behind one row, unless there is nothing
        // else to show yet.
        let mut clis = Vec::new();
        if self.discovery_loading {
            clis.push(loading("Checking installed agents…"));
        }
        if ready.is_empty() && !self.discovery_loading {
            clis.extend(missing);
        } else {
            clis.extend(ready);
            if !missing.is_empty() {
                clis.push(self.disclosure_rows("more-agents", "More agents", missing, cx));
            }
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
            Some("Writes titles, commits and pull requests.".into()),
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
                Some("Faster replies, more memory.".into()),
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
            self.toggle_row(
                "claude-hooks",
                false,
                "Claude Code hooks",
                None,
                p.claude_hooks,
                cx,
                |p, on| p.claude_hooks = on,
            ),
            self.row(
                Some("claude-entrypoint"),
                false,
                "Identify as Native Code to Claude",
                Some("Experimental. Applies to new sessions.".into()),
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
            Some(("Checking for updates…".to_owned(), content(0.42)))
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
        let actions = div()
            .flex()
            .items_center()
            .gap_2()
            .child(check_button)
            .child(action)
            .into_any_element();
        let title = div()
            .child("Agents")
            .when_some(checked_status, |d, (text, tint)| {
                d.child(
                    div()
                        .mt(px(1.))
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(tint)
                        .child(text),
                )
            });
        let custom_engines = self.custom_engines_section(cx);
        let malibu_card = malibu_ui::render_card(self, cx, CardStyle::settings());
        let malibu_group = self.group(
            Some("malibu"),
            true,
            "Start free with Malibu",
            Some(
                "Free daily quota, no card needed. Full coding tools and Bots through the managed Pi harness."
                    .into(),
            ),
            None,
            vec![malibu_card],
        );
        let mut advanced = advanced;
        advanced.push(self.toggle_row(
            "show-remaining-usage",
            false,
            "Show remaining usage",
            Some("Count down instead of up."),
            p.show_remaining_usage,
            cx,
            |p, on| p.show_remaining_usage = on,
        ));
        advanced.push(self.toggle_row(
            "mask-emails",
            false,
            "Mask account emails",
            None,
            p.mask_emails,
            cx,
            |p, on| p.mask_emails = on,
        ));
        vec![
            malibu_group,
            self.group(
                Some("provider-accounts"),
                false,
                "Accounts",
                None,
                Some(self.refresh_button("refresh-provider-accounts", "Refresh", cx)),
                accounts,
            ),
            self.group(Some("agent-clis"), false, title, None, Some(actions), clis),
            custom_engines,
            self.group(None, false, "Background work", None, None, background),
            self.disclosure("providers-advanced", "Advanced", None, advanced, cx),
        ]
    }
}

impl MalibuHost for SettingsView {
    fn malibu_ui(&self) -> &MalibuUi {
        &self.malibu
    }
    fn malibu_ui_mut(&mut self) -> &mut MalibuUi {
        &mut self.malibu
    }
    fn malibu_apply_model(&mut self, model_id: String, cx: &mut Context<Self>) {
        let model = format!("{}/{model_id}", native_code_core::malibu::HARNESS_PROVIDER);
        self.update(cx, |prefs| {
            prefs.default_provider = Some(Kind::Pi.id().into());
            prefs.default_models.insert(Kind::Pi.id().into(), model);
        });
    }
    fn malibu_cleared(&mut self, cx: &mut Context<Self>) {
        let mut cleared_default = false;
        self.update(cx, |prefs| {
            if prefs
                .default_models
                .get(Kind::Pi.id())
                .is_some_and(|model| model.starts_with("malibu/"))
            {
                prefs.default_models.remove(Kind::Pi.id());
                cleared_default = true;
            }
            if cleared_default && prefs.default_provider.as_deref() == Some(Kind::Pi.id()) {
                prefs.default_provider = None;
            }
        });
    }
    fn malibu_install_harness(&mut self, cx: &mut Context<Self>) {
        if native_code_core::provider::resolve(Kind::Pi).is_some() {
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
        let status = self.discovery.runtimes.get(&Kind::Pi);
        let status_known = status.is_some();
        let status_installed = status
            .and_then(|status| status.resolved.path.as_ref())
            .is_some()
            || self
                .discovery
                .binaries
                .iter()
                .any(|(kind, path)| *kind == Kind::Pi && path.is_some());
        let managed_version = status.and_then(|status| match &status.resolved.source {
            RuntimeSource::Managed { version } => Some(version.clone()),
            _ => None,
        });
        let phase = self.runtime_phases.get(&Kind::Pi).cloned();
        HarnessInfo::new(status_known, status_installed, managed_version, phase)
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
                headers: BTreeMap::new(),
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
            headers: "X-Should-Be-Dropped=1".into(),
        };
        let engine = form.to_engine().unwrap();
        assert_eq!(engine.kind, EngineType::Acp);
        assert_eq!(engine.args, vec!["--stdio", "--label", "two words"]);
        assert_eq!(engine.env["MISTRAL_HOME"], "/work");
        assert_eq!(engine.env["MISTRAL_API_KEY"], "vault:vibe-key");
        assert!(
            engine.base_url.is_none() && engine.api_key_ref.is_none() && engine.headers.is_empty()
        );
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

    #[test]
    fn form_round_trips_custom_headers_with_vault_references() {
        let form = EngineForm {
            id: "gateway".into(),
            name: "Gateway".into(),
            kind: EngineType::OpenAi,
            base_url: "https://api.example.invalid/v1".into(),
            model: "free-model".into(),
            headers: "X-CE-Free-Only=true; X-Gateway-Key=vault:gw-key".into(),
            ..Default::default()
        };
        let engine = form.to_engine().unwrap();
        assert_eq!(engine.headers["X-CE-Free-Only"], "true");
        assert_eq!(engine.headers["X-Gateway-Key"], "vault:gw-key");
        let round_trip = EngineForm::from_engine(&engine);
        assert_eq!(
            round_trip.headers,
            "X-CE-Free-Only=true; X-Gateway-Key=vault:gw-key"
        );
        assert_eq!(round_trip.to_engine().unwrap(), engine);

        let leak = EngineForm {
            headers: "X-Gateway-Key=sk-literal-secret".into(),
            ..form
        };
        let error = leak.to_engine().unwrap_err();
        assert!(error.contains("vault:"));
        assert!(!error.contains("sk-literal-secret"));
    }

    #[gpui::test]
    fn malibu_card_is_the_first_providers_section_and_selects_a_free_model(
        cx: &mut TestAppContext,
    ) {
        use crate::malibu_ui::{test_account, test_auth, test_catalog};
        use crate::settings::SettingsEvent;
        use gpui::{Bounds, VisualTestContext, WindowBounds, WindowOptions, point, px, size};
        use native_code_core::malibu::Tier;

        let context = SettingsContext::default();
        let window = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(1200.), px(2200.)),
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
        let view = window.root(cx).unwrap();
        let changes = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let changes_sink = changes.clone();
        cx.update(|cx| {
            cx.subscribe(&view, move |_, event: &SettingsEvent, _| {
                if let SettingsEvent::Changed(prefs) = event {
                    changes_sink.borrow_mut().push((**prefs).clone());
                }
            })
            .detach();
        });
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();

        window
            .update(visual, |view, _, cx| {
                view.malibu.seed_for_test(
                    true,
                    Some(test_account(Tier::TestDrive)),
                    Some(test_catalog()),
                    Some("glm-5.3-flash-free".into()),
                );
                cx.notify();
            })
            .unwrap();
        visual.run_until_parked();

        let malibu = visual.debug_bounds("settings-group-malibu").unwrap();
        let accounts = visual
            .debug_bounds("settings-group-provider-accounts")
            .unwrap();
        let agents = visual.debug_bounds("settings-group-agent-clis").unwrap();
        assert!(
            malibu.top() < accounts.top() && accounts.top() < agents.top(),
            "Malibu must be the first Providers section: {malibu:?} {accounts:?} {agents:?}"
        );
        assert!(visual.debug_bounds("malibu-card").is_some());
        assert!(
            visual
                .debug_bounds("malibu-model-glm-5.3-flash-free")
                .is_some()
        );
        assert!(
            visual
                .debug_bounds("malibu-lock-deepseek-v4.1-flash-1214-free")
                .is_some()
        );
        assert!(visual.debug_bounds("malibu-tier").is_some());
        assert!(visual.debug_bounds("malibu-selected").is_some());
        assert!(visual.debug_bounds("malibu-refresh").is_some());
        assert!(visual.debug_bounds("malibu-reconnect").is_some());
        assert!(visual.debug_bounds("malibu-disconnect").is_some());
        assert!(visual.debug_bounds("malibu-harness").is_some());

        // Locked routes ignore clicks.
        let locked = visual
            .debug_bounds("malibu-model-deepseek-v4.1-flash-1214-free")
            .unwrap();
        visual.simulate_click(locked.center(), Default::default());
        visual.run_until_parked();
        window
            .update(visual, |view, _, _| {
                assert_eq!(view.prefs.default_models.get("pi"), None);
            })
            .unwrap();

        // Picking the free default updates the default provider/model.
        let glm = visual
            .debug_bounds("malibu-model-glm-5.3-flash-free")
            .unwrap();
        visual.simulate_click(glm.center(), Default::default());
        visual.run_until_parked();
        window
            .update(visual, |view, _, _| {
                assert_eq!(view.prefs.default_provider.as_deref(), Some("pi"));
                assert_eq!(
                    view.prefs.default_models.get("pi").map(String::as_str),
                    Some("malibu/glm-5.3-flash-free")
                );
            })
            .unwrap();
        assert!(
            changes.borrow().iter().any(|prefs| {
                prefs.default_provider.as_deref() == Some("pi")
                    && prefs.default_models.get("pi").map(String::as_str)
                        == Some("malibu/glm-5.3-flash-free")
            }),
            "Settings must persist the new default through SettingsEvent::Changed"
        );

        // Login waiting state and errors render on the card too.
        window
            .update(visual, |view, _, cx| {
                view.malibu.seed_login_for_test(test_auth());
                view.malibu.refresh_error = Some("Offline: cannot reach Malibu.".into());
                cx.notify();
            })
            .unwrap();
        visual.run_until_parked();
        assert!(visual.debug_bounds("malibu-login-panel").is_some());
        assert!(visual.debug_bounds("malibu-login-code").is_some());
        assert!(visual.debug_bounds("malibu-refresh-error").is_some());
    }
}
