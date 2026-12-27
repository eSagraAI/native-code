//! The dock's geometry, in stage coordinates: a 462×560 stage whose right edge
//! is the side of the screen. The body curves out into that side, the chat
//! panel hangs off it through a neck, and whatever touches melts together:
//! [`liquid`] treats every shape as a blurred mass and outlines the sum.
use std::collections::HashMap;
use std::f32::consts::FRAC_PI_2;

pub(super) const SEAT: f32 = 44.;
pub(super) const SEAT_PITCH: f32 = SEAT + 10.;
pub(super) const DOCK_PAD: f32 = 10.;
pub(super) const DOCK_WIDTH: f32 = SEAT + DOCK_PAD * 2.;
pub(super) const PANEL_GAP: f32 = 18.;
pub(super) const PANEL_WIDTH: f32 = 380.;
pub(super) const PANEL_HEIGHT: f32 = 560.;
const PANEL_RADIUS: f32 = 24.;
pub(super) const STAGE_WIDTH: f32 = PANEL_WIDTH + PANEL_GAP + DOCK_WIDTH;
pub(super) const DOCK_LEFT: f32 = STAGE_WIDTH - DOCK_WIDTH;
pub(super) const SEAT_CENTER_X: f32 = DOCK_LEFT + DOCK_WIDTH / 2.;
/// The screen's side falls this far inside the stage, so the body bleeds out.
pub(super) const BLEED: f32 = 5.;
/// Where the screen ends.
pub(super) const SIDE: f32 = STAGE_WIDTH - BLEED;
/// Room around the stage for the parts that overshoot it.
pub(super) const MARGIN: f32 = 40.;
/// Eight seats and a half fit before the list scrolls.
const LONGEST_VIEW: f32 = 8.5 * SEAT_PITCH - DOCK_PAD / 2.;
/// Space above the first seat for a badge or a seat that grows.
pub(super) const LIST_INSET: f32 = 4.;
pub(super) const HANDLE_STROKE: f32 = 4.;
/// A drag stretches the body at most this much.
pub(super) const MAX_STRETCH: f32 = 14.;
/// How far a hidden dock slides off the screen.
pub(super) const TUCK_DISTANCE: f32 = 96.;

/// The body's outer corners, and the curve that joins it to the side.
const CORNER: f32 = 21.;
const FLARE: f32 = 34.;
/// The handle runs along the flare, this far from it.
const HANDLE_OFFSET: f32 = 10.;

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(super) struct P {
    pub x: f32,
    pub y: f32,
}

pub(super) const fn p(x: f32, y: f32) -> P {
    P { x, y }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(super) struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub(super) fn grow(self, by: f32) -> Self {
        Self {
            x: self.x - by,
            y: self.y - by,
            w: self.w + by * 2.,
            h: self.h + by * 2.,
        }
    }
}

