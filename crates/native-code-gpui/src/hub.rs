//! Sidebar hub: the launch screen for the right sidebar of a conversation.
//!
//! The hub is a single ordered registry of tools. Each row names its icon,
//! label, description and action; the view only renders the rows that point
//! at a real surface. Adding a tool (for example computer use) means adding
//! one [`HubTool`] row and handling its [`HubAction`].
use crate::theme::*;
use gpui::{
    Animation, AnimationExt, Context, EventEmitter, FocusHandle, FontWeight, KeyDownEvent,
    MouseButton, Render, Role, SharedString, Window, div, prelude::*, px,
};
use std::{collections::HashMap, time::Duration};

/// What choosing a hub row does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HubAction {
    /// Open the integrated browser panel.
    Browser,
    /// Open the built-in terminal in the surface the user configured.
    Terminal,
}

/// Stable identity for a hub entry. Also keys its focus handle and test
/// selectors, so the registry order can change without breaking either.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum HubToolId {
    Browser,
    Terminal,
}

impl HubToolId {
    pub(crate) const ALL: [Self; 2] = [Self::Browser, Self::Terminal];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Browser => "browser",
            Self::Terminal => "terminal",
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Browser => "Browser",
            Self::Terminal => "Terminal",
        }
    }

    pub(crate) const fn description(self) -> &'static str {
        match self {
            Self::Browser => "Browse the web with your agent",
            Self::Terminal => "Run commands in this workspace",
        }
    }

    pub(crate) const fn icon(self) -> &'static str {
        match self {
            Self::Browser => "globe",
            Self::Terminal => "terminal",
        }
    }

    pub(crate) fn group(self) -> &'static str {
        match self {
            Self::Browser => "hub-tool-browser",
            Self::Terminal => "hub-tool-terminal",
        }
    }

    pub(crate) const fn action(self) -> HubAction {
        match self {
            Self::Browser => HubAction::Browser,
            Self::Terminal => HubAction::Terminal,
        }
    }
}

/// One row of the hub registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HubTool {
    pub id: HubToolId,
    pub label: &'static str,
    pub description: &'static str,
    pub icon: &'static str,
    pub action: HubAction,
    /// Rows that need a live terminal surface are hidden on remote projects.
    pub needs_terminal: bool,
}

/// The hub's single ordered source of truth.
const REGISTRY: [HubTool; 2] = [
    HubTool {
        id: HubToolId::Browser,
        label: HubToolId::Browser.label(),
        description: HubToolId::Browser.description(),
        icon: HubToolId::Browser.icon(),
        action: HubToolId::Browser.action(),
        needs_terminal: false,
    },
    HubTool {
        id: HubToolId::Terminal,
        label: HubToolId::Terminal.label(),
        description: HubToolId::Terminal.description(),
        icon: HubToolId::Terminal.icon(),
        action: HubToolId::Terminal.action(),
        needs_terminal: true,
    },
];

/// The rows the hub shows for this workspace. Only tools with a real
/// destination are registered; unavailable ones are omitted rather than
/// rendered as dead controls.
pub(crate) fn tools(terminal_available: bool, browser_available: bool) -> Vec<HubTool> {
    REGISTRY
        .into_iter()
        .filter(|tool| terminal_available || !tool.needs_terminal)
        .filter(|tool| browser_available || tool.id != HubToolId::Browser)
        .collect()
}

pub(crate) enum HubEvent {
    Open(HubTool),
}

pub(crate) struct Hub {
    terminal_available: bool,
    browser_available: bool,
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
            browser_available: true,
            focus,
        }
    }

    pub(crate) fn set_terminal_available(&mut self, available: bool, cx: &mut Context<Self>) {
        if self.terminal_available != available {
            self.terminal_available = available;
            cx.notify();
        }
    }

    /// Shows or hides the `Open Browser` row for the active thread/Bot.
    pub(crate) fn set_browser_available(&mut self, available: bool, cx: &mut Context<Self>) {
        if self.browser_available != available {
            self.browser_available = available;
            cx.notify();
        }
    }

    pub(crate) fn visible_tools(&self) -> Vec<HubTool> {
        tools(self.terminal_available, self.browser_available)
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
                    picked_accent().opacity(0.11)
                } else {
                    picked_accent().opacity(0.18)
                };
                let aria = format!("{}: {}", tool.label, tool.description);
                div()
                    .id(SharedString::from(format!("hub-tool-{}", tool.id.id())))
                    .debug_selector(move || format!("hub-tool-{}", selector.id()))
                    .role(Role::Button)
                    .aria_label(aria)
                    .group(group.clone())
                    .cursor_pointer()
                    .relative()
                    .w_full()
                    .h(px(68.))
                    .rounded(px(16.))
                    .border_1()
                    .border_color(content(0.085))
                    .bg(content(0.04))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(12.))
                    .text_color(content(0.96))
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
                            picked_accent().opacity(if is_light() { 0.42 } else { 0.48 }),
                        )
                    })
                    .child(
                        div()
                            .size(px(38.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(11.))
                            .border_1()
                            .border_color(picked_accent().opacity(if is_light() {
                                0.16
                            } else {
                                0.22
                            }))
                            .bg(tint)
                            .child(
                                icon(tool.icon, 18.)
                                    .text_color(picked_accent())
                                    .group_hover(group.clone(), |s| s.text_color(picked_accent())),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(13.5))
                                    .line_height(px(18.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(tool.label),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.5))
                                    .line_height(px(16.))
                                    .font_weight(FontWeight::NORMAL)
                                    .text_color(content(0.6))
                                    .child(tool.description),
                            ),
                    )
                    .child(
                        div()
                            .size(px(26.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(content(0.045))
                            .group_hover(group.clone(), |s| {
                                s.bg(picked_accent().opacity(if is_light() { 0.12 } else { 0.16 }))
                            })
                            .child(
                                icon("chevron-right", 13.)
                                    .text_color(content(0.36))
                                    .group_hover(group, |s| s.text_color(picked_accent())),
                            ),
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
            .max_w(px(300.))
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
        let with_terminal = tools(true, true);
        assert_eq!(
            with_terminal.iter().map(|t| t.id).collect::<Vec<_>>(),
            [HubToolId::Browser, HubToolId::Terminal]
        );
        assert_eq!(
            with_terminal
                .iter()
                .map(|t| (t.label, t.icon))
                .collect::<Vec<_>>(),
            [("Browser", "globe"), ("Terminal", "terminal")]
        );
        let remote = tools(false, true);
        assert_eq!(remote.len(), 1);
        assert_eq!(remote[0].id, HubToolId::Browser);
        assert!(!remote.iter().any(|t| t.id == HubToolId::Terminal));
        let no_browser = tools(true, false);
        assert_eq!(no_browser.len(), 1);
        assert_eq!(no_browser[0].id, HubToolId::Terminal);
        assert!(!no_browser.iter().any(|t| t.id == HubToolId::Browser));
        let mut ids = std::collections::HashSet::new();
        for tool in &with_terminal {
            assert!(ids.insert(tool.id));
            assert!(!tool.label.is_empty());
            assert!(!tool.description.is_empty());
            assert!(!tool.icon.is_empty());
            assert_eq!(tool.action, tool.id.action());
        }
        for id in HubToolId::ALL {
            assert!(!id.group().is_empty());
        }
    }

    #[test]
    fn hub_actions_reach_the_browser_and_terminal() {
        assert_eq!(HubToolId::Browser.action(), HubAction::Browser);
        assert_eq!(HubToolId::Terminal.action(), HubAction::Terminal);
    }
}
