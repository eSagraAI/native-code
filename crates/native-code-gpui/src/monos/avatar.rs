//! Bot avatars: open-bot-avatar silhouettes rendered as tinted SVG masks.
//! Each state has its own layers, and the pulse clock animates the pose
//! without re-rasterising the vectors.
use gpui::{
    AnyElement, App, Bounds, Hsla, Pixels, TransformationMatrix, Window, canvas, point, prelude::*,
    px, radians, rgb, size,
};
use native_code_core::project_appearance::resolve_mascot;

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
    use native_code_core::project_appearance::MASCOTS;

    #[test]
    fn every_bot_state_and_avatar_has_its_layers() {
        for state in ["idle", "thinking", "working", "waiting", "blocked", "done"] {
            assert_eq!(state_name(state), state);
        }
        assert_eq!(state_name("needs-you"), "waiting");
        assert_eq!(state_name("anything-else"), "idle");
        for avatar in MASCOTS {
            for state in bot_assets::STATES {
                let layers = bot_assets::layers(avatar, state);
                assert!(!layers.body.is_empty(), "{avatar}/{state} body");
                if !matches!(state, "thinking" | "blocked") {
                    assert!(layers.eyes.is_some(), "{avatar}/{state} eyes");
                }
            }
        }
    }
}
