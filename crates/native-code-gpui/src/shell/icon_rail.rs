//! The Focused layout's primary navigation: a narrow icon rail beside the
//! secondary Bots/threads column, in the OpenBot style. Every glyph is a real
//! destination of the app — no decorative icons — and the classic layout
//! keeps its original project rail instead.
use super::*;
use crate::workspace::AppView;
use gpui::svg;

/// The rail's width: one icon column with breathing room, nothing else.
pub(super) const ICON_RAIL_WIDTH: f32 = 52.;

/// A destination button's edge inside the rail.
const BUTTON: f32 = 32.;

/// The rail's text tooltip, shaped like the project rail's.
pub(super) struct RailTooltip(pub(super) String);

impl Render for RailTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(pane_fill())
            .border_1()
            .border_color(content(0.15))
            .text_size(px(12.))
            .text_color(content(1.))
            .child(self.0.clone())
    }
}

/// Every real destination the rail offers, in top-to-bottom order. Settings
/// lives once, at the foot of the secondary column, not twice.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RailDestination {
    Bots,
    Projects,
    Search,
    Inbox,
    Email,
    Todos,
    Artifacts,
    Automations,
    Marketplace,
}

impl RailDestination {
    const MAIN: [Self; 9] = [
        Self::Bots,
        Self::Projects,
        Self::Search,
        Self::Inbox,
        Self::Email,
        Self::Todos,
        Self::Artifacts,
        Self::Automations,
        Self::Marketplace,
    ];

    fn slug(self) -> &'static str {
        match self {
            Self::Bots => "bots",
            Self::Projects => "projects",
            Self::Search => "search",
            Self::Inbox => "inbox",
            Self::Email => "email",
            Self::Todos => "todos",
            Self::Artifacts => "artifacts",
            Self::Automations => "automations",
            Self::Marketplace => "marketplace",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Bots => "Bots",
            Self::Projects => "Projects & threads",
            Self::Search => "Search",
            Self::Inbox => "Inbox",
            Self::Email => "Email",
            Self::Todos => "To-dos",
            Self::Artifacts => "Artifacts",
            Self::Automations => "Automations",
            Self::Marketplace => "Marketplace",
        }
    }

    fn glyph(self) -> &'static str {
        match self {
            Self::Bots => "chatting",
            Self::Projects => AppView::Projects.icon(),
            Self::Search => "search",
            Self::Inbox => AppView::Inbox.icon(),
            Self::Email => AppView::Email.icon(),
            Self::Todos => AppView::Todos.icon(),
            Self::Artifacts => AppView::Artifacts.icon(),
            Self::Automations => AppView::Automations.icon(),
            Self::Marketplace => AppView::Marketplace.icon(),
        }
    }

    fn shortcut(self) -> Option<String> {
        match self {
            Self::Bots => Some(format!("{MOD}B")),
            Self::Projects => Some(format!("{MOD}⇧T")),
            Self::Search => Some(format!("{MOD}K")),
            Self::Marketplace => Some(format!("{MOD}⇧M")),
            _ => None,
        }
    }

    fn tooltip(self) -> String {
        match self.shortcut() {
            Some(shortcut) => format!("{} ({shortcut})", self.label()),
            None => self.label().to_owned(),
        }
    }

    /// The same visibility switches the Sidebar options menu and the old
    /// navigation rows honored, so hiding a destination there hides its icon.
    fn visible(self, shell: &Shell) -> bool {
        match self {
            Self::Bots | Self::Projects | Self::Search | Self::Artifacts | Self::Marketplace => {
                true
            }
            Self::Inbox => shell.workspace.sidebar_inbox_visible,
            Self::Email => shell.workspace.sidebar_email_visible,
            Self::Todos => {
                shell.workspace.preferences.todos && shell.workspace.sidebar_todos_visible
            }
            Self::Automations => shell.workspace.sidebar_automations_visible,
        }
    }

    fn app_view(self) -> Option<AppView> {
        match self {
            Self::Inbox => Some(AppView::Inbox),
            Self::Email => Some(AppView::Email),
            Self::Todos => Some(AppView::Todos),
            Self::Artifacts => Some(AppView::Artifacts),
            Self::Automations => Some(AppView::Automations),
            Self::Marketplace => Some(AppView::Marketplace),
            Self::Projects => Some(AppView::Projects),
            _ => None,
        }
    }
}

impl Shell {
    /// The rail only exists in the unified (Focused) layout; the classic
    /// layout keeps its original project rail, compact mode included.
    pub(super) fn icon_rail_drawn_width(&self) -> f32 {
        if self.workspace.classic_layout {
            0.
        } else {
            ICON_RAIL_WIDTH
        }
    }

    /// Opens a destination, or closes it when it already holds the workspace,
    /// like the classic rail's compact buttons do.
    fn toggle_rail_app_view(&mut self, view: AppView, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_app_view == Some(view) {
            self.close_app_view(window, cx);
            return;
        }
        match view {
            AppView::Inbox => self.open_inbox(window, cx),
            AppView::Email => self.open_email(window, cx),
            AppView::Todos => self.open_todos(window, cx),
            AppView::Artifacts => self.open_artifacts(window, cx),
            AppView::Automations => self.open_automations(window, cx),
            AppView::Marketplace => self.open_marketplace(window, cx),
            AppView::Projects => self.open_projects(window, cx),
        }
    }

