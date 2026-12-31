//! A dot or a sign pinned to a corner of the silhouette, in its same finish.
use super::{
    color::coated,
    finish::{Finish, Tones},
    geometry::{round, Point},
    shapes::{DIRECTIONS, RAYS},
};
use std::f64::consts::TAU;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Badge {
    Dot,
    Question,
    Exclamation,
    Warning,
    Error,
    Success,
    Info,
}

/// The corner every Bot of the app wears its sign on.
const CORNER: Point = [1., -1.];

impl Badge {
    pub const ALL: [Self; 7] = [
        Self::Dot,
        Self::Question,
        Self::Exclamation,
        Self::Warning,
        Self::Error,
        Self::Success,
        Self::Info,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Dot => "dot",
            Self::Question => "question",
            Self::Exclamation => "exclamation",
            Self::Warning => "warning",
            Self::Error => "error",
            Self::Success => "success",
            Self::Info => "info",
        }
    }

    const fn color(self) -> u32 {
        match self {
            Self::Dot | Self::Error => 0xf43f4b,
            Self::Question => 0x3b6cff,
            Self::Exclamation => 0x8457ff,
            Self::Warning => 0xffc02e,
            Self::Success => 0x3ecb6b,
            Self::Info => 0x45b6ff,
        }
    }

    /// Midpoint curves around the sign itself, in its own space.
    fn outline(self) -> Vec<Point> {
        match self {
            Self::Dot => DIRECTIONS.map(|[x, y]| [10. * x, 10. * y]).to_vec(),
            Self::Question => vec![
                [-5., -3.],
                [-9., -2.],
                [-11.5, -4.],
                [-11.5, -7.5],
                [-10., -11.5],
                [-6.5, -14.],
                [-2.5, -16.],
                [1.5, -16.],
                [6., -15.5],
                [9.5, -13.],
                [11.5, -10.],
                [12.5, -6.],
                [11.5, -1.5],
                [9., 1.],
                [5., 4.],
                [2.5, 6.],
                [-1.5, 5.5],
                [-3.5, 2.5],
                [-3., -1.],
                [0.5, -3.],
                [3., -5.5],
                [2.5, -8.],
                [-2., -8.],
                [-3., -5.5],
            ],
            Self::Exclamation => vec![
                [-4., -3.5],
                [-4., -9.5],
                [-3., -14.],
                [1., -16.],
                [6.5, -15.],
                [9., -12.],
                [7.5, -6.5],
                [5.5, -1.],
                [2.5, 4.],
                [-1.5, 4.5],
                [-4., 3.],
            ],
            Self::Warning => vec![
                [-4., -3.5],
                [-4.5, -7.],
                [-5., -10.],
                [-5., -12.],
                [-4., -13.5],
                [-1.5, -15.],
                [1., -15.],
                [3.5, -14.],
                [5., -12.5],
                [5.5, -11.],
                [5., -8.5],
                [4.5, -5.],
                [3.5, 2.5],
                [0.5, 4.5],
                [-3.5, 3.],
            ],
            Self::Error => vec![
                [-13.5, 8.],
                [-10.5, 3.],
                [-7., 0.],
                [-10.5, -3.],
                [-13.5, -8.],
                [-12.25, -12.25],
                [-8., -13.5],
                [-3., -10.5],
                [0., -7.],
                [3., -10.5],
                [8., -13.5],
                [12.25, -12.25],
                [13.5, -8.],
                [10.5, -3.],
                [7., 0.],
                [10.5, 3.],
                [13.5, 8.],
                [12.25, 12.25],
                [8., 13.5],
                [3., 10.5],
                [0., 7.],
                [-3., 10.5],
                [-8., 13.5],
                [-12.25, 12.25],
            ],
            Self::Success => vec![
                [-8.5, 10.],
                [-12., 3.5],
                [-14.5, -3.],
                [-13.5, -6.5],
                [-9., -8.],
                [-3.5, -3.],
                [-4., -2.],
                [3.5, -8.5],
                [8.5, -12.5],
                [13., -13.5],
                [16., -9.],
                [13., -4.5],
                [8.5, 1.],
                [4.5, 6.],
                [-0.5, 12.],
                [-5., 13.],
            ],
            Self::Info => vec![
                [-5.5, 10.],
                [-5., 2.5],
                [-5., -2.],
                [0., -4.],
                [4.5, -2.],
                [5., 3.],
                [6., 10.5],
                [5., 14.5],
                [0., 16.5],
                [-5., 14.],
            ],
        }
    }

    /// Detached stop of a question mark, exclamation point or lowercase i.
    const fn dot(self) -> Option<[f64; 3]> {
        match self {
            Self::Question => Some([0.2, 11.6, 4.5]),
            Self::Exclamation => Some([-3.6, 11., 4.7]),
            Self::Warning => Some([0.1, 10.5, 4.2]),
            Self::Info => Some([-0.7, -10.8, 5.1]),
            Self::Dot | Self::Error | Self::Success => None,
        }
    }

    /// Short reflections following the bends of the sign.
    pub(super) const fn glint(self) -> &'static str {
        match self {
            Self::Dot => "M-7-2Q-5-7-.8-7",
            Self::Question => "M-8.8-7.1Q-6-13.3 1-13M-1.8 10.8q.4-1.1 1.6-1.4",
            Self::Exclamation => "M-1-4.9Q-.9-11.7 1-12.1M-6 10.2q.5-1.4 1.9-1.5",
            Self::Warning => "M-2.5-6.4Q-3.2-11.3-.7-11.7M-1.9 10q.2-1.2 1.6-1.6",
            Self::Error => "M-10.6-7C-12-9-10-11.9-7.4-10.3M3.6-7.5l3.2-2.7",
            Self::Success => "M-11.4-3.3Q-10-5.2-7.7-3.4M3.3-4.3Q7.7-9.3 11-9.9",
            Self::Info => "M-3.6-11Q-3.2-13-1.4-13.6M-2.9 4Q-3-1-.6-1",
        }
    }
}

