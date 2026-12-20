//! Bot avatars: Bloub-grade animated mascots, ported natively to GPUI.
//!
//! The avatar system of [Bloub](https://github.com/meowsora/bloub) (MIT,
//! Copyright (c) 2026 Jérémy Perret / MeowSora; adapts Bloub v0.7.0) is ported
//! from React/TypeScript to native Rust + GPUI — no webview, no React runtime.
//! The catalog, contour math, eye projection, states and tint live in
//! [`native_code_core::bloub`]; this module renders them.
//!
//! Two avatar styles share one pipeline:
//! - **Flat** ([`BloubAvatar::Flat`]): the 14 body shapes painted as generated
//!   SVG contour masks (64-sample radial profiles → Catmull-Rom path) with
//!   vector capsule eyes projected through the 3D gaze math.
//! - **Plush** ([`BloubAvatar::Plush`]): the 6 characters' real WebP body
//!   textures, decoded once, recolored per bot color with Bloub's tint ramp
//!   and cached as [`RenderImage`]s, plus the same vector eyes.
//!
//! Like the P0 system it replaces, every SVG layer is generated at its
//! resting pose and cached by content in GPUI's sprite atlas; the shared
//! [`crate::pulse`] clock animates the pose through transformation matrices
//! (bob, breath, blink, badge pop, shake) without re-rasterising vectors per
//! frame. Reduced motion and `still` lists draw the resting pose and lease no
//! clock. Bot lifecycle status maps to Bloub states through
//! [`flat_state_for_status`] / [`plush_state_for_status`].
//!
//! Port limits (documented in the PR): eyes are vector capsules rather than
//! the original textured WebP strips, because GPUI's `paint_image` has no
//! transform matrix and textured eyes could not rotate with the gaze
//! projection; continuous gaze drift is approximated by a subtle whole-avatar
//! sway instead of per-eye projection updates, keeping the sprite cache
//! stable; the eye-fit iterative solver and the WebGL `warp` transition are
//! not ported.

use gpui::{
    AnyElement, App, Bounds, Global, Hsla, Pixels, RenderImage, SharedString, TransformationMatrix,
    Window, canvas, point, prelude::*, px, radians, rgb, size,
};
use native_code_core::bloub::{
    BloubAvatar, DotRender, Expression, EyeCfg, FlatState, HeadGaze, NOTIF_BLUE, NotifBadge,
    PlushCharacterId, PlushState, Pose, ShapeId, Silhouette, apply_tint, asleep_face, blink_scale,
    capsule_path, closed_path, default_bloub_avatar, eye_poses, eye_visibility, failed_face,
    failed_shake, flat_state_for_status, liveliness, plush_state_for_status, pop_curve,
    resolve_bloub_avatar, sleep_zs, thinking_dots, tint_ramp,
};
use native_code_core::project_appearance::bot_color;
use std::collections::HashMap;
use std::sync::Arc;

use super::bloub_assets;

/// Half-extent of the shared SVG viewBox in Bloub body-radius units. The body
/// rests at radius 1; the margin leaves room for the notification badge, the
/// thinking dots above a plush head and the exclamation marks.
const VIEWBOX_HALF: f32 = 1.35;

/// Ink color for eyes, dots and marks — near-black, readable on both dark and
/// light surfaces because the body behind it carries the color.
const INK: u32 = 0x151515;

// ---------------------------------------------------------------------------
// Plush body texture cache
// ---------------------------------------------------------------------------

/// Cache of decoded and tinted plush body textures, keyed by
/// `(body_file, color)`. Each entry is built once: WebP decode → tint ramp →
/// BGRA frame → [`RenderImage`].
#[derive(Default)]
struct PlushTextureCache {
    images: HashMap<(String, u32), Option<Arc<RenderImage>>>,
}
impl Global for PlushTextureCache {}

/// The tinted body texture for a plush character, decoded and cached on first
/// use. Returns `None` when the asset is missing or fails to decode; callers
/// fall back to the flat vector body so a missing asset never breaks a bot.
fn plush_body_image(file: &str, color: u32, cx: &mut App) -> Option<Arc<RenderImage>> {
    let key = (file.to_string(), color);
    if let Some(cached) = cx.default_global::<PlushTextureCache>().images.get(&key) {
        return cached.clone();
    }
    let image = build_plush_image(file, color, cx);
    cx.default_global::<PlushTextureCache>()
        .images
        .insert(key, image.clone());
    image
}

/// Decode the embedded WebP body, recolor it with the tint ramp for `color`
/// and wrap it as a [`RenderImage`]. Runs once per `(file, color)`.
fn build_plush_image(file: &str, color: u32, _cx: &App) -> Option<Arc<RenderImage>> {
    let bytes = bloub_assets::body_bytes(file)?;
    let decoder =
        image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::WebP)
            .into_decoder()
            .ok()?;
    let mut rgba = image::DynamicImage::from_decoder(decoder)
        .ok()?
        .into_rgba8();
    let ramp = tint_ramp(color);
    apply_tint(rgba.as_mut(), &ramp);
    // GPUI frames are BGRA: swap red and blue like decode_static_image does.
    for pixel in rgba.as_mut().as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let frame = image::Frame::new(rgba);
    Some(Arc::new(RenderImage::new(smallvec::SmallVec::from_elem(
        frame, 1,
    ))))
}

// ---------------------------------------------------------------------------
// SVG layer generation (cached by content in the sprite atlas)
// ---------------------------------------------------------------------------

