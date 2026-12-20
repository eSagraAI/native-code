//! Painting for the ambient chat backdrops (fase P2 — delight visual).
//!
//! The patterns are generated as plain data in `native_code_core::backdrop`
//! and painted here with the theme's content ink at a capped alpha, so the
//! chrome stays strictly monochrome and body text keeps AA contrast in both
//! themes. Geometry is cached per (kind, seed, quantized size): a steady
//! layout costs no generation work per frame, only the paint itself. The
//! patterns are static, so reduced motion holds them still by construction.

use std::{cell::RefCell, collections::HashMap, sync::Arc};

use gpui::{
    AnyElement, Bounds, Corners, PathBuilder, Pixels, Window, canvas, div, fill, point, prelude::*,
    px, size,
};
use native_code_core::backdrop::{
    BackdropKind, Dot, alpha_for, grain, halftone, mesh, starfield, topography,
};

use crate::theme::{background_base, chat_canvas_base_top, content, is_light};

/// The generated pattern for one (kind, seed, size), plus the size it was
/// generated for so paint can scale it into the actual bounds.
struct Cached {
    geometry: Geometry,
    width: f32,
    height: f32,
}

enum Geometry {
    /// Grain, starfield and halftone: weighted dots in pixel coordinates.
    Dots(Vec<Dot>),
    /// Topography: contour polylines in pixel coordinates.
    Contours(Vec<Vec<(f32, f32)>>),
    /// Mesh: soft blobs in relative (0..1) coordinates.
    Blobs(Vec<(f32, f32, f32, f32, f32)>),
}

/// Sizes are quantized up to this many pixels, so a live resize recomputes
/// geometry at most once per step instead of once per frame.
const SIZE_STEP: f32 = 32.;
/// Bounded cache: a handful of visible chats and the settings thumbnails.
const CACHE_LIMIT: usize = 16;

type CacheKey = (BackdropKind, u64, u32, u32);

thread_local! {
    static CACHE: RefCell<HashMap<CacheKey, Arc<Cached>>> = RefCell::new(HashMap::new());
}

fn generate(kind: BackdropKind, seed: u64, width: f32, height: f32) -> Geometry {
    match kind {
        BackdropKind::None => Geometry::Dots(Vec::new()),
        BackdropKind::Grain => Geometry::Dots(grain(seed, width, height)),
        BackdropKind::Starfield => Geometry::Dots(starfield(seed, width, height)),
        BackdropKind::Halftone => Geometry::Dots(halftone(seed, width, height)),
        BackdropKind::Topography => Geometry::Contours(topography(seed, width, height)),
        // Mesh lives in relative coordinates: no size in its cache key.
        BackdropKind::Mesh => Geometry::Blobs(mesh(seed)),
    }
}

/// The cached geometry for a paint, generated on a cache miss only.
fn geometry_for(kind: BackdropKind, seed: u64, width: f32, height: f32) -> Arc<Cached> {
    let quantized = |value: f32| (value / SIZE_STEP).ceil() * SIZE_STEP;
    let (qw, qh) = if kind == BackdropKind::Mesh {
        (0., 0.)
    } else {
        (quantized(width), quantized(height))
    };
    let key = (kind, seed, qw as u32, qh as u32);
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(cached) = cache.get(&key) {
            return cached.clone();
        }
        if cache.len() >= CACHE_LIMIT {
            cache.clear();
        }
        let cached = Arc::new(Cached {
            geometry: generate(kind, seed, qw, qh),
            width: qw,
            height: qh,
        });
        cache.insert(key, cached.clone());
        cached
    })
}

/// The ambient backdrop element for a chat, or `None` when it paints
/// nothing. Paint it directly above the chat canvas and below the
/// transcript. `seed` is the thread's stable seed ([`seed_for`]).
///
/// [`seed_for`]: native_code_core::backdrop::seed_for
pub(crate) fn ambient(kind: BackdropKind, seed: u64, intensity: u32) -> Option<AnyElement> {
    if kind == BackdropKind::None || intensity == 0 {
        return None;
    }
    Some(
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| paint_backdrop(bounds, kind, seed, intensity, window),
        )
        .absolute()
        .inset_0()
        .into_any_element(),
    )
}

