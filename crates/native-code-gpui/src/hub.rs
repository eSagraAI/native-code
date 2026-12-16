//! Sidebar hub: the launch screen for the right sidebar of a conversation.
//!
//! The hub is a single ordered registry of tools. Each row names its icon,
//! label, action and availability; the view only renders the rows that point
//! at a real surface. Adding a tool (for example a future embedded browser)
//! means adding one [`HubTool`] row and handling its [`HubAction`].
use crate::{right_panel::RightTab, theme::*};
use gpui::{
    Animation, AnimationExt, Context, EventEmitter, FocusHandle, FontWeight, KeyDownEvent,
    MouseButton, Render, Role, SharedString, Window, div, prelude::*, px,
};
use std::{collections::HashMap, time::Duration};

/// What choosing a hub row does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HubAction {
    /// Show one of the right panel's existing tool tabs.
    Tab(RightTab),
    /// Reveal and focus the conversations list (threads).
    Threads,
    /// Open the built-in terminal in the surface the user configured.
    Terminal,
    /// Open the integrated browser panel.
    Browser,
    /// Open Settings on the agents page.
    AgentSettings,
}

/// Stable identity for a hub entry. Also keys its focus handle and test
/// selectors, so the registry order can change without breaking either.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum HubToolId {
    Files,
    Changes,
    History,
    Threads,
    Terminal,
    Browser,
    AgentSettings,
}

impl HubToolId {
    pub(crate) const ALL: [Self; 7] = [
        Self::Files,
        Self::Changes,
        Self::History,
        Self::Browser,
        Self::Threads,
        Self::Terminal,
        Self::AgentSettings,
    ];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Files => "files",
            Self::Changes => "changes",
            Self::History => "history",
            Self::Threads => "threads",
            Self::Terminal => "terminal",
            Self::Browser => "browser",
            Self::AgentSettings => "agent-settings",
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Files => "Open Files",
            Self::Changes => "Open Changes",
            Self::History => "Open History",
            Self::Threads => "Open Threads",
            Self::Terminal => "Open Terminal",
            Self::Browser => "Open Browser",
            Self::AgentSettings => "Open Agent Settings",
        }
    }

    pub(crate) const fn icon(self) -> &'static str {
        match self {
            Self::Files => "file-script",
            Self::Changes => "git-branch",
            Self::History => "clock",
            Self::Threads => "chatting",
            Self::Terminal => "terminal",
            Self::Browser => "globe",
            Self::AgentSettings => "sliders",
        }
    }

    pub(crate) fn group(self) -> &'static str {
        match self {
            Self::Files => "hub-tool-files",
            Self::Changes => "hub-tool-changes",
            Self::History => "hub-tool-history",
            Self::Threads => "hub-tool-threads",
            Self::Terminal => "hub-tool-terminal",
            Self::Browser => "hub-tool-browser",
            Self::AgentSettings => "hub-tool-agent-settings",
        }
    }

    pub(crate) const fn action(self) -> HubAction {
        match self {
            Self::Files => HubAction::Tab(RightTab::Files),
            Self::Changes => HubAction::Tab(RightTab::Changes),
            Self::History => HubAction::Tab(RightTab::Graph),
            Self::Threads => HubAction::Threads,
            Self::Terminal => HubAction::Terminal,
            Self::Browser => HubAction::Browser,
            Self::AgentSettings => HubAction::AgentSettings,
        }
    }
}

/// One row of the hub registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HubTool {
    pub id: HubToolId,
    pub label: &'static str,
    pub icon: &'static str,
    pub action: HubAction,
    /// Rows that need a live terminal surface are hidden on remote projects.
    pub needs_terminal: bool,
}

