//! Bloub avatar system — native Rust port.
//!
//! Ports the catalog and geometry math of [Bloub](https://github.com/meowsora/bloub)
//! (MIT, Copyright (c) 2026 Jérémy Perret / MeowSora; adapts Bloub v0.7.0 by
//! NorbertBodziony) from TypeScript/React to dependency-free Rust, so the GPUI
//! shell can paint flat shapes and plush characters natively — no webview, no
//! React runtime.
//!
//! What lives here (pure data + math, no GPUI):
//! - The 14 flat body shapes as 64-sample radial profiles ([`ShapeId`]).
//! - The 16 expression presets ([`ExpressionId`]) and the 3D gaze → 2D eye
//!   projection ([`eye_poses`]).
//! - Flat animation states ([`FlatState`]) and plush states ([`PlushState`])
//!   with their pose sampling.
//! - The 6 plush characters ([`PlushCharacterId`]) with their pad metrics and
//!   default faces.
//! - The grayscale → color tint ramp ([`tint_ramp`]) for plush body textures.
//! - The mapping from Native Code bot lifecycle status to Bloub states
//!   ([`flat_state_for_status`], [`plush_state_for_status`]) and legacy mascot
//!   id resolution ([`resolve_bloub_avatar`]).
//!
//! Rendering (SVG path generation, texture decode/tint/cache, GPUI paint)
//! lives in `crates/native-code-gpui/src/monos/avatar.rs`.

use std::f32::consts::TAU;

/// Number of radial samples per body outline. Equal angular spacing lets
/// shapes blend sample-by-sample during morphs.
pub const PROFILE_SAMPLES: usize = 64;
/// Resting body radius in Bloub SVG units. Shape radii and eye dimensions are
/// relative to this length.
pub const BODY_RADIUS: f32 = 100.0;
/// Distance from the SVG origin to each edge, including room for orbit rings,
/// particles and the notification badge.
pub const HALF_VIEWBOX: f32 = 158.0;

// ---------------------------------------------------------------------------
// Math helpers (port of src/core/math.ts)
// ---------------------------------------------------------------------------

pub(crate) fn clamp(v: f32, lo: f32, hi: f32) -> f32 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

pub(crate) fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub(crate) fn ease_out_cubic(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

pub(crate) fn ease_in_out_cubic(t: f32) -> f32 {
    if t < 0.5 {
        4.0 * t.powi(3)
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

/// Smooth looping noise: three summed sines, deterministic per seed.
pub(crate) fn loop_noise(t: f32, period: f32, seed: f32) -> f32 {
    let p = (t / period) * TAU;
    0.55 * (p + seed).sin()
        + 0.3 * (2.0 * p + seed * 1.7 + 1.1).sin()
        + 0.15 * (3.0 * p + seed * 2.3 + 2.4).sin()
}

// ---------------------------------------------------------------------------
// Contour (port of src/core/contour.ts)
// ---------------------------------------------------------------------------

/// Radial body outline with a transform. The 64 radii are sampled clockwise
/// from the positive x-axis at equal angles, so shapes blend sample by sample.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Silhouette {
    /// Distances from the center in body-radius units.
    pub radii: [f32; PROFILE_SAMPLES],
    /// Rotation in radians.
    pub rot: f32,
    /// Horizontal center in body-radius units.
    pub cx: f32,
    /// Vertical center in body-radius units.
    pub cy: f32,
    /// Horizontal scale factor.
    pub sx: f32,
    /// Vertical scale factor.
    pub sy: f32,
}

impl Silhouette {
    /// A perfect circle of `radius` body units centered at the origin.
    pub fn circle(radius: f32) -> Self {
        Self {
            radii: [radius; PROFILE_SAMPLES],
            rot: 0.0,
            cx: 0.0,
            cy: 0.0,
            sx: 1.0,
            sy: 1.0,
        }
    }

    /// Blend two outlines sample by sample. `turn_offset` keeps rotations
    /// continuous across the ±π wrap during morphs.
    pub fn blend(a: &Self, b: &Self, t: f32, turn_offset: f32) -> Self {
        let mut radii = [0.0; PROFILE_SAMPLES];
        for i in 0..PROFILE_SAMPLES {
            radii[i] = lerp(a.radii[i], b.radii[i], t);
        }
        Self {
            radii,
            rot: lerp(a.rot, b.rot + turn_offset, t),
            cx: lerp(a.cx, b.cx, t),
            cy: lerp(a.cy, b.cy, t),
            sx: lerp(a.sx, b.sx, t),
            sy: lerp(a.sy, b.sy, t),
        }
    }

    /// Project the outline to 64 cartesian points, applying rotation, scale
    /// and center, multiplied by `scale`.
    pub fn to_points(&self, scale: f32) -> [(f32, f32); PROFILE_SAMPLES] {
        let cr = self.rot.cos();
        let sr = self.rot.sin();
        let mut out = [(0.0, 0.0); PROFILE_SAMPLES];
        for (i, p) in out.iter_mut().enumerate() {
            let angle = i as f32 / PROFILE_SAMPLES as f32 * TAU;
            let r = self.radii[i];
            let x = r * angle.cos();
            let y = r * angle.sin();
            let rx = x * cr - y * sr;
            let ry = x * sr + y * cr;
            *p = (
                (rx * self.sx + self.cx) * scale,
                (ry * self.sy + self.cy) * scale,
            );
        }
        out
    }
}

/// Interpolated radius of a sampled profile at `angle` radians.
pub fn radius_at_angle(radii: &[f32; PROFILE_SAMPLES], angle: f32) -> f32 {
    let n = PROFILE_SAMPLES as f32;
    let t = (angle / TAU).rem_euclid(1.0) * n;
    let i = t.floor() as usize;
    lerp(
        radii[i % PROFILE_SAMPLES],
        radii[(i + 1) % PROFILE_SAMPLES],
        t - i as f32,
    )
}

/// A closed Catmull-Rom smooth curve through `points`, expressed as cubic
/// Béziers (tension 1/6), matching Bloub's `closedPath`.
pub fn closed_path(points: &[(f32, f32)]) -> String {
    let n = points.len();
    if n < 3 {
        return String::new();
    }
    let tension = 1.0 / 6.0;
    let mut d = format!("M{:.2} {:.2}", points[0].0, points[0].1);
    for i in 0..n {
        let p0 = points[(i + n - 1) % n];
        let p1 = points[i];
        let p2 = points[(i + 1) % n];
        let p3 = points[(i + 2) % n];
        let c1 = (
            p1.0 + (p2.0 - p0.0) * tension,
            p1.1 + (p2.1 - p0.1) * tension,
        );
        let c2 = (
            p2.0 - (p3.0 - p1.0) * tension,
            p2.1 - (p3.1 - p1.1) * tension,
        );
        d.push_str(&format!(
            "C{:.2} {:.2} {:.2} {:.2} {:.2} {:.2}",
            c1.0, c1.1, c2.0, c2.1, p2.0, p2.1
        ));
    }
    d.push('Z');
    d
}

/// SVG path data for a filled capsule (rounded rectangle) of `w` × `h` centered
/// at the origin — the shape of a single flat eye before projection.
pub fn capsule_path(w: f32, h: f32) -> String {
    let hw = w.max(0.01) / 2.0;
    let hh = h.max(0.01) / 2.0;
    let r = hw.min(hh);
    format!(
        "M{:.2} {:.2}A{:.2} {:.2} 0 0 1 {:.2} {:.2}L{:.2} {:.2}A{:.2} {:.2} 0 0 1 {:.2} {:.2}L{:.2} {:.2}A{:.2} {:.2} 0 0 1 {:.2} {:.2}L{:.2} {:.2}A{:.2} {:.2} 0 0 1 {:.2} {:.2}Z",
        -hw, -hh + r, r, r, -hw + r, -hh, hw - r, -hh, r, r, hw, -hh + r, hw, hh - r, r, r,
        hw - r, hh, -hw + r, hh, r, r, -hw, hh - r,
    )
}

fn normalize(radii: [f32; PROFILE_SAMPLES], max: f32) -> [f32; PROFILE_SAMPLES] {
    let peak = radii.iter().copied().fold(0.0f32, f32::max);
    if peak <= 0.0 {
        return radii;
    }
    let k = max / peak;
    radii.map(|r| r * k)
}

fn angles() -> [f32; PROFILE_SAMPLES] {
    let mut out = [0.0; PROFILE_SAMPLES];
    for (i, a) in out.iter_mut().enumerate() {
        *a = i as f32 / PROFILE_SAMPLES as f32 * TAU;
    }
    out
}

/// Radial profile of a superellipse |x/sx|^n + |y/sy|^n = 1.
fn superellipse_profile(n: f32, sx: f32, sy: f32) -> [f32; PROFILE_SAMPLES] {
    let mut out = [0.0; PROFILE_SAMPLES];
    for (i, a) in angles().iter().enumerate() {
        let c = (a.cos() / sx).abs().powf(n);
        let s = (a.sin() / sy).abs().powf(n);
        out[i] = (c + s).powf(-1.0 / n);
    }
    out
}

/// Radial profile of the union of circles `(x, y, r)`.
fn union_of_circles_profile(circles: &[(f32, f32, f32)]) -> [f32; PROFILE_SAMPLES] {
    let mut out = [0.0; PROFILE_SAMPLES];
    for (i, a) in angles().iter().enumerate() {
        let (dx, dy) = (a.cos(), a.sin());
        let mut best = 0.0f32;
        for &(cx, cy, r) in circles {
            let b = dx * cx + dy * cy;
            let disc = b * b - (cx * cx + cy * cy - r * r);
            if disc < 0.0 {
                continue;
            }
            let t = b + disc.sqrt();
            if t > best {
                best = t;
            }
        }
        out[i] = best;
    }
    out
}

/// Radial profile of a polygon relative to center `(cx, cy)`: for each sample
/// angle, the distance to the farthest polygon edge along that ray.
fn profile_from_polygon(poly: &[(f32, f32)], cx: f32, cy: f32) -> [f32; PROFILE_SAMPLES] {
    let mut radii = [0.0; PROFILE_SAMPLES];
    let n = poly.len();
    for (k, a) in angles().iter().enumerate() {
        let (dx, dy) = (a.cos(), a.sin());
        let mut best = 0.0f32;
        for i in 0..n {
            let a_p = poly[i];
            let b_p = poly[(i + 1) % n];
            let (ex, ey) = (b_p.0 - a_p.0, b_p.1 - a_p.1);
            let den = dx * ey - dy * ex;
            if den.abs() < 1e-9 {
                continue;
            }
            let (px, py) = (a_p.0 - cx, a_p.1 - cy);
            let t = (px * ey - py * ex) / den;
            let u = (px * dy - py * dx) / den;
            if t > best && (0.0..=1.0).contains(&u) {
                best = t;
            }
        }
        radii[k] = best;
    }
    radii
}

/// The convex hull of two circles as a polygon (capsule outline).
fn hull_of_circles(x1: f32, y1: f32, r1: f32, x2: f32, y2: f32, r2: f32) -> Vec<(f32, f32)> {
    let steps = 96;
    let (dx, dy) = (x2 - x1, y2 - y1);
    let dist = dx.hypot(dy).max(1e-6);
    let base = dy.atan2(dx);
    let spread = ((r1 - r2) / dist).clamp(-1.0, 1.0).acos();
    let mut pts = Vec::new();
    for i in 0..=steps / 2 {
        let a = base + spread + (TAU - 2.0 * spread) * i as f32 / (steps / 2) as f32;
        pts.push((x1 + a.cos() * r1, y1 + a.sin() * r1));
    }
    for i in 0..=steps / 2 {
        let a = base - spread + 2.0 * spread * i as f32 / (steps / 2) as f32;
        pts.push((x2 + a.cos() * r2, y2 + a.sin() * r2));
    }
    pts
}

/// Polygon vertices of a regular polygon with rounded corners of radius `rc`.
fn rounded_polygon(verts: &[(f32, f32)], rc: f32) -> Vec<(f32, f32)> {
    let arc_steps = 10;
    let n = verts.len();
    let mut out = Vec::new();
    let normal = |a: (f32, f32), b: (f32, f32)| {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = dx.hypot(dy).max(1.0);
        (-dx / len).atan2(dy / len)
    };
    for i in 0..n {
        let prev = verts[(i + n - 1) % n];
        let cur = verts[i];
        let next = verts[(i + 1) % n];
        let a0 = normal(prev, cur);
        let a1 = normal(cur, next);
        let mut d = a1 - a0;
        while d > std::f32::consts::PI {
            d -= TAU;
        }
        while d < -std::f32::consts::PI {
            d += TAU;
        }
        for k in 0..=arc_steps {
            let a = a0 + d * k as f32 / arc_steps as f32;
            out.push((cur.0 + a.cos() * rc, cur.1 + a.sin() * rc));
        }
    }
    out
}

/// Radial profile of a regular polygon with `sides` sides, outer `radius`,
/// corner radius `rc`, rotated by `rotation_deg` degrees.
fn regular_polygon_profile(
    sides: usize,
    radius: f32,
    rc: f32,
    rotation_deg: f32,
) -> [f32; PROFILE_SAMPLES] {
    let rot = rotation_deg.to_radians();
    let verts: Vec<(f32, f32)> = (0..sides)
        .map(|i| {
            let a = rot + i as f32 / sides as f32 * TAU;
            (a.cos() * (radius - rc), a.sin() * (radius - rc))
        })
        .collect();
    profile_from_polygon(&rounded_polygon(&verts, rc), 0.0, 0.0)
}

fn rectangle(x0: f32, y0: f32, x1: f32, y1: f32) -> [f32; PROFILE_SAMPLES] {
    profile_from_polygon(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)], 0.0, 0.0)
}

