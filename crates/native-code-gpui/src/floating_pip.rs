//! Shared floating preview (picture-in-picture) chrome and geometry used by
//! the browser and Computer Use PiPs. Both cards float over the chat without
//! taking focus, drag from their header, resize from the corner and clamp
//! themselves into the current window.
//!
//! The card is a frosted glass sheet with a hairline border, an inset top
//! highlight and layered drop shadows. Live previews add a restrained accent
//! wash and rim; resting previews stay neutral. Inside, a rounded screen frame
//! hosts the live image or a placeholder and a compact translucent footer bar
//! carries the state, text and any real quick action.
use crate::status::{self, State};
use crate::theme::*;
use gpui::{
    AnyElement, AnyView, App, BoxShadow, Context, CursorStyle, DispatchPhase, Div, ElementId,
    FontWeight, Hsla, MouseButton, MouseDownEvent, MouseUpEvent, Role, Stateful, Window, canvas,
    div, percentage, prelude::*, px,
};
use std::{rc::Rc, time::Duration};

/// Card corner radius, shared by the shell, its glass and the border overlay.
pub(crate) const PIP_RADIUS: f32 = 18.;
/// Header height: icon chip, two-line identity and the status pill.
pub(crate) const PIP_HEADER_HEIGHT: f32 = 40.;
/// Inset of the rounded screen frame inside the card body.
pub(crate) const PIP_SCREEN_INSET: f32 = 8.;
/// Radius of that screen frame.
const PIP_SCREEN_RADIUS: f32 = 12.;
/// Compact translucent footer bar over the bottom of the screen.
pub(crate) const PIP_FOOTER_HEIGHT: f32 = 28.;
/// Backdrop blur behind the glass sheet, in points (matches popovers/modals).
#[cfg(any(target_os = "macos", target_os = "windows"))]
const PIP_BLUR: f32 = 24.;
/// Height of the bottom scrim that fades the live frame into the footer bar.
pub(crate) const PIP_SCRIM_HEIGHT: f32 = 54.;
/// Peak opacity of that bottom scrim, tested against worst-case frame pixels.
pub(crate) const PIP_SCRIM_ALPHA: f32 = 0.72;
/// First visible frame fades in once; changing frames never replays it.
const PIP_FRAME_FADE: Duration = Duration::from_millis(180);

/// Which gesture the card is currently in, so the header, body and border can
/// show pressed feedback even after the pointer leaves the header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PipGesture {
    Move,
    Resize,
}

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

/// Fill painted under the whole card. Light themes keep the same opaque card
/// as popovers/modals; dark themes tint the blurred chat behind it enough that
/// bright content never washes out the chrome text.
pub(crate) fn pip_glass_fill() -> Hsla {
    if is_light() {
        floating_fill()
    } else {
        let mut fill = pane_fill();
        fill.a = fill.a.max(0.86);
        fill
    }
}

/// Wash over the glass behind the header row.
fn pip_header_fill() -> Hsla {
    content(if is_light() { 0.03 } else { 0.05 })
}

/// Neutral wash behind a status pill: an opaque theme wash in light themes, a
/// darker well in dark themes so semantic tones stay AA over any backdrop.
pub(crate) fn pip_chip_fill(tone: Hsla) -> Hsla {
    if is_light() {
        tone.opacity(0.08)
    } else {
        black(0.36)
    }
}

/// Translucent bar behind the footer row. Nearly opaque in dark themes so
/// semantic labels keep AA over white page/desktop frames; frosted in light.
pub(crate) fn pip_footer_fill() -> Hsla {
    if is_light() {
        let mut fill = floating_fill();
        fill.a = 0.90;
        fill
    } else {
        black(0.82)
    }
}

/// Soft top/bottom scrim color drawn over the live frame.
pub(crate) fn pip_scrim(alpha: f32) -> Hsla {
    if is_light() {
        let mut color = floating_fill();
        color.a = alpha;
        color
    } else {
        black(alpha)
    }
}

