//! Hair, yarn and fluff: what a plush, a crochet or a fuzz is covered with.
use super::{
    body::{sag_at, Body},
    geometry::{blob, lerp, number, round, round_up, Point},
    markup::{hex, translate, Tag},
    pose::Pose,
    shapes::{Mold, DIRECTIONS, RAYS},
};
use std::{
    f64::consts::{PI, TAU},
    fmt::Write,
    sync::LazyLock,
};

/// A fresh sequence for each pattern, the same on every machine.
struct Random(f64);

impl Random {
    fn between(&mut self, from: f64, to: f64) -> f64 {
        const LARGEST: f64 = 2_147_483_647.;
        self.0 = self.0 * 16807. % LARGEST;
        lerp(from, to, self.0 / LARGEST)
    }
}

fn step(angle: f64, length: f64) -> Point {
    [
        round_up(angle.cos() * length),
        round_up(angle.sin() * length),
    ]
}

// ---- Plush ----------------------------------------------------------------

/// Hairs that grow together on every point of the edge, short and long.
pub const TUFT: &str = "M-2.7 2-2.9-1.8-2.1 .3-1.9-2-1.5-.1-1.6-1.4-.9 .6-.3-1.6-.3 0 0-1.5 .3 .4 .7-1.4 .9 .6 .9-1.6 1.5 .3 1.4-2.2 2.1-.2 2.4-2 2.7 2";
pub const WISP: &str = "M-4 2-4.6-3.7-3.5 .3-4.1-4.5-3 .2-2.7-3.7-2.5 .1-2.6-3.2-2-.1-2.4-3.6-1.5 0-.7-3.6-1 .5-1.3-4.3-.5 0-.2-3.8 0 .4-.1-4.4 .5 .6 .2-4 1-.1 .4-3.6 1.5-.3 1.8-3 2 0 3.1-3.4 2.5-.3 1.9-4.2 3-.2 4.1-3.4 3.5 .4 4.3-4.7 4 2";
/// How much larger the hair of the edge is on a small one, to be seen.
pub const LARGER: f64 = 1.7;
/// How far the longest hairs stick out of a body, and how far they swing.
const FLUFF: f64 = 4.8;
pub const SWING: f64 = 2.;
/// How much of the way of the face the edge goes along with it.
pub const GRIP: f64 = 0.32;
/// How far a coat can slide before it leaves part of the body bald.
const SLIDE: f64 = 22.;

/// How far the face goes over the body as it turns.
pub fn slide_of(pose: &Pose, room: f64) -> Point {
    [
        (pose.yaw.sin() * room).clamp(-SLIDE, SLIDE),
        (-pose.pitch.sin() * room).clamp(-SLIDE, SLIDE),
    ]
}

/// The same edge with its points at like distances, so that hair grows all
/// around it, but not in rows. They run along the edge towards `shift`, as
/// they would on a ball that turns, and are measured on the resting body.
fn evenly(
    edge: &[Point; RAYS],
    radii: &[f64; RAYS],
    [right, down]: Point,
    mess: f64,
) -> [Point; RAYS] {
    let angle = (TAU / RAYS as f64).cos();
    let lengths: [f64; RAYS] = std::array::from_fn(|ray| {
        let (radius, next) = (radii[ray], radii[(ray + 1) % RAYS]);
        (radius * radius + next * next - 2. * radius * next * angle).sqrt()
    });
    let whole: f64 = lengths.iter().sum();
    let at = |ray: isize| ray.rem_euclid(RAYS as isize) as usize;
    let mut ray = 0_isize;
    let mut start = 0.;
    std::array::from_fn(|tuft| {
        let tuft = tuft as f64;
        let part = (tuft + 0.5 + mess * (tuft * tuft).sin()) / RAYS as f64;
        let way = part * TAU;
        let along = part * whole + down * way.cos() - right * way.sin();
        while along < start {
            ray -= 1;
            start -= lengths[at(ray)];
        }
        while along > start + lengths[at(ray)] {
            start += lengths[at(ray)];
            ray += 1;
        }
        let [x, y] = edge[at(ray)];
        let [to_x, to_y] = edge[at(ray + 1)];
        let amount = (along - start) / lengths[at(ray)];
        [lerp(x, to_x, amount), lerp(y, to_y, amount)]
    })
}

