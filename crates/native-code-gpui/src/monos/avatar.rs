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
    AnyElement, App, Bounds, Corners, DevicePixels, Global, Hsla, Pixels, RenderImage,
    SharedString, SvgRenderer, SvgSize, TransformationMatrix, Window, canvas, div, point,
    prelude::*, px, radians, rgb, size,
};
use native_code_core::bloub::{
    BloubAvatar, DotRender, Expression, EyeCfg, FlatState, HeadGaze, NOTIF_BLUE, NotifBadge,
    PlushCharacterId, PlushState, Pose, ShapeId, Silhouette, apply_tint, asleep_face, blink_scale,
    capsule_path, closed_path, default_bloub_avatar, eye_poses, eye_visibility, failed_face,
    failed_shake, liveliness, pop_curve, resolve_bloub_avatar, sleep_zs, thinking_dots, tint_ramp,
};
use native_code_core::project_appearance::bot_color;
use std::cell::Cell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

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

/// Decode the embedded WebP body and recolor it with the tint ramp for `color`.
fn tinted_body(file: &str, color: u32) -> Option<image::RgbaImage> {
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
    Some(rgba)
}

/// The tinted body wrapped as a [`RenderImage`]. Runs once per `(file, color)`.
fn build_plush_image(file: &str, color: u32, _cx: &App) -> Option<Arc<RenderImage>> {
    let mut rgba = tinted_body(file, color)?;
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
// Still picture for system notifications
// ---------------------------------------------------------------------------

/// Side of the picture a notification shows, in pixels: enough for the 48px
/// logo slot of a Windows toast on a 400% display.
const STILL_SIDE: u32 = 192;

/// The Bot's resting avatar as a bitmap: the same body, tint, eyes and
/// expression [`paint`] draws, without motion, rings or badges.
pub(crate) fn still_image(
    mascot: &str,
    color: u32,
    renderer: &SvgRenderer,
) -> Option<image::RgbaImage> {
    let (avatar_id, expression_id) =
        native_code_core::project_appearance::split_mascot_expression(mascot);
    let expression = expression_id
        .and_then(native_code_core::bloub::ExpressionId::from_id)
        .unwrap_or(native_code_core::bloub::ExpressionId::Neutral)
        .expression();
    let mut picture = image::RgbaImage::new(STILL_SIDE, STILL_SIDE);
    let mut pose = FlatState::Idle.pose(0.0);
    pose.gaze = expression.gaze;
    pose.split = expression.split;
    pose.eyes = expression.eyes;
    match resolve_bloub_avatar(avatar_id).unwrap_or_else(|| default_bloub_avatar(avatar_id)) {
        BloubAvatar::Flat(shape) => {
            pose.sil.radii = shape.radii();
            let tint = if color == 0 {
                bot_color(shape.id())
            } else {
                color
            };
            stamp(&mut picture, renderer, &body_svg(&pose.sil), tint)?;
        }
        BloubAvatar::Plush(character) => {
            let cat = character.character();
            let tint = if color == 0 { cat.ink } else { color };
            if let Some(body) = tinted_body(cat.body_file, tint) {
                // The texture spans 3.16 body radii, more than the viewBox.
                let side = (STILL_SIDE as f32 * 3.16 / (VIEWBOX_HALF * 2.0)).round() as u32;
                let body = image::imageops::resize(
                    &body,
                    side,
                    side,
                    image::imageops::FilterType::Triangle,
                );
                let inset = (i64::from(STILL_SIDE) - i64::from(side)) / 2;
                image::imageops::overlay(&mut picture, &body, inset, inset);
            } else {
                let sil = Silhouette {
                    radii: cat.shape.radii(),
                    ..Silhouette::circle(1.0)
                };
                stamp(&mut picture, renderer, &body_svg(&sil), tint)?;
            }
        }
    }
    let gaze = HeadGaze {
        yaw: 0.0,
        pitch: 0.0,
        roll: 0.0,
    };
    stamp(&mut picture, renderer, &eyes_svg(&pose, gaze, 1.0).0, INK)?;
    Some(picture)
}

/// Fill one mask layer with `color` over the picture, like `paint_svg` does.
fn stamp(
    picture: &mut image::RgbaImage,
    renderer: &SvgRenderer,
    svg: &str,
    color: u32,
) -> Option<()> {
    let side = DevicePixels(STILL_SIDE as i32);
    let layer = renderer
        .render_parsed(
            &renderer.parse_svg(svg.as_bytes()).ok()?,
            SvgSize::ExactSize(size(side, side)),
        )
        .ok()?;
    let [_, red, green, blue] = color.to_be_bytes();
    for (pixel, mask) in picture
        .pixels_mut()
        .zip(layer.as_bytes(0)?.as_chunks::<4>().0)
    {
        image::Pixel::blend(pixel, &image::Rgba([red, green, blue, mask[3]]));
    }
    Some(())
}

// ---------------------------------------------------------------------------
// Pose sampling on the shared pulse clock
// ---------------------------------------------------------------------------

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
    /// below center — used to blink the eyes around the eye line. The eye
    /// layer is translated by the cursor gaze offset (in pixels) and scaled
    /// by the blink lid, keeping the cached resting sprite intact.
    fn matrix_eyes(
        &self,
        center: gpui::Point<Pixels>,
        scale_factor: f32,
        line_y: f32,
        unit_px: f32,
        gaze: (f32, f32),
        lid: f32,
    ) -> TransformationMatrix {
        let pivot = point(
            px(center.x.as_f32()),
            px(center.y.as_f32() + line_y * unit_px),
        );
        let sy = if lid < 0.999 {
            blink_scale(lid.clamp(0., 1.))
        } else {
            1.0
        };
        let offset = point(px(self.dx + gaze.0), px(self.dy + gaze.1));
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
// Live avatar states: deterministic motion, cursor gaze and transitions
// ---------------------------------------------------------------------------

/// The live animation state a Bot is in. Coarser than Bloub's flat/plush
/// states: it carries the lifecycle meaning (a done or failed turn plays a
/// short transition and settles back to idle) and decides whether the avatar
/// needs the smooth 30fps or the quiet 15fps clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AvatarMotion {
    Idle,
    Thinking,
    Working,
    Waiting,
    Blocked,
    Error,
    Done,
    Unread,
}

impl AvatarMotion {
    fn base_rate(self) -> crate::pulse::Rate {
        match self {
            Self::Idle | Self::Unread => crate::pulse::Rate::Half,
            _ => crate::pulse::Rate::Smooth,
        }
    }
    fn in_ring(self) -> bool {
        matches!(
            self,
            Self::Thinking | Self::Working | Self::Waiting | Self::Blocked | Self::Unread
        )
    }
}

/// Maps the real Bot lifecycle status onto a live animation state.
pub(crate) fn motion_for_status(status: &str) -> AvatarMotion {
    match status {
        "thinking" => AvatarMotion::Thinking,
        "working" | "responding" | "streaming" => AvatarMotion::Working,
        "waiting" | "needs-you" => AvatarMotion::Waiting,
        "blocked" => AvatarMotion::Blocked,
        "error" | "failed" | "stopped" => AvatarMotion::Error,
        "done" | "completed" => AvatarMotion::Done,
        "unread" | "new" => AvatarMotion::Unread,
        _ => AvatarMotion::Idle,
    }
}

/// State -> animation plan, including the reduced-motion answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AvatarAnimation {
    pub motion: AvatarMotion,
    pub rate: crate::pulse::Rate,
    pub animated: bool,
}

