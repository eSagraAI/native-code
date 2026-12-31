//! The avatar of a Bot: a Botijo that lives on screen.
//!
//! [`native_code_core::botijo`] knows who it is, how it moves and what it
//! looks like as SVG. This module gives it a clock, a pointer to look at and
//! pixels. Drawings are rasterised on background threads, one at a time for
//! each avatar, and only when something moved far enough to be seen.
use gpui::{
    AnyElement, App, Bounds, Corners, DevicePixels, Element, ElementId, EntityId, Global,
    GlobalElementId, InspectorElementId, IntoElement, LayoutId, Pixels, RenderImage, Style,
    SvgRenderer, SvgSize, Window, point, px, size,
};
use native_code_core::botijo::{
    Badge, Finish, Gesture, Identity, Look, MARGIN, Puppet, Shot, State, attention_of, traits_of,
};
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

/// Side of the bitmaps handed to the operating system.
const STILL_SIDE: u32 = 192;
/// Avatars under this many pixels have no blurs and larger eyes.
const SMALL: f32 = 48.;
/// The drawing next to the avatar's box, with room to jump.
const SPAN: f32 = 1. + MARGIN as f32 / 50.;
/// Device pixels something has to move before it is drawn again.
const LEAST: f64 = 0.25;
/// A drawing that took this long is followed by a rest four times longer.
const REST: f64 = 4.;
/// Drawings under way at once, among all avatars.
const HANDS: usize = 4;
const CHEER: f64 = 2.6;
const DISMAY: f64 = 3.2;
/// How long a change keeps an avatar on the fast clock.
const SETTLING: f64 = 1.2;
const LONGEST: f64 = 0.1;
/// Stills kept before they are all drawn anew.
const SHELF: usize = 768;

/// What a Bot's status looks like `since` seconds after it began: a finished
/// or a failed turn is only acted out for a moment.
pub(crate) fn acting(status: &str, since: f64, mood: Option<State>) -> (State, Option<Badge>) {
    let rest = mood.unwrap_or(State::Idle);
    match status {
        "responding" | "streaming" => (State::Speaking, None),
        "waiting" | "needs-you" => (State::Waiting, Some(Badge::Question)),
        "blocked" => (State::Warning, Some(Badge::Warning)),
        "error" | "failed" if since < DISMAY => (State::Error, Some(Badge::Error)),
        "error" | "failed" => (rest, Some(Badge::Error)),
        "done" | "completed" if since < CHEER => (State::Success, None),
        "unread" | "new" => (rest, Some(Badge::Dot)),
        "idle" => (rest, None),
        other => (State::from_id(other).unwrap_or(rest), None),
    }
}

/// Who is on screen, and what for.
#[derive(Clone)]
pub(crate) struct Subject {
    identity: Identity,
    color: u32,
    status: String,
    still: bool,
}

impl Subject {
    pub(crate) fn new(mascot: &str, color: u32, status: &str, still: bool) -> Self {
        Self {
            identity: Identity::from_id(mascot).unwrap_or_else(|| Identity::from_name(mascot)),
            color: if color == 0 {
                traits_of(mascot).color
            } else {
                color
            },
            status: status.to_owned(),
            still,
        }
    }

    fn look(&self, since: f64, small: bool) -> Look {
        let (state, badge) = acting(&self.status, since, self.identity.mood);
        Look {
            traits: self.identity.traits(self.color),
            finish: self.identity.finish,
            state,
            badge,
            small,
            glass_ink: if self.identity.finish == Finish::Glass {
                u32::from(gpui::Rgba {
                    a: 0.,
                    ..crate::theme::content(1.).into()
                }) >> 8
            } else {
                0
            },
        }
    }
}

fn rasterise(renderer: &SvgRenderer, svg: &str, side: u32) -> Option<Arc<RenderImage>> {
    let side = DevicePixels(side as i32);
    let svg = renderer.parse_svg_without_images(svg.as_bytes()).ok()?;
    renderer
        .render_parsed(&svg, SvgSize::ExactSize(size(side, side)))
        .ok()
}

