//! Bot avatars: open-bot-avatar silhouettes rendered as tinted SVG masks,
//! plus the plush blob family (fase P0) painted procedurally from generated
//! SVG — organic silhouettes with per-state expressions, the single spark of
//! color in the monochrome chrome. Each state has its own layers, and the
//! pulse clock animates the pose without re-rasterising the vectors.
use gpui::{
    AnyElement, App, Bounds, Hsla, Pixels, SharedString, TransformationMatrix, Window, canvas,
    point, prelude::*, px, radians, rgb, size,
};
use native_code_core::project_appearance::{bot_color, resolve_mascot};

use super::bot_assets;

/// The canonical state for a status string. Accepts open-bot-avatar's six
/// states and the desktop's older status names.
pub(crate) fn state_name(status: &str) -> &'static str {
    match status {
        "thinking" => "thinking",
        "working" => "working",
        "waiting" | "needs-you" => "waiting",
        "blocked" => "blocked",
        "done" => "done",
        _ => "idle",
    }
}

fn tone(mut c: Hsla, t: f32) -> Hsla {
    c.l = if t >= 0. {
        c.l + (1. - c.l) * t
    } else {
        c.l * (1. + t)
    };
    c
}

/// The plush blob family: organic silhouettes painted procedurally instead of
/// from the generated SVG layers. Each kind has its own wobble character.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum BlobKind {
    Blob,
    Mochi,
    Bean,
    Sprout,
    Pebble,
    Puff,
}

impl BlobKind {
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "blob" => Self::Blob,
            "mochi" => Self::Mochi,
            "bean" => Self::Bean,
            "sprout" => Self::Sprout,
            "pebble" => Self::Pebble,
            "puff" => Self::Puff,
            _ => return None,
        })
    }
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Blob => "blob",
            Self::Mochi => "mochi",
            Self::Bean => "bean",
            Self::Sprout => "sprout",
            Self::Pebble => "pebble",
            Self::Puff => "puff",
        }
    }
    /// Radius wobble: lobe count, amplitude and phase, deterministic per kind.
    fn shape(self) -> (u32, f32, f32) {
        let (lobes, amplitude) = match self {
            Self::Blob => (5, 0.055),
            Self::Mochi => (4, 0.03),
            Self::Bean => (3, 0.07),
            Self::Sprout => (5, 0.045),
            Self::Pebble => (6, 0.02),
            Self::Puff => (7, 0.09),
        };
        let phase = self
            .name()
            .encode_utf16()
            .fold(0u32, |h, c| h.wrapping_mul(131).wrapping_add(u32::from(c)))
            as f32
            / u32::MAX as f32
            * std::f32::consts::TAU;
        (lobes, amplitude, phase)
    }
    /// Width-to-height aspect: mochi and pebble sit wide, bean stands tall.
    fn aspect(self) -> f32 {
        match self {
            Self::Blob => 1.,
            Self::Mochi => 1.18,
            Self::Bean => 0.82,
            Self::Sprout => 0.96,
            Self::Pebble => 1.26,
            Self::Puff => 1.06,
        }
    }
}

const SHAPE_POINTS: usize = 24;

/// The blob's body outline: a closed Catmull-Rom smooth curve through points
/// whose radius wobbles around the center, plus the sprout's two leaves.
fn blob_body_svg(kind: BlobKind) -> String {
    let (lobes, amplitude, phase) = kind.shape();
    let aspect = kind.aspect();
    let points: Vec<(f32, f32)> = (0..SHAPE_POINTS)
        .map(|i| {
            let theta = i as f32 / SHAPE_POINTS as f32 * std::f32::consts::TAU;
            let radius = 29. * (1. + amplitude * (lobes as f32 * theta + phase).sin());
            (
                50. + radius * theta.cos() * aspect,
                55. + radius * theta.sin() / aspect,
            )
        })
        .collect();
    let mut body = format!(
        "<path d=\"{}\" fill=\"#000\"/>",
        smooth_closed_path(&points)
    );
    if kind == BlobKind::Sprout {
        body.push_str(
            "<ellipse cx=\"50\" cy=\"17\" rx=\"4.2\" ry=\"9\" transform=\"rotate(-26 50 17)\" fill=\"#000\"/>\
             <ellipse cx=\"50\" cy=\"17\" rx=\"4.2\" ry=\"9\" transform=\"rotate(26 50 17)\" fill=\"#000\"/>",
        );
    }
    svg_doc(&body)
}