fn paint_backdrop(
    bounds: Bounds<Pixels>,
    kind: BackdropKind,
    seed: u64,
    intensity: u32,
    window: &mut Window,
) {
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    if width <= 0. || height <= 0. {
        return;
    }
    let light = is_light();
    let cached = geometry_for(kind, seed, width, height);
    // Scale the quantized geometry into the actual bounds.
    let (sx, sy) = if cached.width > 0. && cached.height > 0. {
        (width / cached.width, height / cached.height)
    } else {
        (1., 1.)
    };
    let at = |x: f32, y: f32| bounds.origin + point(px(x * sx), px(y * sy));
    match &cached.geometry {
        Geometry::Dots(dots) => {
            for dot in dots {
                let alpha = alpha_for(kind, light, intensity, dot.alpha);
                if alpha < 0.004 {
                    continue;
                }
                let radius = dot.radius * sx.min(sy);
                let center = at(dot.x, dot.y);
                window.paint_quad(
                    fill(
                        Bounds::new(
                            center - point(px(radius), px(radius)),
                            size(px(radius * 2.), px(radius * 2.)),
                        ),
                        content(alpha),
                    )
                    .corner_radii(Corners::all(px(radius))),
                );
            }
        }
        Geometry::Contours(lines) => {
            for (index, line) in lines.iter().enumerate() {
                // Alternate the weight so the contours read as depth, not noise.
                let weight = if index % 2 == 0 { 0.55 } else { 0.3 };
                let alpha = alpha_for(kind, light, intensity, weight);
                if alpha < 0.004 || line.len() < 2 {
                    continue;
                }
                let mut builder = PathBuilder::stroke(px(1.));
                builder.move_to(at(line[0].0, line[0].1));
                for &(x, y) in &line[1..] {
                    builder.line_to(at(x, y));
                }
                if let Ok(path) = builder.build() {
                    window.paint_path(path, content(alpha));
                }
            }
        }
        Geometry::Blobs(blobs) => {
            for &(cx, cy, rx, ry, weight) in blobs {
                let base = alpha_for(kind, light, intensity, weight);
                if base < 0.004 {
                    continue;
                }
                paint_blob(
                    bounds,
                    cx * width,
                    cy * height,
                    rx * width,
                    ry * height,
                    base,
                    window,
                );
            }
        }
    }
}

/// The rings a mesh blob paints with; the center compounds to at most the
/// base alpha (see `mesh_center_alpha` in the tests).
const MESH_RINGS: usize = 8;

/// The effective alpha at a blob's center after `rings` overlapping paints
/// of `base / rings` each: `1 - (1 - base/rings)^rings`, which never passes
/// `base` and falls off toward the edge by construction.
#[cfg(test)]
fn mesh_center_alpha(base: f32, rings: usize) -> f32 {
    let ring = base / rings as f32;
    1. - (1. - ring).powi(rings as i32)
}

fn paint_blob(
    bounds: Bounds<Pixels>,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    base: f32,
    window: &mut Window,
) {
    let ring_alpha = base / MESH_RINGS as f32;
    if ring_alpha < 0.002 {
        return;
    }
    let center = bounds.origin + point(px(cx), px(cy));
    for ring in 0..MESH_RINGS {
        // Outermost first: each inner ring compounds over the outer ones.
        let scale = 1. - ring as f32 / MESH_RINGS as f32;
        let (w, h) = (rx * 2. * scale, ry * 2. * scale);
        if w <= 0. || h <= 0. {
            continue;
        }
        let radius = w.min(h) / 2.;
        window.paint_quad(
            fill(
                Bounds::new(center - point(px(w / 2.), px(h / 2.)), size(px(w), px(h))),
                content(ring_alpha),
            )
            .corner_radii(Corners::all(px(radius))),
        );
    }
}

/// The readability veil dimmed over a custom image background: the theme's
/// opaque surface at a capped alpha, so the image never competes with prose.
/// `dim` is 0..100; 0 paints nothing.
pub(crate) fn dim_veil(dim: u32) -> Option<AnyElement> {
    let alpha = veil_alpha(dim);
    if alpha <= 0. {
        return None;
    }
    Some(
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                window.paint_quad(fill(bounds, background_base().opacity(alpha)));
            },
        )
        .absolute()
        .inset_0()
        .into_any_element(),
    )
}

/// The veil's alpha for a 0..100 dim: linear up to a 0.8 cap, so even the
/// strongest veil keeps the canvas tone underneath readable.
fn veil_alpha(dim: u32) -> f32 {
    (dim.min(100) as f32 / 100.) * 0.8
}