/// Hairline rim around the card: neutral at rest, a faint accent in live or
/// working states, and a clear accent while resizing.
pub(crate) fn pip_border(live: bool, resizing: bool, accent: Hsla) -> Hsla {
    let light = is_light();
    if resizing {
        accent.opacity(if light { 0.62 } else { 0.68 })
    } else if live {
        accent.opacity(if accent_is_neutral() {
            if light { 0.24 } else { 0.30 }
        } else if light {
            0.36
        } else {
            0.42
        })
    } else {
        content(if light { 0.11 } else { 0.13 })
    }
}

/// Layered elevation: broad ambient drop, directional mid drop, tight contact
/// shadow and a thin accent bloom while live or resizing.
pub(crate) fn pip_shadow(live: bool, resizing: bool, accent: Hsla) -> Vec<BoxShadow> {
    let light = is_light();
    let mut layers = vec![
        BoxShadow::new(px(0.), px(28.), black(if light { 0.16 } else { 0.42 }))
            .blur_radius(px(56.))
            .spread_radius(px(-16.)),
        BoxShadow::new(px(0.), px(10.), black(if light { 0.10 } else { 0.26 }))
            .blur_radius(px(24.))
            .spread_radius(px(-8.)),
        BoxShadow::new(px(0.), px(2.), black(if light { 0.06 } else { 0.20 })).blur_radius(px(5.)),
    ];
    if resizing {
        layers.push(
            BoxShadow::new(
                px(0.),
                px(0.),
                accent.opacity(if light { 0.26 } else { 0.38 }),
            )
            .blur_radius(px(2.))
            .spread_radius(px(0.5)),
        );
    } else if live {
        layers.push(
            BoxShadow::new(
                px(0.),
                px(0.),
                accent.opacity(if light { 0.09 } else { 0.15 }),
            )
            .blur_radius(px(22.))
            .spread_radius(px(-4.)),
        );
    }
    layers
}

/// Inset hairline highlight along the top inner rim of the glass.
pub(crate) fn pip_inner_highlight() -> Vec<BoxShadow> {
    vec![
        BoxShadow::new(px(0.), px(1.), white(if is_light() { 0.85 } else { 0.16 }))
            .blur_radius(px(0.5))
            .inset(),
    ]
}

fn pip_glass(accent: Hsla, live: bool) -> AnyElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let light = is_light();
            let fill = pip_glass_fill();
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            let quad = if light {
                gpui::fill(bounds, fill)
            } else {
                gpui::fill(bounds, fill)
                    .border_color(gpui::backdrop_blur_marker(PIP_BLUR * window.scale_factor()))
            };
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            let quad = gpui::fill(bounds, fill);
            window.paint_quad(quad.corner_radii(gpui::Corners::all(px(PIP_RADIUS))));
            if live {
                // A shallow accent sheen across the top of the sheet, the same
                // restrained move as the focused composer's rim.
                let sheen_height = (f32::from(bounds.size.height) * 0.45).min(88.);
                window.paint_quad(
                    gpui::fill(
                        gpui::Bounds::new(
                            bounds.origin,
                            gpui::size(bounds.size.width, px(sheen_height)),
                        ),
                        gpui::linear_gradient(
                            180.,
                            gpui::linear_color_stop(
                                accent.opacity(if light { 0.045 } else { 0.09 }),
                                0.,
                            ),
                            gpui::linear_color_stop(accent.opacity(0.), 1.),
                        ),
                    )
                    .corner_radii(gpui::Corners {
                        top_left: px(PIP_RADIUS),
                        top_right: px(PIP_RADIUS),
                        bottom_left: px(0.),
                        bottom_right: px(0.),
                    }),
                );
            }
        },
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

/// Card frame shared by both floating previews. Callers attach their own
/// stable id, role, key context and focus handle.
pub(crate) fn pip_shell(
    accent: Hsla,
    live: bool,
    resizing: bool,
    header: AnyElement,
    body: AnyElement,
) -> Div {
    div()
        .relative()
        .size_full()
        .rounded(px(PIP_RADIUS))
        .overflow_hidden()
        .text_color(content(0.96))
        .shadow(pip_shadow(live, resizing, accent))
        .flex()
        .flex_col()
        .child(pip_glass(accent, live))
        .child(header)
        .child(body)
        .child(
            // Border and inset highlight live above the content so the glass
            // sheen, header and live frame never paint over the rim.
            div()
                .absolute()
                .inset_0()
                .rounded(px(PIP_RADIUS))
                .border_1()
                .border_color(pip_border(live, resizing, accent))
                .shadow(pip_inner_highlight()),
        )
}

