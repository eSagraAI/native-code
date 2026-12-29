//! Reusable UI primitives for the OpenBot/MausBot-grade surfaces (fase P0):
//! the MausBot-style option keycap, role chips, loading skeletons and the
//! plush "working" dots. All of them paint with theme ink (`theme.rs`) or a
//! caller-passed accent — the bot's own color, the single spark of color in
//! the monochrome chrome — and every loop holds still under reduced motion
//! through the shared clock in `pulse.rs`.

use crate::{
    pulse::{self, Rate},
    theme::{background_base, content, icon},
    tokens::{radius, space},
};
use gpui::{
    AnyElement, App, ClickEvent, Div, ElementId, FontWeight, Hsla, Pixels, Role, SharedString,
    Stateful, Window, div, prelude::*, px,
};
use std::{f32::consts::TAU, time::Duration};

/// The letter on an option's keycap: A, B, C… for option `index`.
pub(crate) fn option_keycap(index: usize) -> char {
    char::from_u32(u32::from(b'A') + index.min(25) as u32).unwrap_or('A')
}

/// Maps a key to its option index: letters A–Z (either case) pick by their
/// keycap, and the number keys 1–9 keep working as before.
pub(crate) fn option_index_for_key(key: &str) -> Option<usize> {
    let mut chars = key.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    match c {
        'a'..='z' => Some(c as usize - 'a' as usize),
        'A'..='Z' => Some(c as usize - 'A' as usize),
        '1'..='9' => Some(c as usize - '1' as usize),
        _ => None,
    }
}

/// A square keycap leading an option row: a hairline edge, a soft bottom
/// shadow like a physical key, and a semibold label. `filled` inverts it for
/// the selected option. The child is usually the option's letter, or a check
/// icon once a multiple choice is picked.
pub(crate) fn keycap(child: impl IntoElement, filled: bool) -> AnyElement {
    let ink = if filled {
        background_base()
    } else {
        content(0.7)
    };
    div()
        .size(px(22.))
        .flex_shrink_0()
        .rounded(px(radius::SM))
        .border_1()
        .border_color(content(if filled { 0. } else { 0.16 }))
        .bg(content(if filled { 0.9 } else { 0.05 }))
        .when(!filled, |d| {
            d.shadow(vec![
                gpui::BoxShadow::new(px(0.), px(1.), content(0.12)).blur_radius(px(0.)),
            ])
        })
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(ink)
        .child(child)
        .into_any_element()
}

/// A role chip: quiet muted text on a faint wash, pill-shaped.
pub(crate) fn chip(label: impl Into<SharedString>) -> AnyElement {
    div()
        .h(px(18.))
        .px(px(space::SM + 2.))
        .rounded_full()
        .bg(content(0.06))
        .flex()
        .items_center()
        .flex_shrink_0()
        .text_size(px(11.))
        .text_color(content(0.55))
        .child(label.into())
        .into_any_element()
}

/// A loading skeleton block: a quiet wash that breathes on the shared clock
/// and holds still under reduced motion.
pub(crate) fn skeleton(id: impl Into<ElementId>, width: f32, height: f32) -> pulse::Looping {
    pulse::looping(id, Duration::from_millis(1_600), Rate::Half, move |phase| {
        let alpha = 0.05 + 0.035 * (0.5 - 0.5 * (phase * TAU).cos());
        div()
            .w(px(width))
            .h(px(height))
            .rounded(px(radius::SM))
            .bg(content(alpha))
    })
}

/// The plush "working" dots' period, matching the reference streaming dots.
pub(crate) const DOT_PERIOD: Duration = Duration::from_millis(960);
/// How much of the period one dot's hop fills; the rest is rest.
const HOP_WINDOW: f32 = 0.42;
/// Each dot starts this much of a period after the previous one.
const HOP_STAGGER: f32 = 0.135;

/// Dot `index`'s hop height at `phase` (0..1 of [`DOT_PERIOD`]), as a
/// 0..1 fraction: one smooth hop per period, staggered between the three
/// dots. Phase 0 rests every dot, which is the reduced-motion frame.
pub(crate) fn dot_hop(phase: f32, index: usize) -> f32 {
    let local = (phase - index as f32 * HOP_STAGGER).rem_euclid(1.);
    if local < HOP_WINDOW {
        (std::f32::consts::PI * local / HOP_WINDOW).sin()
    } else {
        0.
    }
}

/// The "working" indicator: three plush dots hopping in sequence beside a
/// streaming reply, in the bot's own color. Under reduced motion the shared
/// clock holds phase 0, so the dots rest.
pub(crate) fn working_dots(
    id: impl Into<ElementId>,
    color: Hsla,
    dot: f32,
    gap: f32,
) -> pulse::Looping {
    pulse::looping(id, DOT_PERIOD, Rate::Smooth, move |phase| {
        div()
            .flex()
            .items_center()
            .gap(px(gap))
            .h(px(dot * 2.))
            .children((0..3).map(|index| {
                let hop = dot_hop(phase, index);
                div()
                    .size(px(dot))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(color)
                    .relative()
                    .bottom(px(hop * dot * 0.85))
                    .opacity(0.55 + 0.45 * hop)
            }))
    })
}