fn hem(n: usize, half: f32, y: f32, r: f32, lift: f32) -> Vec<(f32, f32, f32)> {
    (0..n)
        .map(|i| {
            let t = (i as f32 / (n - 1) as f32) * 2.0 - 1.0;
            (t * half, y - lift * t * t, r)
        })
        .collect()
}

fn union_profiles(profiles: &[&[f32; PROFILE_SAMPLES]]) -> [f32; PROFILE_SAMPLES] {
    let mut out = [0.0; PROFILE_SAMPLES];
    for i in 0..PROFILE_SAMPLES {
        out[i] = profiles.iter().map(|p| p[i]).fold(0.0f32, f32::max);
    }
    out
}

// ---------------------------------------------------------------------------
// Shape catalog (port of src/core/shapes.ts + src/core/profiles.ts)
// ---------------------------------------------------------------------------

/// Identifier of a built-in flat resting body outline.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ShapeId {
    Circle,
    Pebble,
    Squircle,
    Capsule,
    Triangle,
    Hexagon,
    Cloud,
    Droplet,
    Square,
    Diamond,
    Pentagon,
    Ghost,
    Jellyfish,
    Octopus,
}

impl ShapeId {
    /// All 14 flat shapes, in catalog order.
    pub const ALL: [ShapeId; 14] = [
        ShapeId::Circle,
        ShapeId::Pebble,
        ShapeId::Squircle,
        ShapeId::Capsule,
        ShapeId::Triangle,
        ShapeId::Hexagon,
        ShapeId::Cloud,
        ShapeId::Droplet,
        ShapeId::Square,
        ShapeId::Diamond,
        ShapeId::Pentagon,
        ShapeId::Ghost,
        ShapeId::Jellyfish,
        ShapeId::Octopus,
    ];

    /// The stable string id accepted by pickers and saved appearances.
    pub fn id(self) -> &'static str {
        match self {
            ShapeId::Circle => "circle",
            ShapeId::Pebble => "pebble",
            ShapeId::Squircle => "squircle",
            ShapeId::Capsule => "capsule",
            ShapeId::Triangle => "triangle",
            ShapeId::Hexagon => "hexagon",
            ShapeId::Cloud => "cloud",
            ShapeId::Droplet => "droplet",
            ShapeId::Square => "square",
            ShapeId::Diamond => "diamond",
            ShapeId::Pentagon => "pentagon",
            ShapeId::Ghost => "ghost",
            ShapeId::Jellyfish => "jellyfish",
            ShapeId::Octopus => "octopus",
        }
    }

    /// Resolve a string id to a shape.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|s| s.id() == id)
    }

    /// The 64 sampled radii of this resting outline, in body-radius units.
    /// Computed deterministically from the same generators as Bloub.
    pub fn radii(self) -> [f32; PROFILE_SAMPLES] {
        match self {
            ShapeId::Circle => [1.0; PROFILE_SAMPLES],
            ShapeId::Pebble => {
                let raw = angles()
                    .map(|a| 1.0 + 0.075 * (2.0 * a + 0.5).cos() + 0.035 * (3.0 * a + 2.1).cos());
                normalize(raw, 1.02)
            }
            ShapeId::Squircle => normalize(superellipse_profile(4.2, 1.0, 1.0), 1.15),
            ShapeId::Capsule => profile_from_polygon(
                &hull_of_circles(-0.42, 0.0, 0.62, 0.42, 0.0, 0.62),
                0.0,
                0.0,
            ),
            ShapeId::Triangle => regular_polygon_profile(3, 1.12, 0.34, -90.0),
            ShapeId::Hexagon => regular_polygon_profile(6, 1.04, 0.26, 0.0),
            ShapeId::Cloud => normalize(
                union_of_circles_profile(&[
                    (-0.44, 0.2, 0.54),
                    (0.46, 0.2, 0.5),
                    (0.02, 0.3, 0.6),
                    (-0.24, -0.3, 0.48),
                    (0.3, -0.24, 0.44),
                ]),
                1.02,
            ),
            ShapeId::Droplet => normalize(
                profile_from_polygon(
                    &hull_of_circles(0.0, 0.28, 0.66, 0.0, -0.96, 0.05),
                    0.0,
                    0.0,
                ),
                1.04,
            ),
            ShapeId::Square => regular_polygon_profile(4, 1.2, 0.24, 45.0),
            ShapeId::Diamond => regular_polygon_profile(4, 1.14, 0.3, -90.0),
            ShapeId::Pentagon => regular_polygon_profile(5, 1.08, 0.28, -90.0),
            ShapeId::Ghost => {
                let dome = union_of_circles_profile(&[(0.0, -0.12, 0.8)]);
                let rect = rectangle(-0.8, -0.12, 0.8, 0.62);
                let hem_profile = union_of_circles_profile(&hem(3, 0.54, 0.66, 0.27, 0.0));
                normalize(union_profiles(&[&dome, &rect, &hem_profile]), 1.1)
            }
            ShapeId::Jellyfish => {
                let dome_pts: Vec<(f32, f32)> = (0..41)
                    .map(|i| {
                        let a = std::f32::consts::PI + (i as f32 / 40.0) * std::f32::consts::PI;
                        (a.cos() * 0.9, a.sin() * 0.86 + 0.18)
                    })
                    .collect();
                let dome = profile_from_polygon(&dome_pts, 0.0, 0.0);
                let rect = rectangle(-0.9, 0.0, 0.9, 0.3);
                let hem_profile = union_of_circles_profile(&hem(6, 0.72, 0.38, 0.17, 0.08));
                normalize(union_profiles(&[&dome, &rect, &hem_profile]), 1.1)
            }
            ShapeId::Octopus => {
                let dome = union_of_circles_profile(&[(0.0, -0.18, 0.78)]);
                let rect = rectangle(-0.66, -0.1, 0.66, 0.5);
                let hem_profile = union_of_circles_profile(&hem(4, 0.78, 0.6, 0.22, 0.16));
                normalize(union_profiles(&[&dome, &rect, &hem_profile]), 1.1)
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Expressions (port of src/core/expressions.ts + src/core/face.ts)
// ---------------------------------------------------------------------------

/// Orientation of the head before projecting the eyes onto the body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeadGaze {
    /// Horizontal turn in degrees.
    pub yaw: f32,
    /// Vertical turn in degrees.
    pub pitch: f32,
    /// Rotation in the image plane, in degrees.
    pub roll: f32,
}

/// Dimensions and orientation of one eye before the head is rotated.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EyeCfg {
    /// Eye width as a fraction of the resting body radius.
    pub w: f32,
    /// Eye height as a fraction of the resting body radius.
    pub h: f32,
    /// Eye rotation in degrees.
    pub tilt: f32,
    /// Resting openness from 0 (closed) to 1 (fully open).
    pub open: f32,
}

impl EyeCfg {
    pub(crate) const fn new(w: f32, h: f32, tilt: f32, open: f32) -> Self {
        Self { w, h, tilt, open }
    }
}

/// Head orientation, eye spacing and eye shapes for a resting face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Expression {
    /// Stable string id.
    pub id: &'static str,
    /// Resting head orientation in degrees.
    pub gaze: HeadGaze,
    /// Half the angular separation between the eyes, in degrees.
    pub split: f32,
    /// Left and right eye settings before projection.
    pub eyes: [EyeCfg; 2],
}

// Measured constants from src/core/face.ts.
pub const EYE_SPLIT: f32 = 15.46;
pub const EYE_W: f32 = 0.186;
pub const EYE_H: f32 = 0.412;
pub const REST_GAZE: HeadGaze = HeadGaze {
    yaw: 28.49,
    pitch: 28.62,
    roll: -13.0,
};

const fn eye(w: f32, h: f32) -> EyeCfg {
    EyeCfg::new(w, h, 0.0, 1.0)
}

const fn eye_tilt(w: f32, h: f32, tilt: f32) -> EyeCfg {
    EyeCfg::new(w, h, tilt, 1.0)
}

const fn eye_open(w: f32, h: f32, tilt: f32, open: f32) -> EyeCfg {
    EyeCfg::new(w, h, tilt, open)
}

const fn pair(w: f32, h: f32) -> [EyeCfg; 2] {
    [eye(w, h), eye(w, h)]
}

const fn pair_tilt(w: f32, h: f32, tilt: f32) -> [EyeCfg; 2] {
    [eye_tilt(w, h, tilt), eye_tilt(w, h, -tilt)]
}

/// Identifier of a built-in expression preset.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ExpressionId {
    Neutral,
    Attentive,
    Surprised,
    Excited,
    Happy,
    Laughing,
    Angry,
    Sad,
    Scared,
    Wary,
    Confused,
    Curious,
    Proud,
    Shy,
    Unimpressed,
    Sleepy,
}

impl ExpressionId {
    /// All 16 expression presets, in catalog order.
    pub const ALL: [ExpressionId; 16] = [
        ExpressionId::Neutral,
        ExpressionId::Attentive,
        ExpressionId::Surprised,
        ExpressionId::Excited,
        ExpressionId::Happy,
        ExpressionId::Laughing,
        ExpressionId::Angry,
        ExpressionId::Sad,
        ExpressionId::Scared,
        ExpressionId::Wary,
        ExpressionId::Confused,
        ExpressionId::Curious,
        ExpressionId::Proud,
        ExpressionId::Shy,
        ExpressionId::Unimpressed,
        ExpressionId::Sleepy,
    ];

