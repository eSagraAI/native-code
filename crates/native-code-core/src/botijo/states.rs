//! What a Botijo can be up to, told with two eyes and the way a body moves.
use super::{
    eyes::Glyph,
    geometry::lerp,
    gestures::Gesture,
    life::{babble, ease, noise, pace, trace, wave},
    pose::Pose,
};
use std::f64::consts::{PI, TAU};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum State {
    Idle,
    Listening,
    Thinking,
    Reading,
    Searching,
    Working,
    Writing,
    Speaking,
    Waiting,
    Confused,
    Success,
    Error,
    Warning,
    Sleeping,
    Offline,
    Happy,
    Excited,
    Laughing,
    Love,
    Shy,
    Sad,
    Scared,
    Surprised,
    Angry,
    Dizzy,
}

pub struct Beat {
    /// Seconds it has been alive.
    pub time: f64,
    /// Seconds since the state began.
    pub since: f64,
    /// From 0 to 1, different for each one. Keeps them out of sync.
    pub phase: f64,
    /// Measured loudness from 0 to 1, if there is one.
    pub level: Option<f64>,
    /// How many times the body looks the same in one full roll.
    pub sides: u32,
}

pub struct StateSpec {
    /// Turns the eyes into something else.
    pub glyph: Option<Glyph>,
    /// Colour that washes over the body, and how much, from 0 to 1.
    pub tint: Option<(u32, f64)>,
    /// Gesture performed when the state begins.
    pub enter: Option<Gesture>,
    /// Gesture repeated while the state lasts, and every how many seconds.
    pub every: Option<(Gesture, f64)>,
    /// Depth and period, in seconds, of the breathing.
    breath: (f64, f64),
    /// Second of the motion that best sums it up, for when it can't move.
    pub still: f64,
    pub blinks: bool,
    /// Whether it looks around by itself.
    pub glances: bool,
    /// Whether it pays attention to the pointer.
    pub follows: bool,
}

const CALM: StateSpec = StateSpec {
    glyph: None,
    tint: None,
    enter: None,
    every: None,
    breath: (0.014, 3.4),
    still: 0.,
    blinks: true,
    glances: false,
    follows: true,
};

/// How a body crouches and rises when it turns to something else.
const PERK: [f64; 4] = [0.12, -0.08, -0.03, 0.];
const SIDE_YAW: f64 = 0.16;
/// Seconds it takes a working one to roll onto the next side.
const ROLL_STEP: f64 = 0.7;

fn side_of(step: f64) -> f64 {
    if step.rem_euclid(2.) == 0. {
        -1.
    } else {
        1.
    }
}