/// A visible, theme-aware keyboard focus ring. Works on dark and light themes
/// because `accent_color` resolves to the neutral ink of the active theme.
///
/// The shadow is inset on purpose: a drop shadow with `blur_radius(0)` is a
/// filled rounded rect painted behind the element, so on transparent rows
/// (the Settings nav, menu items…) the white ink showed through as a solid
/// block instead of a ring.
pub(crate) fn focus_ring(style: gpui::StyleRefinement) -> gpui::StyleRefinement {
    style
        .border_color(crate::theme::accent_color())
        .shadow(vec![focus_ring_shadow()])
}

/// The shadow that paints the focus ring. Inset so it only strokes the edge of
/// the element and never fills its (possibly transparent) interior.
pub(crate) fn focus_ring_shadow() -> gpui::BoxShadow {
    let ring = crate::theme::accent_color();
    gpui::BoxShadow::new(px(0.), px(0.), ring.opacity(0.9))
        .blur_radius(px(0.))
        .spread_radius(px(2.))
        .inset()
}

/// A focusable button used by empty states, onboarding and inline CTAs.
/// GPUI turns Enter/Space on a focused clickable element into a click, so
/// mouse and keyboard follow the same handler.
pub(crate) fn action_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    primary: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let label = label.into();
    let (bg, ink) = crate::theme::primary_action(true);
    let base = div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .tab_index(0)
        .focus(focus_ring)
        .h(px(30.))
        .px(px(12.))
        .flex_shrink_0()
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
        .cursor_pointer()
        .on_click(on_click)
        .child(label);
    if primary {
        base.bg(bg)
            .text_color(ink)
            .border_color(gpui::transparent_black())
            .hover(move |s| s.bg(bg.opacity(0.88)))
    } else {
        base.bg(content(0.05))
            .text_color(content(0.75))
            .border_color(content(0.1))
            .hover(|s| s.bg(content(0.09)).text_color(content(1.)))
    }
}

/// Shared empty-state panel used across sidebar, lists, search results and
/// app views. It stays strictly monochrome and centers an icon tile, a short
/// title, actionable copy and whatever real CTA buttons the caller supplies.
pub(crate) struct EmptyState {
    glyph: &'static str,
    title: SharedString,
    body: SharedString,
    compact: bool,
    actions: Vec<AnyElement>,
}

impl EmptyState {
    pub(crate) fn new(
        glyph: &'static str,
        title: impl Into<SharedString>,
        body: impl Into<SharedString>,
    ) -> Self {
        Self {
            glyph,
            title: title.into(),
            body: body.into(),
            compact: false,
            actions: Vec::new(),
        }
    }

    pub(crate) fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    pub(crate) fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }

    pub(crate) fn build(self) -> AnyElement {
        let compact = self.compact;
        let tile = if compact { 32. } else { 42. };
        let panel = div()
            .w_full()
            .max_w(px(if compact { 300. } else { 400. }))
            .mx_auto()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(if compact { 5. } else { 8. }))
            .px(px(if compact { 10. } else { 24. }))
            .py(px(if compact { 10. } else { 28. }))
            .text_align(gpui::TextAlign::Center)
            .child(
                div()
                    .size(px(tile))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(content(0.08))
                    .bg(content(0.04))
                    .child(icon(self.glyph, tile * 0.46).text_color(content(0.5))),
            )
            .child(
                div()
                    .text_size(px(if compact { 12. } else { 14. }))
                    .line_height(px(if compact { 16. } else { 19. }))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(content(0.85))
                    .child(self.title),
            )
            .child(
                div()
                    .max_w(px(if compact { 280. } else { 340. }))
                    .text_size(px(if compact { 11. } else { 12. }))
                    .line_height(px(if compact { 16. } else { 17. }))
                    .text_color(content(0.48))
                    .child(self.body),
            );
        let panel = if self.actions.is_empty() {
            panel
        } else {
            panel.child(
                div()
                    .mt(px(2.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .children(self.actions),
            )
        };
        panel.into_any_element()
    }
}

/// One equal-width row of a fixed-column grid built from flex children.
///
/// Taffy's CSS grid re-measures every child subtree several times per layout
/// pass; equal-width flex rows with an empty slot for each missing trailing
/// cell look the same, align with the rows above and lay out once.
pub(crate) fn grid_row<T: IntoElement>(
    cells: impl IntoIterator<Item = T>,
    cols: usize,
    gap: Pixels,
) -> AnyElement {
    let cols = cols.max(1);
    let mut count = 0;
    let mut row = div().flex().items_stretch().w_full().min_w_0().gap(gap);
    for cell in cells.into_iter().take(cols) {
        row = row.child(div().flex_1().min_w_0().flex().flex_col().child(cell));
        count += 1;
    }
    for _ in count..cols {
        row = row.child(div().flex_1().min_w_0());
    }
    row.into_any_element()
}

