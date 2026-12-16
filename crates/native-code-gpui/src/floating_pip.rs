//! Shared floating preview (picture-in-picture) chrome and geometry used by
//! the browser and Computer Use PiPs. Both cards float over the chat without
//! taking focus, drag from their header, resize from the corner and clamp
//! themselves into the current window.
use crate::theme::*;
use gpui::{
    AnyElement, Context, CursorStyle, Div, Hsla, MouseButton, MouseDownEvent, Role, Stateful, div,
    prelude::*, px,
};

/// Fits a saved PiP geometry inside the current window while preserving the
/// user's size as far as possible. Runs every frame, so shrinking the window
/// keeps the card reachable without overwriting the saved spot.
pub(crate) fn clamp_rect(
    state: crate::workspace::FloatingPipState,
    vw: f32,
    vh: f32,
) -> (f32, f32, f32, f32) {
    let vw = vw.max(1.);
    let vh = vh.max(1.);
    let max_w = (vw - 16.).max(220.);
    let min_w = 260f32.min(max_w);
    let upper_w = 900f32.min(max_w).max(min_w);
    let w = state.width.clamp(min_w, upper_w);
    let max_h = (vh - 56.).max(140.);
    let min_h = 170f32.min(max_h);
    let upper_h = 700f32.min(max_h).max(min_h);
    let h = state.height.clamp(min_h, upper_h);
    let max_x = (vw - w - 8.).max(8.);
    let x = state.x.clamp(8., max_x);
    let max_y = (vh - h - 8.).max(8.);
    let min_y = 44f32.min(max_y);
    let y = state.y.clamp(min_y, max_y);
    (x, y, w, h)
}

/// Card frame shared by both floating previews. Callers attach their own
/// stable id, role, key context and focus handle.
pub(crate) fn pip_shell(accent: Hsla, header: AnyElement, body: AnyElement) -> Div {
    div()
        .size_full()
        .rounded(px(13.))
        .overflow_hidden()
        .border_1()
        .border_color(accent.opacity(0.38))
        .bg(pane_fill())
        .text_color(content(0.96))
        .shadow(vec![
            gpui::BoxShadow::new(px(0.), px(14.), black(0.32)).blur_radius(px(36.)),
            gpui::BoxShadow::new(px(0.), px(1.), black(0.25)).blur_radius(px(4.)),
        ])
        .flex()
        .flex_col()
        .child(header)
        .child(body)
}

/// Draggable header bar: status dot, icon, truncated title, optional spinner
/// and trailing action buttons. Clicks on the header never reach the chat or
/// take keyboard focus.
pub(crate) struct PipHeaderSpec {
    pub id: &'static str,
    pub debug: &'static str,
    pub aria_label: &'static str,
    pub icon_path: &'static str,
    pub dot_color: Hsla,
    pub accent: Hsla,
}

pub(crate) fn pip_header<T: 'static>(
    spec: PipHeaderSpec,
    title: impl IntoElement,
    loading: bool,
    actions: Vec<AnyElement>,
    on_move: impl Fn(f32, f32, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> AnyElement {
    let PipHeaderSpec {
        id,
        debug,
        aria_label,
        icon_path,
        dot_color,
        accent,
    } = spec;
    div()
        .id(id)
        .debug_selector(move || debug.into())
        .role(Role::Toolbar)
        .aria_label(aria_label)
        .h(px(30.))
        .flex_shrink_0()
        .w_full()
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(6.))
        .bg(content(0.055))
        .border_b_1()
        .border_color(content(0.06))
        .cursor(CursorStyle::OpenHand)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |_, event: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                on_move(event.position.x.as_f32(), event.position.y.as_f32(), cx);
            }),
        )
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .size(px(6.))
                .rounded_full()
                .flex_shrink_0()
                .bg(dot_color),
        )
        .child(
            gpui::svg()
                .path(icon_path)
                .size(px(13.))
                .text_color(accent)
                .flex_shrink_0(),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(11.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(content(0.92))
                .child(title),
        )
        .when(loading, |d| {
            d.child(crate::right_panel::spinner(
                "floating-pip-loading",
                "loader-03",
                12.,
            ))
        })
        .children(actions)
        .into_any_element()
}

/// Footer overlay pinned to the bottom of a preview body.
pub(crate) fn pip_footer(
    id: &'static str,
    live_label: &'static str,
    accent: Hsla,
    text: String,
) -> AnyElement {
    div()
        .id(id)
        .absolute()
        .bottom_0()
        .left_0()
        .right_0()
        .h(px(22.))
        .px(px(7.))
        .flex()
        .items_center()
        .gap(px(5.))
        .bg(black(0.58))
        .text_size(px(10.))
        .child(
            div()
                .flex_shrink_0()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(accent)
                .child(live_label.to_owned()),
        )
        .child(div().text_color(white(0.45)).flex_shrink_0().child("·"))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(white(0.92))
                .child(text),
        )
        .into_any_element()
}

/// Corner resize grip. Pointer events are captured here so dragging never
/// selects chat text or focuses an input.
pub(crate) fn pip_resize_grip<T: 'static>(
    id: &'static str,
    debug: &'static str,
    on_resize: impl Fn(f32, f32, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> AnyElement {
    div()
        .id(id)
        .debug_selector(move || debug.into())
        .role(Role::Button)
        .aria_label("Resize floating preview")
        .absolute()
        .bottom(px(0.))
        .right(px(0.))
        .size(px(22.))
        .cursor(CursorStyle::ResizeUpRightDownLeft)
        .flex()
        .items_end()
        .justify_end()
        .p(px(3.))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |_, event: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                on_resize(event.position.x.as_f32(), event.position.y.as_f32(), cx);
            }),
        )
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(
            div()
                .w(px(9.))
                .h(px(9.))
                .border_r_2()
                .border_b_2()
                .border_color(white(0.78))
                .rounded_br(px(2.)),
        )
        .into_any_element()
}

pub(crate) fn pip_placeholder(icon: impl IntoElement, message: &str) -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .px(px(24.))
        .pb(px(18.))
        .text_align(gpui::TextAlign::Center)
        .child(icon)
        .child(
            div()
                .text_size(px(11.))
                .text_color(content(0.62))
                .child(message.to_owned()),
        )
        .into_any_element()
}

pub(crate) fn pip_icon_button(
    id: &'static str,
    label: &'static str,
    path: &'static str,
) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(Role::Button)
        .aria_label(label)
        .size(px(22.))
        .flex_shrink_0()
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .hover(|s| s.bg(content(0.12)))
        .child(
            gpui::svg()
                .path(path)
                .size(px(13.))
                .text_color(content(0.68)),
        )
}

pub(crate) fn truncate_pip(text: &str, max: usize) -> String {
    let single = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if single.chars().count() <= max {
        return single;
    }
    let mut out: String = single.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

pub(crate) fn tint(color: u32, alpha: f32) -> Hsla {
    let mut value: Hsla = gpui::rgb(color).into();
    value.a = alpha;
    value
}