/// The lighter belly patch that gives the blob its plush depth.
fn blob_belly_svg(kind: BlobKind) -> String {
    let wide = kind.aspect() > 1.1;
    let (rx, ry) = if wide { (18., 9.) } else { (15., 9.5) };
    svg_doc(&format!(
        "<ellipse cx=\"50\" cy=\"73\" rx=\"{rx}\" ry=\"{ry}\" fill=\"#000\"/>"
    ))
}

/// The face for a state: eyes and mouth in one ink layer, so a blink scales
/// the whole expression like the SVG avatars' eyes layer.
fn blob_face_svg(state: &str) -> String {
    let stroke = "stroke=\"#000\" stroke-width=\"2.6\" fill=\"none\" stroke-linecap=\"round\"";
    let face = match state {
        "thinking" => format!(
            "<circle cx=\"39\" cy=\"46\" r=\"4.6\" fill=\"#000\"/>\
             <circle cx=\"61\" cy=\"46\" r=\"4.6\" fill=\"#000\"/>\
             <path d=\"M 55 37 L 66 35\" {stroke}/>"
        ),
        "working" => format!(
            "<circle cx=\"39\" cy=\"51\" r=\"5\" fill=\"#000\"/>\
             <circle cx=\"61\" cy=\"51\" r=\"5\" fill=\"#000\"/>\
             <path d=\"M 33 42 L 44 44\" {stroke}/>\
             <path d=\"M 67 42 L 56 44\" {stroke}/>\
             <path d=\"M 46 63 L 54 63\" {stroke}/>"
        ),
        "waiting" => String::from(
            "<circle cx=\"39\" cy=\"50\" r=\"6.4\" fill=\"#000\"/>\
             <circle cx=\"61\" cy=\"50\" r=\"6.4\" fill=\"#000\"/>\
             <circle cx=\"50\" cy=\"64\" r=\"2.6\" fill=\"#000\"/>",
        ),
        "blocked" => format!(
            "<path d=\"M 35 46 L 43 54\" {stroke}/>\
             <path d=\"M 43 46 L 35 54\" {stroke}/>\
             <path d=\"M 57 46 L 65 54\" {stroke}/>\
             <path d=\"M 65 46 L 57 54\" {stroke}/>\
             <path d=\"M 44 66 Q 50 61 56 66\" {stroke}/>"
        ),
        "done" => format!(
            "<path d=\"M 34 52 Q 39 44 44 52\" {stroke}/>\
             <path d=\"M 56 52 Q 61 44 66 52\" {stroke}/>\
             <path d=\"M 42 61 Q 50 70 58 61\" {stroke}/>"
        ),
        _ => format!(
            "<circle cx=\"39\" cy=\"50\" r=\"5.2\" fill=\"#000\"/>\
             <circle cx=\"61\" cy=\"50\" r=\"5.2\" fill=\"#000\"/>\
             <path d=\"M 44 62 Q 50 66.5 56 62\" {stroke}/>"
        ),
    };
    svg_doc(&face)
}

fn svg_doc(body: &str) -> String {
    format!("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 100 100\">{body}</svg>")
}