    pub fn id(self) -> &'static str {
        match self {
            ExpressionId::Neutral => "neutral",
            ExpressionId::Attentive => "attentive",
            ExpressionId::Surprised => "surprised",
            ExpressionId::Excited => "excited",
            ExpressionId::Happy => "happy",
            ExpressionId::Laughing => "laughing",
            ExpressionId::Angry => "angry",
            ExpressionId::Sad => "sad",
            ExpressionId::Scared => "scared",
            ExpressionId::Wary => "wary",
            ExpressionId::Confused => "confused",
            ExpressionId::Curious => "curious",
            ExpressionId::Proud => "proud",
            ExpressionId::Shy => "shy",
            ExpressionId::Unimpressed => "unimpressed",
            ExpressionId::Sleepy => "sleepy",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|e| e.id() == id)
    }

    /// The full face geometry for this preset.
    pub fn expression(self) -> Expression {
        match self {
            ExpressionId::Neutral => Expression {
                id: "neutral",
                gaze: REST_GAZE,
                split: EYE_SPLIT,
                eyes: pair(EYE_W, EYE_H),
            },
            ExpressionId::Attentive => Expression {
                id: "attentive",
                gaze: HeadGaze {
                    yaw: 4.0,
                    pitch: 5.0,
                    roll: -4.0,
                },
                split: 16.0,
                eyes: pair(0.21, 0.44),
            },
            ExpressionId::Surprised => Expression {
                id: "surprised",
                gaze: HeadGaze {
                    yaw: 3.0,
                    pitch: -3.0,
                    roll: 0.0,
                },
                split: 19.0,
                eyes: pair(0.45, 0.47),
            },
            ExpressionId::Excited => Expression {
                id: "excited",
                gaze: HeadGaze {
                    yaw: 6.0,
                    pitch: -14.0,
                    roll: 0.0,
                },
                split: 19.5,
                eyes: pair_tilt(0.4, 0.56, -10.0),
            },
            ExpressionId::Happy => Expression {
                id: "happy",
                gaze: HeadGaze {
                    yaw: 5.0,
                    pitch: 9.0,
                    roll: 0.0,
                },
                split: 17.0,
                eyes: pair_tilt(0.27, 0.17, 14.0),
            },
            ExpressionId::Laughing => Expression {
                id: "laughing",
                gaze: HeadGaze {
                    yaw: 4.0,
                    pitch: 14.0,
                    roll: 0.0,
                },
                split: 18.0,
                eyes: pair_tilt(0.34, 0.13, 20.0),
            },
            ExpressionId::Angry => Expression {
                id: "angry",
                gaze: HeadGaze {
                    yaw: 3.0,
                    pitch: 7.0,
                    roll: 0.0,
                },
                split: 17.0,
                eyes: pair_tilt(0.34, 0.15, 30.0),
            },
            ExpressionId::Sad => Expression {
                id: "sad",
                gaze: HeadGaze {
                    yaw: 3.0,
                    pitch: -13.0,
                    roll: 0.0,
                },
                split: 16.0,
                eyes: pair_tilt(0.22, 0.4, -28.0),
            },
            ExpressionId::Scared => Expression {
                id: "scared",
                gaze: HeadGaze {
                    yaw: 2.0,
                    pitch: -20.0,
                    roll: 0.0,
                },
                split: 20.5,
                eyes: pair(0.4, 0.6),
            },
            ExpressionId::Wary => Expression {
                id: "wary",
                gaze: HeadGaze {
                    yaw: 12.0,
                    pitch: 6.0,
                    roll: -6.0,
                },
                split: 16.0,
                eyes: [eye(0.21, 0.4), eye(0.22, 0.15)],
            },
            ExpressionId::Confused => Expression {
                id: "confused",
                gaze: HeadGaze {
                    yaw: -14.0,
                    pitch: 3.0,
                    roll: 8.0,
                },
                split: 16.5,
                eyes: [eye_tilt(0.2, 0.44, -18.0), eye_tilt(0.28, 0.17, 14.0)],
            },
            ExpressionId::Curious => Expression {
                id: "curious",
                gaze: HeadGaze {
                    yaw: 16.0,
                    pitch: -9.0,
                    roll: -15.0,
                },
                split: 16.5,
                eyes: [eye_tilt(0.24, 0.46, -8.0), eye_tilt(0.2, 0.38, -8.0)],
            },
            ExpressionId::Proud => Expression {
                id: "proud",
                gaze: HeadGaze {
                    yaw: 5.0,
                    pitch: 17.0,
                    roll: 0.0,
                },
                split: 17.0,
                eyes: pair_tilt(0.3, 0.15, 18.0),
            },
            ExpressionId::Shy => Expression {
                id: "shy",
                gaze: HeadGaze {
                    yaw: -19.0,
                    pitch: -14.0,
                    roll: -7.0,
                },
                split: 14.0,
                eyes: pair(0.17, 0.3),
            },
            ExpressionId::Unimpressed => Expression {
                id: "unimpressed",
                gaze: HeadGaze {
                    yaw: -22.0,
                    pitch: 2.0,
                    roll: 0.0,
                },
                split: 16.0,
                eyes: pair(0.3, 0.12),
            },
            ExpressionId::Sleepy => Expression {
                id: "sleepy",
                gaze: HeadGaze {
                    yaw: 6.0,
                    pitch: -9.0,
                    roll: -3.0,
                },
                split: 16.0,
                eyes: [
                    eye_open(0.2, 0.42, 0.0, 0.42),
                    eye_open(0.2, 0.42, 0.0, 0.42),
                ],
            },
        }
    }
}

/// Blend two faces component-wise (port of `blendFace`).
pub fn blend_face(a: &Expression, b: &Expression, t: f32) -> Expression {
    let lerp_eye = |x: &EyeCfg, y: &EyeCfg| EyeCfg {
        w: lerp(x.w, y.w, t),
        h: lerp(x.h, y.h, t),
        tilt: lerp(x.tilt, y.tilt, t),
        open: lerp(x.open, y.open, t),
    };
    Expression {
        id: b.id,
        gaze: HeadGaze {
            yaw: lerp(a.gaze.yaw, b.gaze.yaw, t),
            pitch: lerp(a.gaze.pitch, b.gaze.pitch, t),
            roll: lerp(a.gaze.roll, b.gaze.roll, t),
        },
        split: lerp(a.split, b.split, t),
        eyes: [
            lerp_eye(&a.eyes[0], &b.eyes[0]),
            lerp_eye(&a.eyes[1], &b.eyes[1]),
        ],
    }
}

// ---------------------------------------------------------------------------
// Eye projection (port of src/core/face.ts `eyePoses` + `liveliness`)
// ---------------------------------------------------------------------------

/// One eye projected onto the visible side of the avatar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EyePose {
    /// Horizontal center in scaled units.
    pub x: f32,
    /// Vertical center in scaled units.
    pub y: f32,
    /// Local x-axis x component (matrix a).
    pub a: f32,
    /// Local x-axis y component (matrix b).
    pub b: f32,
    /// Local y-axis x component (matrix c).
    pub c: f32,
    /// Local y-axis y component (matrix d).
    pub d: f32,
    /// Depth of the eye center; foreshortens the far eye.
    pub depth: f32,
}

type Vec3 = [f32; 3];

fn spin(u: Vec3, v: Vec3, angle: f32) -> (Vec3, Vec3) {
    let (c, s) = (angle.cos(), angle.sin());
    (
        [
            u[0] * c + v[0] * s,
            u[1] * c + v[1] * s,
            u[2] * c + v[2] * s,
        ],
        [
            v[0] * c - u[0] * s,
            v[1] * c - u[1] * s,
            v[2] * c - u[2] * s,
        ],
    )
}

/// Project two tangent planes on the head sphere. Depth foreshortens the far
/// eye. `scale` is the resting body radius in output units.
pub fn eye_poses(gaze: &HeadGaze, scale: f32, split: f32) -> [EyePose; 2] {
    let mut f: Vec3 = [0.0, 0.0, 1.0];
    let mut right: Vec3 = [1.0, 0.0, 0.0];
    let mut down: Vec3 = [0.0, 1.0, 0.0];

    let (nf, nr) = spin(f, right, gaze.yaw.to_radians());
    f = nf;
    right = nr;
    let (nd, nf2) = spin(down, f, gaze.pitch.to_radians());
    down = nd;
    f = nf2;
    let (nr2, nd2) = spin(right, down, gaze.roll.to_radians());
    right = nr2;
    down = nd2;

    let build = |side: f32| -> EyePose {
        let (ef, er) = spin(f, right, (split * side).to_radians());
        EyePose {
            x: ef[0] * scale,
            y: ef[1] * scale,
            a: er[0],
            b: er[1],
            c: down[0],
            d: down[1],
            depth: ef[2],
        }
    };
    [build(-1.0), build(1.0)]
}

/// Fade the far eye out before its projected capsule becomes edge-on.
pub fn eye_visibility(depth: f32) -> f32 {
    clamp((depth - 0.02) / 0.1, 0.0, 1.0)
}

/// Vertical scale of an eye given its lid position (0 closed, 1 open).
pub fn blink_scale(lid: f32) -> f32 {
    0.06 + 0.94 * clamp(lid, 0.0, 1.0)
}

/// Automatic idle motion: gaze drift, blink lid, drift and breath.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Liveliness {
    pub d_yaw: f32,
    pub d_pitch: f32,
    pub d_roll: f32,
    pub lid: f32,
    pub drift_x: f32,
    pub drift_y: f32,
    pub breath: f32,
}

struct BlinkSchedule {
    times: Vec<f32>,
    period: f32,
}

/// The blink schedule, generated once from the same RNG seed as Bloub
/// (`createRng(0x5eed)`, mulberry32). Cached in a `OnceLock`.
fn blink_schedule() -> &'static BlinkSchedule {
    static SCHEDULE: std::sync::OnceLock<BlinkSchedule> = std::sync::OnceLock::new();
    SCHEDULE.get_or_init(|| {
        let mut a: u32 = 0x5eed;
        let mut rng = move || {
            a = a.wrapping_add(0x6d2b79f5);
            let mut t = a;
            t = (t ^ (t >> 15)).wrapping_mul(t | 1);
            t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
            ((t ^ (t >> 14)) as f32) / 4294967296.0
        };
        let mut times = Vec::new();
        let mut t = 1.4f32;
        while t < 900.0 {
            times.push(t);
            t += 1.9 + rng() * 2.7;
            if rng() < 0.18 {
                times.push(t);
                t += 0.24;
            }
        }
        let period = times.last().copied().unwrap_or(1.4) + 1.9 - times[0];
        BlinkSchedule { times, period }
    })
}

