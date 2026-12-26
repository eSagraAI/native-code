//! What every Settings page is built from: one page title, groups of rows on
//! one kind of card, and one of each control. A page adds words only where a
//! label cannot stand alone; the rest waits in a [`help`] tooltip.
use super::{SettingsView, SliderKind};
use crate::{
    input::Input,
    popover::{
        Align, Anchor, AnchorSlot, Menu, MenuAction, MenuEvent, MenuItem, Side, menu_popover,
        popover,
    },
    theme::*,
};
use gpui::{
    AnyElement, AnyView, App, Context, Div, ElementId, Entity, FontWeight, Hsla, MouseButton,
    MouseDownEvent, Role, SharedString, Stateful, Subscription, Window, div, prelude::*, px,
    relative, rgb,
};
use std::rc::Rc;

pub(super) const RED: u32 = 0xf87171;
pub(super) fn red(alpha: f32) -> Hsla {
    let mut color: Hsla = rgb(RED).into();
    color.a = alpha;
    color
}
pub(super) fn accent(alpha: f32) -> Hsla {
    let mut color: Hsla = accent_color();
    color.a = alpha;
    color
}

/// The widest a page grows: long enough for a label and its control, short
/// enough that the eye never loses the row between them.
pub(super) const COLUMN: f32 = 760.;

/// PageHeader: the page's name, at most one quiet line, and its main action.
pub(super) fn page_header(
    title: &'static str,
    caption: Option<&'static str>,
    action: Option<AnyElement>,
) -> Div {
    div()
        .debug_selector(|| "settings-page-header".into())
        .pb(px(26.))
        .flex()
        .flex_wrap()
        .items_center()
        .gap_3()
        .child(
            div()
                .min_w(px(180.))
                .flex_1()
                .child(
                    div()
                        .text_size(px(22.))
                        .line_height(px(28.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(content(1.))
                        .child(title),
                )
                .when_some(caption, |d, caption| {
                    d.child(
                        div()
                            .mt(px(3.))
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .text_color(content(0.5))
                            .child(caption),
                    )
                }),
        )
        .when_some(action, |d, action| {
            d.child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(action),
            )
        })
}

/// The surface every group, list and form sits on.
pub(super) fn card() -> Div {
    div()
        .overflow_hidden()
        .rounded_xl()
        .border_1()
        .border_color(content(0.07))
        .bg(content(0.03))
        .flex()
        .flex_col()
}

struct Tooltip(SharedString);
impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(10.))
            .py(px(7.))
            .rounded_lg()
            .bg(floating_fill())
            .border_1()
            .border_color(content(0.12))
            .max_w(px(300.))
            .text_size(px(12.))
            .line_height(px(17.))
            .text_color(content(0.85))
            .child(self.0.clone())
    }
}
pub(super) fn tooltip(
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tooltip(text.clone())).into()
}