/// A closed smooth curve through `points` (Catmull-Rom expressed as cubic
/// Béziers), so the wobble reads as plush, not as a polygon.
fn smooth_closed_path(points: &[(f32, f32)]) -> String {
    let n = points.len();
    let mut d = format!("M {:.2} {:.2} ", points[0].0, points[0].1);
    for i in 0..n {
        let p0 = points[(i + n - 1) % n];
        let p1 = points[i];
        let p2 = points[(i + 1) % n];
        let p3 = points[(i + 2) % n];
        let c1 = (p1.0 + (p2.0 - p0.0) / 6., p1.1 + (p2.1 - p0.1) / 6.);
        let c2 = (p2.0 - (p3.0 - p1.0) / 6., p2.1 - (p3.1 - p1.1) / 6.);
        d.push_str(&format!(
            "C {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} ",
            c1.0, c1.1, c2.0, c2.1, p2.0, p2.1
        ));
    }
    d.push('Z');
    d
}

/// Paints one avatar inside `bounds`. `still` skips the pulse clock (used in
/// static lists and under reduced motion).
pub(crate) fn paint(
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
    name: &str,
    color: u32,
    status: &str,
    still: bool,
) {
    let name = resolve_mascot(name).unwrap_or("ghost");
    let state = state_name(status);
    if let Some(kind) = BlobKind::from_name(name) {
        paint_blob(bounds, window, cx, kind, color, state, still);
        return;
    }
    paint_svg_avatar(bounds, window, cx, name, color, state, still);
}

/// The plush blob: body, belly and face painted as generated SVG masks, posed
/// on the shared pulse clock like the SVG avatars.
fn paint_blob(
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
    kind: BlobKind,
    color: u32,
    state: &str,
    still: bool,
) {
    let rate = match state {
        "working" | "blocked" | "done" => crate::pulse::Rate::Smooth,
        _ => crate::pulse::Rate::Half,
    };
    let animate = !still && crate::pulse::request(rate, window, cx);
    let t = if animate {
        crate::pulse::elapsed(cx).as_secs_f32()
    } else {
        0.
    };
    let phase = kind.shape().2;
    let side = bounds.size.width.as_f32();
    let (mut dx, mut dy, mut sx, mut sy, mut rot) = (0., 0., 1., 1., 0.);
    let mut blink = 1.;
    if animate {
        match state {
            "idle" => {
                let wave = (t * 2.2 + phase).sin();
                sy = 1. + wave * 0.022;
                dx = side * 0.012 * (t * 1.6 + phase).sin();
                if (t + phase * 3.1).rem_euclid(4.8) > 4.68 {
                    blink = 0.08;
                }
            }
            "thinking" => {
                dy = -side * 0.05 * (t * 4.2 + phase).sin().abs();
            }
            "working" => {
                dy = -side * 0.035 * (t * 5.2 + phase).sin().abs();
                rot = 0.045 * (t * 2.6 + phase).sin();
                sx = 1. + 0.015 * (t * 5.2 + phase).cos();
                if (t + phase * 3.1).rem_euclid(4.2) > 4.08 {
                    blink = 0.08;
                }
            }
            "waiting" => {
                rot = 0.085 * (t * 1.5 + phase).sin();
                dx = side * 0.015 * (t * 1.5 + phase).sin();
            }
            "blocked" => {
                rot = 0.06 * (t * 9. + phase).sin();
                dy = -side * 0.04 * (t * 5. + phase).sin().abs();
            }
            "done" => {
                let wave = (t * 4.5 + phase).sin();
                dy = -side * 0.07 * wave.abs();
                rot = 0.05 * (t * 2.2 + phase).sin();
                sy = 1. + wave * 0.03;
                if (t + phase * 3.1).rem_euclid(4.8) > 4.68 {
                    blink = 0.08;
                }
            }
            _ => {}
        }
    }

    let center = bounds.center();
    let scale = window.scale_factor();
    let matrix = |dx: f32, dy: f32, sx: f32, sy: f32, rot: f32| {
        let offset = point(px(dx), px(dy));
        TransformationMatrix::unit()
            .translate(center.scale(scale) + offset.scale(scale))
            .rotate(radians(rot))
            .scale(size(sx, sy))
            .translate(center.scale(-scale))
    };
    // An unset color falls back to the bot's deterministic vivid preset.
    let body: Hsla = rgb(if color == 0 {
        bot_color(kind.name())
    } else {
        color
    })
    .into();
    let name = kind.name();
    let layers: [(&str, String, Hsla, f32); 3] = [
        ("body", blob_body_svg(kind), body, sy),
        ("belly", blob_belly_svg(kind), tone(body, 0.28), sy),
        (
            "face",
            blob_face_svg(state),
            rgb(0x151515).into(),
            sy * blink,
        ),
    ];
    for (layer, svg, color, stretch) in layers {
        let key = SharedString::from(format!("plush-blob/{name}/{state}/{layer}"));
        let _ = window.paint_svg(
            bounds,
            key,
            Some(svg.as_bytes()),
            matrix(dx, dy, sx, stretch, rot),
            color,
            cx,
        );
    }
}