/// A settings thumbnail: the kind painted small over the canvas base tone,
/// at full intensity with a fixed seed so every picker shows the same
/// pattern. `None` shows the bare canvas.
pub(crate) fn thumbnail(kind: BackdropKind) -> AnyElement {
    const WIDTH: f32 = 72.;
    const HEIGHT: f32 = 48.;
    // A fixed seed: the thumbnail is a property of the kind, not of a thread.
    let seed = native_code_core::backdrop::seed_for(1, kind);
    div()
        .relative()
        .w(px(WIDTH))
        .h(px(HEIGHT))
        .overflow_hidden()
        .rounded_md()
        .border_1()
        .border_color(content(0.14))
        .bg(chat_canvas_base_top())
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    if kind != BackdropKind::None {
                        paint_backdrop(bounds, kind, seed, 100, window);
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{chat_canvas_base_bottom, configure_for_test};
    use native_code_core::backdrop::seed_for;

    #[test]
    fn geometry_cache_reuses_entries_and_bounds_its_size() {
        CACHE.with(|cache| cache.borrow_mut().clear());
        let a = geometry_for(BackdropKind::Starfield, 7, 800., 600.);
        let b = geometry_for(BackdropKind::Starfield, 7, 800., 600.);
        assert!(Arc::ptr_eq(&a, &b), "the same key reuses the geometry");
        // A size inside the same quantization step also reuses it.
        let c = geometry_for(BackdropKind::Starfield, 7, 780., 590.);
        assert!(Arc::ptr_eq(&a, &c), "a quantized size reuses the geometry");
        // A different seed or kind generates anew.
        let d = geometry_for(BackdropKind::Starfield, 8, 800., 600.);
        assert!(!Arc::ptr_eq(&a, &d));
        let e = geometry_for(BackdropKind::Grain, 7, 800., 600.);
        assert!(!Arc::ptr_eq(&a, &e));
        // The cache stays bounded.
        for seed in 0..64 {
            geometry_for(BackdropKind::Grain, seed, 800., 600.);
        }
        CACHE.with(|cache| assert!(cache.borrow().len() <= CACHE_LIMIT));
        CACHE.with(|cache| cache.borrow_mut().clear());
    }

    #[test]
    fn every_kind_generates_paintable_geometry() {
        for kind in BackdropKind::ALL {
            let cached = geometry_for(kind, seed_for(1, kind), 72., 48.);
            let empty = match &cached.geometry {
                Geometry::Dots(dots) => dots.is_empty(),
                Geometry::Contours(lines) => lines.is_empty(),
                Geometry::Blobs(blobs) => blobs.is_empty(),
            };
            assert_eq!(
                empty,
                kind == BackdropKind::None,
                "{kind:?} generates geometry exactly when it paints"
            );
        }
        CACHE.with(|cache| cache.borrow_mut().clear());
    }

    #[test]
    fn mesh_compounding_never_passes_the_base_alpha() {
        for rings in [1, 4, 8, 16] {
            for base in [0.02, 0.08, 0.16, 0.5] {
                let center = mesh_center_alpha(base, rings);
                assert!(
                    center <= base + 1e-6,
                    "center {center} passes base {base} with {rings} rings"
                );
                assert!(
                    center >= base / rings as f32 - 1e-6,
                    "the center compounds over a single ring"
                );
                if rings > 1 {
                    assert!(center > base / rings as f32, "the center compounds");
                }
            }
        }
    }

    #[test]
    fn the_veil_scales_linearly_and_caps() {
        assert_eq!(veil_alpha(0), 0.);
        assert!(veil_alpha(50) > veil_alpha(25));
        assert!(veil_alpha(100) <= 0.8 + 1e-6);
        assert!(veil_alpha(250) <= 0.8 + 1e-6, "the cap holds past 100");
    }

    /// Alpha-composite `fg` over `bg`.
    fn over(fg: gpui::Hsla, bg: gpui::Hsla) -> gpui::Hsla {
        let (f, b) = (fg.to_rgb(), bg.to_rgb());
        let a = fg.a + b.a * (1. - fg.a);
        gpui::Rgba {
            r: (f.r * fg.a + b.r * b.a * (1. - fg.a)) / a,
            g: (f.g * fg.a + b.g * b.a * (1. - fg.a)) / a,
            b: (f.b * fg.a + b.b * b.a * (1. - fg.a)) / a,
            a,
        }
        .into()
    }

    fn relative_luminance(color: gpui::Hsla) -> f32 {
        let c = color.to_rgb();
        let linear = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
    }

    fn contrast(a: gpui::Hsla, b: gpui::Hsla) -> f32 {
        let (la, lb) = (relative_luminance(a), relative_luminance(b));
        let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn body_text_keeps_aa_over_the_strongest_backdrop_pixel() {
        let _restore = configure_for_test();
        let mut preferences = crate::settings::Preferences::default();
        for theme in ["dark", "light"] {
            preferences.theme = theme.into();
            crate::theme::configure(&preferences, false);
            let light = theme == "light";
            for kind in BackdropKind::ALL {
                // The strongest pixel any kind can paint at full intensity.
                let peak = alpha_for(kind, light, 100, 1.);
                for base in [chat_canvas_base_top(), chat_canvas_base_bottom()] {
                    let backdrop = over(content(peak), base);
                    assert!(
                        contrast(content(1.), backdrop) >= 4.5,
                        "{theme} {kind:?} body ink keeps AA over the backdrop: {}",
                        contrast(content(1.), backdrop)
                    );
                }
            }
        }
    }
}