/// A discreet "why" beside a label: the explanation waits in a tooltip and
/// in the accessible name.
pub(super) fn help(text: impl Into<SharedString>) -> AnyElement {
    let text = text.into();
    div()
        .id(ElementId::Name(text.clone()))
        .role(Role::Note)
        .aria_label(text.clone())
        .flex_shrink_0()
        .size(px(16.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .tab_index(0)
        .border_1()
        .border_color(gpui::transparent_black())
        .focus_visible(crate::primitives::focus_ring)
        .opacity(0.55)
        .hover(|s| s.opacity(1.))
        .child(icon("help", 13.).text_color(content(0.6)))
        .tooltip(tooltip(text))
        .into_any_element()
}

/// A row or group title with its [`help`].
pub(super) fn titled(label: impl Into<SharedString>, why: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(5.))
        .child(div().min_w_0().child(label.into()))
        .child(help(why))
}

/// The box around a text input. Callers size it.
pub(super) fn field(input: Entity<Input>) -> Div {
    field_shell().child(input)
}
fn field_shell() -> Div {
    div()
        .h(px(32.))
        .min_w_0()
        .flex()
        .items_center()
        .rounded_lg()
        .border_1()
        .border_color(content(0.1))
        .bg(content(0.04))
        .hover(|s| s.border_color(content(0.18)))
        .px(px(10.))
}

/// The box around a multi-line input, as tall as its text.
pub(super) fn area(input: Entity<Input>) -> Div {
    field_shell()
        .h_auto()
        .items_stretch()
        .py(px(7.))
        .child(div().min_w_0().flex_1().child(input))
}

/// The fields of a form inside a card.
pub(super) fn form(fields: Vec<AnyElement>) -> AnyElement {
    div()
        .p_4()
        .flex()
        .flex_col()
        .gap_4()
        .children(fields)
        .into_any_element()
}

/// A search box: the same field, led by a magnifier.
pub(super) fn search_box(input: Entity<Input>) -> Div {
    field_shell()
        .gap_2()
        .child(icon("search-01", 14.).text_color(content(0.45)))
        .child(div().min_w_0().flex_1().child(input))
}

/// A form's field: its label above the control.
pub(super) fn labelled(label: impl IntoElement, control: impl IntoElement) -> Div {
    div()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .text_size(px(12.))
                .line_height(px(16.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(content(0.65))
                .child(label),
        )
        .child(control)
}

/// The end of a form: its actions, to the right.
pub(super) fn form_actions(actions: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap_2()
        .children(actions)
        .into_any_element()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tone {
    Info,
    Good,
    Warn,
    Bad,
}
impl Tone {
    fn tint(self) -> Hsla {
        match self {
            Tone::Info => content(0.6),
            Tone::Good => status_ok(),
            Tone::Warn => status_warn(),
            Tone::Bad => status_fail(),
        }
    }
}

/// What just happened, or what went wrong: one line above the page's groups.
pub(super) fn notice(
    selector: &'static str,
    tone: Tone,
    text: impl Into<SharedString>,
    action: Option<AnyElement>,
) -> AnyElement {
    let tint = tone.tint();
    div()
        .id(selector)
        .debug_selector(move || selector.into())
        .role(if tone == Tone::Bad {
            Role::Alert
        } else {
            Role::Status
        })
        .mb_5()
        .rounded_lg()
        .bg(tint.opacity(0.09))
        .px_3()
        .py(px(9.))
        .flex()
        .items_center()
        .gap(px(9.))
        .text_size(px(12.5))
        .line_height(px(18.))
        .text_color(content(0.85))
        .child(
            icon(
                match tone {
                    Tone::Good => "check-circle",
                    _ => "alert-circle",
                },
                15.,
            )
            .text_color(tint),
        )
        .child(div().min_w_0().flex_1().child(text.into()))
        .when_some(action, |d, action| {
            d.child(div().flex_shrink_0().child(action))
        })
        .into_any_element()
}

/// Work in progress, in place of what it will bring.
pub(super) fn loading(text: impl Into<SharedString>) -> AnyElement {
    div()
        .id("settings-loading")
        .role(Role::Status)
        .px_4()
        .py(px(14.))
        .flex()
        .items_center()
        .gap(px(9.))
        .text_size(px(12.5))
        .line_height(px(18.))
        .text_color(content(0.5))
        .child(icon("loader", 14.).text_color(content(0.45)))
        .child(text.into())
        .into_any_element()
}

/// An empty list: what goes here, and the way to add it.
pub(super) fn empty(
    path: &'static str,
    title: impl Into<SharedString>,
    hint: Option<SharedString>,
    action: Option<AnyElement>,
) -> Div {
    div()
        .px_5()
        .py(px(28.))
        .flex()
        .flex_col()
        .items_center()
        .text_center()
        .child(icon(path, 20.).text_color(content(0.35)))
        .child(
            div()
                .mt(px(10.))
                .text_size(px(13.))
                .line_height(px(19.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(content(0.8))
                .child(title.into()),
        )
        .when_some(hint, |d, hint| {
            d.child(
                div()
                    .mt(px(2.))
                    .max_w(px(420.))
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(content(0.45))
                    .child(hint),
            )
        })
        .when_some(action, |d, action| d.child(div().mt(px(14.)).child(action)))
}

/// A question that must be answered before something is lost.
pub(super) fn confirm(question: impl Into<SharedString>, actions: Vec<AnyElement>) -> Div {
    div()
        .px_4()
        .py(px(12.))
        .border_t_1()
        .border_color(content(0.05))
        .bg(status_fail().opacity(0.06))
        .flex()
        .flex_wrap()
        .items_center()
        .gap_3()
        .child(
            div()
                .min_w(px(200.))
                .flex_1()
                .text_size(px(12.5))
                .line_height(px(18.))
                .text_color(content(0.8))
                .child(question.into()),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_2()
                .children(actions),
        )
}

/// The rounded square a provider's or service's mark sits on.
pub(super) fn mark(child: impl IntoElement) -> Div {
    div()
        .size(px(34.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(10.))
        .bg(content(0.06))
        .child(child)
}

/// A 36×20 switch with a 16px knob. The knob takes the opposite ink of a
/// pale accent, so a monochrome theme still shows which side it is on.
pub(super) fn switch(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    disabled: bool,
) -> Stateful<Div> {
    let knob: Hsla = if on && accent_color().l > 0.7 {
        rgb(0x161616).into()
    } else {
        rgb(0xffffff).into()
    };
    div()
        .id(id)
        .role(Role::Switch)
        .aria_label(label.into())
        .aria_toggled(if on {
            gpui::Toggled::True
        } else {
            gpui::Toggled::False
        })
        .relative()
        .h(px(20.))
        .w(px(36.))
        .flex_shrink_0()
        .rounded_full()
        .bg(if on { accent_color() } else { content(0.18) })
        .child(
            div()
                .absolute()
                .top(px(2.))
                .left(px(if on { 18. } else { 2. }))
                .size(px(16.))
                .rounded_full()
                .bg(knob),
        )
        .map(|d| {
            if disabled {
                d.opacity(0.4)
            } else {
                d.tab_index(0)
                    .focus_visible(crate::primitives::focus_ring)
                    .cursor_pointer()
            }
        })
}

type Run = Rc<dyn Fn(&mut SettingsView, &mut Window, &mut Context<SettingsView>)>;
/// One line of a row's "more" menu.
pub(super) struct Choice {
    id: SharedString,
    label: SharedString,
    icon: &'static str,
    danger: bool,
    disabled: bool,
    run: Run,
}
impl Choice {
    /// `id` doubles as the menu row's debug selector.
    pub(super) fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        icon: &'static str,
        run: impl Fn(&mut SettingsView, &mut Window, &mut Context<SettingsView>) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon,
            danger: false,
            disabled: false,
            run: Rc::new(run),
        }
    }
    pub(super) fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
    pub(super) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}
/// The open "more" menu, wherever its button sits.
pub(super) struct RowMenu {
    menu: Entity<Menu>,
    anchor: AnchorSlot,
    _events: Subscription,
}

/// The collapsed Advanced disclosure that contains a searchable setting id,
/// if any, so Settings search can open it before scrolling.
pub(super) fn disclosure_for(setting: &str) -> Option<&'static str> {
    match setting {
        "search-panel"
        | "action-opens-terminal"
        | "terminal-placement"
        | "top-dock"
        | "top-dock-autohide"
        | "close-to-tray"
        | "tray-finish-notifications" => Some("general-advanced"),
        "paced-reveal"
        | "collapse-tool-groups"
        | "fold-finished-work"
        | "bot-activity"
        | "composer-mascot"
        | "empty-session" => Some("chat-advanced"),
        "hue" | "saturation" | "dark-lightness" | "theme-file" => Some("appearance-advanced"),
        "rail-bots-pinned" | "bot-menu-bar-icon" | "bot-archived-list" => Some("bots-advanced"),
        "claude-hooks"
        | "claude-entrypoint"
        | "idle-agents"
        | "show-remaining-usage"
        | "mask-emails" => Some("providers-advanced"),
        "mobile-remote" => Some("mobile-away"),
        "computer-engine" | "computer-requirements" => Some("computer-advanced"),
        _ => None,
    }
}

/// A muted line inside a group card: an empty state or a hint.
pub(crate) fn note(text: impl Into<SharedString>) -> AnyElement {
    div()
        .px_4()
        .py(px(13.))
        .text_size(px(12.5))
        .line_height(px(18.))
        .text_color(content(0.45))
        .child(text.into())
        .into_any_element()
}

/// Status: a dot and a word in a semantic color (`theme::status_ok`,
/// `status_warn`, `status_fail`). `filled` sets it on a soft pill; without it
/// the word stands on the row alone.
pub(crate) fn status_badge(label: impl Into<SharedString>, tint: Hsla, filled: bool) -> AnyElement {
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded_full()
        .when(filled, |d| d.bg(tint.opacity(0.1)).px(px(8.)))
        .py(px(2.))
        .text_size(px(11.5))
        .line_height(px(16.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(tint)
        .child(div().size(px(6.)).rounded_full().bg(tint))
        .child(label.into())
        .into_any_element()
}

/// SecondaryButton.tsx. The label is always painted by `button_base`, so a
/// caller can never forget the visible text; dynamic labels belong in `label`
/// (override `aria_label` after the call when the accessible name differs).
pub(crate) fn secondary_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    danger: bool,
    disabled: bool,
) -> Stateful<Div> {
    secondary_style(button_base(id, label, None), danger, disabled)
}

/// Secondary button with a leading icon before its visible label.
pub(crate) fn secondary_button_with_leading(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    leading: impl IntoElement,
    danger: bool,
    disabled: bool,
) -> Stateful<Div> {
    secondary_style(
        button_base(id, label, Some(leading.into_any_element())),
        danger,
        disabled,
    )
}

/// Secondary button whose only visible content is an icon; `label` is its
/// accessible name and tooltip text.
pub(crate) fn secondary_icon_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    path: &'static str,
    icon_side: f32,
    danger: bool,
    disabled: bool,
) -> Stateful<Div> {
    let label = label.into();
    secondary_style(
        button_shell(id, label).child(icon(path, icon_side)),
        danger,
        disabled,
    )
}

fn secondary_style(d: Stateful<Div>, danger: bool, disabled: bool) -> Stateful<Div> {
    d.map(|d| {
        if disabled {
            d.opacity(0.4).text_color(if danger {
                rgb(RED).into()
            } else {
                content(0.7)
            })
        } else if danger {
            d.tab_index(0)
                .focus_visible(crate::primitives::focus_ring)
                .cursor_pointer()
                .text_color(rgb(RED))
                .hover(|s| s.bg(red(0.12)))
        } else {
            d.tab_index(0)
                .focus_visible(crate::primitives::focus_ring)
                .cursor_pointer()
                .text_color(content(0.85))
                .hover(|s| s.bg(content(0.11)).text_color(content(1.)))
        }
    })
}

fn button_shell(id: impl Into<ElementId>, label: SharedString) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(6.))
        .rounded_lg()
        // Room for the focus ring, so gaining it moves nothing.
        .border_1()
        .border_color(gpui::transparent_black())
        .bg(content(0.06))
        .px(px(11.))
        .py(px(5.))
        .text_size(px(12.))
        .line_height(px(16.))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
}

fn button_base(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    leading: Option<AnyElement>,
) -> Stateful<Div> {
    let label = label.into();
    let base = button_shell(id, label.clone());
    let base = match leading {
        Some(leading) => base.child(leading),
        None => base,
    };
    let debug_label = label.clone();
    base.child(
        div()
            .debug_selector(move || format!("settings-button-label-{debug_label}"))
            .child(label),
    )
}

/// Borderless, square icon actions used by SkillsPage and BotRow.
pub(super) fn icon_action(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    path: &'static str,
    side: f32,
    icon_side: f32,
    alpha: f32,
    disabled: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.into())
        .group("settings-icon-action")
        .size(px(side))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(if side == 20. { 4. } else { 6. }))
        .text_color(content(alpha))
        .when(disabled, |d| d.opacity(0.4))
        .when(!disabled, |d| {
            d.tab_index(0)
                .focus_visible(crate::primitives::focus_ring)
                .cursor_pointer()
                .hover(|s| s.bg(content(0.1)).text_color(content(1.)))
        })
        .child(
            icon(path, icon_side)
                .text_color(content(alpha))
                .when(!disabled, |i| {
                    i.group_hover("settings-icon-action", |s| s.text_color(content(1.)))
                }),
        )
}

