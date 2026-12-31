//! The small rhythms that keep a Botijo alive: waves, blinks and glances.
use super::geometry::{lerp, Point};
use std::f64::consts::TAU;

pub fn wave(time: f64, period: f64, offset: f64) -> f64 {
    ((time / period + offset) * TAU).sin()
}

pub fn noise(step: f64, phase: f64) -> f64 {
    let value = (step * 127.1 + phase * 311.7).sin() * 43758.5453;
    value - value.floor()
}

pub fn ease(progress: f64) -> f64 {
    let t = progress.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

/// Goes from value to value. `progress` is 0 on the first, 1 on the last.
pub fn trace(values: &[f64], progress: f64) -> f64 {
    let way = (progress * (values.len() as f64 - 1.)).max(0.);
    let step = (way as usize).min(values.len() - 1);
    let from = values[step];
    let to = values.get(step + 1).copied().unwrap_or(from);
    lerp(from, to, ease(way - step as f64))
}

/// Splits time into steps. Some last longer than others, so nothing ticks.
pub fn pace(time: f64, seconds: f64) -> (f64, f64) {
    let way = time / seconds + wave(time, seconds * 4., 0.) * 0.25;
    (way.floor(), way - way.floor())
}

const BLINK_EVERY: f64 = 3.6;
const BLINK_HALF: f64 = 0.085;

/// How shut the eyes are at a moment of a blink.
pub fn lid_at(elapsed: f64) -> f64 {
    (1. - (elapsed - BLINK_HALF).abs() / BLINK_HALF).max(0.)
}

pub fn blink_at(time: f64, phase: f64) -> f64 {
    let step = (time / BLINK_EVERY).floor();
    let elapsed = time - step * BLINK_EVERY - noise(step, phase) * (BLINK_EVERY - 0.8);
    let again = if noise(step + 0.5, phase) > 0.78 {
        lid_at(elapsed - 0.27)
    } else {
        0.
    };
    lid_at(elapsed).max(again)
}

const GLANCE_EVERY: f64 = 2.3;

pub fn glance_at(time: f64, phase: f64) -> Point {
    let step = (time / GLANCE_EVERY + phase).floor();
    if noise(step, phase) < 0.5 {
        return [0., 0.];
    }
    [
        noise(step + 0.25, phase) * 1.7 - 0.85,
        noise(step + 0.75, phase) * 1.1 - 0.6,
    ]
}

/// The loudness of someone who speaks, when nobody measures it.
pub fn babble(time: f64) -> f64 {
    let phrase = ease(wave(time, 3.1, 0.) * 1.4 + 0.95);
    let syllable = 0.36
        + 0.34 * wave(time, 0.21, 0.)
        + 0.24 * wave(time, 0.34, 0.3)
        + 0.18 * wave(time, 0.13, 0.7);
    syllable.max(0.) * phrase
}
