//! The dock's spring clock. Every moving part of the dock is a
//! [`Spring`]; short hovers and fades are an [`Ease`].
use std::time::Duration;

/// A frame never advances more than this, so a stalled frame cannot throw a
/// spring past its target.
const MAX_STEP: f32 = 1. / 30.;
const SUBSTEPS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Config {
    pub stiffness: f32,
    pub damping: f32,
}

const fn config(stiffness: f32, damping: f32) -> Config {
    Config { stiffness, damping }
}

pub(super) const SOFT: Config = config(170., 19.);
pub(super) const SNAPPY: Config = config(320., 24.);
pub(super) const WOBBLY: Config = config(210., 13.);
pub(super) const LIQUID_OPEN: Config = config(190., 19.);
pub(super) const LIQUID_CLOSE: Config = config(280., 33.);
pub(super) const STRETCH_FOLLOW: Config = config(300., 30.);
pub(super) const TUCK: Config = config(260., 22.);
/// Programmatic scrolling settles without overshooting the list.
pub(super) const SCROLL: Config = config(300., 35.);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    Still,
    Moving,
    /// The spring reached its target in this step.
    Rested,
}

#[derive(Clone, Debug)]
pub(super) struct Spring {
    pub value: f32,
    pub target: f32,
    velocity: f32,
    config: Config,
    /// A target was set and its arrival has not been reported yet.
    pending: bool,
}

impl Spring {
    pub(super) fn new(value: f32, config: Config) -> Self {
        Self {
            value,
            target: value,
            velocity: 0.,
            config,
            pending: false,
        }
    }

    /// Heads for `target`; with `still` (reduced motion) it is there at once.
    pub(super) fn to(&mut self, target: f32, still: bool) {
        self.target = target;
        self.pending = true;
        if still {
            self.value = target;
            self.velocity = 0.;
        }
    }

    pub(super) fn drive(&mut self, target: f32, config: Config, still: bool) {
        self.config = config;
        self.to(target, still);
    }

    pub(super) fn jump(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.velocity = 0.;
        self.pending = false;
    }

    pub(super) fn moving(&self) -> bool {
        self.pending || self.value != self.target
    }

    pub(super) fn step(&mut self, elapsed: Duration) -> Step {
        if !self.moving() {
            return Step::Still;
        }
        let dt = elapsed.as_secs_f32().min(MAX_STEP) / SUBSTEPS as f32;
        for _ in 0..SUBSTEPS {
            let force = -self.config.stiffness * (self.value - self.target)
                - self.config.damping * self.velocity;
            self.velocity += force * dt;
            self.value += self.velocity * dt;
            if self.velocity.abs() < 0.01 && (self.value - self.target).abs() < 0.005 {
                self.value = self.target;
                self.velocity = 0.;
                self.pending = false;
                return Step::Rested;
            }
        }
        Step::Moving
    }
}

/// A value that eases to its target over a fixed time, for hover and fades.
#[derive(Clone, Copy, Debug)]
pub(super) struct Ease {
    from: f32,
    to: f32,
    elapsed: f32,
    length: f32,
}

impl Ease {
    pub(super) fn rest(value: f32) -> Self {
        Self {
            from: value,
            to: value,
            elapsed: 1.,
            length: 1.,
        }
    }

    pub(super) fn go(&mut self, to: f32, length: Duration, still: bool) {
        if self.to == to {
            return;
        }
        *self = if still {
            Self::rest(to)
        } else {
            Self {
                from: self.value(),
                to,
                elapsed: 0.,
                length: length.as_secs_f32(),
            }
        };
    }

    pub(super) fn value(&self) -> f32 {
        if self.elapsed >= self.length {
            return self.to;
        }
        let t = ease_out(self.elapsed / self.length);
        self.from + (self.to - self.from) * t
    }

    /// Whether another frame is needed.
    pub(super) fn step(&mut self, elapsed: Duration) -> bool {
        if self.elapsed >= self.length {
            return false;
        }
        self.elapsed += elapsed.as_secs_f32();
        true
    }
}

/// The dock's standard curve for short transitions.
pub(super) fn ease_out(t: f32) -> f32 {
    crate::reveal::bezier(t.clamp(0., 1.), 0.23, 1., 0.32, 1.)
}

/// The curve that lands a finished result past its place and back.
pub(super) fn ease_back(t: f32) -> f32 {
    crate::reveal::bezier(t.clamp(0., 1.), 0.34, 1.56, 0.64, 1.)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Duration = Duration::from_millis(16);

    #[test]
    fn a_spring_reaches_its_target_and_reports_it_once() {
        let mut spring = Spring::new(0., SNAPPY);
        spring.to(1., false);
        let mut rests = 0;
        for _ in 0..400 {
            if spring.step(FRAME) == Step::Rested {
                rests += 1;
            }
        }
        assert_eq!(spring.value, 1.);
        assert_eq!(rests, 1);
        assert_eq!(spring.step(FRAME), Step::Still);
    }

    #[test]
    fn a_wobbly_spring_overshoots_and_a_closing_one_does_not() {
        let peak = |config| {
            let mut spring = Spring::new(0., config);
            spring.to(1., false);
            let mut peak = 0f32;
            for _ in 0..400 {
                spring.step(FRAME);
                peak = peak.max(spring.value);
            }
            peak
        };
        assert!(peak(WOBBLY) > 1.1);
        assert!(peak(LIQUID_CLOSE) < 1.01);
    }

    #[test]
    fn reduced_motion_arrives_at_once_but_still_reports_its_arrival() {
        let mut spring = Spring::new(0., SOFT);
        spring.to(7., true);
        assert_eq!(spring.value, 7.);
        assert_eq!(spring.step(FRAME), Step::Rested);
        assert_eq!(spring.step(FRAME), Step::Still);
    }

    #[test]
    fn a_stalled_frame_does_not_throw_a_spring_away() {
        let mut spring = Spring::new(0., SNAPPY);
        spring.to(1., false);
        spring.step(Duration::from_secs(5));
        assert!(spring.value.abs() < 2.);
    }

    #[test]
    fn an_ease_starts_from_where_it_was_interrupted() {
        let length = Duration::from_millis(160);
        let mut ease = Ease::rest(1.);
        ease.go(2., length, false);
        assert!(ease.step(Duration::from_millis(40)));
        let middle = ease.value();
        assert!(middle > 1. && middle < 2.);
        ease.go(1., length, false);
        assert_eq!(ease.value(), middle);
        ease.go(3., length, true);
        assert_eq!(ease.value(), 3.);
        assert!(!ease.step(FRAME));
    }
}
