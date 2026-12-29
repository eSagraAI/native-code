//! GeneralPage: alerts, the essentials of the workspace, an Advanced
//! disclosure for tray/dock/terminal options and the About card.
use crate::notifications::updater::{self, Action};
use crate::settings::{
    SettingsEvent, SettingsView,
    widgets::{
        Choice, primary_button_with_leading, secondary_button, secondary_button_with_leading,
    },
};
use crate::theme::*;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

/// What closing the window does, on this desktop as it is now.
fn close_to_tray_hint() -> &'static str {
    if !crate::tray::available() {
        return "This desktop shows no tray, so closing the window quits.";
    }
    if cfg!(target_os = "macos") {
        "Agents keep running. The Dock icon brings the window back."
    } else {
        "Agents keep running when the window closes."
    }
}

impl SettingsView {
    pub(super) fn general_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.prefs.clone();
        let alerts = vec![
            self.toggle_row("sounds", true, "Sounds", None, p.sounds, cx, |p, on| {
                p.sounds = on
            }),
            self.row(
                Some("notifications"),
                false,
                "Notifications",
                Some("Finished turns, questions and reminders.".into()),
                {
                    let mut controls = self.notification_permission_controls(cx);
                    controls.push(self.toggle(
                        "notifications",
                        "Notifications",
                        p.notifications,
                        false,
                        cx,
                        |this, on, cx| {
                            this.update(cx, |p| p.notifications = on);
                            if on {
                                this.probe_notification_permission(true, cx);
                            }
                        },
                    ));
                    controls
                },
            ),
        ];
        let mut workspace = vec![
            self.row(
                Some("file-tabs"),
                true,
                "File tabs",
                None,
                vec![self.segmented(
                    "file-tabs",
                    "File tabs",
                    &p.file_tabs,
                    &[("pane", "Beside chat"), ("workspace", "Top bar")],
                    cx,
                    |this, v, cx| this.update(cx, |p| p.file_tabs = v.into()),
                )],
            ),
            self.toggle_row(
                "file-word-wrap",
                false,
                "Word wrap",
                None,
                p.file_word_wrap,
                cx,
                |p, on| p.file_word_wrap = on,
            ),
            self.toggle_row(
                "tab-animations",
                false,
                "Tab animations",
                None,
                p.tab_animations,
                cx,
                |p, on| p.tab_animations = on,
            ),
            self.toggle_row("todos", false, "To-dos", None, p.todos, cx, |p, on| {
                p.todos = on
            }),
            self.toggle_row(
                "working-agents",
                false,
                "Working agents",
                Some("Active chats across projects."),
                p.working_agents,
                cx,
                |p, on| p.working_agents = on,
            ),
            self.toggle_row(
                "inbox-agent-grants",
                false,
                "Let agents answer Needs you",
                Some("Otherwise they can only deny or dismiss requests."),
                p.inbox_agent_grants,
                cx,
                |p, on| p.inbox_agent_grants = on,
            ),
        ];
        if crate::platform::ask_screen() {
            let shortcut = super::keybindings::command_shortcut(&p, "App: Ask the Screen")
                .unwrap_or_else(|| "Disabled".into());
            workspace.push(
                self.row(
                    Some("ask-screen"),
                    false,
                    "Ask the screen",
                    Some(match &self.ctx.ask_screen_error {
                        _ if !crate::platform::reads_screen() => {
                            "macOS has to allow it to read the screen first.".into()
                        }
                        // The buttons beside it already say what to do next.
                        Some(error) => error
                            .split_inclusive(". ")
                            .next()
                            .unwrap_or(error)
                            .trim_end()
                            .to_owned()
                            .into(),
                        None => format!("{shortcut} from any app.").into(),
                    }),
                    {
                        let mut controls = Vec::new();
                        if !crate::platform::reads_screen() {
                            controls.push(
                                secondary_button("ask-screen-allow", "Allow…", false, false)
                                    .aria_label("Allow Ask the screen to read the screen")
                                    .on_click(|_, _, cx| crate::platform::ask_to_read_screen(cx))
                                    .into_any_element(),
                            );
                        } else if self.ctx.ask_screen_error.is_some() {
                            controls.push(
                                secondary_button("ask-screen-retry", "Retry", false, false)
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.emit(SettingsEvent::RetryAskScreen)
                                    }))
                                    .into_any_element(),
                            );
                        }
                        controls.push(
                            secondary_button("ask-screen-shortcut", "Shortcut", false, false)
                                .aria_label("Change shortcut")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.select_section(crate::settings::Section::Keybindings, cx)
                                }))
                                .into_any_element(),
                        );
                        controls.push(self.toggle(
                            "ask-screen",
                            "Ask the screen",
                            p.ask_screen,
                            false,
                            cx,
                            |this, on, cx| this.update(cx, |p| p.ask_screen = on),
                        ));
                        controls
                    },
                ),
            );
        }
        if cfg!(target_os = "macos") {
            workspace.push(
                self.row(
                    Some("quick-composer"),
                    false,
                    "Quick composer",
                    Some(match &self.ctx.quick_error {
                        Some(error) => error.clone().into(),
                        None => format!(
                            "{} from any app.",
                            super::keybindings::quick_composer_label(&p)
                        )
                        .into(),
                    }),
                    vec![self.toggle(
                        "quick-composer",
                        "Quick composer",
                        p.quick_composer,
                        false,
                        cx,
                        |this, on, cx| this.update(cx, |p| p.quick_composer = on),
                    )],
                ),
            );
        }
        let mut advanced = vec![
            self.toggle_row(
                "search-panel",
                true,
                "Search as command panel",
                Some("A floating panel instead of a page."),
                p.search_panel,
                cx,
                |p, on| p.search_panel = on,
            ),
            self.toggle_row(
                "action-opens-terminal",
                false,
                "Show terminal for actions",
                None,
                p.action_opens_terminal,
                cx,
                |p, on| p.action_opens_terminal = on,
            ),
            self.row(
                Some("terminal-placement"),
                false,
                "Terminal",
                None,
                vec![self.segmented(
                    "terminal-placement",
                    "Terminal",
                    p.terminal_placement(),
                    &[
                        ("bottom", "Bottom"),
                        ("panel", "Side panel"),
                        ("title", "Title bar"),
                    ],
                    cx,
                    |this, v, cx| this.update(cx, |p| p.set_terminal_placement(v)),
                )],
            ),
        ];
        if crate::platform::dock() {
            advanced.push(self.toggle_row(
                "top-dock",
                false,
                "Dock",
                Some("Bots and working threads on the side of the screen, above every app."),
                p.top_dock,
                cx,
                |p, on| p.top_dock = on,
            ));
        }
        if p.top_dock && crate::platform::dock() {
            advanced.push(self.toggle_row(
                "top-dock-autohide",
                false,
                "Hide the dock when idle",
                Some("Touch the side of the screen to bring it back."),
                p.top_dock_autohide,
                cx,
                |p, on| p.top_dock_autohide = on,
            ));
        }
        if cfg!(target_os = "macos") {
            advanced.push(self.toggle_row(
                "menu-bar-icon",
                false,
                "Menu bar icon",
                Some("Working threads, Bots and the Quick Composer."),
                p.bot_menu_bar_icon,
                cx,
                |p, on| p.bot_menu_bar_icon = on,
            ));
        }
        advanced.push(self.toggle_row(
            "close-to-tray",
            false,
            if cfg!(target_os = "macos") {
                "Keep running when the window closes"
            } else {
                "Close to tray"
            },
            Some(close_to_tray_hint()),
            p.close_to_tray,
            cx,
            |p, on| p.close_to_tray = on,
        ));
        // On macOS every notice goes through Notifications, above.
        if p.close_to_tray && cfg!(not(target_os = "macos")) {
            advanced.push(self.toggle_row(
                "tray-finish-notifications",
                false,
                "Tray notices when a turn finishes",
                None,
                p.tray_finish_notifications,
                cx,
                |p, on| p.tray_finish_notifications = on,
            ));
        }
        let version = crate::notifications::updater::version();
        let about = vec![
            self.row(
                Some("update"),
                true,
                div()
                    .flex()
                    .items_baseline()
                    .gap_2()
                    .child("Version")
                    .child(
                        div()
                            .font_family(crate::fonts::mono())
                            .text_size(px(12.))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(content(0.45))
                            .child(version),
                    ),
                cx.try_global::<updater::Shared>()
                    .and_then(|shared| updater::status(&shared.0, cx))
                    .map(Into::into),
                vec![
                    self.app_update_button(cx),
                    self.more_menu(
                        "about-more",
                        "More about this version",
                        false,
                        vec![
                            Choice::new("whats-new", "What's new", "sparkles", |_, _, cx| {
                                cx.emit(SettingsEvent::WhatsNew)
                            }),
                            Choice::new(
                                "check-harness-updates",
                                "Check harness updates",
                                "refresh-cw",
                                |_, _, cx| cx.emit(SettingsEvent::CheckHarnessUpdates),
                            ),
                        ],
                        cx,
                    ),
                ],
            ),
        ];
        vec![
            self.group(None, true, "Alerts", None, None, alerts),
            self.group(None, false, "Workspace", None, None, workspace),
            self.disclosure("general-advanced", "Advanced", None, advanced, cx),
            self.group(None, false, "About", None, None, about),
        ]
    }
}
impl SettingsView {
    /// Check for updates, or once one is found, install it in place.
    fn app_update_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let updater = cx
            .try_global::<updater::Shared>()
            .map(|shared| shared.0.clone());
        match updater.as_ref().map(|u| updater::action(u, cx)) {
            Some(Action::Install(version)) => {
                let label = format!("Update to {version}");
                let mut ink = shell_fill();
                ink.a = 1.;
                primary_button_with_leading(
                    "check-updates",
                    label,
                    icon("arrow-down-circle", 14.).text_color(ink),
                    false,
                )
                .on_click(move |_, _, cx| {
                    if let Some(updater) = &updater {
                        updater::install(updater, cx)
                    }
                })
                .into_any_element()
            }
            Some(Action::Busy(label)) => secondary_button_with_leading(
                "check-updates",
                label,
                icon("loader", 14.).text_color(content(0.7)),
                false,
                true,
            )
            .into_any_element(),
            Some(Action::Check) | None => secondary_button_with_leading(
                "check-updates",
                "Check for updates",
                icon("refresh-cw", 14.).text_color(content(0.7)),
                false,
                false,
            )
            .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::CheckAppUpdates)))
            .into_any_element(),
        }
    }
}
