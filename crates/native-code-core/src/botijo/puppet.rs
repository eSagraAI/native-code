//! A Botijo in motion: every channel follows its state on springs, so any
//! state flows into any other, even halfway through a jump.
use super::{
    badge::Badge,
    body::Dent,
    eyes::{gaze_of, Gaze},
    fabric::{slide_of, GRIP, SWING},
    finish::{Finish, Tones},
    geometry::{lerp, Point},
    gestures::{Gesture, GestureSpec},
    life::{blink_at, ease, glance_at, lid_at, noise, trace},
    pose::{integrate, pull, substeps, Channel, Pose, Spring},
    scene::Shot,
    shapes::{room_in, Mold, Shape, RAYS},
    states::{Beat, State},
    traits::Traits,
};
use std::f64::consts::TAU;

/// What a Botijo looks like and what it is up to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub traits: Traits,
    pub finish: Finish,
    pub state: State,
    pub badge: Option<Badge>,
    /// Under 48 pixels: no blurs, less hair and larger eyes.
    pub small: bool,
    /// Eyes of a glass body, which let the background decide.
    pub glass_ink: u32,
}

impl Look {
    fn tones(&self) -> Tones {
        let paint = match self.state.spec().tint {
            Some((tint, amount)) => super::color::mix(self.traits.color, tint, amount),
            None => self.traits.color,
        };
        Tones::new(paint, self.finish)
    }

    fn aim(&self, time: f64, since: f64, level: Option<f64>) -> Pose {
        self.state.aim(
            self.traits.side,
            &Beat {
                time,
                since,
                phase: self.traits.phase,
                level,
                sides: self.traits.shape.mold().sides,
            },
        )
    }

    /// The drawing that best sums the state up, for one that does not move.
    pub fn still(&self) -> Shot {
        self.still_at(self.state.spec().still)
    }

    pub(super) fn still_at(&self, time: f64) -> Shot {
        let pose = self.aim(time, time, None);
        let glyph = self.state.spec().glyph;
        Shot {
            mold: *self.traits.shape.mold(),
            gap: self.traits.gap,
            finish: self.finish,
            tones: self.tones(),
            badge: self.badge,
            small: self.small,
            glass_ink: self.glass_ink,
            glyph,
            pose,
            gaze: gaze_of(self.traits.eyes, &pose, time, glyph),
            time,
            dent: Dent::default(),
            gleam: 0.,
            lag: [0., 0.],
        }
    }
}

const FADE: f64 = 0.5;
const GAZE_RATE: f64 = 26.;
const LID_RATE: f64 = 70.;
/// Closing the eyes less than this does not show.
const OPEN: f64 = 0.001;
/// What is left when nobody can tell that there is something left.
const DONE: f64 = 0.001;
const PAUSE: f64 = 2.;
const RECOIL: f64 = 0.1;
const HIGH: f64 = -10.;
const SWAY: f64 = 9.;
const PRESS: f64 = 0.24;
const PRESSED: Spring = (300., 10.);
const HAIR: Spring = (240., 11.);
const MORPH: Spring = (150., 10.5);
const SETTLED: f64 = 0.004;
/// The radii, and then everything else that a mold measures and the gap.
const FORM: usize = RAYS + 8;

/// A body on its way to becoming another one.
#[derive(Clone)]
struct Form {
    values: [f64; FORM],
    speeds: [f64; FORM],
    goal: Shape,
    mold: Mold,
    gap: f64,
    settled: bool,
}

fn flatten(mold: &Mold, gap: f64) -> [f64; FORM] {
    std::array::from_fn(|index| match index.checked_sub(RAYS) {
        None => mold.radii[index],
        Some(0) => mold.size,
        Some(1) => mold.shift[0],
        Some(2) => mold.shift[1],
        Some(3) => mold.floor,
        Some(4) => mold.face[0],
        Some(5) => mold.face[1],
        Some(6) => mold.room,
        Some(_) => gap,
    })
}