pub(crate) fn animation_for(status: &str, reduce_motion: bool) -> AvatarAnimation {
    let motion = motion_for_status(status);
    AvatarAnimation {
        motion,
        rate: motion.base_rate(),
        animated: !reduce_motion,
    }
}

/// Largest eye-layer travel as a fraction of the avatar's shorter side.
pub(crate) const GAZE_MAX_FRACTION: f32 = 0.06;

/// Deterministic eye-layer offset (in logical pixels) from the cursor's
/// position and the avatar's geometry. Positive x looks right and positive y
/// looks down; the vector is radially clamped inside the face, so a cursor
/// far outside the window can never pull the eyes out of the body.
pub(crate) fn gaze_offset(
    cursor: Option<gpui::Point<Pixels>>,
    bounds: Bounds<Pixels>,
) -> (f32, f32) {
    let Some(cursor) = cursor else {
        return (0., 0.);
    };
    let side = bounds.size.width.as_f32().min(bounds.size.height.as_f32());
    if side <= 0. || !side.is_finite() {
        return (0., 0.);
    }
    let max = side * GAZE_MAX_FRACTION;
    let center = bounds.center();
    let nx = ((cursor.x - center.x).as_f32() / (side * 0.5)).clamp(-1., 1.);
    let ny = ((cursor.y - center.y).as_f32() / (side * 0.5)).clamp(-1., 1.);
    // Smoothstep keeps the sign and eases the eyes into the limited range.
    let ease = |v: f32| v * v * v * (v * (v * 6. - 15.) + 10.);
    let (mut dx, mut dy) = (ease(nx) * max, ease(ny) * max);
    let length = (dx * dx + dy * dy).sqrt();
    if length > max && length > 0. {
        dx *= max / length;
        dy *= max / length;
    }
    (dx, dy)
}

