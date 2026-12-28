//! Settings → MCP: Native Code's own server registry (persisted under app
//! data, injected ephemerally into every harness), with real handshake health
//! and a compact section for servers discovered in CLI configs.
use crate::{
    input::Input,
    settings::{
        Section, SettingsView,
        widgets::{
            Choice, Tone, area, empty, field, form, form_actions, icon_action, labelled, loading,
            notice, primary_button, secondary_button, status_badge, switch, titled, tooltip,
        },
    },
    theme::*,
};
use gpui::{
    AnyElement, Context, FocusHandle, Focusable, Hsla, Role, SharedString, Task, Window, div,
    prelude::*, px,
};
use native_code_core::mcp::McpConnection;
use native_code_core::mcp_registry::{
    self, McpHealth, McpRegistry, McpServerDef, McpTransport, ToolLoading,
};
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
    pub tool_loading: String,
    pub import_busy: bool,
    pub generation: u64,
    notice_generation: u64,
    notice_task: Option<Task<()>>,
    add_focus: Option<FocusHandle>,
    return_focus: Option<FocusHandle>,
    focus_return_pending: bool,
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
            tool_loading: "lazy".into(),
            import_busy: false,
            generation: 0,
            notice_generation: 0,
            notice_task: None,
            add_focus: None,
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

