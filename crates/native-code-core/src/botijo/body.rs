use super::{
    geometry::{lerp, Point},
    pose::Pose,
    shapes::{Mold, RAYS},
};
use std::f64::consts::TAU;

/// A finger pressed into the edge of the body.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Dent {
    pub angle: f64,
    pub depth: f64,
}

#[derive(Clone, Copy)]
pub struct Body {
    /// Edge of the body, one point per ray, on the 100 x 100 canvas.
    pub outline: [Point; RAYS],
    /// The same edge before it leans, which is where the face lives.
    pub edge: [Point; RAYS],
    /// Angle of the first ray.
    pub turn: f64,
    /// Horizontal and vertical stretch of the material.
    pub stretch: Point,
    /// Middle of the body once everything has moved it.
    pub middle: Point,
    settle: Settle,
}

const CENTER: f64 = 50.;
const THINNEST: f64 = 0.16;
const DENT_WIDTH: f64 = 0.62;
const HALF_HEIGHT: f64 = 40.;
const NEAREST: f64 = 1.;

fn ripple_at(angle: f64, time: f64, height: f64) -> f64 {
    if height == 0. {
        return 0.;
    }
    height
        * ((angle * 3. + time * 2.3).sin() * 0.034
            + (angle * 5. - time * 3.7).sin() * 0.016
            + (angle * 2. - time * 1.4).sin() * 0.022)
}

fn dent_at(angle: f64, dent: Dent) -> f64 {
    if dent.depth == 0. {
        return 0.;
    }
    let away = (angle - dent.angle).cos();
    let near = ((away - 1.) / (DENT_WIDTH * DENT_WIDTH)).exp();
    dent.depth * (near - 0.18)
}

/// How much wider a body gets at each height as it slumps.
pub fn sag_at(sag: f64, y: f64) -> f64 {
    let low = (y + HALF_HEIGHT) / (HALF_HEIGHT * 2.);
    1. + sag * (low - 0.42) * 0.42
}

#[derive(Clone, Copy)]
struct Settle {
    shift: Point,
    floor: f64,
    width: f64,
    height: f64,
    sag: f64,
    sway: f64,
    cos: f64,
    sin: f64,
}

impl Settle {
    fn place(&self, x: f64, y: f64) -> Point {
        let above = self.floor - y;
        [
            CENTER
                + self.shift[0]
                + x * self.width * sag_at(self.sag, y)
                + self.sway * above / HALF_HEIGHT,
            CENTER + self.shift[1] + self.floor - above * self.height,
        ]
    }

    fn carry(&self, x: f64, y: f64) -> Point {
        self.place(x * self.cos - y * self.sin, x * self.sin + y * self.cos)
    }
}

impl Body {
    pub fn new(mold: &Mold, pose: &Pose, time: f64, dent: Dent) -> Self {
        let lean = pose.tilt.to_radians();
        let settle = Settle {
            shift: [
                mold.shift[0],
                mold.shift[1] * (f64::from(mold.sides) * pose.roll).cos(),
            ],
            floor: mold.floor,
            width: pose.puff * (1. + pose.squash * 0.7) * (1. - THINNEST * pose.yaw.sin().powi(2)),
            height: pose.puff * (1. - pose.squash) * (1. - pose.sag * 0.07),
            sag: pose.sag,
            sway: pose.sway,
            cos: lean.cos(),
            sin: lean.sin(),
        };
        let edge: [Point; RAYS] = std::array::from_fn(|ray| {
            let angle = ray as f64 / RAYS as f64 * TAU + pose.roll;
            let wave =
                1. + ripple_at(angle + lean, time, pose.ripple) - dent_at(angle + lean, dent);
            let reach = (lerp(mold.radii[ray], mold.size, pose.melt) * wave).max(NEAREST);
            [angle.cos() * reach, angle.sin() * reach]
        });
        Self {
            outline: edge.map(|[x, y]| settle.carry(x, y)),
            edge,
            turn: pose.roll + lean,
            stretch: [settle.width, settle.height],
            middle: settle.place(0., 0.),
            settle,
        }
    }

    /// Carries a point of the resting body along with it.
    pub fn carry(&self, x: f64, y: f64) -> Point {
        self.settle.carry(x, y)
    }
}