/// Configuration for the shared header bar.
pub(crate) struct PipHeaderSpec {
    pub id: &'static str,
    pub debug: &'static str,
    pub aria_label: &'static str,
    pub icon_path: &'static str,
    pub accent: Hsla,
    pub live: bool,
}

/// Identity text for the header: title and a useful secondary line.
pub(crate) struct PipHeaderModel {
    pub title: String,
    pub subtitle: String,
    pub loading: bool,
    pub dragging: bool,
}

/// Draggable header bar: icon chip, two-line title, status pill and trailing
/// ghost actions. Clicks on the header never reach the chat or take keyboard
/// focus; the pressed state switches the cursor to grabbing and dims the row.
pub(crate) fn pip_header(
    spec: PipHeaderSpec,
    model: PipHeaderModel,
    status_chip: AnyElement,
    actions: Vec<AnyElement>,
    on_move: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let PipHeaderSpec {
        id,
        debug,
        aria_label,
        icon_path,
        accent,
        live,
    } = spec;
    let light = is_light();
    let glyph_tone = if live {
        accent_text()
    } else {
        content(if light { 0.72 } else { 0.78 })
    };
    let chip_bg = if live {
        accent.opacity(if light { 0.10 } else { 0.16 })
    } else {
        content(0.06)
    };
    let chip_border = if live {
        accent.opacity(if light { 0.22 } else { 0.30 })
    } else {
        content(0.09)
    };
    let glyph: AnyElement = if model.loading {
        pip_spinner("pip-header-spinner", "loader-03", 15., glyph_tone)
    } else {
        gpui::svg()
            .path(icon_path)
            .size(px(15.))
            .text_color(glyph_tone)
            .flex_shrink_0()
            .into_any_element()
    };
    div()
        .id(id)
        .debug_selector(move || debug.into())
        .role(Role::Toolbar)
        .aria_label(aria_label)
        .h(px(PIP_HEADER_HEIGHT))
        .flex_shrink_0()
        .w_full()
        .pl(px(10.))
        .pr(px(6.))
        .flex()
        .items_center()
        .gap(px(8.))
        .bg(pip_header_fill())
        .border_b_1()
        .border_color(content(0.07))
        .cursor(CursorStyle::OpenHand)
        .when(model.dragging, |d| {
            d.cursor(CursorStyle::ClosedHand).opacity(0.88)
        })
        .active(|s| s.cursor(CursorStyle::ClosedHand))
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            cx.stop_propagation();
            on_move(event, window, cx);
        })
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .size(px(28.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(9.))
                .border_1()
                .border_color(chip_border)
                .bg(chip_bg)
                .child(glyph),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(1.))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.))
                        .line_height(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(content(0.96))
                        .child(model.title),
                )
                .when(!model.subtitle.is_empty(), |d| {
                    d.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(10.5))
                            .line_height(px(13.))
                            .text_color(content(if light { 0.68 } else { 0.66 }))
                            .child(model.subtitle),
                    )
                }),
        )
        .child(status_chip)
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(2.))
                .children(actions),
        )
        .into_any_element()
}

/// A compact status pill with a breathing dot: the one semantic indicator of
/// the card (`LIVE`, `WORKING`, `PAUSED`, `IDLE`, `LOADING`, `READY`, `ERROR`).
pub(crate) fn pip_status_chip(
    dot_id: &'static str,
    debug: &'static str,
    state: State,
    label: &'static str,
    reduced: bool,
) -> AnyElement {
    let tone = state.tone();
    let light = is_light();
    div()
        .id(debug)
        .debug_selector(move || debug.into())
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(5.))
        .h(px(20.))
        .px(px(7.))
        .rounded_full()
        .border_1()
        .border_color(tone.opacity(if light { 0.22 } else { 0.34 }))
        .bg(pip_chip_fill(tone))
        .text_size(px(10.))
        .line_height(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(tone)
        .child(status::dot(dot_id, state, reduced, 5.))
        .child(label)
        .into_any_element()
}