/// (label, example, multi-line).
fn form_spec(key: &'static str) -> (&'static str, &'static str, bool) {
    match key {
        "name" => ("Name", "searxng", false),
        "description" => ("Description", "Optional", false),
        "command" => ("Command", "docker", false),
        "args" => ("Arguments", "run -i --rm your-image", false),
        "env" => ("Environment", "{\"API_TOKEN\":\"vault:my-token\"}", true),
        "cwd" => ("Working directory", "Optional", false),
        "url" => ("URL", "http://127.0.0.1:8080/mcp", false),
        "headers" => (
            "Headers",
            "{\"Authorization\":\"Bearer vault:my-token\"}",
            true,
        ),
        _ => ("Value", "", false),
    }
}
/// What a field's name cannot say.
fn form_help(key: &'static str) -> Option<&'static str> {
    match key {
        "name" => Some("Lowercase letters, numbers and dashes."),
        "args" => Some("In Docker, host.docker.internal reaches services on this PC."),
        "url" => Some("A Streamable HTTP endpoint."),
        "env" | "headers" => Some(
            "A JSON object. For credentials use vault:<entry>; secrets written out are rejected.",
        ),
        _ => None,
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
                "{} tool{}",
                health.tools,
                if health.tools == 1 { "" } else { "s" },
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
        let return_focus = self
            .mcp
            .add_focus
            .clone()
            .unwrap_or_else(|| self.focus.clone());
        self.mcp.return_focus = Some(return_focus);
        self.mcp.notice = None;
        if let Some(server) = server {
            self.mcp.transport = server.transport.id().into();
            self.mcp.enabled = server.enabled;
            self.mcp.tool_loading = server.tool_loading.id().into();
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
            self.mcp.tool_loading = "lazy".into();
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
        if self.mcp.form.take().is_some() {
            if let Some(handle) = self.mcp.return_focus.take() {
                window.focus(&handle, cx);
            }
            cx.notify();
            return true;
        }
        false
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
        let tool_loading = if self.mcp.tool_loading == "eager" {
            ToolLoading::Eager
        } else {
            ToolLoading::Lazy
        };
        let def = McpServerDef {
            name,
            enabled,
            description,
            transport,
            timeout_ms: None,
            tool_loading,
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

    fn mcp_form_field(&mut self, key: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let (label, _, multiline) = form_spec(key);
        let input = self.mcp_input(key, multiline, cx);
        let selector = format!("settings-{}", form_key(key));
        let name = match form_help(key) {
            Some(why) => titled(label, why).into_any_element(),
            None => label.into_any_element(),
        };
        labelled(name, if multiline { area(input) } else { field(input) })
            .debug_selector(move || selector.clone())
            .into_any_element()
    }

    /// Refresh and Add server, beside the page's name.
    pub(super) fn mcp_actions(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.mcp.busy || self.mcp.import_busy;
        let add_focus = self
            .mcp
            .add_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                icon_action(
                    "refresh-mcp",
                    "Refresh MCP servers",
                    "refresh-cw",
                    28.,
                    14.,
                    0.55,
                    self.mcp.loading,
                )
                .debug_selector(|| "settings-mcp-refresh".into())
                .tooltip(tooltip("Refresh"))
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
            )
            .into_any_element()
    }

    pub(super) fn mcp_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let busy = self.mcp.busy || self.mcp.import_busy;
        let loading_registry = self.mcp.loading;
        let mut page: Vec<AnyElement> = Vec::new();
        if let Some(error) = &self.mcp.error {
            page.push(notice(
                "settings-page-error",
                Tone::Bad,
                error.clone(),
                None,
            ));
        }
        if let Some((message, error)) = &self.mcp.notice {
            page.push(notice(
                "settings-mcp-notice",
                if *error { Tone::Bad } else { Tone::Good },
                message.clone(),
                None,
            ));
        }
        if self.mcp.form.is_some() {
            page.push(self.mcp_form(busy, cx));
        }
        let enabled = self.toggle(
            "mcp-enabled",
            "MCP tools",
            self.mcp.registry.enabled,
            busy,
            cx,
            |this, on, cx| {
                this.mcp_mutate(cx, move |registry| {
                    registry.enabled = on;
                    Ok(if on {
                        "MCP tools are on.".into()
                    } else {
                        "MCP tools are off. Agents no longer get these servers.".into()
                    })
                });
            },
        );
        let lazy_tools = self.toggle(
            "mcp-lazy-tools",
            "Load MCP tools on demand",
            self.mcp.registry.lazy_tools,
            busy,
            cx,
            |this, on, cx| {
                this.mcp_mutate(cx, move |registry| {
                    registry.lazy_tools = on;
                    Ok(if on {
                        "New turns load MCP tools on demand to save context.".into()
                    } else {
                        "New turns inject every MCP tool eagerly.".into()
                    })
                });
            },
        );
        page.push(self.lead(vec![
            self.row(
                None,
                true,
                "MCP tools",
                Some("Offer these servers to every agent.".into()),
                vec![enabled],
            ),
            self.row(
                None,
                false,
                "Load tools on demand",
                Some(
                    "Use a compact gateway on harnesses without native tool search. Claude and Codex keep their own tool search."
                        .into(),
                ),
                vec![lazy_tools],
            ),
        ]));

        let servers = self.mcp.registry.servers.clone();
        let rows = if servers.is_empty() {
            vec![if loading_registry {
                loading("Reading servers…")
            } else {
                let add = primary_button("mcp-empty-add", "Add server", busy)
                    .debug_selector(|| "settings-mcp-empty-add".into())
                    .on_click(cx.listener(|this, _, window, cx| {
                        if !this.mcp.busy {
                            this.open_mcp_form(None, window, cx);
                        }
                    }))
                    .into_any_element();
                empty("globe", "No servers yet", None, Some(add)).into_any_element()
            }]
        } else {
            servers
                .iter()
                .enumerate()
                .map(|(ix, server)| self.mcp_server_row(ix, server, busy, cx))
                .collect()
        };
        page.push(
            div()
                .relative()
                .child(self.reveal_probe("mcp-servers"))
                .child(self.group(Some("mcp-registry"), false, "Servers", None, None, rows))
                .into_any_element(),
        );
        page.push(self.mcp_discovered(busy, cx));
        page
    }

    fn mcp_server_row(
        &self,
        ix: usize,
        server: &McpServerDef,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = server.name.clone();
        let enabled = server.enabled;
        let testing = self.mcp.testing.contains(&name);
        let health = self.mcp.health.get(&name);
        let (label, tint, detail) = health_badge(health, testing);
        let mut connection = transport_summary(server);
        if !server.vault_references().is_empty() {
            connection.push_str(&format!(
                " · vault: {}",
                server.vault_references().join(", ")
            ));
        }
        // What it does, when it says so; how it starts waits in the tooltip.
        let mut line = server
            .description
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map_or_else(|| connection.clone(), str::to_owned);
        if server.tool_loading.is_lazy() && self.mcp.registry.lazy_tools {
            line.push_str(" · on demand");
        }

        let health = {
            let selector = format!("settings-mcp-health-{name}");
            let name = name.clone();
            div()
                .id(SharedString::from(format!("mcp-health-{name}")))
                .debug_selector(move || selector.clone())
                .role(Role::Button)
                .aria_label(match &detail {
                    Some(error) => format!("Health of {name}: {label}, {error}. Test again."),
                    None => format!("Health of {name}: {label}. Test connection."),
                })
                .tooltip(tooltip(match detail {
                    Some(error) => error,
                    None => "Test connection".into(),
                }))
                .rounded_full()
                .border_1()
                .border_color(gpui::transparent_black())
                .when(!testing && !busy, |d| {
                    d.tab_index(0)
                        .focus_visible(crate::primitives::focus_ring)
                        .cursor_pointer()
                        .hover(|s| s.opacity(0.75))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.mcp_test(name.clone(), cx)),
                        )
                })
                .child(status_badge(label, tint, false))
                .into_any_element()
        };
        let toggle = {
            let selector = format!("settings-mcp-toggle-server-{name}");
            let name = name.clone();
            switch(
                SharedString::from(format!("mcp-toggle-{name}")),
                format!("Use {name}"),
                enabled,
                busy,
            )
            .debug_selector(move || selector.clone())
            .when(!busy, |d| {
                d.on_click(cx.listener(move |this, _, _, cx| {
                    let name = name.clone();
                    this.mcp_mutate(cx, move |registry| {
                        let Some(server) = registry.server_mut(&name) else {
                            return Err(format!("No MCP server named {name}"));
                        };
                        server.enabled = !enabled;
                        Ok(format!("{name} is {}.", if enabled { "off" } else { "on" }))
                    });
                }))
            })
            .into_any_element()
        };
        let menu = {
            let (test, edit, remove) = (name.clone(), server.clone(), name.clone());
            self.more_menu(
                SharedString::from(format!("settings-mcp-menu-{name}")),
                format!("More for {name}"),
                busy,
                vec![
                    Choice::new(
                        format!("settings-mcp-test-{name}"),
                        "Test connection",
                        "refresh-cw",
                        move |this, _, cx| this.mcp_test(test.clone(), cx),
                    )
                    .disabled(testing),
                    Choice::new(
                        format!("settings-mcp-edit-{name}"),
                        "Edit…",
                        "pencil",
                        move |this, window, cx| this.open_mcp_form(Some(edit.clone()), window, cx),
                    ),
                    Choice::new(
                        format!("settings-mcp-remove-{name}"),
                        "Remove",
                        "trash",
                        move |this, _, cx| {
                            let name = remove.clone();
                            this.mcp_mutate(cx, move |registry| {
                                registry.remove(&name)?;
                                Ok(format!("Removed {name}."))
                            })
                        },
                    )
                    .danger(),
                ],
                cx,
            )
        };
        let title = div()
            .id(SharedString::from(format!("mcp-meta-{name}")))
            .truncate()
            .tooltip(tooltip(format!("{} · {connection}", server.transport.id())))
            .child(name.clone());
        div()
            .debug_selector(move || format!("settings-mcp-server-{name}"))
            .child(self.row(
                None,
                ix == 0,
                title,
                Some(line.into()),
                vec![health, toggle, menu],
            ))
            .into_any_element()
    }

    fn mcp_form(&mut self, busy: bool, cx: &mut Context<Self>) -> AnyElement {
        let editing = self
            .mcp
            .form
            .as_ref()
            .is_some_and(|form| form.original.is_some());
        let transport = self.mcp.transport.clone();
        let mut fields = vec![
            self.mcp_form_field("name", cx),
            self.mcp_form_field("description", cx),
            labelled(
                "Runs",
                div().flex().child(self.segmented(
                    "mcp-transport",
                    "MCP transport",
                    &transport,
                    &[("stdio", "On this PC"), ("http", "Over HTTP")],
                    cx,
                    |this, value, cx| {
                        this.mcp.transport = value.into();
                        cx.notify();
                    },
                )),
            )
            .into_any_element(),
        ];
        for key in if transport == "http" {
            ["url", "headers"].as_slice()
        } else {
            ["command", "args", "env", "cwd"].as_slice()
        } {
            fields.push(self.mcp_form_field(key, cx));
        }
        let enabled = self.toggle(
            "mcp-form-enabled",
            "Enabled",
            self.mcp.enabled,
            busy,
            cx,
            |this, on, cx| {
                this.mcp.enabled = on;
                cx.notify();
            },
        );
        let loading = self.mcp.tool_loading.clone();
        fields.push(
            labelled(
                "Tools",
                div().flex().child(self.segmented(
                    "mcp-tool-loading",
                    "MCP tool loading",
                    &loading,
                    &[("lazy", "On demand"), ("eager", "Always loaded")],
                    cx,
                    |this, value, cx| {
                        this.mcp.tool_loading = value.into();
                        cx.notify();
                    },
                )),
            )
            .into_any_element(),
        );
        fields.push(
            div()
                .flex()
                .items_center()
                .gap(px(9.))
                .text_size(px(12.5))
                .child(enabled)
                .child("Enabled")
                .child(div().flex_1())
                .child(form_actions(vec![
                    secondary_button("mcp-cancel", "Cancel", false, busy)
                        .debug_selector(|| "settings-mcp-cancel".into())
                        .on_click(
                            cx.listener(|this, _, window, cx| {
                                this.close_mcp_form(Some(window), cx)
                            }),
                        )
                        .into_any_element(),
                    primary_button("mcp-save", "Save server", busy)
                        .debug_selector(|| "settings-mcp-save".into())
                        .on_click(cx.listener(|this, _, _, cx| this.mcp_save_form(cx)))
                        .into_any_element(),
                ]))
                .into_any_element(),
        );
        div()
            .pb(px(30.))
            .child(self.group(
                Some("mcp-form"),
                true,
                if editing { "Edit server" } else { "New server" },
                None,
                None,
                vec![form(fields)],
            ))
            .into_any_element()
    }

    /// Servers in the CLIs' own configs, one row per name, ready to import.
    fn mcp_discovered(&self, busy: bool, cx: &mut Context<Self>) -> AnyElement {
        let groups = discovered_groups(&self.mcp.discovered);
        let count = groups.len();
        let mut rows: Vec<AnyElement> = Vec::new();
        if groups.is_empty() {
            let refresh = secondary_button("mcp-empty-refresh", "Refresh", false, self.mcp.loading)
                .debug_selector(|| "settings-mcp-empty-refresh".into())
                .on_click(cx.listener(|this, _, _, cx| {
                    if !this.mcp.loading {
                        this.refresh_mcp_registry(cx);
                    }
                }))
                .into_any_element();
            rows.push(
                empty("globe", "None for this project", None, Some(refresh)).into_any_element(),
            );
        } else {
            let import = secondary_button("mcp-import-all", "Import all", false, busy)
                .debug_selector(|| "settings-mcp-import-all".into())
                .on_click(cx.listener(|this, _, _, cx| {
                    if !this.mcp.import_busy {
                        this.mcp_import(None, None, cx);
                    }
                }))
                .into_any_element();
            rows.push(self.row(
                None,
                true,
                "Share them with every agent",
                None,
                vec![import],
            ));
        }
        for (ix, group) in groups.into_iter().enumerate() {
            let known = self.mcp.registry.server(&group.name).is_some();
            let selector = format!("settings-mcp-import-{}", group.name);
            let name = group.name.clone();
            let import = if known {
                status_badge("Added", content(0.5), false)
            } else {
                secondary_button(
                    SharedString::from(format!("mcp-import-{ix}")),
                    "Import",
                    false,
                    busy,
                )
                .aria_label(format!("Import {name}"))
                .debug_selector(move || selector.clone())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.mcp.import_busy {
                        this.mcp_import(None, Some(name.clone()), cx);
                    }
                }))
                .into_any_element()
            };
            let providers: Vec<_> = group.providers.iter().map(|p| provider_label(p)).collect();
            let line = format!(
                "{} · {} · {}",
                providers.join(", "),
                group.scopes.join(", "),
                group.transports.join(" / ")
            );
            let selector = format!("settings-mcp-discovered-{}", group.name);
            rows.push(
                div()
                    .debug_selector(move || selector.clone())
                    .child(self.row(None, false, group.name, Some(line.into()), vec![import]))
                    .into_any_element(),
            );
        }
        div()
            .debug_selector(|| "settings-group-mcp-discovered".into())
            .child(self.disclosure(
                "mcp-discovered",
                "From your CLIs",
                Some(status_count(count)),
                rows,
                cx,
            ))
            .into_any_element()
    }
}

/// A quiet count at the end of a disclosure's header.
fn status_count(count: usize) -> AnyElement {
    div()
        .text_size(px(12.))
        .line_height(px(17.))
        .text_color(content(0.45))
        .child(count.to_string())
        .into_any_element()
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
