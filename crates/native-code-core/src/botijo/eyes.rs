//! Two eyes projected onto the moving body, or what a state turns them into.
use super::{
    body::Body,
    geometry::{lerp, Point},
    pose::Pose,
    shapes::Mold,
    traits::Eyes,
};
use std::f64::consts::{PI, TAU};

pub const EYE_POINTS: usize = 32;
pub type EyeOutline = [Point; EYE_POINTS];
/// The left one and the right one, each around its own middle.
pub type Gaze = [EyeOutline; 2];

/// Shapes the eyes can turn into.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Glyph {
    Heart,
    Star,
    Cross,
    Swirl,
    Chevron,
}

impl Glyph {
    fn point(self, step: f64, side: f64) -> Point {
        let turn = step * TAU;
        match self {
            Self::Heart => {
                let turn = turn + PI / 2.;
                let y = 13. * turn.cos()
                    - 5. * (2. * turn).cos()
                    - 2. * (3. * turn).cos()
                    - (4. * turn).cos();
                [1.12 * turn.sin().powi(3), 0.04 - y / 15.]
            }
            Self::Star => {
                let radius = 0.82 + 0.34 * (5. * (turn + PI / 2.)).cos();
                [turn.cos() * radius, turn.sin() * radius]
            }
            Self::Cross => {
                let spoke = (2. * (turn - TAU / 8.)).cos().abs();
                let radius = 0.34 + 0.86 * spoke.powi(5);
                [turn.cos() * radius, turn.sin() * radius]
            }
            Self::Swirl => {
                let outwards = step < 0.5;
                let along = if outwards { step * 2. } else { 2. - step * 2. };
                let turn = along * PI * 3.1;
                let radius = 0.16 + along * 0.92 + if outwards { 0. } else { 0.24 };
                [turn.cos() * radius, turn.sin() * radius]
            }
            Self::Chevron => {
                let y = turn.sin();
                [
                    side * (y.abs() - 0.5) * 1.15 + sign(turn.cos()) * 0.36,
                    y * 0.95,
                ]
            }
        }
    }
}

/// Width, height and corner of each pair.
const fn lens(eyes: Eyes) -> [f64; 3] {
    match eyes {
        Eyes::Pill => [7.4, 13.2, 9.],
        Eyes::Oval => [9.8, 13.4, 9.],
        Eyes::Dot => [8., 8., 9.],
        Eyes::Tall => [5.4, 16., 9.],
        Eyes::Block => [8.6, 10.8, 2.6],
        Eyes::Big => [13.4, 16.4, 9.],
    }
}

const GAP: f64 = 9.9;
const LIFT: f64 = 2.6;
const ROOMY: f64 = 38.;
const GLYPH_SIZE: f64 = 6.6;
const LINE: f64 = 3.7;
const BOW: f64 = 11.6;
const RISE: f64 = 4.8;
const LID: f64 = 0.62;
const APART: f64 = 1.4;
const BEHIND: f64 = 0.06;
const SLIT: f64 = 0.17;
const SMALL_BOOST: f64 = 1.2;
const WHIRL: f64 = TAU / 1.6;
const FAINT: f64 = 0.15;
const TALL: f64 = 6.6;
const THINNEST: f64 = 0.1;

fn sign(value: f64) -> f64 {
    if value == 0. {
        0.
    } else {
        value.signum()
    }
}

fn boxed(angle: f64, half_width: f64, half_height: f64, corner: f64) -> Point {
    let bend = corner.min(half_width).min(half_height);
    let (down, across) = angle.sin_cos();
    [
        sign(across) * (half_width - bend) + across * bend,
        sign(down) * (half_height - bend) + down * bend,
    ]
}

fn bowed(angle: f64, half_width: f64, rise: f64) -> Point {
    let thick = LINE / 2.;
    let straight = half_width - thick;
    let x = angle.cos() * half_width;
    let base = x.clamp(-straight, straight);
    let past = x - base;
    let y = sign(angle.sin()) * (thick * thick - past * past).max(0.).sqrt();
    let turn = (2. * rise * base / (half_width * half_width)).atan();
    [
        base + past * turn.cos() - y * turn.sin(),
        rise * ((base / half_width).powi(2) - 0.4) + past * turn.sin() + y * turn.cos(),
    ]
}

fn eye_outline(eyes: Eyes, pose: &Pose, side: f64) -> EyeOutline {
    let [width, height, corner] = lens(eyes);
    let winking = (side * pose.wink).clamp(0., 1.);
    let open = (pose.open * (1. - winking)).clamp(SLIT, 1.3);
    let bend = pose.arc.abs().clamp(0., 1.);
    let half_width = (width * pose.wide).max(THINNEST) / 2.;
    let half_height = height * open / 2.;
    let bow_width = (width * 1.24).max(BOW) / 2.;
    let lid = LID * pose.slant.abs() - 1.;
    std::array::from_fn(|index| {
        let angle = (index as f64 + 0.5) / EYE_POINTS as f64 * TAU;
        let [x, y] = boxed(angle, half_width, half_height, corner);
        let brow = lid - pose.slant * side * x * LID / half_width;
        let shut = y.max(brow * half_height);
        if bend == 0. {
            return [x, shut];
        }
        let [bow_x, bow_y] = bowed(angle, bow_width, sign(pose.arc) * RISE);
        [lerp(x, bow_x, bend), lerp(shut, bow_y, bend)]
    })
}