/// Everything the shared footer bar needs beyond its quick actions.
pub(crate) struct PipFooterSpec {
    pub id: &'static str,
    pub dot_id: &'static str,
    pub state: State,
    pub label: &'static str,
    /// Whether the status dot breathes (live, working or loading only).
    pub pulse: bool,
    pub reduced: bool,
    pub text: String,
    /// Monospaced text for URLs; prose keeps the UI face.
    pub bot: bool,
}

/// Footer overlay pinned to the bottom of the screen frame: translucent bar,
/// semantic dot + label, separator, truncated text and real quick actions.
pub(crate) fn pip_footer(spec: PipFooterSpec, actions: Vec<AnyElement>) -> AnyElement {
    let PipFooterSpec {
        id,
        dot_id,
        state,
        label,
        pulse,
        reduced,
        text,
        bot,
    } = spec;
    div()
        .id(id)
        .debug_selector(move || id.into())
        .absolute()
        .bottom(px(PIP_SCREEN_INSET + 2.))
        .left(px(PIP_SCREEN_INSET + 4.))
        .right(px(PIP_SCREEN_INSET + 26.))
        .h(px(PIP_FOOTER_HEIGHT))
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(px(8.))
        .border_1()
        .border_color(content(0.11))
        .bg(pip_footer_fill())
        .text_size(px(10.5))
        .line_height(px(14.))
        .child(status::pulse_dot(
            dot_id,
            state.indicator(),
            pulse && state.is_active(),
            reduced,
            5.,
        ))
        .child(
            div()
                .flex_shrink_0()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(state.tone())
                .child(label),
        )
        .child(
            div()
                .w(px(1.))
                .h(px(10.))
                .flex_shrink_0()
                .rounded_full()
                .bg(content(0.24)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(content(0.94))
                .when(bot, |d| {
                    d.font_family(crate::fonts::mono()).text_size(px(10.))
                })
                .child(text),
        )
        .children(actions)
        .into_any_element()
}

/// Rounded inner screen frame around the live image or placeholder, plus soft
/// top and bottom scrims that keep the chrome legible over any frame content.
pub(crate) fn pip_screen(body: AnyElement) -> Div {
    div()
        .absolute()
        .inset(px(PIP_SCREEN_INSET))
        .rounded(px(PIP_SCREEN_RADIUS))
        .overflow_hidden()
        .border_1()
        .border_color(content(0.11))
        .bg(background_base())
        .child(body)
        .child(pip_screen_scrims())
}

fn pip_screen_scrims() -> Div {
    let clear = pip_scrim(0.);
    let top = pip_scrim(0.32);
    let bottom = pip_scrim(PIP_SCRIM_ALPHA);
    div()
        .absolute()
        .inset_0()
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(26.))
                .bg(gpui::linear_gradient(
                    180.,
                    gpui::linear_color_stop(top, 0.),
                    gpui::linear_color_stop(clear, 1.),
                )),
        )
        .child(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .h(px(PIP_SCRIM_HEIGHT))
                .bg(gpui::linear_gradient(
                    180.,
                    gpui::linear_color_stop(clear, 0.),
                    gpui::linear_color_stop(bottom, 1.),
                )),
        )
}

/// First-frame reveal: fades a freshly mounted image in once. The element id
/// keeps the state mounted while frames stream, so later frames never replay
/// it, and GPUI renders the end state under reduced motion.
pub(crate) fn pip_frame_reveal<E: IntoElement + 'static>(id: &'static str, frame: E) -> AnyElement {
    use gpui::AnimationExt;
    div()
        .size_full()
        .child(frame)
        .with_animation(
            id,
            gpui::Animation::new(PIP_FRAME_FADE).with_easing(|t| 1. - (1. - t).powi(3)),
            |el, t| el.opacity(t),
        )
        .into_any_element()
}