/// Deterministic blink lid (0 closed, 1 open) at `t` seconds, from the same
/// schedule Bloub generates with `createRng(0x5eed)`.
fn blink_lid(t: f32) -> f32 {
    const BLINK_DUR: f32 = 0.18;
    let schedule = blink_schedule();
    let phase = t.rem_euclid(schedule.period);
    let mut low = 0usize;
    let mut high = schedule.times.len();
    while low < high {
        let mid = (low + high) / 2;
        if schedule.times[mid] <= phase {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    if low == 0 {
        return 1.0;
    }
    let start = schedule.times[low - 1];
    if phase - start >= BLINK_DUR {
        return 1.0;
    }
    let k = (phase - start) / BLINK_DUR;
    if k < 0.45 {
        1.0 - k / 0.45
    } else {
        (k - 0.45) / 0.55
    }
}

/// Sample the automatic idle motion at `t` seconds. `wander` scales the gaze
/// drift (0 disables it); `blink` enables the automatic blink schedule.
pub fn liveliness(t: f32, wander: f32, blink: bool) -> Liveliness {
    Liveliness {
        d_yaw: (loop_noise(t, 11.3, 0.4) * 5.5 + loop_noise(t, 3.7, 2.1) * 1.6) * wander,
        d_pitch: (loop_noise(t, 9.1, 1.3) * 4.2 + loop_noise(t, 4.3, 0.7) * 1.3) * wander,
        d_roll: loop_noise(t, 13.7, 3.2) * 2.2 * wander,
        lid: if blink { blink_lid(t) } else { 1.0 },
        drift_x: loop_noise(t, 7.9, 1.9) * 0.006,
        drift_y: loop_noise(t, 5.3, 0.3) * 0.007,
        breath: 1.0 + ((t / 3.4) * TAU).sin() * 0.005,
    }
}

// ---------------------------------------------------------------------------
// Flat states (port of src/core/states.ts + src/core/decor.ts, subset)
// ---------------------------------------------------------------------------

/// A particle in body-radius units (thinking dots, burst particles, the
/// exclamation tear).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DotRender {
    pub x: f32,
    pub y: f32,
    pub r: f32,
    pub opacity: f32,
}

/// The notification badge: center, radius and cutout radius in body units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NotifBadge {
    pub x: f32,
    pub y: f32,
    pub r: f32,
    pub notch: f32,
}

/// State geometry before projection, breathing and automatic gaze adjustments.
/// Positions and distances use the resting body radius as one unit.
#[derive(Clone, Debug, PartialEq)]
pub struct Pose {
    /// Body outline, center, rotation and scale.
    pub sil: Silhouette,
    /// Horizontal offset of the pose.
    pub off_x: f32,
    /// Vertical offset of the pose.
    pub off_y: f32,
    /// Head orientation in degrees.
    pub gaze: HeadGaze,
    /// Angular distance in degrees from the face center to each eye.
    pub split: f32,
    /// Left and right eye settings before projection.
    pub eyes: [EyeCfg; 2],
    /// Opacity shared by both eyes from 0 to 1.
    pub eye_alpha: f32,
    /// Body opacity from 0 to 1.
    pub body_alpha: f32,
    /// Particle geometry in body-radius units.
    pub dots: Vec<DotRender>,
    /// Notification badge, when present.
    pub notif: Option<NotifBadge>,
    /// Whether particles are drawn behind the body.
    pub dots_behind: bool,
}

impl Pose {
    fn base() -> Self {
        Self {
            sil: Silhouette::circle(1.0),
            off_x: 0.0,
            off_y: 0.0,
            gaze: REST_GAZE,
            split: EYE_SPLIT,
            eyes: [eye(EYE_W, EYE_H), eye(EYE_W, EYE_H)],
            eye_alpha: 1.0,
            body_alpha: 1.0,
            dots: Vec::new(),
            notif: None,
            dots_behind: false,
        }
    }
}

// Decor constants from src/core/decor.ts.
pub const DOT_X: [f32; 3] = [-0.557, -0.013, 0.532];
pub const DOT_R: f32 = 0.165;
pub const DOT_PEAK: f32 = 1.25;
pub const NOTIF_BLUE: u32 = 0x2496e8;
pub const NOTIF_ANGLE: f32 = -42.0;
pub const NOTIF_DIST: f32 = 1.003;
pub const NOTIF_R: f32 = 0.15;
pub const NOTIF_MARGIN: f32 = 0.054;
pub const NOTIF_TIME: f32 = 0.45;
const NOTIF_POP: f32 = 1.14;

/// The badge and the plush pop share the same measured bounce.
pub fn pop_curve(t: f32) -> f32 {
    let p = clamp(t / NOTIF_TIME, 0.0, 1.0);
    if p < 1.0 {
        1.0 + (NOTIF_POP - 1.0) * (p * std::f32::consts::PI).sin() * (1.0 - p * 0.35)
    } else {
        1.0
    }
}

/// Return a thinking dot's pulse strength (0 to 1) at `t` seconds.
pub fn dot_pulse(t: f32, index: usize) -> f32 {
    let p = ((t - index as f32 * 0.5) / 1.5).rem_euclid(1.0);
    if p < 0.5 {
        0.5 - 0.5 * (2.0 * p * TAU).cos()
    } else {
        0.0
    }
}

/// Identifier of a built-in flat animation state.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum FlatState {
    Idle,
    Thinking,
    Wink,
    Wide,
    Notify,
    Alert,
    Exclaim,
    Sleep,
}

impl FlatState {
    pub const ALL: [FlatState; 8] = [
        FlatState::Idle,
        FlatState::Thinking,
        FlatState::Wink,
        FlatState::Wide,
        FlatState::Notify,
        FlatState::Alert,
        FlatState::Exclaim,
        FlatState::Sleep,
    ];

    pub fn id(self) -> &'static str {
        match self {
            FlatState::Idle => "idle",
            FlatState::Thinking => "thinking",
            FlatState::Wink => "wink",
            FlatState::Wide => "wide",
            FlatState::Notify => "notify",
            FlatState::Alert => "alert",
            FlatState::Exclaim => "exclaim",
            FlatState::Sleep => "sleep",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|s| s.id() == id)
    }

    /// Default cycle block duration in seconds.
    pub fn duration(self) -> f32 {
        match self {
            FlatState::Idle => 2.4,
            FlatState::Thinking => 2.6,
            FlatState::Wink => 1.6,
            FlatState::Wide => 1.8,
            FlatState::Notify => 2.2,
            FlatState::Alert => 2.4,
            FlatState::Exclaim => 2.0,
            FlatState::Sleep => 2.4,
        }
    }

    /// Time in seconds to blend into this state.
    pub fn morph(self) -> f32 {
        match self {
            FlatState::Idle => 0.45,
            FlatState::Thinking => 0.4,
            FlatState::Wink => 0.3,
            FlatState::Wide => 0.55,
            FlatState::Notify => 0.5,
            FlatState::Alert => 0.45,
            FlatState::Exclaim => 0.45,
            FlatState::Sleep => 0.5,
        }
    }

    /// Whether a selected shape can replace the state silhouette.
    pub fn base_body(self) -> bool {
        matches!(
            self,
            FlatState::Idle | FlatState::Wink | FlatState::Wide | FlatState::Notify
        )
    }

    /// Whether a selected expression can replace the state face.
    pub fn base_face(self) -> bool {
        matches!(self, FlatState::Idle)
    }

    /// Suggested local time in seconds for a recognizable still preview.
    pub fn pose_time(self) -> f32 {
        match self {
            FlatState::Idle => 1.0,
            FlatState::Thinking => 1.1,
            FlatState::Wink => 0.8,
            FlatState::Wide => 0.8,
            FlatState::Notify => 0.9,
            FlatState::Alert => 0.75,
            FlatState::Exclaim => 0.8,
            FlatState::Sleep => 0.45,
        }
    }

    /// Sample the pose at `t` seconds from the start of this state.
    pub fn pose(self, t: f32) -> Pose {
        match self {
            FlatState::Idle => Pose::base(),
            FlatState::Thinking => {
                let mid = dot_pulse(t, 1);
                let emerge = 0.3 + 0.7 * ease_out_cubic(clamp(t / 0.3, 0.0, 1.0));
                let mut pose = Pose::base();
                pose.sil = Silhouette {
                    cx: DOT_X[1],
                    ..Silhouette::circle(DOT_R * (1.0 + (DOT_PEAK - 1.0) * mid))
                };
                pose.eye_alpha = 0.0;
                pose.dots = [0usize, 2]
                    .map(|i| {
                        let k = dot_pulse(t, i);
                        DotRender {
                            x: DOT_X[i] * emerge,
                            y: 0.0,
                            r: DOT_R * (1.0 + (DOT_PEAK - 1.0) * k),
                            opacity: 0.55 + 0.45 * k,
                        }
                    })
                    .to_vec();
                pose
            }
            FlatState::Wink => {
                let mut pose = Pose::base();
                pose.gaze = HeadGaze {
                    yaw: -5.37,
                    pitch: 4.55,
                    roll: 6.7,
                };
                pose.split = 16.25;
                pose.eyes = [eye(0.236, 0.464), eye(0.447, 0.089)];
                pose
            }
            FlatState::Wide => {
                let mut pose = Pose::base();
                pose.gaze = HeadGaze {
                    yaw: 6.92,
                    pitch: -21.96,
                    roll: 11.6,
                };
                pose.split = 18.43;
                pose.eyes = pair(0.356, 0.875);
                pose
            }
            FlatState::Notify => {
                let r = NOTIF_R * pop_curve(t);
                let a = NOTIF_ANGLE.to_radians();
                let mut pose = Pose::base();
                pose.gaze = HeadGaze {
                    yaw: -21.94,
                    pitch: -5.82,
                    roll: -12.2,
                };
                pose.split = 18.89;
                pose.eyes = pair(0.505, 0.498);
                pose.notif = Some(NotifBadge {
                    x: a.cos() * NOTIF_DIST,
                    y: a.sin() * NOTIF_DIST,
                    r,
                    notch: r + NOTIF_MARGIN,
                });
                pose
            }
            FlatState::Alert => {
                // A tilted, shaking exclamation mark: italic bar + tear dot.
                let p = clamp(t / 1.5, 0.0, 1.0);
                let travel = ease_in_out_cubic(p) * 0.82 - 0.087;
                let back = if t > 1.6 {
                    clamp((t - 1.6) / 0.4, 0.0, 1.0)
                } else {
                    0.0
                };
                let x = travel * (1.0 - back) + 0.1 * back;
                let buzz = (t * 2.5 * TAU).sin() * 0.005;
                let tilt = 17.7f32.to_radians();
                let mut pose = Pose::base();
                pose.sil = Silhouette {
                    radii: bar_italic_radii(),
                    rot: tilt,
                    cx: x,
                    cy: -0.325 - buzz,
                    sx: 1.0,
                    sy: 1.0,
                };
                pose.eye_alpha = 0.0;
                pose.dots = vec![DotRender {
                    x: x - tilt.sin() * 0.58,
                    y: -0.325 + tilt.cos() * 0.58 + buzz * 2.8,
                    r: 0.118,
                    opacity: 1.0,
                }];
                pose
            }
            FlatState::Exclaim => {
                // An upright exclamation mark: upright bar + dot below.
                let mut pose = Pose::base();
                pose.sil = Silhouette {
                    radii: bar_upright_radii(),
                    rot: 0.0,
                    cx: 0.0,
                    cy: -0.1875,
                    sx: 1.0,
                    sy: 1.0,
                };
                pose.eye_alpha = 0.0;
                pose.dots = vec![DotRender {
                    x: -0.012,
                    y: 0.526,
                    r: 0.113,
                    opacity: 1.0,
                }];
                pose
            }
            FlatState::Sleep => {
                // The avatar shrinks to a bouncing dot.
                let mut pose = Pose::base();
                pose.sil = Silhouette {
                    cy: 0.11 + (t * (TAU / 0.6)).sin() * 0.19,
                    ..Silhouette::circle(0.1585)
                };
                pose.eye_alpha = 0.0;
                pose
            }
        }
    }
}