    fn rail_destination_active(&self, destination: RailDestination) -> bool {
        match destination {
            RailDestination::Bots => self.workspace.sidebar_visible,
            RailDestination::Search => self.app_search.is_some(),
            _ => destination
                .app_view()
                .is_some_and(|view| self.active_app_view == Some(view)),
        }
    }

    /// The count or unread dot a destination carries, if any.
    fn rail_badge(&self, destination: RailDestination, cx: &App) -> Option<AnyElement> {
        let slug = destination.slug();
        match destination {
            RailDestination::Inbox
                if self
                    .inbox
                    .as_ref()
                    .is_some_and(|inbox| inbox.read(cx).unread_count() > 0) =>
            {
                Some(
                    div()
                        .debug_selector(move || format!("icon-rail-{slug}-unread"))
                        .absolute()
                        .top(px(5.))
                        .right(px(5.))
                        .size(px(6.))
                        .rounded_full()
                        .bg(accent_color())
                        .into_any_element(),
                )
            }
            RailDestination::Todos => self.todo_count.map(|count| {
                div()
                    .debug_selector(move || format!("icon-rail-{slug}-count"))
                    .absolute()
                    .bottom(px(1.))
                    .right(px(3.))
                    .text_size(px(9.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(content(0.6))
                    .child(count.to_string())
                    .into_any_element()
            }),
            RailDestination::Artifacts => self.artifact_count.map(|count| {
                div()
                    .debug_selector(move || format!("icon-rail-{slug}-count"))
                    .absolute()
                    .bottom(px(1.))
                    .right(px(3.))
                    .text_size(px(9.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(content(0.6))
                    .child(count.to_string())
                    .into_any_element()
            }),
            _ => None,
        }
    }

    fn rail_button(&self, destination: RailDestination, cx: &mut Context<Self>) -> AnyElement {
        let slug = destination.slug();
        let label = destination.label();
        let active = self.rail_destination_active(destination);
        let tooltip = destination.tooltip();
        let badge = self.rail_badge(destination, cx);
        div()
            .id(SharedString::from(format!("icon-rail-{slug}")))
            .debug_selector(move || format!("icon-rail-{slug}"))
            .role(Role::Button)
            .aria_label(label)
            .aria_selected(active)
            .group("icon-rail-button")
            .relative()
            .size(px(BUTTON))
            .flex_shrink_0()
            .rounded_md()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_color(content(if active { 1. } else { 0.5 }))
            .when(active, |d| {
                d.bg(content(0.12)).child(
                    div()
                        .absolute()
                        .left(px(-8.))
                        .top(px(8.))
                        .bottom(px(8.))
                        .w(px(2.))
                        .rounded_full()
                        .bg(content(0.9)),
                )
            })
            .hover(|s| s.bg(content(0.1)).text_color(content(1.)))
            .child(
                icon(destination.glyph(), 16.)
                    .text_color(content(if active { 1. } else { 0.55 }))
                    .group_hover("icon-rail-button", |s| s.text_color(content(1.))),
            )
            .when_some(badge, |d, badge| d.child(badge))
            .tooltip(move |_, cx| cx.new(|_| RailTooltip(tooltip.clone())).into())
            .on_click(cx.listener(move |this, _, window, cx| match destination {
                RailDestination::Bots => this.toggle_primary_sidebar(window, cx),
                RailDestination::Search => {
                    if this.app_search.is_some() {
                        this.close_app_search(window, cx);
                    } else {
                        this.focus_search(window, cx);
                    }
                }
                _ => {
                    if let Some(view) = destination.app_view() {
                        this.toggle_rail_app_view(view, window, cx);
                    }
                }
            }))
            .into_any_element()
    }

    /// The rail itself. In the boxy layouts the window's navigation overlay
    /// (traffic lights, sidebar toggle, visit arrows) covers the top strip,
    /// so the content starts below it, like the sidebar's own header does.
    pub(super) fn icon_rail(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let boxy = self.workspace.boxy_layout();
        div()
            .id("icon-rail")
            .debug_selector(|| "icon-rail".into())
            .role(Role::Navigation)
            .w(px(ICON_RAIL_WIDTH))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.))
            .when(!boxy, |d| d.bg(inset_chrome_wash()))
            .when(boxy, |d| {
                d.border_r_1()
                    .border_color(crate::right_panel::stroke())
                    .child(
                        titlebar_drag_area()
                            .w_full()
                            .h(px(TITLE_BAR_HEIGHT))
                            .flex_shrink_0(),
                    )
            })
            .child(
                div()
                    .id("icon-rail-brand")
                    .debug_selector(|| "icon-rail-brand".into())
                    .mt(px(if boxy { 2. } else { 6. }))
                    .mb(px(2.))
                    .size(px(BUTTON))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .tooltip(move |_, cx| cx.new(|_| RailTooltip("Native Code".to_owned())).into())
                    .child(
                        svg()
                            .path("native-code-mark-mono.svg")
                            .size(px(20.))
                            .text_color(content(0.85))
                            .flex_shrink_0(),
                    ),
            )
            .children(
                RailDestination::MAIN
                    .into_iter()
                    .filter(|destination| destination.visible(self))
                    .map(|destination| self.rail_button(destination, cx)),
            )
            .child(div().flex_1())
            .child(div().h(px(6.)))
            .into_any_element()
    }
}