fn lerp(from: f32, to: f32, t: f32) -> f32 {
    from + (to - from) * t
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

pub(super) fn list_height(seats: usize) -> f32 {
    seats as f32 * SEAT_PITCH
}

pub(super) fn view_height(seats: usize) -> f32 {
    list_height(seats).min(LONGEST_VIEW)
}

pub(super) fn max_scroll(seats: usize) -> f32 {
    list_height(seats) - view_height(seats)
}

pub(super) fn dock_height(seats: usize) -> f32 {
    DOCK_PAD * 2. + view_height(seats) + SEAT
}

/// The body's top and bottom; a drag stretches the end it leaves behind.
pub(super) fn dock_span(height: f32, stretch: f32) -> (f32, f32) {
    let top = (PANEL_HEIGHT - height) / 2.;
    (top - stretch.max(0.), top + height - stretch.min(0.))
}

pub(super) fn seat_y(index: usize, seats: usize) -> f32 {
    let (top, _) = dock_span(dock_height(seats), 0.);
    top + DOCK_PAD + list_height(index) + SEAT / 2.
}

pub(super) fn add_y(seats: usize) -> f32 {
    let (_, bottom) = dock_span(dock_height(seats), 0.);
    bottom - DOCK_PAD - SEAT / 2.
}

/// An arc around `center`, from one angle to another.
fn arc(out: &mut Vec<P>, center: P, radius: f32, from: f32, to: f32) {
    const STEPS: usize = 16;
    out.extend((0..=STEPS).map(|step| {
        let angle = lerp(from, to, step as f32 / STEPS as f32);
        p(
            center.x + radius * angle.cos(),
            center.y + radius * angle.sin(),
        )
    }));
}

/// The body: rounded on the inside, flared into the side of the screen.
pub(super) fn dock_outline(height: f32, stretch: f32) -> Vec<P> {
    let (top, bottom) = dock_span(height, stretch);
    let beyond = STAGE_WIDTH + MARGIN;
    let mut out = vec![p(beyond, top - FLARE)];
    arc(&mut out, p(SIDE - FLARE, top - FLARE), FLARE, 0., FRAC_PI_2);
    arc(
        &mut out,
        p(DOCK_LEFT + CORNER, top + CORNER),
        CORNER,
        -FRAC_PI_2,
        -2. * FRAC_PI_2,
    );
    arc(
        &mut out,
        p(DOCK_LEFT + CORNER, bottom - CORNER),
        CORNER,
        2. * FRAC_PI_2,
        FRAC_PI_2,
    );
    arc(
        &mut out,
        p(SIDE - FLARE, bottom + FLARE),
        FLARE,
        -FRAC_PI_2,
        0.,
    );
    out.push(p(beyond, bottom + FLARE));
    out
}

/// The line under the body that drags the dock along the side: it follows the
/// lower flare.
pub(super) fn handle_line(height: f32, stretch: f32) -> Vec<P> {
    let (_, bottom) = dock_span(height, stretch);
    let mut out = Vec::new();
    arc(
        &mut out,
        p(SIDE - FLARE, bottom + FLARE),
        FLARE - HANDLE_OFFSET,
        -FRAC_PI_2,
        0.,
    );
    out
}

/// The bridge from the panel to the body: wide at both ends, `size` thin in
/// the middle, and never past the body's straight part.
fn neck_outline(y: f32, size: f32, height: f32, stretch: f32) -> Vec<P> {
    const ENDS: f32 = 30.;
    const WAIST: f32 = 10.;
    const OVERLAP: f32 = 12.;
    const STEPS: usize = 12;
    if size <= 0. {
        return Vec::new();
    }
    let (top, bottom) = dock_span(height, stretch);
    let room = ENDS * size;
    let y = if bottom - top > room * 2. {
        y.clamp(top + room, bottom - room)
    } else {
        (top + bottom) / 2.
    };
    let from = DOCK_LEFT - PANEL_GAP;
    let half = |t: f32| {
        // 1 at both ends, 0 halfway.
        let away = (2. * t - 1.).abs();
        lerp(WAIST, ENDS, away * away * away) * size
    };
    let mut upper = vec![p(from - OVERLAP, y - room)];
    let mut lower = vec![p(from - OVERLAP, y + room)];
    for step in 0..=STEPS {
        let t = step as f32 / STEPS as f32;
        upper.push(p(from + PANEL_GAP * t, y - half(t)));
        lower.push(p(from + PANEL_GAP * t, y + half(t)));
    }
    upper.push(p(DOCK_LEFT + OVERLAP, y - room));
    lower.push(p(DOCK_LEFT + OVERLAP, y + room));
    upper.extend(lower.into_iter().rev());
    upper
}

fn rounded(rect: Rect, radius: f32) -> Vec<P> {
    let radius = radius.min(rect.w / 2.).min(rect.h / 2.).max(0.);
    let (left, right) = (rect.x + radius, rect.x + rect.w - radius);
    let (top, bottom) = (rect.y + radius, rect.y + rect.h - radius);
    let mut out = Vec::new();
    for (index, center) in [
        p(right, top),
        p(right, bottom),
        p(left, bottom),
        p(left, top),
    ]
    .into_iter()
    .enumerate()
    {
        let from = (index as f32 - 1.) * FRAC_PI_2;
        arc(&mut out, center, radius, from, from + FRAC_PI_2);
    }
    out
}

/// The spring values one frame is drawn from.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(super) struct Values {
    pub height: f32,
    pub stretch: f32,
    pub open: f32,
    /// 0 while opening, 1 while closing: the panel gathers back into its seat
    /// sooner than it grew out of it.
    pub closing: f32,
    /// The seat the panel comes out of.
    pub origin_y: f32,
    pub neck_y: f32,
    pub neck: f32,
    pub drop: P,
    pub drop_radius: f32,
}

