//! Settings → Computer Use: native Windows Computer Use (Cua Driver engine),
//! integrated browser enablement, diagnostics and per-thread / per-Bot access.
//!
//! Layout, from top to bottom: a status summary card (health badge, master
//! toggle, engine action and feedback), the essential controls, per-thread /
//! per-Bot overrides, and two disclosure sections — engine diagnostics and
//! requirements — that stay collapsed until opened.
use crate::{
    settings::{
        CapabilityTarget, Section, SettingsEvent, SettingsView,
        widgets::{note, secondary_button, status_badge},
    },
    theme::*,
};
use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, Hsla, Role, SharedString, Task, div,
    prelude::*, px,
};
use native_code_core::capabilities::{Capability, CapabilityOverride, CapabilitySource};
use native_code_core::computer::{ComputerConfig, ComputerStatus, EngineInfo, RuntimeInfo};
use std::time::Duration;

#[derive(Default)]
pub(crate) struct ComputerState {
    pub status: Option<ComputerStatus>,
    pub loading: bool,
    pub busy: Option<String>,
    pub notice: Option<(String, bool)>,
    pub poll: Option<Task<()>>,
    pub refresh_task: Option<Task<()>>,
    pub generation: u64,
}

/// Semantic tint for a probe or daemon status string (`ok`, `warn`, `fail`…).
fn status_tint(status: &str) -> Hsla {
    match status {
        "ok" | "ready" | "running" => status_ok(),
        "warn" | "update" => status_warn(),
        "fail" | "error" => status_fail(),
        _ => content(0.5),
    }
}

/// A full-width line inside a card, separated by a hairline: busy/loading
/// hints and action feedback, tinted with the semantic status colors.
fn feedback_line(message: &str, color: Hsla) -> AnyElement {
    div()
        .px_4()
        .py(px(12.))
        .border_t_1()
        .border_color(content(0.05))
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(color)
        .child(message.to_owned())
        .into_any_element()
}

fn short_path(path: &str, max: usize) -> String {
    let chars: Vec<char> = path.chars().collect();
    if chars.len() <= max {
        return path.to_owned();
    }
    let tail: String = chars[chars.len() - (max.saturating_sub(1))..]
        .iter()
        .collect();
    format!("…{tail}")
}

fn engine_badge(engine: &EngineInfo) -> (&'static str, Hsla) {
    if !engine.found {
        ("Not installed", status_fail())
    } else if !engine.supported {
        ("Update required", status_warn())
    } else if engine.needs_update {
        ("Update available", status_warn())
    } else {
        ("Ready", status_ok())
    }
}

fn runtime_badge(runtime: &RuntimeInfo) -> (&'static str, Hsla) {
    match runtime.state.as_str() {
        "running" => ("Running", status_ok()),
        "starting" => ("Starting…", status_warn()),
        "error" => ("Error", status_fail()),
        "stopped" => ("Stopped", status_warn()),
        _ => ("Disabled", content(0.5)),
    }
}

fn source_label(source: CapabilitySource) -> &'static str {
    match source {
        CapabilitySource::Thread => "thread",
        CapabilitySource::Bot => "bot",
        CapabilitySource::Global => "global",
    }
}

impl SettingsView {
    fn computer_service(
        &self,
    ) -> Option<std::sync::Arc<native_code_core::computer::ComputerService>> {
        native_code_core::computer::global()
    }

    fn computer_config_from_prefs(&self) -> ComputerConfig {
        ComputerConfig {
            enabled: self.prefs.computer_use_enabled,
            permission_mode: self.prefs.computer_permission_mode.clone(),
            background_only: self.prefs.computer_background_only,
            preview: self.prefs.computer_use_preview,
        }
    }

