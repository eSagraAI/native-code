//! GeneralPage: alerts, the essentials of the workspace, an Advanced
//! disclosure for tray/dock/terminal options and the About card.
use crate::notifications::updater::{self, Action};
use crate::settings::{
    SettingsView,
    widgets::{primary_button_with_leading, secondary_button, secondary_button_with_leading},
};
use crate::theme::*;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

impl SettingsView {
    pub(super) fn general_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.prefs.clone();
        let alerts = vec![
            self.row(
                Some("sounds"),
                true,
                "Sounds",
                Some("Activity and completion cues.".into()),
                vec![
                    self.toggle("sounds", "Sounds", p.sounds, false, cx, |this, on, cx| {
                        this.update(cx, |p| p.sounds = on)
                    }),
                ],
            ),
            self.row(
                Some("notifications"),
                false,
                "Notifications",
                Some("Reminders and finished turns.".into()),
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
            self.row(
                Some("file-word-wrap"),
                false,
                "Word wrap",
                None,
                vec![self.toggle(
                    "file-word-wrap",
                    "Word wrap",
                    p.file_word_wrap,
                    false,
                    cx,
                    |this, on, cx| this.update(cx, |p| p.file_word_wrap = on),
                )],
            ),
            self.row(
                Some("tab-animations"),
                false,
                "Tab animations",
                None,
                vec![self.toggle(
                    "tab-animations",
                    "Tab animations",
                    p.tab_animations,
                    false,
                    cx,
                    |this, on, cx| this.update(cx, |p| p.tab_animations = on),
                )],
            ),
            self.row(
                Some("todos"),
                false,
                "To-dos",
                Some("Show To-dos in navigation.".into()),
                vec![
                    self.toggle("todos", "To-dos", p.todos, false, cx, |this, on, cx| {
                        this.update(cx, |p| p.todos = on)
                    }),
                ],
            ),
            self.row(
                Some("inbox-agent-grants"),
                false,
                "Let agents answer Needs you",
                Some(
                    "Agents, Bots, MCP and the CLI may approve and answer other sessions' \
                     requests. Off, they can only deny or dismiss."
                        .into(),
                ),
                vec![self.toggle(
                    "inbox-agent-grants",
                    "Let agents answer Needs you",
                    p.inbox_agent_grants,
                    false,
                    cx,
                    |this, on, cx| this.update(cx, |p| p.inbox_agent_grants = on),
                )],
            ),
            self.row(
                Some("working-agents"),
                false,
                "Working agents",
                Some("Active chats across projects.".into()),
                vec![self.toggle(
                    "working-agents",
                    "Working agents",
                    p.working_agents,
                    false,
                    cx,
                    |this, on, cx| this.update(cx, |p| p.working_agents = on),
                )],
            ),
        ];
        if cfg!(target_os = "windows") {
            let shortcut = super::keybindings::command_shortcut(&p, "App: Ask the Screen")
                .unwrap_or_else(|| "Disabled".into());
            workspace.push(self.row(
                Some("ask-screen"),
                false,
                "Ask the screen",
                Some(
                    format!(
                        "{shortcut} from any app: capture a region and send it to a thread or Bot."
                    )
                    .into(),
                ),
                {
                    let mut controls = Vec::new();
                    if let Some(error) = &self.ctx.ask_screen_error {
                        controls.push(super::super::widgets::note(error.clone()));
                        controls.push(
                            secondary_button("ask-screen-retry", "Retry", false, false)
                                .on_click(cx.listener(|_, _, _, cx| {
                                    cx.emit(crate::settings::SettingsEvent::RetryAskScreen)
                                }))
                                .into_any_element(),
                        );
                    }
                    controls.push(
                        secondary_button("ask-screen-shortcut", "Shortcut", false, false)
                            .aria_label("Change shortcut")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.select_section(
                                    crate::settings::Section::Keybindings,
                                    cx,
                                )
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
            ));
        }
        if cfg!(target_os = "macos") {
            workspace.push(
                self.row(
                    Some("quick-composer"),
                    false,
                    "Quick composer",
                    Some(
                        format!(
                            "{} from any app.",
                            super::keybindings::quick_composer_label(&p)
                        )
                        .into(),
                    ),
                    {
                        let mut controls = Vec::new();
                        if let Some(error) = &self.ctx.quick_error {
                            controls.push(super::super::widgets::note(error.clone()));
                        }
                        controls.push(self.toggle(
                            "quick-composer",
                            "Quick composer",
                            p.quick_composer,
                            false,
                            cx,
                            |this, on, cx| this.update(cx, |p| p.quick_composer = on),
                        ));
                        controls
                    },
                ),
            );
        }
        let mut advanced = vec![
            self.row(
                Some("search-panel"),
                true,
                "Search as command panel",
                Some("Floating panel instead of a page.".into()),
                vec![self.toggle(
                    "search-panel",
                    "Search as command panel",
                    p.search_panel,
                    false,
                    cx,
                    |this, on, cx| this.update(cx, |p| p.search_panel = on),
                )],
            ),
            self.row(
                Some("action-opens-terminal"),
                false,
                "Show terminal for actions",
                Some("Open the terminal when actions run.".into()),
                vec![self.toggle(
                    "action-opens-terminal",
                    "Show terminal for actions",
                    p.action_opens_terminal,
                    false,
                    cx,
                    |this, on, cx| this.update(cx, |p| p.action_opens_terminal = on),
                )],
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
            self.row(
                Some("top-dock"),
                false,
                "Top dock",
                Some("Floating dock for working threads and Bots.".into()),
                vec![self.toggle(
                    "top-dock",
                    "Top dock",
                    p.top_dock,
                    false,
                    cx,
                    |this, on, cx| this.update(cx, |p| p.top_dock = on),
                )],
            ),
        ];
        if p.top_dock {
            advanced.push(self.row(
                Some("top-dock-autohide"),
                false,
                "Hide the dock when idle",
                Some("Reveal from the top hot zone.".into()),
                vec![self.toggle(
                    "top-dock-autohide",
                    "Hide the dock when idle",
                    p.top_dock_autohide,
                    false,
                    cx,
                    |this, on, cx| this.update(cx, |p| p.top_dock_autohide = on),
                )],
            ));
        }
        if cfg!(target_os = "windows") {
            advanced.push(self.row(
                Some("close-to-tray"),
                false,
                "Close to tray",
                Some("Keep agents running when the window closes.".into()),
                vec![self.toggle(
                    "close-to-tray",
                    "Close to tray",
                    p.close_to_tray,
                    false,
                    cx,
                    |this, on, cx| this.update(cx, |p| p.close_to_tray = on),
                )],
            ));
            if p.close_to_tray {
                advanced.push(self.row(
                    Some("tray-finish-notifications"),
                    false,
                    "Tray notices when a turn finishes",
                    Some("Quiet balloon for finished threads.".into()),
                    vec![self.toggle(
                        "tray-finish-notifications",
                        "Tray notices when a turn finishes",
                        p.tray_finish_notifications,
                        false,
                        cx,
                        |this, on, cx| this.update(cx, |p| p.tray_finish_notifications = on),
                    )],
                ));
            }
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
                Some(
                    cx.try_global::<updater::Shared>()
                        .and_then(|shared| updater::status(&shared.0, cx))
                        .unwrap_or_else(|| "App and harness updates.".into())
                        .into(),
                ),
                vec![
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            secondary_button("whats-new", "What's new", false, false).on_click(
                                cx.listener(|_, _, _, cx| {
                                    cx.emit(crate::settings::SettingsEvent::WhatsNew)
                                }),
                            ),
                        )
                        .child(
                            secondary_button(
                                "check-harness-updates",
                                "Check harness updates",
                                false,
                                false,
                            )
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(crate::settings::SettingsEvent::CheckHarnessUpdates)
                            })),
                        )
                        .child(self.app_update_button(cx))
                        .into_any_element(),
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
            .on_click(
                cx.listener(|_, _, _, cx| cx.emit(crate::settings::SettingsEvent::CheckAppUpdates)),
            )
            .into_any_element(),
        }
    }
}
