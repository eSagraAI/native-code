use std::f64::consts::TAU;

pub type Point = [f64; 2];

pub fn lerp(from: f64, to: f64, amount: f64) -> f64 {
    from + (to - from) * amount
}

/// Rounds halves up, as the original does, so both write the same numbers.
pub fn round_up(value: f64) -> f64 {
    (value + 0.5).floor()
}

pub fn round(value: f64) -> f64 {
    round_up(value * 100.) / 100.
}

/// Shortest way from one angle to another.
pub fn turn_between(from: f64, to: f64) -> f64 {
    (to - from + TAU / 2.).rem_euclid(TAU) - TAU / 2.
}

pub fn number(value: f64) -> String {
    if value == 0. {
        "0".into()
    } else {
        value.to_string()
    }
}

fn at(path: &mut String, x: f64, y: f64) {
    path.push_str(&number(round(x)));
    path.push(' ');
    path.push_str(&number(round(y)));
}

/// A smooth line where each point bends the curve between its two sides.
pub fn blob(points: &[Point], close: &str) -> String {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return String::new();
    };
    let mut path = String::with_capacity(points.len() * 14);
    path.push('M');
    at(
        &mut path,
        (last[0] + first[0]) / 2.,
        (last[1] + first[1]) / 2.,
    );
    for (index, [x, y]) in points.iter().enumerate() {
        let [next_x, next_y] = points[(index + 1) % points.len()];
        if index == 0 {
            path.push('Q');
            at(&mut path, *x, *y);
            path.push(' ');
        } else {
            path.push('T');
        }
        at(&mut path, (x + next_x) / 2., (y + next_y) / 2.);
    }
    path.push_str(close);
    path
}