/// Radial profile of the upright exclamation bar (port of `BAR_UPRIGHT`).
fn bar_upright_radii() -> [f32; PROFILE_SAMPLES] {
    profile_from_polygon(
        &hull_of_circles(0.0, -0.505, 0.132, 0.0, 0.13, 0.075),
        0.0,
        -0.1875,
    )
}

/// Radial profile of the italic exclamation bar (port of `BAR_ITALIC`).
fn bar_italic_radii() -> [f32; PROFILE_SAMPLES] {
    profile_from_polygon(
        &hull_of_circles(0.0, -0.2535, 0.1345, 0.0, 0.2535, 0.1345),
        0.0,
        0.0,
    )
}

// ---------------------------------------------------------------------------
// Plush characters (port of src/plush/catalogue.ts)
// ---------------------------------------------------------------------------

/// Identifier of a preset plush character with its own textures, colors and
/// face.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum PlushCharacterId {
    Nexo,
    Vita,
    Cloe,
    Malu,
    Yoshi,
    Fred,
}

/// WebP textures and placement measurements for one plush eye.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlushPad {
    /// Shorter dimension of the resting eye in body-radius units.
    pub short_side: f32,
    /// Width multiplier for the rounded part of the eye texture.
    pub kw: f32,
    /// Height multiplier for the rounded part of the eye texture.
    pub kh: f32,
    /// Horizontal adjustment in body-radius units.
    pub dx: f32,
    /// Vertical adjustment in body-radius units.
    pub dy: f32,
}

/// Artwork, body shape and default expression of a preset plush character.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlushCharacter {
    /// Preset name accepted by pickers and saved appearances.
    pub id: &'static str,
    /// Outline used to position the eyes and morph the body.
    pub shape: ShapeId,
    /// Preset hex color used for matching details such as thinking dots.
    pub ink: u32,
    /// WebP body filename relative to the asset directory.
    pub body_file: &'static str,
    /// Placement metrics for the left and right eyes.
    pub pads: [PlushPad; 2],
    /// Default expression when no state or prop supplies another face.
    pub face: Expression,
}

impl PlushCharacterId {
    pub const ALL: [PlushCharacterId; 6] = [
        PlushCharacterId::Nexo,
        PlushCharacterId::Vita,
        PlushCharacterId::Cloe,
        PlushCharacterId::Malu,
        PlushCharacterId::Yoshi,
        PlushCharacterId::Fred,
    ];

    pub fn id(self) -> &'static str {
        match self {
            PlushCharacterId::Nexo => "nexo",
            PlushCharacterId::Vita => "vita",
            PlushCharacterId::Cloe => "cloe",
            PlushCharacterId::Malu => "malu",
            PlushCharacterId::Yoshi => "yoshi",
            PlushCharacterId::Fred => "fred",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|c| c.id() == id)
    }

    /// The full character preset: artwork, shape, ink color, pad metrics and
    /// default face.
    pub fn character(self) -> PlushCharacter {
        match self {
            PlushCharacterId::Nexo => PlushCharacter {
                id: "nexo",
                shape: ShapeId::Squircle,
                ink: 0xe45206,
                body_file: "nexo-body.webp",
                pads: [
                    PlushPad {
                        short_side: 0.205,
                        kw: 3.9335,
                        kh: 5.5770,
                        dx: 0.035,
                        dy: -0.065,
                    },
                    PlushPad {
                        short_side: 0.205,
                        kw: 3.9335,
                        kh: 5.5770,
                        dx: -0.015,
                        dy: -0.058,
                    },
                ],
                face: Expression {
                    id: "plush-nexo",
                    gaze: HeadGaze {
                        yaw: 1.0,
                        pitch: -7.0,
                        roll: -1.0,
                    },
                    split: 16.0,
                    eyes: [eye_tilt(0.205, 0.43, -28.0), eye_tilt(0.205, 0.43, 35.0)],
                },
            },
            PlushCharacterId::Vita => PlushCharacter {
                id: "vita",
                shape: ShapeId::Hexagon,
                ink: 0x22c377,
                body_file: "vita-body.webp",
                pads: [
                    PlushPad {
                        short_side: 0.27,
                        kw: 3.2427,
                        kh: 4.9504,
                        dx: 0.0341,
                        dy: -0.0528,
                    },
                    PlushPad {
                        short_side: 0.13,
                        kw: 6.5918,
                        kh: 3.7295,
                        dx: -0.0260,
                        dy: -0.0551,
                    },
                ],
                face: Expression {
                    id: "plush-vita",
                    gaze: HeadGaze {
                        yaw: -4.0,
                        pitch: 5.0,
                        roll: 8.0,
                    },
                    split: 17.0,
                    eyes: [eye_tilt(0.27, 0.51, 3.0), eye_tilt(0.49, 0.13, -4.0)],
                },
            },
            PlushCharacterId::Cloe => PlushCharacter {
                id: "cloe",
                shape: ShapeId::Triangle,
                ink: 0xdf2986,
                body_file: "cloe-body.webp",
                pads: [
                    PlushPad {
                        short_side: 0.12,
                        kw: 5.1091,
                        kh: 3.7559,
                        dx: 0.0246,
                        dy: -0.0384,
                    },
                    PlushPad {
                        short_side: 0.11,
                        kw: 5.9336,
                        kh: 4.0283,
                        dx: -0.0415,
                        dy: -0.0395,
                    },
                ],
                face: Expression {
                    id: "plush-cloe",
                    gaze: HeadGaze {
                        yaw: 3.0,
                        pitch: 16.0,
                        roll: 0.0,
                    },
                    split: 20.0,
                    eyes: [eye_tilt(0.33, 0.12, 28.0), eye_tilt(0.34, 0.11, -26.0)],
                },
            },
            PlushCharacterId::Malu => PlushCharacter {
                id: "malu",
                shape: ShapeId::Circle,
                ink: 0x9a55ef,
                body_file: "malu-body.webp",
                pads: [
                    PlushPad {
                        short_side: 0.23,
                        kw: 3.6029,
                        kh: 4.5769,
                        dx: 0.0092,
                        dy: -0.0044,
                    },
                    PlushPad {
                        short_side: 0.18,
                        kw: 3.5923,
                        kh: 3.7899,
                        dx: -0.0261,
                        dy: 0.0003,
                    },
                ],
                face: Expression {
                    id: "plush-malu",
                    gaze: HeadGaze {
                        yaw: 9.0,
                        pitch: 4.0,
                        roll: -8.0,
                    },
                    split: 15.0,
                    eyes: [eye_tilt(0.23, 0.42, -3.0), eye(0.19, 0.18)],
                },
            },
            PlushCharacterId::Yoshi => PlushCharacter {
                id: "yoshi",
                shape: ShapeId::Capsule,
                ink: 0xe94741,
                body_file: "yoshi-body.webp",
                pads: [
                    PlushPad {
                        short_side: 0.16,
                        kw: 4.3295,
                        kh: 3.8482,
                        dx: 0.0392,
                        dy: 0.0079,
                    },
                    PlushPad {
                        short_side: 0.15,
                        kw: 4.8648,
                        kh: 4.2527,
                        dx: -0.0284,
                        dy: 0.0129,
                    },
                ],
                face: Expression {
                    id: "plush-yoshi",
                    gaze: HeadGaze {
                        yaw: 11.0,
                        pitch: 20.0,
                        roll: 2.0,
                    },
                    split: 18.0,
                    eyes: [eye_tilt(0.3, 0.16, 17.0), eye_tilt(0.31, 0.15, -18.0)],
                },
            },
            PlushCharacterId::Fred => PlushCharacter {
                id: "fred",
                shape: ShapeId::Hexagon,
                ink: 0xefb428,
                body_file: "fred-body.webp",
                pads: [
                    PlushPad {
                        short_side: 0.46,
                        kw: 3.3406,
                        kh: 3.1682,
                        dx: 0.0394,
                        dy: -0.0356,
                    },
                    PlushPad {
                        short_side: 0.48,
                        kw: 3.3243,
                        kh: 2.9424,
                        dx: -0.0554,
                        dy: -0.0378,
                    },
                ],
                face: Expression {
                    id: "plush-fred",
                    gaze: HeadGaze {
                        yaw: 7.0,
                        pitch: -3.0,
                        roll: 0.0,
                    },
                    split: 21.0,
                    eyes: pair(0.46, 0.5),
                },
            },
        }
    }
}

/// Animation state accepted by the plush avatar.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum PlushState {
    Idle,
    Thinking,
    Wink,
    Wide,
    Notify,
    Asleep,
    Failed,
}

impl PlushState {
    pub const ALL: [PlushState; 7] = [
        PlushState::Idle,
        PlushState::Thinking,
        PlushState::Wink,
        PlushState::Wide,
        PlushState::Notify,
        PlushState::Asleep,
        PlushState::Failed,
    ];

    pub fn id(self) -> &'static str {
        match self {
            PlushState::Idle => "idle",
            PlushState::Thinking => "thinking",
            PlushState::Wink => "wink",
            PlushState::Wide => "wide",
            PlushState::Notify => "notify",
            PlushState::Asleep => "asleep",
            PlushState::Failed => "failed",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|s| s.id() == id)
    }
}

// Plush motion constants from src/plush/motion.ts.
pub const THINK_X: f32 = 0.62;
pub const THINK_Y: f32 = -1.3;
pub const THINK_SCALE: f32 = 0.6;

/// Thinking dots above the plush head at `t` seconds, with visibility `v`.
pub fn thinking_dots(t: f32, visibility: f32) -> Vec<DotRender> {
    if visibility < 1e-3 {
        return Vec::new();
    }
    DOT_X
        .iter()
        .enumerate()
        .map(|(i, &x)| {
            let k = dot_pulse(t, i);
            DotRender {
                x: THINK_X + x * THINK_SCALE,
                y: THINK_Y,
                r: DOT_R * THINK_SCALE * (1.0 + (DOT_PEAK - 1.0) * k) * (0.5 + 0.5 * visibility),
                opacity: visibility * (0.55 + 0.45 * k),
            }
        })
        .collect()
}

/// A floating "Z" for the asleep state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SleepZ {
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub opacity: f32,
}

const Z_LIFE: f32 = 3.0;
const Z_COUNT: usize = 3;
const Z_FROM: (f32, f32) = (0.55, -0.74);
const Z_TO: (f32, f32) = (1.25, -1.38);
const Z_SIZE: (f32, f32) = (0.1, 0.2);

/// Floating Zs above the asleep plush at `t` seconds, with visibility `v`.
pub fn sleep_zs(t: f32, visibility: f32) -> Vec<SleepZ> {
    if visibility < 1e-3 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for i in 0..Z_COUNT {
        let u = (t / Z_LIFE - i as f32 / Z_COUNT as f32).rem_euclid(1.0);
        let alpha = clamp(u / 0.15, 0.0, 1.0) * clamp((1.0 - u) / 0.45, 0.0, 1.0);
        if alpha * visibility < 1e-3 {
            continue;
        }
        out.push(SleepZ {
            x: lerp(Z_FROM.0, Z_TO.0, u) + (u * TAU).sin() * 0.04,
            y: lerp(Z_FROM.1, Z_TO.1, u),
            size: lerp(Z_SIZE.0, Z_SIZE.1, u),
            opacity: alpha * visibility,
        });
    }
    out
}