/// Moves every point of an edge outwards. They go around clockwise.
fn shifted(edge: &[Point; RAYS], amount_at: impl Fn(usize) -> f64) -> [Point; RAYS] {
    std::array::from_fn(|index| {
        let [from_x, from_y] = edge[(index + RAYS - 1) % RAYS];
        let [to_x, to_y] = edge[(index + 1) % RAYS];
        let length = (to_x - from_x).hypot(to_y - from_y);
        let amount = amount_at(index) / if length == 0. { 1. } else { length };
        let [x, y] = edge[index];
        [x + (to_y - from_y) * amount, y - (to_x - from_x) * amount]
    })
}

/// Tufts that lie away from the middle, longer and neater the farther they
/// are. Each one goes out to the tip of a hair and back for the next.
fn comb(tufts: usize) -> String {
    const REACH: f64 = 270.;
    let mut any = Random(79.);
    let mut path = String::new();
    for tuft in 0..tufts {
        let out = ((tuft as f64 + any.between(0., 1.)) / tufts as f64).sqrt();
        let angle = tuft as f64 * 4.587;
        let mess = lerp(1.8, 0.3, out);
        let way = angle + any.between(-mess, mess);
        let [x, y] = step(angle, out * REACH);
        let _ = write!(path, "M{} {}l", number(x), number(y));
        for hair in 0..4 {
            let bend = (f64::from(hair) - 1.5) * 0.12 + any.between(-0.24, 0.24);
            let length = lerp(43., 66., out) * any.between(0.6, 1.2);
            let [x, y] = step(way + bend, length);
            let [next_x, next_y] = step(way + TAU / 4., any.between(2., 6.));
            for value in [x, y, next_x - x, next_y - y] {
                path.push_str(&number(value));
                path.push(' ');
            }
        }
    }
    path
}

/// Every plush wears the same coat, so it is only combed once.
pub fn coat(small: bool) -> &'static str {
    static COAT: LazyLock<String> = LazyLock::new(|| comb(100));
    static SMALL: LazyLock<String> = LazyLock::new(|| comb(48));
    if small {
        &SMALL
    } else {
        &COAT
    }
}

/// Scale, width of a hair before that, how much of the way of the face it
/// goes along with it, and layers. What is in front goes along with the face
/// more than what is near the edge, as on a ball that turns.
const COAT: [(f64, f64, f64, u32); 3] = [
    (0.2, 1.75, GRIP, 4),
    (0.174, 1.943, 0.72, 3),
    (0.076, 3.616, 0.95, 1),
];

/// The hair of each patch, which goes where the patch goes.
pub fn hair(small: bool) -> [String; 3] {
    let mut layer = 0;
    COAT.map(|(scale, thick, _, layers)| {
        let count = if small { layers.div_ceil(2) } else { layers };
        let mut hair = String::new();
        for _ in 0..count {
            let turn = layer * 256 % 360;
            layer += 1;
            hair += &Tag::new("use")
                .set("href", "#b-h")
                .set("transform", format!("rotate({turn})"))
                .end();
        }
        Tag::new("g")
            .set("transform", format!("scale({scale})"))
            .num("stroke-width", if small { thick * 2.3 } else { thick })
            .wrap(hair)
    })
}

// ---- Fuzz -----------------------------------------------------------------

const TENTH: f64 = 0.1;
const LARGE_FLUFF: f64 = 0.17;
const CURL: f64 = 0.8;

fn fibre(path: &mut String, any: &mut Random, root: Point, way: f64, length: f64) {
    let bend = step(way + any.between(-CURL, CURL), length * 0.58);
    let tip = step(way, length);
    let _ = write!(
        path,
        "M{} {}q{} {} {} {}",
        number(root[0]),
        number(root[1]),
        number(bend[0]),
        number(bend[1]),
        number(tip[0]),
        number(tip[1])
    );
}

