//! Settings → Computer Use: native Windows Computer Use (Cua Driver engine),
//! integrated browser enablement, diagnostics and per-thread / per-Bot access.
use crate::{
    settings::{
        CapabilityTarget, Section, SettingsEvent, SettingsView,
        widgets::{note, secondary_button},
    },
    theme::*,
};
use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, Role, SharedString, Task, div, prelude::*, px,
};
use native_code_core::capabilities::{Capability, CapabilityOverride, CapabilitySource};
use native_code_core::computer::{ComputerConfig, ComputerStatus, RuntimeInfo};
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

fn tint(color: u32, alpha: f32) -> gpui::Hsla {
    let mut value: gpui::Hsla = gpui::rgb(color).into();
    value.a = alpha;
    value
}

fn status_color(status: &str) -> gpui::Hsla {
    match status {
        "ok" | "ready" | "running" => tint(0x34d399, 0.95),
        "warn" | "update" => tint(0xfbbf24, 0.95),
        "fail" | "error" => tint(0xf87171, 0.95),
        _ => content(0.5),
    }
}

fn status_badge(label: impl Into<SharedString>, status: &str) -> AnyElement {
    let color = status_color(status);
    let mut bg = color;
    bg.a = 0.12;
    let mut border = color;
    border.a = 0.35;
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(5.))
        .rounded_full()
        .border_1()
        .border_color(border)
        .bg(bg)
        .px(px(8.))
        .py(px(2.))
        .text_size(px(11.))
        .line_height(px(15.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .child(div().size(px(5.)).rounded_full().bg(color))
        .child(label.into())
        .into_any_element()
}

fn info_line(label: &str, value: impl Into<SharedString>) -> AnyElement {
    div()
        .flex()
        .items_start()
        .gap_3()
        .px_4()
        .py(px(10.))
        .border_t_1()
        .border_color(content(0.05))
        .child(
            div()
                .w(px(128.))
                .flex_shrink_0()
                .text_size(px(12.))
                .line_height(px(19.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(content(0.82))
                .child(label.to_owned()),
        )
        .child(
            div()
                .min_w_0()
                .flex_1()
                .text_size(px(12.))
                .line_height(px(19.))
                .text_color(content(0.5))
                .child(value.into()),
        )
        .into_any_element()
}

fn info_badge_line(label: &str, value: impl Into<SharedString>, badge: AnyElement) -> AnyElement {
    div()
        .flex()
        .items_start()
        .gap_3()
        .px_4()
        .py(px(10.))
        .border_t_1()
        .border_color(content(0.05))
        .child(
            div()
                .w(px(128.))
                .flex_shrink_0()
                .text_size(px(12.))
                .line_height(px(19.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(content(0.82))
                .child(label.to_owned()),
        )
        .child(
            div()
                .min_w_0()
                .flex_1()
                .text_size(px(12.))
                .line_height(px(19.))
                .text_color(content(0.5))
                .child(value.into()),
        )
        .child(badge)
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

fn engine_badge(engine: &native_code_core::computer::EngineInfo) -> (&'static str, &'static str) {
    if !engine.found {
        ("Not installed", "fail")
    } else if !engine.supported {
        ("Update required", "warn")
    } else if engine.needs_update {
        ("Update available", "warn")
    } else {
        ("Ready", "ready")
    }
}

fn runtime_badge(runtime: &RuntimeInfo) -> (&'static str, &'static str) {
    match runtime.state.as_str() {
        "running" => ("Running", "running"),
        "starting" => ("Starting…", "warn"),
        "error" => ("Error", "error"),
        "stopped" => ("Stopped", "warn"),
        _ => ("Disabled", "neutral"),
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

        let mut page: Vec<AnyElement> = Vec::new();

        // --- Computer Use settings -----------------------------------------
        let mut rows = Vec::new();
        rows.push(self.row(
            Some("computer-use-enabled"),
            true,
            "Enable Computer Use",
            Some(
                "Allow agent turns to use native computer tools on this computer. Threads and Bots can override this default. Closing the app or turning this off stops the private Cua Driver runtime."
                    .into(),
            ),
            vec![self.toggle(
                "computer-use-enabled",
                "Enable Computer Use",
                p.computer_use_enabled,
                !supported,
                cx,
                |this, on, cx| {
                    this.update(cx, |p| p.computer_use_enabled = on);
                    this.sync_computer_runtime(cx, true);
                },
            )],
        ));
        rows.push(self.row(
            Some("computer-permission-mode"),
            false,
            "Permission mode",
            Some(
                "Standard is Cua Driver's promptless local mode: observe and drive windows, while OS security prompts, foreign process termination and attaching to logged-in browser profiles stay protected. Bounded allows only Notepad and Character Map from a deny-by-default manifest."
                    .into(),
            ),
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
        ));
        rows.push(self.row(
            Some("computer-background-only"),
            false,
            "Background only (non-intrusive)",
            Some(
                "Recommended. Agents act through UI Automation and posted window input with Cua Driver's own cursor overlay: no focus steal, no real mouse movement and no foreground switching. Turning this off allows explicit foreground fallback, bring-to-front and desktop-scope input; the agent only uses them when a background action reports it cannot land.".into(),
            ),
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
        ));
        rows.push(self.row(
            Some("computer-preview"),
            false,
            "Live preview while the agent works",
            Some(
                "Show a floating picture-in-picture card with a near-live capture of the window or desktop the agent is acting on, including window/app and activity status. Capture runs only while the card is visible and a Computer Use turn is active (adaptive low FPS, bounded downscale, latest frame only).".into(),
            ),
            vec![self.toggle(
                "computer-preview",
                "Live preview while the agent works",
                p.computer_use_preview,
                false,
                cx,
                |this, on, cx| {
                    this.update(cx, |p| p.computer_use_preview = on);
                    this.sync_computer_runtime(cx, false);
                },
            )],
        ));
        page.push(self.group(
            None,
            false,
            "Computer Use (Windows)",
            Some("Native Windows desktop automation powered by Cua Driver. Off by default.".into()),
            None,
            rows,
        ));

        // --- Engine status & diagnostics ------------------------------------
        let mut engine_rows: Vec<AnyElement> = Vec::new();
        if let Some(status) = &status {
            let (badge_label, badge_status) = engine_badge(&status.engine);
            let desc = match (&status.engine.path, &status.engine.version) {
                (Some(path), Some(version)) => format!(
                    "Cua Driver {version} · {} · {}",
                    status.engine.source.as_deref().unwrap_or("unknown source"),
                    short_path(path, 72)
                ),
                (Some(path), None) => {
                    format!("Found at {} (version unavailable)", short_path(path, 72))
                }
                _ => status
                    .engine
                    .error
                    .clone()
                    .unwrap_or_else(|| "Cua Driver is not installed.".into()),
            };
            engine_rows.push(info_badge_line(
                "Engine",
                desc,
                status_badge(badge_label, badge_status),
            ));
            let (runtime_text, runtime_status) = runtime_badge(&status.runtime);
            let runtime_desc = match (
                status.runtime.pid,
                &status.runtime.last_error,
                status.runtime.state.as_str(),
            ) {
                (_, Some(error), "error") => error.clone(),
                (Some(pid), _, _) => format!(
                    "Private `cua-driver mcp --direct` process (pid {pid}) · permission mode {} · background-only {}",
                    status.permission_mode,
                    if status.background_only { "on" } else { "off" }
                ),
                (None, _, "stopped") => {
                    "Enabled and ready; starts automatically on the next Computer Use tool call."
                        .into()
                }
                (None, _, "running") => "Running.".into(),
                _ => "Disabled. Turn on Enable Computer Use above to use agents on desktop apps."
                    .into(),
            };
            engine_rows.push(info_badge_line(
                "Private runtime",
                runtime_desc,
                status_badge(runtime_text, runtime_status),
            ));
            if let Some(daemon) = &status.daemon {
                let daemon_label = if daemon.running {
                    "Detected (unused)"
                } else {
                    "Not running"
                };
                engine_rows.push(info_badge_line(
                    "Machine daemon",
                    daemon.summary.clone(),
                    status_badge(daemon_label, if daemon.running { "warn" } else { "ok" }),
                ));
            }
            engine_rows.push(info_line(
                "Version target",
                format!(
                    "Pinned/tested release {} (tag {}) · minimum supported {} · MIT license. The archive and binary are SHA-256 verified before installation into Native Code's data folder.",
                    status.pinned_version,
                    native_code_core::computer::RELEASE_TAG,
                    status.min_version
                ),
            ));
            if let Some(doctor) = &status.doctor {
                if doctor.probes.is_empty() {
                    engine_rows.push(info_line(
                        "Doctor",
                        doctor
                            .error
                            .clone()
                            .unwrap_or_else(|| "No diagnostic probes reported.".into()),
                    ));
                } else {
                    for (ix, probe) in doctor.probes.iter().enumerate() {
                        let label = if ix == 0 {
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(content(0.82))
                                .child("Doctor")
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .font_weight(FontWeight::NORMAL)
                                        .text_color(content(0.45))
                                        .child(probe.label.clone()),
                                )
                                .into_any_element()
                        } else {
                            div()
                                .text_size(px(12.))
                                .text_color(content(0.75))
                                .child(probe.label.clone())
                                .into_any_element()
                        };
                        let mut desc = probe.message.clone();
                        if let Some(detail) = &probe.detail
                            && !detail.is_empty()
                        {
                            desc.push_str(&format!(" · {}", short_path(detail, 120)));
                        }
                        engine_rows.push(self.row(
                            None,
                            false,
                            label,
                            Some(desc.into()),
                            vec![status_badge(probe.status.clone(), &probe.status)],
                        ));
                    }
                }
            } else if status.engine.found {
                engine_rows.push(info_line(
                    "Doctor",
                    if loading {
                        "Running diagnostics…".to_owned()
                    } else {
                        "Press Refresh diagnostics to probe interactive session, UI Automation and window enumeration.".to_owned()
                    },
                ));
            }
            engine_rows.push(info_line(
                "Bounded allowlist",
                if status.bounded_apps.is_empty() {
                    "No allowlisted apps detected on this machine (Bounded mode allows only Notepad and Character Map)."
                        .to_owned()
                } else {
                    format!(
                        "{} — other apps are refused by the manifest.",
                        status.bounded_apps.join(", ")
                    )
                },
            ));
        } else {
            engine_rows.push(note(
                "Computer Use status is unavailable until the desktop shell initializes.",
            ));
        }
        if let Some(message) = &busy {
            engine_rows.push(note(message.clone()));
        } else if loading {
            engine_rows.push(note("Refreshing engine status and diagnostics…"));
        }
        if let Some((message, is_error)) = &notice {
            engine_rows.push(
                div()
                    .px_4()
                    .py(px(12.))
                    .border_t_1()
                    .border_color(content(0.05))
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(status_color(if *is_error { "error" } else { "ok" }))
                    .child(message.clone())
                    .into_any_element(),
            );
        }
        let mut actions: Vec<AnyElement> = Vec::new();
        actions.push(
            secondary_button(
                "computer-refresh",
                "Refresh diagnostics",
                false,
                busy.is_some(),
            )
            .child("Refresh diagnostics")
            .on_click(cx.listener(|this, _, _, cx| this.refresh_computer(cx)))
            .into_any_element(),
        );
        let install_disabled = busy.is_some() || !supported;
        actions.push(
            secondary_button(
                "computer-install",
                engine_label.clone(),
                false,
                install_disabled,
            )
            .child(engine_label.clone())
            .debug_selector(|| "settings-computer-install".into())
            .on_click(cx.listener(|this, _, _, cx| this.install_computer_driver(cx)))
            .into_any_element(),
        );
        let restart_disabled = busy.is_some() || !p.computer_use_enabled || !engine_supported;
        actions.push(
            secondary_button(
                "computer-restart",
                "Restart engine",
                false,
                restart_disabled,
            )
            .child("Restart engine")
            .on_click(cx.listener(|this, _, _, cx| this.restart_computer_driver(cx)))
            .into_any_element(),
        );
        let preview_disabled = busy.is_some() || !engine_supported;
        actions.push(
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
        );
        actions.push(
            secondary_button(
                "computer-copy-install",
                "Copy install command",
                false,
                false,
            )
            .child("Copy install command")
            .on_click(cx.listener(|this, _, _, cx| this.copy_install_command(cx)))
            .into_any_element(),
        );
        actions.push(
            secondary_button("computer-docs", "Open Cua Driver docs", false, false)
                .child("Open Cua Driver docs")
                .on_click(|_, _, cx| cx.open_url(native_code_core::computer::DOCS_URL))
                .into_any_element(),
        );
        engine_rows.push(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .px_4()
                .py(px(12.))
                .border_t_1()
                .border_color(content(0.05))
                .children(actions)
                .into_any_element(),
        );
        page.push(self.group(
            Some("computer-engine"),
            false,
            "Engine and diagnostics",
            Some(
                "Real state of Native Code's private Cua Driver runtime, doctor probes and version provenance. The machine-wide daemon (if any) is reported but never used or modified."
                    .into(),
            ),
            None,
            engine_rows,
        ));

        // --- Browser global toggle ------------------------------------------
        let browser_rows = vec![self.row(
            Some("browser-enabled"),
            true,
            "Integrated browser",
            Some(
                "Allow the integrated browser panel (hub `Open Browser`, Browser tab and sidebar preview) and its browser_* tools by default. Threads and Bots can override this. Browser sessions keep their own isolated profile. If the hub or Browser tab disappears for a thread, check that this toggle and that thread/Bot override are on."
                    .into(),
            ),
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
        )];
        page.push(self.group(
            None,
            false,
            "Integrated browser",
            Some("Browser tools and UI surface share the same per-thread / per-Bot capability model.".into()),
            None,
            browser_rows,
        ));

        // --- Per-thread access ----------------------------------------------
        let threads = self.ctx.threads.clone();
        let mut thread_rows = Vec::new();
        for (ix, target) in threads.iter().enumerate() {
            thread_rows.push(self.capability_row(target, false, ix == 0, cx));
        }
        if threads.is_empty() {
            thread_rows.push(note(
                "No threads yet. Open a conversation and its capability overrides appear here and in the composer's Tools menu.",
            ));
        } else {
            thread_rows.push(note(
                "Precedence: thread override → Bot override → global default. Inherit keeps the next level; On/Off force the capability for this thread only.",
            ));
        }
        page.push(self.group(
            Some("capability-threads"),
            false,
            "Threads",
            Some(
                "Choose whether each conversation exposes Browser tools and UI, and/or Computer Use tools, regardless of the global defaults."
                    .into(),
            ),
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
                        "Works on {} · Bot default override{}",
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
            bot_rows.push(note(
                "No Bots yet. Create a Bot and its Browser / Computer Use defaults appear here and in its chat's Tools menu.",
            ));
        } else {
            bot_rows.push(note(
                "Bot overrides apply to the Bot's chat and its launched/scheduled sessions unless a thread sets its own override. Bots receive the same per-turn MCP/CLI bridges as normal threads when a capability is on.",
            ));
        }
        page.push(self.group(
            Some("capability-bots"),
            false,
            "Bots",
            Some(
                "Decide what each Bot can use by default. The Bot's own chat composer also exposes the same overrides in its Tools menu."
                    .into(),
            ),
            None,
            bot_rows,
        ));

        // --- Requirements, limits and provenance ----------------------------
        let requirements = vec![
            info_line(
                "Requirements",
                "Windows 10/11 x64 with an attached interactive desktop session and UI Automation. No administrator rights or machine-wide daemon are needed; Native Code starts a private `cua-driver mcp --direct` process and stops it when disabled or when the app exits.",
            ),
            info_line(
                "Background vs. a “copy” of the desktop",
                "Windows has no public per-app compositor that clones a desktop without a hypervisor, RDP session or signed virtual-display driver, so Native Code does not fake a VM. The real desktop is observed, but background delivery targets one window at a time through UI Automation and posted window messages; snapshots and the live preview are captured per window and shown inside the app without touching the user's focus or real cursor. Cua Driver's agent cursor overlay shows where the agent acts.",
            ),
            info_line(
                "Known limits",
                "Toolkits such as Chromium/Electron content, some UWP controls and certain modifier chords refuse background input (`background_unavailable`). Only with “Background only” off may the agent retry those exact actions in the foreground; foreground delivery briefly activates the target and uses real SendInput. Desktop-scope input and bring-to-front are blocked in background-only mode. Bounded mode only admits Notepad and Character Map.",
            ),
            info_line(
                "Preview and privacy",
                "The PiP card streams downscaled PNG captures (~640 px, adaptive low FPS, latest frame only, one buffered frame) only while visible and a Computer Use turn is active; closing it or ending the turn stops capture. Tool screenshots are saved under the app data `computer/screenshots/` folder (80-file bound). Cua Driver telemetry is disabled for Native Code's runtime (`CUA_DRIVER_RS_TELEMETRY_ENABLED=false`); it remains a separate setting for any machine-wide install.",
            ),
            info_line(
                "Provenance and license",
                format!(
                    "Cua Driver {} is MIT-licensed (Copyright Cua AI, Inc.). Native Code downloads the official GitHub release archive pinned to SHA-256 {} and verifies cua-driver.exe against its published SHA-256 before use. No Python or Node is required at runtime.",
                    native_code_core::computer::PINNED_VERSION,
                    native_code_core::computer::RELEASE_ZIP_SHA256
                ),
            ),
        ];
        page.push(self.group(
            None,
            false,
            "Requirements, limits and provenance",
            None,
            None,
            requirements,
        ));
        page
    }
}