/// Corner resize grip. Pointer events are captured here so dragging never
/// selects chat text or focuses an input. A fine corner chevron stays quiet
/// until hovered and brightens while the pointer holds the grip; the card's
/// rim lights up in the accent tone while the resize gesture is active.
pub(crate) fn pip_resize_grip(
    id: &'static str,
    debug: &'static str,
    on_resize: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .debug_selector(move || debug.into())
        .role(Role::Button)
        .aria_label("Resize floating preview")
        .group("pip-resize")
        .absolute()
        .bottom(px(0.))
        .right(px(0.))
        .size(px(26.))
        .cursor(CursorStyle::ResizeUpRightDownLeft)
        .flex()
        .items_end()
        .justify_end()
        .hover(|s| s.bg(content(0.06)))
        .active(|s| s.bg(content(0.12)))
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            cx.stop_propagation();
            on_resize(event, window, cx);
        })
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(
            // `chevrons-up-down` turned onto the down-right diagonal reads as
            // a resize affordance without adding another asset.
            gpui::svg()
                .path("chevrons-up-down")
                .size(px(13.))
                .mr(px(4.))
                .mb(px(4.))
                .flex_shrink_0()
                .text_color(content(0.36))
                .group_hover("pip-resize", |s| s.text_color(content(0.92)))
                .with_transformation(gpui::Transformation::rotate(percentage(0.875))),
        )
        .into_any_element()
}