fn tangle(count: usize) -> String {
    let mut any = Random(3.);
    let mut path = String::new();
    for index in 0..count {
        let root = step(index as f64, any.between(0., 1.).sqrt() * 165.);
        let way = any.between(0., TAU);
        let length = any.between(14., 34.);
        fibre(&mut path, &mut any, root, way, length);
    }
    path
}

pub fn patch(small: bool) -> &'static str {
    static PATCH: LazyLock<String> = LazyLock::new(|| tangle(200));
    static SMALL: LazyLock<String> = LazyLock::new(|| tangle(100));
    if small {
        &SMALL
    } else {
        &PATCH
    }
}

/// Loose fibres that stand on end on an edge. Only a few of them are long.
fn loose_fluff(count: usize, longest: f64) -> String {
    let mut any = Random(11.);
    let mut at = [0., 0.];
    let mut path = String::new();
    for index in 0..count {
        let side = (index as f64 + any.between(0., 1.)) * 2. / count as f64 - 1.;
        let depth = any.between(1., 12.) + side * side * 8.;
        let way = any.between(-0.9, 0.9) - TAU / 4.;
        let length = lerp(depth * 0.5 + 8., longest, any.between(0., 1.).powi(2));
        let [x, y] = [round_up(side * 30.), round_up(depth)];
        let bend = step(way + any.between(-CURL, CURL), length * 0.58);
        let tip = step(way, length);
        let _ = write!(
            path,
            "m{} {}q{} {} {} {}",
            number(x - at[0]),
            number(y - at[1]),
            number(bend[0]),
            number(bend[1]),
            number(tip[0]),
            number(tip[1])
        );
        at = [x + tip[0], y + tip[1]];
    }
    path
}

pub fn fluff(small: bool) -> &'static str {
    static FLUFF: LazyLock<String> = LazyLock::new(|| loose_fluff(48, 52.));
    static SMALL: LazyLock<String> = LazyLock::new(|| loose_fluff(12, 40.));
    if small {
        &SMALL
    } else {
        &FLUFF
    }
}

/// Patches of fluff that go around a body together: how many, how many on a
/// small one, how far from the middle, and how much they follow the face.
const RINGS: [(u32, u32, f64, f64); 3] = [(11, 5, 41., 0.34), (6, 3, 23., 0.58), (3, 1, 15., 0.87)];

/// Patches all around, each one turned so that no two look the same.
fn ring(count: u32, far: f64, size: f64, first: u32) -> String {
    const FLAT: f64 = 0.15;
    let flat = size * (1. - FLAT * (far / RINGS[0].2).powi(2));
    (0..count)
        .map(|index| {
            let around =
                round_up(f64::from(index) / f64::from(count) * 360. + f64::from(first) * 57.);
            Tag::new("use")
                .set("href", "#b-h")
                .set(
                    "transform",
                    format!(
                        "rotate({around}) translate({far}) scale({flat:.3} {size}) rotate({})",
                        (first + index) * 115
                    ),
                )
                .end()
        })
        .collect()
}

pub fn patches(small: bool) -> [String; 3] {
    let mut first = 0;
    RINGS.map(|(patches, few, far, _)| {
        let count = if small { few } else { patches };
        let size = if small { LARGE_FLUFF } else { TENTH };
        let patches = ring(count, far, size, first);
        first += count;
        patches
    })
}

/// The same fluff on a sign, only finer.
pub fn lint(small: bool, dark: u32, rim: u32) -> String {
    let lint = ring(6, 11., 0.06, 0) + &ring(3, 5., 0.06, 6);
    if small {
        return Tag::new("g")
            .set("stroke", hex(rim))
            .num("stroke-width", 4.)
            .num("stroke-opacity", 0.42)
            .wrap(lint);
    }
    Tag::new("g")
        .set("stroke", hex(dark))
        .num("stroke-width", 6.)
        .num("stroke-opacity", 0.16)
        .wrap(Tag::new("g").set("id", "b-x").wrap(lint))
        + &Tag::new("use")
            .set("href", "#b-x")
            .set("transform", "rotate(75)")
            .set("stroke", hex(rim))
            .num("stroke-width", 2.8)
            .num("stroke-opacity", 0.55)
            .end()
}