/// Where the panel is in one frame.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(super) struct Panel {
    pub rect: Rect,
    pub radius: f32,
    neck: f32,
    /// The opacity of what the panel holds.
    pub reveal: f32,
}

/// The panel leaves its seat as a drop, crosses the gap and grows to fill the
/// stage.
pub(super) fn panel(v: &Values) -> Option<Panel> {
    let open = v.open.max(0.);
    if open <= 0.001 {
        return None;
    }
    let closing = v.closing.clamp(0., 1.);
    let crossing = smooth(open / 0.45);
    let grown = {
        let from = lerp(0.24, 0.42, closing);
        smooth((open - from) / (1. - from))
    };
    // Past the end the panel keeps some of the spring's overshoot.
    let over = (open - 1.).max(0.);
    let right = lerp(SEAT_CENTER_X + SEAT / 2., DOCK_LEFT - PANEL_GAP, crossing);
    let width = lerp(SEAT, PANEL_WIDTH, open.powf(lerp(1., 1.6, closing)));
    let extra = over * PANEL_HEIGHT * 0.35;
    let top = lerp(v.origin_y - SEAT / 2., 0., grown) - extra;
    let bottom = lerp(v.origin_y + SEAT / 2., PANEL_HEIGHT, grown) + extra;
    Some(Panel {
        rect: Rect {
            x: right - width,
            y: top,
            w: width,
            h: bottom - top,
        },
        radius: lerp(SEAT / 2., PANEL_RADIUS, grown),
        neck: smooth((open - lerp(0.3, 0.16, closing)) / 0.3),
        reveal: smooth((open - 0.84) / 0.15),
    })
}

/// The outlines of everything that melts together in one frame, or none while
/// the body stands alone and its own outline is all there is to draw.
pub(super) fn liquid(v: &Values) -> Vec<Vec<P>> {
    let panel = panel(v);
    if panel.is_none() && v.drop_radius <= 0. {
        return Vec::new();
    }
    let mut mass = Mass::new();
    mass.add(&dock_outline(v.height, v.stretch));
    if let Some(panel) = panel {
        mass.add(&neck_outline(
            v.neck_y,
            v.neck.min(panel.neck),
            v.height,
            v.stretch,
        ));
        mass.add(&rounded(panel.rect, panel.radius));
    }
    if v.drop_radius > 0. {
        let mut drop = Vec::new();
        arc(&mut drop, v.drop, v.drop_radius, 0., 4. * FRAC_PI_2);
        mass.add(&drop);
    }
    mass.blur();
    mass.outlines()
}

/// The grid step, and the blur's deviation in steps.
const STEP: f32 = 4.;
const BLUR: f32 = 9. / STEP;
const REACH: usize = 7;
/// A straight edge blurs to one half, so it stays where it was.
const LEVEL: f32 = 0.5;
const COLUMNS: usize = ((STAGE_WIDTH + MARGIN * 2.) / STEP) as usize + 2;
const ROWS: usize = ((PANEL_HEIGHT + MARGIN * 2.) / STEP) as usize + 2;

/// How much of each grid node's square the shapes cover.
struct Mass(Vec<f32>);

impl Mass {
    fn new() -> Self {
        Self(vec![0.; COLUMNS * ROWS])
    }