/// The resting avatar as a bitmap, without badges.
pub(crate) fn still_image(
    mascot: &str,
    color: u32,
    renderer: &SvgRenderer,
) -> Option<image::RgbaImage> {
    let look = Subject::new(mascot, color, "idle", true).look(f64::INFINITY, false);
    let picture = rasterise(renderer, &look.still().portrait(), STILL_SIDE)?;
    let mut bytes = picture.as_bytes(0)?.to_vec();
    for pixel in bytes.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    image::RgbaImage::from_raw(STILL_SIDE, STILL_SIDE, bytes)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct StillKey {
    identity: Identity,
    color: u32,
    state: State,
    badge: Option<Badge>,
    glass_ink: u32,
    small: bool,
    side: u32,
}

enum Still {
    /// Views to paint again once it is ready.
    Pending(Vec<EntityId>),
    Ready(Option<Arc<RenderImage>>),
}

/// What all avatars share.
#[derive(Default)]
struct Stage {
    stills: HashMap<StillKey, Still>,
    /// Drawings under way.
    busy: usize,
}
impl Global for Stage {}

thread_local! {
    /// Drawings of avatars that left the screen, still on the atlas.
    static RETIRED: RefCell<Vec<Arc<RenderImage>>> = const { RefCell::new(Vec::new()) };
}

fn still(
    subject: &Subject,
    look: &Look,
    side: u32,
    window: &Window,
    cx: &mut App,
) -> Option<Arc<RenderImage>> {
    let key = StillKey {
        identity: Identity {
            mood: None,
            ..subject.identity
        },
        color: subject.color,
        state: look.state,
        badge: look.badge,
        glass_ink: look.glass_ink,
        small: look.small,
        side,
    };
    let view = window.current_view();
    let renderer = cx.svg_renderer();
    let stage = cx.default_global::<Stage>();
    match stage.stills.get_mut(&key) {
        Some(Still::Ready(picture)) => return picture.clone(),
        Some(Still::Pending(views)) => {
            if !views.contains(&view) {
                views.push(view);
            }
            return None;
        }
        None => {}
    }
    if stage.stills.len() >= SHELF {
        let old = std::mem::take(&mut stage.stills);
        RETIRED.with_borrow_mut(|retired| {
            retired.extend(old.into_values().filter_map(|still| match still {
                Still::Ready(picture) => picture,
                Still::Pending(_) => None,
            }));
        });
    }
    let look = *look;
    // Tests have no frame loop to wait for a pending still: rasterise it in
    // the painting frame instead of waking a view mid-test with an extra one.
    #[cfg(test)]
    {
        let picture = rasterise(&renderer, &look.still().svg(), side);
        stage.stills.insert(key, Still::Ready(picture.clone()));
        picture
    }
    #[cfg(not(test))]
    {
        stage.stills.insert(key, Still::Pending(vec![view]));
        let drawing = cx
            .background_executor()
            .spawn(async move { rasterise(&renderer, &look.still().svg(), side) });
        cx.spawn(async move |cx| {
            let picture = drawing.await;
            cx.update(|cx| {
                let before = cx
                    .default_global::<Stage>()
                    .stills
                    .insert(key, Still::Ready(picture));
                if let Some(Still::Pending(views)) = before {
                    for view in views {
                        cx.notify_paint(view);
                    }
                }
            });
        })
        .detach();
        None
    }
}

/// Hands the finished drawings of a full shelf to `RETIRED`, leaving alone the
/// ones still being rasterised so their views are told when they are done.
fn shelve(stage: &mut Stage) {
    RETIRED.with_borrow_mut(|retired| {
        stage.stills.retain(|_, still| match still {
            Still::Ready(picture) => {
                retired.extend(picture.take());
                false
            }
            Still::Pending(_) => true,
        });
    });
}

/// Something to act out once, told apart from the last one by its number.
pub(crate) type Cue = (u64, Gesture);

/// One avatar on screen, between frames.
#[derive(Default)]
struct Life {
    puppet: Option<Puppet>,
    subject: Option<Subject>,
    /// When its status began, on the shared clock.
    began: f64,
    last: f64,
    cue: u64,
    hovered: bool,
    /// The last drawing of its own, and what it was drawn from.
    shown: Option<(Arc<RenderImage>, Shot, u32)>,
    /// Off the screen from the next frame on.
    replaced: Option<Arc<RenderImage>>,
    drawing: bool,
    ready_at: f64,
}

impl Drop for Life {
    fn drop(&mut self) {
        let shown = self.shown.take().map(|(picture, ..)| picture);
        RETIRED.with_borrow_mut(|retired| {
            retired.extend(shown.into_iter().chain(self.replaced.take()))
        });
    }
}

/// Keeps an avatar alive for whoever paints it by hand.
#[derive(Clone, Default)]
pub(crate) struct Handle(Rc<RefCell<Life>>);

impl Handle {
    pub(crate) fn paint(
        &self,
        bounds: Bounds<Pixels>,
        subject: &Subject,
        cue: Option<Cue>,
        window: &mut Window,
        cx: &mut App,
    ) {
        for picture in RETIRED.with_borrow_mut(std::mem::take) {
            cx.drop_image(picture, Some(window));
        }
        let side = bounds.size.width.min(bounds.size.height).as_f32();
        if side <= 0. || !side.is_finite() {
            return;
        }
        let scale = window.scale_factor();
        let pixels = (side * SPAN * scale).round().clamp(1., 2048.) as u32;
        let small = side < SMALL;
        let picture = if subject.still || cx.reduce_motion() {
            still(
                subject,
                &subject.look(f64::INFINITY, small),
                pixels,
                window,
                cx,
            )
        } else {
            self.live(bounds, side, pixels, subject, cue, window, cx)
        };
        let Some(picture) = picture else {
            return;
        };
        let snap = |at: f32| px((at * scale).round() / scale);
        let across = pixels as f32 / scale;
        let center = bounds.center();
        let place = Bounds::new(
            point(
                snap(center.x.as_f32() - across / 2.),
                snap(center.y.as_f32() - across / 2.),
            ),
            size(px(across), px(across)),
        );
        let _ = window.paint_image(place, place, Corners::default(), picture, 0, false);
        let replaced = self.0.borrow_mut().replaced.take();
        if let Some(replaced) = replaced {
            cx.drop_image(replaced, Some(window));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn live(
        &self,
        bounds: Bounds<Pixels>,
        side: f32,
        pixels: u32,
        subject: &Subject,
        cue: Option<Cue>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Arc<RenderImage>> {
        let small = side < SMALL;
        let now = crate::pulse::elapsed(cx).as_secs_f64();
        let mut life = self.0.borrow_mut();
        let life = &mut *life;
        let status = life.subject.as_ref().map(|subject| &subject.status);
        if status.is_some_and(|status| *status != subject.status) {
            if life.last == now && life.puppet.is_some() {
                // Two of the same Bot share this place, each up to its own.
                return still(subject, &subject.look(now, small), pixels, window, cx);
            }
            life.began = now;
        }
        if status.is_none() {
            // Whatever ended before it came on screen is old news.
            life.began = f64::NEG_INFINITY;
            life.last = now;
            life.cue = cue.map_or(0, |(number, _)| number);
        }
        let stopped = subject.status == "stopped" && life.began == now;
        life.subject = Some(subject.clone());
        let look = subject.look(now - life.began, small);
        if !window.is_window_active() {
            let shown = life.shown.as_ref().filter(|_| {
                life.puppet
                    .as_ref()
                    .is_some_and(|puppet| *puppet.look() == look)
            });
            return match shown {
                Some((picture, ..)) => Some(picture.clone()),
                None => still(subject, &look, pixels, window, cx),
            };
        }

        let pointer = window.is_window_hovered().then(|| window.mouse_position());
        let puppet = life.puppet.get_or_insert_with(|| Puppet::new(look));
        if *puppet.look() != look {
            life.began = life.began.max(now - SETTLING * 0.5);
        }
        puppet.direct(look);
        if stopped {
            puppet.play(Gesture::Sigh);
        }
        if let Some((number, gesture)) = cue
            && life.cue != number
        {
            life.cue = number;
            puppet.play(gesture);
        }
        let hovered = pointer.is_some_and(|pointer| bounds.contains(&pointer));
        if hovered && !life.hovered {
            puppet.play(Gesture::Hop);
        }
        life.hovered = hovered;
        puppet.hovered = hovered;
        let center = bounds.center();
        puppet.attention = pointer.and_then(|pointer| {
            let across = (pointer.x - center.x).as_f32();
            let down = (pointer.y - center.y).as_f32();
            let near = across.hypot(down) < (side * 4.).max(180.);
            near.then(|| attention_of(side.into(), across.into(), down.into()))?
        });
        puppet.advance((now - life.last).clamp(0., LONGEST));
        life.last = now;

        let calm = matches!(look.state, State::Idle | State::Sleeping | State::Offline)
            && !hovered
            && !puppet.is_performing()
            && now - life.began > SETTLING;
        let rate = if calm {
            crate::pulse::Rate::Half
        } else {
            crate::pulse::Rate::Smooth
        };
        crate::pulse::request(rate, window, cx);

        let shot = puppet.shot();
        let unit = f64::from(pixels) / (100. + MARGIN * 2.);
        let is_stale = life.shown.as_ref().is_none_or(|(_, before, side)| {
            *side != pixels || shot.drift_from(before) * unit > LEAST
        });
        let shown = life.shown.as_ref().map(|(picture, ..)| picture.clone());
        if is_stale && !life.drawing && now >= life.ready_at {
            self.draw(life, shot, pixels, window, cx);
        }
        // Until its own drawing is ready, it is the one that never moves.
        shown.or_else(|| still(subject, &look, pixels, window, cx))
    }

    fn draw(&self, life: &mut Life, shot: Shot, pixels: u32, window: &Window, cx: &mut App) {
        let stage = cx.default_global::<Stage>();
        if stage.busy >= HANDS {
            return;
        }
        stage.busy += 1;
        life.drawing = true;
        let renderer = cx.svg_renderer();
        let view = window.current_view();
        let me = Rc::downgrade(&self.0);
        let drawing = cx.background_executor().spawn(async move {
            let start = Instant::now();
            let picture = rasterise(&renderer, &shot.svg(), pixels);
            (picture, shot, start.elapsed())
        });
        cx.spawn(async move |cx| {
            let (picture, shot, cost): (_, _, Duration) = drawing.await;
            cx.update(|cx| {
                cx.default_global::<Stage>().busy -= 1;
                let now = crate::pulse::elapsed(cx).as_secs_f64();
                let Some(life) = me.upgrade() else {
                    return;
                };
                let mut life = life.borrow_mut();
                life.drawing = false;
                life.ready_at = now + cost.as_secs_f64() * REST;
                let Some(picture) = picture else {
                    return;
                };
                let is_first = life.shown.is_none();
                if let Some((before, ..)) = life.shown.replace((picture, shot, pixels))
                    && let Some(unseen) = life.replaced.replace(before)
                {
                    RETIRED.with_borrow_mut(|retired| retired.push(unseen));
                }
                drop(life);
                if is_first {
                    cx.notify_paint(view);
                }
            });
        })
        .detach();
    }
}

/// An avatar as an element.
pub(crate) struct Avatar {
    id: ElementId,
    subject: Subject,
    side: f32,
    cue: Option<Cue>,
}

impl Avatar {
    pub(crate) fn new(mascot: &str, color: u32, status: &str, side: f32, still: bool) -> Self {
        Self {
            id: ElementId::Name(format!("bot-avatar-{mascot}-{color}-{side}").into()),
            subject: Subject::new(mascot, color, status, still),
            side,
            cue: None,
        }
    }

    /// Stays the same avatar when its mascot changes, so it turns into the
    /// new one instead of being replaced by it.
    pub(crate) fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = id.into();
        self
    }

    pub(crate) fn cue(mut self, cue: Option<Cue>) -> Self {
        self.cue = cue;
        self
    }
}

impl IntoElement for Avatar {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for Avatar {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let style = Style {
            size: size(px(self.side).into(), px(self.side).into()),
            flex_shrink: 0.,
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }
    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let id = id.expect("an avatar has an id");
        let handle = window.with_element_state(id, |handle: Option<Handle>, _| {
            let handle = handle.unwrap_or_default();
            (handle.clone(), handle)
        });
        handle.paint(bounds, &self.subject, self.cue, window, cx);
    }
}

pub(crate) fn avatar(mascot: &str, color: u32, status: &str, side: f32, still: bool) -> AnyElement {
    Avatar::new(mascot, color, status, side, still).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Context, Render, TestAppContext, VisualTestContext, div, prelude::*};
    use native_code_core::botijo::CAST;

    #[test]
    fn every_status_acts_out_something_of_its_own() {
        let seen: std::collections::HashSet<_> = [
            "idle",
            "thinking",
            "working",
            "responding",
            "waiting",
            "blocked",
            "error",
            "done",
            "unread",
            "listening",
            "sleeping",
        ]
        .map(|status| acting(status, 0., None))
        .into();
        assert_eq!(seen.len(), 11);
    }

    #[test]
    fn a_finished_turn_is_celebrated_for_a_moment() {
        let mood = Some(State::Shy);
        assert_eq!(acting("done", 0., mood), (State::Success, None));
        assert_eq!(acting("done", CHEER, mood), (State::Shy, None));
        assert_eq!(
            acting("error", DISMAY, None),
            (State::Idle, Some(Badge::Error))
        );
        assert_eq!(acting("whatever", 0., mood), (State::Shy, None));
    }

    #[gpui::test]
    fn still_images_wear_the_colour_and_keep_the_background_clear(cx: &mut TestAppContext) {
        let renderer = cx.update(|cx| cx.svg_renderer());
        for mascot in ["flat:circle", "invader", "plush:nexo", "ghost~happy"] {
            let picture = still_image(mascot, 0x3366cc, &renderer).expect(mascot);
            assert_eq!(picture.dimensions(), (STILL_SIDE, STILL_SIDE), "{mascot}");
            assert_eq!(picture.get_pixel(0, 0)[3], 0, "{mascot} corner");
            let bluish = picture
                .pixels()
                .filter(|pixel| pixel[3] == 255 && pixel[2] > pixel[0])
                .count();
            assert!(bluish > 8_000, "{mascot}: {bluish}");
        }
    }

    #[gpui::test]
    fn every_look_can_be_rasterised(cx: &mut TestAppContext) {
        let renderer = cx.update(|cx| cx.svg_renderer());
        let mut seen = std::collections::HashSet::new();
        for (index, state) in State::ALL.into_iter().enumerate() {
            let finish = Finish::ALL[index % Finish::ALL.len()];
            let badge = Badge::ALL[index % Badge::ALL.len()];
            let look = Look {
                traits: CAST[index % CAST.len()].1.traits(0xef8c39),
                finish,
                state,
                badge: Some(badge),
                small: index % 2 == 0,
                glass_ink: 0,
            };
            let picture = rasterise(&renderer, &look.still().svg(), 53)
                .unwrap_or_else(|| panic!("{state:?} {finish:?}"));
            let bytes = picture.as_bytes(0).unwrap().to_vec();
            assert!(
                bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|pixel| pixel[3] > 0)
                    .count()
                    > 200
            );
            assert!(seen.insert(bytes), "{state:?} looks like another one");
        }
    }

    struct Portrait {
        status: &'static str,
        still: bool,
        cue: Option<Cue>,
    }
    impl Render for Portrait {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .child(Avatar::new("cat", 0x459cf7, self.status, 40., self.still).cue(self.cue))
        }
    }

    fn frames(cx: &mut VisualTestContext, count: usize) {
        for _ in 0..count {
            cx.executor().advance_clock(Duration::from_millis(34));
            cx.run_until_parked();
        }
    }

    #[gpui::test]
    fn a_still_avatar_is_drawn_once_and_shared(cx: &mut TestAppContext) {
        let (_, cx) = cx.add_window_view(|_, _| Portrait {
            status: "idle",
            still: true,
            cue: None,
        });
        frames(cx, 5);
        cx.update(|_, cx| {
            let stage = cx.global::<Stage>();
            assert_eq!(stage.stills.len(), 1);
            assert!(matches!(
                stage.stills.values().next(),
                Some(Still::Ready(Some(_)))
            ));
            assert_eq!(stage.busy, 0);
            assert!(!crate::pulse::running(cx));
        });
    }

    #[gpui::test]
    fn reduced_motion_never_moves(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let (view, cx) = cx.add_window_view(|_, _| Portrait {
            status: "working",
            still: false,
            cue: Some((1, Gesture::Flip)),
        });
        frames(cx, 5);
        view.update(cx, |view, cx| {
            view.status = "waiting";
            cx.notify();
        });
        frames(cx, 5);
        cx.update(|_, cx| {
            assert_eq!(cx.global::<Stage>().stills.len(), 2);
            assert!(!crate::pulse::running(cx));
        });
    }

    #[gpui::test]
    fn a_live_avatar_gives_its_old_drawings_back(cx: &mut TestAppContext) {
        let (view, cx) = cx.add_window_view(|window, _| {
            window.activate_window();
            Portrait {
                status: "working",
                still: false,
                cue: None,
            }
        });
        frames(cx, 30);
        cx.update(|_, cx| assert!(crate::pulse::running(cx)));
        view.update(cx, |view, cx| {
            view.still = true;
            cx.notify();
        });
        frames(cx, 10);
        cx.update(|_, cx| {
            assert_eq!(cx.global::<Stage>().busy, 0);
            assert!(!crate::pulse::running(cx));
        });
        RETIRED.with_borrow(|retired| assert!(retired.len() <= 2, "{}", retired.len()));
    }

    #[gpui::test]
    fn a_full_shelf_keeps_the_drawings_still_on_their_way(cx: &mut TestAppContext) {
        let renderer = cx.update(|cx| cx.svg_renderer());
        let look = Look {
            traits: CAST[0].1.traits(0xef8c39),
            finish: Finish::Gloss,
            state: State::Idle,
            badge: None,
            small: true,
            glass_ink: 0,
        };
        let picture = rasterise(&renderer, &look.still().svg(), 53).expect("still");
        let key = |side: u32| StillKey {
            identity: Identity {
                mood: None,
                ..CAST[0].1
            },
            color: 0xef8c39,
            state: State::Idle,
            badge: None,
            glass_ink: 0,
            small: true,
            side,
        };
        let mut stage = Stage::default();
        for side in 0..SHELF as u32 - 1 {
            stage
                .stills
                .insert(key(side), Still::Ready(Some(picture.clone())));
        }
        stage
            .stills
            .insert(key(u32::MAX), Still::Pending(Vec::new()));
        let before = RETIRED.with_borrow(|retired| retired.len());
        shelve(&mut stage);
        assert_eq!(stage.stills.len(), 1);
        assert!(matches!(
            stage.stills.values().next(),
            Some(Still::Pending(_))
        ));
        RETIRED.with_borrow_mut(|retired| {
            assert_eq!(retired.len(), before + SHELF - 1);
            retired.truncate(before);
        });
    }
}