/// Wrap layer content in the shared viewBox. All layers share one coordinate
/// space — Bloub body-radius units centered at the origin — so a single pose
/// matrix poses body, eyes, dots and badge together.
fn svg_doc(content: &str) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{:-.2} {:-.2} {:-.2} {:-.2}\">{content}</svg>",
        -VIEWBOX_HALF,
        -VIEWBOX_HALF,
        VIEWBOX_HALF * 2.0,
        VIEWBOX_HALF * 2.0,
    )
}

/// The body outline as a filled SVG path: the silhouette's 64 projected
/// points smoothed into a closed Catmull-Rom curve.
fn body_svg(sil: &Silhouette) -> String {
    let points = sil.to_points(1.0);
    svg_doc(&format!(
        "<path d=\"{}\" fill=\"#000\"/>",
        closed_path(&points)
    ))
}

/// Apply an eye's resting `tilt` (degrees) to its projected local axes, the
/// same rotation `projectEyes` applies before fitting.
fn apply_tilt(cfg: &EyeCfg, a: f32, b: f32, c: f32, d: f32) -> (f32, f32, f32, f32) {
    let phi = cfg.tilt.to_radians();
    let (cp, sp) = (phi.cos(), phi.sin());
    (
        a * cp + c * sp,
        b * cp + d * sp,
        -a * sp + c * cp,
        -b * sp + d * cp,
    )
}

/// One eye as an SVG group: the capsule path in local space, positioned by
/// the projected matrix. `open` scales the capsule height for the blink;
/// `alpha` fades the far eye out.
fn eye_group(cfg: &EyeCfg, matrix: [f32; 6], open: f32, alpha: f32) -> String {
    let [a, b, c, d, x, y] = matrix;
    let h = cfg.h * open;
    if h <= 0.001 || alpha <= 0.01 {
        return String::new();
    }
    format!(
        "<g transform=\"matrix({a:.4} {b:.4} {c:.4} {d:.4} {x:.4} {y:.4})\" opacity=\"{alpha:.3}\">\
         <path d=\"{}\" fill=\"#000\"/></g>",
        capsule_path(cfg.w, h)
    )
}

/// Both eyes of a pose, projected through the 3D gaze math at the pose's
/// resting orientation plus `gaze_offset` (used for the failed head-shake).
/// Returns the SVG layer and the eye line's vertical center (Bloub units) so
/// the blink can scale around the eyes rather than the avatar center.
fn eyes_svg(pose: &Pose, gaze_offset: HeadGaze, lid: f32) -> (String, f32) {
    let gaze = HeadGaze {
        yaw: pose.gaze.yaw + gaze_offset.yaw,
        pitch: pose.gaze.pitch + gaze_offset.pitch,
        roll: pose.gaze.roll + gaze_offset.roll,
    };
    let projected = eye_poses(&gaze, 1.0, pose.split);
    let mut content = String::new();
    let mut line_y = 0.0;
    let mut count = 0.0;
    for (i, e) in projected.iter().enumerate() {
        let visibility = eye_visibility(e.depth);
        if visibility <= 0.01 {
            continue;
        }
        let cfg = pose.eyes[i];
        let open = blink_scale(lid.min(cfg.open));
        let (a, b, c, d) = apply_tilt(&cfg, e.a, e.b, e.c, e.d);
        // The blink compresses the local y axis.
        let (b, d) = (b * open, d * open);
        content.push_str(&eye_group(
            &cfg,
            [a, b, c, d, e.x + pose.off_x, e.y + pose.off_y],
            1.0,
            pose.eye_alpha * visibility,
        ));
        line_y += e.y;
        count += 1.0;
    }
    let line = if count > 0.0 { line_y / count } else { 0.0 };
    (svg_doc(&content), line)
}

/// Particle dots (thinking pulses, exclamation tear) as filled circles.
fn dots_svg(dots: &[DotRender], off_x: f32, off_y: f32) -> String {
    let mut content = String::new();
    for dot in dots {
        if dot.opacity <= 0.01 || dot.r <= 0.0005 {
            continue;
        }
        content.push_str(&format!(
            "<circle cx=\"{:.4}\" cy=\"{:.4}\" r=\"{:.4}\" fill=\"#000\" opacity=\"{:.3}\"/>",
            dot.x + off_x,
            dot.y + off_y,
            dot.r,
            dot.opacity,
        ));
    }
    svg_doc(&content)
}

/// The notification badge: a filled circle in Bloub's notification blue with
/// a cutout ring that separates it from the body.
fn badge_svg(notif: &NotifBadge, off_x: f32, off_y: f32) -> String {
    let x = notif.x + off_x;
    let y = notif.y + off_y;
    svg_doc(&format!(
        "<circle cx=\"{x:.4}\" cy=\"{y:.4}\" r=\"{:.4}\" fill=\"#000\"/>\
         <circle cx=\"{x:.4}\" cy=\"{y:.4}\" r=\"{:.4}\" fill=\"#000\"/>",
        notif.notch, notif.r,
    ))
}

