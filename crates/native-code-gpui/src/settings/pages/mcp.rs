//! Settings → MCP: Native Code's own server registry (persisted under app
//! data, injected ephemerally into every harness), with real handshake health
//! and a compact section for servers discovered in CLI configs.
use crate::{
    input::Input,
    popover::{Anchor, AnchorSlot, Menu, MenuAction, MenuEvent, MenuItem, menu_popover},
    settings::{
        Section, SettingsView,
        widgets::{icon_action, note, primary_button, secondary_button},
    },
    theme::*,
};
use gpui::{
    AnyElement, AnyView, Context, Entity, FocusHandle, Focusable, FontWeight, Hsla, Role,
    SharedString, Subscription, Task, Window, div, prelude::*, px,
};
use native_code_core::mcp::McpConnection;
use native_code_core::mcp_registry::{self, McpHealth, McpRegistry, McpServerDef, McpTransport};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Clone, Debug)]
pub(crate) struct McpForm {
    /// Name in the registry before editing; `None` while adding.
    pub original: Option<String>,
}

pub(crate) struct McpState {
    pub loading: bool,
    pub busy: bool,
    pub error: Option<String>,
    pub notice: Option<(String, bool)>,
    pub registry: McpRegistry,
    pub health: HashMap<String, McpHealth>,
    pub testing: HashSet<String>,
    pub discovered: Vec<McpConnection>,
    pub form: Option<McpForm>,
    pub transport: String,
    pub enabled: bool,
    pub import_busy: bool,
    pub generation: u64,
    notice_generation: u64,
    notice_task: Option<Task<()>>,
    menu: Option<McpMenu>,
    add_focus: Option<FocusHandle>,
    edit_focus: HashMap<String, FocusHandle>,
    return_focus: Option<FocusHandle>,
    focus_return_pending: bool,
}

struct McpMenu {
    menu: Entity<Menu>,
    anchor: AnchorSlot,
    _events: Subscription,
}

impl McpState {
    pub(crate) fn clear_menu(&mut self) {
        self.menu = None;
    }
}

impl Default for McpState {
    fn default() -> Self {
        Self {
            loading: false,
            busy: false,
            error: None,
            notice: None,
            registry: McpRegistry::default(),
            health: HashMap::new(),
            testing: HashSet::new(),
            discovered: Vec::new(),
            form: None,
            transport: "stdio".into(),
            enabled: true,
            import_busy: false,
            generation: 0,
            notice_generation: 0,
            notice_task: None,
            menu: None,
            add_focus: None,
            edit_focus: HashMap::new(),
            return_focus: None,
            focus_return_pending: false,
        }
    }
}

fn form_key(key: &'static str) -> &'static str {
    match key {
        "name" => "mcp-form-name",
        "description" => "mcp-form-description",
        "command" => "mcp-form-command",
        "args" => "mcp-form-args",
        "env" => "mcp-form-env",
        "cwd" => "mcp-form-cwd",
        "url" => "mcp-form-url",
        "headers" => "mcp-form-headers",
        _ => "mcp-form-value",
    }
}

fn form_spec(key: &'static str) -> (&'static str, &'static str, bool) {
    match key {
        "name" => ("Name", "searxng (lowercase slug)", false),
        "description" => ("Description (optional)", "Local search and crawling", false),
        "command" => ("Command", "docker", false),
        "args" => (
            "Arguments",
            "run -i --rm -e SEARXNG_URL=http://host.docker.internal:8080 your-image",
            false,
        ),
        "env" => (
            "Environment (JSON)",
            "{\"API_TOKEN\":\"vault:my-token\"}",
            true,
        ),
        "cwd" => ("Working directory (optional)", "/path/to/project", false),
        "url" => ("URL (Streamable HTTP)", "http://127.0.0.1:8080/mcp", false),
        "headers" => (
            "Headers (JSON)",
            "{\"Authorization\":\"Bearer vault:my-token\"}",
            true,
        ),
        _ => ("Value", "", false),
    }
}

fn health_badge(health: Option<&McpHealth>, testing: bool) -> (String, Hsla, Option<String>) {
    if testing {
        return ("Testing…".into(), status_warn(), None);
    }
    match health {
        None => ("Not tested".into(), content(0.45), None),
        Some(health) if health.ok => (
            format!(
                "OK · {} tool{} · {} ms",
                health.tools,
                if health.tools == 1 { "" } else { "s" },
                health.latency_ms
            ),
            status_ok(),
            None,
        ),
        Some(health) => (
            "Failed".into(),
            status_fail(),
            Some(
                health
                    .error
                    .clone()
                    .filter(|error| !error.trim().is_empty())
                    .unwrap_or_else(|| "Handshake failed".into()),
            ),
        ),
    }
}

fn parse_json_map(text: &str, what: &str) -> Result<BTreeMap<String, String>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(BTreeMap::new());
    }
    serde_json::from_str::<BTreeMap<String, String>>(text)
        .map_err(|e| format!("{what} must be a JSON object of string values (use \"vault:<entry>\" for credentials): {e}"))
}

fn parse_args(text: &str) -> Vec<String> {
    let text = text.trim();
    if text.is_empty() {
        return Vec::new();
    }
    // A JSON array is accepted too, preserving arguments with spaces.
    if text.starts_with('[')
        && let Ok(args) = serde_json::from_str::<Vec<String>>(text)
    {
        return args;
    }
    text.split_whitespace().map(str::to_owned).collect()
}