/// Exponential smoothing toward `target`; `dt_secs` is the time since the
/// previous sample. Never overshoots and preserves the direction of travel.
pub(crate) fn smooth_gaze(current: (f32, f32), target: (f32, f32), dt_secs: f32) -> (f32, f32) {
    if !dt_secs.is_finite() || dt_secs <= 0. {
        return current;
    }
    let alpha = 1. - (-dt_secs.clamp(0., 0.25) / 0.085).exp();
    (
        current.0 + (target.0 - current.0) * alpha,
        current.1 + (target.1 - current.1) * alpha,
    )
}

/// How long a state-change or hover hop lasts, and how long the wink/alert
/// expression holds before a finished or failed turn settles to idle.
pub(crate) const HOP_SECS: f32 = 0.55;
pub(crate) const TRANSITION_SECS: f32 = 1.2;

/// A single eased hop envelope: zero at the start and end, peak around the
/// first third, used for hover reactions and state-change bounces.
pub(crate) fn hop_envelope(age: f32) -> f32 {
    if !(0.0..HOP_SECS).contains(&age) {
        return 0.;
    }
    let t = age / HOP_SECS;
    1.8 * (std::f32::consts::PI * t).sin() * (1. - t)
}

fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    1. - (1. - t).powi(3)
}

/// Bloub state shown for a lifecycle motion. `transition_age` is `Some`
/// while a state change is still settling: Done winks and Error alerts during
/// the window, then both ease back to the resting face.
fn flat_state_for_motion(motion: AvatarMotion, transition_age: Option<f32>) -> FlatState {
    match motion {
        AvatarMotion::Idle | AvatarMotion::Unread => FlatState::Idle,
        AvatarMotion::Thinking => FlatState::Thinking,
        AvatarMotion::Working => FlatState::Wide,
        AvatarMotion::Waiting => FlatState::Notify,
        AvatarMotion::Blocked => FlatState::Alert,
        AvatarMotion::Error => {
            if transition_age.is_some_and(|age| age < TRANSITION_SECS) {
                FlatState::Alert
            } else {
                FlatState::Idle
            }
        }
        AvatarMotion::Done => {
            if transition_age.is_some_and(|age| age < TRANSITION_SECS) {
                FlatState::Wink
            } else {
                FlatState::Idle
            }
        }
    }
}

fn plush_state_for_motion(motion: AvatarMotion, transition_age: Option<f32>) -> PlushState {
    match motion {
        AvatarMotion::Idle | AvatarMotion::Unread => PlushState::Idle,
        AvatarMotion::Thinking | AvatarMotion::Working => PlushState::Thinking,
        AvatarMotion::Waiting => PlushState::Notify,
        AvatarMotion::Blocked => PlushState::Failed,
        AvatarMotion::Error => {
            if transition_age.is_some_and(|age| age < TRANSITION_SECS) {
                PlushState::Failed
            } else {
                PlushState::Idle
            }
        }
        AvatarMotion::Done => {
            if transition_age.is_some_and(|age| age < TRANSITION_SECS) {
                PlushState::Wink
            } else {
                PlushState::Idle
            }
        }
    }
}