/// The face for the plush `asleep` state: closed lids on the sleepy gaze.
pub fn asleep_face() -> Expression {
    let sleepy = ExpressionId::Sleepy.expression();
    let closed = EyeCfg {
        w: 0.3,
        h: 0.089, // the wink state's closed-eye height
        tilt: 0.0,
        open: 1.0,
    };
    Expression {
        id: "plush-asleep",
        gaze: sleepy.gaze,
        split: sleepy.split,
        eyes: [closed, closed],
    }
}

/// The face for the plush `failed` state: the larger eye reused on both sides
/// with the sad gaze and tilt (port of `failedFace`).
pub fn failed_face(base: &Expression) -> Expression {
    let sad = ExpressionId::Sad.expression();
    let open_eye = if base.eyes[1].w * base.eyes[1].h > base.eyes[0].w * base.eyes[0].h {
        1
    } else {
        0
    };
    let src = base.eyes[open_eye];
    let (w, h0) = (src.w, src.h);
    const FAILED_ASPECT: f32 = 1.8;
    const ROUND_RANGE: (f32, f32) = (0.6, 1.7);
    let h = if w / h0 > ROUND_RANGE.0 && w / h0 < ROUND_RANGE.1 {
        w / FAILED_ASPECT
    } else {
        h0
    };
    let active = |i: usize| EyeCfg {
        w,
        h,
        tilt: sad.eyes[i].tilt,
        open: 1.0,
    };
    Expression {
        id: "plush-failed",
        gaze: sad.gaze,
        split: base.split,
        eyes: [active(0), active(1)],
    }
}

/// Head-shake offset (degrees of yaw) for the plush `failed` state at `t`.
pub fn failed_shake(t: f32) -> f32 {
    const SHAKE_YAW: f32 = 12.0;
    const SHAKE: f32 = 0.8;
    if t <= 0.0 || t >= SHAKE {
        0.0
    } else {
        SHAKE_YAW * (2.0 * TAU * t / SHAKE).sin() * (std::f32::consts::PI * t / SHAKE).sin()
    }
}

// ---------------------------------------------------------------------------
// Tint ramp (port of src/plush/tint.ts)
// ---------------------------------------------------------------------------

/// Median brightness of the neutral body assets.
pub const GRAY_MIDPOINT: f32 = 0.55;
const TINT_GAMMA: f32 = 0.6;
const TINT_SHEEN: f32 = 0.08;