/// Glyph shown inside a placeholder's ring: either a working spinner or a
/// static icon tinted with the state's tone.
pub(crate) enum PipGlyph {
    Spinner { id: &'static str, tone: Hsla },
    Icon { path: &'static str, tone: Hsla },
}

/// Centered placeholder for empty, loading and error states. All states share
/// this single structure so swapping them never shifts the card's layout.
pub(crate) fn pip_placeholder(
    glyph: PipGlyph,
    title: &str,
    hint: &str,
    actions: Vec<AnyElement>,
) -> AnyElement {
    let light = is_light();
    let (tone, glyph_element): (Hsla, AnyElement) = match glyph {
        PipGlyph::Spinner { id, tone } => (tone, pip_spinner(id, "loader-03", 17., tone)),
        PipGlyph::Icon { path, tone } => (
            tone,
            gpui::svg()
                .path(path)
                .size(px(17.))
                .text_color(tone)
                .flex_shrink_0()
                .into_any_element(),
        ),
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .px(px(22.))
        // Keeps the stack clear of the translucent footer bar, even after
        // the card is resized toward its minimum height.
        .pb(px(30.))
        .text_align(gpui::TextAlign::Center)
        .child(
            div()
                .size(px(36.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_1()
                .border_color(tone.opacity(if light { 0.20 } else { 0.30 }))
                .bg(tone.opacity(if light { 0.07 } else { 0.11 }))
                .child(glyph_element),
        )
        .child(
            div()
                .text_size(px(12.))
                .line_height(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(content(0.94))
                .child(title.to_owned()),
        )
        .when(!hint.is_empty(), |d| {
            d.child(
                div()
                    .max_w(px(280.))
                    .line_clamp(2)
                    .text_size(px(10.5))
                    .line_height(px(14.))
                    .text_color(content(0.64))
                    .child(hint.to_owned()),
            )
        })
        .when(!actions.is_empty(), |d| {
            d.child(
                div()
                    .mt(px(1.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .children(actions),
            )
        })
        .into_any_element()
}

/// A real action inside a placeholder (Retry, Open in sidebar, Open settings).
pub(crate) fn pip_placeholder_action(
    id: &'static str,
    label: &'static str,
    path: Option<&'static str>,
    primary: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let light = is_light();
    let (bg, ink) = if primary {
        primary_action(true)
    } else {
        (
            content(if light { 0.06 } else { 0.09 }),
            content(if light { 0.86 } else { 0.92 }),
        )
    };
    let border = if primary {
        ink.opacity(0.10)
    } else {
        content(0.14)
    };
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(Role::Button)
        .aria_label(label)
        .tab_index(0)
        .h(px(26.))
        .px(px(10.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(5.))
        .rounded(px(8.))
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(ink)
        .text_size(px(11.))
        .line_height(px(14.))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .hover(move |s| {
            if primary {
                s.opacity(0.90)
            } else {
                s.bg(content(if light { 0.11 } else { 0.14 }))
                    .text_color(content(1.))
            }
        })
        .active(move |s| {
            if primary {
                s.opacity(0.80)
            } else {
                s.bg(content(if light { 0.15 } else { 0.18 }))
            }
        })
        .focus(crate::primitives::focus_ring)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            on_click(event, window, cx);
        })
        .when_some(path, |d, path| {
            d.child(
                gpui::svg()
                    .path(path)
                    .size(px(13.))
                    .text_color(ink)
                    .flex_shrink_0(),
            )
        })
        .child(label)
}

struct PipTooltip(String);

impl Render for PipTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(pane_fill())
            .border_1()
            .border_color(content(0.15))
            .text_size(px(11.5))
            .line_height(px(16.))
            .text_color(content(1.))
            .child(self.0.clone())
    }
}

fn pip_tooltip(text: &'static str) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.to_owned();
    move |_, cx| cx.new(|_| PipTooltip(text.clone())).into()
}

fn pip_ghost_button(
    id: &'static str,
    label: &'static str,
    path: &'static str,
    size: f32,
    icon_side: f32,
    radius: f32,
) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(Role::Button)
        .aria_label(label)
        .tab_index(0)
        .group("pip-action")
        .size(px(size))
        .flex_shrink_0()
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(radius))
        .focus(crate::primitives::focus_ring)
        .hover(|s| s.bg(content(0.10)))
        .active(|s| s.bg(content(0.16)))
        .tooltip(pip_tooltip(label))
        .child(
            gpui::svg()
                .path(path)
                .size(px(icon_side))
                .text_color(content(0.72))
                .flex_shrink_0()
                .group_hover("pip-action", |s| s.text_color(content(1.))),
        )
}

/// Ghost header action: 28px hit area, hover wash, visible focus ring and a
/// tooltip matching the aria label.
pub(crate) fn pip_icon_button(
    id: &'static str,
    label: &'static str,
    path: &'static str,
) -> Stateful<Div> {
    pip_ghost_button(id, label, path, 28., 15., 8.)
}

/// Smaller ghost action for the footer bar (open in sidebar/settings).
pub(crate) fn pip_footer_button(
    id: &'static str,
    label: &'static str,
    path: &'static str,
) -> Stateful<Div> {
    pip_ghost_button(id, label, path, 22., 13., 6.)
}

/// A rotating accent glyph on the shared pulse clock (holds still under
/// reduced motion).
pub(crate) fn pip_spinner(
    id: impl Into<ElementId>,
    path: &'static str,
    side: f32,
    color: Hsla,
) -> AnyElement {
    crate::pulse::looping(
        id,
        Duration::from_secs(1),
        crate::pulse::Rate::Smooth,
        move |delta| {
            gpui::svg()
                .path(path)
                .size(px(side))
                .text_color(color)
                .flex_shrink_0()
                .with_transformation(gpui::Transformation::rotate(percentage(delta)))
        },
    )
    .into_any_element()
}

/// Drop the pressed drag/resize feedback when the pointer is released. The
/// zero-size canvas registers a window-wide capture listener for as long as
/// the gesture is active, matching how the shell finishes the gesture.
pub(crate) fn pip_gesture_end<T: 'static>(
    cx: &Context<T>,
    on_end: impl Fn(&mut T, &mut Context<T>) + 'static,
) -> AnyElement {
    let view = cx.entity().downgrade();
    let on_end = Rc::new(on_end);
    canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            let view = view.clone();
            let on_end = on_end.clone();
            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                    let _ = view.update(cx, |this, cx| on_end(this, cx));
                }
            });
        },
    )
    .absolute()
    .size_0()
    .into_any_element()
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

#[cfg(test)]
mod tests {
    use super::*;

    fn rgba(color: Hsla) -> gpui::Rgba {
        color.to_rgb()
    }

    /// Composite `top` (straight alpha) over an opaque `bottom`.
    fn over(top: Hsla, bottom: gpui::Rgba) -> gpui::Rgba {
        let fg = rgba(top);
        let a = fg.a.clamp(0., 1.);
        gpui::Rgba {
            r: fg.r * a + bottom.r * (1. - a),
            g: fg.g * a + bottom.g * (1. - a),
            b: fg.b * a + bottom.b * (1. - a),
            a: 1.,
        }
    }

    fn luminance(color: gpui::Rgba) -> f32 {
        let linear = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
    }