#[derive(Clone, Default)]
struct HoverTrack {
    since: Rc<Cell<Option<Instant>>>,
}

impl HoverTrack {
    fn mark(&self, hovered: bool) {
        if hovered {
            self.since.set(Some(Instant::now()));
        }
    }
    fn since(&self) -> Option<Instant> {
        self.since.get()
    }
}

struct AvatarMemory {
    status: String,
    previous: Option<AvatarMotion>,
    changed_at: Instant,
    gaze: (f32, f32),
    gaze_at: Option<Instant>,
}

#[derive(Default)]
struct AvatarLiveStates {
    entries: HashMap<u64, AvatarMemory>,
}
impl Global for AvatarLiveStates {}

fn live_key(name: &str, color: u32, bounds: Bounds<Pixels>) -> u64 {
    let mut hash = DefaultHasher::new();
    name.hash(&mut hash);
    color.hash(&mut hash);
    bounds.origin.x.as_f32().to_bits().hash(&mut hash);
    bounds.origin.y.as_f32().to_bits().hash(&mut hash);
    bounds.size.width.as_f32().to_bits().hash(&mut hash);
    bounds.size.height.as_f32().to_bits().hash(&mut hash);
    hash.finish()
}

struct LiveCtx {
    motion: AvatarMotion,
    animate: bool,
    t: f32,
    phase: f32,
    transition_age: Option<f32>,
    gaze: (f32, f32),
    hover_age: Option<f32>,
}

#[allow(clippy::too_many_arguments)]
fn live_context(
    bounds: Bounds<Pixels>,
    window: &Window,
    cx: &mut App,
    name: &str,
    color: u32,
    status: &str,
    still: bool,
    hover: Option<&HoverTrack>,
    phase: f32,
) -> LiveCtx {
    let reduced = cx.reduce_motion();
    let animation = animation_for(status, reduced);
    let now = Instant::now();
    let key = live_key(name, color, bounds);
    let (transition_age, hover_age) = {
        let store = cx.default_global::<AvatarLiveStates>();
        if store.entries.len() > 512 {
            store.entries.clear();
        }
        let entry = store.entries.entry(key).or_insert_with(|| AvatarMemory {
            status: status.to_owned(),
            previous: None,
            changed_at: if matches!(animation.motion, AvatarMotion::Done | AvatarMotion::Error) {
                now
            } else {
                now.checked_sub(std::time::Duration::from_secs(5))
                    .unwrap_or(now)
            },
            gaze: (0., 0.),
            gaze_at: None,
        });
        if entry.status != status {
            entry.previous = Some(motion_for_status(&entry.status));
            entry.status = status.to_owned();
            entry.changed_at = now;
        }
        let age = now
            .saturating_duration_since(entry.changed_at)
            .as_secs_f32();
        let transition_age = (age < TRANSITION_SECS
            && (entry.previous.is_some()
                || matches!(animation.motion, AvatarMotion::Done | AvatarMotion::Error)))
        .then_some(age);
        let hover_age = if reduced || still {
            None
        } else {
            hover
                .and_then(HoverTrack::since)
                .map(|at| now.saturating_duration_since(at).as_secs_f32())
                .filter(|age| *age < HOP_SECS)
        };
        (transition_age, hover_age)
    };
    let transitioning = transition_age.is_some_and(|age| age < HOP_SECS);
    let rate =
        if animation.rate == crate::pulse::Rate::Half && (transitioning || hover_age.is_some()) {
            crate::pulse::Rate::Smooth
        } else {
            animation.rate
        };
    let active = window.is_window_active();
    let animate = !still && !reduced && active && crate::pulse::request(rate, window, cx);
    let t = if animate {
        crate::pulse::elapsed(cx).as_secs_f32()
    } else {
        0.0
    };
    let target = if still || reduced || !animate {
        (0., 0.)
    } else {
        let cursor = window.is_window_hovered().then(|| window.mouse_position());
        gaze_offset(cursor, bounds)
    };
    let gaze = if target == (0., 0.) {
        let store = cx.default_global::<AvatarLiveStates>();
        if let Some(entry) = store.entries.get_mut(&key) {
            entry.gaze = (0., 0.);
            entry.gaze_at = None;
        }
        (0., 0.)
    } else {
        let store = cx.default_global::<AvatarLiveStates>();
        let entry = store.entries.get_mut(&key).expect("live entry exists");
        let dt = entry
            .gaze_at
            .map_or(0., |at| now.saturating_duration_since(at).as_secs_f32());
        let next = if entry.gaze_at.is_none() {
            target
        } else {
            smooth_gaze(entry.gaze, target, dt)
        };
        entry.gaze = next;
        entry.gaze_at = Some(now);
        next
    };
    LiveCtx {
        motion: animation.motion,
        animate,
        t,
        phase,
        transition_age,
        gaze,
        hover_age,
    }
}

