//! Shared visual system for every Bot↔user interaction surface: `ask_user`
//! questions, Vault credential requests, provider approvals/questions,
//! Needs-you items, plan cards and background-job cards.
//!
//! One glow, one material, one header rhythm, one button hierarchy. Surfaces
//! stay monochrome on the default theme (the accent resolves to the theme ink)
//! and pick up the user's accent in color palettes, mirroring the composer.
//! Every animation is optional: callers pass `reduced` from `cx.reduce_motion()`
//! and paint the resting frame instead.
use crate::{
    primitives::keycap,
    theme::*,
    tokens::{control, motion, radius},
};
use gpui::{
    AnyElement, BoxShadow, Div, ElementId, FontWeight, Hsla, IntoElement, Role, SharedString,
    Stateful, div, prelude::*, px,
};
use std::time::Duration;

/// Corner radius shared by interaction cards, matching the composer glass.
pub(crate) const CARD_RADIUS: f32 = radius::CARD + 2.;
/// Entrance duration for a freshly shown interaction card.
pub(crate) const ENTER: Duration = motion::OVERLAY;

/// The inverse ink that reads on `content(0.9)` / accent fills.
pub(crate) fn inverse_ink() -> Hsla {
    let mut ink = shell_fill();
    ink.a = 1.;
    ink
}

/// Standard ease-out used across the interaction system.
pub(crate) fn ease_out(t: f32) -> f32 {
    1. - (1. - t).powi(3)
}

/// The shared glass material behind every card: the composer's frosted fill in
/// dark themes, an opaque raised surface in light themes, with the same
/// backdrop blur marker on macOS/Windows.
pub(crate) fn card_surface(radius_px: f32) -> AnyElement {
    let fill = composer_fill();
    let blur = composer_blur();
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .child(
            gpui::canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let surface = gpui::fill(bounds, fill).corner_radii(px(radius_px - 1.));
                    #[cfg(any(target_os = "macos", target_os = "windows"))]
                    let surface = if blur > 0. {
                        surface
                            .border_color(gpui::backdrop_blur_marker(blur * window.scale_factor()))
                    } else {
                        surface
                    };
                    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                    let _ = blur;
                    if !is_light() {
                        // A deeper ink base keeps the frosted wash legible over the
                        // luminous atmosphere, as the composer does.
                        window.paint_quad(
                            gpui::fill(bounds, black(0.2)).corner_radii(px(radius_px - 1.)),
                        );
                    }
                    window.paint_quad(surface);
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .into_any_element()
}

pub(crate) fn accent_glow(radius_px: f32, strength: f32) -> AnyElement {
    let accent = picked_accent();
    let top = accent.opacity(if is_light() {
        0.05 * strength
    } else {
        0.1 * strength
    });
    let bottom = accent.opacity(0.);
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .rounded(px(radius_px - 1.))
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(96.))
                .bg(gpui::linear_gradient(
                    180.,
                    gpui::linear_color_stop(top, 0.),
                    gpui::linear_color_stop(bottom, 1.),
                )),
        )
        .into_any_element()
}

/// The shared interaction card shell. Callers position it (width/margins) and
/// supply the inner column; the shell owns the material, border, shadow and
/// focus ring colour.
pub(crate) fn card_shell(id: impl Into<ElementId>, focused: bool) -> Stateful<Div> {
    let shadow_alpha = if is_light() { 0.13 } else { 0.34 };
    div()
        .id(id)
        .relative()
        .w_full()
        .min_w_0()
        .rounded(px(CARD_RADIUS))
        .border_1()
        .border_color(if focused {
            composer_border(true)
        } else {
            content(if is_light() { 0.1 } else { 0.12 })
        })
        .shadow(vec![BoxShadow {
            color: gpui::hsla(0., 0., 0., shadow_alpha),
            offset: gpui::point(px(0.), px(14.)),
            blur_radius: px(38.),
            spread_radius: px(-12.),
            inset: false,
        }])
        .occlude()
        .child(card_surface(CARD_RADIUS))
        .child(accent_glow(CARD_RADIUS, 1.))
}

/// An icon tile in the header: 30px rounded square, hairline edge and subtle
/// inner highlight. `tone` tints the glyph only; the tile stays quiet.
pub(crate) fn icon_tile(glyph: &'static str, tone: Hsla, side: f32) -> Div {
    div()
        .size(px(side))
        .flex_shrink_0()
        .rounded(px(side * 0.3))
        .border_1()
        .border_color(content(0.1))
        .bg(content(0.055))
        .flex()
        .items_center()
        .justify_center()
        .child(icon(glyph, side * 0.5).text_color(tone))
}