    /// Adds a closed outline, sampling each row at a few scan lines.
    fn add(&mut self, outline: &[P]) {
        const LINES: usize = 4;
        if outline.len() < 3 {
            return;
        }
        let mut covered = [0f32; COLUMNS];
        let mut crossings = Vec::new();
        for (row, nodes) in self.0.as_chunks_mut::<COLUMNS>().0.iter_mut().enumerate() {
            covered.fill(0.);
            for line in 0..LINES {
                let offset = (line as f32 + 0.5) / LINES as f32 - 0.5;
                let y = (row as f32 + offset) * STEP - MARGIN;
                crossings.clear();
                let closing = outline.iter().cycle().skip(1);
                for (a, b) in outline.iter().zip(closing) {
                    if (a.y <= y) != (b.y <= y) {
                        let x = lerp(a.x, b.x, (y - a.y) / (b.y - a.y));
                        crossings.push(((x + MARGIN) / STEP + 0.5).clamp(0., COLUMNS as f32));
                    }
                }
                crossings.sort_by(f32::total_cmp);
                for span in crossings.as_chunks::<2>().0 {
                    let last = (span[1].ceil() as usize).min(COLUMNS);
                    for (x, cell) in covered[..last]
                        .iter_mut()
                        .enumerate()
                        .skip(span[0] as usize)
                    {
                        let inside = span[1].min(x as f32 + 1.) - span[0].max(x as f32);
                        *cell += inside.max(0.) / LINES as f32;
                    }
                }
            }
            for (node, covered) in nodes.iter_mut().zip(covered) {
                *node = node.max(covered);
            }
        }
    }

    fn blur(&mut self) {
        let mut weights: Vec<f32> = (0..=REACH)
            .map(|away| (-0.5 * (away as f32 / BLUR).powi(2)).exp())
            .collect();
        let total = weights[0] + 2. * weights[1..].iter().sum::<f32>();
        weights.iter_mut().for_each(|weight| *weight /= total);
        // Along the rows, then along the columns.
        for (stride, length) in [(1, COLUMNS), (COLUMNS, ROWS)] {
            let source = self.0.clone();
            for (at, node) in self.0.iter_mut().enumerate() {
                let position = (at / stride) % length;
                let mut sum = source[at] * weights[0];
                for (away, weight) in weights.iter().enumerate().skip(1) {
                    if position >= away {
                        sum += source[at - away * stride] * weight;
                    }
                    if position + away < length {
                        sum += source[at + away * stride] * weight;
                    }
                }
                *node = sum;
            }
        }
        // An empty border closes every outline.
        for (at, node) in self.0.iter_mut().enumerate() {
            let (x, y) = (at % COLUMNS, at / COLUMNS);
            if x == 0 || y == 0 || x == COLUMNS - 1 || y == ROWS - 1 {
                *node = 0.;
            }
        }
    }

    /// Where the mass crosses [`LEVEL`] between two neighbouring nodes. Edges
    /// are numbered by their first node: even runs across, odd runs down.
    fn crossing(&self, edge: usize) -> P {
        let from = edge / 2;
        let to = from + if edge.is_multiple_of(2) { 1 } else { COLUMNS };
        let place = |node: usize| {
            p(
                (node % COLUMNS) as f32 * STEP - MARGIN,
                (node / COLUMNS) as f32 * STEP - MARGIN,
            )
        };
        let t = (LEVEL - self.0[from]) / (self.0[to] - self.0[from]);
        let (a, b) = (place(from), place(to));
        p(lerp(a.x, b.x, t), lerp(a.y, b.y, t))
    }

    /// Walks every boundary once, always with the mass on the same hand, and
    /// joins the steps into closed outlines.
    fn outlines(&self) -> Vec<Vec<P>> {
        let mut next = HashMap::new();
        for y in 0..ROWS - 1 {
            for x in 0..COLUMNS - 1 {
                let node = y * COLUMNS + x;
                // Clockwise from the top left: corners, and the edge after each.
                let corners = [node, node + 1, node + COLUMNS + 1, node + COLUMNS];
                let edges = [
                    node * 2,
                    (node + 1) * 2 + 1,
                    (node + COLUMNS) * 2,
                    node * 2 + 1,
                ];
                let full = corners.map(|corner| self.0[corner] > LEVEL);
                // The boundary enters a square where the mass begins and
                // leaves it where it ends, going clockwise.
                let begins: Vec<usize> =
                    (0..4).filter(|&i| !full[i] && full[(i + 1) % 4]).collect();
                let middle = corners.iter().map(|&corner| self.0[corner]).sum::<f32>() / 4.;
                for &begin in &begins {
                    let ends = |i: &usize| full[*i] && !full[(*i + 1) % 4];
                    // Two opposite full corners join through a full middle.
                    let end = if begins.len() == 2 && middle > LEVEL {
                        (0..4).map(|step| (begin + 4 - step) % 4).find(ends)
                    } else {
                        (0..4).map(|step| (begin + step) % 4).find(ends)
                    };
                    if let Some(end) = end {
                        next.insert(edges[end], edges[begin]);
                    }
                }
            }
        }
        let mut starts: Vec<usize> = next.keys().copied().collect();
        starts.sort_unstable();
        let mut outlines = Vec::new();
        for start in starts {
            let mut outline = Vec::new();
            let mut at = start;
            while let Some(to) = next.remove(&at) {
                outline.push(self.crossing(at));
                at = to;
            }
            if outline.len() > 2 {
                outlines.push(outline);
            }
        }
        outlines
    }
}