/// The generated open-bot-avatar layers, tinted and posed on the pulse clock.
fn paint_svg_avatar(
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
    name: &str,
    color: u32,
    state: &str,
    still: bool,
) {
    let layers = bot_assets::layers(name, state);
    let index = bot_assets::AVATARS
        .iter()
        .position(|id| *id == name)
        .unwrap_or(0) as f32;

    let rate = match state {
        "working" | "blocked" | "done" => crate::pulse::Rate::Smooth,
        _ => crate::pulse::Rate::Half,
    };
    let animate = !still && crate::pulse::request(rate, window, cx);
    let t = if animate {
        crate::pulse::elapsed(cx).as_secs_f32()
    } else {
        0.
    };
    let phase = index * 0.73;
    let side = bounds.size.width.as_f32();
    let (mut dx, mut dy, mut sx, mut sy, mut rot) = (0., 0., 1., 1., 0.);
    let mut blink = 1.;
    if animate {
        match state {
            "idle" => {
                let wave = (t * 2.2 + phase).sin();
                sy = 1. + wave * 0.022;
                dx = side * 0.012 * (t * 1.6 + phase).sin();
                if (t + phase * 3.1).rem_euclid(4.8) > 4.68 {
                    blink = 0.08;
                }
            }
            "thinking" => {
                dy = -side * 0.05 * (t * 4.2 + phase).sin().abs();
            }
            "working" => {
                dy = -side * 0.035 * (t * 5.2 + phase).sin().abs();
                rot = 0.045 * (t * 2.6 + phase).sin();
                sx = 1. + 0.015 * (t * 5.2 + phase).cos();
                if (t + phase * 3.1).rem_euclid(4.2) > 4.08 {
                    blink = 0.08;
                }
            }
            "waiting" => {
                rot = 0.085 * (t * 1.5 + phase).sin();
                dx = side * 0.015 * (t * 1.5 + phase).sin();
            }
            "blocked" => {
                rot = 0.06 * (t * 9. + phase).sin();
                dy = -side * 0.04 * (t * 5. + phase).sin().abs();
            }
            "done" => {
                let wave = (t * 4.5 + phase).sin();
                dy = -side * 0.07 * wave.abs();
                rot = 0.05 * (t * 2.2 + phase).sin();
                sy = 1. + wave * 0.03;
                if (t + phase * 3.1).rem_euclid(4.8) > 4.68 {
                    blink = 0.08;
                }
            }
            _ => {}
        }
    }

    let center = bounds.center();
    let scale = window.scale_factor();
    let matrix = |dx: f32, dy: f32, sx: f32, sy: f32, rot: f32| {
        let offset = point(px(dx), px(dy));
        TransformationMatrix::unit()
            .translate(center.scale(scale) + offset.scale(scale))
            .rotate(radians(rot))
            .scale(size(sx, sy))
            .translate(center.scale(-scale))
    };
    let body: Hsla = rgb(color).into();
    if let Some((path, data)) = layers.ribbons {
        let ribbons = tone(body, 0.32);
        let _ = window.paint_svg(
            bounds,
            path.into(),
            Some(data),
            matrix(dx, dy, sx, sy, rot),
            ribbons,
            cx,
        );
    }
    let _ = window.paint_svg(
        bounds,
        layers.path.into(),
        Some(layers.body),
        matrix(dx, dy, sx, sy, rot),
        body,
        cx,
    );
    if let Some((path, data)) = layers.eyes {
        let ink: Hsla = rgb(0x151515).into();
        let _ = window.paint_svg(
            bounds,
            path.into(),
            Some(data),
            matrix(dx, dy, sx, sy * blink, rot),
            ink,
            cx,
        );
    }
}