    /// Refresh status (engine version, doctor, machine daemon) off the UI thread.
    pub(in crate::settings) fn refresh_computer(&mut self, cx: &mut Context<Self>) {
        let Some(service) = self.computer_service() else {
            self.computer.loading = false;
            self.computer.status = None;
            cx.notify();
            return;
        };
        self.computer.generation = self.computer.generation.wrapping_add(1);
        let generation = self.computer.generation;
        self.computer.loading = true;
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { service.refresh_status() });
        self.computer.refresh_task = Some(cx.spawn(async move |this, cx| {
            let status = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.computer.generation != generation {
                    return;
                }
                this.computer.status = Some(status);
                this.computer.loading = false;
                cx.notify();
            });
        }));
    }

    /// Applies the current preferences to the shared service on a worker
    /// thread. When `restart` is true and Computer Use is enabled, restarts
    /// the private Cua Driver runtime so a mode change is validated live.
    fn sync_computer_runtime(&mut self, cx: &mut Context<Self>, restart: bool) {
        let Some(service) = self.computer_service() else {
            return;
        };
        let config = self.computer_config_from_prefs();
        let should_restart = restart && config.enabled;
        self.computer.generation = self.computer.generation.wrapping_add(1);
        let generation = self.computer.generation;
        if should_restart {
            self.computer.busy = Some("Applying Computer Use settings…".into());
        }
        cx.notify();
        let work = cx.background_executor().spawn(async move {
            service.configure(config.clone());
            if should_restart {
                let started = service.restart_runtime();
                if let Err(error) = started {
                    let mut status = service.status();
                    status.runtime.last_error = Some(error);
                    return Ok::<_, String>(status);
                }
            } else if !config.enabled && restart {
                service.stop_runtime(None);
            }
            Ok::<_, String>(service.refresh_status())
        });
        self.computer.refresh_task = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.computer.generation != generation {
                    return;
                }
                this.computer.busy = None;
                match outcome {
                    Ok(status) => {
                        if let Some(error) = status.runtime.last_error.clone().filter(|_| {
                            status.runtime.state == "error" && this.prefs.computer_use_enabled
                        }) {
                            this.computer.notice = Some((error, true));
                        } else if !this.prefs.computer_use_enabled {
                            this.computer.notice = None;
                        }
                        this.computer.status = Some(status);
                    }
                    Err(error) => {
                        this.computer.notice = Some((error, true));
                    }
                }
                cx.notify();
            });
        }));
    }

    fn install_computer_driver(&mut self, cx: &mut Context<Self>) {
        let Some(service) = self.computer_service() else {
            return;
        };
        if self.computer.busy.is_some() || !cfg!(all(target_os = "windows", target_arch = "x86_64"))
        {
            return;
        }
        self.computer.generation = self.computer.generation.wrapping_add(1);
        let generation = self.computer.generation;
        self.computer.busy = Some(format!(
            "Downloading and verifying Cua Driver {}…",
            native_code_core::computer::PINNED_VERSION
        ));
        self.computer.notice = None;
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { service.install_managed() });
        self.computer.refresh_task = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.computer.generation != generation {
                    return;
                }
                this.computer.busy = None;
                match outcome {
                    Ok(status) => {
                        this.computer.status = Some(status);
                        this.computer.notice = Some((
                            format!(
                                "Cua Driver {} installed and verified in Native Code's data directory.",
                                native_code_core::computer::PINNED_VERSION
                            ),
                            false,
                        ));
                    }
                    Err(error) => {
                        this.computer.notice = Some((error, true));
                        if let Some(service) = native_code_core::computer::global() {
                            this.computer.status = Some(service.status());
                        }
                    }
                }
                cx.notify();
            });
        }));
    }

    fn test_computer_preview(&mut self, cx: &mut Context<Self>) {
        let Some(service) = self.computer_service() else {
            return;
        };
        if self.computer.busy.is_some() {
            return;
        }
        self.computer.generation = self.computer.generation.wrapping_add(1);
        let generation = self.computer.generation;
        self.computer.busy = Some("Starting a short live desktop preview…".into());
        self.computer.notice = None;
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { service.test_preview() });
        self.computer.refresh_task = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.computer.generation != generation {
                    return;
                }
                this.computer.busy = None;
                match outcome {
                    Ok(()) => {
                        this.computer.notice = Some((
                            "Live preview test started (8 s). The floating card shows the desktop capture without taking focus."
                                .into(),
                            false,
                        ));
                    }
                    Err(error) => {
                        this.computer.notice = Some((error, true));
                    }
                }
                if let Some(service) = native_code_core::computer::global() {
                    this.computer.status = Some(service.status());
                }
                cx.notify();
            });
        }));
    }

    fn restart_computer_driver(&mut self, cx: &mut Context<Self>) {
        let Some(service) = self.computer_service() else {
            return;
        };
        if self.computer.busy.is_some() || !self.prefs.computer_use_enabled {
            return;
        }
        self.computer.generation = self.computer.generation.wrapping_add(1);
        let generation = self.computer.generation;
        let config = self.computer_config_from_prefs();
        self.computer.busy = Some("Starting Cua Driver runtime…".into());
        self.computer.notice = None;
        cx.notify();
        let work = cx.background_executor().spawn(async move {
            service.configure(config);
            service.restart_runtime()?;
            Ok::<_, String>(service.refresh_status())
        });
        self.computer.refresh_task = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.computer.generation != generation {
                    return;
                }
                this.computer.busy = None;
                match outcome {
                    Ok(status) => {
                        if status.runtime.state == "error" {
                            let error = status
                                .runtime
                                .last_error
                                .clone()
                                .unwrap_or_else(|| "Cua Driver failed to start.".into());
                            this.computer.notice = Some((error, true));
                        } else {
                            this.computer.notice = Some((
                                format!(
                                    "Runtime running (pid {}). Background-only mode: {}.",
                                    status
                                        .runtime
                                        .pid
                                        .map(|pid| pid.to_string())
                                        .unwrap_or_else(|| "?".into()),
                                    if status.background_only { "on" } else { "off" }
                                ),
                                false,
                            ));
                        }
                        this.computer.status = Some(status);
                    }
                    Err(error) => {
                        this.computer.notice = Some((error, true));
                        if let Some(service) = native_code_core::computer::global() {
                            this.computer.status = Some(service.status());
                        }
                    }
                }
                cx.notify();
            });
        }));
    }

    /// Polls the cached service status (no process spawning) while the page is
    /// open so engine state reflects agent activity; full diagnostics only run
    /// on entry and explicit refresh.
    pub(in crate::settings) fn watch_computer(&mut self, cx: &mut Context<Self>) {
        if self.section != Section::ComputerUse {
            self.computer.poll = None;
            return;
        }
        self.refresh_computer(cx);
        self.computer.poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(1500))
                    .await;
                let alive = this.update(cx, |this, cx| {
                    if this.section != Section::ComputerUse {
                        return false;
                    }
                    if let Some(service) = native_code_core::computer::global() {
                        let status = service.status();
                        if this.computer.status.as_ref() != Some(&status) {
                            this.computer.status = Some(status);
                            cx.notify();
                        }
                    }
                    true
                });
                if !alive.unwrap_or(false) {
                    break;
                }
            }
        }));
    }

    fn copy_install_command(&mut self, cx: &mut Context<Self>) {
        let command = self
            .computer
            .status
            .as_ref()
            .map(|status| status.install_command.clone())
            .unwrap_or_else(|| native_code_core::computer::INSTALL_COMMAND.to_owned());
        cx.write_to_clipboard(ClipboardItem::new_string(command));
        self.computer.notice = Some((
            "Official install command copied to the clipboard.".into(),
            false,
        ));
        cx.notify();
    }

    fn capability_choice(
        &self,
        target: &CapabilityTarget,
        is_mono: bool,
        capability: Capability,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut controls = Vec::new();
        let current = target.overrides.get(capability);
        let mut buttons = Vec::new();
        for option in CapabilityOverride::ALL {
            let selected = current == option;
            let key = target.key.clone();
            let id = SharedString::from(format!(
                "cap-{}-{}-{}-{}",
                if is_mono { "mono" } else { "thread" },
                target.key,
                capability.id(),
                option.id()
            ));
            buttons.push(
                div()
                    .id(id)
                    .debug_selector(move || {
                        format!(
                            "settings-cap-{}-{}-{}-{}",
                            if is_mono { "mono" } else { "thread" },
                            target.key,
                            capability.id(),
                            option.id()
                        )
                    })
                    .role(Role::RadioButton)
                    .aria_label(format!(
                        "{} {}: {}",
                        target.label,
                        capability.label(),
                        option.label()
                    ))
                    .aria_selected(selected)
                    .flex()
                    .justify_center()
                    .rounded(px(5.))
                    .px(px(7.))
                    .py(px(2.))
                    .cursor_pointer()
                    .map(|d| {
                        if selected {
                            d.bg(content(0.14)).text_color(content(1.))
                        } else {
                            d.text_color(content(0.45))
                                .hover(|s| s.text_color(content(1.)))
                        }
                    })
                    .child(option.label())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if is_mono {
                            cx.emit(SettingsEvent::SetMonoCapability {
                                mono: key.clone(),
                                capability,
                                value: option,
                            });
                        } else if let Ok(session) = key.parse::<i64>() {
                            cx.emit(SettingsEvent::SetSessionCapability {
                                session,
                                capability,
                                value: option,
                            });
                        }
                        this.computer.notice = None;
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        let effective = target.effective.get(capability);
        let source = source_label(target.effective.source(capability));
        controls.push(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(px(72.))
                        .flex_shrink_0()
                        .text_size(px(11.))
                        .text_color(content(0.55))
                        .child(capability.label()),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(2.))
                        .rounded_md()
                        .border_1()
                        .border_color(content(0.1))
                        .p(px(2.))
                        .text_size(px(11.))
                        .line_height(px(15.))
                        .children(buttons),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(if effective {
                            accent_color()
                        } else {
                            content(0.45)
                        })
                        .child(format!(
                            "→ {} ({source})",
                            if effective { "On" } else { "Off" },
                        )),
                )
                .into_any_element(),
        );
        controls
    }

    fn capability_row(
        &self,
        target: &CapabilityTarget,
        is_mono: bool,
        first: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(content(1.))
                    .child(target.label.clone()),
            )
            .into_any_element();
        let mut controls = Vec::new();
        for capability in Capability::ALL {
            controls.extend(self.capability_choice(target, is_mono, capability, cx));
        }
        self.row(
            None,
            first,
            label,
            Some(target.detail.clone().into()),
            vec![
                div()
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(px(4.))
                    .children(controls)
                    .into_any_element(),
            ],
        )
    }

    pub(super) fn computer_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.prefs.clone();
        let status = self.computer.status.clone();
        let supported = status
            .as_ref()
            .map(|s| s.platform_supported)
            .unwrap_or(cfg!(target_os = "windows"));
        let busy = self.computer.busy.clone();
        let notice = self.computer.notice.clone();
        let loading = self.computer.loading;
        let engine = status.as_ref().map(|s| &s.engine);
        let engine_found = engine.is_some_and(|engine| engine.found);
        let engine_supported = engine.is_some_and(|engine| engine.supported);
        let engine_needs_update = engine.is_some_and(|engine| engine.needs_update);
        let managed = engine.is_some_and(|engine| engine.managed);
        let engine_label = match (engine_found, engine_supported, engine_needs_update) {
            (false, _, _) => format!(
                "Install Cua Driver {}",
                native_code_core::computer::PINNED_VERSION
            ),
            (true, false, _) => format!("Update to {}", native_code_core::computer::PINNED_VERSION),
            (true, true, true) => {
                format!("Update to {}", native_code_core::computer::PINNED_VERSION)
            }
            (true, true, false) if managed => "Repair install".into(),
            _ => format!("Reinstall {}", native_code_core::computer::PINNED_VERSION),
        };

        // One badge and one line answer "is Computer Use active and sane?".
        let (summary_label, summary_tint): (&'static str, Hsla) = if !p.computer_use_enabled {
            ("Off", content(0.5))
        } else if let Some(status) = &status {
            if status.runtime.state == "error" {
                ("Error", status_fail())
            } else if !status.engine.found {
                ("Not installed", status_fail())
            } else if !status.engine.supported {
                ("Update required", status_warn())
            } else if status.engine.needs_update {
                ("Update available", status_warn())
            } else if status.runtime.state == "running" {
                ("Running", status_ok())
            } else {
                ("Ready", status_ok())
            }
        } else if loading {
            ("Checking…", content(0.5))
        } else {
            ("Unavailable", content(0.5))
        };
        let status_line: SharedString = match &status {
            Some(s) => {
                let engine_part = match (&s.engine.version, s.engine.found) {
                    (Some(version), true) => format!("Cua Driver {version}"),
                    (_, true) => "Cua Driver installed (version unknown)".to_owned(),
                    (_, false) => format!("Cua Driver not installed · target {}", s.pinned_version),
                };
                let runtime_part = match (
                    s.runtime.pid,
                    s.runtime.last_error.as_ref(),
                    s.runtime.state.as_str(),
                ) {
                    (_, Some(error), "error") => error.clone(),
                    (Some(pid), _, _) => format!("runtime running · pid {pid}"),
                    (None, _, "running") => "runtime running".to_owned(),
                    (None, _, "starting") => "runtime starting…".to_owned(),
                    (None, _, "stopped") => {
                        "ready · runtime starts on the first Computer Use call".to_owned()
                    }
                    _ => "runtime stopped".to_owned(),
                };
                format!("{engine_part} · {runtime_part}").into()
            }
            None => "Engine status appears here once the desktop shell initializes.".into(),
        };
        let engine_detail: SharedString = match &status {
            Some(s) => match (&s.engine.path, &s.engine.version) {
                (Some(path), Some(version)) => format!(
                    "{version} · {} · {}",
                    s.engine.source.as_deref().unwrap_or("unknown source"),
                    short_path(path, 72)
                )
                .into(),
                (Some(path), None) => {
                    format!("Found at {} (version unavailable)", short_path(path, 72)).into()
                }
                _ => s
                    .engine
                    .error
                    .clone()
                    .unwrap_or_else(|| {
                        format!(
                            "Not installed · pinned release {} downloads on demand",
                            s.pinned_version
                        )
                    })
                    .into(),
            },
            None => "Unavailable until the desktop shell initializes.".into(),
        };

        let mut page: Vec<AnyElement> = Vec::new();

        // --- Status card: master toggle, health badge, engine action --------
        let mut status_rows = vec![
            self.row(
                Some("computer-use-enabled"),
                true,
                "Enable Computer Use",
                Some(status_line),
                vec![
                    status_badge(summary_label, summary_tint, true),
                    self.toggle(
                        "computer-use-enabled",
                        "Enable Computer Use",
                        p.computer_use_enabled,
                        !supported,
                        cx,
                        |this, on, cx| {
                            this.update(cx, |p| p.computer_use_enabled = on);
                            this.sync_computer_runtime(cx, true);
                        },
                    ),
                ],
            ),
            self.row(
                None,
                false,
                "Cua Driver engine",
                Some(engine_detail),
                vec![
                    secondary_button(
                        "computer-install",
                        engine_label.clone(),
                        false,
                        busy.is_some() || !supported,
                    )
                    .child(engine_label.clone())
                    .debug_selector(|| "settings-computer-install".into())
                    .on_click(cx.listener(|this, _, _, cx| this.install_computer_driver(cx)))
                    .into_any_element(),
                ],
            ),
        ];
        // Feedback lives in the summary card so it stays visible even while
        // the diagnostics disclosure is collapsed.
        if let Some(message) = &busy {
            status_rows.push(feedback_line(message, content(0.55)));
        } else if loading {
            status_rows.push(feedback_line(
                "Refreshing engine status and diagnostics…",
                content(0.45),
            ));
        }
        if let Some((message, is_error)) = &notice {
            status_rows.push(feedback_line(
                message,
                if *is_error {
                    status_fail()
                } else {
                    status_ok()
                },
            ));
        }
        page.push(self.group(None, true, "Status", None, None, status_rows));

        // --- Essential controls ----------------------------------------------
        let control_rows = vec![
            self.row(
                Some("computer-permission-mode"),
                true,
                "Permission mode",
                Some("Standard protects the OS and logged-in profiles; Bounded allows Notepad and Character Map only.".into()),
                vec![self.segmented(
                    "computer-permission-mode",
                    "Permission mode",
                    &p.computer_permission_mode,
                    &[("standard", "Standard"), ("bounded", "Bounded")],
                    cx,
                    |this, value, cx| {
                        this.update(cx, |p| p.computer_permission_mode = value.into());
                        this.sync_computer_runtime(cx, true);
                    },
                )],
            ),
            self.row(
                Some("computer-background-only"),
                false,
                "Background only",
                Some("No focus steal or real mouse; foreground fallback when off.".into()),
                vec![self.toggle(
                    "computer-background-only",
                    "Background only",
                    p.computer_background_only,
                    false,
                    cx,
                    |this, on, cx| {
                        this.update(cx, |p| p.computer_background_only = on);
                        this.sync_computer_runtime(cx, true);
                    },
                )],
            ),
            self.row(
                Some("computer-preview"),
                false,
                "Live preview",
                Some("Floating capture while a turn runs.".into()),
                vec![self.toggle(
                    "computer-preview",
                    "Live preview",
                    p.computer_use_preview,
                    false,
                    cx,
                    |this, on, cx| {
                        this.update(cx, |p| p.computer_use_preview = on);
                        this.sync_computer_runtime(cx, false);
                    },
                )],
            ),
            self.row(
                Some("connectors-enabled"),
                false,
                "Connector tools",
                Some("Connected apps for agents. Apps and the Composio key live in Marketplace.".into()),
                vec![
                    secondary_button("open-marketplace", "Open Marketplace", false, false)
                        .debug_selector(|| "settings-open-marketplace".into())
                        .child(icon("marketplace", 13.).text_color(content(0.6)))
                        .child("Open Marketplace")
                        .on_click(cx.listener(|_, _, _, cx| {
                            cx.emit(SettingsEvent::OpenMarketplace)
                        }))
                        .into_any_element(),
                    self.toggle(
                        "connectors-tools",
                        "Connector tools",
                        p.connectors_enabled,
                        false,
                        cx,
                        |this, on, cx| this.update(cx, |p| p.connectors_enabled = on),
                    ),
                ],
            ),
            self.row(
                Some("browser-enabled"),
                false,
                "Integrated browser",
                Some("Browser panel and browser_* tools.".into()),
                vec![self.toggle(
                    "browser-enabled",
                    "Integrated browser",
                    p.browser_enabled,
                    false,
                    cx,
                    |this, on, cx| {
                        this.update(cx, |p| p.browser_enabled = on);
                        cx.notify();
                    },
                )],
            ),
        ];
        page.push(self.group(None, false, "Controls", None, None, control_rows));

        // --- Per-thread access ----------------------------------------------
        let threads = self.ctx.threads.clone();
        let mut thread_rows = Vec::new();
        for (ix, target) in threads.iter().enumerate() {
            thread_rows.push(self.capability_row(target, false, ix == 0, cx));
        }
        if threads.is_empty() {
            thread_rows.push(note("No threads yet."));
        } else {
            thread_rows.push(note("Thread → Bot → global. Inherit keeps the next level."));
        }
        page.push(self.group(
            Some("capability-threads"),
            false,
            "Threads",
            Some("Per-thread overrides.".into()),
            None,
            thread_rows,
        ));

        // --- Per-Bot access --------------------------------------------------
        let monos = self.ctx.monos.clone();
        let mut bot_rows = Vec::new();
        for (ix, mono) in monos.iter().enumerate() {
            let target = CapabilityTarget {
                key: mono.id.clone(),
                label: mono.name.clone(),
                detail: if mono.projects.is_empty() {
                    "No projects yet".into()
                } else {
                    format!(
                        "Works on {}{}",
                        mono.projects.join(", "),
                        if mono.show { "" } else { " · hidden launches" }
                    )
                },
                overrides: mono.overrides,
                effective: mono.effective,
            };
            bot_rows.push(self.capability_row(&target, true, ix == 0, cx));
        }
        if monos.is_empty() {
            bot_rows.push(note("No Bots yet."));
        } else {
            bot_rows.push(note("Bot defaults apply unless a thread overrides them."));
        }
        page.push(self.group(
            Some("capability-bots"),
            false,
            "Bots",
            Some("Per-Bot defaults.".into()),
            None,
            bot_rows,
        ));

        // --- Engine and diagnostics (disclosure, closed by default) ----------
        let mut engine_rows: Vec<AnyElement> = Vec::new();
        if let Some(status) = &status {
            let (runtime_text, runtime_tint) = runtime_badge(&status.runtime);
            let runtime_desc = match (
                status.runtime.pid,
                &status.runtime.last_error,
                status.runtime.state.as_str(),
            ) {
                (_, Some(error), "error") => error.clone(),
                (Some(pid), _, _) => format!(
                    "Private `cua-driver mcp --direct` process (pid {pid}) · {} mode · background-only {}",
                    status.permission_mode,
                    if status.background_only { "on" } else { "off" }
                ),
                (None, _, "stopped") => {
                    "Enabled and ready; starts on the next Computer Use tool call.".into()
                }
                (None, _, "running") => "Running.".into(),
                _ => {
                    "Disabled. Turn on Enable Computer Use above to let agents drive desktop apps."
                        .into()
                }
            };
            engine_rows.push(self.row(
                None,
                true,
                "Private runtime",
                Some(runtime_desc.into()),
                vec![status_badge(runtime_text, runtime_tint, true)],
            ));
            if let Some(daemon) = &status.daemon {
                let (daemon_label, daemon_tint) = if daemon.running {
                    ("Detected (unused)", status_warn())
                } else {
                    ("Not running", status_ok())
                };
                engine_rows.push(self.row(
                    None,
                    false,
                    "Machine daemon",
                    Some(daemon.summary.clone().into()),
                    vec![status_badge(daemon_label, daemon_tint, true)],
                ));
            }
            engine_rows.push(self.row(
                None,
                false,
                "Version target",
                Some(
                    format!(
                        "Pinned {} ({}) · minimum {} · MIT license. Downloads are SHA-256 verified before installation.",
                        status.pinned_version,
                        native_code_core::computer::RELEASE_TAG,
                        status.min_version
                    )
                    .into(),
                ),
                vec![],
            ));
            if let Some(doctor) = &status.doctor {
                if doctor.probes.is_empty() {
                    let doctor_msg = doctor
                        .error
                        .clone()
                        .unwrap_or_else(|| "No diagnostic probes reported.".into());
                    engine_rows.push(self.row(
                        None,
                        false,
                        "Doctor",
                        Some(doctor_msg.into()),
                        vec![],
                    ));
                } else {
                    for probe in &doctor.probes {
                        let mut desc = probe.message.clone();
                        if let Some(detail) = &probe.detail
                            && !detail.is_empty()
                        {
                            desc.push_str(&format!(" · {}", short_path(detail, 120)));
                        }
                        engine_rows.push(self.row(
                            None,
                            false,
                            probe.label.clone(),
                            Some(desc.into()),
                            vec![status_badge(
                                probe.status.clone(),
                                status_tint(&probe.status),
                                true,
                            )],
                        ));
                    }
                }
            } else if status.engine.found {
                let doctor_hint = if loading {
                    "Running diagnostics…".to_owned()
                } else {
                    "Probe desktop, UI Automation and windows.".to_owned()
                };
                engine_rows.push(self.row(None, false, "Doctor", Some(doctor_hint.into()), vec![]));
            }
            let allowlist = if status.bounded_apps.is_empty() {
                "Only Notepad and Character Map.".to_owned()
            } else {
                format!("{} · others refused.", status.bounded_apps.join(", "))
            };
            engine_rows.push(self.row(
                None,
                false,
                "Bounded allowlist",
                Some(allowlist.into()),
                vec![],
            ));
        } else {
            engine_rows.push(note("Status loads with the desktop shell."));
        }
        // Actions, grouped: runtime operations first, reference utilities after.
        let restart_disabled = busy.is_some() || !p.computer_use_enabled || !engine_supported;
        let preview_disabled = busy.is_some() || !engine_supported;
        engine_rows.push(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .px_4()
                .py(px(12.))
                .border_t_1()
                .border_color(content(0.05))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .children(vec![
                            secondary_button(
                                "computer-refresh",
                                "Refresh diagnostics",
                                false,
                                busy.is_some(),
                            )
                            .child("Refresh diagnostics")
                            .on_click(cx.listener(|this, _, _, cx| this.refresh_computer(cx)))
                            .into_any_element(),
                            secondary_button(
                                "computer-restart",
                                "Restart engine",
                                false,
                                restart_disabled,
                            )
                            .child("Restart engine")
                            .on_click(
                                cx.listener(|this, _, _, cx| this.restart_computer_driver(cx)),
                            )
                            .into_any_element(),
                            secondary_button(
                                "computer-test-preview",
                                "Test live preview (8 s)",
                                false,
                                preview_disabled,
                            )
                            .child("Test live preview (8 s)")
                            .debug_selector(|| "settings-computer-test-preview".into())
                            .on_click(cx.listener(|this, _, _, cx| this.test_computer_preview(cx)))
                            .into_any_element(),
                        ]),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .children(vec![
                            secondary_button(
                                "computer-copy-install",
                                "Copy install command",
                                false,
                                false,
                            )
                            .child("Copy install command")
                            .on_click(cx.listener(|this, _, _, cx| this.copy_install_command(cx)))
                            .into_any_element(),
                            secondary_button("computer-docs", "Open Cua Driver docs", false, false)
                                .child("Open Cua Driver docs")
                                .on_click(|_, _, cx| {
                                    cx.open_url(native_code_core::computer::DOCS_URL)
                                })
                                .into_any_element(),
                        ]),
                )
                .into_any_element(),
        );
        let diagnostics_summary = status.as_ref().map(|s| {
            let (label, tint) = engine_badge(&s.engine);
            status_badge(label, tint, false)
        });
        let subheading = |text: &'static str| {
            div()
                .px_4()
                .pt_3()
                .pb_1()
                .text_size(px(10.5))
                .line_height(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(content(0.38))
                .child(text)
                .into_any_element()
        };
        let mut advanced_rows = vec![subheading("Engine and diagnostics")];
        advanced_rows.extend(engine_rows);
        advanced_rows.push(subheading("Requirements, limits and provenance"));
        advanced_rows.extend([
            self.row(
                None,
                true,
                "Requirements",
                Some("Windows 10/11 x64 with an attached desktop and UI Automation. Private `cua-driver mcp --direct` runtime; no admin rights or daemon.".into()),
                vec![],
            ),
            self.row(
                None,
                false,
                "Background vs. a copy",
                Some("Observes the real desktop. Background delivery targets one window via UI Automation; no VM clone.".into()),
                vec![],
            ),
            self.row(
                None,
                false,
                "Known limits",
                Some("Some Chromium/Electron and UWP controls reject background input. Foreground retry only when Background only is off.".into()),
                vec![],
            ),
            self.row(
                None,
                false,
                "Preview and privacy",
                Some("PiP streams downscaled captures only while visible during a turn. Screenshots stay under `computer/screenshots/` (80-file bound).".into()),
                vec![],
            ),
            self.row(
                None,
                false,
                "Provenance and license",
                Some(
                    format!(
                        "Cua Driver {} · MIT (Cua AI, Inc.) · SHA-256 verified.",
                        native_code_core::computer::PINNED_VERSION
                    )
                    .into(),
                ),
                vec![],
            ),
        ]);
        page.push(self.disclosure(
            "computer-advanced",
            "Advanced",
            diagnostics_summary,
            advanced_rows,
            cx,
        ));
        page
    }
}