pub(crate) fn primary_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    disabled: bool,
) -> Stateful<Div> {
    primary_style(button_base(id, label, None), disabled)
}

/// Primary button with a leading icon before its visible label.
pub(crate) fn primary_button_with_leading(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    leading: impl IntoElement,
    disabled: bool,
) -> Stateful<Div> {
    primary_style(
        button_base(id, label, Some(leading.into_any_element())),
        disabled,
    )
}

fn primary_style(base: Stateful<Div>, disabled: bool) -> Stateful<Div> {
    let mut ink = shell_fill();
    ink.a = 1.;
    base.bg(content(1.)).text_color(ink).map(|d| {
        if disabled {
            d.opacity(0.4)
        } else {
            d.tab_index(0)
                .focus_visible(crate::primitives::focus_ring)
                .cursor_pointer()
                .hover(move |s| s.bg(content(0.85)).text_color(ink))
        }
    })
}

/// The rows of a windowed list that a viewport shows once `above` pixels of
/// the list have scrolled past its top, with a few to spare on each side.
fn visible_rows(count: usize, height: f32, above: f32, view_height: f32) -> std::ops::Range<usize> {
    const MARGIN: usize = 6;
    let above = above.max(0.);
    // Before the first layout nothing is measured; fill a tall window.
    let shown = if view_height > 0. { view_height } else { 1200. };
    let first = (above / height) as usize;
    let last = first + (shown / height).ceil() as usize + 1;
    let start = first.saturating_sub(MARGIN).min(count);
    start..(last + MARGIN).clamp(start, count)
}

