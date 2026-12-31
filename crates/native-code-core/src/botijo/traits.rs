//! What a name turns into. Same name, same Botijo, on every machine.
use super::{geometry::lerp, shapes::Shape};
use unicode_normalization::UnicodeNormalization;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Eyes {
    Pill,
    Oval,
    Dot,
    Tall,
    Block,
    Big,
}

impl Eyes {
    pub const ALL: [Self; 6] = [
        Self::Pill,
        Self::Oval,
        Self::Dot,
        Self::Tall,
        Self::Block,
        Self::Big,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Pill => "pill",
            Self::Oval => "oval",
            Self::Dot => "dot",
            Self::Tall => "tall",
            Self::Block => "block",
            Self::Big => "big",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|eyes| eyes.id() == id)
    }
}

/// The sixteen named colours. Light, shadow and eyes are worked out from them.
pub const COLORS: [(&str, u32); 16] = [
    ("tangerine", 0xff7f32),
    ("honey", 0xffc02e),
    ("lime", 0xa5dc3a),
    ("leaf", 0x3ecb6b),
    ("mint", 0x6fe3bd),
    ("teal", 0x14b8b0),
    ("sky", 0x45b6ff),
    ("cobalt", 0x3b6cff),
    ("grape", 0x8457ff),
    ("lilac", 0xb9a2ff),
    ("bubblegum", 0xff7cc0),
    ("rose", 0xff5c86),
    ("cherry", 0xf43f4b),
    ("peach", 0xffa78c),
    ("milk", 0xf4eee4),
    ("ink", 0x2b2e3a),
];

const SHAPE_WEIGHTS: [f64; 18] = [
    3., 3., 3., 2., 2., 2., 2., 2., 2., 2., 2., 2., 1., 2., 2., 1.5, 1.5, 1.5,
];
const COLOR_WEIGHTS: [f64; 16] = [
    3., 3., 2., 2., 3., 2., 3., 3., 3., 3., 3., 2., 2., 3., 1., 1.,
];
const EYES_WEIGHTS: [f64; 6] = [5., 3., 2., 2., 2., 1.5];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Traits {
    pub shape: Shape,
    pub color: u32,
    pub eyes: Eyes,
    /// Gap between the eyes. `1` is the average one.
    pub gap: f64,
    /// Side it likes to look at, from `-1` to `1`.
    pub side: f64,
    /// From `0` to `1`. Keeps Bots from moving in unison.
    pub phase: f64,
}

pub fn hash(text: &str) -> u32 {
    let mut value = text.chars().fold(2_166_136_261_u32, |value, char| {
        (value ^ char as u32).wrapping_mul(16_777_619)
    });
    value = (value ^ value >> 16).wrapping_mul(0x85eb_ca6b);
    value = (value ^ value >> 13).wrapping_mul(0xc2b2_ae35);
    value ^ value >> 16
}

fn unit(seed: &str, key: &str) -> f64 {
    f64::from(hash(&format!("{key}\0{seed}"))) / 4_294_967_296.
}

fn pick(seed: &str, key: &str, options: impl Iterator<Item = (&'static str, f64)>) -> usize {
    let mut winner = 0;
    let mut best = -1.;
    for (index, (option, weight)) in options.enumerate() {
        let score = unit(seed, &format!("{key}:{option}")).powf(1. / weight);
        if score > best {
            best = score;
            winner = index;
        }
    }
    winner
}

pub fn traits_of(name: &str) -> Traits {
    let seed: String = name.nfc().collect();
    let shape = pick(
        &seed,
        "shape",
        Shape::ALL.map(Shape::id).into_iter().zip(SHAPE_WEIGHTS),
    );
    let color = pick(
        &seed,
        "color",
        COLORS.map(|(id, _)| id).into_iter().zip(COLOR_WEIGHTS),
    );
    let eyes = pick(
        &seed,
        "eyes",
        Eyes::ALL.map(Eyes::id).into_iter().zip(EYES_WEIGHTS),
    );
    Traits {
        shape: Shape::ALL[shape],
        color: COLORS[color].1,
        eyes: Eyes::ALL[eyes],
        gap: lerp(0.88, 1.16, unit(&seed, "gap")),
        side: lerp(-1., 1., unit(&seed, "side")),
        phase: unit(&seed, "phase"),
    }
}
