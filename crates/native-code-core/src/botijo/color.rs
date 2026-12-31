use super::geometry::{lerp, round_up, turn_between, Point};

/// Lightness, chroma and hue, the last one in radians.
pub type Oklch = [f64; 3];

fn channels(rgb: u32) -> [f64; 3] {
    [rgb >> 16 & 255, rgb >> 8 & 255, rgb & 255].map(f64::from)
}

fn write(channels: [f64; 3]) -> u32 {
    channels.into_iter().fold(0, |rgb, value| {
        rgb << 8 | round_up(value).clamp(0., 255.) as u32
    })
}

fn to_linear(value: f64) -> f64 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn to_gamma(value: f64) -> f64 {
    if value <= 0.0031308 {
        value * 12.92
    } else {
        1.055 * value.powf(1. / 2.4) - 0.055
    }
}

fn to_linear_rgb([lightness, chroma, hue]: Oklch) -> [f64; 3] {
    let a = chroma * hue.cos();
    let b = chroma * hue.sin();
    let l = (lightness + 0.3963377774 * a + 0.2158037573 * b).powi(3);
    let m = (lightness - 0.1055613458 * a - 0.0638541728 * b).powi(3);
    let s = (lightness - 0.0894841775 * a - 1.291485548 * b).powi(3);
    [
        4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
    ]
}

pub fn to_oklch(rgb: u32) -> Oklch {
    let [r, g, b] = channels(rgb).map(|value| to_linear(value / 255.));
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    let a = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s;
    let b = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;
    [
        0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
        a.hypot(b),
        b.atan2(a),
    ]
}

/// The closest colour a screen can show, giving up chroma before hue.
pub fn to_rgb([lightness, chroma, hue]: Oklch) -> u32 {
    let l = lightness.clamp(0., 1.);
    let mut c = chroma.max(0.);
    let mut rgb = to_linear_rgb([l, c, hue]);
    while c > 0.002 && !rgb.iter().all(|value| *value > -0.0005 && *value < 1.0005) {
        c *= 0.94;
        rgb = to_linear_rgb([l, c, hue]);
    }
    write(rgb.map(|value| to_gamma(value).clamp(0., 1.) * 255.))
}

const GREY: f64 = 0.03;

fn axes([_, chroma, hue]: Oklch) -> Point {
    [chroma * hue.cos(), chroma * hue.sin()]
}

/// Two vivid colours travel around the hue circle, so they never meet in grey.
/// A grey is at its centre: from there, or to there, the way is straight.
pub fn mix(from: u32, to: u32, amount: f64) -> u32 {
    let start = to_oklch(from);
    let end = to_oklch(to);
    let lightness = lerp(start[0], end[0], amount);
    if start[1].min(end[1]) < GREY {
        let ([from_a, from_b], [to_a, to_b]) = (axes(start), axes(end));
        let a = lerp(from_a, to_a, amount);
        let b = lerp(from_b, to_b, amount);
        return to_rgb([lightness, a.hypot(b), b.atan2(a)]);
    }
    to_rgb([
        lightness,
        lerp(start[1], end[1], amount),
        start[2] + turn_between(start[2], end[2]) * amount,
    ])
}

/// A colour under a thin coat of another, as a browser would paint it.
pub fn coated(rgb: u32, coat: u32, amount: f64) -> u32 {
    let over = channels(coat);
    let mut under = channels(rgb);
    for (value, coat) in under.iter_mut().zip(over) {
        *value = lerp(*value, coat, amount);
    }
    write(under)
}