/// Floating "Z" marks for the plush asleep state, as stroked text-like paths
/// (two strokes per Z keeps them readable at small sizes without a font).
fn zs_svg(zs: &[native_code_core::bloub::SleepZ]) -> String {
    let mut content = String::new();
    for z in zs {
        let s = z.size;
        content.push_str(&format!(
            "<path d=\"M{:.4} {:.4} L{:.4} {:.4} L{:.4} {:.4} L{:.4} {:.4}\" \
             stroke=\"#000\" stroke-width=\"{:.4}\" fill=\"none\" \
             stroke-linecap=\"round\" stroke-linejoin=\"round\" opacity=\"{:.3}\"/>",
            z.x - s / 2.0,
            z.y - s / 2.0,
            z.x + s / 2.0,
            z.y - s / 2.0,
            z.x - s / 2.0,
            z.y + s / 2.0,
            z.x + s / 2.0,
            z.y + s / 2.0,
            s * 0.18,
            z.opacity,
        ));
    }
    svg_doc(&content)
}

// ---------------------------------------------------------------------------
// Pose sampling on the shared pulse clock
// ---------------------------------------------------------------------------

/// The animation rate a state needs: smooth for continuous motion, half for
/// small steps.
fn rate_for_flat(state: FlatState) -> crate::pulse::Rate {
    match state {
        FlatState::Thinking | FlatState::Notify | FlatState::Alert | FlatState::Sleep => {
            crate::pulse::Rate::Smooth
        }
        _ => crate::pulse::Rate::Half,
    }
}

fn rate_for_plush(state: PlushState) -> crate::pulse::Rate {
    match state {
        PlushState::Thinking | PlushState::Notify | PlushState::Failed | PlushState::Asleep => {
            crate::pulse::Rate::Smooth
        }
        _ => crate::pulse::Rate::Half,
    }
}

/// A pose transform: offset in pixels, scale and rotation around `center`.
struct PoseTransform {
    dx: f32,
    dy: f32,
    sx: f32,
    sy: f32,
    rot: f32,
}

impl PoseTransform {
    fn resting() -> Self {
        Self {
            dx: 0.0,
            dy: 0.0,
            sx: 1.0,
            sy: 1.0,
            rot: 0.0,
        }
    }

    /// Build the GPUI matrix: rotate + scale around `center`, then offset.
    fn matrix(&self, center: gpui::Point<Pixels>, scale_factor: f32) -> TransformationMatrix {
        let offset = point(px(self.dx), px(self.dy));
        TransformationMatrix::unit()
            .translate(center.scale(scale_factor) + offset.scale(scale_factor))
            .rotate(radians(self.rot))
            .scale(size(self.sx, self.sy))
            .translate(center.scale(-scale_factor))
    }

    /// The same pose scaled vertically around a line at `line_y` Bloub units
    /// below center — used to blink the eyes around the eye line.
    fn matrix_around_line(
        &self,
        center: gpui::Point<Pixels>,
        scale_factor: f32,
        line_y: f32,
        unit_px: f32,
        sy: f32,
    ) -> TransformationMatrix {
        let pivot = point(
            px(center.x.as_f32()),
            px(center.y.as_f32() + line_y * unit_px),
        );
        let offset = point(px(self.dx), px(self.dy));
        TransformationMatrix::unit()
            .translate(pivot.scale(scale_factor) + offset.scale(scale_factor))
            .rotate(radians(self.rot))
            .scale(size(self.sx, sy))
            .translate(pivot.scale(-scale_factor))
    }
}

/// Sample the idle liveliness (bob, breath, blink, sway) at `t` seconds for a
/// resting avatar. `phase` desynchronizes bots so a rail of them does not
/// pulse in lockstep.
fn idle_transform(t: f32, phase: f32, side: f32) -> (PoseTransform, f32) {
    let life = liveliness(t + phase * 7.3, 1.0, true);
    let wave = (t * 2.2 + phase).sin();
    let transform = PoseTransform {
        dx: side * 0.012 * (t * 1.6 + phase).sin() + life.drift_x * side,
        dy: life.drift_y * side,
        sx: 1.0,
        sy: life.breath * (1.0 + wave * 0.022),
        // The continuous gaze drift becomes a subtle whole-avatar sway; the
        // per-eye projection stays at its cached resting pose. liveliness
        // reports degrees; the matrix takes radians.
        rot: (life.d_roll * 0.3 + life.d_yaw * 0.05).to_radians(),
    };
    (transform, life.lid)
}

// ---------------------------------------------------------------------------
// Flat avatar painting
// ---------------------------------------------------------------------------