/// Short fibres all along the edge of a sign, which goes around clockwise.
pub fn hem(edge: &[Point], small: bool) -> String {
    let mut any = Random(5.);
    let mut path = String::new();
    let mut growing = 0.;
    for (index, [x, y]) in edge.iter().enumerate() {
        let [to_x, to_y] = edge[(index + 1) % edge.len()];
        let (right, down) = (to_x - x, to_y - y);
        growing += right.hypot(down) * if small { 0.8 } else { 2.2 };
        while growing >= 1. {
            growing -= 1.;
            let along = any.between(0., 1.);
            let root = [
                round_up((x + right * along) / TENTH),
                round_up((y + down * along) / TENTH),
            ];
            let way = (-right).atan2(down) + any.between(-1., 1.);
            let length = lerp(6., 24., any.between(0., 1.).powi(2));
            fibre(&mut path, &mut any, root, way, length);
        }
    }
    path
}

// ---- Crochet --------------------------------------------------------------

/// A stitch is a V of two strands. These are the corners of the right one,
/// and the line that its fibres follow, in parts of a stitch.
const STRAND: [Point; 4] = [[0.05, 0.96], [-0.02, -0.18], [0.45, -1.], [0.52, 0.14]];
const FIBRE: [Point; 2] = [[0.13, 0.48], [0.39, -0.52]];
/// How many stitches fit in half a round. The rest only vary in size.
const COUNTS: [usize; 3] = [13, 8, 5];
const WIDTH: f64 = 108.;
const HEIGHT: f64 = 83.;
const QUARTER: f64 = TAU / 4.;
/// Rounds look flatter the closer they are to the top and to the bottom.
const BEND: f64 = 0.85;
const SLOPE: f64 = 1.3;
/// Stitches keep up with the eyes, which go around a smaller ball.
const PACE: f64 = 0.65;
/// We see every one a bit from above.
const ABOVE: f64 = 0.1;

struct Round {
    count: usize,
    middle: Point,
    half: f64,
    tall: f64,
}

/// How the stitches of a body go around, turned and tipped with the face.
pub struct Knit {
    rounds: Vec<Round>,
    /// The strands and the fibres of a round, for each count of stitches.
    stitches: Vec<(usize, String, String)>,
}

impl Knit {
    pub fn new(mold: &Mold, pose: &Pose, small: bool) -> Self {
        let scale = if small { 1.55 } else { 1. } * TENTH;
        let sway = pose.yaw.sin() * PACE;
        let spin = pose.yaw - pose.yaw.sin() + sway;
        let rise = ABOVE - pose.pitch.sin();
        // The face stays upright, however much the body rolls under it.
        let turn = spin * pose.roll.cos() + rise * pose.roll.sin();
        let tip = rise * pose.roll.cos() - spin * pose.roll.sin();
        let in_rounds = mold.room / HEIGHT / scale;
        let nod = tip * in_rounds;
        let rounds = Self::rounds(mold, pose, scale, ABOVE * in_rounds, nod);
        let stitches = COUNTS
            .into_iter()
            .filter(|count| rounds.iter().any(|round| round.count == *count))
            .map(|count| {
                let half = WIDTH * count as f64 / PI;
                (
                    count,
                    stitches(count, &STRAND, turn, nod, half),
                    if small {
                        String::new()
                    } else {
                        stitches(count, &FIBRE, turn, nod, half)
                    },
                )
            })
            .collect();
        Self { rounds, stitches }
    }