fn lin(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn srgb(c: f32) -> f32 {
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Build the 256-entry color lookup table that maps a grayscale plush texture
/// to `hex` (`0xRRGGBB`). Midtones approximate the requested color; `gamma`
/// shapes the shading and `sheen` adds white highlights. The returned table
/// stores consecutive red, green and blue bytes; gray level `g` starts at byte
/// `g * 3`.
pub fn tint_ramp(hex: u32) -> [u8; 768] {
    let ink = [
        lin(((hex >> 16) & 0xff) as f32 / 255.0),
        lin(((hex >> 8) & 0xff) as f32 / 255.0),
        lin((hex & 0xff) as f32 / 255.0),
    ];
    let mid = lin(GRAY_MIDPOINT);
    let mut out = [0u8; 768];
    for g in 0..256usize {
        let gf = g as f32 / 255.0;
        let l = lin(gf);
        let k = (l / mid).powf(TINT_GAMMA);
        let highlight = TINT_SHEEN
            * if gf > GRAY_MIDPOINT {
                ((gf - GRAY_MIDPOINT) / (1.0 - GRAY_MIDPOINT)).powi(2)
            } else {
                0.0
            };
        for c in 0..3 {
            let v = (ink[c] * k).min(1.0);
            out[g * 3 + c] = (srgb(v + (1.0 - v) * highlight) * 255.0).round() as u8;
        }
    }
    out
}

/// Apply a tint ramp to a grayscale RGBA image in place, using the red channel
/// as the gray level and preserving alpha. Returns the number of pixels
/// recolored.
pub fn apply_tint(pixels: &mut [u8], ramp: &[u8; 768]) -> usize {
    let mut count = 0;
    for px in pixels.as_chunks_mut::<4>().0 {
        let g = px[0] as usize * 3;
        px[0] = ramp[g];
        px[1] = ramp[g + 1];
        px[2] = ramp[g + 2];
        count += 1;
    }
    count
}

// ---------------------------------------------------------------------------
// Bot lifecycle → Bloub state mapping
// ---------------------------------------------------------------------------

/// The canonical Bloub flat state for a Native Code bot status string.
///
/// Mapping of the real bot lifecycle onto Bloub states:
/// - `idle` → [`FlatState::Idle`]
/// - `thinking` / `working` → [`FlatState::Thinking`] (pulsing dots)
/// - `waiting` / `needs-you` → [`FlatState::Notify`] (badge)
/// - `blocked` / `error` → [`FlatState::Alert`] (shaking exclamation)
/// - `done` → [`FlatState::Wink`]
pub fn flat_state_for_status(status: &str) -> FlatState {
    match status {
        "thinking" | "working" => FlatState::Thinking,
        "waiting" | "needs-you" => FlatState::Notify,
        "blocked" | "error" => FlatState::Alert,
        "done" => FlatState::Wink,
        _ => FlatState::Idle,
    }
}

/// The canonical Bloub plush state for a Native Code bot status string.
///
/// - `idle` → [`PlushState::Idle`]
/// - `thinking` / `working` → [`PlushState::Thinking`] (dots above the head)
/// - `waiting` / `needs-you` → [`PlushState::Notify`]
/// - `blocked` / `error` → [`PlushState::Failed`] (shake + sad face)
/// - `done` → [`PlushState::Wink`]
pub fn plush_state_for_status(status: &str) -> PlushState {
    match status {
        "thinking" | "working" => PlushState::Thinking,
        "waiting" | "needs-you" => PlushState::Notify,
        "blocked" | "error" => PlushState::Failed,
        "done" => PlushState::Wink,
        _ => PlushState::Idle,
    }
}

// ---------------------------------------------------------------------------
// Avatar id resolution (legacy mascot ids → Bloub avatars)
// ---------------------------------------------------------------------------

/// A resolved Bloub avatar: either a flat shape or a plush character.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum BloubAvatar {
    /// A flat vector shape with expressions and states.
    Flat(ShapeId),
    /// A textured plush character with its own artwork.
    Plush(PlushCharacterId),
}

impl BloubAvatar {
    /// The stable string id, prefixed so flat and plush namespaces never
    /// collide: `flat:<shape>` or `plush:<character>`.
    pub fn id(self) -> String {
        match self {
            BloubAvatar::Flat(shape) => format!("flat:{}", shape.id()),
            BloubAvatar::Plush(character) => format!("plush:{}", character.id()),
        }
    }

    /// Resolve a stable id back to an avatar.
    pub fn from_id(id: &str) -> Option<Self> {
        if let Some(shape) = id.strip_prefix("flat:") {
            ShapeId::from_id(shape).map(BloubAvatar::Flat)
        } else if let Some(character) = id.strip_prefix("plush:") {
            PlushCharacterId::from_id(character).map(BloubAvatar::Plush)
        } else {
            None
        }
    }
}

/// Resolve any saved mascot id — current `MASCOTS`/`BLOB_MASCOTS` names,
/// legacy pixel-sprite names, Bloub flat shape ids, Bloub plush character ids
/// and `flat:`/`plush:`-prefixed ids — to a Bloub avatar.
///
/// Mapping rationale (keeps existing bots visually close to their old pick):
/// - SVG-avatar mascots map to the closest flat shape: ghost→ghost,
///   cloud→cloud, egg→droplet, star→diamond, cat→triangle (ears),
///   rocket→capsule, brain→cloud, book→square, shield→pentagon,
///   bunny→jellyfish.
/// - The P0 procedural plush blobs map to plush characters by silhouette:
///   blob→malu (circle), mochi→fred (hexagon), bean→yoshi (capsule),
///   sprout→cloe (triangle), pebble→nexo (squircle), puff→vita (hexagon).
/// - Legacy pixel-sprite names follow the same mapping as their current
///   targets (invader→star→diamond, robot→brain→cloud, …).
/// - Bloub's own ids resolve directly: the 14 shape names and the 6 character
///   names, plus the explicit `flat:`/`plush:` prefixes.
pub fn resolve_bloub_avatar(name: &str) -> Option<BloubAvatar> {
    // Explicit prefixed ids first.
    if let Some(avatar) = BloubAvatar::from_id(name) {
        return Some(avatar);
    }
    // Bloub plush character names resolve to plush.
    if let Some(character) = PlushCharacterId::from_id(name) {
        return Some(BloubAvatar::Plush(character));
    }
    Some(match name {
        // Bloub flat shape names that do not collide with legacy mascots.
        "circle" => BloubAvatar::Flat(ShapeId::Circle),
        "squircle" => BloubAvatar::Flat(ShapeId::Squircle),
        "capsule" => BloubAvatar::Flat(ShapeId::Capsule),
        "triangle" => BloubAvatar::Flat(ShapeId::Triangle),
        "hexagon" => BloubAvatar::Flat(ShapeId::Hexagon),
        "droplet" => BloubAvatar::Flat(ShapeId::Droplet),
        "square" => BloubAvatar::Flat(ShapeId::Square),
        "diamond" => BloubAvatar::Flat(ShapeId::Diamond),
        "pentagon" => BloubAvatar::Flat(ShapeId::Pentagon),
        "jellyfish" => BloubAvatar::Flat(ShapeId::Jellyfish),
        "octopus" => BloubAvatar::Flat(ShapeId::Octopus),
        // Current SVG-avatar mascots → closest flat shape.
        "ghost" => BloubAvatar::Flat(ShapeId::Ghost),
        "cloud" => BloubAvatar::Flat(ShapeId::Cloud),
        "egg" => BloubAvatar::Flat(ShapeId::Droplet),
        "star" => BloubAvatar::Flat(ShapeId::Diamond),
        "cat" => BloubAvatar::Flat(ShapeId::Triangle),
        "rocket" => BloubAvatar::Flat(ShapeId::Capsule),
        "brain" => BloubAvatar::Flat(ShapeId::Cloud),
        "book" => BloubAvatar::Flat(ShapeId::Square),
        "shield" => BloubAvatar::Flat(ShapeId::Pentagon),
        "bunny" => BloubAvatar::Flat(ShapeId::Jellyfish),
        // P0 procedural plush blobs → plush characters.
        "blob" => BloubAvatar::Plush(PlushCharacterId::Malu),
        "mochi" => BloubAvatar::Plush(PlushCharacterId::Fred),
        "bean" => BloubAvatar::Plush(PlushCharacterId::Yoshi),
        "sprout" => BloubAvatar::Plush(PlushCharacterId::Cloe),
        "pebble" => BloubAvatar::Plush(PlushCharacterId::Nexo),
        "puff" => BloubAvatar::Plush(PlushCharacterId::Vita),
        // Legacy pixel-sprite names (same targets as resolve_mascot).
        "invader" => BloubAvatar::Flat(ShapeId::Diamond),
        "robot" => BloubAvatar::Flat(ShapeId::Cloud),
        "skull" => BloubAvatar::Flat(ShapeId::Square),
        "crab" => BloubAvatar::Flat(ShapeId::Pentagon),
        "mushroom" => BloubAvatar::Flat(ShapeId::Cloud),
        "dino" => BloubAvatar::Flat(ShapeId::Jellyfish),
        "frog" => BloubAvatar::Flat(ShapeId::Droplet),
        _ => return None,
    })
}

/// A deterministic default Bloub avatar for a bot name that has no saved
/// mascot: a plush character chosen by stable hash, so new bots get a textured
/// character out of the box while existing saved ids keep resolving.
pub fn default_bloub_avatar(seed: &str) -> BloubAvatar {
    let hash = seed
        .encode_utf16()
        .fold(0u32, |h, c| h.wrapping_mul(31).wrapping_add(u32::from(c)));
    BloubAvatar::Plush(PlushCharacterId::ALL[hash as usize % PlushCharacterId::ALL.len()])
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_fourteen_shapes_have_distinct_deterministic_radii() {
        let mut seen = std::collections::HashSet::new();
        for shape in ShapeId::ALL {
            let radii = shape.radii();
            assert_eq!(radii.len(), PROFILE_SAMPLES);
            assert_eq!(radii, shape.radii(), "{} is deterministic", shape.id());
            assert!(
                radii.iter().all(|r| r.is_finite() && *r > 0.0),
                "{} radii are positive finite",
                shape.id()
            );
            let key: Vec<u32> = radii.iter().map(|r| r.to_bits()).collect();
            assert!(seen.insert(key), "{} has a distinct outline", shape.id());
        }
        assert_eq!(seen.len(), 14);
    }

    #[test]
    fn shape_ids_round_trip() {
        for shape in ShapeId::ALL {
            assert_eq!(ShapeId::from_id(shape.id()), Some(shape));
        }
        assert_eq!(ShapeId::from_id("missing"), None);
    }

    #[test]
    fn circle_radii_are_all_one() {
        assert!(ShapeId::Circle.radii().iter().all(|r| *r == 1.0));
    }

    #[test]
    fn all_sixteen_expressions_are_distinct_and_round_trip() {
        let mut ids = std::collections::HashSet::new();
        for expr in ExpressionId::ALL {
            let e = expr.expression();
            assert_eq!(e.id, expr.id());
            assert!(ids.insert(e.id), "{} is unique", e.id);
            assert_eq!(ExpressionId::from_id(expr.id()), Some(expr));
            assert!(e.split > 0.0, "{} has positive split", e.id);
            for eye in e.eyes {
                assert!(eye.w > 0.0 && eye.h > 0.0, "{} eyes have size", e.id);
                assert!(
                    eye.open > 0.0 && eye.open <= 1.0,
                    "{} eye open in (0,1]",
                    e.id
                );
            }
        }
        assert_eq!(ids.len(), 16);
        assert_eq!(ExpressionId::from_id("missing"), None);
    }

    #[test]
    fn eye_projection_is_deterministic_and_depth_ordered() {
        let gaze = REST_GAZE;
        let a = eye_poses(&gaze, BODY_RADIUS, EYE_SPLIT);
        let b = eye_poses(&gaze, BODY_RADIUS, EYE_SPLIT);
        assert_eq!(a, b, "projection is deterministic");
        let turned = eye_poses(
            &HeadGaze {
                yaw: 40.0,
                pitch: 0.0,
                roll: 0.0,
            },
            BODY_RADIUS,
            EYE_SPLIT,
        );
        assert!(turned[1].depth < turned[0].depth, "far eye has less depth");
        let straight = eye_poses(
            &HeadGaze {
                yaw: 0.0,
                pitch: 0.0,
                roll: 0.0,
            },
            BODY_RADIUS,
            EYE_SPLIT,
        );
        assert!((straight[0].depth - straight[1].depth).abs() < 1e-4);
    }

    #[test]
    fn eye_visibility_fades_the_far_eye() {
        assert_eq!(eye_visibility(1.0), 1.0);
        assert_eq!(eye_visibility(0.02), 0.0);
        assert_eq!(eye_visibility(-1.0), 0.0);
        assert!(eye_visibility(0.07) > 0.0 && eye_visibility(0.07) < 1.0);
    }

    #[test]
    fn blink_scale_bounds() {
        assert!((blink_scale(1.0) - 1.0).abs() < 1e-6);
        assert!((blink_scale(0.0) - 0.06).abs() < 1e-6);
        assert!(blink_scale(0.5) > 0.06 && blink_scale(0.5) < 1.0);
    }

    #[test]
    fn liveliness_is_deterministic_and_blinks() {
        let a = liveliness(2.0, 1.0, true);
        let b = liveliness(2.0, 1.0, true);
        assert_eq!(a, b, "liveliness is deterministic");
        let mid_blink = liveliness(1.4 + 0.09, 1.0, true);
        assert!(mid_blink.lid < 1.0, "lid closes during a blink");
        let resting = liveliness(1.0, 1.0, true);
        assert_eq!(resting.lid, 1.0, "lid is open between blinks");
        let no_blink = liveliness(1.4 + 0.09, 1.0, false);
        assert_eq!(no_blink.lid, 1.0, "blink=false keeps the lid open");
        let still = liveliness(2.0, 0.0, true);
        assert_eq!(still.d_yaw, 0.0);
        assert_eq!(still.d_pitch, 0.0);
    }

    #[test]
    fn closed_path_is_a_closed_cubic_curve() {
        let points: Vec<(f32, f32)> = (0..8)
            .map(|i| {
                let a = i as f32 / 8.0 * TAU;
                (a.cos() * 10.0, a.sin() * 10.0)
            })
            .collect();
        let path = closed_path(&points);
        assert!(path.starts_with('M'), "starts with a move");
        assert!(path.ends_with('Z'), "closes the curve");
        assert_eq!(path.matches('C').count(), 8, "one cubic per segment");
        assert_eq!(closed_path(&points), path, "deterministic");
        assert!(closed_path(&points[..2]).is_empty(), "fewer than 3 points");
    }

    #[test]
    fn capsule_path_is_a_closed_rounded_rect() {
        let path = capsule_path(20.0, 40.0);
        assert!(path.starts_with('M'));
        assert!(path.ends_with('Z'));
        assert_eq!(path.matches('A').count(), 4, "four rounded corners");
        assert_eq!(
            path.matches('L').count(),
            3,
            "three straight edges (Z closes the fourth)"
        );
    }

    #[test]
    fn silhouette_blend_lerps_every_sample() {
        let a = Silhouette::circle(1.0);
        let mut b = Silhouette::circle(0.5);
        b.cx = 0.2;
        let mid = Silhouette::blend(&a, &b, 0.5, 0.0);
        assert!(mid.radii.iter().all(|r| (*r - 0.75).abs() < 1e-5));
        assert!((mid.cx - 0.1).abs() < 1e-5);
        let end = Silhouette::blend(&a, &b, 1.0, 0.0);
        assert_eq!(end.radii, b.radii);
        assert_eq!(end.cx, b.cx);
    }

    #[test]
    fn silhouette_to_points_scales_and_centers() {
        let sil = Silhouette::circle(1.0);
        let points = sil.to_points(100.0);
        assert!((points[0].0 - 100.0).abs() < 1e-3);
        assert!(points[0].1.abs() < 1e-3);
        assert!(points[16].0.abs() < 1e-2);
        assert!((points[16].1 - 100.0).abs() < 1e-2);
    }

    #[test]
    fn radius_at_angle_interpolates() {
        let radii = [1.0; PROFILE_SAMPLES];
        assert!((radius_at_angle(&radii, 0.0) - 1.0).abs() < 1e-6);
        assert!((radius_at_angle(&radii, TAU) - 1.0).abs() < 1e-6);
        assert!((radius_at_angle(&radii, -1.0) - 1.0).abs() < 1e-6);
        let mut stepped = [1.0; PROFILE_SAMPLES];
        stepped[0] = 2.0;
        let half = radius_at_angle(&stepped, TAU / PROFILE_SAMPLES as f32 * 0.5);
        assert!((half - 1.5).abs() < 1e-4);
    }

    #[test]
    fn every_flat_state_samples_a_valid_pose() {
        for state in FlatState::ALL {
            for t in [0.0, 0.45, 1.1, 2.4] {
                let pose = state.pose(t);
                assert!(
                    pose.sil.radii.iter().all(|r| r.is_finite() && *r >= 0.0),
                    "{}/{t} radii valid",
                    state.id()
                );
                assert!(pose.eye_alpha >= 0.0 && pose.eye_alpha <= 1.0);
                assert!(pose.body_alpha >= 0.0 && pose.body_alpha <= 1.0);
                for dot in &pose.dots {
                    assert!(dot.r >= 0.0 && dot.opacity >= 0.0 && dot.opacity <= 1.0);
                }
            }
            assert!(state.duration() > 0.0);
            assert!(state.morph() > 0.0);
            assert!(state.pose_time() >= 0.0);
        }
    }

    #[test]
    fn flat_state_ids_round_trip() {
        for state in FlatState::ALL {
            assert_eq!(FlatState::from_id(state.id()), Some(state));
        }
        assert_eq!(FlatState::from_id("missing"), None);
    }

    #[test]
    fn thinking_state_pulses_three_dots() {
        let pose = FlatState::Thinking.pose(1.1);
        assert_eq!(pose.eye_alpha, 0.0, "thinking hides the eyes");
        assert_eq!(pose.dots.len(), 2, "two side dots plus the body dot");
        assert!((pose.sil.cx - DOT_X[1]).abs() < 1e-4);
        let earlier = FlatState::Thinking.pose(0.2);
        let later = FlatState::Thinking.pose(1.1);
        assert_ne!(
            earlier.dots[0].r, later.dots[0].r,
            "dot radius changes over the cycle"
        );
    }

    #[test]
    fn notify_state_shows_a_badge() {
        let pose = FlatState::Notify.pose(0.9);
        let badge = pose.notif.expect("notify has a badge");
        assert!(badge.r > 0.0);
        assert!(badge.notch > badge.r, "the cutout is larger than the badge");
        assert!(badge.x > 0.0 && badge.y < 0.0, "badge sits top-right");
        let early = FlatState::Notify.pose(0.05).notif.unwrap();
        let settled = FlatState::Notify.pose(1.5).notif.unwrap();
        assert!(early.r != settled.r, "badge animates in");
    }

    #[test]
    fn alert_and_exclaim_hide_eyes_and_show_a_mark() {
        for state in [FlatState::Alert, FlatState::Exclaim] {
            let pose = state.pose(0.8);
            assert_eq!(pose.eye_alpha, 0.0, "{} hides eyes", state.id());
            assert_eq!(pose.dots.len(), 1, "{} has the tear dot", state.id());
            let points = pose.sil.to_points(1.0);
            let min_x = points.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
            let max_x = points.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max);
            let min_y = points.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
            let max_y = points.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max);
            assert!(
                (max_y - min_y) > (max_x - min_x) * 1.5,
                "{} bar is taller than wide",
                state.id()
            );
        }
    }

    #[test]
    fn sleep_state_shrinks_to_a_bouncing_dot() {
        let pose = FlatState::Sleep.pose(0.45);
        assert_eq!(pose.eye_alpha, 0.0);
        assert!(pose.sil.radii[0] < 0.2, "the body is a small dot");
        let a = FlatState::Sleep.pose(0.0);
        let b = FlatState::Sleep.pose(0.3);
        assert_ne!(a.sil.cy, b.sil.cy, "the dot bounces");
    }

    #[test]
    fn dot_pulse_is_periodic_and_bounded() {
        for i in 0..3 {
            let a = dot_pulse(0.3, i);
            let b = dot_pulse(0.3 + 1.5, i);
            assert!((a - b).abs() < 1e-4, "dot {i} repeats every 1.5s");
            assert!((0.0..=1.0).contains(&a));
        }
    }

    #[test]
    fn pop_curve_bounces_then_settles() {
        assert!((pop_curve(0.0) - 1.0).abs() < 1e-6);
        assert!(pop_curve(NOTIF_TIME * 0.5) > 1.0, "overshoots mid-pop");
        assert!((pop_curve(NOTIF_TIME) - 1.0).abs() < 1e-6);
        assert!((pop_curve(10.0) - 1.0).abs() < 1e-6, "settles at 1");
    }

    #[test]
    fn all_six_plush_characters_are_complete() {
        let mut ids = std::collections::HashSet::new();
        for id in PlushCharacterId::ALL {
            let c = id.character();
            assert_eq!(c.id, id.id());
            assert!(ids.insert(c.id));
            assert_eq!(PlushCharacterId::from_id(c.id), Some(id));
            assert!(c.body_file.ends_with("-body.webp"));
            assert!(c.body_file.starts_with(c.id));
            assert!(c.ink <= 0xff_ff_ff, "ink is a 24-bit color");
            assert!(c.face.split > 0.0);
            for pad in c.pads {
                assert!(pad.short_side > 0.0);
                assert!(pad.kw > 0.0 && pad.kh > 0.0);
                assert!(pad.dx.abs() < 0.5 && pad.dy.abs() < 0.5);
            }
            let radii = c.shape.radii();
            assert!(radii.iter().all(|r| r.is_finite() && *r > 0.0));
        }
        assert_eq!(ids.len(), 6);
        assert_eq!(PlushCharacterId::from_id("missing"), None);
    }

    #[test]
    fn plush_state_ids_round_trip() {
        for state in PlushState::ALL {
            assert_eq!(PlushState::from_id(state.id()), Some(state));
        }
        assert_eq!(PlushState::from_id("missing"), None);
    }

    #[test]
    fn thinking_dots_scale_with_visibility() {
        assert!(thinking_dots(1.0, 0.0).is_empty());
        let full = thinking_dots(1.0, 1.0);
        assert_eq!(full.len(), 3);
        let half = thinking_dots(1.0, 0.5);
        assert_eq!(half.len(), 3);
        assert!(half[0].r < full[0].r, "faded dots are smaller");
        assert!(half[0].opacity < full[0].opacity);
        assert!(full.iter().all(|d| d.y < -1.0));
    }

    #[test]
    fn sleep_zs_float_up_and_fade() {
        assert!(sleep_zs(0.0, 0.0).is_empty());
        let zs = sleep_zs(1.5, 1.0);
        assert!(!zs.is_empty(), "Zs are visible mid-cycle");
        for z in &zs {
            assert!(z.opacity > 0.0 && z.opacity <= 1.0);
            assert!(z.size > 0.0);
            assert!(z.y < 0.0, "Zs float above the head");
        }
        assert_eq!(sleep_zs(1.5, 1.0), zs);
    }

    #[test]
    fn asleep_face_closes_both_eyes() {
        let face = asleep_face();
        assert_eq!(face.id, "plush-asleep");
        for eye in face.eyes {
            assert!(eye.h < 0.1, "closed lids are nearly flat");
        }
    }

    #[test]
    fn failed_face_reuses_the_larger_eye_with_sad_tilt() {
        let base = ExpressionId::Neutral.expression();
        let failed = failed_face(&base);
        assert_eq!(failed.id, "plush-failed");
        let sad = ExpressionId::Sad.expression();
        assert_eq!(failed.gaze, sad.gaze, "failed borrows the sad gaze");
        assert_eq!(failed.eyes[0].tilt, sad.eyes[0].tilt);
        assert_eq!(failed.eyes[1].tilt, sad.eyes[1].tilt);
        assert_eq!(failed.split, base.split, "keeps the base spacing");
        let larger = if base.eyes[1].w * base.eyes[1].h > base.eyes[0].w * base.eyes[0].h {
            base.eyes[1]
        } else {
            base.eyes[0]
        };
        assert_eq!(failed.eyes[0].w, larger.w);
        assert_eq!(failed.eyes[1].w, larger.w);
    }

    #[test]
    fn failed_shake_is_bounded_and_settles() {
        assert_eq!(failed_shake(0.0), 0.0);
        assert_eq!(failed_shake(1.0), 0.0, "settles after 0.8s");
        let mid = failed_shake(0.2);
        assert!(mid.abs() <= 12.0, "shake stays within SHAKE_YAW");
        assert_eq!(failed_shake(0.2), mid, "deterministic");
    }

    #[test]
    fn tint_ramp_maps_gray_to_color_with_highlights() {
        let ramp = tint_ramp(0xe45206);
        assert_eq!(ramp.len(), 768);
        assert!(ramp[0] < 0x40 && ramp[1] < 0x40 && ramp[2] < 0x40);
        let mid = (GRAY_MIDPOINT * 255.0) as usize * 3;
        assert!(ramp[mid] > ramp[mid + 2], "red channel leads for orange");
        let top = 255 * 3;
        assert!(ramp[top] > ramp[mid], "highlights brighten");
        assert_eq!(tint_ramp(0xe45206), ramp);
        assert_ne!(tint_ramp(0x22c377), ramp);
    }

    #[test]
    fn tint_ramp_preserves_monochrome_for_gray_target() {
        let ramp = tint_ramp(0x808080);
        for g in 0..256usize {
            let (r, gr, b) = (ramp[g * 3], ramp[g * 3 + 1], ramp[g * 3 + 2]);
            assert!(
                (r as i16 - gr as i16).abs() <= 2 && (gr as i16 - b as i16).abs() <= 2,
                "gray target stays near-neutral at level {g}: {r},{gr},{b}"
            );
        }
    }

    #[test]
    fn apply_tint_recolors_pixels_and_preserves_alpha() {
        let ramp = tint_ramp(0x3b93f0);
        let mut pixels = vec![128, 128, 128, 255, 255, 255, 255, 128];
        let count = apply_tint(&mut pixels, &ramp);
        assert_eq!(count, 2);
        assert_eq!(pixels[3], 255, "alpha untouched");
        assert_eq!(pixels[7], 128, "alpha untouched");
        let g = 128usize * 3;
        assert_eq!(
            [pixels[0], pixels[1], pixels[2]],
            [ramp[g], ramp[g + 1], ramp[g + 2]]
        );
        let w = 255usize * 3;
        assert_eq!(
            [pixels[4], pixels[5], pixels[6]],
            [ramp[w], ramp[w + 1], ramp[w + 2]]
        );
    }

    #[test]
    fn bot_status_maps_to_flat_states() {
        assert_eq!(flat_state_for_status("idle"), FlatState::Idle);
        assert_eq!(flat_state_for_status("thinking"), FlatState::Thinking);
        assert_eq!(flat_state_for_status("working"), FlatState::Thinking);
        assert_eq!(flat_state_for_status("waiting"), FlatState::Notify);
        assert_eq!(flat_state_for_status("needs-you"), FlatState::Notify);
        assert_eq!(flat_state_for_status("blocked"), FlatState::Alert);
        assert_eq!(flat_state_for_status("error"), FlatState::Alert);
        assert_eq!(flat_state_for_status("done"), FlatState::Wink);
        assert_eq!(flat_state_for_status("anything-else"), FlatState::Idle);
    }

    #[test]
    fn bot_status_maps_to_plush_states() {
        assert_eq!(plush_state_for_status("idle"), PlushState::Idle);
        assert_eq!(plush_state_for_status("thinking"), PlushState::Thinking);
        assert_eq!(plush_state_for_status("working"), PlushState::Thinking);
        assert_eq!(plush_state_for_status("waiting"), PlushState::Notify);
        assert_eq!(plush_state_for_status("needs-you"), PlushState::Notify);
        assert_eq!(plush_state_for_status("blocked"), PlushState::Failed);
        assert_eq!(plush_state_for_status("error"), PlushState::Failed);
        assert_eq!(plush_state_for_status("done"), PlushState::Wink);
        assert_eq!(plush_state_for_status("anything-else"), PlushState::Idle);
    }

    #[test]
    fn bloub_avatar_ids_round_trip() {
        for avatar in [
            BloubAvatar::Flat(ShapeId::Ghost),
            BloubAvatar::Flat(ShapeId::Octopus),
            BloubAvatar::Plush(PlushCharacterId::Nexo),
            BloubAvatar::Plush(PlushCharacterId::Fred),
        ] {
            let id = avatar.id();
            assert_eq!(BloubAvatar::from_id(&id), Some(avatar), "{id} round-trips");
        }
        assert_eq!(BloubAvatar::from_id("flat:missing"), None);
        assert_eq!(BloubAvatar::from_id("plush:missing"), None);
        assert_eq!(BloubAvatar::from_id("bare"), None);
    }

    #[test]
    fn every_current_and_legacy_mascot_resolves_to_a_bloub_avatar() {
        for name in [
            "ghost", "cat", "rocket", "brain", "star", "cloud", "egg", "book", "shield", "bunny",
            "blob", "mochi", "bean", "sprout", "pebble", "puff",
        ] {
            assert!(
                resolve_bloub_avatar(name).is_some(),
                "current mascot {name} resolves"
            );
        }
        for name in [
            "invader", "robot", "skull", "crab", "mushroom", "dino", "frog",
        ] {
            assert!(
                resolve_bloub_avatar(name).is_some(),
                "legacy mascot {name} resolves"
            );
        }
        for shape in ShapeId::ALL {
            assert!(
                resolve_bloub_avatar(shape.id()).is_some(),
                "shape {} resolves",
                shape.id()
            );
        }
        for character in PlushCharacterId::ALL {
            assert_eq!(
                resolve_bloub_avatar(character.id()),
                Some(BloubAvatar::Plush(character)),
                "character {} resolves to plush",
                character.id()
            );
        }
        assert_eq!(resolve_bloub_avatar("missing"), None);
    }

    #[test]
    fn plush_blob_mascots_map_to_plush_characters() {
        for name in ["blob", "mochi", "bean", "sprout", "pebble", "puff"] {
            assert!(
                matches!(resolve_bloub_avatar(name), Some(BloubAvatar::Plush(_))),
                "{name} maps to a plush character"
            );
        }
    }

    #[test]
    fn default_avatar_is_a_deterministic_plush_character() {
        let a = default_bloub_avatar("brody");
        let b = default_bloub_avatar("brody");
        assert_eq!(a, b, "same bot keeps the same default");
        assert!(matches!(a, BloubAvatar::Plush(_)));
        let picked: std::collections::HashSet<_> = ["brody", "gits", "emaily", "omiii", "atlas"]
            .iter()
            .map(|s| default_bloub_avatar(s))
            .collect();
        assert!(
            picked.len() > 1,
            "different bots can get different characters"
        );
    }

    #[test]
    fn blend_face_lerps_every_component() {
        let a = ExpressionId::Neutral.expression();
        let b = ExpressionId::Happy.expression();
        let mid = blend_face(&a, &b, 0.5);
        assert!((mid.split - (a.split + b.split) / 2.0).abs() < 1e-5);
        assert!((mid.gaze.yaw - (a.gaze.yaw + b.gaze.yaw) / 2.0).abs() < 1e-4);
        assert!((mid.eyes[0].w - (a.eyes[0].w + b.eyes[0].w) / 2.0).abs() < 1e-5);
        let end = blend_face(&a, &b, 1.0);
        assert_eq!(end.gaze, b.gaze);
        assert_eq!(end.eyes, b.eyes);
        assert_eq!(end.id, b.id, "the blend takes the target id");
    }
}