impl Form {
    fn new(shape: Shape, gap: f64) -> Self {
        let mold = *shape.mold();
        Self {
            values: flatten(&mold, gap),
            speeds: [0.; FORM],
            goal: shape,
            mold,
            gap,
            settled: true,
        }
    }

    fn morph(&mut self, shape: Shape, gap: f64, seconds: f64) {
        if self.settled && self.goal == shape && self.gap == gap {
            return;
        }
        self.goal = shape;
        let goal = shape.mold();
        let target = flatten(goal, gap);
        let count = substeps(seconds);
        let slice = seconds / count as f64;
        let mut moving = false;
        for (index, end) in target.into_iter().enumerate() {
            let (value, speed) = (&mut self.values[index], &mut self.speeds[index]);
            for _ in 0..count {
                *speed = pull(*value, *speed, end, MORPH, slice);
                *value += *speed * slice;
            }
            moving |= (*value - end).abs() > SETTLED || speed.abs() > SETTLED * 10.;
        }
        self.settled = !moving;
        if self.settled {
            self.mold = *goal;
            self.gap = gap;
            return;
        }
        let radii = std::array::from_fn(|ray| self.values[ray]);
        let rest = |index: usize| self.values[RAYS + index];
        let face = [rest(4), rest(5)];
        self.mold = Mold {
            radii,
            size: rest(0),
            shift: [rest(1), rest(2)],
            floor: rest(3),
            face,
            room: room_in(&radii, face).clamp(1., rest(6).max(1.)),
            sides: goal.sides,
        };
        self.gap = rest(7);
    }
}

/// Loose hair, which goes after the body as if a spring tied it.
#[derive(Clone, Copy, Default)]
struct Trail {
    root: Point,
    lag: Point,
    speed: Point,
}

fn root_of(pose: &Pose, room: f64) -> Point {
    let [right, down] = slide_of(pose, room);
    [pose.x + right * GRIP, pose.y + pose.float + down * GRIP]
}

#[derive(Clone, Copy)]
struct Act {
    gesture: Gesture,
    start: f64,
}

#[derive(Clone)]
pub struct Puppet {
    look: Look,
    pose: Pose,
    speed: Pose,
    form: Form,
    gaze: Gaze,
    lid: f64,
    /// Second of its life when its eyes last leapt to look elsewhere.
    leapt: f64,
    dent: Dent,
    dent_speed: f64,
    trail: Trail,
    tones: Tones,
    fade: Option<(Tones, f64)>,
    acts: Vec<Act>,
    time: f64,
    since: f64,
    /// Loudness from 0 to 1 that drives speaking and listening.
    pub level: Option<f64>,
    pub hovered: bool,
    /// Direction it is being pressed from.
    pub pressed: Option<f64>,
    /// Where it looks, from -1 to 1 each way.
    pub attention: Option<Point>,
}

/// How much a Botijo that wide turns to look at something that far from its
/// middle, from -1 to 1 each way.
pub fn attention_of(width: f64, across: f64, down: f64) -> Option<Point> {
    let distance = across.hypot(down);
    if !distance.is_finite() {
        return None;
    }
    let turn =
        (distance / (width * 1.4).max(90.)).tanh() / if distance == 0. { 1. } else { distance };
    Some([across * turn, down * turn])
}

fn chase(rate: f64, seconds: f64) -> f64 {
    1. - (-rate * seconds).exp()
}

impl Puppet {
    /// All movement starts from the still drawing.
    pub fn new(look: Look) -> Self {
        let shot = look.still();
        Self {
            pose: shot.pose,
            speed: Pose::STILL,
            form: Form::new(look.traits.shape, look.traits.gap),
            gaze: shot.gaze,
            lid: 0.,
            leapt: f64::NEG_INFINITY,
            dent: Dent::default(),
            dent_speed: 0.,
            trail: Trail {
                root: root_of(&shot.pose, shot.mold.room),
                ..Trail::default()
            },
            tones: shot.tones,
            fade: None,
            acts: Vec::new(),
            time: look.state.spec().still,
            since: 0.,
            level: None,
            hovered: false,
            pressed: None,
            attention: None,
            look,
        }
    }