    /// The rounds that cover a body, however much it melts or sags.
    fn rounds(mold: &Mold, pose: &Pose, scale: f64, nod: f64, tipped: f64) -> Vec<Round> {
        let slope = SLOPE / (1. + tipped.abs());
        let spare = |nod: f64| 1 + nod.max(0.).ceil() as i32;
        let edge: [Point; RAYS] = std::array::from_fn(|ray| {
            let [x, y] = DIRECTIONS[ray];
            let reach = lerp(mold.radii[ray], mold.size, pose.melt);
            [x * reach, y * reach]
        });
        let (top, bottom) = edge.iter().fold(
            (f64::INFINITY, f64::NEG_INFINITY),
            |(top, bottom), [_, y]| (top.min(*y), bottom.max(*y)),
        );
        let high = (bottom - top) / 2.;
        let angle = HEIGHT * scale * BEND.sin() / high;
        let most = (BEND / angle).ceil() as i32;
        let lean = (nod * angle).clamp(-1., 1.).asin();
        let level = |row: i32, tipped: f64| {
            top + high * (1. + (f64::from(row) * angle + tipped).sin() / BEND.sin())
        };
        let mut rounds = Vec::new();
        for row in -most - spare(tipped)..most + spare(-tipped) {
            let inside = row.clamp(-most, most - 1);
            let from = level(inside, 0.);
            let to = level(inside + 1, 0.);
            // What comes to the front as the body tips over looks taller.
            let tall = level(row + 1, lean) - level(row, lean);
            let y = (level(row, lean) + level(row + 1, lean)) / 2.;
            let (mut left, mut right) = (f64::INFINITY, f64::NEG_INFINITY);
            for [x, down] in edge {
                let away = (from - down).max(down - to).max(0.) * slope;
                left = left.min(x + away);
                right = right.max(x - away);
            }
            let wide = (right - left) / 2. * sag_at(pose.sag, y);
            let fit = wide * PI / WIDTH / scale;
            if !(wide > 0. && tall > 0.) {
                continue;
            }
            let count = (0..COUNTS.len())
                .find(|index| {
                    let next = COUNTS.get(index + 1).copied().unwrap_or(0);
                    ((COUNTS[*index] * next) as f64) < fit * fit
                })
                .map_or(COUNTS[2], |index| COUNTS[index]);
            rounds.push(Round {
                count,
                middle: [(left + right) / 2., y - nod * tall],
                half: wide,
                tall,
            });
        }
        rounds
    }

    /// The yarn as a mask, which lets the dye of the body through.
    pub fn paints(&self, small: bool, fabric: impl Fn(Tag) -> Tag, pelt: &str) -> String {
        let mut paints = String::new();
        for (count, strands, fibres) in &self.stitches {
            let strands = Tag::new("path")
                .set("stroke", "none")
                .set("d", strands)
                .end();
            let fibres = if small {
                String::new()
            } else {
                Tag::new("path").set("d", fibres).end()
            };
            paints += &Tag::new("g")
                .set("id", format!("b-{count}"))
                .wrap(strands + &fibres);
        }
        let rounds: String = self
            .rounds
            .iter()
            .map(|round| {
                let wide = round.half * PI / WIDTH / round.count as f64;
                let place = [
                    wide,
                    0.,
                    0.,
                    round.tall / HEIGHT,
                    round.middle[0],
                    round.middle[1],
                ]
                .map(|value| number(round_up(value * 1000.) / 1000.));
                Tag::new("use")
                    .set("href", format!("#b-{}", round.count))
                    .set("transform", format!("matrix({})", place.join(" ")))
                    .end()
            })
            .collect();
        paints
            + &fabric(
                Tag::new("mask")
                    .set("id", "b-q")
                    .set("maskUnits", "userSpaceOnUse")
                    .set("mask-type", "alpha")
                    .set("fill", "#fff"),
            )
            .wrap(
                Tag::new("g")
                    .set("transform", pelt)
                    .wrap(Tag::new("g").set("id", "b-z").wrap(rounds)),
            )
    }
}

/// Halfway between two points, in tenths.
fn amid(from: f64, to: f64) -> f64 {
    round_up((from + to) / 2.)
}

