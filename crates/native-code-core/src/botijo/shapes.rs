//! Bodies: balls, necks and facets that melt together, measured every five
//! degrees from the middle to the edge and fitted to a 100 x 100 canvas.
use super::geometry::{lerp, Point};
use std::{
    f64::consts::TAU,
    sync::{LazyLock, OnceLock},
};

pub const RAYS: usize = 72;
const SIZE: f64 = 40.;
const LIMIT: f64 = 46.;
const ASIDE_COST: f64 = 0.3;
const REACH: f64 = 200.;
const STRIDES: usize = 60;
const CLOSE: f64 = 0.004;

/// Clockwise from the right, one unit vector per point of the outline.
pub static DIRECTIONS: LazyLock<[Point; RAYS]> = LazyLock::new(|| {
    std::array::from_fn(|ray| {
        let angle = ray as f64 / RAYS as f64 * TAU;
        [angle.cos(), angle.sin()]
    })
});

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shape {
    Circle,
    Squircle,
    Pebble,
    Pill,
    Egg,
    Drop,
    Triangle,
    Diamond,
    Hexagon,
    Star,
    Flower,
    Clover,
    Heart,
    Cloud,
    Ghost,
    Cat,
    Bear,
    Bunny,
}

impl Shape {
    pub const ALL: [Self; 18] = [
        Self::Circle,
        Self::Squircle,
        Self::Pebble,
        Self::Pill,
        Self::Egg,
        Self::Drop,
        Self::Triangle,
        Self::Diamond,
        Self::Hexagon,
        Self::Star,
        Self::Flower,
        Self::Clover,
        Self::Heart,
        Self::Cloud,
        Self::Ghost,
        Self::Cat,
        Self::Bear,
        Self::Bunny,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Circle => "circle",
            Self::Squircle => "squircle",
            Self::Pebble => "pebble",
            Self::Pill => "pill",
            Self::Egg => "egg",
            Self::Drop => "drop",
            Self::Triangle => "triangle",
            Self::Diamond => "diamond",
            Self::Hexagon => "hexagon",
            Self::Star => "star",
            Self::Flower => "flower",
            Self::Clover => "clover",
            Self::Heart => "heart",
            Self::Cloud => "cloud",
            Self::Ghost => "ghost",
            Self::Cat => "cat",
            Self::Bear => "bear",
            Self::Bunny => "bunny",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|shape| shape.id() == id)
    }

    /// The measured body. Casting one takes a moment, so it is done once.
    pub fn mold(self) -> &'static Mold {
        static MOLDS: [OnceLock<Mold>; 18] = [const { OnceLock::new() }; 18];
        MOLDS[self as usize].get_or_init(|| self.cast())
    }

    fn cast(self) -> Mold {
        const CLOVER: f64 = 17.7;
        match self {
            Self::Circle => blend(&[ball(0., 0., 40.)], 1., 1),
            Self::Squircle => facets(4, 36., 7., 0.),
            Self::Pebble => blend(
                &[ball(-14., 8., 30.), ball(12., 6., 33.), ball(6., -10., 27.)],
                9.,
                1,
            ),
            Self::Pill => blend(&[neck(-17., 0., 30., 17., 0., 30.)], 1., 2),
            Self::Egg => blend(&[neck(0., 6., 36., 0., -15., 27.)], 1., 1),
            Self::Drop => blend(
                &[ball(0., 12., 32.), neck(0., 4., 24., 0., -36., 4.)],
                7.,
                1,
            ),
            Self::Triangle => facets(3, 23., 6.5, 0.5),
            Self::Diamond => facets(4, 34., 5., 0.5),
            Self::Hexagon => facets(6, 37., 3.6, 0.5),
            Self::Star => {
                let arms: Vec<Part> = ring(5, 39.)
                    .map(|[x, y]| neck(0., 0., 20., x, y, 8.5))
                    .collect();
                blend(&arms, 5., 5)
            }
            Self::Flower => {
                let mut parts = vec![ball(0., 0., 28.)];
                parts.extend(ring(8, 30.).map(|[x, y]| ball(x, y, 11.)));
                blend(&parts, 3., 8)
            }
            Self::Clover => blend(
                &[
                    ball(-CLOVER, -CLOVER, 20.),
                    ball(CLOVER, -CLOVER, 20.),
                    ball(-CLOVER, CLOVER, 20.),
                    ball(CLOVER, CLOVER, 20.),
                ],
                3.4,
                4,
            ),
            Self::Heart => blend(
                &[
                    neck(-17., -12., 23., -1., 27., 7.),
                    neck(17., -12., 23., 1., 27., 7.),
                ],
                3.,
                1,
            ),
            Self::Cloud => blend(
                &[
                    ball(-28., 12., 16.),
                    ball(29., 13., 15.),
                    ball(-11., -10., 23.),
                    ball(17., -3., 19.),
                    neck(-18., 14., 14., 18., 14., 14.),
                ],
                2.2,
                1,
            ),
            Self::Ghost => blend(
                &[
                    neck(0., -8., 32., 0., 8., 32.),
                    ball(-21., 30., 11.),
                    ball(0., 31., 11.),
                    ball(21., 30., 11.),
                ],
                2.,
                1,
            ),
            Self::Cat => blend(
                &[
                    ball(0., 5., 35.),
                    neck(-20., -10., 16., -27., -34., 3.6),
                    neck(20., -10., 16., 27., -34., 3.6),
                ],
                4.,
                1,
            ),
            Self::Bear => blend(
                &[
                    ball(0., 5., 35.),
                    ball(-25., -24., 12.5),
                    ball(25., -24., 12.5),
                ],
                3.,
                1,
            ),
            Self::Bunny => blend(
                &[
                    ball(0., 12., 31.),
                    neck(-13., -12., 10., -16., -34., 9.),
                    neck(13., -12., 10., 16., -34., 9.),
                ],
                3.4,
                1,
            ),
        }
    }
}

