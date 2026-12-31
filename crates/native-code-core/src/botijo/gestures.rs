//! One-off moves on top of whatever a Botijo is doing. Springs draw the curve
//! between the values of a track, and every track ends at rest.
use super::pose::Channel::{self, *};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Gesture {
    Hop,
    Nod,
    Shake,
    Wink,
    Spin,
    Flip,
    Pop,
    Gasp,
    Sigh,
    /// Parts of some states, never played on their own.
    Cheer,
    Shine,
    Poke,
    /// What it feels when it becomes someone else.
    Jolt,
}

pub struct GestureSpec {
    pub seconds: f64,
    pub track: &'static [(Channel, &'static [f64])],
    /// Speed given to some channels at the start.
    pub kick: &'static [(Channel, f64)],
    /// Whole turns around itself, like a top.
    pub spins: f64,
    /// Whole somersaults.
    pub flips: f64,
    /// Whether a sweep of light crosses the body.
    pub gleams: bool,
}

const PLAIN: GestureSpec = GestureSpec {
    seconds: 1.,
    track: &[],
    kick: &[],
    spins: 0.,
    flips: 0.,
    gleams: false,
};

impl Gesture {
    /// The nine that can be played by name.
    pub const ALL: [Self; 9] = [
        Self::Hop,
        Self::Nod,
        Self::Shake,
        Self::Wink,
        Self::Spin,
        Self::Flip,
        Self::Pop,
        Self::Gasp,
        Self::Sigh,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Hop => "hop",
            Self::Nod => "nod",
            Self::Shake => "shake",
            Self::Wink => "wink",
            Self::Spin => "spin",
            Self::Flip => "flip",
            Self::Pop => "pop",
            Self::Gasp => "gasp",
            Self::Sigh => "sigh",
            Self::Cheer => "cheer",
            Self::Shine => "shine",
            Self::Poke => "poke",
            Self::Jolt => "jolt",
        }
    }

    pub const fn spec(self) -> GestureSpec {
        match self {
            Self::Hop => GestureSpec {
                seconds: 0.5,
                kick: &[(Y, -112.), (Squash, -2.6)],
                ..PLAIN
            },
            Self::Nod => GestureSpec {
                seconds: 0.84,
                track: &[
                    (Pitch, &[0., -0.48, 0., 0.34, 0., -0.17, 0., 0., 0.]),
                    (Squash, &[0., 0.06, 0., -0.04, 0., 0.02, 0., 0., 0.]),
                ],
                ..PLAIN
            },
            Self::Shake => GestureSpec {
                seconds: 0.78,
                track: &[
                    (
                        Yaw,
                        &[0., 1.1, 0., -1., 0., 0.7, 0., -0.4, 0., 0.2, 0., 0., 0.],
                    ),
                    (X, &[0., 6., 0., -5., 0., 4., 0., -2., 0., 1., 0., 0., 0.]),
                ],
                ..PLAIN
            },
            Self::Wink => GestureSpec {
                seconds: 0.6,
                track: &[
                    (Wink, &[1., 1., 1., 1., 0., 0.]),
                    (Tilt, &[6., 6., 6., 6., 0., 0.]),
                ],
                ..PLAIN
            },
            Self::Spin => GestureSpec {
                seconds: 0.9,
                spins: 1.,
                track: &[(Squash, &[0., -0.04, -0.05, -0.04, 0.])],
                ..PLAIN
            },
            Self::Flip => GestureSpec {
                seconds: 0.62,
                kick: &[(Y, -168.), (Squash, -3.2)],
                flips: 1.,
                ..PLAIN
            },
            Self::Pop => GestureSpec {
                seconds: 0.8,
                kick: &[(Puff, -16.)],
                track: &[
                    (Puff, &[0., 0., 1., 1., 1.]),
                    (Squash, &[0., 0., -0.15, 0.1, 0.]),
                ],
                ..PLAIN
            },
            Self::Gasp => GestureSpec {
                seconds: 0.9,
                track: &[
                    (Squash, &[0., -0.25, -0.2, -0.15, 0., 0.]),
                    (Grow, &[1., 1.5, 1.5, 1.4, 1., 1.]),
                ],
                ..PLAIN
            },
            Self::Sigh => GestureSpec {
                seconds: 1.4,
                track: &[
                    (Puff, &[1., 1.1, 1.1, 0.95, 0.95, 1., 1.]),
                    (Squash, &[0., -0.1, -0.1, 0.1, 0.1, 0.1, 0.]),
                    (Sag, &[0., -0.3, -0.3, 1.2, 1.2, 1., 0.]),
                    (Pitch, &[0., 0.2, 0.2, -0.2, -0.2, -0.1, 0.]),
                    (Open, &[1., 1., 0., 0., 0., 0.5, 1.]),
                ],
                ..PLAIN
            },
            Self::Cheer => GestureSpec {
                seconds: 1.1,
                kick: &[(Y, -134.), (Squash, -3.)],
                spins: 1.,
                gleams: true,
                track: &[(Arc, &[1., 0.])],
                ..PLAIN
            },
            Self::Shine => GestureSpec {
                gleams: true,
                ..PLAIN
            },
            Self::Poke => GestureSpec {
                seconds: 0.7,
                kick: &[(Squash, 3.6), (Ripple, 6.)],
                track: &[(Open, &[0., 0., 0., 1., 1., 1., 1.])],
                ..PLAIN
            },
            Self::Jolt => GestureSpec {
                seconds: 0.1,
                kick: &[(Ripple, 7.), (Squash, -1.75)],
                ..PLAIN
            },
        }
    }
}