/// Splits `cells` into equal-width flex rows of at most `cols` columns.
/// Pair with a `flex().flex_col().gap(gap)` container for the row spacing.
pub(crate) fn grid_rows<T: IntoElement>(
    cells: impl IntoIterator<Item = T>,
    cols: usize,
    gap: Pixels,
) -> Vec<AnyElement> {
    let cols = cols.max(1);
    let mut cells = cells.into_iter();
    let mut rows = Vec::new();
    loop {
        let row_cells: Vec<T> = cells.by_ref().take(cols).collect();
        if row_cells.is_empty() {
            break;
        }
        let short = row_cells.len() < cols;
        rows.push(grid_row(row_cells, cols, gap));
        if short {
            break;
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keycaps_run_a_to_z_and_clamp() {
        assert_eq!(option_keycap(0), 'A');
        assert_eq!(option_keycap(1), 'B');
        assert_eq!(option_keycap(3), 'D');
        assert_eq!(option_keycap(25), 'Z');
        assert_eq!(option_keycap(40), 'Z');
    }

    #[test]
    fn letter_and_number_keys_pick_their_option() {
        assert_eq!(option_index_for_key("a"), Some(0));
        assert_eq!(option_index_for_key("B"), Some(1));
        assert_eq!(option_index_for_key("d"), Some(3));
        assert_eq!(option_index_for_key("1"), Some(0));
        assert_eq!(option_index_for_key("9"), Some(8));
        assert_eq!(option_index_for_key("0"), None);
        assert_eq!(option_index_for_key("enter"), None);
        assert_eq!(option_index_for_key(""), None);
        assert_eq!(option_index_for_key("ab"), None);
    }

    #[test]
    fn focus_ring_is_an_inset_ring_and_never_a_filled_block() {
        let shadow = focus_ring_shadow();
        assert!(
            shadow.inset,
            "a drop shadow would fill transparent elements (Settings nav rows) as a solid white block"
        );
        assert_eq!(shadow.blur_radius, px(0.));
        assert!(shadow.spread_radius > px(0.));
    }

    #[gpui::test]
    fn flex_grid_rows_keep_equal_columns_and_short_rows_aligned(cx: &mut gpui::TestAppContext) {
        use gpui::{Context, Render, Window};

        struct GridFixture;
        impl Render for GridFixture {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let cells = (0..5).map(|ix| {
                    div()
                        .debug_selector(move || format!("cell-{ix}"))
                        .h(px(20.))
                        .into_any_element()
                });
                div()
                    .w(px(620.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .children(grid_rows(cells, 3, px(10.)))
            }
        }

        let (_view, visual) = cx.add_window_view(|_, _| GridFixture);
        visual.run_until_parked();
        let c0 = visual.debug_bounds("cell-0").unwrap();
        let c1 = visual.debug_bounds("cell-1").unwrap();
        let c2 = visual.debug_bounds("cell-2").unwrap();
        let c3 = visual.debug_bounds("cell-3").unwrap();
        let c4 = visual.debug_bounds("cell-4").unwrap();
        assert!(c0.size.width > px(100.), "cells take an equal column share");
        assert_eq!(c0.top(), c1.top());
        assert_eq!(c1.top(), c2.top());
        assert!(c1.left() > c0.left());
        assert!(c2.left() > c1.left());
        for other in [c1, c2] {
            assert!((c0.size.width - other.size.width).abs() < px(0.5));
        }
        // The short second row aligns to the columns above and leaves the
        // third column empty instead of stretching its two cells.
        assert!(c3.top() > c0.top());
        assert_eq!(c3.left(), c0.left());
        assert_eq!(c4.top(), c3.top());
        assert_eq!(c4.left(), c1.left());
        assert!((c3.size.width - c0.size.width).abs() < px(0.5));
        assert!(visual.debug_bounds("cell-5").is_none());
    }

    #[test]
    fn the_dots_hop_in_sequence_and_rest_at_phase_zero() {
        // Phase 0 is the reduced-motion frame: every dot rests.
        for index in 0..3 {
            assert_eq!(dot_hop(0., index), 0., "dot {index} rests at phase 0");
        }
        // The first dot peaks a fifth of the way in; each next dot peaks one
        // stagger later, so the hops read as a wave, not a jump.
        let peak = HOP_WINDOW / 2.;
        assert!(dot_hop(peak, 0) > 0.99);
        assert!(dot_hop(peak + HOP_STAGGER, 1) > 0.99);
        assert!(dot_hop(peak + 2. * HOP_STAGGER, 2) > 0.99);
        assert!(dot_hop(peak, 1) < 0.9, "the second dot lags the first");
        // Outside its window a dot is down.
        assert_eq!(dot_hop(0.9, 0), 0.);
        // Hops stay within 0..1 across the whole period.
        for index in 0..3 {
            for step in 0..40 {
                let hop = dot_hop(step as f32 / 40., index);
                assert!((0. ..=1.).contains(&hop), "dot {index} hop {hop}");
            }
        }
    }
}
