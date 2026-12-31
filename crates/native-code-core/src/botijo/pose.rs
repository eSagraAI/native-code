//! Everything that can move in a Botijo, and the springs that take it there.
//! Distances are in units of its 100 x 100 canvas and angles in radians,
//! unless said otherwise.

macro_rules! channels {
    ($($(#[$doc:meta])* $field:ident $channel:ident = $rest:expr;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct Pose { $($(#[$doc])* pub $field: f64,)* }

        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Channel { $($channel,)* }

        impl Channel {
            pub const ALL: &'static [Self] = &[$(Self::$channel,)*];

            pub const fn id(self) -> &'static str {
                match self { $(Self::$channel => stringify!($field),)* }
            }
        }

        impl Pose {
            pub const REST: Self = Self { $($field: $rest,)* };
            pub const STILL: Self = Self { $($field: 0.,)* };

            pub fn get(&self, channel: Channel) -> f64 {
                match channel { $(Channel::$channel => self.$field,)* }
            }

            pub fn get_mut(&mut self, channel: Channel) -> &mut f64 {
                match channel { $(Channel::$channel => &mut self.$field,)* }
            }
        }
    };
}

channels! {
    /// Sideways shift.
    x X = 0.;
    /// Jump height, negative upwards. Driven by gravity.
    y Y = 0.;
    /// Vertical shift that gravity ignores, negative upwards.
    float Float = 0.;
    /// Lean, in degrees.
    tilt Tilt = 0.;
    /// Turns the body like a wheel. The face stays upright.
    roll Roll = 0.;
    /// Positive is short and wide, negative is tall and thin.
    squash Squash = 0.;
    /// Size of the body.
    puff Puff = 1.;
    /// How much the body sinks into its lower half, from 0 to 1.
    sag Sag = 0.;
    /// How much the shape softens into a circle, from 0 to 1.
    melt Melt = 0.;
    /// Height of the waves that run along the edge.
    ripple Ripple = 0.;
    /// How far the top trails behind the bottom.
    sway Sway = 0.;
    /// Turn to the sides. Positive looks right.
    yaw Yaw = 0.;
    /// Nod. Positive looks up.
    pitch Pitch = 0.;
    /// How open the eyes are, from 0 to 1.
    open Open = 1.;
    /// -1 closes the left eye, 1 closes the right one.
    wink Wink = 0.;
    /// Width of the eyes.
    wide Wide = 1.;
    /// Slant of the eyelids: positive is angry, negative is sad.
    slant Slant = 0.;
    /// Bends the eyes: 1 is `^ ^`, -1 is asleep.
    arc Arc = 0.;
    /// Size of the eyes.
    grow Grow = 1.;
    /// Visibility of the glint in the eyes, from 0 to 1.
    glint Glint = 1.;
    /// Light inside the body, from 0 to 1.
    glow Glow = 0.;
}

/// Stiffness and damping.
pub type Spring = (f64, f64);

const STEP: f64 = 1. / 120.;
const GRAVITY: f64 = 640.;
const BOUNCE: f64 = 0.3;
const DIVE: f64 = 45.;
const IMPACT: f64 = 0.018;
const SPLASH: f64 = 0.05;

const EYES: Spring = (420., 32.);
const LOOK: Spring = (130., 17.);
const BODY: Spring = (150., 13.);
const JELLY: Spring = (120., 9.);

impl Channel {
    fn spring(self) -> Option<Spring> {
        Some(match self {
            Self::Y => return None,
            Self::X => (260., 17.),
            Self::Float | Self::Tilt => BODY,
            Self::Roll => (230., 17.),
            Self::Squash => (270., 13.),
            Self::Puff => (260., 15.),
            Self::Sag | Self::Melt => JELLY,
            Self::Ripple => (80., 7.),
            Self::Sway => (210., 8.),
            Self::Yaw | Self::Pitch => LOOK,
            Self::Open | Self::Wide | Self::Slant | Self::Arc | Self::Glint => EYES,
            Self::Wink => (700., 45.),
            Self::Grow => (300., 17.),
            Self::Glow => (120., 20.),
        })
    }
}

pub fn pull(value: f64, speed: f64, target: f64, spring: Spring, seconds: f64) -> f64 {
    speed + (spring.0 * (target - value) - spring.1 * speed) * seconds
}

/// Small steps keep the springs stable however long a frame took.
pub fn substeps(seconds: f64) -> usize {
    ((seconds / STEP).ceil() as usize).max(1)
}

fn fall(pose: &mut Pose, speed: &mut Pose, seconds: f64) {
    if pose.y >= 0. && speed.y >= 0. {
        return;
    }
    speed.y += GRAVITY * seconds;
    pose.y += speed.y * seconds;
    if pose.y < 0. {
        return;
    }
    speed.squash += speed.y * IMPACT;
    speed.ripple += speed.y * SPLASH;
    speed.y = if speed.y > DIVE {
        speed.y * -BOUNCE
    } else {
        0.
    };
    pose.y = 0.;
}

/// Moves every channel towards its target through its own spring. `hurry` is
/// how many times faster than the rest the eyes turn.
pub fn integrate(pose: &mut Pose, speed: &mut Pose, target: &Pose, seconds: f64, hurry: f64) {
    let count = substeps(seconds);
    let slice = seconds / count as f64;
    for _ in 0..count {
        for channel in Channel::ALL {
            let Some(spring) = channel.spring() else {
                continue;
            };
            let step = if matches!(channel, Channel::Yaw | Channel::Pitch) {
                slice * hurry
            } else {
                slice
            };
            let next = pull(
                pose.get(*channel),
                speed.get(*channel),
                target.get(*channel),
                spring,
                step,
            );
            *speed.get_mut(*channel) = next;
            *pose.get_mut(*channel) += next * step;
        }
        pose.puff = pose.puff.max(0.);
        fall(pose, speed, slice);
    }
}
