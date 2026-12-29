//! Settings → Computer Use: native Windows Computer Use (Cua Driver engine),
//! integrated browser enablement and diagnostics.
//!
//! Computer Use is a single global On/Off switch; it has no per-thread or
//! per-Bot overrides. The engine only takes a row of its own while it needs
//! installing or updating; the rest waits in "Engine and diagnostics".
use crate::{
    settings::{
        Section, SettingsEvent, SettingsView,
        widgets::{Choice, Tone, note, notice, secondary_button, status_badge, titled},
    },
    theme::*,
};
use gpui::{AnyElement, ClipboardItem, Context, Hsla, SharedString, Task, prelude::*};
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

/// What the engine needs from this computer.
fn requirements() -> &'static str {
    if cfg!(target_os = "macos") {
        "macOS with Accessibility and Screen Recording allowed for Cua Driver."
    } else if cfg!(target_os = "linux") {
        "An X11 session with accessibility (AT-SPI) turned on. No admin rights."
    } else {
        "Windows 10 or 11 (x64) with a signed-in desktop. No admin rights."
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
        if self.computer.busy.is_some() || !native_code_core::computer::platform_supported() {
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
                            this.computer.notice = Some(("Computer Use is running.".into(), false));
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
        self.computer.notice = Some(("Install command copied.".into(), false));
        cx.notify();
    }

    pub(super) fn computer_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.prefs.clone();
        let status = self.computer.status.clone();
        let supported = status
            .as_ref()
            .map(|s| s.platform_supported)
            .unwrap_or_else(native_code_core::computer::platform_supported);
        let busy = self.computer.busy.clone();
        let feedback = self.computer.notice.clone();
        let loading = self.computer.loading;
        let engine = status.as_ref().map(|s| &s.engine);
        let engine_found = engine.is_some_and(|engine| engine.found);
        let engine_supported = engine.is_some_and(|engine| engine.supported);
        let engine_needs_update = engine.is_some_and(|engine| engine.needs_update);
        let pinned = native_code_core::computer::PINNED_VERSION;
        let current = engine_found && engine_supported && !engine_needs_update;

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
            Some(s) if s.runtime.state == "error" => s
                .runtime
                .last_error
                .clone()
                .unwrap_or_else(|| "The engine failed to start.".into())
                .into(),
            _ => "Let agents see and use the apps on this PC.".into(),
        };

        let mut page: Vec<AnyElement> = Vec::new();
        if let Some(message) = &busy {
            page.push(notice("computer-busy", Tone::Info, message.clone(), None));
        } else if let Some((message, is_error)) = &feedback {
            page.push(notice(
                "computer-notice",
                if *is_error { Tone::Bad } else { Tone::Good },
                message.clone(),
                None,
            ));
        }

        let toggle = self.toggle(
            "computer-use-enabled",
            "Computer Use",
            p.computer_use_enabled,
            !supported,
            cx,
            |this, on, cx| {
                this.update(cx, |p| p.computer_use_enabled = on);
                this.sync_computer_runtime(cx, true);
            },
        );
        let mut controls = Vec::new();
        // The switch already says "off".
        if p.computer_use_enabled {
            controls.push(status_badge(summary_label, summary_tint, false));
        }
        controls.push(toggle);
        let mut rows = vec![self.row(
            Some("computer-use-enabled"),
            true,
            "Computer Use",
            Some(status_line),
            controls,
        )];
        // Only an engine that needs something from the user asks for a row.
        if !current && status.is_some() {
            let action = if engine_found { "Update" } else { "Install" };
            let disabled = busy.is_some() || !supported;
            rows.push(
                self.row(
                    None,
                    false,
                    titled(
                        "Engine",
                        "Cua Driver, open source (MIT). The download is verified before it is installed.",
                    ),
                    Some(
                        match engine.and_then(|engine| engine.version.clone()) {
                            Some(version) => format!("Version {version} · {pinned} is available."),
                            None => format!("Cua Driver {pinned} is needed to control apps."),
                        }
                        .into(),
                    ),
                    vec![
                        secondary_button("computer-install", action, false, disabled)
                            .debug_selector(|| "settings-computer-install".into())
                            .when(!disabled, |d| {
                                d.on_click(cx.listener(|this, _, _, cx| {
                                    this.install_computer_driver(cx)
                                }))
                            })
                            .into_any_element(),
                    ],
                ),
            );
        }
        let permission = self.segmented(
            "computer-permission-mode",
            "Apps agents can use",
            &p.computer_permission_mode,
            &[("standard", "Standard"), ("bounded", "Limited")],
            cx,
            |this, value, cx| {
                this.update(cx, |p| p.computer_permission_mode = value.into());
                this.sync_computer_runtime(cx, true);
            },
        );
        let allowed = status
            .as_ref()
            .filter(|status| !status.bounded_apps.is_empty())
            .map(|status| status.bounded_apps.join(", "))
            .unwrap_or_else(|| "Notepad and Character Map".into());
        rows.push(self.row(
            Some("computer-permission-mode"),
            false,
            titled(
                "Apps agents can use",
                format!(
                    "Standard: any app, with {} itself and signed-in profiles protected. Limited: only {allowed}.",
                    native_code_core::computer::platform_name()
                ),
            ),
            None,
            vec![permission],
        ));
        let background = self.toggle(
            "computer-background-only",
            "Stay in the background",
            p.computer_background_only,
            false,
            cx,
            |this, on, cx| {
                this.update(cx, |p| p.computer_background_only = on);
                this.sync_computer_runtime(cx, true);
            },
        );
        rows.push(self.row(
            Some("computer-background-only"),
            false,
            titled(
                "Stay in the background",
                "Some browser-based and Store apps ignore background input. With this off, agents may bring them to the front.",
            ),
            Some("Agents never take your mouse or focus.".into()),
            vec![background],
        ));
        let preview = self.toggle(
            "computer-preview",
            "Live preview",
            p.computer_use_preview,
            false,
            cx,
            |this, on, cx| {
                this.update(cx, |p| p.computer_use_preview = on);
                this.sync_computer_runtime(cx, false);
            },
        );
        rows.push(self.row(
            Some("computer-preview"),
            false,
            "Live preview",
            Some("A small window shows what the agent sees.".into()),
            vec![preview],
        ));
        page.push(self.lead(rows));

        let marketplace = secondary_button("open-marketplace", "Browse apps", false, false)
            .debug_selector(|| "settings-open-marketplace".into())
            .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::OpenMarketplace)))
            .into_any_element();
        let connectors = self.toggle(
            "connectors-tools",
            "Connected apps",
            p.connectors_enabled,
            false,
            cx,
            |this, on, cx| this.update(cx, |p| p.connectors_enabled = on),
        );
        let rows = vec![
            self.toggle_row(
                "browser-enabled",
                true,
                "Built-in browser",
                Some("Agents can open and use web pages."),
                p.browser_enabled,
                cx,
                |p, on| p.browser_enabled = on,
            ),
            self.row(
                Some("connectors-enabled"),
                false,
                "Connected apps",
                Some("Agents can use the apps you connect in Marketplace.".into()),
                vec![marketplace, connectors],
            ),
        ];
        page.push(self.group(None, false, "Other tools", None, None, rows));

        // Engine and diagnostics: closed until someone needs them.
        let mut rows: Vec<AnyElement> = Vec::new();
        if let Some(status) = &status {
            let restart_disabled = busy.is_some() || !p.computer_use_enabled || !engine_supported;
            let preview_disabled = busy.is_some() || !engine_supported;
            let more = self.more_menu(
                "settings-computer-more",
                "Engine actions",
                false,
                vec![
                    Choice::new(
                        "computer-refresh",
                        "Run diagnostics",
                        "refresh",
                        |this, _, cx| this.refresh_computer(cx),
                    )
                    .disabled(busy.is_some()),
                    Choice::new(
                        "computer-restart",
                        "Restart engine",
                        "undo",
                        |this, _, cx| this.restart_computer_driver(cx),
                    )
                    .disabled(restart_disabled),
                    Choice::new(
                        "settings-computer-test-preview",
                        "Test live preview",
                        "eye",
                        |this, _, cx| this.test_computer_preview(cx),
                    )
                    .disabled(preview_disabled),
                    Choice::new(
                        "computer-reinstall",
                        if status.engine.managed {
                            "Repair install"
                        } else {
                            "Reinstall"
                        },
                        "browser-download",
                        |this, _, cx| this.install_computer_driver(cx),
                    )
                    .disabled(busy.is_some() || !supported),
                    Choice::new(
                        "computer-copy-install",
                        "Copy install command",
                        "copy",
                        |this, _, cx| this.copy_install_command(cx),
                    ),
                    Choice::new("computer-docs", "Open docs", "external-link", |_, _, cx| {
                        cx.open_url(native_code_core::computer::DOCS_URL)
                    }),
                ],
                cx,
            );
            let (engine_label, engine_tint) = engine_badge(&status.engine);
            let engine_detail = match (&status.engine.path, &status.engine.version) {
                (Some(path), version) => format!(
                    "{} · {}",
                    version.as_deref().unwrap_or("unknown version"),
                    short_path(path, 72)
                ),
                _ => status
                    .engine
                    .error
                    .clone()
                    .unwrap_or_else(|| "Not installed.".into()),
            };
            rows.push(self.row(
                Some("computer-engine"),
                true,
                "Cua Driver",
                Some(engine_detail.into()),
                vec![status_badge(engine_label, engine_tint, false), more],
            ));
            let (runtime_label, runtime_tint) = runtime_badge(&status.runtime);
            let runtime_detail = match (
                status.runtime.pid,
                &status.runtime.last_error,
                status.runtime.state.as_str(),
            ) {
                (_, Some(error), "error") => Some(error.clone()),
                (Some(pid), _, _) => Some(format!("Process {pid}")),
                (None, _, "stopped") => Some("Starts when an agent needs it.".into()),
                _ => None,
            };
            rows.push(self.row(
                None,
                false,
                "Runtime",
                runtime_detail.map(Into::into),
                vec![status_badge(runtime_label, runtime_tint, false)],
            ));
            if let Some(daemon) = status.daemon.as_ref().filter(|daemon| daemon.running) {
                rows.push(self.row(
                    None,
                    false,
                    "System service",
                    Some(daemon.summary.clone().into()),
                    vec![status_badge("Not used", status_warn(), false)],
                ));
            }
            if let Some(doctor) = &status.doctor {
                if doctor.probes.is_empty() {
                    let message = doctor
                        .error
                        .clone()
                        .unwrap_or_else(|| "Diagnostics returned nothing.".into());
                    rows.push(self.row(None, false, "Diagnostics", Some(message.into()), vec![]));
                }
                for probe in &doctor.probes {
                    let mut detail = probe.message.clone();
                    if let Some(more) = probe.detail.as_ref().filter(|more| !more.is_empty()) {
                        detail.push_str(&format!(" · {}", short_path(more, 120)));
                    }
                    rows.push(self.row(
                        None,
                        false,
                        probe.label.clone(),
                        Some(detail.into()),
                        vec![status_badge(
                            probe.status.clone(),
                            status_tint(&probe.status),
                            false,
                        )],
                    ));
                }
            } else if loading {
                rows.push(note("Running diagnostics…"));
            }
        } else {
            rows.push(note(if loading {
                "Checking the engine…"
            } else {
                "The engine is unavailable right now."
            }));
        }
        rows.push(self.row(
            Some("computer-requirements"),
            false,
            "Requirements",
            Some(requirements().into()),
            vec![],
        ));
        rows.push(self.row(
            None,
            false,
            "Privacy",
            Some("Screenshots stay on this computer; only the last 80 are kept.".into()),
            vec![],
        ));
        page.push(self.disclosure(
            "computer-advanced",
            "Engine and diagnostics",
            None,
            rows,
            cx,
        ));
        page
    }
}
