//! The Focused layout's primary navigation: a narrow icon rail beside the
//! secondary Bots/threads column, in the OpenBot style. Every glyph is a real
//! destination of the app — no decorative icons — and the classic layout
//! keeps its original project rail instead.
use super::*;
use crate::workspace::AppView;
use gpui::{AnyElement, PathBuilder, canvas, svg};
use native_code_core::usage_ledger::UsageSummary;

/// The rail's width: one icon column with breathing room, nothing else.
pub(super) const ICON_RAIL_WIDTH: f32 = 52.;

/// A destination button's edge inside the rail (a comfortable pill target).
const BUTTON: f32 = 38.;

/// Compact usage-ring data for the rail: today's share of the week and the
/// week's share of the month, both clamped to `0..=1`, with the raw counts
/// for the tooltip. Read once from the local usage ledger.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct RailUsage {
    pub(crate) session: f32,
    pub(crate) weekly: f32,
    pub(crate) today_turns: u64,
    pub(crate) week_turns: u64,
    pub(crate) month_turns: u64,
    pub(crate) today_tokens: u64,
    pub(crate) week_tokens: u64,
}

/// Derives the rail's two ring fractions from Today / 7 days / 30 days
/// usage summaries. Pure so the ratio math is covered without a window.
pub(crate) fn rail_usage_from(
    today: &UsageSummary,
    week: &UsageSummary,
    month: &UsageSummary,
) -> RailUsage {
    let today_turns = today.totals.turns;
    let week_turns = week.totals.turns;
    let month_turns = month.totals.turns;
    let ratio = |part: u64, whole: u64| {
        if whole == 0 {
            0.
        } else {
            (part as f32 / whole as f32).clamp(0., 1.)
        }
    };
    RailUsage {
        session: ratio(today_turns, week_turns),
        weekly: ratio(week_turns, month_turns),
        today_turns,
        week_turns,
        month_turns,
        today_tokens: today.totals.tokens_without_cache_reads(),
        week_tokens: week.totals.tokens_without_cache_reads(),
    }
}

fn usage_ring_canvas(usage: Option<RailUsage>) -> AnyElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let center = bounds.center();
            let mut draw_ring = |radius: f32, amount: f32, alpha: f32| {
                let mut path = PathBuilder::stroke(px(1.6));
                let steps = (amount.clamp(0., 1.) * 72.).ceil().max(1.) as usize;
                for step in 0..=steps {
                    let angle =
                        step as f32 / steps as f32 * amount.clamp(0., 1.) * std::f32::consts::TAU
                            - std::f32::consts::FRAC_PI_2;
                    let point =
                        center + gpui::point(px(radius * angle.cos()), px(radius * angle.sin()));
                    if step == 0 {
                        path.move_to(point);
                    } else {
                        path.line_to(point);
                    }
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, content(alpha));
                }
            };
            draw_ring(8., 1., 0.14);
            draw_ring(4.6, 1., 0.14);
            if let Some(usage) = usage {
                if usage.weekly > 0.001 {
                    draw_ring(8., usage.weekly, 0.78);
                }
                if usage.session > 0.001 {
                    draw_ring(4.6, usage.session, 0.95);
                }
            }
        },
    )
    .size(px(22.))
    .flex_shrink_0()
    .into_any_element()
}