/// A group's name, its optional line and its action, above its card.
pub(super) fn group_title(
    title: impl IntoElement,
    description: Option<SharedString>,
    action: Option<AnyElement>,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap_3()
        .min_h(px(28.))
        .pb(px(8.))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .child(
                    div()
                        .text_size(px(14.))
                        .line_height(px(20.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(content(0.95))
                        .child(title),
                )
                .when_some(description, |d, text| {
                    d.child(
                        div()
                            .mt(px(1.))
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(content(0.45))
                            .child(text),
                    )
                }),
        )
        .when_some(action, |d, action| {
            d.child(div().flex_shrink_0().child(action))
        })
}

impl SettingsView {
    pub(super) fn flashing(&self, id: Option<&str>) -> bool {
        id.is_some() && self.revealed.as_deref() == id
    }

    /// Group: a titled card. `first` drops the `pt-8` the CSS `first:` does.
    pub(super) fn group(
        &self,
        id: Option<&'static str>,
        first: bool,
        title: impl IntoElement,
        description: Option<SharedString>,
        action: Option<AnyElement>,
        children: Vec<AnyElement>,
    ) -> AnyElement {
        let flash = self.flashing(id);
        div()
            .relative()
            .when(!first, |d| d.pt(px(30.)))
            .when_some(id, |d, id| {
                d.debug_selector(move || format!("settings-group-{id}"))
                    .child(self.reveal_probe(id))
            })
            .child(group_title(title, description, action))
            .child(
                card()
                    .when(flash, |d| d.border_color(accent(0.6)))
                    .children(children),
            )
            .into_any_element()
    }

    /// A page's first rows, when its own title already names them.
    pub(super) fn lead(&self, children: Vec<AnyElement>) -> AnyElement {
        card().children(children).into_any_element()
    }

    pub(super) fn disclosure_open(&self, id: &'static str) -> bool {
        self.disclosures.get(id).copied().unwrap_or(false)
    }

    /// A collapsed-by-default disclosure card for advanced or destructive
    /// controls. The summary badge stays visible while closed.
    pub(super) fn disclosure(
        &self,
        id: &'static str,
        title: impl Into<SharedString>,
        summary: Option<AnyElement>,
        children: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .mt(px(30.))
            .child(card().child(self.disclosure_body(id, title, summary, children, cx)))
            .into_any_element()
    }

    /// A disclosure as one more row of a card.
    pub(super) fn disclosure_rows(
        &self,
        id: &'static str,
        title: impl Into<SharedString>,
        children: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .border_t_1()
            .border_color(content(0.05))
            .child(self.disclosure_body(id, title, None, children, cx))
            .into_any_element()
    }

    fn disclosure_body(
        &self,
        id: &'static str,
        title: impl Into<SharedString>,
        summary: Option<AnyElement>,
        children: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let open = self.disclosure_open(id);
        let title = title.into();
        let aria_title = title.clone();
        let header = div()
            .id(SharedString::from(format!("disclosure-{id}")))
            .debug_selector({
                let selector = format!("settings-disclosure-{id}");
                move || selector.clone()
            })
            .role(Role::Button)
            .aria_label(aria_title)
            .aria_expanded(open)
            .tab_index(0)
            .focus_visible(crate::primitives::focus_ring)
            .border_1()
            .border_color(gpui::transparent_black())
            .rounded(px(11.))
            .flex()
            .items_center()
            .gap_2()
            .w_full()
            .px(px(15.))
            .py(px(11.))
            .cursor_pointer()
            .text_color(content(if open { 1. } else { 0.75 }))
            .hover(|s| s.bg(content(0.03)).text_color(content(1.)))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .text_size(px(13.))
                    .line_height(px(19.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(title),
            )
            .when_some(summary, |d, badge| {
                d.child(div().flex_shrink_0().child(badge))
            })
            .child(
                icon(
                    if open {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    },
                    14.,
                )
                .text_color(content(0.42)),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.disclosures.insert(id, !open);
                cx.notify();
            }));
        div()
            .debug_selector({
                let selector = format!("settings-advanced-{id}");
                move || selector.clone()
            })
            .child(header)
            .when(open, |d| {
                d.child(
                    div()
                        .border_t_1()
                        .border_color(content(0.05))
                        .flex()
                        .flex_col()
                        .children(children),
                )
            })
    }

    /// Row: a label and description beside its controls. Rows draw their
    /// own top rule, which reads the same as Tailwind's `border-b` with
    /// `last:border-b-0`.
    pub(super) fn row(
        &self,
        id: Option<&'static str>,
        first: bool,
        label: impl IntoElement,
        description: Option<SharedString>,
        controls: Vec<AnyElement>,
    ) -> AnyElement {
        self.row_with(id, first, None, label, description, controls)
    }

    /// A row led by a [`mark`] or an icon.
    pub(super) fn row_with(
        &self,
        id: Option<&'static str>,
        first: bool,
        leading: Option<AnyElement>,
        label: impl IntoElement,
        description: Option<SharedString>,
        controls: Vec<AnyElement>,
    ) -> AnyElement {
        let flash = self.flashing(id);
        // Controls wrap under their label once both no longer fit, so a row
        // needs no width breakpoint of its own.
        div()
            .debug_selector(|| format!("settings-row-{}", id.unwrap_or("anonymous")))
            .relative()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(14.))
            .gap_y_2()
            .px_4()
            .py(px(12.))
            .when(!first, |d| d.border_t_1().border_color(content(0.05)))
            .when(flash, |d| d.bg(accent(0.1)))
            .when_some(id, |d, id| d.child(self.reveal_probe(id)))
            .children(leading)
            .child(
                div()
                    .min_w(px(150.))
                    .flex_1()
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(19.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.95))
                            .child(label),
                    )
                    .when_some(description, |d, text| {
                        d.child(
                            div()
                                .mt(px(1.))
                                .text_size(px(12.))
                                .line_height(px(17.))
                                .text_color(content(0.45))
                                .line_clamp(4)
                                .text_ellipsis()
                                .child(text),
                        )
                    }),
            )
            .when(!controls.is_empty(), |d| {
                d.child(
                    div()
                        .max_w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .children(controls),
                )
            })
            .into_any_element()
    }

    /// The commonest row: a setting that is on or off.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn toggle_row(
        &self,
        id: &'static str,
        first: bool,
        label: &'static str,
        description: Option<&'static str>,
        on: bool,
        cx: &mut Context<Self>,
        set: fn(&mut super::Preferences, bool),
    ) -> AnyElement {
        let toggle = self.toggle(id, label, on, false, cx, move |this, on, cx| {
            this.update(cx, |p| set(p, on))
        });
        self.row(
            Some(id),
            first,
            label,
            description.map(SharedString::from),
            vec![toggle],
        )
    }

    /// A row's "more" button: secondary and destructive actions wait here
    /// instead of lining the row with buttons.
    pub(super) fn more_menu(
        &self,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        disabled: bool,
        choices: Vec<Choice>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (id, label) = (id.into(), label.into());
        let anchor = AnchorSlot::default();
        let choices = Rc::new(choices);
        let selector = id.clone();
        icon_action(
            id,
            label.clone(),
            "more-horizontal",
            28.,
            16.,
            0.55,
            disabled,
        )
        .debug_selector(move || selector.to_string())
        .relative()
        .child(anchor.probe())
        .when(!disabled, |d| {
            d.on_click(cx.listener(move |this, _, window, cx| {
                this.open_row_menu(label.clone(), choices.clone(), anchor.clone(), window, cx)
            }))
        })
        .into_any_element()
    }
    /// A labelled button that opens a menu of choices.
    pub(super) fn menu_button(
        &self,
        id: &'static str,
        label: &'static str,
        disabled: bool,
        choices: Vec<Choice>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let anchor = AnchorSlot::default();
        let choices = Rc::new(choices);
        secondary_button(id, label, false, disabled)
            .debug_selector(move || id.into())
            .relative()
            .child(icon("chevron-down", 12.).text_color(content(0.55)))
            .child(anchor.probe())
            .when(!disabled, |d| {
                d.on_click(cx.listener(move |this, _, window, cx| {
                    this.open_row_menu(label.into(), choices.clone(), anchor.clone(), window, cx)
                }))
            })
            .into_any_element()
    }
    fn open_row_menu(
        &mut self,
        label: SharedString,
        choices: Rc<Vec<Choice>>,
        anchor: AnchorSlot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = choices
            .iter()
            .map(|choice| {
                let action = MenuAction::new(choice.id.clone(), choice.label.clone())
                    .icon(choice.icon)
                    .debug_selector(choice.id.clone())
                    .disabled(choice.disabled);
                MenuItem::Action(Box::new(if choice.danger {
                    action.danger()
                } else {
                    action
                }))
            })
            .collect();
        let menu = cx.new(|cx| Menu::new(label, items, window, cx).width(200.));
        let events = cx.subscribe_in(&menu, window, move |this, _, event, window, cx| {
            this.row_menu = None;
            if let MenuEvent::Picked(id, _) = event
                && let Some(choice) = choices.iter().find(|choice| choice.id == *id)
            {
                (choice.run)(this, window, cx);
            }
            cx.notify();
        });
        self.row_menu = Some(RowMenu {
            menu,
            anchor,
            _events: events,
        });
        cx.notify();
    }
    pub(super) fn row_menu_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.row_menu.as_ref()?;
        Some(
            menu_popover(&open.menu, Anchor::Slot(open.anchor.clone()), cx)
                .align(Align::End)
                .gap(4.)
                .into_any_element(),
        )
    }

    /// A long list of rows, `height` tall each, that builds only the rows on
    /// screen. Hundreds of skills would otherwise be rebuilt by every scroll
    /// step and hover: pages redraw whole.
    pub(super) fn windowed_rows(
        &self,
        id: &'static str,
        count: usize,
        height: f32,
        cx: &mut Context<Self>,
        mut row: impl FnMut(usize, &mut Context<Self>) -> AnyElement,
    ) -> AnyElement {
        // Where the list starts in the page, whatever the scroll position.
        let top = self.list_tops.borrow_mut().entry(id).or_default().clone();
        let view = self.scroll.bounds();
        let range = visible_rows(
            count,
            height,
            top.get()
                .map_or(0., |top| -(self.scroll.offset().y.as_f32() + top)),
            view.size.height.as_f32(),
        );
        let space = |rows: usize| div().flex_shrink_0().h(px(rows as f32 * height));
        let (scroll, weak) = (self.scroll.clone(), cx.weak_entity());
        div()
            .relative()
            .flex()
            .flex_col()
            .child(
                gpui::canvas(
                    move |bounds, window, _| {
                        let now =
                            (bounds.top() - scroll.bounds().top() - scroll.offset().y).as_f32();
                        let was = top.replace(Some(now));
                        // What sits above grew or shrank past the margin.
                        if was.is_none_or(|was| (was - now).abs() > height * 2.) {
                            window.on_next_frame(move |_, cx| {
                                let _ = weak.update(cx, |_, cx| cx.notify());
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(space(range.start))
            .children(range.clone().map(|ix| {
                div()
                    .flex_shrink_0()
                    .h(px(height))
                    .overflow_hidden()
                    .when(ix > 0, |d| d.border_t_1().border_color(content(0.05)))
                    .child(row(ix, cx))
            }))
            .child(space(count - range.end))
            .into_any_element()
    }

    /// Where search lands: each target reports its place in the page.
    pub(in crate::settings) fn reveal_probe(&self, id: &'static str) -> AnyElement {
        let slot = self.targets.borrow_mut().entry(id).or_default().clone();
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .child(slot.layout_probe())
            .into_any_element()
    }

    /// Toggle: a [`switch`] for one of this view's settings.
    pub(super) fn toggle(
        &self,
        id: &'static str,
        label: impl Into<SharedString>,
        on: bool,
        disabled: bool,
        cx: &mut Context<Self>,
        change: impl Fn(&mut Self, bool, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        switch(
            SharedString::from(format!("toggle-{id}")),
            label,
            on,
            disabled,
        )
        .debug_selector(move || format!("settings-toggle-{id}"))
        .when(!disabled, |d| {
            d.on_click(cx.listener(move |this, _, _, cx| change(this, !on, cx)))
        })
        .into_any_element()
    }

    /// Segmented: equal-width options in a hairline frame.
    pub(super) fn segmented(
        &self,
        id: &'static str,
        label: &'static str,
        value: &str,
        options: &[(&'static str, &str)],
        cx: &mut Context<Self>,
        change: impl Fn(&mut Self, &'static str, &mut Context<Self>) + Clone + 'static,
    ) -> AnyElement {
        div()
            .id(SharedString::from(format!("segmented-{id}")))
            .role(Role::RadioGroup)
            .aria_label(label)
            .grid()
            .grid_cols(options.len() as u16)
            .flex_shrink_0()
            .gap(px(2.))
            .rounded_lg()
            .bg(content(0.06))
            .p(px(2.))
            .text_size(px(12.))
            .line_height(px(16.))
            .children(options.iter().map(|&(option, text)| {
                let selected = value == option;
                let change = change.clone();
                div()
                    .id(SharedString::from(format!("segmented-{id}-{option}")))
                    .debug_selector(move || format!("settings-{id}-{option}"))
                    .role(Role::RadioButton)
                    .aria_label(text.to_owned())
                    .aria_selected(selected)
                    .min_w_0()
                    .flex()
                    .justify_center()
                    .whitespace_nowrap()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .px(px(10.))
                    .py(px(3.))
                    .font_weight(FontWeight::MEDIUM)
                    .tab_index(0)
                    .focus_visible(crate::primitives::focus_ring)
                    .cursor_pointer()
                    .map(|d| {
                        if selected {
                            d.bg(content(0.13)).text_color(content(1.))
                        } else {
                            d.text_color(content(0.55))
                                .hover(|s| s.text_color(content(1.)))
                        }
                    })
                    .child(text.to_owned())
                    .on_click(cx.listener(move |this, _, _, cx| change(this, option, cx)))
            }))
            .into_any_element()
    }

    /// Slider: a 4px track and 12px thumb, then its value, in a 224px row.
    pub(super) fn slider(
        &self,
        kind: SliderKind,
        display: String,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (min, max) = kind.range();
        let value = kind.get(&self.prefs);
        let fraction = if max > min {
            (value.saturating_sub(min)) as f32 / (max - min) as f32
        } else {
            0.
        };
        let slot = self
            .slider_tracks
            .borrow_mut()
            .entry(kind)
            .or_default()
            .clone();
        div()
            .w(px(224.))
            .max_w_full()
            .flex()
            .items_center()
            .gap_3()
            .when(disabled, |d| d.opacity(0.4))
            .child(
                div()
                    .id(SharedString::from(format!("slider-{}", kind.id())))
                    .debug_selector(move || format!("settings-slider-{}", kind.id()))
                    .role(Role::Slider)
                    .aria_label(kind.label())
                    .min_w_0()
                    .flex_1()
                    .h(px(12.))
                    .relative()
                    .flex()
                    .items_center()
                    .child(slot.layout_probe())
                    .child(div().w_full().h(px(4.)).rounded_full().bg(content(0.15)))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left(relative(fraction))
                            .ml(px(-6. + 12. * (0.5 - fraction)))
                            .size(px(12.))
                            .rounded_full()
                            .bg(content(1.)),
                    )
                    .when(!disabled, |d| {
                        d.cursor_pointer().on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                this.slider_drag = Some(kind);
                                this.slide(kind, event.position.x, cx);
                                cx.stop_propagation();
                            }),
                        )
                    }),
            )
            .child(
                div()
                    .w(px(40.))
                    .flex_shrink_0()
                    .text_right()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(content(1.))
                    .child(display),
            )
            .into_any_element()
    }
    pub(super) fn slide(&mut self, kind: SliderKind, x: gpui::Pixels, cx: &mut Context<Self>) {
        let Some(bounds) = self.slider_tracks.borrow().get(&kind).and_then(|s| s.get()) else {
            return;
        };
        let (min, max) = kind.range();
        // A range input's thumb travels the track less its own width.
        let travel = (bounds.size.width.as_f32() - 12.).max(1.);
        let fraction = ((x - bounds.left()).as_f32() - 6.).clamp(0., travel) / travel;
        let value = min + ((max - min) as f32 * fraction).round() as u32;
        if kind.get(&self.prefs) != value {
            self.update(cx, |p| kind.set(p, value));
        }
    }

    /// Select: a bordered trigger opening a listbox popover below it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn select(
        &self,
        id: &'static str,
        label: &'static str,
        value: &str,
        options: Vec<(String, SharedString, Option<AnyElement>)>,
        width: Option<f32>,
        cx: &mut Context<Self>,
        change: impl Fn(&mut Self, String, &mut Context<Self>) + Clone + 'static,
    ) -> AnyElement {
        let open = self.select_open == Some(id);
        let slot: AnchorSlot = self
            .select_anchors
            .borrow_mut()
            .entry(id)
            .or_default()
            .clone();
        let selected = options.iter().position(|(v, _, _)| v == value);
        // The trigger borrows the selected icon; its row keeps the space.
        let icons = options.iter().any(|(_, _, icon)| icon.is_some());
        let mut options = options;
        let (trigger_label, trigger_icon) = match selected {
            Some(ix) => {
                let (_, text, icon) = &mut options[ix];
                (text.clone(), icon.take())
            }
            None => (SharedString::from(value.to_owned()), None),
        };
        // Long lists get a filter field; the list shows only matching rows.
        let searchable = options.len() > SEARCHABLE_SELECT;
        let query = if open && searchable {
            self.select_query.trim().to_lowercase()
        } else {
            String::new()
        };
        if !query.is_empty() {
            options.retain(|(_, text, _)| text.to_lowercase().contains(&query));
        }
        let values: Vec<String> = options.iter().map(|(v, _, _)| v.clone()).collect();
        let weak = cx.weak_entity();
        div()
            .relative()
            .map(|d| match width {
                Some(w) => d.w(px(w)),
                None => d.min_w(px(150.)).max_w(px(220.)),
            })
            .child(
                div()
                    .id(SharedString::from(format!("select-{id}")))
                    .debug_selector(move || format!("settings-select-{id}"))
                    .role(Role::ComboBox)
                    .aria_label(format!("{label}: {trigger_label}"))
                    .aria_expanded(open)
                    .relative()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .bg(content(0.06))
                    .pl(px(11.))
                    .pr(px(8.))
                    .py(px(5.))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(content(0.95))
                    .tab_index(0)
                    .focus_visible(crate::primitives::focus_ring)
                    .cursor_pointer()
                    .hover(|s| s.bg(content(0.1)))
                    .child(slot.probe())
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .when_some(trigger_icon, |d, icon| {
                                d.child(
                                    div()
                                        .size_4()
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(icon),
                                )
                            })
                            .child(div().min_w_0().truncate().child(trigger_label)),
                    )
                    .child(icon("chevrons-up-down", 13.).text_color(content(if open {
                        0.9
                    } else {
                        0.5
                    })))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.select_open == Some(id) {
                            this.select_open = None;
                        } else {
                            this.select_open = Some(id);
                            this.select_active = selected.unwrap_or(0);
                            this.select_scroll.scroll_to_item(this.select_active);
                            this.select_query.clear();
                            if searchable {
                                this.select_filter
                                    .update(cx, |i, cx| i.set_text(String::new(), cx));
                                window.focus(
                                    &gpui::Focusable::focus_handle(&this.select_filter, cx),
                                    cx,
                                );
                            } else {
                                window.focus(&this.select_focus, cx);
                            }
                        }
                        cx.notify();
                    })),
            )
            .when(open, |d| {
                let active = self.select_active;
                let rows = options
                    .into_iter()
                    .enumerate()
                    .map(|(ix, (option, text, icon_el))| {
                        let is_selected = option == value;
                        let highlighted = ix == active;
                        let change = change.clone();
                        div()
                            .id(SharedString::from(format!("select-{id}-{ix}")))
                            .debug_selector(move || format!("settings-option-{id}-{ix}"))
                            .role(Role::ListBoxOption)
                            .aria_label(text.clone())
                            .aria_selected(is_selected)
                            .w_full()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_2()
                            .rounded_lg()
                            .px_2()
                            .py(px(6.))
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(content(1.))
                            .cursor_pointer()
                            .map(|d| {
                                if highlighted || is_selected {
                                    d.bg(content(0.1))
                                } else {
                                    d.hover(|s| s.bg(content(0.05)))
                                }
                            })
                            .when(icons, |d| {
                                d.child(
                                    div()
                                        .size_4()
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .children(icon_el),
                                )
                            })
                            .child(div().min_w_0().flex_1().truncate().child(text))
                            .when(is_selected, |d| {
                                d.child(icon("check-hi", 14.).text_color(content(1.)))
                            })
                            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                                if this.select_active != ix {
                                    this.select_active = ix;
                                    cx.notify();
                                }
                            }))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.select_open = None;
                                change(this, option.clone(), cx);
                                window.focus(&this.focus, cx);
                                cx.notify();
                            }))
                    })
                    .collect::<Vec<_>>();
                let count = rows.len();
                let filter = searchable.then(|| {
                    div()
                        .flex_shrink_0()
                        .h(px(28.))
                        .mb_1()
                        .flex()
                        .items_center()
                        .gap_2()
                        .rounded_md()
                        .border_1()
                        .border_color(content(0.1))
                        .px_2()
                        .child(icon("search-01", 14.).text_color(content(0.45)))
                        .child(div().min_w_0().flex_1().child(self.select_filter.clone()))
                });
                let keys_change = change.clone();
                d.child(
                    popover(
                        SharedString::from(format!("select-popover-{id}")),
                        Anchor::Slot(slot),
                    )
                    .side(Side::Bottom)
                    .align(Align::End)
                    .width(280.)
                    .max_height(320.)
                    .padding(4.)
                    .on_dismiss(move |window, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.select_open = None;
                            window.focus(&this.focus, cx);
                            cx.notify();
                        });
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .children(filter)
                            .child(
                                div()
                                    .id(SharedString::from(format!("select-list-{id}")))
                                    .role(Role::ListBox)
                                    .aria_label(label)
                                    .track_focus(&self.select_focus)
                                    .track_scroll(&self.select_scroll)
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .flex()
                                    .flex_col()
                                    .children(rows)
                                    .when(count == 0, |d| {
                                        d.child(
                                            div()
                                                .px_2()
                                                .py(px(6.))
                                                .text_size(px(12.))
                                                .line_height(px(16.))
                                                .text_color(content(0.5))
                                                .child("No matches"),
                                        )
                                    }),
                            )
                            .on_key_down(cx.listener(
                                move |this, event: &gpui::KeyDownEvent, window, cx| {
                                    let key = event.keystroke.key.as_str();
                                    let last = count.saturating_sub(1);
                                    match key {
                                        "down" => {
                                            this.select_active = (this.select_active + 1).min(last)
                                        }
                                        "up" => {
                                            this.select_active =
                                                this.select_active.saturating_sub(1)
                                        }
                                        "home" => this.select_active = 0,
                                        "end" => this.select_active = last,
                                        "enter" | "tab" => {
                                            if let Some(v) = values.get(this.select_active) {
                                                keys_change(this, v.clone(), cx);
                                            }
                                            this.select_open = None;
                                            window.focus(&this.focus, cx);
                                        }
                                        "escape" => {
                                            this.select_open = None;
                                            window.focus(&this.focus, cx);
                                        }
                                        _ => return,
                                    }
                                    this.select_scroll.scroll_to_item(this.select_active);
                                    cx.stop_propagation();
                                    cx.notify();
                                },
                            )),
                    ),
                )
            })
            .into_any_element()
    }
}