impl State {
    pub const ALL: [Self; 25] = [
        Self::Idle,
        Self::Listening,
        Self::Thinking,
        Self::Reading,
        Self::Searching,
        Self::Working,
        Self::Writing,
        Self::Speaking,
        Self::Waiting,
        Self::Confused,
        Self::Success,
        Self::Error,
        Self::Warning,
        Self::Sleeping,
        Self::Offline,
        Self::Happy,
        Self::Excited,
        Self::Laughing,
        Self::Love,
        Self::Shy,
        Self::Sad,
        Self::Scared,
        Self::Surprised,
        Self::Angry,
        Self::Dizzy,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Listening => "listening",
            Self::Thinking => "thinking",
            Self::Reading => "reading",
            Self::Searching => "searching",
            Self::Working => "working",
            Self::Writing => "writing",
            Self::Speaking => "speaking",
            Self::Waiting => "waiting",
            Self::Confused => "confused",
            Self::Success => "success",
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Sleeping => "sleeping",
            Self::Offline => "offline",
            Self::Happy => "happy",
            Self::Excited => "excited",
            Self::Laughing => "laughing",
            Self::Love => "love",
            Self::Shy => "shy",
            Self::Sad => "sad",
            Self::Scared => "scared",
            Self::Surprised => "surprised",
            Self::Angry => "angry",
            Self::Dizzy => "dizzy",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|state| state.id() == id)
    }

    pub const fn spec(self) -> StateSpec {
        match self {
            Self::Idle => StateSpec {
                glances: true,
                ..CALM
            },
            Self::Listening => StateSpec { still: 0.3, ..CALM },
            Self::Thinking => StateSpec {
                follows: false,
                still: 1.1,
                ..CALM
            },
            Self::Reading => StateSpec {
                follows: false,
                still: 3.65,
                ..CALM
            },
            Self::Searching => StateSpec {
                follows: false,
                still: 0.6,
                ..CALM
            },
            Self::Working => StateSpec {
                follows: false,
                still: 0.35,
                ..CALM
            },
            Self::Writing => StateSpec {
                follows: false,
                still: 1.3,
                ..CALM
            },
            Self::Speaking => StateSpec {
                still: 0.52,
                ..CALM
            },
            Self::Waiting => StateSpec {
                enter: Some(Gesture::Hop),
                every: Some((Gesture::Hop, 2.7)),
                still: 0.5,
                ..CALM
            },
            Self::Confused => StateSpec { still: 1., ..CALM },
            Self::Success => StateSpec {
                enter: Some(Gesture::Cheer),
                every: Some((Gesture::Shine, 2.9)),
                still: 0.36,
                ..CALM
            },
            Self::Error => StateSpec {
                enter: Some(Gesture::Shake),
                glyph: Some(Glyph::Cross),
                blinks: false,
                still: 0.55,
                ..CALM
            },
            Self::Warning => StateSpec {
                enter: Some(Gesture::Shake),
                still: 0.4,
                ..CALM
            },
            Self::Sleeping => StateSpec {
                follows: false,
                blinks: false,
                breath: (0.045, 4.6),
                still: 1.15,
                ..CALM
            },
            Self::Offline => StateSpec {
                blinks: false,
                follows: false,
                breath: (0., 1.),
                tint: Some((0x8b909c, 0.94)),
                ..CALM
            },
            Self::Happy => StateSpec {
                enter: Some(Gesture::Hop),
                still: 0.3,
                ..CALM
            },
            Self::Excited => StateSpec {
                enter: Some(Gesture::Cheer),
                every: Some((Gesture::Spin, 5.)),
                glyph: Some(Glyph::Star),
                blinks: false,
                still: 0.2,
                ..CALM
            },
            Self::Laughing => StateSpec {
                glyph: Some(Glyph::Chevron),
                blinks: false,
                still: 0.7,
                ..CALM
            },
            Self::Love => StateSpec {
                enter: Some(Gesture::Hop),
                glyph: Some(Glyph::Heart),
                blinks: false,
                still: 0.2,
                ..CALM
            },
            Self::Shy => StateSpec {
                follows: false,
                tint: Some((0xff7f9f, 0.8)),
                still: 0.4,
                ..CALM
            },
            Self::Sad => StateSpec {
                breath: (0.024, 4.4),
                still: 0.7,
                ..CALM
            },
            Self::Scared => StateSpec {
                enter: Some(Gesture::Gasp),
                every: Some((Gesture::Gasp, 3.1)),
                tint: Some((0xe9edf7, 0.6)),
                still: 1.65,
                ..CALM
            },
            Self::Surprised => StateSpec {
                enter: Some(Gesture::Hop),
                still: 0.2,
                ..CALM
            },
            Self::Angry => StateSpec {
                enter: Some(Gesture::Poke),
                tint: Some((0xf5333f, 0.86)),
                still: 0.3,
                ..CALM
            },
            Self::Dizzy => StateSpec {
                enter: Some(Gesture::Spin),
                glyph: Some(Glyph::Swirl),
                follows: false,
                blinks: false,
                still: 0.35,
                ..CALM
            },
        }
    }

    fn posture(self, pose: &mut Pose) {
        match self {
            Self::Idle | Self::Speaking | Self::Excited | Self::Laughing | Self::Love => {}
            Self::Listening => {
                pose.grow = 1.12;
                pose.tilt = 6.;
                pose.pitch = 0.06;
            }
            Self::Thinking => {
                pose.melt = 0.42;
                pose.ripple = 0.95;
                pose.pitch = 0.3;
            }
            Self::Reading => {
                pose.open = 0.8;
                pose.grow = 1.14;
            }
            Self::Searching => pose.grow = 1.2,
            Self::Working => {
                pose.open = 0.54;
                pose.wide = 1.16;
                pose.grow = 1.1;
                pose.pitch = -0.08;
            }
            Self::Writing => {
                pose.puff = 0.92;
                pose.open = 0.7;
                pose.grow = 1.1;
                pose.pitch = -0.24;
            }
            Self::Waiting => {
                pose.grow = 1.18;
                pose.pitch = 0.04;
            }
            Self::Confused => {
                pose.grow = 1.14;
                pose.pitch = 0.14;
            }
            Self::Success | Self::Happy => pose.arc = 1.,
            Self::Error => {
                pose.sag = 0.7;
                pose.tilt = -7.;
            }
            Self::Warning => {
                pose.slant = -0.52;
                pose.grow = 1.12;
                pose.open = 0.94;
            }
            Self::Sleeping => {
                pose.arc = -1.;
                pose.sag = 1.;
                pose.squash = 0.05;
                pose.tilt = 7.;
                pose.pitch = -0.12;
            }
            Self::Offline => {
                pose.open = 0.;
                pose.wide = 1.2;
                pose.sag = 0.6;
                pose.squash = 0.03;
                pose.pitch = -0.12;
                pose.glint = 0.;
            }
            Self::Shy => pose.puff = 0.93,
            Self::Sad => {
                pose.slant = -0.95;
                pose.grow = 1.12;
                pose.pitch = -0.2;
                pose.sag = 0.9;
                pose.squash = 0.03;
                pose.glint = 0.;
            }
            Self::Scared => {
                pose.grow = 1.36;
                pose.puff = 0.88;
                pose.squash = 0.08;
            }
            Self::Surprised => {
                pose.grow = 1.34;
                pose.wide = 1.12;
                pose.squash = -0.07;
                pose.pitch = 0.05;
            }
            Self::Angry => {
                pose.slant = 1.;
                pose.open = 0.9;
                pose.wide = 1.2;
                pose.grow = 1.1;
                pose.glint = 0.;
            }
            Self::Dizzy => pose.ripple = 0.7,
        }
    }

    fn motion(self, pose: &mut Pose, beat: &Beat) {
        let Beat {
            time,
            since,
            phase,
            level,
            sides,
        } = *beat;
        match self {
            Self::Idle => pose.tilt += wave(time, 7.2, 0.) * 1.4,
            Self::Listening => {
                let level = level.unwrap_or_else(|| 0.4 + wave(time, 1.3, 0.) * 0.25);
                pose.puff += level * 0.05;
                pose.ripple += 0.15 + level * 0.9;
                pose.glow = 0.1 + level * 0.5;
                pose.tilt += wave(time, 3.6, 0.) * 2.;
            }
            Self::Thinking => {
                let side = (wave(time, 5.2, 0.12) * 5.).tanh();
                pose.yaw = side * 0.36;
                pose.tilt = side * -5. + wave(time, 2.6, 0.) * 1.2;
                pose.glow = 0.24 + wave(time, 1.7, 0.) * 0.2;
            }
            Self::Reading => {
                let (line, along) = pace(since, 1.5);
                let end = 0.2 + noise(line, phase) * 0.35;
                pose.yaw = lerp(-0.5, end, (along * 5.).floor() / 4.);
                pose.pitch = 0.04 - line % 3. * 0.15;
                pose.tilt = pose.yaw * 9.;
                pose.x = pose.yaw * 5.;
            }
            Self::Searching => {
                let (step, along) = pace(since, 1.1);
                let side = side_of(step);
                pose.yaw = side * (0.34 + noise(step, phase) * 0.26);
                pose.pitch = noise(step + 0.5, phase) * 0.8 - 0.42;
                pose.x = side * 5.;
                pose.tilt = side * 8.;
                pose.squash += trace(&PERK, along);
            }
            Self::Working => {
                let step = (since / ROLL_STEP).floor();
                let progress = since / ROLL_STEP - step;
                let push = (ease(progress * 2.4) * PI).sin();
                pose.yaw = wave(time, 4. * ROLL_STEP, 0.) * 0.14;
                pose.squash += push * 0.07;
                pose.float -= push * 1.6;
                if sides > 1 {
                    pose.roll = (step + ease(progress * 2.)) * TAU / f64::from(sides);
                } else {
                    let side = side_of(step);
                    pose.tilt = side * 8.;
                    pose.x = side * 1.6;
                }
            }
            Self::Writing => {
                let (key, along) = pace(since, 0.22);
                let column = key % 13.;
                let is_back = column > 10.;
                pose.x = if is_back { -8. } else { column * 1.7 - 8. };
                pose.yaw = pose.x * 0.04;
                pose.tilt = if is_back { -8. } else { 4. };
                pose.squash += noise(key, phase) * 0.27 * (1. - ease(along * 2.));
            }
            Self::Speaking => {
                let level = level.unwrap_or_else(|| babble(time));
                pose.squash += 0.05 - level * 0.19;
                pose.float -= level * 2.4;
                pose.ripple += level * 0.35;
                pose.glow = level * 0.3;
                pose.pitch += level * 0.05;
                pose.yaw = wave(time, 5.3, 0.) * 0.17;
                pose.tilt = wave(time, 3.1, 0.) * 3.4;
            }
            Self::Waiting => pose.tilt = (wave(time, 3.4, 0.) * 4.).tanh() * 8.,
            Self::Confused => {
                let (step, along) = pace(since, 2.);
                let side = side_of(step);
                pose.tilt = side * 13.;
                pose.wink = side * 0.5;
                pose.squash += trace(&PERK, along);
            }
            Self::Success => {
                let bounce = wave(time, 1.3, 0.).abs();
                pose.float -= bounce * 3.4;
                pose.squash += (0.45 - bounce) * 0.06;
                pose.tilt = wave(time, 2.6, 0.) * 4.;
            }
            Self::Error => {
                if noise((time * 3.2).floor(), phase) > 0.76 {
                    pose.x += wave(time, 0.07, 0.) * 1.7;
                    pose.tilt += wave(time, 0.09, 0.) * 2.4;
                }
            }
            Self::Warning => {
                let check = wave(time, 3.2, 0.);
                pose.yaw = check * 0.32;
                pose.tilt = check * -6.;
                pose.glow = 0.2 + wave(time, 0.8, 0.) * 0.18;
            }
            Self::Sleeping => pose.tilt += wave(time, 9.2, 0.) * 1.6,
            Self::Offline => {}
            Self::Happy => {
                let swing = wave(time, 1.5, 0.);
                pose.tilt = swing * 6.;
                pose.x = swing * 1.8;
                pose.float -= swing.abs() * 2.4;
            }
            Self::Excited => {
                let (step, along) = pace(time, 0.42);
                let leap = (along * PI).sin() * (0.6 + noise(step, phase) * 0.5);
                pose.float -= leap * 9.;
                pose.squash += 0.1 - leap * 0.2;
                pose.tilt = side_of(step) * 7.;
                pose.grow = 1.1 + leap * 0.2;
            }
            Self::Laughing => {
                let (_, along) = pace(time, 3.);
                let force = trace(&[0.2, 1., 1., 1., 0.8, 0.6, 0.2], along);
                let ha = wave(time, 0.23, 0.) * force;
                pose.squash += ha * 0.22;
                pose.float -= (1. + ha) * 5. * force;
                pose.tilt = trace(&[4., -8., -8., 6., 7., 4., 4.], along);
                pose.pitch = pose.tilt * -0.03;
            }
            Self::Love => {
                let beat = wave(time, 0.86, 0.).max(0.).powi(3);
                pose.grow = 1.12 + beat * 0.2;
                pose.puff += beat * 0.035;
                pose.glow = beat * 0.35;
                pose.tilt = wave(time, 3.4, 0.) * 6.;
            }
            Self::Shy => {
                let (step, along) = pace(since, 4.);
                let side = side_of(step);
                let away = trace(&[1., 1., 1., 1., 0.1, 0., 1., 1., 1.], along);
                let hide = trace(&[0., 0., 0., 0., 0., 0., 1., 1., 0.], along);
                pose.yaw = side * 0.42 * away;
                pose.pitch = 0.08 - away * 0.3;
                pose.tilt = (side * 9. + wave(since, 1., 0.) * 4.) * away;
                pose.grow = 1.3 - away * 0.2;
                pose.squash += hide * 0.16;
                pose.open = 1. - hide;
            }
            Self::Sad => {
                let swing = wave(time, 5.4, 0.);
                pose.tilt = swing * 3.;
                pose.yaw = swing * 0.12;
            }
            Self::Scared => {
                let (step, _) = pace(time, 0.8);
                pose.x += wave(time, 0.11, 0.) * 18.;
                pose.yaw = noise(step, phase) * 1.1 - 0.55;
                pose.tilt = pose.yaw * -9.;
            }
            Self::Surprised => pose.x += wave(time, 0.12, 0.) * 0.3,
            Self::Angry => {
                let huff = wave(time, 1.1, 0.).max(0.);
                pose.x += wave(time, 0.085, 0.) * 0.6;
                pose.puff += huff * 0.045;
                pose.squash += huff * 0.03;
            }
            Self::Dizzy => {
                pose.tilt = wave(time, 2.4, 0.) * 9.;
                pose.x = wave(time, 2.4, 0.25) * 2.8;
                pose.yaw = wave(time, 3.1, 0.) * 0.24;
            }
        }
    }

    /// The pose the state asks for at a moment, before any spring.
    pub fn aim(self, side: f64, beat: &Beat) -> Pose {
        let mut pose = Pose {
            yaw: side * SIDE_YAW,
            ..Pose::REST
        };
        self.posture(&mut pose);
        let (depth, period) = self.spec().breath;
        pose.squash += wave(beat.time, period, 0.) * depth;
        self.motion(&mut pose, beat);
        pose
    }
}