/// A body, measured and ready to use.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mold {
    /// Distance from the middle to the edge, every five degrees.
    pub radii: [f64; RAYS],
    /// Radius of the circle that covers the same area.
    pub size: f64,
    /// From the middle of the canvas to the middle of the body.
    pub shift: Point,
    /// Lowest point of the body.
    pub floor: f64,
    /// Middle of the roomiest spot in the body: that is where the face goes.
    pub face: Point,
    /// Radius of that spot.
    pub room: f64,
    /// How many times it looks the same in one full roll.
    pub sides: u32,
}

/// A ball, or a neck between two of them, as `[x, y, radius]` twice.
type Part = [f64; 6];

const fn ball(x: f64, y: f64, radius: f64) -> Part {
    [x, y, radius, x, y, radius]
}

const fn neck(x: f64, y: f64, radius: f64, end_x: f64, end_y: f64, end: f64) -> Part {
    [x, y, radius, end_x, end_y, end]
}

fn ring(count: usize, distance: f64) -> impl Iterator<Item = Point> {
    (0..count).map(move |index| {
        let angle = index as f64 / count as f64 * TAU;
        [angle.sin() * distance, -angle.cos() * distance]
    })
}

/// How far a point is from the edge of a part, below zero inside of it.
fn distance([from_x, from_y, from, to_x, to_y, to]: Part, x: f64, y: f64) -> f64 {
    let length = (to_x - from_x).hypot(to_y - from_y);
    if length <= (from - to).abs() {
        let [center_x, center_y] = if from > to {
            [from_x, from_y]
        } else {
            [to_x, to_y]
        };
        return (x - center_x).hypot(y - center_y) - from.max(to);
    }
    let axis_x = (to_x - from_x) / length;
    let axis_y = (to_y - from_y) / length;
    let taper = (to - from) / length;
    let slant = taper / (1. - taper * taper).sqrt();
    let along = (x - from_x) * axis_x + (y - from_y) * axis_y;
    let across = ((x - from_x) * axis_y - (y - from_y) * axis_x).abs();
    let step = ((along + across * slant) / length).clamp(0., 1.);
    (along - step * length).hypot(across) - lerp(from, to, step)
}

