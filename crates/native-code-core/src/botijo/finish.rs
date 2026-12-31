//! What a Botijo is made of, and the colours its paint turns into.
use super::{
    color::{mix, to_oklch, to_rgb, Oklch},
    geometry::turn_between,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Finish {
    Gloss,
    Matte,
    Pearl,
    Glass,
    Flat,
    Line,
    Plush,
    Crochet,
    Fuzz,
}

/// How a finish takes the light.
pub struct Recipe {
    /// Opacity of the body: where the light falls, in the middle and away.
    pub body: [f64; 3],
    /// Strength of the light and the shadow that make it look round.
    pub rim: f64,
    /// Strength of the thin light along the edge.
    pub edge: f64,
    /// Strength of the reflections.
    pub polish: f64,
}

impl Finish {
    pub const ALL: [Self; 9] = [
        Self::Gloss,
        Self::Matte,
        Self::Pearl,
        Self::Glass,
        Self::Flat,
        Self::Line,
        Self::Plush,
        Self::Crochet,
        Self::Fuzz,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Gloss => "gloss",
            Self::Matte => "matte",
            Self::Pearl => "pearl",
            Self::Glass => "glass",
            Self::Flat => "flat",
            Self::Line => "line",
            Self::Plush => "plush",
            Self::Crochet => "crochet",
            Self::Fuzz => "fuzz",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|finish| finish.id() == id)
    }

    /// A textured surface that turns with the body, even on a round one.
    pub const fn is_fabric(self) -> bool {
        matches!(self, Self::Plush | Self::Crochet | Self::Fuzz)
    }

    pub const fn recipe(self) -> Recipe {
        let (body, rim, edge, polish) = match self {
            Self::Gloss => ([1.; 3], 1., 1., 0.85),
            Self::Matte => ([1.; 3], 0.72, 0.3, 0.),
            Self::Pearl => ([1.; 3], 1., 1., 1.),
            Self::Glass => ([0.42, 0.26, 0.5], 0.85, 1., 0.95),
            Self::Flat | Self::Line => ([1.; 3], 0., 0., 0.),
            Self::Plush | Self::Crochet | Self::Fuzz => ([1.; 3], 1., 0., 0.),
        };
        Recipe {
            body,
            rim,
            edge,
            polish,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tones {
    pub paint: u32,
    /// Where the light falls.
    pub lit: u32,
    /// Most of the surface.
    pub base: u32,
    /// Side that turns away from the light.
    pub deep: u32,
    /// Edge that faces the light.
    pub rim: u32,
    /// Darkest part of the shadow.
    pub dark: u32,
    /// Light that comes back through the body on the shadow side.
    pub glow: u32,
    pub ink: u32,
}

const SUN: f64 = 1.745;
const NIGHT: f64 = 4.974;
const DARK_BODY: f64 = 0.52;
const PALE_INK: u32 = 0xffffff;

fn toward(hue: f64, goal: f64, most: f64) -> f64 {
    hue + turn_between(hue, goal).clamp(-most, most)
}

fn ink_on(body: u32) -> u32 {
    let [lightness, _, hue] = to_oklch(body);
    if lightness < DARK_BODY {
        PALE_INK
    } else {
        to_rgb([0.2, 0.045, toward(hue, NIGHT, 0.5)])
    }
}

fn shaded([lightness, chroma, hue]: Oklch, amount: f64) -> u32 {
    to_rgb([
        lightness - 0.11 * amount,
        chroma * (1. + 0.08 * amount),
        toward(hue, NIGHT, 0.2 * amount),
    ])
}

impl Tones {
    pub fn new(paint: u32, finish: Finish) -> Self {
        let color = to_oklch(paint);
        let [lightness, chroma, hue] = color;
        if finish == Finish::Pearl {
            let base = to_rgb([0.95, 0.036, hue]);
            return Self {
                paint,
                base,
                lit: to_rgb([0.97, 0.04, hue - 0.9]),
                rim: to_rgb([0.83, 0.15, hue - 1.6]),
                deep: to_rgb([0.82, 0.14, hue + 1.2]),
                dark: to_rgb([0.69, 0.18, hue + 0.25]),
                glow: to_rgb([0.91, 0.14, hue - 2.2]),
                ink: ink_on(base),
            };
        }
        let headroom = 1.2 - lightness;
        let base = mix(paint, paint, 0.5);
        let tones = Self {
            paint,
            base,
            lit: to_rgb([
                (lightness + headroom * 0.2).min(0.985),
                chroma * 0.9,
                toward(hue, SUN, 0.16),
            ]),
            rim: to_rgb([
                (lightness + headroom * 0.38).clamp(0.4, lightness.max(0.955)),
                chroma * 0.72,
                toward(hue, SUN, 0.2),
            ]),
            deep: shaded(color, 1.),
            dark: shaded(color, 1.8),
            glow: to_rgb([lightness + 0.085, chroma * 1.2, toward(hue, SUN, 0.2)]),
            ink: ink_on(base),
        };
        if finish.recipe().rim > 0. {
            tones
        } else {
            Self {
                lit: paint,
                deep: paint,
                ..tones
            }
        }
    }

    /// Colours somewhere between those of two paints.
    pub fn mixed(from: &Self, to: &Self, amount: f64, finish: Finish) -> Self {
        Self {
            ink: mix(from.ink, to.ink, amount),
            ..Self::new(mix(from.paint, to.paint, amount), finish)
        }
    }
}