/// Selects with more options than this get a filter field.
const SEARCHABLE_SELECT: usize = 8;

impl SettingsView {
    pub(super) fn project_picker(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let options = self
            .ctx
            .projects
            .iter()
            .map(|(path, label)| {
                (
                    path.clone(),
                    SharedString::from(label.clone()),
                    Some(icon("folder", 14.).into_any_element()),
                )
            })
            .collect();
        let value = self.selected_project.clone();
        self.select(
            "settings-project",
            "Project",
            &value,
            options,
            None,
            cx,
            |this, value, cx| {
                this.selected_project = value;
                this.refresh(cx);
            },
        )
    }
    pub(super) fn refresh_button(
        &self,
        id: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        secondary_button_with_leading(
            id,
            label,
            icon("refresh-cw", 14.),
            false,
            self.discovery_loading,
        )
        .when(!self.discovery_loading, |d| {
            d.on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))
        })
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_windowed_list_builds_only_what_the_viewport_shows() {
        // Not measured yet, at the top, in the middle and past the end.
        assert_eq!(visible_rows(500, 60., 0., 0.), 0..27);
        assert_eq!(visible_rows(500, 60., -200., 600.), 0..17);
        assert_eq!(visible_rows(500, 60., 6000., 600.), 94..117);
        assert_eq!(visible_rows(500, 60., 29_800., 600.), 490..500);
        assert_eq!(visible_rows(3, 60., 0., 600.), 0..3);
        assert_eq!(visible_rows(3, 60., 9000., 600.), 3..3);
    }
}