    pub fn look(&self) -> &Look {
        &self.look
    }

    /// Gives it another look. It finds its own way there.
    pub fn direct(&mut self, look: Look) {
        let previous = std::mem::replace(&mut self.look, look);
        if previous == look {
            return;
        }
        let (old, new) = (previous.tones(), look.tones());
        if old.paint != new.paint {
            self.fade = Some((self.tones, 0.));
        } else if previous.finish != look.finish && self.fade.is_none() {
            self.tones = new;
        }
        if previous.traits.shape != look.traits.shape || previous.traits.phase != look.traits.phase
        {
            self.play(Gesture::Jolt);
        }
        if previous.state == look.state {
            return;
        }
        self.since = 0.;
        // Only a whole turn puts the pattern on a fabric back where it was.
        let lap = if look.finish.is_fabric() {
            TAU
        } else {
            TAU / f64::from(self.form.mold.sides)
        };
        self.pose.roll -= super::geometry::round_up(self.pose.roll / lap) * lap;
        if let Some(gesture) = look.state.spec().enter {
            self.play(gesture);
        }
    }

    /// Performs a gesture on top of whatever it is doing. Kicks never add up,
    /// however fast they come: the body would fly apart.
    pub fn play(&mut self, gesture: Gesture) {
        let spec = gesture.spec();
        let before = self.acts.iter().position(|act| act.gesture == gesture);
        if let Some(index) = before {
            let recent = self.time - self.acts[index].start < RECOIL;
            if recent || spec.spins > 0. || spec.flips > 0. {
                return;
            }
            self.acts.remove(index);
        }
        for (channel, value) in spec.kick {
            if *channel != Channel::Y || self.pose.y > HIGH {
                *self.speed.get_mut(*channel) = *value;
            }
        }
        self.acts.push(Act {
            gesture,
            start: self.time,
        });
    }

    fn target(&self) -> Pose {
        let mut pose = self.look.aim(self.time, self.since, self.level);
        let spec = self.look.state.spec();
        if spec.glances {
            let [x, y] = glance_at(self.time, self.look.traits.phase);
            pose.yaw += x * 0.36;
            pose.pitch -= y * 0.26;
        }
        if let Some([x, y]) = self.attention.filter(|_| spec.follows) {
            // The eyes go there and keep a hint of what they were doing, and
            // the body leans after them.
            pose.yaw = pose.yaw * 0.25 + x * 0.62;
            pose.pitch = pose.pitch * 0.25 - y * 0.5;
            pose.tilt += self.pose.yaw * 5.;
            pose.x += self.pose.yaw * 2.6;
            pose.squash -= self.pose.pitch * 0.08;
        }
        if self.hovered {
            pose.grow *= 1.1;
            pose.squash -= 0.03;
        }
        if self.pressed.is_some() {
            pose.squash += 0.05;
        }
        for act in &self.acts {
            let GestureSpec { seconds, track, .. } = act.gesture.spec();
            let progress = ((self.time - act.start) / seconds).clamp(0., 1.);
            for (channel, values) in track {
                *pose.get_mut(*channel) += trace(values, progress) - Pose::REST.get(*channel);
            }
        }
        pose.sway = (-self.speed.x * 0.09 - self.speed.tilt * 0.03).clamp(-SWAY, SWAY);
        pose
    }

    /// How big a leap the eyes have ahead to get where the attention is.
    fn leap(&self) -> f64 {
        let spec = self.look.state.spec();
        match self.attention {
            Some([x, y]) if spec.follows && spec.blinks => {
                2. * ((x * 0.62 - self.pose.yaw).powi(2) + (y * 0.5 + self.pose.pitch).powi(2))
            }
            _ => 0.,
        }
    }