/// Centres for the shelf's cards: each as near what it wants as the others
/// allow, `gap` apart and inside the stage.
pub(super) fn spread(wants: &[f32], heights: &[f32], gap: f32) -> Vec<f32> {
    let mut order: Vec<usize> = (0..wants.len()).collect();
    order.sort_by(|&a, &b| wants[a].total_cmp(&wants[b]));
    // Where each card would sit in one stack starting at zero.
    let mut stacked = vec![0.; wants.len()];
    let mut length = 0.;
    for &card in &order {
        stacked[card] = length + heights[card] / 2.;
        length += heights[card] + gap;
    }
    // Neighbours that would overlap share the mean of their shifts.
    let mut groups: Vec<(f32, usize)> = Vec::new();
    for &card in &order {
        let mut group = (wants[card] - stacked[card], 1);
        while let Some(&(shift, count)) = groups.last()
            && shift > group.0
        {
            groups.pop();
            let total = count + group.1;
            group.0 = (shift * count as f32 + group.0 * group.1 as f32) / total as f32;
            group.1 = total;
        }
        groups.push(group);
    }
    let most = PANEL_HEIGHT - (length - gap);
    let shifts = groups
        .into_iter()
        .flat_map(|(shift, count)| std::iter::repeat_n(shift, count));
    let mut centers = vec![0.; wants.len()];
    for (card, shift) in order.into_iter().zip(shifts) {
        centers[card] = stacked[card] + shift.min(most).max(0.);
    }
    centers
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds(outline: &[P]) -> (f32, f32, f32, f32) {
        outline.iter().fold(
            (f32::MAX, f32::MAX, f32::MIN, f32::MIN),
            |(left, top, right, bottom), at| {
                (
                    left.min(at.x),
                    top.min(at.y),
                    right.max(at.x),
                    bottom.max(at.y),
                )
            },
        )
    }

    fn resting(seats: usize) -> Values {
        Values {
            height: dock_height(seats),
            origin_y: seat_y(0, seats),
            neck_y: seat_y(0, seats),
            ..Values::default()
        }
    }

    #[test]
    fn the_stage_keeps_the_dock_measures() {
        assert_eq!((DOCK_WIDTH, STAGE_WIDTH, DOCK_LEFT), (64., 462., 398.));
        assert_eq!(dock_height(3), 226.);
        assert_eq!(dock_height(0), 64.);
        assert_eq!(max_scroll(3), 0.);
        // More than eight seats and a half scroll.
        assert_eq!(dock_height(9), dock_height(20));
        assert!(max_scroll(10) > SEAT);
    }

    #[test]
    fn seats_and_the_add_button_stay_centred_on_the_screen() {
        for seats in [1, 3, 8] {
            assert!((seat_y(0, seats) + add_y(seats) - PANEL_HEIGHT).abs() < 0.01);
            assert_eq!(add_y(seats) - seat_y(seats - 1, seats), SEAT_PITCH);
        }
    }

    #[test]
    fn the_body_flares_into_the_side_of_the_screen() {
        let height = dock_height(3);
        let (left, top, right, bottom) = bounds(&dock_outline(height, 0.));
        let (from, to) = dock_span(height, 0.);
        assert!((left - DOCK_LEFT).abs() < 0.01 && right > STAGE_WIDTH);
        assert!((from - top - FLARE).abs() < 0.01 && (bottom - to - FLARE).abs() < 0.01);
    }

    #[test]
    fn a_drag_stretches_only_the_end_it_leaves_behind() {
        let height = dock_height(3);
        let (top, bottom) = dock_span(height, 0.);
        assert_eq!(dock_span(height, 10.), (top - 10., bottom));
        assert_eq!(dock_span(height, -10.), (top, bottom + 10.));
    }

    #[test]
    fn the_handle_follows_the_lower_flare_inside_the_screen() {
        let height = dock_height(3);
        let line = handle_line(height, 0.);
        let (left, top, right, bottom) = bounds(&line);
        assert!(top > dock_span(height, 0.).1 && bottom < PANEL_HEIGHT);
        assert!(left > DOCK_LEFT && right < SIDE);
    }

    #[test]
    fn the_panel_grows_out_of_its_seat_and_fills_the_stage() {
        let mut v = resting(3);
        assert_eq!(panel(&v), None);
        v.open = 0.02;
        let born = panel(&v).expect("a panel");
        assert!(born.rect.w < SEAT * 1.4 && born.rect.h < SEAT * 1.4);
        assert!((born.rect.y + born.rect.h / 2. - v.origin_y).abs() < 2.);
        assert_eq!(born.reveal, 0.);
        for closing in [0., 1.] {
            v.open = 1.;
            v.closing = closing;
            let full = panel(&v).expect("a panel");
            let stage = Rect {
                x: 0.,
                y: 0.,
                w: PANEL_WIDTH,
                h: PANEL_HEIGHT,
            };
            assert_eq!((full.rect, full.radius), (stage, PANEL_RADIUS));
            assert_eq!((full.reveal, full.neck), (1., 1.));
        }
    }

    #[test]
    fn the_panel_never_jumps_between_two_frames() {
        for closing in [0., 1.] {
            let mut v = resting(3);
            v.closing = closing;
            v.open = 0.01;
            let mut last = panel(&v).expect("a panel").rect;
            for step in 1..=110 {
                v.open = 0.01 + step as f32 / 100.;
                let next = panel(&v).expect("a panel").rect;
                for (a, b) in [(last.x, next.x), (last.y, next.y), (last.h, next.h)] {
                    assert!((a - b).abs() < 20., "{closing} at {}: {a} {b}", v.open);
                }
                last = next;
            }
        }
    }

    #[test]
    fn a_resting_dock_needs_no_liquid() {
        assert!(liquid(&resting(3)).is_empty());
    }

    #[test]
    fn an_open_panel_is_one_shape_with_the_body() {
        let mut v = resting(3);
        v.open = 1.;
        v.neck = 1.;
        let outlines = liquid(&v);
        assert_eq!(outlines.len(), 1, "panel, neck and body melt together");
        let (left, top, right, bottom) = bounds(&outlines[0]);
        assert!(left.abs() < 1. && top.abs() < 1. && right > SIDE);
        assert!((bottom - PANEL_HEIGHT).abs() < 1.);
        v.neck = 0.;
        assert_eq!(liquid(&v).len(), 2, "without the neck they are apart");
    }

    #[test]
    fn a_landing_drop_melts_into_the_body_and_a_far_one_stays_apart() {
        let mut v = resting(3);
        v.drop_radius = SEAT / 2.;
        v.drop = p(DOCK_LEFT - 110., v.origin_y);
        assert_eq!(liquid(&v).len(), 2);
        v.drop = p(DOCK_LEFT - 12., v.origin_y);
        assert_eq!(liquid(&v).len(), 1);
    }

    #[test]
    fn shelf_cards_never_overlap_and_stay_on_the_stage() {
        let heights = [28., 40., 40., 40.];
        for wants in [
            [200., 210., 210., 212.],
            [2., 4., 4., 4.],
            [558., 559., 560., 560.],
            [100., 400., 250., 90.],
        ] {
            let centers = spread(&wants, &heights, 8.);
            let mut cards: Vec<_> = centers.iter().zip(&heights).collect();
            cards.sort_by(|a, b| a.0.total_cmp(b.0));
            for pair in cards.windows(2) {
                let space = (pair[1].0 - pair[1].1 / 2.) - (pair[0].0 + pair[0].1 / 2.);
                assert!(space > 7.99, "{space}");
            }
            assert!(cards[0].0 - cards[0].1 / 2. >= 0.);
            assert!(cards[3].0 + cards[3].1 / 2. <= PANEL_HEIGHT + 0.01);
        }
        assert_eq!(spread(&[300.], &[40.], 8.), [300.]);
    }
}