/// The hub's single ordered source of truth.
const REGISTRY: [HubTool; 7] = [
    HubTool {
        id: HubToolId::Files,
        label: HubToolId::Files.label(),
        icon: HubToolId::Files.icon(),
        action: HubToolId::Files.action(),
        needs_terminal: false,
    },
    HubTool {
        id: HubToolId::Changes,
        label: HubToolId::Changes.label(),
        icon: HubToolId::Changes.icon(),
        action: HubToolId::Changes.action(),
        needs_terminal: false,
    },
    HubTool {
        id: HubToolId::History,
        label: HubToolId::History.label(),
        icon: HubToolId::History.icon(),
        action: HubToolId::History.action(),
        needs_terminal: false,
    },
    HubTool {
        id: HubToolId::Browser,
        label: HubToolId::Browser.label(),
        icon: HubToolId::Browser.icon(),
        action: HubToolId::Browser.action(),
        needs_terminal: false,
    },
    HubTool {
        id: HubToolId::Threads,
        label: HubToolId::Threads.label(),
        icon: HubToolId::Threads.icon(),
        action: HubToolId::Threads.action(),
        needs_terminal: false,
    },
    HubTool {
        id: HubToolId::Terminal,
        label: HubToolId::Terminal.label(),
        icon: HubToolId::Terminal.icon(),
        action: HubToolId::Terminal.action(),
        needs_terminal: true,
    },
    HubTool {
        id: HubToolId::AgentSettings,
        label: HubToolId::AgentSettings.label(),
        icon: HubToolId::AgentSettings.icon(),
        action: HubToolId::AgentSettings.action(),
        needs_terminal: false,
    },
];

/// The rows the hub shows for this workspace. Only tools with a real
/// destination are registered; unavailable ones are omitted rather than
/// rendered as dead controls.
pub(crate) fn tools(terminal_available: bool) -> Vec<HubTool> {
    REGISTRY
        .into_iter()
        .filter(|tool| terminal_available || !tool.needs_terminal)
        .collect()
}

pub(crate) enum HubEvent {
    Open(HubTool),
}

pub(crate) struct Hub {
    terminal_available: bool,
    focus: HashMap<HubToolId, FocusHandle>,
}

impl EventEmitter<HubEvent> for Hub {}

impl Hub {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        let focus = HubToolId::ALL
            .into_iter()
            .map(|id| (id, cx.focus_handle().tab_stop(true)))
            .collect();
        Self {
            terminal_available: true,
            focus,
        }
    }

    pub(crate) fn set_terminal_available(&mut self, available: bool, cx: &mut Context<Self>) {
        if self.terminal_available != available {
            self.terminal_available = available;
            cx.notify();
        }
    }

    pub(crate) fn visible_tools(&self) -> Vec<HubTool> {
        tools(self.terminal_available)
    }

    fn activate(&mut self, tool: HubTool, cx: &mut Context<Self>) {
        cx.emit(HubEvent::Open(tool));
    }
}

fn ease_out(t: f32) -> f32 {
    1. - (1. - t).powi(3)
}