fn melt(distances: impl Iterator<Item = f64>, softness: f64) -> f64 {
    -softness
        * distances
            .map(|gap| (-gap / softness).exp())
            .sum::<f64>()
            .ln()
}

fn blend(parts: &[Part], softness: f64, sides: u32) -> Mold {
    pour(
        |x, y| melt(parts.iter().map(|part| distance(*part, x, y)), softness),
        sides,
    )
}

fn facets(sides: u32, size: f64, softness: f64, turn: f64) -> Mold {
    pour(
        |x, y| {
            let planes = (0..sides).map(|side| {
                let angle = (f64::from(side) + turn) / f64::from(sides) * TAU;
                x * angle.sin() + y * -angle.cos() - size
            });
            melt(planes, -softness)
        },
        sides,
    )
}

/// Points of the edge of a body, one per ray.
fn edge_of(radii: &[f64; RAYS]) -> [Point; RAYS] {
    std::array::from_fn(|ray| {
        let [cos, sin] = DIRECTIONS[ray];
        [cos * radii[ray], sin * radii[ray]]
    })
}

/// How much room there is around a point, up to the edge of the body.
pub fn room_in(radii: &[f64; RAYS], [x, y]: Point) -> f64 {
    let edge = edge_of(radii);
    (0..RAYS)
        .map(|ray| {
            let [from_x, from_y] = edge[ray];
            let [to_x, to_y] = edge[(ray + 1) % RAYS];
            distance([from_x, from_y, 0., to_x, to_y, 0.], x, y)
        })
        .fold(f64::INFINITY, f64::min)
}

fn holds(radii: &[f64; RAYS], [x, y]: Point) -> bool {
    let ray = super::geometry::round_up(y.atan2(x) / TAU * RAYS as f64 + RAYS as f64);
    x.hypot(y) < radii[ray as usize % RAYS]
}

fn roomiest(radii: &[f64; RAYS]) -> Point {
    let worth = |point: Point| room_in(radii, point) - point[0].abs() * ASIDE_COST;
    let mut spot = [0., 0.];
    let mut step = 8.;
    while step > 0.2 {
        let enough = worth(spot) + 0.05;
        let better = [[1., 0.], [0., 1.], [-1., 0.], [0., -1.]]
            .map(|[aside, down]| [spot[0] + aside * step, spot[1] + down * step])
            .into_iter()
            .find(|point| holds(radii, *point) && worth(*point) > enough);
        match better {
            Some(point) => spot = point,
            None => step /= 2.,
        }
    }
    spot
}

/// The middle of some values and half of what they span.
fn middle_of(values: impl Iterator<Item = f64>) -> (f64, f64) {
    let (low, high) = values.fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), value| {
        (low.min(value), high.max(value))
    });
    ((low + high) / 2., (high - low) / 2.)
}

/// Measures a body from its middle and fits it to the canvas. Each ray walks
/// in from afar, as long a stride as the field allows, up to the first edge.
fn pour(field: impl Fn(f64, f64) -> f64, sides: u32) -> Mold {
    let rough: [f64; RAYS] = DIRECTIONS.map(|[cos, sin]| {
        let mut reach = REACH;
        for _ in 0..STRIDES {
            let gap = field(cos * reach, sin * reach);
            if gap < CLOSE {
                break;
            }
            reach -= gap;
        }
        reach
    });
    let outline = edge_of(&rough);
    let (x, half_width) = middle_of(outline.iter().map(|point| point[0]));
    let (y, half_height) = middle_of(outline.iter().map(|point| point[1]));
    let area = (rough.iter().map(|radius| radius * radius).sum::<f64>() / RAYS as f64).sqrt();
    let scale = (SIZE / area).min(LIMIT / half_width.max(half_height));
    let radii = rough.map(|radius| radius * scale);
    let face = roomiest(&radii);
    Mold {
        radii,
        size: area * scale,
        shift: [-x * scale, -y * scale],
        floor: (y + half_height) * scale,
        face,
        room: room_in(&radii, face),
        sides,
    }
}