/// The pill counting what waits on the user, on the rail and compact buttons.
pub(super) fn needs_you_badge(slug: &'static str, count: usize) -> AnyElement {
    let ink = {
        let mut ink = shell_fill();
        ink.a = 1.;
        ink
    };
    div()
        .debug_selector(move || format!("icon-rail-{slug}-count"))
        .absolute()
        .top(px(1.))
        .right(px(1.))
        .min_w(px(15.))
        .h(px(15.))
        .px(px(3.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(content(0.95))
        .text_color(ink)
        .text_size(px(9.5))
        .font_weight(FontWeight::SEMIBOLD)
        .child(if count > 99 {
            "99+".to_owned()
        } else {
            count.to_string()
        })
        .into_any_element()
}

/// The unread counter pill on the Email navigation icons. Painted absolutely
/// so the destination never changes size or shifts its neighbors when mail
/// arrives, and holds the same spot while the count changes.
pub(super) fn unread_count_badge(selector: &'static str, count: usize) -> AnyElement {
    let (bg, ink) = primary_action(true);
    div()
        .debug_selector(move || selector.to_owned())
        .absolute()
        .top(px(1.))
        .right(px(1.))
        .min_w(px(15.))
        .h(px(15.))
        .px(px(4.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(bg)
        .text_color(ink)
        .text_size(px(9.5))
        .line_height(px(15.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(crate::email::unread_badge_label(count as i64))
        .into_any_element()
}

/// The rail's text tooltip, shaped like the project rail's.
pub(crate) struct RailTooltip(pub(crate) String);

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
    NeedsYou,
    Inbox,
    Email,
    Todos,
    Artifacts,
    Automations,
    Marketplace,
}

impl RailDestination {
    const MAIN: [Self; 10] = [
        Self::Bots,
        Self::Projects,
        Self::Search,
        Self::NeedsYou,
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
            Self::NeedsYou => "needs-you",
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
            Self::NeedsYou => "Needs you",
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
            Self::Projects => "folder-01",
            Self::Search => "search-01",
            Self::NeedsYou => AppView::NeedsYou.icon(),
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
            Self::NeedsYou => Some(format!("{MOD}⇧I")),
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
            Self::Bots
            | Self::Projects
            | Self::Search
            | Self::NeedsYou
            | Self::Artifacts
            | Self::Marketplace => true,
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
            Self::NeedsYou => Some(AppView::NeedsYou),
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
            AppView::NeedsYou => self.open_needs_you(window, cx),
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
            RailDestination::NeedsYou if self.needs_you_count() > 0 => {
                Some(needs_you_badge(slug, self.needs_you_count()))
            }
            RailDestination::Email if self.email_unread_count() > 0 => Some(unread_count_badge(
                "icon-rail-email-count",
                self.email_unread_count(),
            )),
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
        let unread = destination == RailDestination::Email && self.email_unread_count() > 0;
        let aria_label = if unread {
            format!("Email, {} unread", self.email_unread_count())
        } else {
            label.to_owned()
        };
        let tooltip = if unread {
            format!(
                "Email · {} unread",
                crate::email::unread_badge_label(self.email_unread_count() as i64)
            )
        } else {
            destination.tooltip()
        };
        let badge = self.rail_badge(destination, cx);
        div()
            .id(SharedString::from(format!("icon-rail-{slug}")))
            .debug_selector(move || format!("icon-rail-{slug}"))
            .role(Role::Button)
            .aria_label(aria_label)
            .aria_selected(active)
            .group("icon-rail-button")
            .relative()
            .size(px(BUTTON))
            .flex_shrink_0()
            .rounded(px(11.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_color(content(if active || unread { 1. } else { 0.5 }))
            .when(active, |d| {
                d.bg(content(0.1)).child(
                    div()
                        .absolute()
                        .left(px(-6.))
                        .top(px(10.))
                        .bottom(px(10.))
                        .w(px(2.))
                        .rounded_full()
                        .bg(content(0.9)),
                )
            })
            .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
            .child(
                icon(destination.glyph(), 20.)
                    .text_color(content(if active || unread { 1. } else { 0.55 }))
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

    /// The usage rings button: today vs the week (inner ring) and the week vs
    /// the month (outer ring), opening the full usage dashboard on click.
    fn rail_usage_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let usage = self.rail_usage;
        let tooltip = match usage {
            Some(usage) if usage.week_turns > 0 || usage.month_turns > 0 => format!(
                "Usage · Today {} turns ({} tokens) · 7 days {} turns ({} tokens) · 30 days {} turns",
                usage.today_turns,
                native_code_core::context::format_tokens(usage.today_tokens),
                usage.week_turns,
                native_code_core::context::format_tokens(usage.week_tokens),
                usage.month_turns,
            ),
            _ => "Usage · Open the local usage dashboard".to_owned(),
        };
        div()
            .id("icon-rail-usage")
            .debug_selector(|| "icon-rail-usage".into())
            .role(Role::Button)
            .aria_label("Usage dashboard")
            .group("icon-rail-button")
            .relative()
            .size(px(BUTTON))
            .flex_shrink_0()
            .rounded(px(11.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(content(0.08)))
            .child(usage_ring_canvas(usage))
            .tooltip(move |_, cx| cx.new(|_| RailTooltip(tooltip.clone())).into())
            .on_click(cx.listener(|_, _, _, cx| {
                if let Some(dashboard) = crate::usage_dashboard::get(cx) {
                    dashboard.update(cx, |dashboard, cx| dashboard.open(cx));
                }
            }))
            .into_any_element()
    }

    /// The rail itself. In the boxy layouts the window's navigation overlay
    /// (traffic lights, sidebar toggle, visit arrows) covers the top strip,
    /// so the content starts below it, like the sidebar's own header does.
    pub(super) fn icon_rail(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let boxy = self.workspace.boxy_layout();
        let active_bot = self
            .bots
            .as_ref()
            .and_then(|bots| bots.read(cx).current().cloned());
        let brand = match &active_bot {
            Some(bot) => crate::bots::avatar::avatar(&bot.mascot, bot.color, "idle", 26., false),
            None => svg()
                .path("native-code-mark-mono.svg")
                .size(px(22.))
                .text_color(content(0.85))
                .flex_shrink_0()
                .into_any_element(),
        };
        let foot = match &active_bot {
            Some(bot) => crate::bots::avatar::avatar(&bot.mascot, bot.color, "idle", 24., false),
            None => icon("account-user", 18.)
                .text_color(content(0.55))
                .into_any_element(),
        };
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
            .gap(px(1.))
            .bg(sidebar_surface())
            .when(boxy, |d| {
                d.border_r_1().border_color(content(0.06)).child(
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
                    .mt(px(if boxy { 4. } else { 10. }))
                    .mb(px(6.))
                    .size(px(36.))
                    .flex_shrink_0()
                    .rounded(px(11.))
                    .bg(content(0.07))
                    .flex()
                    .items_center()
                    .justify_center()
                    .tooltip(move |_, cx| cx.new(|_| RailTooltip("Native Code".to_owned())).into())
                    .child(brand),
            )
            .children(
                RailDestination::MAIN
                    .into_iter()
                    .filter(|destination| destination.visible(self))
                    .map(|destination| self.rail_button(destination, cx)),
            )
            .child(
                div()
                    .w(px(22.))
                    .h(px(1.))
                    .my(px(4.))
                    .flex_shrink_0()
                    .bg(content(0.08)),
            )
            .child(self.rail_usage_button(cx))
            .child(div().flex_1())
            .child(
                div()
                    .w_full()
                    .py(px(3.))
                    .flex()
                    .justify_center()
                    .child(self.account_compact_button("icon-rail-account", cx)),
            )
            .child(
                div()
                    .id("icon-rail-feedback")
                    .debug_selector(|| "icon-rail-feedback".into())
                    .role(Role::Button)
                    .aria_label("Send feedback")
                    .group("icon-rail-button")
                    .cursor_pointer()
                    .size(px(BUTTON))
                    .flex_shrink_0()
                    .rounded(px(11.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|s| s.bg(content(0.08)))
                    .tooltip(move |_, cx| {
                        cx.new(|_| RailTooltip("Send feedback".to_owned())).into()
                    })
                    .child(
                        icon("message-square", 20.)
                            .text_color(content(0.55))
                            .group_hover("icon-rail-button", |s| s.text_color(content(1.))),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.open_feedback_dialog(cx))),
            )
            .child(
                div()
                    .id("icon-rail-settings")
                    .debug_selector(|| "icon-rail-settings".into())
                    .role(Role::Button)
                    .aria_label("Settings")
                    .group("icon-rail-button")
                    .cursor_pointer()
                    .size(px(BUTTON))
                    .flex_shrink_0()
                    .rounded(px(11.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|s| s.bg(content(0.08)))
                    .tooltip(move |_, cx| cx.new(|_| RailTooltip("Settings".to_owned())).into())
                    .child(
                        icon("settings", 20.)
                            .text_color(content(0.55))
                            .group_hover("icon-rail-button", |s| s.text_color(content(1.))),
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_settings(crate::settings::Section::General, window, cx)
                    })),
            )
            .child(
                div()
                    .id("icon-rail-profile")
                    .debug_selector(|| "icon-rail-profile".into())
                    .role(Role::Button)
                    .aria_label("Bot identities and settings")
                    .cursor_pointer()
                    .mt(px(2.))
                    .mb(px(10.))
                    .size(px(32.))
                    .flex_shrink_0()
                    .rounded(px(9.))
                    .bg(content(0.07))
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|s| s.bg(content(0.12)))
                    .tooltip(move |_, cx| {
                        cx.new(|_| RailTooltip("Bots & identities".to_owned()))
                            .into()
                    })
                    .child(foot)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_settings(crate::settings::Section::Bots, window, cx)
                    })),
            )
            .into_any_element()
    }
}