fn transport_summary(def: &McpServerDef) -> String {
    match &def.transport {
        McpTransport::Stdio {
            command,
            args,
            env,
            cwd,
        } => {
            let mut line = command.clone();
            if !args.is_empty() {
                line.push(' ');
                line.push_str(&args.join(" "));
            }
            let mut extras = Vec::new();
            if !env.is_empty() {
                extras.push(format!("{} env", env.len()));
            }
            if cwd.is_some() {
                extras.push("cwd".into());
            }
            if !extras.is_empty() {
                line.push_str(&format!(" · {}", extras.join(" · ")));
            }
            line
        }
        McpTransport::Http { url, headers } => {
            if headers.is_empty() {
                url.clone()
            } else {
                format!("{url} · {} header(s)", headers.len())
            }
        }
    }
}

/// One CLI-discovered server name with every CLI/scope where it appears.
#[derive(Clone, Debug, PartialEq, Eq)]
struct DiscoveredGroup {
    name: String,
    providers: Vec<String>,
    scopes: Vec<String>,
    transports: Vec<String>,
    sources: usize,
}

fn discovered_groups(discovered: &[McpConnection]) -> Vec<DiscoveredGroup> {
    let mut groups: BTreeMap<String, DiscoveredGroup> = BTreeMap::new();
    for row in discovered {
        let group = groups
            .entry(row.name.clone())
            .or_insert_with(|| DiscoveredGroup {
                name: row.name.clone(),
                providers: Vec::new(),
                scopes: Vec::new(),
                transports: Vec::new(),
                sources: 0,
            });
        if !group.providers.contains(&row.provider) {
            group.providers.push(row.provider.clone());
        }
        if !group.scopes.contains(&row.scope) {
            group.scopes.push(row.scope.clone());
        }
        if !group.transports.contains(&row.transport) {
            group.transports.push(row.transport.clone());
        }
        group.sources += 1;
    }
    groups.into_values().collect()
}

fn soft_chip(label: impl Into<SharedString>, tint: Hsla) -> AnyElement {
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .rounded_full()
        .border_1()
        .border_color(tint.opacity(0.24))
        .bg(tint.opacity(0.05))
        .px(px(7.))
        .py(px(2.))
        .text_size(px(10.5))
        .line_height(px(14.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(tint)
        .child(label.into())
        .into_any_element()
}

struct McpTooltip(String);

impl Render for McpTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(pane_fill())
            .border_1()
            .border_color(content(0.15))
            .max_w(px(320.))
            .text_size(px(11.5))
            .line_height(px(16.))
            .text_color(content(1.))
            .child(self.0.clone())
    }
}

fn tooltip(text: impl Into<String>) -> impl Fn(&mut Window, &mut gpui::App) -> AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| McpTooltip(text.clone())).into()
}

impl SettingsView {
    fn mcp_registry_path(&self) -> Result<PathBuf, String> {
        self.ctx
            .data_dir
            .as_ref()
            .map(|dir| mcp_registry::path_for_data(dir))
            .ok_or_else(|| "MCP registry is unavailable without app data.".into())
    }