impl Render for Hub {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tools = self.visible_tools();
        let count = tools.len();
        let handles: Vec<FocusHandle> = tools
            .iter()
            .map(|tool| self.focus[&tool.id].clone())
            .collect();
        let first = handles.first().cloned();
        let last = handles.last().cloned();
        let rows: Vec<gpui::AnyElement> = tools
            .into_iter()
            .enumerate()
            .map(|(ix, tool)| {
                let handle = handles[ix].clone();
                let previous = handles[(ix + count.saturating_sub(1)) % count.max(1)].clone();
                let next = handles[(ix + 1) % count.max(1)].clone();
                let first = first.clone();
                let last = last.clone();
                let group: SharedString = tool.id.group().into();
                let selector = tool.id;
                let tint = if is_light() {
                    picked_accent().opacity(0.10)
                } else {
                    picked_accent().opacity(0.16)
                };
                div()
                    .id(SharedString::from(format!("hub-tool-{}", tool.id.id())))
                    .debug_selector(move || format!("hub-tool-{}", selector.id()))
                    .role(Role::Button)
                    .aria_label(tool.label)
                    .group(group.clone())
                    .cursor_pointer()
                    .relative()
                    .w_full()
                    .h(px(50.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(content(0.08))
                    .bg(content(0.045))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .pl(px(11.))
                    .pr(px(12.))
                    .text_color(content(0.96))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .track_focus(&handle)
                    .tab_index(ix as isize)
                    .focus_visible(|s| {
                        s.border_color(picked_accent()).bg(if is_light() {
                            picked_accent().opacity(0.10)
                        } else {
                            picked_accent().opacity(0.16)
                        })
                    })
                    .hover(|s| {
                        s.bg(title_tab_fill(true, true)).border_color(
                            picked_accent().opacity(if is_light() { 0.45 } else { 0.5 }),
                        )
                    })
                    .child(
                        div()
                            .size(px(30.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(9.))
                            .bg(tint)
                            .child(
                                icon(tool.icon, 16.)
                                    .text_color(picked_accent())
                                    .group_hover(group.clone(), |s| s.text_color(picked_accent())),
                            ),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(tool.label))
                    .child(
                        icon("chevron-right", 14.)
                            .text_color(content(0.32))
                            .group_hover(group, |s| s.text_color(content(0.75))),
                    )
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| this.activate(tool, cx)))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        match event.keystroke.key.as_str() {
                            "enter" | "space" => {
                                this.activate(tool, cx);
                                cx.stop_propagation();
                            }
                            "down" => {
                                window.focus(&next, cx);
                                cx.stop_propagation();
                            }
                            "up" => {
                                window.focus(&previous, cx);
                                cx.stop_propagation();
                            }
                            "home" => {
                                if let Some(first) = &first {
                                    window.focus(first, cx);
                                    cx.stop_propagation();
                                }
                            }
                            "end" => {
                                if let Some(last) = &last {
                                    window.focus(last, cx);
                                    cx.stop_propagation();
                                }
                            }
                            _ => {}
                        }
                    }))
                    .into_any_element()
            })
            .collect();
        let list = div()
            .w_full()
            .max_w(px(284.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(4.))
                    .pb(px(2.))
                    .child(icon("dashboard", 13.).text_color(content(0.5)))
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(0.6))
                            .child("Workspace tools"),
                    ),
            )
            .children(rows);
        div()
            .id("hub")
            .debug_selector(|| "hub-view".into())
            .role(Role::Region)
            .aria_label("Workspace hub")
            .size_full()
            .min_h_0()
            .flex()
            .items_center()
            .justify_center()
            .px(px(16.))
            .py(px(20.))
            .child(list.with_animation(
                "hub-enter",
                Animation::new(Duration::from_millis(180)).with_easing(ease_out),
                move |el, t| el.relative().top(px(8. * (1. - t))).opacity(t),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_lists_only_real_tools_in_order_and_filters_the_terminal() {
        let with_terminal = tools(true);
        assert_eq!(
            with_terminal.iter().map(|t| t.id).collect::<Vec<_>>(),
            [
                HubToolId::Files,
                HubToolId::Changes,
                HubToolId::History,
                HubToolId::Browser,
                HubToolId::Threads,
                HubToolId::Terminal,
                HubToolId::AgentSettings,
            ]
        );
        assert_eq!(
            with_terminal
                .iter()
                .map(|t| (t.label, t.icon))
                .collect::<Vec<_>>(),
            [
                ("Open Files", "file-script"),
                ("Open Changes", "git-branch"),
                ("Open History", "clock"),
                ("Open Browser", "globe"),
                ("Open Threads", "chatting"),
                ("Open Terminal", "terminal"),
                ("Open Agent Settings", "sliders"),
            ]
        );
        let remote = tools(false);
        assert_eq!(remote.len(), 6);
        assert!(!remote.iter().any(|t| t.id == HubToolId::Terminal));
        let mut ids = std::collections::HashSet::new();
        for tool in &with_terminal {
            assert!(ids.insert(tool.id));
            assert!(!tool.label.is_empty());
            assert!(!tool.icon.is_empty());
            assert_eq!(tool.action, tool.id.action());
        }
        for id in HubToolId::ALL {
            assert!(!id.group().is_empty());
        }
    }

    #[test]
    fn tab_actions_stay_on_panel_views() {
        assert_eq!(HubToolId::Files.action(), HubAction::Tab(RightTab::Files));
        assert_eq!(
            HubToolId::Changes.action(),
            HubAction::Tab(RightTab::Changes)
        );
        assert_eq!(HubToolId::History.action(), HubAction::Tab(RightTab::Graph));
        assert_eq!(HubToolId::Threads.action(), HubAction::Threads);
        assert_eq!(HubToolId::Terminal.action(), HubAction::Terminal);
        assert_eq!(HubToolId::AgentSettings.action(), HubAction::AgentSettings);
    }
}
