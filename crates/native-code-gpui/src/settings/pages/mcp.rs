//! Settings → MCP: Native Code's own server registry (persisted under app
//! data, injected ephemerally into every harness), with real handshake health
//! and a compact section for servers discovered in CLI configs.
use crate::{
    input::Input,
    settings::{
        SettingsView,
        widgets::{note, primary_button, secondary_button, status_badge},
    },
    theme::*,
};
use gpui::{AnyElement, Context, FontWeight, Hsla, SharedString, div, prelude::*, px};
use native_code_core::mcp::McpConnection;
use native_code_core::mcp_registry::{self, McpHealth, McpRegistry, McpServerDef, McpTransport};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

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

fn health_badge(health: Option<&McpHealth>, testing: bool) -> (String, Hsla) {
    if testing {
        return ("Testing…".into(), status_warn());
    }
    match health {
        None => ("Not tested".into(), content(0.45)),
        Some(health) if health.ok => (
            format!(
                "OK · {} tool{} · {} ms",
                health.tools,
                if health.tools == 1 { "" } else { "s" },
                health.latency_ms
            ),
            status_ok(),
        ),
        Some(health) => (
            health
                .error
                .clone()
                .unwrap_or_else(|| "Failed".into())
                .chars()
                .take(120)
                .collect(),
            status_fail(),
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
                format!("http · {url}")
            } else {
                format!("http · {url} · {} header(s)", headers.len())
            }
        }
    }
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

    fn open_mcp_form(&mut self, server: Option<McpServerDef>, cx: &mut Context<Self>) {
        self.mcp.notice = None;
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
        cx.notify();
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
            self.mcp.notice = Some(("MCP registry is unavailable without app data.".into(), true));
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
                self.mcp.notice = Some((error, true));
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
                self.mcp.notice = Some((error, true));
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
                        this.mcp.notice = Some((format!("Saved MCP server {saved_name}."), false));
                    }
                    Err(error) => this.mcp.notice = Some((error, true)),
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
            self.mcp.notice = Some(("MCP registry is unavailable without app data.".into(), true));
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
                        this.mcp.notice = Some((message, false));
                    }
                    Err(error) => this.mcp.notice = Some((error, true)),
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
            self.mcp.notice = Some(("MCP registry is unavailable without app data.".into(), true));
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
                        this.mcp.notice = Some((
                            if imported == 0 && skipped == 0 {
                                "Nothing new to import from CLI configs.".into()
                            } else {
                                format!(
                                    "Imported {imported} server(s) from CLI configs into Native Code; skipped {skipped}."
                                )
                            },
                            false,
                        ));
                    }
                    Err(error) => this.mcp.notice = Some((error, true)),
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
        let mut page: Vec<AnyElement> = Vec::new();
        page.push(
            div()
                .relative()
                .child(self.reveal_probe("mcp-servers"))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("MCP servers"),
                        )
                        .child(
                            div()
                                .mt_1()
                                .text_size(px(12.))
                                .text_color(content(0.55))
                                .child("Native Code registry · injected into every harness per turn, independent of the CLI."),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            secondary_button("refresh-mcp", "Refresh", false, self.mcp.loading)
                                .debug_selector(|| "settings-mcp-refresh".into())
                                .on_click(cx.listener(|this, _, _, cx| this.refresh_mcp_registry(cx))),
                        )
                        .child(
                            primary_button("add-mcp", "Add server", busy)
                                .debug_selector(|| "settings-add-mcp".into())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if !this.mcp.busy {
                                        this.open_mcp_form(None, cx);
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
                    .role(gpui::Role::Alert)
                    .mt_3()
                    .text_size(px(12.))
                    .text_color(gpui::rgb(0xf87171))
                    .child(error.clone())
                    .into_any_element(),
            );
        }
        if let Some((message, error)) = &self.mcp.notice {
            page.push(
                div()
                    .id("settings-mcp-notice")
                    .mt_3()
                    .text_size(px(12.))
                    .text_color(if *error { status_fail() } else { status_ok() })
                    .child(message.clone())
                    .into_any_element(),
            );
        }

        let mut rows: Vec<AnyElement> = vec![self.row(
            Some("mcp-enabled"),
            true,
            "MCP tools",
            Some("Global switch for Native Code registry servers on every turn.".into()),
            vec![self.toggle(
                "mcp-enabled",
                "MCP tools",
                self.mcp.registry.enabled,
                busy,
                cx,
                |this, on, cx| {
                    this.mcp_mutate(cx, move |registry| {
                        registry.enabled = on;
                        Ok(if on {
                            "MCP registry enabled.".into()
                        } else {
                            "MCP registry disabled; registry servers are no longer injected.".into()
                        })
                    });
                },
            )],
        )];
        let servers = self.mcp.registry.servers.clone();
        if servers.is_empty() {
            rows.push(note("No servers in the Native Code registry yet. Add one above or import from a CLI config below."));
        }
        for (ix, server) in servers.iter().enumerate() {
            let health = self.mcp.health.get(&server.name);
            let testing = self.mcp.testing.contains(&server.name);
            let (health_label, health_tint) = health_badge(health, testing);
            let name = server.name.clone();
            let label = div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(server.name.clone()),
                        )
                        .child(status_badge(
                            if server.enabled {
                                "Enabled"
                            } else {
                                "Disabled"
                            },
                            if server.enabled {
                                status_ok()
                            } else {
                                content(0.45)
                            },
                            false,
                        ))
                        .child(status_badge("Native Code", accent_color(), false)),
                )
                .child(
                    div()
                        .mt_1()
                        .text_size(px(11.))
                        .text_color(health_tint)
                        .child(format!("Health: {health_label}")),
                )
                .into_any_element();
            let mut detail = format!("{} · {}", server.transport.id(), transport_summary(server));
            if let Some(description) = &server.description {
                detail.push_str(&format!(" · {description}"));
            }
            if !server.vault_references().is_empty() {
                detail.push_str(&format!(
                    " · Vault refs: {}",
                    server.vault_references().join(", ")
                ));
            }
            let mut controls: Vec<AnyElement> = vec![
                secondary_button(
                    SharedString::from(format!("mcp-test-{ix}")),
                    "Test",
                    false,
                    busy || testing,
                )
                .debug_selector({
                    let name = server.name.clone();
                    move || format!("settings-mcp-test-{name}")
                })
                .on_click(cx.listener({
                    let name = server.name.clone();
                    move |this, _, _, cx| this.mcp_test(name.clone(), cx)
                }))
                .into_any_element(),
                secondary_button(
                    SharedString::from(format!("mcp-toggle-{ix}")),
                    if server.enabled { "Disable" } else { "Enable" },
                    false,
                    busy,
                )
                .debug_selector({
                    let name = server.name.clone();
                    move || format!("settings-mcp-toggle-server-{name}")
                })
                .on_click(cx.listener({
                    let name = server.name.clone();
                    let enabled = !server.enabled;
                    move |this, _, _, cx| {
                        let name = name.clone();
                        this.mcp_mutate(cx, move |registry| {
                            let Some(server) = registry.server_mut(&name) else {
                                return Err(format!("No MCP server named {name}"));
                            };
                            server.enabled = enabled;
                            Ok(format!(
                                "MCP server {name} {}.",
                                if enabled { "enabled" } else { "disabled" }
                            ))
                        });
                    }
                }))
                .into_any_element(),
                secondary_button(
                    SharedString::from(format!("mcp-edit-{ix}")),
                    "Edit",
                    false,
                    busy,
                )
                .debug_selector({
                    let name = server.name.clone();
                    move || format!("settings-mcp-edit-{name}")
                })
                .on_click(cx.listener({
                    let server = server.clone();
                    move |this, _, _, cx| this.open_mcp_form(Some(server.clone()), cx)
                }))
                .into_any_element(),
                secondary_button(
                    SharedString::from(format!("mcp-remove-{ix}")),
                    "Remove",
                    true,
                    busy,
                )
                .debug_selector({
                    let name = server.name.clone();
                    move || format!("settings-mcp-remove-{name}")
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    let name = name.clone();
                    this.mcp_mutate(cx, move |registry| {
                        registry.remove(&name)?;
                        Ok(format!("Removed MCP server {name}."))
                    });
                }))
                .into_any_element(),
            ];
            if testing {
                controls.push(note("Testing handshake (initialize + tools/list)…"));
            }
            rows.push(self.row(None, false, label, Some(detail.into()), controls));
        }
        page.push(self.group(Some("mcp-registry"), false, "Registry", None, None, rows));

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
            form_rows.push(note(
                "Credentials: use vault:<entry id or unique name> in env/headers JSON. Literal secrets are rejected by the Vault-backed display and never shown in logs or prompts.",
            ));
            let actions = vec![
                primary_button("mcp-save", "Save server", busy)
                    .debug_selector(|| "settings-mcp-save".into())
                    .on_click(cx.listener(|this, _, _, cx| this.mcp_save_form(cx)))
                    .into_any_element(),
                secondary_button("mcp-cancel", "Cancel", false, busy)
                    .debug_selector(|| "settings-mcp-cancel".into())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.mcp.form = None;
                        cx.notify();
                    }))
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

        // --- Discovered in CLIs (compact) ----------------------------------
        let registry_names: HashSet<String> = self
            .mcp
            .registry
            .servers
            .iter()
            .map(|server| server.name.clone())
            .collect();
        let discovered = self.mcp.discovered.clone();
        let mut discovered_rows: Vec<AnyElement> = Vec::new();
        if discovered.is_empty() {
            discovered_rows.push(note(
                "No MCP servers found in CLI configs for this project.",
            ));
        } else {
            let mut import_all = primary_button("mcp-import-all", "Import all", busy)
                .debug_selector(|| "settings-mcp-import-all".into())
                .on_click(cx.listener(|this, _, _, cx| this.mcp_import(None, None, cx)))
                .into_any_element();
            let _ = &mut import_all;
            discovered_rows.push(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_4()
                    .py(px(8.))
                    .child(note(
                        "Servers that only exist in a CLI stay visible here and can be imported into the Native Code registry. Native Code wins name collisions on Claude, Codex and OpenCode; Pi, omp and ACP may prefer their own file for the same name (shown as Name collision).",
                    ))
                    .child(import_all)
                    .into_any_element(),
            );
            for (ix, server) in discovered.iter().enumerate() {
                let collision = registry_names.contains(&server.name);
                let provider = server.provider.clone();
                let name = server.name.clone();
                let label = div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .child(server.name.clone()),
                    )
                    .child(status_badge(
                        format!("CLI: {}", provider_label(&server.provider)),
                        content(0.5),
                        false,
                    ))
                    .when(collision, |d| {
                        d.child(status_badge("Name collision", status_warn(), false))
                    })
                    .into_any_element();
                let detail: SharedString = format!(
                    "{} · {} · {}{}",
                    server.scope,
                    server.transport,
                    provider_label(&server.provider),
                    if server.enabled { "" } else { " · disabled" }
                )
                .into();
                let import = secondary_button(
                    SharedString::from(format!("mcp-import-{ix}")),
                    "Import",
                    false,
                    busy || collision,
                )
                .debug_selector({
                    let name = server.name.clone();
                    move || format!("settings-mcp-import-{name}")
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.mcp_import(Some(provider.clone()), Some(name.clone()), cx)
                }))
                .into_any_element();
                discovered_rows.push(self.row(None, false, label, Some(detail), vec![import]));
            }
        }
        page.push(self.group(
            Some("mcp-discovered"),
            false,
            "Discovered in CLIs",
            Some("Compact list read from your existing CLI configs.".into()),
            None,
            discovered_rows,
        ));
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