pub fn gaze_of(eyes: Eyes, pose: &Pose, time: f64, glyph: Option<Glyph>) -> Gaze {
    [-1., 1.].map(|side| {
        let Some(glyph) = glyph else {
            return eye_outline(eyes, pose, side);
        };
        let (sin, cos) = if glyph == Glyph::Swirl {
            (time * -WHIRL).sin_cos()
        } else {
            (0., 1.)
        };
        std::array::from_fn(|index| {
            let [x, y] = glyph
                .point(index as f64 / EYE_POINTS as f64, side)
                .map(|value| value * GLYPH_SIZE);
            [x * cos - y * sin, x * sin + y * cos]
        })
    })
}

#[derive(Clone, Copy, Debug)]
pub struct Glint {
    pub center: Point,
    pub radii: Point,
}

pub struct Face {
    /// An eye turned away from you is empty.
    pub eyes: [Vec<Point>; 2],
    pub glints: Vec<Glint>,
}

fn extent_of(outline: &EyeOutline) -> Point {
    outline.iter().fold([0., 0.], |[width, height], [x, y]| {
        [f64::max(width, x.abs()), f64::max(height, y.abs())]
    })
}

/// Where the light catches an eye, and how large it is.
fn spark_of([width, height]: Point, pose: &Pose, glyph: Option<Glyph>) -> [f64; 3] {
    if let Some(glyph) = glyph {
        return [-0.46, -0.42, if glyph == Glyph::Heart { 1.45 } else { 0. }];
    }
    let awake = (height / width * 2. - 1.).clamp(0., 1.);
    let straight = (1. - pose.arc.abs() * 2.).clamp(0., 1.);
    [
        -0.26,
        -0.47,
        width.min(height) * 0.4 * awake * straight * pose.glint,
    ]
}

/// How far the eyes can go to either side from where they look. The edge
/// counts less the farther up or down it is, and `blur` rounds its corners
/// off, so the eyes never slide in jerks.
fn reach_from(edge: &[Point], [x, y]: Point, height: f64, blur: f64) -> f64 {
    let sum: f64 = edge
        .iter()
        .map(|[edge_x, edge_y]| {
            let away = (edge_y - y).abs();
            let cost = (edge_x - x).abs() + away.powi(3) * 0.4 / (height * height);
            (-cost / blur).exp()
        })
        .sum();
    if sum > 0. {
        -sum.ln() * blur
    } else {
        0.
    }
}

/// Projects both eyes onto the moving body.
pub fn face_of(
    mold: &Mold,
    gap: f64,
    small: bool,
    body: &Body,
    pose: &Pose,
    gaze: &Gaze,
    glyph: Option<Glyph>,
) -> Face {
    let room = mold.room;
    let scale = (room + ROOMY) / (ROOMY * 2.) * if small { SMALL_BOOST } else { 1. };
    let face_x = mold.face[0];
    let face_y = mold.face[1] * (f64::from(mold.sides) * pose.roll).cos() - LIFT * scale;
    let extents = [extent_of(&gaze[0]), extent_of(&gaze[1])];
    let width = extents[0][0].max(extents[1][0]);
    let height = extents[0][1].max(extents[1][1]).max(TALL);
    let line = [face_x, face_y - pose.pitch.sin() * room];
    let free = reach_from(
        &body.edge,
        line,
        (height * scale * pose.grow).max(1.),
        room * 0.08,
    );
    let reach = free.max(room * 0.4);
    let grow = pose.grow.min(reach * 0.5 / (width * scale));
    let apart = (GAP * gap).max(width * grow + APART) * scale;
    let size = scale * grow;
    let mut glints = Vec::new();
    let place = |x: f64, y: f64| {
        body.carry(
            face_x + (x / reach + pose.yaw).sin() * reach,
            face_y + (y / room - pose.pitch).sin() * room,
        )
    };
    let mut eye = |index: usize, side: f64| {
        let extent = extents[index];
        let middle = side * apart.min(reach);
        let facing = (middle / reach + pose.yaw).cos();
        if facing < BEHIND {
            return Vec::new();
        }
        let [spark_x, spark_y, spark] = spark_of(extent, pose, glyph);
        let radius = spark * size * pose.puff;
        if radius >= FAINT {
            glints.push(Glint {
                center: place(
                    middle + extent[0] * spark_x * size,
                    extent[1] * spark_y * size,
                ),
                radii: [radius * facing, radius],
            });
        }
        gaze[index]
            .iter()
            .map(|[x, y]| place(middle + x * size, y * size))
            .collect()
    };
    let eyes = [eye(0, -1.), eye(1, 1.)];
    Face { eyes, glints }
}