/// All the strands of a round that can be seen, as if it were flat and as
/// wide as its stitches are.
fn stitches(count: usize, corners: &[Point], turn: f64, tip: f64, half: f64) -> String {
    let width = PI / count as f64;
    let reach = QUARTER + width / 2.;
    let mut path = String::new();
    let mut stitch = ((-reach - turn) / width).ceil();
    while stitch * width < reach - turn {
        let middle = stitch * width + turn;
        let is_hidden = middle.abs() > reach;
        let spot = |[aside, down]: Point, side: f64| -> Point {
            let angle = (middle + side * aside * width).clamp(-QUARTER, QUARTER);
            let along = if is_hidden {
                0.
            } else {
                down + angle.cos() * tip
            };
            [angle.sin() * half, along * HEIGHT]
        };
        // Both strands go around the same way, or they would cancel out.
        let right: Vec<Point> = corners.iter().map(|corner| spot(*corner, 1.)).collect();
        let left: Vec<Point> = corners
            .iter()
            .rev()
            .map(|corner| spot(*corner, -1.))
            .collect();
        for strand in [right, left] {
            draw(&mut path, &strand);
        }
        stitch += 1.;
    }
    path
}

fn draw(path: &mut String, strand: &[Point]) {
    let [x1, y1] = strand[0];
    let [x2, y2] = strand[1];
    let [corner_x, corner_y] = [round_up(x1), round_up(y1)];
    if strand.len() == 2 {
        let _ = write!(
            path,
            "M{} {}l{} {}",
            number(corner_x),
            number(corner_y),
            number(round_up(x2) - corner_x),
            number(round_up(y2) - corner_y)
        );
        return;
    }
    let [x3, y3] = strand[2];
    let [x4, y4] = strand[3];
    let from = [amid(x4, x1), amid(y4, y1)];
    let first = [amid(x1, x2), amid(y1, y2)];
    let second = [amid(x2, x3), amid(y2, y3)];
    let third = [amid(x3, x4), amid(y3, y4)];
    let _ = write!(
        path,
        "M{} {}q{} {} {} {}t{} {} {} {} {} {}",
        number(from[0]),
        number(from[1]),
        number(corner_x - from[0]),
        number(corner_y - from[1]),
        number(first[0] - from[0]),
        number(first[1] - from[1]),
        number(second[0] - first[0]),
        number(second[1] - first[1]),
        number(third[0] - second[0]),
        number(third[1] - second[1]),
        number(from[0] - third[0]),
        number(from[1] - third[1])
    );
}

/// Fibres twisted into each strand: whether they are in the light, how far
/// aside, how thick and how clear.
const TWIST: [(bool, f64, f64, f64); 3] = [
    (false, 1.05, 2.8, 0.42),
    (false, 0.1, 2.8, 0.36),
    (true, -0.9, 4.5, 0.55),
];

pub fn threads(dark: u32, rim: u32) -> String {
    TWIST
        .map(|(lit, aside, width, opacity)| {
            let tone = hex(if lit { rim } else { dark });
            Tag::new("g")
                .set("transform", format!("translate({aside})"))
                .num("stroke-width", width)
                .num("stroke-opacity", opacity)
                .maybe(!lit, "fill", &tone)
                .set("stroke", &tone)
                .wrap(
                    Tag::new("use")
                        .set("href", "#b-z")
                        .set("fill", "none")
                        .end(),
                )
        })
        .concat()
}

/// A flat piece of the same yarn, for a sign.
pub fn swatch(dark: u32, light: u32) -> String {
    const GAPS: &str = "M50 0L43 17L52 60L50 83h8L56 60L65 17L58 0ZM0 0h3L2 20L11 62L4 83H0ZM108 0h-3l1 20L97 62l7 21h4Z";
    const FIBRES: &str = "M68 81l28-83M40 81l-28-83";
    let mut yarn = Tag::new("path")
        .set("d", GAPS)
        .set("fill", hex(dark))
        .num("fill-opacity", 0.8)
        .end();
    for (lit, aside, width, opacity) in TWIST {
        yarn += &Tag::new("path")
            .set("d", FIBRES)
            .set("stroke", hex(if lit { light } else { dark }))
            .set("transform", format!("translate({})", number(aside / TENTH)))
            .num("stroke-width", width * 1.5)
            .num("stroke-opacity", opacity)
            .end();
    }
    Tag::new("pattern")
        .set("id", "b-yarn")
        .set("patternUnits", "userSpaceOnUse")
        .num("width", WIDTH)
        .num("height", HEIGHT)
        .set("patternTransform", "scale(0.046)")
        .wrap(yarn)
        + &Tag::new("circle")
            .num("r", 20.)
            .set("fill", "url(#b-yarn)")
            .end()
}