    /// Moves it forward in time.
    pub fn advance(&mut self, seconds: f64) {
        if seconds <= 0. {
            return;
        }
        let target = self.target();
        let leap = self.leap();
        integrate(&mut self.pose, &mut self.speed, &target, seconds, 1. + leap);
        self.move_eyes(seconds, leap);
        self.recolor(seconds);
        let traits = self.look.traits;
        self.form.morph(traits.shape, traits.gap, seconds);
        self.give_way(seconds);
        self.pass_time(seconds);
        self.trail_hair(seconds);
    }

    fn move_eyes(&mut self, seconds: f64, leap: f64) {
        let spec = self.look.state.spec();
        let phase = self.look.traits.phase;
        let mut blink = 0.;
        if spec.blinks {
            // People often blink when they turn to look at something else.
            if self.time - self.leapt > PAUSE && leap > noise(self.time.floor(), phase) {
                self.leapt = self.time;
            }
            blink = blink_at(self.time, phase).max(lid_at(self.time - self.leapt));
        }
        let lid = self.lid + (blink - self.lid) * chase(LID_RATE, seconds);
        self.lid = if lid < OPEN { 0. } else { lid };
        let goal = gaze_of(self.look.traits.eyes, &self.pose, self.time, spec.glyph);
        let amount = chase(GAZE_RATE, seconds);
        for (eye, goal) in self.gaze.iter_mut().zip(goal) {
            let left = eye.iter().zip(&goal).fold(0_f64, |left, (from, to)| {
                left.max((to[0] - from[0]).abs())
                    .max((to[1] - from[1]).abs())
            });
            if left < DONE {
                *eye = goal;
                continue;
            }
            for (point, goal) in eye.iter_mut().zip(goal) {
                *point = [
                    lerp(point[0], goal[0], amount),
                    lerp(point[1], goal[1], amount),
                ];
            }
        }
    }

    fn recolor(&mut self, seconds: f64) {
        let Some((from, progress)) = self.fade else {
            return;
        };
        let goal = self.look.tones();
        let progress = progress + seconds / FADE;
        if progress < 1. {
            self.tones = Tones::mixed(&from, &goal, ease(progress), self.look.finish);
            self.fade = Some((from, progress));
        } else {
            self.tones = goal;
            self.fade = None;
        }
    }

    fn give_way(&mut self, seconds: f64) {
        let goal = if self.pressed.is_some() { PRESS } else { 0. };
        let count = substeps(seconds);
        let slice = seconds / count as f64;
        self.dent.angle = self.pressed.unwrap_or(self.dent.angle);
        for _ in 0..count {
            self.dent_speed = pull(self.dent.depth, self.dent_speed, goal, PRESSED, slice);
            self.dent.depth += self.dent_speed * slice;
        }
        if (self.dent.depth - goal).abs() < 0.001 && self.dent_speed.abs() < 0.01 {
            self.dent.depth = goal;
            self.dent_speed = 0.;
        }
    }

    fn pass_time(&mut self, seconds: f64) {
        if let Some((gesture, period)) = self.look.state.spec().every {
            let before = (self.since / period).floor();
            if ((self.since + seconds) / period).floor() > before {
                self.play(gesture);
            }
        }
        self.time += seconds;
        self.since += seconds;
        let time = self.time;
        self.acts
            .retain(|act| time - act.start < act.gesture.spec().seconds);
    }

    fn trail_hair(&mut self, seconds: f64) {
        let next = root_of(&self.shown(), self.form.mold.room);
        let count = substeps(seconds);
        let slice = seconds / count as f64;
        for (axis, goal) in next.into_iter().enumerate() {
            let mut at = self.trail.root[axis] + self.trail.lag[axis] - goal;
            let mut going = self.trail.speed[axis];
            for _ in 0..count {
                going = pull(at, going, 0., HAIR, slice);
                at += going * slice;
            }
            self.trail.lag[axis] = at.clamp(-SWING, SWING);
            self.trail.speed[axis] = going;
        }
        self.trail.root = next;
    }