/// Paint a flat Bloub avatar: vector contour body, projected capsule eyes,
/// state dots and the notification badge, posed on the shared pulse clock.
#[allow(clippy::too_many_arguments)]
fn paint_flat(
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
    shape: ShapeId,
    color: u32,
    status: &str,
    still: bool,
    expression: &Expression,
) {
    let state = flat_state_for_status(status);
    let rate = rate_for_flat(state);
    let animate = !still && crate::pulse::request(rate, window, cx);
    let t = if animate {
        crate::pulse::elapsed(cx).as_secs_f32()
    } else {
        0.0
    };
    let phase = shape
        .id()
        .encode_utf16()
        .fold(0u32, |h, c| h.wrapping_mul(131).wrapping_add(u32::from(c))) as f32
        / u32::MAX as f32
        * std::f32::consts::TAU;
    let side = bounds.size.width.as_f32();

    // Sample the state pose. States with `base_body` keep the selected shape;
    // the rest replace the silhouette (dots, exclamation bars, sleep dot).
    let mut pose = state.pose(t);
    if state.base_body() {
        pose.sil.radii = shape.radii();
    }
    if state.base_face() {
        pose.gaze = expression.gaze;
        pose.split = expression.split;
        pose.eyes = expression.eyes;
    }

    // Pose transform: idle liveliness for resting states, state-specific
    // motion otherwise.
    let (transform, lid) = match state {
        FlatState::Idle => idle_transform(t, phase, side),
        FlatState::Wink | FlatState::Wide => {
            let (mut tr, lid) = idle_transform(t, phase, side);
            tr.rot += 0.04 * (t * 1.8 + phase).sin();
            (tr, lid)
        }
        FlatState::Notify => {
            let (mut tr, lid) = idle_transform(t, phase, side);
            tr.rot += 0.05 * (t * 1.5 + phase).sin();
            (tr, lid)
        }
        FlatState::Thinking => (PoseTransform::resting(), 1.0),
        FlatState::Alert => {
            // The bar itself shakes in the pose; add a small rattle.
            (
                PoseTransform {
                    rot: 0.03 * (t * 9.0 + phase).sin(),
                    ..PoseTransform::resting()
                },
                1.0,
            )
        }
        FlatState::Exclaim => (PoseTransform::resting(), 1.0),
        FlatState::Sleep => (PoseTransform::resting(), 1.0),
    };

    let center = bounds.center();
    let scale_factor = window.scale_factor();
    // Pixels per Bloub unit: the viewBox spans 2 * VIEWBOX_HALF units across
    // the bounds.
    let unit_px = side / (VIEWBOX_HALF * 2.0);
    let body_color: Hsla = rgb(if color == 0 {
        bot_color(shape.id())
    } else {
        color
    })
    .into();
    let ink: Hsla = rgb(INK).into();

    // Body (skip when the state hides it behind dots, e.g. thinking's side
    // dots still show the middle dot as the body).
    if pose.body_alpha > 0.01 {
        let key = SharedString::from(format!("bloub/flat/{}/{}/body", shape.id(), state.id()));
        let svg = body_svg(&pose.sil);
        let _ = window.paint_svg(
            bounds,
            key,
            Some(svg.as_bytes()),
            transform.matrix(center, scale_factor),
            body_color.opacity(pose.body_alpha),
            cx,
        );
    }

    // Dots behind the body (none of the ported states use this yet, but the
    // pose carries the flag for burst-style states).
    if pose.dots_behind && !pose.dots.is_empty() {
        let key = SharedString::from(format!(
            "bloub/flat/{}/{}/dots-back",
            shape.id(),
            state.id()
        ));
        let svg = dots_svg(&pose.dots, pose.off_x, pose.off_y);
        let _ = window.paint_svg(
            bounds,
            key,
            Some(svg.as_bytes()),
            transform.matrix(center, scale_factor),
            ink,
            cx,
        );
    }

    // Eyes, blinking around the eye line.
    if pose.eye_alpha > 0.01 {
        let (svg, line_y) = eyes_svg(
            &pose,
            HeadGaze {
                yaw: 0.0,
                pitch: 0.0,
                roll: 0.0,
            },
            lid,
        );
        if !svg.is_empty() {
            let key = SharedString::from(format!(
                "bloub/flat/{}/{}/{}/eyes",
                shape.id(),
                state.id(),
                expression.id
            ));
            let _ = window.paint_svg(
                bounds,
                key,
                Some(svg.as_bytes()),
                transform.matrix_around_line(center, scale_factor, line_y, unit_px, 1.0),
                ink.opacity(pose.eye_alpha),
                cx,
            );
        }
    }

    // Dots in front of the body.
    if !pose.dots_behind && !pose.dots.is_empty() {
        let key = SharedString::from(format!("bloub/flat/{}/{}/dots", shape.id(), state.id()));
        let svg = dots_svg(&pose.dots, pose.off_x, pose.off_y);
        let _ = window.paint_svg(
            bounds,
            key,
            Some(svg.as_bytes()),
            transform.matrix(center, scale_factor),
            ink,
            cx,
        );
    }

    // Notification badge: blue fill with a body-colored cutout ring, popping
    // in on the shared pop curve.
    if let Some(notif) = pose.notif {
        let pop = if animate { pop_curve(t) } else { 1.0 };
        let badge = NotifBadge {
            r: notif.r * pop,
            notch: notif.notch * pop,
            ..notif
        };
        let key = SharedString::from(format!("bloub/flat/{}/{}/badge", shape.id(), state.id()));
        let svg = badge_svg(&badge, pose.off_x, pose.off_y);
        // Cutout ring first (body color), then the blue badge.
        let _ = window.paint_svg(
            bounds,
            key.clone(),
            Some(svg.as_bytes()),
            transform.matrix(center, scale_factor),
            body_color,
            cx,
        );
        let blue: Hsla = rgb(NOTIF_BLUE).into();
        let badge_only = svg_doc(&format!(
            "<circle cx=\"{:.4}\" cy=\"{:.4}\" r=\"{:.4}\" fill=\"#000\"/>",
            badge.x + pose.off_x,
            badge.y + pose.off_y,
            badge.r,
        ));
        let _ = window.paint_svg(
            bounds,
            SharedString::from(format!(
                "bloub/flat/{}/{}/badge-dot",
                shape.id(),
                state.id()
            )),
            Some(badge_only.as_bytes()),
            transform.matrix(center, scale_factor),
            blue,
            cx,
        );
    }
}

// ---------------------------------------------------------------------------
// Plush avatar painting
// ---------------------------------------------------------------------------