/// A small pill used for metadata, kind labels and queue counters.
pub(crate) fn pill(label: impl Into<SharedString>, tone: Hsla) -> Div {
    div()
        .flex_shrink_0()
        .h(px(20.))
        .px(px(7.))
        .rounded_full()
        .border_1()
        .border_color(tone.opacity(0.22))
        .bg(tone.opacity(0.09))
        .flex()
        .items_center()
        .text_size(px(10.5))
        .line_height(px(14.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(tone)
        .child(label.into())
}

/// Header row shared by every interaction card: tone tile, overline label,
/// title and optional subtitle on the left; right-side metadata on the right.
pub(crate) struct Header {
    pub overline: Option<SharedString>,
    pub title: SharedString,
    pub subtitle: Option<SharedString>,
    pub glyph: &'static str,
    pub glyph_tone: Hsla,
    pub right: Option<AnyElement>,
}

pub(crate) fn header(parts: Header, compact: bool) -> Div {
    let pad = if compact { 12. } else { 16. };
    let mut title_block = div().min_w_0().flex_1().flex().flex_col().gap(px(3.));
    if let Some(overline) = parts.overline {
        title_block = title_block.child(
            div()
                .text_size(px(10.5))
                .line_height(px(14.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(content(0.5))
                .child(overline),
        );
    }
    title_block = title_block.child(
        div()
            .text_size(px(if compact { 14. } else { 15. }))
            .line_height(px(20.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(content(0.98))
            .child(parts.title),
    );
    if let Some(subtitle) = parts.subtitle {
        title_block = title_block.child(
            div()
                .text_size(px(12.))
                .line_height(px(17.))
                .text_color(content(0.56))
                .line_clamp(2)
                .child(subtitle),
        );
    }
    div()
        .flex()
        .items_start()
        .gap(px(11.))
        .px(px(pad))
        .pt(px(pad))
        .pb(px(10.))
        .child(icon_tile(parts.glyph, parts.glyph_tone, 32.))
        .child(title_block)
        .when_some(parts.right, |d, right| d.child(right))
}

/// Focusable button roles: primary (accent/ink fill), secondary (hairline
/// wash) and destructive (quiet until hovered, red hover wash).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ButtonKind {
    Primary,
    Secondary,
    Destructive,
    Quiet,
}

/// Shared interaction button. Keeps the design-system height and radius; the
/// caller wires click/keyboard handlers.
pub(crate) fn button(
    id: &'static str,
    label: impl Into<SharedString>,
    kind: ButtonKind,
    disabled: bool,
) -> Stateful<Div> {
    let label = label.into();
    let (fill, ink) = primary_action(!disabled);
    let base = div()
        .id(id)
        .debug_selector(move || id.into())
        .role(Role::Button)
        .aria_label(label.clone())
        .flex_shrink_0()
        .h(px(control::SM + 2.))
        .px(px(12.))
        .rounded(px(8.))
        .border_1()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .text_size(px(12.))
        .line_height(px(16.))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(label);
    let base = match kind {
        ButtonKind::Primary => base
            .bg(fill)
            .text_color(ink)
            .border_color(gpui::transparent_black())
            .when(!disabled, |d| d.hover(move |s| s.bg(fill.opacity(0.86)))),
        ButtonKind::Secondary => base
            .bg(content(0.055))
            .text_color(content(0.86))
            .border_color(content(0.12))
            .when(!disabled, |d| {
                d.hover(|s| s.bg(content(0.1)).text_color(content(1.)))
            }),
        ButtonKind::Destructive => base
            .bg(gpui::transparent_black())
            .text_color(content(0.72))
            .border_color(content(0.1))
            .when(!disabled, |d| {
                d.hover(|s| s.bg(status_fail().opacity(0.12)).text_color(status_fail()))
            }),
        ButtonKind::Quiet => base
            .bg(gpui::transparent_black())
            .text_color(content(0.65))
            .border_color(gpui::transparent_black())
            .when(!disabled, |d| {
                d.hover(|s| s.bg(content(0.07)).text_color(content(1.)))
            }),
    };
    if disabled {
        base.opacity(0.42)
    } else {
        base.cursor_pointer()
            .tab_index(0)
            .focus(crate::primitives::focus_ring)
    }
}

/// Footer row: an optional quiet hint on the left, actions on the right.
pub(crate) fn footer(hint: Option<AnyElement>, actions: Vec<AnyElement>, pad: f32) -> Div {
    div()
        .px(px(pad))
        .pb(px(if pad <= 12. { 10. } else { 14. }))
        .pt(px(10.))
        .mt(px(2.))
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(8.))
        .when_some(hint, |d, hint| {
            d.child(div().flex_1().min_w(px(120.)).child(hint))
        })
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(8.))
                .children(actions),
        )
}

/// Inline error line in the shared tone.
pub(crate) fn error_line(
    id: &'static str,
    message: impl Into<SharedString>,
) -> gpui::Stateful<Div> {
    let message = message.into();
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(Role::Alert)
        .flex()
        .items_start()
        .gap(px(6.))
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(status_fail())
        .child(icon("alert-circle", 13.).flex_shrink_0().mt(px(1.5)))
        .child(div().min_w_0().flex_1().child(message))
}

/// The keycap hint placed inside primary decisions (A / S / D / Enter…).
pub(crate) fn hint_keycap(label: impl Into<String>, filled: bool) -> AnyElement {
    keycap(div().child(label.into()), filled)
}

/// Selectable option row shared by ask_user, provider questions, Needs you
/// choices and Vault entries. `selected` drives fill and edge; `highlighted`
/// is the keyboard cursor; `multiple` draws a checkbox instead of a radio.
pub(crate) struct OptionRow {
    pub id: ElementId,
    pub debug: Option<SharedString>,
    pub label: SharedString,
    pub description: Option<SharedString>,
    pub keycap: Option<String>,
    pub selected: bool,
    pub highlighted: bool,
    pub multiple: bool,
    pub disabled: bool,
    pub aria: Role,
}

pub(crate) fn option_row(row: OptionRow) -> Stateful<Div> {
    let mut el = div()
        .id(row.id)
        .when_some(row.debug, |d, debug| {
            d.debug_selector(move || debug.to_string())
        })
        .role(row.aria)
        .aria_label(row.label.clone())
        .aria_selected(row.selected)
        .group("interaction-option-row")
        .flex()
        .items_start()
        .gap(px(10.))
        .px(px(10.))
        .py(px(9.))
        .rounded(px(10.))
        .border_1()
        .border_color(if row.selected {
            content(0.24)
        } else if row.highlighted {
            content(0.16)
        } else {
            content(0.07)
        })
        .bg(content(if row.selected {
            0.085
        } else if row.highlighted {
            0.055
        } else {
            0.022
        }))
        .when(!row.disabled, |d| {
            d.cursor_pointer()
                .hover(|s| s.bg(content(0.065)).border_color(content(0.18)))
        })
        .child(if let Some(key) = row.keycap {
            keycap(
                if row.selected && row.multiple {
                    icon("check", 12.)
                        .text_color(inverse_ink())
                        .into_any_element()
                } else {
                    div().child(key).into_any_element()
                },
                row.selected,
            )
        } else {
            let dot = div()
                .size(px(16.))
                .mt(px(2.))
                .flex_shrink_0()
                .rounded(if row.multiple { px(5.) } else { px(16.) })
                .border_1()
                .border_color(content(if row.selected { 0.7 } else { 0.26 }))
                .bg(content(if row.selected { 0.9 } else { 0.0 }))
                .flex()
                .items_center()
                .justify_center();
            let dot = if row.selected {
                dot.child(icon("check", 11.).text_color(inverse_ink()).flex_shrink_0())
            } else {
                dot
            };
            dot.into_any_element()
        });
    el = el.child(
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .text_size(px(13.))
                    .line_height(px(18.))
                    .font_weight(if row.selected {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(content(if row.selected { 1. } else { 0.88 }))
                    .child(row.label),
            )
            .when_some(row.description, |d, description| {
                d.child(
                    div()
                        .text_size(px(11.5))
                        .line_height(px(16.))
                        .text_color(content(0.52))
                        .child(description),
                )
            }),
    );
    // A selected radio keeps a quiet trailing check, never a loud accent.
    if row.selected && !row.multiple {
        el = el.child(
            icon("check", 13.)
                .flex_shrink_0()
                .mt(px(2.))
                .text_color(content(0.7)),
        );
    }
    el
}

/// A compact inline progress ring (12px) animated on the shared clock unless
/// reduced motion is requested.
pub(crate) fn spinner(id: impl Into<ElementId>, reduced: bool) -> AnyElement {
    if reduced {
        return div()
            .child(crate::status::state_icon(
                crate::status::State::Running,
                13.,
            ))
            .into_any_element();
    }
    div()
        .size(px(14.))
        .flex()
        .items_center()
        .justify_center()
        .child(crate::session_mark::spinner(id, crate::pulse::Rate::Half))
        .into_any_element()
}

/// Section label inside a card body.
pub(crate) fn section_label(label: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(11.))
        .line_height(px(15.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(content(0.5))
        .child(label.into())
}

/// Small helper text: security notes, key hints, masked-secret reminders.
pub(crate) fn helper_text(label: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(11.5))
        .line_height(px(16.))
        .text_color(content(0.5))
        .child(label.into())
}

/// The attention dot used in "waiting for you" chips: pulses while active,
/// holds under reduced motion.
pub(crate) fn attention_dot(
    id: impl Into<ElementId>,
    state: crate::status::State,
    reduced: bool,
) -> AnyElement {
    crate::status::dot(id, state, reduced, 5.)
}

/// Width-aware padding for narrow windows: compact cards drop from 16 to 12px.
pub(crate) fn compact_pad(narrow: bool) -> f32 {
    if narrow { 12. } else { 16. }
}

/// Whether a viewport width counts as narrow for interaction cards.
pub(crate) fn is_narrow(width: Option<gpui::Pixels>) -> bool {
    width.is_some_and(|w| w < px(440.))
}