    /// The pose with the whole turns that no spring knows of.
    fn shown(&self) -> Pose {
        let turns = |whole: fn(&GestureSpec) -> f64| -> f64 {
            self.acts
                .iter()
                .map(|act| {
                    let spec = act.gesture.spec();
                    whole(&spec) * ease((self.time - act.start) / spec.seconds)
                })
                .sum()
        };
        Pose {
            yaw: self.pose.yaw + turns(|spec| spec.spins) * TAU,
            tilt: self.pose.tilt + turns(|spec| spec.flips) * 360.,
            ..self.pose
        }
    }

    /// Everything needed to draw it the way it is right now.
    pub fn shot(&self) -> Shot {
        let gleam = self
            .acts
            .iter()
            .find(|act| act.gesture.spec().gleams)
            .map_or(0., |act| {
                ((self.time - act.start) / act.gesture.spec().seconds).clamp(0., 1.)
            });
        let shut = |eye: super::eyes::EyeOutline| {
            eye.map(|[x, y]| [x * (1. + self.lid * 0.14), y * (1. - self.lid * 0.86)])
        };
        Shot {
            mold: self.form.mold,
            gap: self.form.gap,
            finish: self.look.finish,
            tones: self.tones,
            badge: self.look.badge,
            small: self.look.small,
            glass_ink: self.look.glass_ink,
            glyph: self.look.state.spec().glyph,
            pose: self.shown(),
            gaze: if self.lid > 0. {
                self.gaze.map(shut)
            } else {
                self.gaze
            },
            time: self.time,
            dent: self.dent,
            gleam,
            lag: self.trail.lag,
        }
    }

    #[cfg(test)]
    pub(super) fn pose(&self) -> &Pose {
        &self.pose
    }

    /// Whether a gesture is under way.
    pub fn is_performing(&self) -> bool {
        !self.acts.is_empty()
    }
}

impl Shot {
    /// At most how far any point goes from one drawing to another, in units
    /// of the canvas. What nobody can tell does not need a new drawing.
    pub fn drift_from(&self, before: &Self) -> f64 {
        let is_cut = self.mold != before.mold
            || self.gap != before.gap
            || self.tones != before.tones
            || self.finish != before.finish
            || self.badge != before.badge
            || self.small != before.small
            || self.glass_ink != before.glass_ink
            || self.glyph != before.glyph
            || self.gleam != before.gleam
            || self.dent.angle != before.dent.angle;
        if is_cut {
            return f64::INFINITY;
        }
        let mut drift = (self.dent.depth - before.dent.depth).abs() * 50.
            + (self.lag[0] - before.lag[0]).abs()
            + (self.lag[1] - before.lag[1]).abs()
            + (self.pose.ripple * (self.time - before.time)).abs() * 8.;
        for (channel, reach) in REACH {
            drift += (self.pose.get(channel) - before.pose.get(channel)).abs() * reach;
        }
        let mut eyes = 0_f64;
        for (eye, old) in self.gaze.iter().zip(&before.gaze) {
            for (point, old) in eye.iter().zip(old) {
                eyes = eyes.max((point[0] - old[0]).abs() + (point[1] - old[1]).abs());
            }
        }
        drift + eyes
    }
}

/// How far each channel takes the point that it moves the most.
const REACH: [(Channel, f64); 16] = [
    (Channel::X, 1.),
    (Channel::Y, 1.),
    (Channel::Float, 1.),
    (Channel::Tilt, 1.),
    (Channel::Roll, 56.),
    (Channel::Squash, 93.),
    (Channel::Puff, 94.),
    (Channel::Sag, 8.),
    (Channel::Melt, 16.),
    (Channel::Ripple, 3.2),
    (Channel::Sway, 2.3),
    (Channel::Yaw, 40.),
    (Channel::Pitch, 40.),
    (Channel::Grow, 13.),
    (Channel::Glint, 3.),
    (Channel::Glow, 10.),
];