/// Paint a plush Bloub character: the real WebP body texture (tinted and
/// cached) with vector capsule eyes, thinking dots, Zs and the notification
/// badge, posed on the shared pulse clock.
#[allow(clippy::too_many_arguments)]
fn paint_plush(
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
    character: PlushCharacterId,
    color: u32,
    status: &str,
    still: bool,
    expression: &Expression,
) {
    let cat = character.character();
    let state = plush_state_for_status(status);
    let rate = rate_for_plush(state);
    let animate = !still && crate::pulse::request(rate, window, cx);
    let t = if animate {
        crate::pulse::elapsed(cx).as_secs_f32()
    } else {
        0.0
    };
    let phase = cat
        .id
        .encode_utf16()
        .fold(0u32, |h, c| h.wrapping_mul(131).wrapping_add(u32::from(c))) as f32
        / u32::MAX as f32
        * std::f32::consts::TAU;
    let side = bounds.size.width.as_f32();
    let tint = if color == 0 { cat.ink } else { color };

    // Resolve the face for the state: the character's default face, the
    // picked expression, or a state-supplied face (asleep/failed).
    let base_face = if state == PlushState::Idle {
        *expression
    } else {
        cat.face
    };
    let (face, gaze_offset) = match state {
        PlushState::Asleep => (
            asleep_face(),
            HeadGaze {
                yaw: 0.0,
                pitch: 0.0,
                roll: 0.0,
            },
        ),
        PlushState::Failed => (
            failed_face(&base_face),
            HeadGaze {
                yaw: if animate { failed_shake(t) } else { 0.0 },
                pitch: 0.0,
                roll: 0.0,
            },
        ),
        PlushState::Wink => {
            let mut pose = FlatState::Wink.pose(0.0);
            pose.gaze = cat.face.gaze;
            (
                expression_from_pose(&pose, cat.face.id),
                HeadGaze {
                    yaw: 0.0,
                    pitch: 0.0,
                    roll: 0.0,
                },
            )
        }
        PlushState::Wide => {
            let pose = FlatState::Wide.pose(0.0);
            (
                expression_from_pose(&pose, cat.face.id),
                HeadGaze {
                    yaw: 0.0,
                    pitch: 0.0,
                    roll: 0.0,
                },
            )
        }
        PlushState::Notify => {
            let pose = FlatState::Notify.pose(if animate { t } else { 0.9 });
            (
                expression_from_pose(&pose, cat.face.id),
                HeadGaze {
                    yaw: 0.0,
                    pitch: 0.0,
                    roll: 0.0,
                },
            )
        }
        _ => (
            base_face,
            HeadGaze {
                yaw: 0.0,
                pitch: 0.0,
                roll: 0.0,
            },
        ),
    };

    // Pose transform.
    let (transform, lid) = match state {
        PlushState::Failed => (
            PoseTransform {
                rot: 0.04 * (t * 8.0 + phase).sin(),
                ..PoseTransform::resting()
            },
            1.0,
        ),
        PlushState::Asleep => {
            let life = liveliness(t + phase * 7.3, 0.15, false);
            (
                PoseTransform {
                    sy: life.breath,
                    ..PoseTransform::resting()
                },
                1.0,
            )
        }
        PlushState::Thinking => {
            let (mut tr, lid) = idle_transform(t, phase, side);
            tr.dy -= side * 0.02 * (t * 4.2 + phase).sin().abs();
            (tr, lid)
        }
        _ => idle_transform(t, phase, side),
    };

    let center = bounds.center();
    let scale_factor = window.scale_factor();
    let unit_px = side / (VIEWBOX_HALF * 2.0);
    let ink: Hsla = rgb(INK).into();

    // Body: the tinted WebP texture. paint_image has no transform matrix, so
    // the pose is applied through the image bounds (offset + breath scale).
    // The body texture maps Bloub's full 316-unit viewBox (HALF_VIEWBOX=158 at
    // BODY_RADIUS=100); our vector viewBox spans 2*VIEWBOX_HALF units. Scale
    // the texture so the character body matches the vector body size.
    let texture_units = 3.16; // HALF_VIEWBOX * 2 / BODY_RADIUS
    let texture_side = side * texture_units / (VIEWBOX_HALF * 2.0);
    let body_bounds = Bounds {
        origin: point(
            px(center.x.as_f32() - texture_side / 2.0 + transform.dx),
            px(center.y.as_f32() - texture_side / 2.0 + transform.dy),
        ),
        size: size(
            px(texture_side * transform.sx),
            px(texture_side * transform.sy),
        ),
    };
    if let Some(image) = plush_body_image(cat.body_file, tint, cx) {
        let _ = window.paint_image(
            bounds,
            body_bounds,
            gpui::Corners::default(),
            image,
            0,
            false,
        );
    } else {
        // Fallback: a missing texture never breaks a bot — paint the
        // character's shape as a flat vector body in its ink color.
        let sil = Silhouette {
            radii: cat.shape.radii(),
            ..Silhouette::circle(1.0)
        };
        let svg = body_svg(&sil);
        let key = SharedString::from(format!("bloub/plush/{}/body-fallback", cat.id));
        let body_color: Hsla = rgb(tint).into();
        let _ = window.paint_svg(
            bounds,
            key,
            Some(svg.as_bytes()),
            transform.matrix(center, scale_factor),
            body_color,
            cx,
        );
    }

    // Eyes (vector capsules projected through the gaze math).
    let pose = Pose {
        sil: Silhouette::circle(1.0),
        off_x: 0.0,
        off_y: 0.0,
        gaze: face.gaze,
        split: face.split,
        eyes: face.eyes,
        eye_alpha: 1.0,
        body_alpha: 1.0,
        dots: Vec::new(),
        notif: None,
        dots_behind: false,
    };
    let (svg, line_y) = eyes_svg(&pose, gaze_offset, lid);
    if !svg.is_empty() {
        let key = SharedString::from(format!("bloub/plush/{}/{}/eyes", cat.id, state.id()));
        let _ = window.paint_svg(
            bounds,
            key,
            Some(svg.as_bytes()),
            transform.matrix_around_line(center, scale_factor, line_y, unit_px, 1.0),
            ink,
            cx,
        );
    }

    // Thinking dots above the head.
    if state == PlushState::Thinking {
        let visibility = if animate { (t / 0.3).min(1.0) } else { 1.0 };
        let dots = thinking_dots(t, visibility);
        if !dots.is_empty() {
            let svg = dots_svg(&dots, 0.0, 0.0);
            let key = SharedString::from(format!("bloub/plush/{}/thinking-dots", cat.id));
            let dot_color: Hsla = rgb(cat.ink).into();
            let _ = window.paint_svg(
                bounds,
                key,
                Some(svg.as_bytes()),
                transform.matrix(center, scale_factor),
                dot_color,
                cx,
            );
        }
    }

    // Floating Zs while asleep.
    if state == PlushState::Asleep {
        let visibility = if animate { (t / 0.3).min(1.0) } else { 1.0 };
        let zs = sleep_zs(t, visibility);
        if !zs.is_empty() {
            let svg = zs_svg(&zs);
            let key = SharedString::from(format!("bloub/plush/{}/zs", cat.id));
            let _ = window.paint_svg(
                bounds,
                key,
                Some(svg.as_bytes()),
                transform.matrix(center, scale_factor),
                ink,
                cx,
            );
        }
    }

    // Notification badge.
    if state == PlushState::Notify {
        let pop = if animate { pop_curve(t) } else { 1.0 };
        let angle = native_code_core::bloub::NOTIF_ANGLE.to_radians();
        let badge = NotifBadge {
            x: angle.cos() * native_code_core::bloub::NOTIF_DIST,
            y: angle.sin() * native_code_core::bloub::NOTIF_DIST,
            r: native_code_core::bloub::NOTIF_R * pop,
            notch: (native_code_core::bloub::NOTIF_R + native_code_core::bloub::NOTIF_MARGIN) * pop,
        };
        let svg = badge_svg(&badge, 0.0, 0.0);
        let key = SharedString::from(format!("bloub/plush/{}/badge", cat.id));
        let body_color: Hsla = rgb(tint).into();
        let _ = window.paint_svg(
            bounds,
            key,
            Some(svg.as_bytes()),
            transform.matrix(center, scale_factor),
            body_color,
            cx,
        );
        let blue: Hsla = rgb(NOTIF_BLUE).into();
        let badge_only = svg_doc(&format!(
            "<circle cx=\"{:.4}\" cy=\"{:.4}\" r=\"{:.4}\" fill=\"#000\"/>",
            badge.x, badge.y, badge.r,
        ));
        let _ = window.paint_svg(
            bounds,
            SharedString::from(format!("bloub/plush/{}/badge-dot", cat.id)),
            Some(badge_only.as_bytes()),
            transform.matrix(center, scale_factor),
            blue,
            cx,
        );
    }
}