/// A sign cut out of a finish, ready to follow an outline.
#[derive(Clone, Debug)]
pub struct Pin {
    pub kind: Badge,
    /// Chosen dye before light and shading.
    pub color: u32,
    pub colors: Tones,
    pub outline: Vec<Point>,
    pub dot: Option<[f64; 3]>,
    /// Encloses both the main outline and any detached dot.
    pub radius: f64,
    /// Space to cut out of a flat or outlined body around the sign.
    pub gap: f64,
    /// Width of the outline for the line finish. Zero for a filled one.
    pub border: f64,
    edges: [[f64; 3]; 11],
}

fn furthest(points: &[Point], x: f64, y: f64) -> f64 {
    points
        .iter()
        .map(|[a, b]| x * a + y * b)
        .fold(f64::NEG_INFINITY, f64::max)
}

impl Pin {
    pub fn new(kind: Badge, finish: Finish) -> Self {
        let color = kind.color();
        let outline = kind.outline();
        let dot = kind.dot();
        let radius = outline
            .iter()
            .map(|[x, y]| x.hypot(*y))
            .chain(dot.map(|[x, y, radius]| x.hypot(y) + radius))
            .fold(0., f64::max);
        let tones = Tones::new(color, finish);
        // Enough dye in the heart of a pearl for a red dot to read as red.
        let base = if finish == Finish::Pearl {
            coated(color, tones.base, 0.45)
        } else {
            color
        };
        let border = if finish == Finish::Line { 2.15 } else { 0. };
        // The eye-facing side of the sign, bounded by tangents every 15
        // degrees. Each normal is scaled so that one step towards the corner
        // adds one step of clearance.
        let gap = 1.3 + border / 2.;
        let edges = std::array::from_fn(|index| {
            let slope = ((index as f64 - 5.) * TAU / 24.).tan();
            let x = CORNER[0] * (1. + slope) / 2.;
            let y = CORNER[1] * (1. - slope) / 2.;
            let length = x.hypot(y);
            let end = dot.map_or(f64::NEG_INFINITY, |dot| {
                dot[2] * length - dot[0] * x - dot[1] * y
            });
            [x, y, furthest(&outline, -x, -y).max(end) + gap * length]
        });
        Self {
            kind,
            color,
            colors: Tones {
                base,
                ink: base,
                ..tones
            },
            outline,
            dot,
            radius,
            border,
            gap: if finish.recipe().rim > 0. { 0. } else { 1.4 },
            edges,
        }
    }

    /// Averages the directions of nearby points and follows that part of the
    /// outline, moving out just enough to clear both eyes.
    pub fn place(&self, outline: &[Point; RAYS], eyes: &[Vec<Point>; 2]) -> Point {
        let [dx, dy] = CORNER;
        let (x, y) = (50. + dx * 50., 50. + dy * 50.);
        let margin = self.radius + 2.5;
        let (mut across, mut down) = (0., 0.);
        for (point, direction) in outline.iter().zip(DIRECTIONS.iter()) {
            let away = (point[0] - x).powi(2) + (point[1] - y).powi(2);
            let weight = (-away / 300.).exp();
            across += direction[0] * weight;
            down += direction[1] * weight;
        }
        // Sample the quadratic between the two neighbouring midpoints.
        let ray = (1. + down.atan2(across) / TAU) * RAYS as f64;
        let at = super::geometry::round_up(ray);
        let t = ray - at + 0.5;
        let index = at as usize;
        let before = outline[(index + RAYS - 1) % RAYS];
        let middle = outline[index % RAYS];
        let after = outline[(index + 1) % RAYS];
        let edge = |axis: usize, sign: f64| {
            let point = (before[axis] * (1. - t).powi(2) + after[axis] * t * t) / 2.
                + middle[axis] * (0.5 + t * (1. - t));
            // Keep the sign in the canvas while the body itself fits there.
            (point + sign * 2.5).clamp(point.min(margin), point.max(100. - margin))
        };
        let (left, top) = (edge(0, dx), edge(1, dy));
        let mut push = 0_f64;
        for eye in eyes {
            let mut clearance = f64::INFINITY;
            for [nx, ny, reach] in self.edges {
                let along = furthest(eye, nx, ny) - left * nx - top * ny;
                clearance = clearance.min(along + reach);
            }
            push = push.max(clearance);
        }
        [left + push * dx, top + push * dy]
    }
}

/// Fades with a body that is popping into view.
pub fn badge_opacity(puff: f64) -> f64 {
    round((puff * 2.).clamp(0., 1.))
}
