//! Puts the dock's shapes on screen.
use super::{
    shape::{self, HANDLE_STROKE, P, SIDE, Values},
    tokens::WAVE,
};
use gpui::{
    AnyElement, Bounds, Hsla, PathBuilder, Pixels, Point, Window, canvas, div, fill,
    linear_color_stop, linear_gradient, point, prelude::*, px, rgb, size,
};
use std::time::Duration;

/// The strip a hidden dock leaves on the side of the screen.
pub(super) const STRIP_WIDTH: f32 = 6.;
/// How much of the body's height the strip keeps.
const STRIP_SHARE: f32 = 0.35;

fn trace(builder: &mut PathBuilder, outline: &[P], origin: Point<Pixels>, closed: bool) {
    let points: Vec<_> = outline
        .iter()
        .map(|at| origin + point(px(at.x), px(at.y)))
        .collect();
    builder.add_polygon(&points, closed);
}

fn paint(builder: PathBuilder, color: Hsla, window: &mut Window) {
    match builder.build() {
        Ok(path) => window.paint_path(path, color),
        Err(error) => log::debug!("dock shape: {error}"),
    }
}

/// The body and whatever melts into it, with the handle under it.
pub(super) fn body(values: Values, color: Hsla, grip: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let origin = bounds.origin;
            let mut builder = PathBuilder::fill();
            let outlines = shape::liquid(&values);
            if outlines.is_empty() {
                let outline = shape::dock_outline(values.height, values.stretch);
                trace(&mut builder, &outline, origin, true);
            }
            for outline in &outlines {
                trace(&mut builder, outline, origin, true);
            }
            paint(builder, color, window);

            // `grip` thickens the handle and lets it lean out of the body.
            let width = HANDLE_STROKE + grip;
            let lean = point(px(-grip), px(grip));
            let line = shape::handle_line(values.height, values.stretch);
            let line = &line[2..line.len() - 2];
            let mut builder = PathBuilder::stroke(px(width));
            trace(&mut builder, line, origin + lean, false);
            paint(builder, color, window);
            for end in [line[0], line[line.len() - 1]] {
                let corner = point(px(end.x - width / 2.), px(end.y - width / 2.));
                let cap = Bounds::new(origin + lean + corner, size(px(width), px(width)));
                window.paint_quad(fill(cap, color).corner_radii(px(width / 2.)));
            }
        },
    )
    .absolute()
    .size_full()
}

pub(super) fn strip_height(dock_height: f32) -> f32 {
    dock_height * STRIP_SHARE
}

/// The strip of a hidden dock. While something waits on the user, light runs
/// up it twice and rests.
pub(super) fn strip(height: f32, asks: bool, color: Hsla) -> AnyElement {
    const PERIOD: Duration = Duration::from_millis(7_200);
    let body = div()
        .w(px(STRIP_WIDTH))
        .h(px(height))
        .rounded_l_full()
        .overflow_hidden()
        .bg(color);
    if !asks {
        return body.into_any_element();
    }
    body.child(crate::pulse::looping(
        "dock-strip-wave",
        PERIOD,
        crate::pulse::Rate::Smooth,
        move |fraction| {
            // Reduced motion rests at zero: the light stays in place.
            let run = (fraction * 3.).min(2.);
            let shift = if run == 0. || run >= 2. {
                if run == 0. { 0. } else { 1.05 }
            } else {
                1.05 - 2.1 * crate::reveal::bezier(run.fract(), 0.45, 0., 0.25, 1.)
            };
            let bands = WAVE.len();
            div()
                .relative()
                .top(px(height * shift))
                .h(px(height))
                .w_full()
                .flex()
                .flex_col_reverse()
                .children((0..=bands).map(|band| {
                    let at = |index: usize| -> Hsla {
                        match index {
                            0 => Hsla::from(rgb(WAVE[0])).opacity(0.),
                            index if index > bands => Hsla::from(rgb(WAVE[bands - 1])).opacity(0.),
                            index => rgb(WAVE[index - 1]).into(),
                        }
                    };
                    div().flex_1().w_full().bg(linear_gradient(
                        0.,
                        linear_color_stop(at(band), 0.),
                        linear_color_stop(at(band + 1), 1.),
                    ))
                }))
                .into_any()
        },
    ))
    .into_any_element()
}

/// Fades what scrolls under an end of a list into the color behind it.
pub(super) fn fade(top: bool, height: f32, color: Hsla) -> impl IntoElement {
    div()
        .absolute()
        .left_0()
        .right_0()
        .h(px(height))
        .map(|d| if top { d.top_0() } else { d.bottom_0() })
        .bg(linear_gradient(
            if top { 180. } else { 0. },
            linear_color_stop(color, 0.),
            linear_color_stop(color.opacity(0.), 1.),
        ))
}

/// The screen rectangle of a strip as tall as `height`.
pub(super) fn strip_rect(height: f32) -> shape::Rect {
    shape::Rect {
        x: SIDE - STRIP_WIDTH,
        y: (shape::PANEL_HEIGHT - height) / 2.,
        w: STRIP_WIDTH,
        h: height,
    }
}