/// Build an [`Expression`] from a flat state's pose face, keeping the
/// character's face id for cache keys.
fn expression_from_pose(pose: &Pose, id: &'static str) -> Expression {
    Expression {
        id,
        gaze: pose.gaze,
        split: pose.split,
        eyes: pose.eyes,
    }
}

// ---------------------------------------------------------------------------
// Public API (signatures unchanged from the P0 system)
// ---------------------------------------------------------------------------

/// Paints one avatar inside `bounds`. `still` skips the pulse clock (used in
/// static lists and under reduced motion). The mascot `name` resolves through
/// [`resolve_bloub_avatar`]: current and legacy ids map to their Bloub
/// equivalents, explicit `flat:`/`plush:` ids pick a style directly, an
/// optional `~<expression>` suffix (see
/// [`native_code_core::project_appearance::split_mascot_expression`]) picks
/// the resting face, and an unknown name gets a deterministic plush character
/// from [`default_bloub_avatar`].
pub(crate) fn paint(
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
    name: &str,
    color: u32,
    status: &str,
    still: bool,
) {
    let (avatar_id, expression_id) =
        native_code_core::project_appearance::split_mascot_expression(name);
    let avatar = resolve_bloub_avatar(avatar_id).unwrap_or_else(|| default_bloub_avatar(avatar_id));
    let expression = expression_id
        .and_then(native_code_core::bloub::ExpressionId::from_id)
        .unwrap_or(native_code_core::bloub::ExpressionId::Neutral)
        .expression();
    match avatar {
        BloubAvatar::Flat(shape) => {
            paint_flat(bounds, window, cx, shape, color, status, still, &expression)
        }
        BloubAvatar::Plush(character) => paint_plush(
            bounds,
            window,
            cx,
            character,
            color,
            status,
            still,
            &expression,
        ),
    }
}

/// Paints one avatar with a chosen resting `expression` (used by the
/// appearance picker's preview).
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_with_expression(
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
    name: &str,
    color: u32,
    status: &str,
    still: bool,
    expression: &Expression,
) {
    let avatar = resolve_bloub_avatar(name).unwrap_or_else(|| default_bloub_avatar(name));
    match avatar {
        BloubAvatar::Flat(shape) => {
            paint_flat(bounds, window, cx, shape, color, status, still, expression)
        }
        BloubAvatar::Plush(character) => paint_plush(
            bounds, window, cx, character, color, status, still, expression,
        ),
    }
}