/// Applies the active/hover hop and the extra working bounce to a pose
/// transform, shared by both flat and plush avatars.
fn apply_live_motion(transform: &mut PoseTransform, side: f32, live: &LiveCtx) {
    if !live.animate {
        return;
    }
    let hop = live
        .transition_age
        .map(hop_envelope)
        .unwrap_or(0.)
        .max(live.hover_age.map(hop_envelope).unwrap_or(0.));
    if hop > 0. {
        transform.dy -= side * 0.10 * hop;
        transform.sy *= 1. + 0.04 * hop;
        transform.sx *= 1. + 0.02 * hop;
    }
    if matches!(live.motion, AvatarMotion::Working | AvatarMotion::Thinking) {
        let strength = live
            .transition_age
            .map_or(1., |age| ease_out_cubic((age / 0.28).min(1.)));
        let wave = (live.t * 4.6 + live.phase).sin();
        transform.dy -= side * 0.028 * strength * (0.5 + 0.5 * wave);
        transform.rot += (0.025 * strength * (live.t * 3.1 + live.phase).sin()).to_radians();
    }
}

/// Pulsing particles orbiting a working or unread mascot. Painted as small
/// rounded quads around the body, so the cached SVG layers stay untouched.
fn paint_live_ring(bounds: Bounds<Pixels>, window: &mut Window, live: &LiveCtx, color: Hsla) {
    if !live.animate || !live.motion.in_ring() {
        return;
    }
    let side = bounds.size.width.as_f32().min(bounds.size.height.as_f32());
    if side <= 0. {
        return;
    }
    let unread = live.motion == AvatarMotion::Unread;
    let strength = if unread { 0.55 } else { 1.0 };
    let center = bounds.center();
    let radius = side * 0.45;
    let speed = if unread { 0.35 } else { 0.95 };
    for index in 0..6 {
        let angle = live.t * speed + index as f32 * std::f32::consts::TAU / 6. + live.phase;
        let pulse = 0.5 + 0.5 * (live.t * 3.2 + index as f32 * 1.3 + live.phase).sin();
        let dot = (side * (0.032 + 0.014 * pulse)).max(1.2);
        let x = center.x.as_f32() + radius * angle.cos() - dot / 2.;
        let y = center.y.as_f32() + radius * angle.sin() - dot / 2.;
        let alpha = (0.16 + 0.32 * pulse) * strength;
        window.paint_quad(
            gpui::fill(
                Bounds::new(point(px(x), px(y)), size(px(dot), px(dot))),
                color.opacity(alpha),
            )
            .corner_radii(Corners::all(px(dot / 2.))),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_flat(
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
    shape: ShapeId,
    color: u32,
    expression: &Expression,
    live: &LiveCtx,
) {
    let state = flat_state_for_motion(live.motion, live.transition_age);
    let animate = live.animate;
    let t = live.t;
    let phase = live.phase;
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
    // motion otherwise; the live layer adds working bounce, hover and state
    // transition hops on top.
    let (mut transform, lid) = match state {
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
    apply_live_motion(&mut transform, side, live);
    let lid = if animate { lid } else { 1.0 };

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
    paint_live_ring(bounds, window, live, body_color);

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

    // Eyes: the resting SVG layer stays cached; blink and cursor gaze act
    // through its transformation matrix around the eye line.
    if pose.eye_alpha > 0.01 {
        let (svg, line_y) = eyes_svg(
            &pose,
            HeadGaze {
                yaw: 0.0,
                pitch: 0.0,
                roll: 0.0,
            },
            1.0,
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
                transform.matrix_eyes(center, scale_factor, line_y, unit_px, live.gaze, lid),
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
    expression: &Expression,
    live: &LiveCtx,
) {
    let cat = character.character();
    let state = plush_state_for_motion(live.motion, live.transition_age);
    let animate = live.animate;
    let t = live.t;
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
    let (mut transform, lid) = match state {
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
    apply_live_motion(&mut transform, side, live);
    let lid = if animate { lid } else { 1.0 };

    let center = bounds.center();
    let scale_factor = window.scale_factor();
    let unit_px = side / (VIEWBOX_HALF * 2.0);
    let ink: Hsla = rgb(INK).into();
    paint_live_ring(bounds, window, live, rgb(tint).into());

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
    let _ = gaze_offset;
    let (svg, line_y) = eyes_svg(
        &pose,
        HeadGaze {
            yaw: 0.0,
            pitch: 0.0,
            roll: 0.0,
        },
        1.0,
    );
    if !svg.is_empty() {
        let key = SharedString::from(format!("bloub/plush/{}/{}/eyes", cat.id, state.id()));
        let _ = window.paint_svg(
            bounds,
            key,
            Some(svg.as_bytes()),
            transform.matrix_eyes(center, scale_factor, line_y, unit_px, live.gaze, lid),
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
#[allow(clippy::too_many_arguments)]
fn paint_inner(
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
    name: &str,
    color: u32,
    status: &str,
    still: bool,
    expression: &Expression,
    hover: Option<&HoverTrack>,
) {
    let avatar = resolve_bloub_avatar(name).unwrap_or_else(|| default_bloub_avatar(name));
    // Desynchronizes a row of mascots so they never bob in lockstep.
    let phase = name
        .encode_utf16()
        .fold(0u32, |h, c| h.wrapping_mul(131).wrapping_add(u32::from(c))) as f32
        / u32::MAX as f32
        * std::f32::consts::TAU;
    let live = live_context(bounds, window, cx, name, color, status, still, hover, phase);
    match avatar {
        BloubAvatar::Flat(shape) => paint_flat(bounds, window, cx, shape, color, expression, &live),
        BloubAvatar::Plush(character) => {
            paint_plush(bounds, window, cx, character, color, expression, &live)
        }
    }
}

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
    let expression = expression_id
        .and_then(native_code_core::bloub::ExpressionId::from_id)
        .unwrap_or(native_code_core::bloub::ExpressionId::Neutral)
        .expression();
    paint_inner(
        bounds,
        window,
        cx,
        avatar_id,
        color,
        status,
        still,
        &expression,
        None,
    );
}

fn avatar_element(
    name: String,
    color: u32,
    status: String,
    side: f32,
    still: bool,
    expression: Option<Expression>,
) -> AnyElement {
    let hover = HoverTrack::default();
    let paint_hover = hover.clone();
    let listener_hover = hover.clone();
    div()
        .id(format!("mono-avatar-{name}-{color}-{}", side as u32))
        .size(px(side))
        .flex_shrink_0()
        .on_hover(move |hovered, window, _| {
            listener_hover.mark(*hovered);
            window.refresh();
        })
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, cx| match expression {
                    Some(expression) => paint_inner(
                        bounds,
                        window,
                        cx,
                        &name,
                        color,
                        &status,
                        still,
                        &expression,
                        Some(&paint_hover),
                    ),
                    None => {
                        let (avatar_id, expression_id) =
                            native_code_core::project_appearance::split_mascot_expression(&name);
                        let expression = expression_id
                            .and_then(native_code_core::bloub::ExpressionId::from_id)
                            .unwrap_or(native_code_core::bloub::ExpressionId::Neutral)
                            .expression();
                        paint_inner(
                            bounds,
                            window,
                            cx,
                            avatar_id,
                            color,
                            &status,
                            still,
                            &expression,
                            Some(&paint_hover),
                        );
                    }
                },
            )
            .size(px(side)),
        )
        .into_any_element()
}

pub(crate) fn avatar(name: &str, color: u32, status: &str, side: f32, still: bool) -> AnyElement {
    avatar_element(name.to_owned(), color, status.to_owned(), side, still, None)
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
    avatar_element(
        name.to_owned(),
        color,
        status.to_owned(),
        side,
        still,
        Some(expression),
    )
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

    #[gpui::test]
    fn still_images_tint_the_body_and_keep_the_background_clear(cx: &mut gpui::TestAppContext) {
        let renderer = cx.update(|cx| cx.svg_renderer());
        let color = 0x3366cc;
        for mascot in ["flat:circle", "invader", "plush:nexo", "plush:nexo~happy"] {
            let picture = still_image(mascot, color, &renderer).expect(mascot);
            assert_eq!(picture.dimensions(), (STILL_SIDE, STILL_SIDE), "{mascot}");
            assert_eq!(picture.get_pixel(0, 0)[3], 0, "{mascot} corner");
            let opaque = picture.pixels().filter(|p| p[3] == 255);
            let bluish = opaque.clone().filter(|p| p[2] > p[0]).count();
            assert!(bluish > 2_000, "{mascot} tinted body: {bluish}");
            let ink = opaque.filter(|p| p[0] < 40 && p[1] < 40 && p[2] < 40);
            assert!(ink.count() > 50, "{mascot} eyes");
        }
    }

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

    #[test]
    fn live_motion_mapping_and_rates_follow_the_real_states() {
        use crate::pulse::Rate;
        for (status, motion, rate) in [
            ("idle", AvatarMotion::Idle, Rate::Half),
            ("thinking", AvatarMotion::Thinking, Rate::Smooth),
            ("working", AvatarMotion::Working, Rate::Smooth),
            ("responding", AvatarMotion::Working, Rate::Smooth),
            ("waiting", AvatarMotion::Waiting, Rate::Smooth),
            ("needs-you", AvatarMotion::Waiting, Rate::Smooth),
            ("blocked", AvatarMotion::Blocked, Rate::Smooth),
            ("error", AvatarMotion::Error, Rate::Smooth),
            ("stopped", AvatarMotion::Error, Rate::Smooth),
            ("done", AvatarMotion::Done, Rate::Smooth),
            ("unread", AvatarMotion::Unread, Rate::Half),
        ] {
            let animation = animation_for(status, false);
            assert_eq!(animation.motion, motion, "{status}");
            assert_eq!(animation.rate, rate, "{status}");
            assert!(
                animation.animated,
                "{status} animates without reduced motion"
            );
        }
        // Reduced motion parks every state on its static pose.
        for status in ["idle", "working", "error", "done"] {
            let animation = animation_for(status, true);
            assert!(!animation.animated, "reduced motion pauses {status}");
            assert_eq!(animation.motion, motion_for_status(status));
        }
    }

    #[test]
    fn gaze_offset_follows_the_cursor_sign_and_stays_inside_the_face() {
        let bounds = Bounds::new(point(px(100.), px(100.)), size(px(64.), px(64.)));
        let center = bounds.center();
        assert_eq!(gaze_offset(None, bounds), (0., 0.));
        assert_eq!(gaze_offset(Some(center), bounds), (0., 0.));

        let (right, _) = gaze_offset(Some(center + point(px(40.), px(0.))), bounds);
        let (left, _) = gaze_offset(Some(center - point(px(40.), px(0.))), bounds);
        let (_, down) = gaze_offset(Some(center + point(px(0.), px(40.))), bounds);
        let (_, up) = gaze_offset(Some(center - point(px(0.), px(40.))), bounds);
        assert!(right > 0. && left < 0. && right.abs() == left.abs());
        assert!(down > 0. && up < 0. && down.abs() == up.abs());

        let max = 64. * GAZE_MAX_FRACTION;
        // Far outside the window still saturates, never leaving the body.
        for cursor in [
            center + point(px(4000.), px(4000.)),
            center - point(px(4000.), px(0.)),
            center + point(px(-3000.), px(2500.)),
        ] {
            let (dx, dy) = gaze_offset(Some(cursor), bounds);
            assert!((dx * dx + dy * dy).sqrt() <= max + 1e-4);
        }
        // A small movement inside the face stays strictly under the clamp.
        let (near, _) = gaze_offset(Some(center + point(px(4.), px(0.))), bounds);
        assert!(near > 0. && near < right);
    }

    #[test]
    fn gaze_smoothing_eases_without_overshooting() {
        assert_eq!(smooth_gaze((0., 0.), (4., -2.), 0.), (0., 0.));
        let step = smooth_gaze((0., 0.), (4., -2.), 0.033);
        assert!(step.0 > 0. && step.0 < 4.);
        assert!(step.1 < 0. && step.1 > -2.);
        let settled = smooth_gaze((0., 0.), (4., -2.), 10.);
        assert!(
            (settled.0 - 4.).abs() < 0.3 && (settled.1 + 2.).abs() < 0.15,
            "long frames ease most of the way: {settled:?}"
        );
    }

    #[test]
    fn state_transitions_bounce_and_settle_back_to_idle() {
        // A done turn winks briefly, then settles on the neutral face.
        assert_eq!(
            flat_state_for_motion(AvatarMotion::Done, Some(0.1)),
            FlatState::Wink
        );
        assert_eq!(
            flat_state_for_motion(AvatarMotion::Done, Some(TRANSITION_SECS + 0.1)),
            FlatState::Idle
        );
        // An error/stopped turn alerts briefly, then settles too.
        assert_eq!(
            flat_state_for_motion(AvatarMotion::Error, Some(0.1)),
            FlatState::Alert
        );
        assert_eq!(
            flat_state_for_motion(AvatarMotion::Error, Some(TRANSITION_SECS + 0.1)),
            FlatState::Idle
        );
        // A usage-limit block stays visibly alert until it clears.
        assert_eq!(
            flat_state_for_motion(AvatarMotion::Blocked, None),
            FlatState::Alert
        );
        assert_eq!(
            plush_state_for_motion(AvatarMotion::Done, Some(0.1)),
            PlushState::Wink
        );
        assert_eq!(
            plush_state_for_motion(AvatarMotion::Error, Some(TRANSITION_SECS + 0.1)),
            PlushState::Idle
        );

        // The hop starts and ends at rest with its peak in between.
        assert_eq!(hop_envelope(0.), 0.);
        assert_eq!(hop_envelope(HOP_SECS), 0.);
        let peak = (0..=55)
            .map(|step| hop_envelope(step as f32 * 0.01))
            .fold(0.0f32, f32::max);
        assert!(peak > 0.5, "the hop is visible: {peak}");
        assert!(hop_envelope(HOP_SECS + 0.2) == 0.);
    }

    #[test]
    fn working_state_uses_attentive_body_and_pulses_the_ring_while_idle_does_not() {
        assert!(AvatarMotion::Working.in_ring());
        assert!(AvatarMotion::Thinking.in_ring());
        assert!(AvatarMotion::Unread.in_ring());
        assert!(!AvatarMotion::Idle.in_ring());
        assert!(!AvatarMotion::Done.in_ring());
        // Working keeps the chosen body with the wide/attentive face instead
        // of replacing the mascot with Bloub's thinking dots.
        assert_eq!(
            flat_state_for_motion(AvatarMotion::Working, None),
            FlatState::Wide
        );
        assert!(FlatState::Wide.base_body());
    }
}