    fn contrast(a: gpui::Rgba, b: gpui::Rgba) -> f32 {
        let (la, lb) = (luminance(a), luminance(b));
        let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    fn configure_theme(theme: &str) {
        let preferences = crate::settings::Preferences {
            theme: theme.into(),
            ..Default::default()
        };
        crate::theme::configure(&preferences, false);
    }

    fn opaque(value: u8) -> gpui::Rgba {
        gpui::Rgba {
            r: f32::from(value) / 255.,
            g: f32::from(value) / 255.,
            b: f32::from(value) / 255.,
            a: 1.,
        }
    }

    #[test]
    fn card_chrome_keeps_premium_geometry() {
        assert!((18.0..=20.0).contains(&PIP_RADIUS));
        assert!((36.0..=40.0).contains(&PIP_HEADER_HEIGHT));
        assert!((20.0..=28.0).contains(&PIP_FOOTER_HEIGHT));
        assert!((PIP_FOOTER_HEIGHT + 1.0..=80.0).contains(&PIP_SCRIM_HEIGHT));
        assert_eq!(truncate_pip("  hello   world  ", 20), "hello world");
        assert_eq!(truncate_pip("abcdefghij", 5), "abcd…");
    }

    #[test]
    fn glass_chrome_clears_wcag_aa_in_dark_and_light_over_worst_case_backdrops() {
        let _restore = crate::theme::configure_for_test();
        for theme in ["dark", "light"] {
            configure_theme(theme);
            let light = is_light();
            assert_eq!(light, theme == "light");

            // The chat behind the card can be as bright (dark theme) or as
            // dark (light theme) as any transcript pixel; test both extremes.
            for backdrop in [opaque(0xff), opaque(0x00)] {
                let glass = over(pip_glass_fill(), backdrop);
                let header = over(pip_header_fill(), glass);
                for (what, ink) in [
                    ("title", content(0.96)),
                    ("subtitle", content(if light { 0.68 } else { 0.66 })),
                ] {
                    let ratio = contrast(over(ink, header), header);
                    assert!(
                        ratio >= 4.5,
                        "{theme} header {what} contrast {ratio:.2} is below AA"
                    );
                }
                for (state, label) in [
                    (State::Running, "LIVE"),
                    (State::Waiting, "PAUSED"),
                    (State::Failed, "ERROR"),
                    (State::Idle, "IDLE"),
                ] {
                    let tone = state.tone();
                    let chip = over(pip_chip_fill(tone), header);
                    let ratio = contrast(over(tone, chip), chip);
                    assert!(
                        ratio >= 4.5,
                        "{theme} {label} pill contrast {ratio:.2} is below AA"
                    );
                }
            }

            // The placeholder sits on the opaque screen surface.
            let screen = rgba(background_base());
            for (what, ink) in [
                ("placeholder title", content(0.94)),
                ("placeholder hint", content(0.64)),
            ] {
                let ratio = contrast(over(ink, screen), screen);
                assert!(
                    ratio >= 4.5,
                    "{theme} {what} contrast {ratio:.2} is below AA"
                );
            }

            // Footer bar over the worst-case live frame pixel (white page in
            // dark, black desktop in light), with the bottom scrim at its
            // weakest point under the top of the footer bar.
            let frame = if light { opaque(0x00) } else { opaque(0xff) };
            let above_screen_bottom = 2. + PIP_FOOTER_HEIGHT;
            let scrim_alpha =
                PIP_SCRIM_ALPHA * (1. - above_screen_bottom / PIP_SCRIM_HEIGHT).max(0.);
            let scrimmed = over(pip_scrim(scrim_alpha), frame);
            let bar = over(pip_footer_fill(), scrimmed);
            for (what, ink) in [
                ("footer text", content(0.94)),
                ("footer live label", State::Running.tone()),
                ("footer paused label", State::Waiting.tone()),
                ("footer error label", State::Failed.tone()),
                ("footer idle label", State::Idle.tone()),
            ] {
                let ratio = contrast(over(ink, bar), bar);
                assert!(
                    ratio >= 4.5,
                    "{theme} {what} contrast {ratio:.2} is below AA"
                );
            }
        }
    }
}