pub(crate) fn avatar(name: &str, color: u32, status: &str, side: f32, still: bool) -> AnyElement {
    let name = name.to_string();
    let status = status.to_string();
    canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            paint(bounds, window, cx, &name, color, &status, still);
        },
    )
    .size(px(side))
    .flex_shrink_0()
    .into_any_element()
}

/// An avatar element with a chosen resting expression, for the picker preview.
pub(crate) fn avatar_with_expression(
    name: &str,
    color: u32,
    status: &str,
    side: f32,
    still: bool,
    expression: Expression,
) -> AnyElement {
    let name = name.to_string();
    let status = status.to_string();
    canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            paint_with_expression(
                bounds,
                window,
                cx,
                &name,
                color,
                &status,
                still,
                &expression,
            );
        },
    )
    .size(px(side))
    .flex_shrink_0()
    .into_any_element()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use native_code_core::bloub::{
        ExpressionId, PlushCharacterId, ShapeId, flat_state_for_status, plush_state_for_status,
    };

    #[test]
    fn every_legacy_and_bloub_id_resolves_and_paints_a_valid_svg() {
        // Every id the catalog resolves must produce well-formed SVG layers
        // for every bot lifecycle status, deterministically.
        for name in [
            "ghost",
            "cat",
            "rocket",
            "brain",
            "star",
            "cloud",
            "egg",
            "book",
            "shield",
            "bunny",
            "blob",
            "mochi",
            "bean",
            "sprout",
            "pebble",
            "puff",
            "invader",
            "robot",
            "skull",
            "crab",
            "mushroom",
            "dino",
            "frog",
            "circle",
            "squircle",
            "capsule",
            "triangle",
            "hexagon",
            "droplet",
            "square",
            "diamond",
            "pentagon",
            "jellyfish",
            "octopus",
            "nexo",
            "vita",
            "cloe",
            "malu",
            "yoshi",
            "fred",
            "flat:ghost",
            "plush:nexo",
        ] {
            let avatar = resolve_bloub_avatar(name).unwrap_or_else(|| panic!("{name} resolves"));
            for status in ["idle", "thinking", "working", "waiting", "blocked", "done"] {
                match avatar {
                    BloubAvatar::Flat(shape) => {
                        let state = flat_state_for_status(status);
                        let mut pose = state.pose(0.0);
                        if state.base_body() {
                            pose.sil.radii = shape.radii();
                        }
                        let body = body_svg(&pose.sil);
                        assert!(body.starts_with("<svg"), "{name}/{status} body svg");
                        assert!(body.contains("<path"), "{name}/{status} body path");
                        assert_eq!(body, body_svg(&pose.sil), "{name}/{status} deterministic");
                        let (eyes, _) = eyes_svg(
                            &pose,
                            HeadGaze {
                                yaw: 0.0,
                                pitch: 0.0,
                                roll: 0.0,
                            },
                            1.0,
                        );
                        assert!(eyes.starts_with("<svg"), "{name}/{status} eyes svg");
                    }
                    BloubAvatar::Plush(character) => {
                        let cat = character.character();
                        assert!(bloub_assets::body_bytes(cat.body_file).is_some());
                        let state = plush_state_for_status(status);
                        assert!(PlushState::ALL.contains(&state));
                    }
                }
            }
        }
    }

    #[test]
    fn unknown_names_fall_back_to_a_deterministic_plush_character() {
        let a = resolve_bloub_avatar("totally-unknown")
            .unwrap_or_else(|| default_bloub_avatar("totally-unknown"));
        let b = resolve_bloub_avatar("totally-unknown")
            .unwrap_or_else(|| default_bloub_avatar("totally-unknown"));
        assert_eq!(a, b, "the fallback is deterministic");
        assert!(matches!(a, BloubAvatar::Plush(_)));
    }

    #[test]
    fn body_svg_is_a_closed_path_in_the_shared_viewbox() {
        for shape in ShapeId::ALL {
            let sil = Silhouette {
                radii: shape.radii(),
                ..Silhouette::circle(1.0)
            };
            let svg = body_svg(&sil);
            assert!(svg.contains(&format!("viewBox=\"{:-.2}", -VIEWBOX_HALF)));
            assert!(svg.contains('Z'), "{} closes the contour", shape.id());
        }
    }

    #[test]
    fn eyes_svg_projects_both_eyes_and_reports_the_eye_line() {
        let expression = ExpressionId::Neutral.expression();
        let pose = Pose {
            sil: Silhouette::circle(1.0),
            off_x: 0.0,
            off_y: 0.0,
            gaze: expression.gaze,
            split: expression.split,
            eyes: expression.eyes,
            eye_alpha: 1.0,
            body_alpha: 1.0,
            dots: Vec::new(),
            notif: None,
            dots_behind: false,
        };
        let (svg, line_y) = eyes_svg(
            &pose,
            HeadGaze {
                yaw: 0.0,
                pitch: 0.0,
                roll: 0.0,
            },
            1.0,
        );
        assert_eq!(svg.matches("<g transform=").count(), 2, "two eye groups");
        assert!(line_y.is_finite());
        // A closed lid flattens the capsules.
        let (closed, _) = eyes_svg(
            &pose,
            HeadGaze {
                yaw: 0.0,
                pitch: 0.0,
                roll: 0.0,
            },
            0.0,
        );
        assert_ne!(svg, closed, "the blink changes the eyes layer");
    }

    #[test]
    fn eyes_svg_hides_the_far_eye_when_turned_away() {
        let expression = ExpressionId::Neutral.expression();
        let pose = Pose {
            sil: Silhouette::circle(1.0),
            off_x: 0.0,
            off_y: 0.0,
            gaze: HeadGaze {
                yaw: 85.0,
                pitch: 0.0,
                roll: 0.0,
            },
            split: expression.split,
            eyes: expression.eyes,
            eye_alpha: 1.0,
            body_alpha: 1.0,
            dots: Vec::new(),
            notif: None,
            dots_behind: false,
        };
        let (svg, _) = eyes_svg(
            &pose,
            HeadGaze {
                yaw: 0.0,
                pitch: 0.0,
                roll: 0.0,
            },
            1.0,
        );
        assert!(
            svg.matches("<g transform=").count() < 2,
            "the far eye fades out at extreme yaw"
        );
    }

    #[test]
    fn dots_svg_skips_invisible_particles() {
        let dots = vec![
            DotRender {
                x: 0.0,
                y: 0.0,
                r: 0.1,
                opacity: 1.0,
            },
            DotRender {
                x: 0.5,
                y: 0.0,
                r: 0.1,
                opacity: 0.0,
            },
            DotRender {
                x: -0.5,
                y: 0.0,
                r: 0.0,
                opacity: 1.0,
            },
        ];
        let svg = dots_svg(&dots, 0.0, 0.0);
        assert_eq!(svg.matches("<circle").count(), 1, "only the visible dot");
    }

    #[test]
    fn badge_svg_draws_the_cutout_and_the_badge() {
        let badge = NotifBadge {
            x: 0.7,
            y: -0.7,
            r: 0.15,
            notch: 0.2,
        };
        let svg = badge_svg(&badge, 0.0, 0.0);
        assert_eq!(svg.matches("<circle").count(), 2, "cutout ring plus badge");
    }

    #[test]
    fn zs_svg_draws_each_z_as_a_stroked_path() {
        let zs = sleep_zs(1.5, 1.0);
        assert!(!zs.is_empty());
        let svg = zs_svg(&zs);
        assert_eq!(svg.matches("<path").count(), zs.len());
        assert!(svg.contains("stroke="));
    }

    #[test]
    fn idle_transform_is_deterministic_and_bounded() {
        let (a, lid_a) = idle_transform(2.0, 0.5, 32.0);
        let (b, lid_b) = idle_transform(2.0, 0.5, 32.0);
        assert_eq!(a.dx, b.dx);
        assert_eq!(a.dy, b.dy);
        assert_eq!(a.rot, b.rot);
        assert_eq!(lid_a, lid_b);
        assert!(a.sx > 0.9 && a.sx < 1.1, "breath stays subtle");
        assert!(a.sy > 0.9 && a.sy < 1.1);
        assert!(a.rot.abs() < 0.3, "sway stays subtle");
        assert!((0.0..=1.0).contains(&lid_a));
    }

    #[test]
    fn pose_transform_matrix_rotates_around_the_center() {
        let center = point(px(50.0), px(50.0));
        let transform = PoseTransform {
            dx: 4.0,
            dy: -2.0,
            sx: 1.0,
            sy: 1.0,
            rot: 0.0,
        };
        let matrix = transform.matrix(center, 1.0);
        // A point at the center moves by exactly the offset.
        let moved = matrix.apply(center);
        assert!((moved.x.as_f32() - 54.0).abs() < 1e-3);
        assert!((moved.y.as_f32() - 48.0).abs() < 1e-3);
    }

    #[test]
    fn every_plush_character_has_its_body_texture_embedded() {
        for character in PlushCharacterId::ALL {
            let cat = character.character();
            assert!(
                bloub_assets::body_bytes(cat.body_file).is_some(),
                "{} body texture is embedded",
                cat.id
            );
        }
    }

    #[test]
    fn tint_ramp_recolors_a_gray_pixel_to_the_bot_color() {
        // Mid-gray through the ramp lands near the target hue.
        let ramp = tint_ramp(0xe45206);
        let mid = (native_code_core::bloub::GRAY_MIDPOINT * 255.0) as usize * 3;
        let (r, g, b) = (ramp[mid], ramp[mid + 1], ramp[mid + 2]);
        assert!(r > b, "orange keeps red above blue: {r},{g},{b}");
        assert!(
            r > 0x80,
            "mid-tone stays bright enough to read on dark chrome"
        );
    }

    #[test]
    fn state_mapping_covers_the_bot_lifecycle() {
        // The real lifecycle statuses all map to distinct, sensible states.
        assert_eq!(flat_state_for_status("thinking"), FlatState::Thinking);
        assert_eq!(flat_state_for_status("working"), FlatState::Thinking);
        assert_eq!(flat_state_for_status("waiting"), FlatState::Notify);
        assert_eq!(flat_state_for_status("blocked"), FlatState::Alert);
        assert_eq!(flat_state_for_status("done"), FlatState::Wink);
        assert_eq!(plush_state_for_status("thinking"), PlushState::Thinking);
        assert_eq!(plush_state_for_status("blocked"), PlushState::Failed);
        assert_eq!(plush_state_for_status("done"), PlushState::Wink);
    }
}