    fn mcp_input(
        &mut self,
        key: &'static str,
        multiline: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Entity<Input> {
        let key = form_key(key);
        if let Some(input) = self.fields.get(key) {
            return input.clone();
        }
        let (label, placeholder, _) = form_spec(key.strip_prefix("mcp-form-").unwrap_or(""));
        let input = cx.new(|cx| {
            if multiline {
                let mut input = Input::multiline_field(label, placeholder, cx);
                input.set_font_size(12.);
                input.set_min_height(58.);
                input
            } else {
                let mut input = Input::field(label, placeholder, content(0.35), cx);
                input.set_font_size(12.);
                input
            }
        });
        self._subscriptions
            .push(cx.subscribe(&input, |_, _, _: &crate::input::Changed, cx| cx.notify()));
        self.fields.insert(key.to_owned(), input.clone());
        input
    }

    fn mcp_value(&self, key: &'static str, cx: &Context<Self>) -> String {
        self.fields
            .get(form_key(key))
            .map(|input| input.read(cx).content.to_string())
            .unwrap_or_default()
    }

    fn mcp_set_value(
        &mut self,
        key: &'static str,
        value: String,
        multiline: bool,
        cx: &mut Context<Self>,
    ) {
        let input = self.mcp_input(key, multiline, cx);
        input.update(cx, |input, cx| input.set_text(value, cx));
    }

    fn open_mcp_form(
        &mut self,
        server: Option<McpServerDef>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let return_focus = server
            .as_ref()
            .and_then(|server| self.mcp.edit_focus.get(&server.name).cloned())
            .or_else(|| self.mcp.add_focus.clone())
            .unwrap_or_else(|| self.focus.clone());
        self.mcp.return_focus = Some(return_focus);
        self.mcp.notice = None;
        self.mcp.menu = None;
        if let Some(server) = server {
            self.mcp.transport = server.transport.id().into();
            self.mcp.enabled = server.enabled;
            self.mcp_set_value("name", server.name.clone(), false, cx);
            self.mcp_set_value(
                "description",
                server.description.clone().unwrap_or_default(),
                false,
                cx,
            );
            match server.transport {
                McpTransport::Stdio {
                    command,
                    args,
                    env,
                    cwd,
                } => {
                    self.mcp_set_value("command", command, false, cx);
                    self.mcp_set_value("args", args.join(" "), false, cx);
                    self.mcp_set_value(
                        "env",
                        serde_json::to_string_pretty(&env).unwrap_or_default(),
                        true,
                        cx,
                    );
                    self.mcp_set_value("cwd", cwd.unwrap_or_default(), false, cx);
                    self.mcp_set_value("url", String::new(), false, cx);
                    self.mcp_set_value("headers", String::new(), true, cx);
                }
                McpTransport::Http { url, headers } => {
                    self.mcp_set_value("url", url, false, cx);
                    self.mcp_set_value(
                        "headers",
                        serde_json::to_string_pretty(&headers).unwrap_or_default(),
                        true,
                        cx,
                    );
                    self.mcp_set_value("command", String::new(), false, cx);
                    self.mcp_set_value("args", String::new(), false, cx);
                    self.mcp_set_value("env", String::new(), true, cx);
                    self.mcp_set_value("cwd", String::new(), false, cx);
                }
            }
            self.mcp.form = Some(McpForm {
                original: Some(server.name),
            });
        } else {
            self.mcp.transport = "stdio".into();
            self.mcp.enabled = true;
            for (key, multiline) in [
                ("name", false),
                ("description", false),
                ("command", false),
                ("args", false),
                ("env", true),
                ("cwd", false),
                ("url", false),
                ("headers", true),
            ] {
                self.mcp_set_value(key, String::new(), multiline, cx);
            }
            self.mcp.form = Some(McpForm { original: None });
        }
        let name = self.mcp_input("name", false, cx);
        window.focus(&name.focus_handle(cx), cx);
        cx.notify();
    }

    fn mcp_notice(&mut self, message: impl Into<String>, error: bool, cx: &mut Context<Self>) {
        self.mcp.notice = Some((message.into(), error));
        self.mcp.notice_generation = self.mcp.notice_generation.wrapping_add(1);
        let generation = self.mcp.notice_generation;
        let delay = if error { 6_000 } else { 4_000 };
        self.mcp.notice_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(delay))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.mcp.notice_generation == generation {
                    this.mcp.notice = None;
                    cx.notify();
                }
            });
        }));
    }

    fn close_mcp_form(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.mcp.form = None;
        if let Some(window) = window {
            if let Some(handle) = self.mcp.return_focus.take() {
                window.focus(&handle, cx);
            }
        } else if self.mcp.return_focus.is_some() {
            self.mcp.focus_return_pending = true;
        }
        cx.notify();
    }

    fn open_mcp_menu(
        &mut self,
        name: String,
        anchor: AnchorSlot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let remove_id = format!("settings-mcp-remove-{name}");
        let remove = MenuAction::new(remove_id.clone(), "Remove")
            .danger()
            .icon("trash")
            .debug_selector(remove_id.clone())
            .disabled(self.mcp.busy);
        let menu = cx.new(|cx| {
            Menu::new(
                format!("Actions for {name}"),
                vec![MenuItem::Action(Box::new(remove))],
                window,
                cx,
            )
            .width(190.)
        });
        let target = name.clone();
        let events = cx.subscribe(&menu, move |this, _, event: &MenuEvent, cx| {
            if let MenuEvent::Picked(id, _) = event
                && id.as_ref() == remove_id
            {
                let name = target.clone();
                this.mcp_mutate(cx, move |registry| {
                    registry.remove(&name)?;
                    Ok(format!("Removed MCP server {name}."))
                });
            }
            this.mcp.menu = None;
            cx.notify();
        });
        self.mcp.menu = Some(McpMenu {
            menu,
            anchor,
            _events: events,
        });
        cx.notify();
    }

    pub(in crate::settings) fn mcp_window_state(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.section != Section::Mcp || !self.mcp.focus_return_pending {
            return;
        }
        self.mcp.focus_return_pending = false;
        if let Some(handle) = self.mcp.return_focus.take() {
            window.focus(&handle, cx);
        }
    }

    pub(in crate::settings) fn dismiss_mcp_transient(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.mcp.menu.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
            return true;
        }
        if self.mcp.form.take().is_some() {
            if let Some(handle) = self.mcp.return_focus.take() {
                window.focus(&handle, cx);
            }
            cx.notify();
            return true;
        }
        false
    }

    pub(in crate::settings) fn mcp_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.section != Section::Mcp {
            return None;
        }
        let menu = self.mcp.menu.as_ref()?;
        Some(
            menu_popover(&menu.menu, Anchor::Slot(menu.anchor.clone()), cx)
                .gap(4.)
                .into_any_element(),
        )
    }

    /// Loads the registry and the CLI discovery snapshot off the UI thread.
    pub(crate) fn refresh_mcp_registry(&mut self, cx: &mut Context<Self>) {
        let Ok(path) = self.mcp_registry_path() else {
            self.mcp.error = Some("MCP registry is unavailable without app data.".into());
            cx.notify();
            return;
        };
        let cwd = self.selected_project.clone();
        self.mcp.generation = self.mcp.generation.wrapping_add(1);
        let generation = self.mcp.generation;
        self.mcp.loading = true;
        let work = cx.background_executor().spawn(async move {
            let registry = mcp_registry::load_at(&path);
            let discovered = native_code_core::mcp::mcp_discover(cwd).unwrap_or_default();
            (registry, discovered)
        });
        cx.spawn(async move |this, cx| {
            let (registry, discovered) = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.mcp.generation != generation {
                    return;
                }
                this.mcp.loading = false;
                match registry {
                    Ok(registry) => {
                        this.mcp.health = registry
                            .servers
                            .iter()
                            .filter_map(|server| {
                                mcp_registry::cached_health(server)
                                    .map(|health| (server.name.clone(), health))
                            })
                            .collect();
                        this.mcp.registry = registry;
                        this.mcp.discovered = discovered;
                        this.mcp.error = None;
                    }
                    Err(error) => this.mcp.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn mcp_save_form(&mut self, cx: &mut Context<Self>) {
        if self.mcp.busy {
            return;
        }
        let Ok(path) = self.mcp_registry_path() else {
            self.mcp_notice("MCP registry is unavailable without app data.", true, cx);
            cx.notify();
            return;
        };
        let name = self.mcp_value("name", cx).trim().to_owned();
        let description = self.mcp_value("description", cx).trim().to_owned();
        let description = (!description.is_empty()).then_some(description);
        let enabled = self.mcp.enabled;
        let transport_result = if self.mcp.transport == "http" {
            parse_json_map(&self.mcp_value("headers", cx), "Headers").map(|headers| {
                McpTransport::Http {
                    url: self.mcp_value("url", cx).trim().to_owned(),
                    headers,
                }
            })
        } else {
            parse_json_map(&self.mcp_value("env", cx), "Environment").map(|env| {
                let cwd = self.mcp_value("cwd", cx).trim().to_owned();
                McpTransport::Stdio {
                    command: self.mcp_value("command", cx).trim().to_owned(),
                    args: parse_args(&self.mcp_value("args", cx)),
                    env,
                    cwd: (!cwd.is_empty()).then_some(cwd),
                }
            })
        };
        let transport = match transport_result {
            Ok(transport) => transport,
            Err(error) => {
                self.mcp_notice(error, true, cx);
                cx.notify();
                return;
            }
        };
        let def = McpServerDef {
            name,
            enabled,
            description,
            transport,
            timeout_ms: None,
        };
        let def = match def.normalize() {
            Ok(def) => def,
            Err(error) => {
                self.mcp_notice(error, true, cx);
                cx.notify();
                return;
            }
        };
        let original = self
            .mcp
            .form
            .as_ref()
            .and_then(|form| form.original.clone());
        let saved_name = def.name.clone();
        self.mcp.busy = true;
        self.mcp.notice = None;
        let work = cx.background_executor().spawn(async move {
            let mut registry = mcp_registry::load_at(&path)?;
            match original {
                Some(original) => registry.update(&original, def)?,
                None => registry.add(def)?,
            }
            mcp_registry::save_at(&path, &registry)?;
            Ok::<_, String>(registry)
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.mcp.busy = false;
                match result {
                    Ok(registry) => {
                        this.mcp.registry = registry;
                        this.mcp.form = None;
                        this.mcp.focus_return_pending = this.mcp.return_focus.is_some();
                        this.mcp_notice(format!("Saved MCP server {saved_name}."), false, cx);
                    }
                    Err(error) => this.mcp_notice(error, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn mcp_mutate(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut McpRegistry) -> Result<String, String> + Send + 'static,
    ) {
        if self.mcp.busy {
            return;
        }
        let Ok(path) = self.mcp_registry_path() else {
            self.mcp_notice("MCP registry is unavailable without app data.", true, cx);
            cx.notify();
            return;
        };
        self.mcp.busy = true;
        self.mcp.notice = None;
        let work = cx.background_executor().spawn(async move {
            let mut registry = mcp_registry::load_at(&path)?;
            let message = change(&mut registry)?;
            mcp_registry::save_at(&path, &registry)?;
            Ok::<_, String>((registry, message))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.mcp.busy = false;
                match result {
                    Ok((registry, message)) => {
                        this.mcp.registry = registry;
                        this.mcp_notice(message, false, cx);
                    }
                    Err(error) => this.mcp_notice(error, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn mcp_test(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(def) = self.mcp.registry.server(&name).cloned() else {
            return;
        };
        if !self.mcp.testing.insert(name.clone()) {
            return;
        }
        let work = cx
            .background_executor()
            .spawn(async move { mcp_registry::test_server(&def) });
        cx.spawn(async move |this, cx| {
            let health = work.await;
            let _ = this.update(cx, |this, cx| {
                this.mcp.testing.remove(&name);
                this.mcp.health.insert(name, health);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn mcp_import(
        &mut self,
        provider: Option<String>,
        name: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.mcp.import_busy {
            return;
        }
        let Ok(path) = self.mcp_registry_path() else {
            self.mcp_notice("MCP registry is unavailable without app data.", true, cx);
            cx.notify();
            return;
        };
        let cwd = self.selected_project.clone();
        let mut input = serde_json::Map::new();
        if let Some(provider) = provider.filter(|p| !p.is_empty()) {
            input.insert("provider".into(), provider.into());
        }
        if let Some(name) = name.filter(|n| !n.is_empty()) {
            input.insert("name".into(), name.into());
        }
        let input = serde_json::Value::Object(input);
        self.mcp.import_busy = true;
        self.mcp.notice = None;
        let discovered = self.mcp.discovered.clone();
        let work = cx.background_executor().spawn(async move {
            let result = mcp_registry::app_action(&path, &cwd, "mcp.import", &input)?;
            let registry = mcp_registry::load_at(&path)?;
            Ok::<_, String>((result, registry, discovered))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.mcp.import_busy = false;
                match result {
                    Ok((value, registry, discovered)) => {
                        let imported = value["imported"].as_array().map_or(0, Vec::len);
                        let skipped = value["skipped"].as_array().map_or(0, Vec::len);
                        this.mcp.registry = registry;
                        this.mcp.discovered = discovered;
                        this.mcp_notice(
                            if imported == 0 && skipped == 0 {
                                "Nothing new to import from CLI configs.".into()
                            } else {
                                format!(
                                    "Imported {imported} server(s) from CLI configs into Native Code; skipped {skipped}."
                                )
                            },
                            false,
                            cx,
                        );
                    }
                    Err(error) => this.mcp_notice(error, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn mcp_form_field(
        &mut self,
        key: &'static str,
        multiline: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let input = self.mcp_input(key, multiline, cx);
        let selector = format!("settings-{}", form_key(key));
        div()
            .debug_selector(move || selector.clone())
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(input)
            .into_any_element()
    }

    pub(super) fn mcp_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let busy = self.mcp.busy || self.mcp.import_busy;
        let loading = self.mcp.loading;
        let registry_enabled = self.mcp.registry.enabled;
        let add_focus = self
            .mcp
            .add_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let mut page: Vec<AnyElement> = Vec::new();
        page.push(
            div()
                .debug_selector(|| "settings-page-header".into())
                .relative()
                .child(self.reveal_probe("mcp-servers"))
                .pb_5()
                .flex()
                .flex_wrap()
                .items_start()
                .justify_between()
                .gap_4()
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(19.))
                                .line_height(px(24.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(content(1.))
                                .child("MCP servers"),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .line_height(px(17.))
                                .text_color(content(0.42))
                                .child("Native Code registry, shared across every harness."),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_1()
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .line_height(px(16.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(content(if registry_enabled { 0.62 } else { 0.4 }))
                                        .child("MCP tools"),
                                )
                                .child(self.toggle(
                                    "mcp-enabled",
                                    "MCP tools",
                                    registry_enabled,
                                    busy,
                                    cx,
                                    |this, on, cx| {
                                        this.mcp_mutate(cx, move |registry| {
                                            registry.enabled = on;
                                            Ok(if on {
                                                "MCP registry enabled.".into()
                                            } else {
                                                "MCP registry disabled; registry servers are no longer injected."
                                                    .into()
                                            })
                                        });
                                    },
                                )),
                        )
                        .child(
                            icon_action(
                                "refresh-mcp",
                                "Refresh MCP servers",
                                "refresh-cw",
                                28.,
                                14.,
                                0.55,
                                loading,
                            )
                            .debug_selector(|| "settings-mcp-refresh".into())
                            .tooltip(tooltip("Refresh registry and CLI discovery"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !this.mcp.loading {
                                    this.refresh_mcp_registry(cx);
                                }
                            })),
                        )
                        .child(
                            primary_button("add-mcp", "Add server", busy)
                                .debug_selector(|| "settings-add-mcp".into())
                                .track_focus(&add_focus)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    if !this.mcp.busy {
                                        this.open_mcp_form(None, window, cx);
                                    }
                                })),
                        ),
                )
                .into_any_element(),
        );
        if let Some(error) = &self.mcp.error {
            page.push(
                div()
                    .id("settings-page-error")
                    .debug_selector(|| "settings-page-error".into())
                    .role(Role::Alert)
                    .mb_4()
                    .rounded_lg()
                    .border_1()
                    .border_color(status_fail().opacity(0.35))
                    .bg(status_fail().opacity(0.06))
                    .px_3()
                    .py_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(status_fail())
                    .child(icon("alert-circle", 14.))
                    .child(error.clone())
                    .into_any_element(),
            );
        }
        if let Some((message, error)) = &self.mcp.notice {
            let tint = if *error { status_fail() } else { content(0.62) };
            let notice = div()
                .id("settings-mcp-notice")
                .debug_selector(|| "settings-mcp-notice".into())
                .role(if *error { Role::Alert } else { Role::Status })
                .mb_4()
                .flex()
                .items_center()
                .gap_2()
                .text_size(px(11.5))
                .line_height(px(16.))
                .text_color(tint);
            let notice = if *error {
                notice
                    .rounded_md()
                    .border_1()
                    .border_color(tint.opacity(0.3))
                    .bg(tint.opacity(0.06))
                    .px_3()
                    .py_2()
            } else {
                notice.px_1().py_1()
            };
            page.push(
                notice
                    .child(div().size(px(5.)).rounded_full().bg(tint))
                    .child(message.clone())
                    .into_any_element(),
            );
        }

        let servers = self.mcp.registry.servers.clone();
        let narrow =
            self.scroll.bounds().size.width > px(0.) && self.scroll.bounds().size.width < px(560.);
        let mut rows: Vec<AnyElement> = Vec::new();
        if servers.is_empty() {
            rows.push(if loading {
                div()
                    .px_4()
                    .py(px(18.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(12.))
                    .text_color(content(0.45))
                    .child(icon("loader", 13.))
                    .child("Reading the Native Code registry…")
                    .into_any_element()
            } else {
                div()
                    .px_4()
                    .py_6()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(content(0.5))
                            .child("No servers in the Native Code registry yet."),
                    )
                    .child(
                        primary_button("mcp-empty-add", "Add server", busy)
                            .debug_selector(|| "settings-mcp-empty-add".into())
                            .on_click(cx.listener(|this, _, window, cx| {
                                if !this.mcp.busy {
                                    this.open_mcp_form(None, window, cx);
                                }
                            })),
                    )
                    .into_any_element()
            });
        }
        for (ix, server) in servers.iter().enumerate() {
            let name = server.name.clone();
            let enabled = server.enabled;
            let testing = self.mcp.testing.contains(&name);
            let health = self.mcp.health.get(&name);
            let health_ok = health.is_some_and(|health| health.ok);
            let (health_label, health_tint, health_detail) = health_badge(health, testing);
            let edit_focus = self
                .mcp
                .edit_focus
                .entry(name.clone())
                .or_insert_with(|| cx.focus_handle())
                .clone();
            let row_selector_name = name.clone();
            let name_element = div()
                .min_w_0()
                .truncate()
                .text_size(px(13.))
                .line_height(px(18.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(content(1.))
                .child(name.clone());
            let toggle_selector = format!("settings-mcp-toggle-server-{name}");
            let toggle_enabled = !enabled;
            let toggle_click_name = name.clone();
            let toggle = div()
                .id(SharedString::from(format!("mcp-toggle-{name}")))
                .debug_selector(move || toggle_selector.clone())
                .role(Role::Button)
                .aria_label(if enabled {
                    format!("Disable server {name}")
                } else {
                    format!("Enable server {name}")
                })
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(5.))
                .rounded_full()
                .border_1()
                .border_color(if enabled {
                    status_ok().opacity(0.28)
                } else {
                    content(0.2)
                })
                .when(enabled, |d| d.bg(status_ok().opacity(0.07)))
                .px(px(7.))
                .py(px(2.))
                .text_size(px(10.5))
                .line_height(px(14.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if enabled { status_ok() } else { content(0.48) })
                .when(busy, |d| d.opacity(0.4))
                .when(!busy, |d| {
                    let name = toggle_click_name.clone();
                    d.tab_index(0)
                        .focus(crate::primitives::focus_ring)
                        .cursor_pointer()
                        .hover(|s| s.border_color(content(0.3)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let name = name.clone();
                            this.mcp_mutate(cx, move |registry| {
                                let Some(server) = registry.server_mut(&name) else {
                                    return Err(format!("No MCP server named {name}"));
                                };
                                server.enabled = toggle_enabled;
                                Ok(format!(
                                    "MCP server {name} {}.",
                                    if toggle_enabled {
                                        "enabled"
                                    } else {
                                        "disabled"
                                    }
                                ))
                            });
                        }))
                })
                .child(div().size(px(5.)).rounded_full().bg(if enabled {
                    status_ok()
                } else {
                    content(0.45)
                }))
                .child(if enabled { "Enabled" } else { "Disabled" });

            let mut meta = format!("{} · {}", server.transport.id(), transport_summary(server));
            if let Some(description) = server
                .description
                .as_deref()
                .map(str::trim)
                .filter(|description| !description.is_empty())
            {
                meta.push_str(&format!(" · {description}"));
            }
            if !server.vault_references().is_empty() {
                meta.push_str(&format!(
                    " · vault: {}",
                    server.vault_references().join(", ")
                ));
            }
            let meta_row = div()
                .id(SharedString::from(format!("mcp-meta-{name}")))
                .min_w_0()
                .mt(px(2.))
                .truncate()
                .text_size(px(11.))
                .line_height(px(16.))
                .text_color(content(0.42))
                .tooltip(tooltip(meta.clone()))
                .child(meta);

            let health_selector = format!("settings-mcp-health-{name}");
            let health_tooltip = match &health_detail {
                Some(error) => format!("{health_label} · {error}"),
                None => format!("{health_label} · click to test"),
            };
            let health_aria = match &health_detail {
                Some(error) => {
                    format!("Health of {name}: {health_label}, {error}. Test handshake.")
                }
                None => format!("Health of {name}: {health_label}. Test handshake."),
            };
            let health_click_name = name.clone();
            let health_badge = div()
                .id(SharedString::from(format!("mcp-health-{name}")))
                .debug_selector(move || health_selector.clone())
                .role(Role::Button)
                .aria_label(health_aria)
                .tooltip(tooltip(health_tooltip))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(5.))
                .rounded_full()
                .border_1()
                .border_color(health_tint.opacity(0.28))
                .when(health_ok, |d| d.bg(health_tint.opacity(0.07)))
                .px(px(7.))
                .py(px(2.))
                .text_size(px(10.5))
                .line_height(px(14.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(health_tint)
                .when(testing || busy, |d| d.opacity(0.6))
                .when(!testing && !busy, |d| {
                    let name = health_click_name.clone();
                    d.tab_index(0)
                        .focus(crate::primitives::focus_ring)
                        .cursor_pointer()
                        .hover(|s| s.border_color(health_tint.opacity(0.55)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.mcp_test(name.clone(), cx);
                        }))
                })
                .child(div().size(px(5.)).rounded_full().bg(health_tint))
                .child(health_label.clone());

            let test_selector_name = name.clone();
            let test_click_name = name.clone();
            let test_button = secondary_button(
                SharedString::from(format!("mcp-test-{ix}")),
                "Test",
                false,
                busy || testing,
            )
            .debug_selector(move || format!("settings-mcp-test-{test_selector_name}"))
            .h(px(24.))
            .px(px(8.))
            .py_0()
            .text_size(px(11.))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.mcp.busy
                    && !this.mcp.import_busy
                    && !this.mcp.testing.contains(&test_click_name)
                {
                    this.mcp_test(test_click_name.clone(), cx);
                }
            }));

            let edit_selector_name = name.clone();
            let edit_server = server.clone();
            let edit_button = secondary_button(
                SharedString::from(format!("mcp-edit-{ix}")),
                "Edit",
                false,
                busy,
            )
            .debug_selector(move || format!("settings-mcp-edit-{edit_selector_name}"))
            .track_focus(&edit_focus)
            .h(px(24.))
            .px(px(8.))
            .py_0()
            .text_size(px(11.))
            .on_click(cx.listener(move |this, _, window, cx| {
                if !this.mcp.busy {
                    this.open_mcp_form(Some(edit_server.clone()), window, cx);
                }
            }));

            let menu_anchor = AnchorSlot::default();
            let menu_probe = menu_anchor.clone();
            let menu_name = name.clone();
            let menu_selector_name = name.clone();
            let menu_button = icon_action(
                SharedString::from(format!("mcp-menu-{ix}")),
                SharedString::from(format!("More actions for {name}")),
                "more-horizontal",
                24.,
                14.,
                0.55,
                busy,
            )
            .debug_selector(move || format!("settings-mcp-menu-{menu_selector_name}"))
            .tooltip(tooltip("More actions"))
            .child(menu_probe.probe())
            .when(!busy, |d| {
                let name = menu_name.clone();
                let anchor = menu_anchor.clone();
                d.on_click(cx.listener(move |this, _, window, cx| {
                    this.open_mcp_menu(name.clone(), anchor.clone(), window, cx);
                }))
            });

            let controls = div()
                .flex()
                .flex_shrink_0()
                .flex_wrap()
                .items_center()
                .gap_2()
                .map(|d| {
                    if narrow {
                        d.justify_start()
                    } else {
                        d.justify_end()
                    }
                })
                .child(health_badge)
                .child(test_button)
                .child(edit_button)
                .child(menu_button)
                .into_any_element();
            rows.push(
                div()
                    .debug_selector(move || format!("settings-mcp-server-{row_selector_name}"))
                    .when(ix > 0, |d| d.border_t_1().border_color(content(0.05)))
                    .px_4()
                    .py(px(13.))
                    .map(|d| {
                        if narrow {
                            d.flex().flex_col().items_stretch().gap_3()
                        } else {
                            d.flex().items_center().gap_3()
                        }
                    })
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(name_element)
                                    .child(toggle)
                                    .child(soft_chip("Native Code", content(0.55))),
                            )
                            .child(meta_row),
                    )
                    .child(controls)
                    .into_any_element(),
            );
        }
        let registry_title = div().flex().items_center().gap_2().child("Registry").child(
            div()
                .text_size(px(10.5))
                .line_height(px(14.))
                .font_weight(FontWeight::NORMAL)
                .text_color(content(0.35))
                .child(servers.len().to_string()),
        );
        page.push(self.group(Some("mcp-registry"), true, registry_title, None, None, rows));

        // --- Add / edit form ------------------------------------------------
        if self.mcp.form.is_some() {
            let editing = self
                .mcp
                .form
                .as_ref()
                .and_then(|form| form.original.clone());
            let transport = self.mcp.transport.clone();
            let mut form_rows: Vec<AnyElement> = vec![
                self.mcp_form_field("name", false, cx),
                self.mcp_form_field("description", false, cx),
                self.segmented(
                    "mcp-transport",
                    "MCP transport",
                    &transport,
                    &[("stdio", "stdio (local)"), ("http", "http (remote)")],
                    cx,
                    |this, value, cx| {
                        this.mcp.transport = value.into();
                        cx.notify();
                    },
                ),
            ];
            if transport == "http" {
                form_rows.push(self.mcp_form_field("url", false, cx));
                form_rows.push(self.mcp_form_field("headers", true, cx));
            } else {
                form_rows.push(self.mcp_form_field("command", false, cx));
                form_rows.push(self.mcp_form_field("args", false, cx));
                form_rows.push(self.mcp_form_field("env", true, cx));
                form_rows.push(self.mcp_form_field("cwd", false, cx));
            }
            form_rows.push(self.row(
                Some("mcp-form-enabled"),
                false,
                "Enabled",
                None,
                vec![self.toggle(
                    "mcp-form-enabled",
                    "Enabled",
                    self.mcp.enabled,
                    busy,
                    cx,
                    |this, on, cx| {
                        this.mcp.enabled = on;
                        cx.notify();
                    },
                )],
            ));
            form_rows.push(
                div()
                    .px_4()
                    .py(px(11.))
                    .text_size(px(11.5))
                    .line_height(px(16.))
                    .text_color(content(0.42))
                    .child("Credentials: use vault:<entry id or unique name> in env/headers JSON. Literal secrets are rejected by the Vault-backed display and never shown in logs or prompts.")
                    .into_any_element(),
            );
            let actions = vec![
                primary_button("mcp-save", "Save server", busy)
                    .debug_selector(|| "settings-mcp-save".into())
                    .on_click(cx.listener(|this, _, _, cx| this.mcp_save_form(cx)))
                    .into_any_element(),
                secondary_button("mcp-cancel", "Cancel", false, busy)
                    .debug_selector(|| "settings-mcp-cancel".into())
                    .on_click(
                        cx.listener(|this, _, window, cx| this.close_mcp_form(Some(window), cx)),
                    )
                    .into_any_element(),
            ];
            if editing.is_some() {
                form_rows.push(note("Editing an existing registry server."));
            } else {
                form_rows.push(note("Docker examples: searxng — command `docker`, args `run -i --rm …` with your local image; crawl4ai — `docker run -i --rm <your-crawl4ai-mcp-image>`. Use `host.docker.internal` to reach services on the host."));
            }
            form_rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_4()
                    .py(px(11.))
                    .children(actions)
                    .into_any_element(),
            );
            page.push(self.group(
                Some("mcp-form"),
                false,
                if editing.is_some() {
                    "Edit MCP server"
                } else {
                    "Add MCP server"
                },
                None,
                None,
                form_rows,
            ));
        }

        // --- Discovered in CLIs (grouped by server name) -------------------
        let registry_names: HashSet<String> = self
            .mcp
            .registry
            .servers
            .iter()
            .map(|server| server.name.clone())
            .collect();
        let discovered = self.mcp.discovered.clone();
        let groups = discovered_groups(&discovered);
        let discovered_count = groups.len();
        let mut discovered_rows: Vec<AnyElement> = Vec::new();
        if groups.is_empty() {
            discovered_rows.push(
                div()
                    .px_4()
                    .py_6()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(content(0.5))
                            .child("No MCP servers found in CLI configs for this project."),
                    )
                    .child(
                        secondary_button("mcp-empty-refresh", "Refresh", false, loading)
                            .debug_selector(|| "settings-mcp-empty-refresh".into())
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !this.mcp.loading {
                                    this.refresh_mcp_registry(cx);
                                }
                            })),
                    )
                    .into_any_element(),
            );
        } else {
            discovered_rows.push(
                div()
                    .border_b_1()
                    .border_color(content(0.05))
                    .px_4()
                    .py_2()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(11.))
                            .line_height(px(15.))
                            .text_color(content(0.42))
                            .child("Read from your CLI configs for this project."),
                    )
                    .child(
                        primary_button("mcp-import-all", "Import all", busy)
                            .debug_selector(|| "settings-mcp-import-all".into())
                            .h(px(24.))
                            .px(px(8.))
                            .py_0()
                            .text_size(px(11.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !this.mcp.import_busy {
                                    this.mcp_import(None, None, cx);
                                }
                            })),
                    )
                    .into_any_element(),
            );
            for (ix, group) in groups.iter().enumerate() {
                let collision = registry_names.contains(&group.name);
                let name = group.name.clone();
                let mut chips: Vec<AnyElement> = group
                    .providers
                    .iter()
                    .map(|provider| soft_chip(provider_label(provider), content(0.58)))
                    .collect();
                chips.extend(
                    group
                        .scopes
                        .iter()
                        .map(|scope| soft_chip(scope.clone(), content(0.42))),
                );
                if collision {
                    chips.push(soft_chip("Name collision", status_warn()));
                }
                let transports = group.transports.join(" / ");
                let sources = format!(
                    "{} · {} source{}",
                    transports,
                    group.sources,
                    if group.sources == 1 { "" } else { "s" }
                );
                let row_selector_name = name.clone();
                let import_selector_name = name.clone();
                let import_name = name.clone();
                let import_button = secondary_button(
                    SharedString::from(format!("mcp-import-{ix}")),
                    "Import",
                    false,
                    busy || collision,
                )
                .debug_selector(move || format!("settings-mcp-import-{import_selector_name}"))
                .h(px(24.))
                .px(px(8.))
                .py_0()
                .text_size(px(11.))
                .when(collision, |d| {
                    d.tooltip(tooltip("Already in the Native Code registry"))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.mcp.import_busy && !collision {
                        this.mcp_import(None, Some(import_name.clone()), cx);
                    }
                }));
                discovered_rows.push(
                    div()
                        .debug_selector(move || {
                            format!("settings-mcp-discovered-{row_selector_name}")
                        })
                        .when(ix > 0, |d| d.border_t_1().border_color(content(0.05)))
                        .px_4()
                        .py_3()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex()
                                        .items_center()
                                        .flex_wrap()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .line_height(px(17.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(content(0.95))
                                                .child(name),
                                        )
                                        .children(chips),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .line_height(px(15.))
                                        .text_color(content(0.4))
                                        .child(sources),
                                ),
                        )
                        .child(import_button)
                        .into_any_element(),
                );
            }
        }
        let discovered_title = format!("Discovered in CLIs · {discovered_count}");
        page.push(
            div()
                .debug_selector(|| "settings-group-mcp-discovered".into())
                .child(self.disclosure(
                    "mcp-discovered",
                    discovered_title,
                    None,
                    discovered_rows,
                    cx,
                ))
                .into_any_element(),
        );
        page
    }
}

fn provider_label(provider: &str) -> String {
    if provider == "claude_desktop" {
        "Claude Desktop".into()
    } else if provider == "pi" || provider == "omp" {
        provider.to_uppercase()
    } else {
        native_code_core::provider::Kind::from_id(provider)
            .label()
            .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn discovered(provider: &str, name: &str, scope: &str, transport: &str) -> McpConnection {
        McpConnection {
            provider: provider.into(),
            name: name.into(),
            scope: scope.into(),
            config_path: String::new(),
            transport: transport.into(),
            enabled: true,
        }
    }

    #[test]
    fn cli_discovery_groups_one_row_per_server_name() {
        let groups = discovered_groups(&[
            discovered("claude", "xkit", "user", "stdio"),
            discovered("claude", "xkit", "local", "stdio"),
            discovered("codex", "xkit", "user", "stdio"),
            discovered("opencode", "xkit", "user", "stdio"),
            discovered("cursor", "docs", "user", "http"),
        ]);
        assert_eq!(groups.len(), 2, "xkit must not repeat per CLI");
        let xkit = groups.iter().find(|group| group.name == "xkit").unwrap();
        assert_eq!(xkit.providers, ["claude", "codex", "opencode"]);
        assert_eq!(xkit.scopes, ["user", "local"]);
        assert_eq!(xkit.transports, ["stdio"]);
        assert_eq!(xkit.sources, 4);
        let docs = groups.iter().find(|group| group.name == "docs").unwrap();
        assert_eq!(docs.providers, ["cursor"]);
        assert_eq!(docs.scopes, ["user"]);
        assert_eq!(docs.transports, ["http"]);
        assert_eq!(docs.sources, 1);
    }

    #[test]
    fn failed_health_is_a_short_badge_with_error_detail() {
        let health = McpHealth {
            ok: false,
            tools: 0,
            latency_ms: 0,
            error: Some("connection refused".into()),
            checked_at_ms: 0,
        };
        let (label, _, detail) = health_badge(Some(&health), false);
        assert_eq!(label, "Failed");
        assert_eq!(detail.as_deref(), Some("connection refused"));
    }
}
