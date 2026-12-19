//! Brand atmosphere behind the workspace card: static cyan and azure washes
//! plus a hairline catch of light along the top edge. Painted as a handful of
//! rounded gradient quads so it costs nothing to keep across repaints.
//!
//! The empty session adds [`constellation`]: a quiet field of points that fades
//! out from the hero, giving the landing surface depth without moving.
use crate::theme::{
    brand_azure, brand_cyan, chat_canvas_base_bottom, chat_canvas_base_top, chat_canvas_depth,
    chat_canvas_dot, chat_canvas_glow, edge_sheen, is_light,
};
use gpui::{
    Bounds, Corners, Pixels, Window, canvas, fill, linear_color_stop, linear_gradient, point,
    prelude::*, px, size,
};

/// A background layer with rounded corners matching the card it fills.
pub(crate) fn panel(radius: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| paint_panel(bounds, radius, window),
    )
    .absolute()
    .inset_0()
}

/// Paints the washes over `bounds` with `radius` corners.
pub(crate) fn paint_panel(bounds: Bounds<Pixels>, radius: f32, window: &mut Window) {
    let r = radius
        .min(f32::from(bounds.size.width) / 2.)
        .min(f32::from(bounds.size.height) / 2.);
    let corners = Corners::all(px(r));
    let light = is_light();
    // Cyan light enters from the top-left; azure settles in the lower right.
    window.paint_quad(
        fill(
            bounds,
            linear_gradient(
                135.,
                linear_color_stop(brand_cyan(if light { 0.075 } else { 0.1 }), 0.),
                linear_color_stop(brand_cyan(0.), 1.),
            ),
        )
        .corner_radii(corners),
    );
    window.paint_quad(
        fill(
            bounds,
            linear_gradient(
                315.,
                linear_color_stop(brand_azure(if light { 0.055 } else { 0.075 }), 0.),
                linear_color_stop(brand_azure(0.), 1.),
            ),
        )
        .corner_radii(corners),
    );
    // A vertical ink wash gives the card depth: a touch lighter up top and
    // grounded toward the bottom edge.
    window.paint_quad(
        fill(
            bounds,
            linear_gradient(
                180.,
                linear_color_stop(brand_cyan(if light { 0.02 } else { 0.04 }), 0.),
                linear_color_stop(gpui::transparent_black(), 0.55),
            ),
        )
        .corner_radii(corners),
    );
    // A hairline catch along the top edge, fading toward the right.
    let inset = r.min(f32::from(bounds.size.width) / 4.);
    let width = (f32::from(bounds.size.width) - inset * 2.).max(0.);
    if width > 0. {
        let top = Bounds::new(
            bounds.origin + point(px(inset), px(1.)),
            size(px(width), px(1.)),
        );
        window.paint_quad(fill(
            top,
            linear_gradient(
                90.,
                linear_color_stop(edge_sheen(), 0.),
                linear_color_stop(brand_cyan(0.), 1.),
            ),
        ));
    }
}

/// A radial-faded dot lattice for the empty session. Points sit on a 26 px
/// grid and dim with the square of the distance from the hero, so the centre
/// reads as a quiet spotlight and the edges stay flat.
pub(crate) fn constellation() -> impl IntoElement {
    canvas(
        |_, _, _| {},
        |bounds, _, window, _| paint_constellation(bounds, window),
    )
    .absolute()
    .inset_0()
}

fn paint_constellation(bounds: Bounds<Pixels>, window: &mut Window) {
    const GAP: f32 = 26.;
    const DOT: f32 = 1.6;
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    if width <= 0. || height <= 0. {
        return;
    }
    let peak = if is_light() { 0.16 } else { 0.19 };
    // The hero sits a bit above the middle; the lattice blooms around it.
    let centre = point(width / 2., height * 0.42);
    let reach = height.max(width) * 0.62;
    let cols = (width / GAP).ceil() as i32;
    let rows = (height / GAP).ceil() as i32;
    // Offset the grid so a point never lands on the exact centre seam.
    let origin_x = bounds.origin.x + px(width / 2. - cols as f32 * GAP / 2. + GAP / 2.);
    let origin_y = bounds.origin.y + px(centre.y - rows as f32 * GAP / 2. + GAP / 2.);
    for row in 0..rows {
        let y = row as f32 * GAP;
        for col in 0..cols {
            let x = col as f32 * GAP;
            let dx = (x + GAP / 2. - width / 2.) / reach;
            let dy = (y + GAP / 2. - centre.y) / reach;
            let distance = (dx * dx + dy * dy).sqrt();
            if distance >= 1. {
                continue;
            }
            let fade = (1. - distance).powf(2.4);
            let alpha = peak * fade;
            if alpha < 0.006 {
                continue;
            }
            let dot = Bounds::new(
                point(origin_x + px(x), origin_y + px(y)),
                size(px(DOT), px(DOT)),
            );
            window
                .paint_quad(fill(dot, brand_cyan(alpha)).corner_radii(Corners::all(px(DOT / 2.))));
        }
    }
}

/// The chat canvas: a warm olive-green atmosphere behind the whole
/// conversation. A soft vertical gradient carries the base tone, sage light
/// enters from the top-left, forest depth settles in the lower right and a
/// very discrete dot lattice adds texture. With `full` false — a custom
/// project background is leading — only the air (glows and lattice) is
/// painted, so the artwork still reads through.
pub(crate) fn chat_canvas(full: bool) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| paint_chat_canvas(bounds, full, window),
    )
    .absolute()
    .inset_0()
}

fn paint_chat_canvas(bounds: Bounds<Pixels>, full: bool, window: &mut Window) {
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    if width <= 0. || height <= 0. {
        return;
    }
    if full {
        window.paint_quad(fill(
            bounds,
            linear_gradient(
                180.,
                linear_color_stop(chat_canvas_base_top(), 0.),
                linear_color_stop(chat_canvas_base_bottom(), 1.),
            ),
        ));
    }
    window.paint_quad(fill(
        bounds,
        linear_gradient(
            135.,
            linear_color_stop(chat_canvas_glow(), 0.),
            linear_color_stop(gpui::transparent_black(), 0.62),
        ),
    ));
    window.paint_quad(fill(
        bounds,
        linear_gradient(
            315.,
            linear_color_stop(chat_canvas_depth(), 0.),
            linear_color_stop(gpui::transparent_black(), 0.55),
        ),
    ));
    // A very discrete dot lattice: quiet texture, never competing with prose.
    const GAP: f32 = 32.;
    const DOT: f32 = 1.5;
    let ink = chat_canvas_dot();
    let cols = (width / GAP).ceil() as i32;
    let rows = (height / GAP).ceil() as i32;
    for row in 0..rows {
        for col in 0..cols {
            let dot = Bounds::new(
                bounds.origin
                    + point(
                        px(col as f32 * GAP + GAP / 2.),
                        px(row as f32 * GAP + GAP / 2.),
                    ),
                size(px(DOT), px(DOT)),
            );
            window.paint_quad(fill(dot, ink).corner_radii(Corners::all(px(DOT / 2.))));
        }
    }
}