// ---- What a fabric is cut from --------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Cloth {
    Fur,
    Yarn,
    Fluff,
}

/// Where each part of a fabric goes. It turns and stretches with its body,
/// and slides with the face.
pub struct Cut {
    /// Left, top, width and height of the cloth.
    pub bounds: [f64; 4],
    pub pelt: String,
    pub skin: String,
    pub coats: [String; 3],
    pub felt: String,
}

impl Cut {
    pub fn new(cloth: Cloth, mold: &Mold, body: &Body, pose: &Pose) -> Self {
        let (sin, cos) = pose.roll.sin_cos();
        let [right, down] = slide_of(pose, mold.room);
        // The face stays upright, however much the body rolls under it.
        let upright = |x: f64, y: f64| [x * cos + y * sin, y * cos - x * sin];
        let shift = upright(right * GRIP, down * GRIP);
        let tufts = if cloth == Cloth::Yarn {
            let edge = evenly(&body.outline, &mold.radii, shift, 0.);
            shifted(&edge, |index| if index % 2 == 1 { 0.8 } else { -0.8 })
        } else {
            evenly(&body.outline, &mold.radii, shift, 0.4)
        };
        // Fluff grows the same everywhere, so it can cover a lopsided shape.
        let middle = if cloth == Cloth::Fluff {
            let sum = tufts
                .iter()
                .fold([0., 0.], |[x, y], point| [x + point[0], y + point[1]]);
            sum.map(|value| value / RAYS as f64)
        } else {
            body.middle
        };
        let rotate = format!("rotate({})", number(round(body.turn.to_degrees())));
        let grips = match cloth {
            Cloth::Fluff => RINGS.map(|(.., grip)| ([0., 0.], grip)),
            _ => COAT.map(|(_, _, grip, _)| (mold.face, grip)),
        };
        let coats = grips.map(|([across, along], grip)| {
            let [x, y] = upright((across + right) * grip, (along + down) * grip);
            translate(x, y)
        });
        let skin = match cloth {
            Cloth::Yarn => blob(&tufts, "Z"),
            Cloth::Fur => blob(&tufts, ""),
            Cloth::Fluff => {
                // Smaller, so that with its fluff it is as large as others,
                // and uneven, so no two tufts grow quite the same way.
                let edge = shifted(&tufts, |index| {
                    0.3 * ((index * index) as f64 * 1.7).sin() - 1.4
                });
                blob(&edge, "")
            }
        };
        Self {
            bounds: bounds_of(&body.outline),
            pelt: format!(
                "{} scale({} {}) {rotate}",
                translate(middle[0], middle[1]),
                number(round(body.stretch[0])),
                number(round(body.stretch[1]))
            ),
            skin,
            coats,
            felt: format!(
                "{} {rotate}",
                translate(middle[0] + right * 0.5, middle[1] + down * 0.5)
            ),
        }
    }

    pub fn sized(&self, tag: Tag) -> Tag {
        let [x, y, width, height] = self.bounds;
        tag.num("x", x)
            .num("y", y)
            .num("width", width)
            .num("height", height)
    }
}

/// The cloth a body is cut from, in steps, so it does not change with every
/// breath.
fn bounds_of(edge: &[Point; RAYS]) -> [f64; 4] {
    const STEP: f64 = 10.;
    let room = FLUFF + SWING + 1.;
    let range = |axis: usize| {
        let (low, high) = edge
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), point| {
                (low.min(point[axis]), high.max(point[axis]))
            });
        (
            ((low - room) / STEP).floor() * STEP,
            ((high + room) / STEP).ceil() * STEP,
        )
    };
    let ((left, right), (top, bottom)) = (range(0), range(1));
    [left, top, right - left, bottom - top]
}