pub(crate) fn avatar(name: &str, color: u32, status: &str, side: f32, still: bool) -> AnyElement {
    let name = resolve_mascot(name).unwrap_or("ghost");
    let status = state_name(status).to_string();
    canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            paint(bounds, window, cx, name, color, &status, still);
        },
    )
    .size(px(side))
    .flex_shrink_0()
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use native_code_core::project_appearance::{BLOB_MASCOTS, MASCOTS};

    #[test]
    fn every_bot_state_and_avatar_has_its_layers() {
        for state in ["idle", "thinking", "working", "waiting", "blocked", "done"] {
            assert_eq!(state_name(state), state);
        }
        assert_eq!(state_name("needs-you"), "waiting");
        assert_eq!(state_name("anything-else"), "idle");
        for avatar in MASCOTS {
            if let Some(kind) = BlobKind::from_name(avatar) {
                // Plush blobs paint procedurally: every state generates its
                // own body and face SVG instead of generated layers.
                assert!(BLOB_MASCOTS.contains(&kind.name()));
                for state in bot_assets::STATES {
                    let body = blob_body_svg(kind);
                    let face = blob_face_svg(state);
                    assert!(body.starts_with("<svg"), "{avatar} body svg");
                    assert!(body.contains("<path"), "{avatar} body path");
                    assert!(face.starts_with("<svg"), "{avatar}/{state} face svg");
                }
                continue;
            }
            for state in bot_assets::STATES {
                let layers = bot_assets::layers(avatar, state);
                assert!(!layers.body.is_empty(), "{avatar}/{state} body");
                if !matches!(state, "thinking" | "blocked") {
                    assert!(layers.eyes.is_some(), "{avatar}/{state} eyes");
                }
            }
        }
    }

    #[test]
    fn the_blob_family_matches_the_core_roster() {
        for name in BLOB_MASCOTS {
            let kind = BlobKind::from_name(name).expect("every blob resolves");
            assert_eq!(kind.name(), name);
        }
        assert!(BlobKind::from_name("ghost").is_none());
        assert!(BlobKind::from_name("missing").is_none());
    }

    #[test]
    fn blob_outlines_are_closed_deterministic_curves() {
        for name in BLOB_MASCOTS {
            let kind = BlobKind::from_name(name).unwrap();
            let first = blob_body_svg(kind);
            assert_eq!(first, blob_body_svg(kind), "{name} is deterministic");
            let path = smooth_closed_path(&[(50., 20.), (80., 55.), (50., 90.), (20., 55.)]);
            assert!(path.starts_with("M "), "{name} starts at a point");
            assert!(path.ends_with('Z'), "{name} closes the curve");
            assert_eq!(path.matches('C').count(), 4, "{name} smooths each segment");
        }
        // The kinds are visibly different silhouettes, not one blob recolored.
        let outlines: std::collections::HashSet<String> = BLOB_MASCOTS
            .iter()
            .map(|name| blob_body_svg(BlobKind::from_name(name).unwrap()))
            .collect();
        assert_eq!(outlines.len(), BLOB_MASCOTS.len());
    }

    #[test]
    fn every_state_has_its_own_face() {
        let faces: std::collections::HashSet<String> = bot_assets::STATES
            .iter()
            .map(|state| blob_face_svg(state))
            .collect();
        assert_eq!(faces.len(), bot_assets::STATES.len());
    }
}
