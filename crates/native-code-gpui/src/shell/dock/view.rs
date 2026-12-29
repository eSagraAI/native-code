//! The dock's window: its springs, what it reacts to, and how the seats, the
//! chat, the shelf and the strip are laid out around the body.
use super::{
    chat::{Chat, Pending, ring},
    menu::{Kind, Menu},
    motion::{
        Ease, LIQUID_CLOSE, LIQUID_OPEN, SCROLL, SNAPPY, SOFT, STRETCH_FOLLOW, Spring, Step, TUCK,
        WOBBLY, ease_back,
    },
    paint, seats,
    shape::{
        self, DOCK_LEFT, DOCK_PAD, DOCK_WIDTH, LIST_INSET, MARGIN, MAX_STRETCH, P, PANEL_HEIGHT,
        PANEL_WIDTH, Rect, SEAT, SEAT_CENTER_X, SEAT_PITCH, SIDE, TUCK_DISTANCE, Values, p,
    },
    tokens::tokens,
    window as native, *,
};
use gpui::{CursorStyle, KeyDownEvent, MouseMoveEvent, MouseUpEvent, ScrollWheelEvent, Task};
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

const HOVER: Duration = Duration::from_millis(160);
/// Idle time before the dock tucks itself away.
pub(super) const HIDE_AFTER: Duration = Duration::from_millis(900);
/// A new seat pops up this long after its drop sets off, in seconds.
const LANDING: f32 = 0.26;
/// The pointer moves this far before a press becomes a drag.
const DRAG_FROM: f32 = 4.;
/// Seats trail a stretched body by this share.
const LAG: f32 = 0.3;
/// The list fades and scrolls under a drag this close to its ends.
const LIST_EDGE: f32 = 24.;
/// Clicks land on the body this far past what is drawn.
const REACH: f32 = 6.;
const CARD_HEIGHT: f32 = 40.;
const MORE_HEIGHT: f32 = 28.;
const CARD_GAP: f32 = 8.;
const CARDS: usize = 3;
pub(super) const CARD_LIFE: Duration = Duration::from_secs(8);
const CARD_TICK: Duration = Duration::from_millis(250);
/// Seconds a card takes to land, and to leave.
const CARD_IN: f32 = 0.56;
const CARD_OUT: f32 = 0.16;

/// A seat on screen.
pub(super) struct Slot {
    pub seat: Seat,
    pub y: Spring,
    pub scale: Spring,
    grow: Ease,
    bump: Ease,
    /// Seconds until it pops up.
    wait: f32,
    pub leaving: bool,
    pub focus: FocusHandle,
}

/// A finished result on the shelf.
pub(super) struct Card {
    pub seat: Seat,
    pub label: String,
    y: Spring,
    age: Duration,
    entered: f32,
    left: Option<f32>,
}

pub(super) enum Drag {
    Seat {
        id: SeatId,
        from: f32,
        /// From the pointer to the seat's centre.
        grab: f32,
        pointer: f32,
        order: Vec<SeatId>,
        moved: bool,
    },
    Dock {
        pointer: i32,
        offset: f32,
        speed: f32,
        last: (Instant, i32),
    },
}

pub(crate) struct DockView {
    pub(super) owner: WeakEntity<Shell>,
    pub(super) snapshot: Snapshot,
    pub(super) asks_screen: bool,
    pub(super) slots: Vec<Slot>,
    pub(super) cards: Vec<Card>,
    pub(super) menu: Option<Menu>,
    pub(super) chat: Option<Chat>,
    pub(super) composer: Entity<input::Input>,
    pub(super) drafts: HashMap<SeatId, String>,
    pub(super) pending: HashMap<i64, Vec<Pending>>,
    pub(super) typing: bool,
    pub(super) drag: Option<Drag>,
    /// The press that just ended was a drag, so its click means nothing.
    dragged: bool,
    pub(super) hovered: bool,
    pub(super) tucked: bool,
    /// The dock took the keyboard, and what had it before.
    pub(super) engaged: bool,
    previous: Option<isize>,
    active: bool,

    height: Spring,
    stretch: Spring,
    pub(super) open: Spring,
    closing: Spring,
    origin_y: Spring,
    neck_y: Spring,
    neck: Spring,
    drop_x: Spring,
    drop_y: Spring,
    drop_radius: Spring,
    add_y: Spring,
    pub(super) tuck: Spring,
    pub(super) scroll: Spring,
    grip: Ease,
    add_grow: Ease,

    focus: FocusHandle,
    add_focus: FocusHandle,
    last_frame: Option<Instant>,
    card_bounds: Rc<RefCell<Vec<Bounds<Pixels>>>>,
    region: Option<native::Region>,
    placed: Option<([i32; 4], f32)>,
    hide: Option<Task<()>>,
    shelf: Option<Task<()>>,
    clock: Option<Task<()>>,
    primed: bool,
    _watch: Vec<Subscription>,
}

impl DockView {
    pub(crate) fn new(
        owner: WeakEntity<Shell>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let composer = cx.new(|cx| {
            let mut input = input::Input::session_composer(cx);
            input.set_font_size(14.);
            input.set_line_height(20.);
            input.set_min_height(20.);
            input.set_max_height(120.);
            input
        });
        let mut watch = vec![
            cx.subscribe(&composer, |this, _, _: &input::Submitted, cx| {
                this.submit(cx);
            }),
            cx.subscribe(&composer, |_, _, _: &input::Changed, cx| cx.notify()),
            cx.observe_window_activation(window, |this, window, cx| {
                this.activated(window, cx);
            }),
        ];
        if let Some(shell) = owner.upgrade() {
            watch.push(cx.observe(&shell, |this, _, cx| this.refresh(cx)));
        }
        let mut view = Self {
            owner,
            snapshot: Snapshot::default(),
            asks_screen: false,
            slots: Vec::new(),
            cards: Vec::new(),
            menu: None,
            chat: None,
            composer,
            drafts: HashMap::new(),
            pending: HashMap::new(),
            typing: false,
            drag: None,
            dragged: false,
            hovered: false,
            tucked: false,
            engaged: false,
            previous: None,
            active: false,
            height: Spring::new(shape::dock_height(0), WOBBLY),
            stretch: Spring::new(0., STRETCH_FOLLOW),
            open: Spring::new(0., LIQUID_OPEN),
            closing: Spring::new(0., SOFT),
            origin_y: Spring::new(PANEL_HEIGHT / 2., SNAPPY),
            neck_y: Spring::new(PANEL_HEIGHT / 2., WOBBLY),
            neck: Spring::new(0., SNAPPY),
            drop_x: Spring::new(SEAT_CENTER_X, SOFT),
            drop_y: Spring::new(PANEL_HEIGHT / 2., SOFT),
            drop_radius: Spring::new(0., SNAPPY),
            add_y: Spring::new(shape::add_y(0), WOBBLY),
            tuck: Spring::new(0., TUCK),
            scroll: Spring::new(0., SCROLL),
            grip: Ease::rest(0.),
            add_grow: Ease::rest(1.),
            focus: cx.focus_handle(),
            add_focus: cx.focus_handle().tab_stop(true),
            last_frame: None,
            card_bounds: Rc::default(),
            region: None,
            placed: None,
            hide: None,
            shelf: None,
            clock: None,
            primed: false,
            _watch: watch,
        };
        view.refresh(cx);
        view
    }

    /// Reads the Shell again and settles what changed.
    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(shell) = self.owner.upgrade() else {
            return;
        };
        let open = self.chat_seat().cloned();
        let (snapshot, asks_screen) = {
            let shell = shell.read(cx);
            (
                shell.dock_snapshot(open.as_ref(), cx),
                shell.workspace.preferences.ask_screen,
            )
        };
        self.asks_screen = asks_screen;
        let finished = self.finished(&snapshot.seats);
        let seats = snapshot.seats.clone();
        self.snapshot = snapshot;
        self.reconcile(seats, cx);
        for seat in finished {
            self.shelve(seat, cx);
        }
        self.cards.retain(|card| {
            self.slots
                .iter()
                .any(|slot| slot.seat.id == card.seat.id && !slot.leaving)
        });
        self.refresh_chat(cx);
        self.stir(cx);
    }

    // Seats

    pub(super) fn seat(&self, id: &SeatId) -> Option<&Seat> {
        self.slots
            .iter()
            .map(|slot| &slot.seat)
            .find(|seat| seat.id == *id)
    }

    /// The Bots kept in the dock, in order.
    pub(super) fn kept(&self) -> Vec<String> {
        self.snapshot
            .seats
            .iter()
            .filter(|seat| seat.fixed)
            .filter_map(|seat| match &seat.id {
                SeatId::Bot(id) => Some(id.clone()),
                SeatId::Thread(_) => None,
            })
            .collect()
    }

    fn live(&self) -> usize {
        self.slots.iter().filter(|slot| !slot.leaving).count()
    }

    /// Puts `next` in the dock. One seat coming or going travels as a drop;
    /// anything bigger settles where it belongs.
    fn reconcile(&mut self, next: Vec<Seat>, cx: &mut Context<Self>) {
        let still = cx.reduce_motion() || !self.primed;
        let known: Vec<_> = self
            .slots
            .iter()
            .filter(|slot| !slot.leaving)
            .map(|slot| slot.seat.id.clone())
            .collect();
        let added = next.iter().filter(|seat| !known.contains(&seat.id)).count();
        let gone: Vec<_> = known
            .iter()
            .filter(|id| !next.iter().any(|seat| seat.id == **id))
            .cloned()
            .collect();
        let travels = !still && added + gone.len() == 1;
        if self.drag.is_some() && added + gone.len() > 0 {
            self.cancel_drag(cx);
        }

        for slot in &mut self.slots {
            if gone.contains(&slot.seat.id) {
                slot.leaving = true;
                slot.scale.to(0., still);
                if travels {
                    self.drop_x.jump(SEAT_CENTER_X);
                    self.drop_y.jump(slot.y.value - self.scroll.value);
                    self.drop_radius.jump(SEAT / 2.);
                    self.drop_x.to(DOCK_LEFT - 110., false);
                    self.drop_radius.to(0., false);
                }
            }
        }
        if still {
            self.slots.retain(|slot| !slot.leaving);
        }

        let count = next.len();
        let mut slots: Vec<Slot> = Vec::with_capacity(count);
        for (index, seat) in next.into_iter().enumerate() {
            let y = shape::seat_y(index, count);
            let old = self
                .slots
                .iter()
                .position(|slot| slot.seat.id == seat.id)
                .map(|at| self.slots.remove(at));
            slots.push(match old {
                Some(mut slot) => {
                    if slot.seat.mood != seat.mood && seat.mood != Mood::Idle {
                        slot.bump = Ease::rest(1.25);
                        slot.bump.go(1., Duration::from_millis(360), still);
                    }
                    if slot.leaving {
                        slot.leaving = false;
                        slot.scale.to(1., still);
                    }
                    slot.seat = seat;
                    slot
                }
                None => {
                    if travels {
                        self.drop_x.jump(DOCK_LEFT - 120.);
                        self.drop_y.jump(self.add_y.value);
                        self.drop_radius.jump(0.);
                        self.drop_x.to(SEAT_CENTER_X, false);
                        self.drop_y.to(y, false);
                        self.drop_radius.to(SEAT / 2., false);
                    }
                    Slot {
                        seat,
                        y: Spring::new(y, WOBBLY),
                        scale: Spring::new(if still { 1. } else { 0. }, WOBBLY),
                        grow: Ease::rest(1.),
                        bump: Ease::rest(1.),
                        wait: if travels { LANDING } else { 0.01 },
                        leaving: false,
                        focus: cx.focus_handle().tab_stop(true),
                    }
                }
            });
        }
        // What is on its way out keeps shrinking where it stood.
        slots.append(&mut self.slots);
        self.slots = slots;
        self.layout(still);
        self.primed = true;
    }

    /// Sends every seat, the add button and the body to their places.
    fn layout(&mut self, still: bool) {
        let count = self.live();
        let held = match &self.drag {
            Some(Drag::Seat {
                id, moved: true, ..
            }) => Some(id.clone()),
            _ => None,
        };
        let staying = self.slots.iter_mut().filter(|slot| !slot.leaving);
        for (index, slot) in staying.enumerate() {
            if Some(&slot.seat.id) != held.as_ref() {
                slot.y.to(shape::seat_y(index, count), still);
            }
        }
        self.add_y.to(shape::add_y(count), still);
        self.height.to(shape::dock_height(count), still);
        let most = shape::max_scroll(count);
        if self.scroll.target > most {
            self.scroll.to(most, still);
        }
        if let Some(y) = self.open_y() {
            self.neck_y.to(y, still);
        }
    }

    /// Where the open chat's seat will rest on the stage.
    fn open_y(&self) -> Option<f32> {
        let id = self.chat_seat()?;
        let slot = self.slots.iter().find(|slot| slot.seat.id == *id)?;
        Some(slot.y.target - self.scroll.target)
    }

    fn scroll_to(&mut self, id: &SeatId, still: bool) {
        let count = self.live();
        let Some(slot) = self.slots.iter().find(|slot| slot.seat.id == *id) else {
            return;
        };
        let top = slot.y.target - shape::seat_y(0, count);
        let room = shape::view_height(count) - SEAT_PITCH;
        let to = self.scroll.target.clamp((top - room).max(0.), top.max(0.));
        self.scroll
            .to(to.min(shape::max_scroll(count)).max(0.), still);
    }

    // The chat

    /// The seat whose chat is open; none while the panel is closing.
    pub(super) fn chat_seat(&self) -> Option<&SeatId> {
        self.chat
            .as_ref()
            .filter(|_| self.open.target > 0.)
            .map(|chat| &chat.seat)
    }

    pub(super) fn toggle_chat(&mut self, id: SeatId, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat_seat() == Some(&id) {
            self.close_chat(window, cx);
        } else {
            self.open_chat(id, window, cx);
        }
    }

    pub(super) fn open_chat(&mut self, id: SeatId, window: &mut Window, cx: &mut Context<Self>) {
        let still = cx.reduce_motion();
        let pinned = self.chat.as_ref().is_some_and(|chat| chat.pinned);
        self.keep_draft(cx);
        self.menu = None;
        self.cards.retain(|card| card.seat.id != id);
        self.engage(window, cx);
        let was_open = self.chat_seat().is_some();
        self.chat = Some(Chat::new(id.clone()));
        if let Some(chat) = &mut self.chat {
            chat.pinned = was_open && pinned;
        }
        let draft = self.drafts.get(&id).cloned().unwrap_or_default();
        let name = self
            .seat(&id)
            .map(|seat| seat.name.clone())
            .unwrap_or_default();
        self.composer.update(cx, |input, cx| {
            input.set_text(draft, cx);
            input.set_placeholder(format!("Message {name}"), cx);
        });
        self.scroll_to(&id, still);
        if !was_open {
            if self.open.value < 0.02 {
                self.closing.jump(0.);
            } else {
                self.closing.to(0., still);
            }
            self.open.drive(1., LIQUID_OPEN, still);
        }
        if let Some(y) = self.open_y() {
            if was_open {
                self.neck_y.to(y, still);
            } else {
                self.neck_y.jump(y);
                self.origin_y.jump(y);
            }
        }
        self.neck.to(1., still);
        self.refresh(cx);
        self.focus_composer(window, cx);
    }

    pub(super) fn close_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.chat_seat().cloned() else {
            return;
        };
        self.fold_chat(cx);
        self.menu = None;
        if let Some(slot) = self.slots.iter().find(|slot| slot.seat.id == id) {
            window.focus(&slot.focus, cx);
        }
        self.release(window, cx);
        self.refresh(cx);
    }

    /// Closes the chat because its conversation opens somewhere else, which
    /// takes the keyboard with it.
    pub(super) fn leave_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.previous = None;
        self.close_chat(window, cx);
    }

    /// Sends the panel back into its seat.
    fn fold_chat(&mut self, cx: &mut Context<Self>) {
        let still = cx.reduce_motion();
        self.keep_draft(cx);
        if let Some(y) = self.open_y() {
            self.origin_y.jump(y);
        }
        if self.open.value > 0.98 {
            self.closing.jump(1.);
        } else {
            self.closing.to(1., still);
        }
        self.open.drive(0., LIQUID_CLOSE, still);
    }

    fn keep_draft(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.chat_seat().cloned() else {
            return;
        };
        let text = self.composer.read(cx).content.to_string();
        if text.trim().is_empty() {
            self.drafts.remove(&id);
        } else {
            self.drafts.insert(id, text);
        }
    }

    pub(super) fn focus_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.composer.read(cx).focus_handle(cx), cx);
    }

    // The keyboard

    /// Takes the keyboard, remembering which window had it. The dock never
    /// does this on its own: only to type in a chat or walk a menu.
    pub(super) fn engage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.engaged = true;
        if window.is_window_active() {
            return;
        }
        if !cx.is_test() {
            self.previous = crate::ask_screen::previous_foreground();
        }
        crate::platform::focus_popup(window);
    }

    /// Gives the keyboard back once neither a chat nor a menu needs it.
    pub(super) fn release(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat_seat().is_some() || self.menu.is_some() || !self.engaged {
            return;
        }
        self.engaged = false;
        if let Some(previous) = self.previous.take()
            && window.is_window_active()
        {
            cx.spawn(async move |_, _| {
                crate::ask_screen::restore_previous_foreground(previous);
            })
            .detach();
        }
    }

    /// Another window took the keyboard: what was open closes, unless the
    /// chat is pinned.
    fn activated(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = window.is_window_active();
        let lost = self.active && !active;
        self.active = active;
        if !lost {
            return;
        }
        self.previous = None;
        self.menu = None;
        self.engaged = false;
        if self.chat.as_ref().is_some_and(|chat| !chat.pinned) {
            self.close_chat(window, cx);
        }
        self.stir(cx);
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let key = stroke.key.as_str();
        if self.menu.is_some() {
            let searching = self.menu.as_ref().is_some_and(|menu| menu.search.is_some());
            match key {
                "escape" => self.close_menu(window, cx),
                "up" => self.light(false, cx),
                "down" => self.light(true, cx),
                "tab" => self.light(!stroke.modifiers.shift, cx),
                "enter" => self.choose_lit(window, cx),
                "space" if !searching => self.choose_lit(window, cx),
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        if key == "escape" {
            if self.drag.is_some() {
                self.cancel_drag(cx);
            } else if self.chat_seat().is_some() && !self.composer.read(cx).is_composing() {
                self.close_chat(window, cx);
            } else {
                return;
            }
            cx.stop_propagation();
            return;
        }
        if key == "tab" {
            if stroke.modifiers.shift {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let on_add = self.add_focus.is_focused(window);
        let at = self
            .slots
            .iter()
            .position(|slot| slot.focus.is_focused(window));
        if at.is_none() && !on_add {
            return;
        }
        let last = self.live();
        let from = at.unwrap_or(last);
        match key {
            "up" | "down" if stroke.modifiers.alt => {
                if let Some(at) = at {
                    self.shift_seat(at, key == "down", cx);
                }
            }
            "up" | "down" => {
                let to = if key == "down" {
                    (from + 1) % (last + 1)
                } else {
                    (from + last) % (last + 1)
                };
                let still = cx.reduce_motion();
                match self.slots.get(to).filter(|_| to < last) {
                    Some(slot) => {
                        let id = slot.seat.id.clone();
                        window.focus(&slot.focus.clone(), cx);
                        self.scroll_to(&id, still);
                    }
                    None => window.focus(&self.add_focus.clone(), cx),
                }
            }
            "menu" => self.context_menu(at, window, cx),
            "f10" if stroke.modifiers.shift => self.context_menu(at, window, cx),
            _ => return,
        }
        cx.stop_propagation();
        self.stir(cx);
    }

    fn context_menu(&mut self, at: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        match at.map(|at| (&self.slots[at].seat.id, self.slots[at].y.value)) {
            Some((id, y)) => {
                let at = p(SEAT_CENTER_X, y - self.scroll.value);
                self.open_menu(Kind::Seat(id.clone()), at, window, cx);
            }
            None => self.open_menu(Kind::Dock, p(SEAT_CENTER_X, self.add_y.value), window, cx),
        }
    }

    // Dragging

    /// Moves a kept Bot one place, from the keyboard.
    fn shift_seat(&mut self, at: usize, down: bool, cx: &mut Context<Self>) {
        let kept = self.slots.iter().filter(|slot| slot.seat.fixed).count();
        let to = if down { at + 1 } else { at.wrapping_sub(1) };
        if at >= kept || to >= kept {
            return;
        }
        self.slots.swap(at, to);
        self.layout(cx.reduce_motion());
        self.save_order(cx);
    }

    fn save_order(&mut self, cx: &mut Context<Self>) {
        let Some(shell) = self.owner.upgrade() else {
            return;
        };
        let kept: Vec<_> = self
            .slots
            .iter()
            .filter(|slot| slot.seat.fixed && !slot.leaving)
            .filter_map(|slot| match &slot.seat.id {
                SeatId::Bot(id) => Some(id.clone()),
                SeatId::Thread(_) => None,
            })
            .collect();
        shell.update(cx, |shell, cx| shell.dock_keep(kept, cx));
    }

    fn grab_seat(&mut self, id: SeatId, y: f32, cx: &mut Context<Self>) {
        self.dragged = false;
        let Some(slot) = self.slots.iter().find(|slot| slot.seat.id == id) else {
            return;
        };
        if !slot.seat.fixed {
            return;
        }
        self.drag = Some(Drag::Seat {
            grab: slot.y.value - self.scroll.value - y,
            id,
            from: y,
            pointer: y,
            order: self
                .slots
                .iter()
                .filter(|slot| !slot.leaving)
                .map(|slot| slot.seat.id.clone())
                .collect(),
            moved: false,
        });
        cx.notify();
    }

    fn grab_dock(&mut self, cx: &mut Context<Self>) {
        self.dragged = false;
        if let Some(pointer) = native::pointer_y() {
            self.drag = Some(Drag::Dock {
                pointer,
                offset: self.snapshot.offset,
                speed: 0.,
                last: (Instant::now(), pointer),
            });
            self.grip
                .go(2., Duration::from_millis(120), cx.reduce_motion());
            self.stir(cx);
        }
    }

    /// The pointer moved with the button down, at `y` on the stage.
    pub(super) fn dragging(&mut self, y: f32, window: &mut Window, cx: &mut Context<Self>) {
        match &mut self.drag {
            Some(Drag::Seat {
                from,
                pointer,
                moved,
                ..
            }) => {
                *pointer = y;
                if !*moved {
                    if (y - *from).abs() < DRAG_FROM {
                        return;
                    }
                    *moved = true;
                    self.dragged = true;
                    if self.chat_seat().is_some() {
                        self.close_chat(window, cx);
                    }
                }
                self.carry(cx);
            }
            Some(Drag::Dock {
                pointer,
                offset,
                speed,
                last,
            }) => {
                let (Some(now_y), Some([_, top, _, bottom])) =
                    (native::pointer_y(), native::work_area())
                else {
                    return;
                };
                let scale = window.scale_factor();
                let travel = bottom - top - (native::HEIGHT * scale).round() as i32;
                let start = native::top_at(*offset, top, travel);
                let to = native::offset_at(start + now_y - *pointer, top, travel);
                let now = Instant::now();
                let passed = now.duration_since(last.0).as_secs_f32().max(0.001) * 1_000.;
                let moved = if to == self.snapshot.offset {
                    0.
                } else {
                    (now_y - last.1) as f32 / scale
                };
                *speed = (*speed + moved / passed) / 2.;
                *last = (now, now_y);
                let pull = (*speed * 9.).clamp(-MAX_STRETCH, MAX_STRETCH);
                let config = if pull.abs() < 1. {
                    WOBBLY
                } else {
                    STRETCH_FOLLOW
                };
                if !cx.reduce_motion() {
                    self.stretch.drive(pull, config, false);
                }
                self.snapshot.offset = to;
                self.place(window, cx);
                cx.notify();
            }
            None => {}
        }
    }

    /// Keeps the held seat under the pointer and makes room for it.
    fn carry(&mut self, cx: &mut Context<Self>) {
        let still = cx.reduce_motion();
        let Some(Drag::Seat {
            id,
            grab,
            pointer,
            moved: true,
            ..
        }) = &self.drag
        else {
            return;
        };
        let count = self.live();
        let kept = self
            .slots
            .iter()
            .filter(|slot| slot.seat.fixed && !slot.leaving)
            .count();
        let first = shape::seat_y(0, count);
        let y = (pointer + grab + self.scroll.value)
            .clamp(first, first + shape::list_height(kept.max(1) - 1));
        let Some(from) = self.slots.iter().position(|slot| slot.seat.id == *id) else {
            return;
        };
        self.slots[from].y.jump(y);
        let to = (((y - first) / SEAT_PITCH).round() as usize).min(kept.saturating_sub(1));
        if to != from {
            let slot = self.slots.remove(from);
            self.slots.insert(to, slot);
        }
        self.layout(still);
        cx.notify();
    }

    pub(super) fn end_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let still = cx.reduce_motion();
        match self.drag.take() {
            Some(Drag::Seat { moved: true, .. }) => {
                self.layout(still);
                self.save_order(cx);
            }
            Some(Drag::Dock { offset, .. }) => {
                self.stretch.drive(0., WOBBLY, still);
                self.grip.go(0., Duration::from_millis(120), still);
                let to = self.snapshot.offset;
                if to != offset
                    && let Some(shell) = self.owner.upgrade()
                {
                    shell.update(cx, |shell, cx| shell.dock_move(to, cx));
                }
                self.place(window, cx);
            }
            _ => {}
        }
        self.stir(cx);
    }

    fn cancel_drag(&mut self, cx: &mut Context<Self>) {
        let still = cx.reduce_motion();
        match self.drag.take() {
            Some(Drag::Seat { order, .. }) => {
                self.slots.sort_by_key(|slot| {
                    order
                        .iter()
                        .position(|id| *id == slot.seat.id)
                        .unwrap_or(order.len())
                });
                self.layout(still);
            }
            Some(Drag::Dock { offset, .. }) => {
                self.snapshot.offset = offset;
                self.placed = None;
                self.stretch.drive(0., WOBBLY, still);
                self.grip.go(0., Duration::from_millis(120), still);
            }
            None => {}
        }
        self.stir(cx);
    }

    /// Moves the dock along the side from the keyboard.
    fn nudge(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let to = (self.snapshot.offset + if down { 0.05 } else { -0.05 }).clamp(0., 1.);
        self.snapshot.offset = to;
        self.place(window, cx);
        if let Some(shell) = self.owner.upgrade() {
            shell.update(cx, |shell, cx| shell.dock_move(to, cx));
        }
    }

    // The shelf

    /// Seats whose turn just ended with something to read.
    fn finished(&self, next: &[Seat]) -> Vec<Seat> {
        next.iter()
            .filter(|seat| {
                seat.mood.finished()
                    && Some(&seat.id) != self.chat_seat()
                    && self
                        .seat(&seat.id)
                        .is_some_and(|old| matches!(old.mood, Mood::Working | Mood::Waiting))
            })
            .cloned()
            .collect()
    }

    fn shelve(&mut self, seat: Seat, cx: &mut Context<Self>) {
        let label = self
            .owner
            .upgrade()
            .and_then(|shell| shell.read(cx).dock_preview(&seat.id, cx))
            .unwrap_or_else(|| seat.name.clone());
        self.cards.retain(|card| card.seat.id != seat.id);
        self.cards.push(Card {
            y: Spring::new(PANEL_HEIGHT / 2., WOBBLY),
            seat,
            label,
            age: Duration::ZERO,
            entered: if cx.reduce_motion() { CARD_IN } else { 0. },
            left: None,
        });
        if self.shelf.is_none() {
            self.shelf = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(CARD_TICK).await;
                    match this.update(cx, |this, cx| this.age_shelf(CARD_TICK, cx)) {
                        Ok(true) => {}
                        _ => break,
                    }
                }
            }));
        }
    }

    /// Cards leave after a while, but not while someone looks at them.
    pub(super) fn age_shelf(&mut self, passed: Duration, cx: &mut Context<Self>) -> bool {
        if !self.hovered && self.chat_seat().is_none() {
            let still = cx.reduce_motion();
            for card in &mut self.cards {
                card.age += passed;
                if card.age >= CARD_LIFE && card.left.is_none() {
                    card.left = Some(0.);
                }
            }
            if still {
                self.cards.retain(|card| card.left.is_none());
            }
            self.stir(cx);
        }
        if self.cards.is_empty() {
            self.shelf = None;
            return false;
        }
        true
    }

    fn shelf_shown(&self) -> bool {
        !self.cards.is_empty() && self.chat_seat().is_none() && self.open.value < 0.02
    }

    // Hiding

    fn in_use(&self) -> bool {
        !self.snapshot.autohide
            || self.hovered
            || self.engaged
            || self.chat_seat().is_some()
            || self.menu.is_some()
            || self.drag.is_some()
            || !self.cards.is_empty()
    }

    /// Something changed: come out if the dock is in use, or start the wait to
    /// tuck it away.
    pub(super) fn stir(&mut self, cx: &mut Context<Self>) {
        if self.in_use() {
            self.hide = None;
            self.set_tucked(false, cx);
        } else if !self.tucked && self.hide.is_none() {
            self.hide = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(HIDE_AFTER).await;
                let _ = this.update(cx, |this, cx| {
                    this.hide = None;
                    if !this.in_use() {
                        this.set_tucked(true, cx);
                    }
                });
            }));
        }
        self.tick(cx);
        cx.notify();
    }

    fn set_tucked(&mut self, tucked: bool, cx: &mut Context<Self>) {
        if self.tucked != tucked {
            self.tucked = tucked;
            let to = if tucked { TUCK_DISTANCE } else { 0. };
            self.tuck.to(to, cx.reduce_motion());
            cx.notify();
        }
    }

    /// Keeps the elapsed time in a thread's chat moving.
    fn tick(&mut self, cx: &mut Context<Self>) {
        let runs = self
            .chat_seat()
            .and_then(|id| self.seat(id))
            .is_some_and(|seat| seat.started_at.is_some());
        if !runs {
            self.clock = None;
        } else if self.clock.is_none() {
            self.clock = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            }));
        }
    }

    // Frames

    /// Moves everything `dt` forward. Returns whether another frame is needed.
    pub(super) fn advance(&mut self, dt: Duration, cx: &mut Context<Self>) -> bool {
        let still = cx.reduce_motion();
        let seconds = dt.as_secs_f32();
        let mut moving = false;
        for spring in [
            &mut self.height,
            &mut self.stretch,
            &mut self.closing,
            &mut self.origin_y,
            &mut self.neck_y,
            &mut self.neck,
            &mut self.drop_y,
            &mut self.drop_radius,
            &mut self.add_y,
            &mut self.tuck,
            &mut self.scroll,
        ] {
            moving |= spring.step(dt) == Step::Moving;
        }
        match self.drop_x.step(dt) {
            Step::Moving => moving = true,
            Step::Rested => self.drop_radius.jump(0.),
            Step::Still => {}
        }
        match self.open.step(dt) {
            Step::Moving => moving = true,
            Step::Rested if self.open.target == 0. => {
                self.neck.jump(0.);
                self.chat = None;
                moving = true;
            }
            _ => {}
        }
        for slot in &mut self.slots {
            moving |= slot.y.step(dt) == Step::Moving;
            moving |= slot.grow.step(dt);
            moving |= slot.bump.step(dt);
            if slot.wait > 0. {
                slot.wait -= seconds;
                moving = true;
                if slot.wait <= 0. && !slot.leaving {
                    slot.scale.to(1., still);
                }
            }
            moving |= slot.scale.step(dt) == Step::Moving;
        }
        self.slots
            .retain(|slot| !slot.leaving || slot.scale.value > 0.02);
        moving |= self.grip.step(dt);
        moving |= self.add_grow.step(dt);
        if let Some(menu) = &mut self.menu {
            moving |= menu.opened.step(dt);
        }
        moving |= self.advance_shelf(dt);
        moving |= self.pull_list(seconds, cx);
        moving
    }

    fn advance_shelf(&mut self, dt: Duration) -> bool {
        if !self.shelf_shown() {
            return false;
        }
        let seconds = dt.as_secs_f32();
        let mut moving = false;
        let (wants, heights) = self.shelf_wants();
        let mut centers = shape::spread(&wants, &heights, CARD_GAP);
        if self.cards.len() > CARDS {
            centers.remove(0);
        }
        let from = self.cards.len().saturating_sub(CARDS);
        for (card, center) in self.cards[from..].iter_mut().zip(centers) {
            if card.entered == 0. && seconds > 0. {
                card.y.jump(center);
            }
            if card.y.target != center {
                card.y.to(center, false);
            }
            moving |= card.y.step(dt) == Step::Moving;
            if card.entered < CARD_IN {
                card.entered += seconds;
                moving = true;
            }
            if let Some(left) = &mut card.left {
                *left += seconds;
                moving = true;
            }
        }
        self.cards
            .retain(|card| card.left.is_none_or(|left| left < CARD_OUT));
        moving
    }

    /// Where the shelf's cards want to be: beside their seats. The count of
    /// the ones that do not fit comes first.
    fn shelf_wants(&self) -> (Vec<f32>, Vec<f32>) {
        let from = self.cards.len().saturating_sub(CARDS);
        let mut wants: Vec<f32> = self.cards[from..]
            .iter()
            .map(|card| {
                self.slots
                    .iter()
                    .find(|slot| slot.seat.id == card.seat.id)
                    .map_or(PANEL_HEIGHT / 2., |slot| slot.y.target - self.scroll.target)
            })
            .collect();
        let mut heights = vec![CARD_HEIGHT; wants.len()];
        if from > 0 {
            let first = wants.iter().copied().fold(f32::INFINITY, f32::min);
            wants.insert(0, first - CARD_HEIGHT);
            heights.insert(0, MORE_HEIGHT);
        }
        (wants, heights)
    }

    /// Scrolls the list while a held seat rests on one of its ends.
    fn pull_list(&mut self, seconds: f32, cx: &mut Context<Self>) -> bool {
        let Some(Drag::Seat {
            pointer,
            moved: true,
            ..
        }) = &self.drag
        else {
            return false;
        };
        let count = self.live();
        let most = shape::max_scroll(count);
        if most <= 0. {
            return false;
        }
        let top = shape::seat_y(0, count) - SEAT / 2.;
        let bottom = top + shape::view_height(count);
        let over = if *pointer < top + LIST_EDGE {
            pointer - top - LIST_EDGE
        } else if *pointer > bottom - LIST_EDGE {
            pointer - bottom + LIST_EDGE
        } else {
            return false;
        };
        let to = (self.scroll.value + over * seconds * 15.).clamp(0., most);
        if to == self.scroll.value {
            return false;
        }
        self.scroll.jump(to);
        self.carry(cx);
        true
    }

    pub(super) fn values(&self) -> Values {
        Values {
            height: self.height.value,
            stretch: self.stretch.value,
            open: self.open.value,
            closing: self.closing.value,
            origin_y: self.origin_y.value,
            neck_y: self.neck_y.value,
            neck: self.neck.value,
            drop: p(self.drop_x.value, self.drop_y.value),
            drop_radius: self.drop_radius.value.max(0.),
        }
    }

    // The window

    /// The parts of the stage that take the pointer, or none for all of it.
    pub(super) fn parts(&self, moving: bool) -> Option<Vec<Rect>> {
        if moving || self.drag.is_some() || self.menu.is_some() {
            return None;
        }
        Some(self.drawn())
    }

    /// The parts of the stage that show something, moving or not.
    pub(super) fn drawn(&self) -> Vec<Rect> {
        if self.tucked {
            let height = paint::strip_height(self.height.value);
            return vec![paint::strip_rect(height)];
        }
        let (top, bottom) = shape::dock_span(self.height.value, 0.);
        let flare = SEAT;
        let mut parts = vec![
            Rect {
                x: DOCK_LEFT,
                y: top,
                w: DOCK_WIDTH,
                h: bottom - top,
            }
            .grow(REACH),
            Rect {
                x: SIDE - flare,
                y: top - flare,
                w: flare,
                h: bottom - top + flare * 2.,
            },
        ];
        if self.chat_seat().is_some() {
            parts.push(
                Rect {
                    x: 0.,
                    y: 0.,
                    w: DOCK_LEFT,
                    h: PANEL_HEIGHT,
                }
                .grow(REACH),
            );
        }
        if self.shelf_shown() {
            parts.extend(self.card_bounds.borrow().iter().map(|bounds| {
                Rect {
                    x: f32::from(bounds.origin.x) - MARGIN,
                    y: f32::from(bounds.origin.y) - MARGIN,
                    w: f32::from(bounds.size.width) + 16.,
                    h: f32::from(bounds.size.height),
                }
                .grow(4.)
            }));
        }
        parts
    }

    /// Puts the window on its side of the screen, when the screen, its scale
    /// or the dock's offset changed.
    fn place(&mut self, window: &Window, cx: &mut Context<Self>) {
        if cx.is_test() {
            return;
        }
        let scale = window.scale_factor();
        let (Some(raw), Some(area)) = (native::handle(window), native::work_area()) else {
            return;
        };
        let offset = self.snapshot.offset;
        self.placed = Some((area, offset));
        cx.spawn(async move |_, _| native::place(raw, offset, scale))
            .detach();
    }

    fn sync_window(&mut self, moving: bool, window: &Window, cx: &mut Context<Self>) {
        if cx.is_test() {
            return;
        }
        let wanted = native::work_area().map(|area| (area, self.snapshot.offset));
        if wanted.is_some() && self.placed != wanted {
            self.place(window, cx);
        }
        let pixels = |parts: Vec<Rect>| native::pixels(&parts, window.scale_factor());
        let pointer = self.parts(moving).map(pixels);
        // Only X11 without a compositor needs it, and it changes on each frame.
        let drawn = cfg!(target_os = "linux").then(|| {
            let mut parts = self.drawn();
            if let Some(menu) = &self.menu {
                parts.push(menu.rect(&self.entries(cx)));
            }
            pixels(parts)
        });
        let region = native::Region { pointer, drawn };
        if self.region.as_ref() != Some(&region)
            && let Some(raw) = native::handle(window)
        {
            self.region = Some(region.clone());
            cx.spawn(async move |_, _| native::set_region(raw, region))
                .detach();
        }
    }

    // Drawing

    fn render_seat(&self, slot: &Slot, top: f32, cx: &mut Context<Self>) -> AnyElement {
        let tokens = tokens();
        let still = cx.reduce_motion();
        let id = slot.seat.id.clone();
        let key = id.key();
        let open = self.chat_seat() == Some(&id);
        let held = matches!(
            &self.drag,
            Some(Drag::Seat { id: held, moved: true, .. }) if *held == id
        );
        let grow = if open || held {
            slot.grow.value().max(1.12)
        } else {
            slot.grow.value()
        };
        let scale = (slot.scale.value * grow).max(0.);
        let y = slot.y.value - self.scroll.value - self.stretch.value * LAG - top;
        let (press, click, menu, hover) = (id.clone(), id.clone(), id.clone(), id.clone());
        let selector = format!("dock-seat-{key}");
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .role(Role::Button)
            .aria_label(slot.seat.label())
            .aria_expanded(open)
            .track_focus(&slot.focus)
            .tab_index(0)
            .cursor_pointer()
            .absolute()
            .left(px(DOCK_PAD))
            .top(px(y - SEAT / 2.))
            .size(px(SEAT))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .focus_visible(move |s| s.shadow(vec![ring(&tokens)]))
            .child(seats::portrait(&slot.seat, scale, slot.bump.value(), still))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                let still = cx.reduce_motion();
                if let Some(slot) = this.slots.iter_mut().find(|slot| slot.seat.id == hover) {
                    slot.grow.go(if *hovered { 1.06 } else { 1. }, HOVER, still);
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    let y = f32::from(event.position.y) - MARGIN;
                    this.grab_seat(press.clone(), y, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let y = f32::from(event.position.y) - MARGIN;
                    this.open_menu(Kind::Seat(menu.clone()), p(SEAT_CENTER_X, y), window, cx);
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                if !std::mem::take(&mut this.dragged) {
                    this.toggle_chat(click.clone(), window, cx);
                }
            }))
            .into_any_element()
    }

    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens();
        let count = self.live();
        let most = shape::max_scroll(count);
        let (top, _) = shape::dock_span(self.height.value, 0.);
        let top = top + DOCK_PAD - LIST_INSET;
        let height = self.height.value - DOCK_PAD * 2. - SEAT + LIST_INSET;
        let shift = self.stretch.value * LAG;
        let fixed = self.slots.iter().filter(|slot| slot.seat.fixed).count();
        let divider = self
            .slots
            .get(fixed)
            .filter(|slot| fixed > 0 && !slot.seat.fixed)
            .map(|slot| (slot.y.value - self.scroll.value - shift - top, &slot.scale));
        // Drawn last, a held seat passes over the others.
        let held =
            |slot: &&Slot| matches!(&self.drag, Some(Drag::Seat { id, .. }) if *id == slot.seat.id);
        let seats: Vec<_> = self
            .slots
            .iter()
            .filter(|slot| !held(slot))
            .chain(self.slots.iter().filter(held))
            .map(|slot| self.render_seat(slot, top, cx))
            .collect();
        div()
            .id("dock-seats")
            .debug_selector(|| "dock-seats".into())
            .role(Role::List)
            .aria_label("Dock")
            .absolute()
            .left(px(DOCK_LEFT))
            .top(px(top))
            .w(px(DOCK_WIDTH))
            .h(px(height.max(0.)))
            .when(most > 0., |d| d.overflow_hidden())
            .children(divider.map(|(y, scale)| {
                div()
                    .absolute()
                    .left(px((DOCK_WIDTH - 24.) / 2.))
                    .top(px(y - SEAT / 2. - 6.))
                    .w(px(24. * scale.value.clamp(0., 1.)))
                    .h(px(2.))
                    .rounded_full()
                    .bg(tokens.dim.opacity(0.6))
            }))
            .children(seats)
            .when(most > 0. && self.scroll.value > 1., |d| {
                d.child(paint::fade(true, LIST_EDGE, tokens.body))
            })
            .when(most > 0. && self.scroll.value < most - 1., |d| {
                d.child(paint::fade(false, LIST_EDGE, tokens.body))
            })
            .when(most > 0., |d| {
                d.on_scroll_wheel(cx.listener(move |this, event: &ScrollWheelEvent, _, cx| {
                    let by = f32::from(event.delta.pixel_delta(px(SEAT_PITCH / 3.)).y);
                    let to = (this.scroll.value - by).clamp(0., most);
                    this.scroll.jump(to);
                    if let Some(y) = this.open_y() {
                        this.neck_y.jump(y);
                    }
                    cx.notify();
                }))
            })
    }

    fn render_add(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens();
        let open = matches!(self.menu.as_ref().map(|menu| &menu.kind), Some(Kind::Add));
        let scale = self.add_grow.value();
        let y = self.add_y.value - self.stretch.value * LAG;
        div()
            .id("dock-add")
            .debug_selector(|| "dock-add".into())
            .role(Role::Button)
            .aria_label("Add to dock")
            .aria_expanded(open)
            .track_focus(&self.add_focus)
            .tab_index(0)
            .cursor_pointer()
            .absolute()
            .left(px(SEAT_CENTER_X - SEAT / 2.))
            .top(px(y - SEAT / 2.))
            .size(px(SEAT))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .focus_visible(move |s| s.shadow(vec![ring(&tokens)]))
            .child(
                div()
                    .size(px((40. * scale).round()))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(if open {
                        tokens.control_active
                    } else {
                        tokens.surface
                    })
                    .child(icon("plus", 18.).text_color(tokens.soft)),
            )
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                let to = if *hovered { 1.06 } else { 1. };
                this.add_grow.go(to, HOVER, cx.reduce_motion());
                cx.notify();
            }))
            .on_click(cx.listener(|this, _, window, cx| {
                let at = p(SEAT_CENTER_X, this.add_y.value + SEAT / 2.);
                this.open_menu(Kind::Add, at, window, cx);
            }))
    }

    /// Under the body: hold it to move the dock along the side.
    fn render_handle(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens();
        let (_, bottom) = shape::dock_span(self.height.value, self.stretch.value);
        div()
            .id("dock-handle")
            .debug_selector(|| "dock-handle".into())
            .role(Role::Button)
            .aria_label("Move the dock")
            .tab_index(0)
            .cursor(CursorStyle::ResizeUpDown)
            .absolute()
            .left(px(SIDE - 38.))
            .top(px(bottom + 4.))
            .size(px(34.))
            .rounded(px(10.))
            .focus_visible(move |s| s.shadow(vec![ring(&tokens)]))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if this.drag.is_none() {
                    let to = if *hovered { 1.5 } else { 0. };
                    this.grip
                        .go(to, Duration::from_millis(120), cx.reduce_motion());
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.grab_dock(cx)),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if let key @ ("up" | "down") = event.keystroke.key.as_str() {
                    this.nudge(key == "down", window, cx);
                    cx.stop_propagation();
                }
            }))
    }

    fn render_shelf(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.card_bounds.borrow_mut().clear();
        if !self.shelf_shown() || self.tuck.value > 1. {
            return Vec::new();
        }
        let tokens = tokens();
        let right = SIDE - DOCK_LEFT + 12.;
        let from = self.cards.len().saturating_sub(CARDS);
        let mut shelf = Vec::new();
        if from > 0 {
            let (wants, heights) = self.shelf_wants();
            let y = shape::spread(&wants, &heights, CARD_GAP)[0];
            let bounds = self.card_bounds.clone();
            shelf.push(
                div()
                    .debug_selector(|| "dock-shelf-more".into())
                    .absolute()
                    .right(px(right))
                    .top(px(y - MORE_HEIGHT / 2.))
                    .h(px(MORE_HEIGHT))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .bg(tokens.body)
                    .text_size(px(12.))
                    .text_color(tokens.muted)
                    .child(measure(bounds))
                    .child(format!("+{from} more"))
                    .into_any_element(),
            );
        }
        for card in &self.cards[from..] {
            let id = card.seat.id.clone();
            let key = id.key();
            let entered = (card.entered / CARD_IN).min(1.);
            let place = ease_back(entered);
            let left = card.left.map_or(0., |left| (left / CARD_OUT).min(1.));
            let selector = format!("dock-card-{key}");
            shelf.push(
                div()
                    .id(SharedString::from(selector.clone()))
                    .debug_selector(move || selector)
                    .role(Role::Button)
                    .aria_label(format!("{}: {}", card.seat.name, card.label))
                    .tab_index(0)
                    .cursor_pointer()
                    .absolute()
                    .right(px(right - 32. * (1. - place) - 24. * left))
                    .top(px(card.y.value - CARD_HEIGHT / 2.))
                    .h(px(CARD_HEIGHT))
                    .pl(px(4.))
                    .pr(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded_full()
                    .bg(tokens.body)
                    .text_color(tokens.text)
                    .text_size(px(13.))
                    .line_height(px(18.))
                    .font_weight(FontWeight::MEDIUM)
                    .opacity((entered * 3.).min(1.) * (1. - left))
                    .hover(move |s| s.bg(tokens.control))
                    .focus_visible(move |s| s.shadow(vec![ring(&tokens)]))
                    .child(measure(self.card_bounds.clone()))
                    .child(card.seat.face(32., true, &tokens))
                    .child(
                        icon(
                            if card.seat.mood == Mood::Done {
                                "check"
                            } else {
                                "message-square"
                            },
                            16.,
                        )
                        .text_color(tokens.muted),
                    )
                    .child(div().max_w(px(232.)).truncate().child(card.label.clone()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_chat(id.clone(), window, cx);
                    }))
                    .into_any_element(),
            );
        }
        shelf
    }

    fn render_panel(&self, values: &Values, cx: &mut Context<Self>) -> Option<AnyElement> {
        let panel = shape::panel(values)?;
        if panel.reveal <= 0. {
            return None;
        }
        let content = self.render_chat(cx)?;
        Some(
            div()
                .absolute()
                .left(px(panel.rect.x))
                .top(px(panel.rect.y))
                .w(px(panel.rect.w))
                .h(px(panel.rect.h))
                .overflow_hidden()
                .opacity(panel.reveal)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.engage(window, cx);
                        this.mark_seen(cx);
                    }),
                )
                .child(
                    div()
                        .absolute()
                        .right_0()
                        .top(px((panel.rect.h - PANEL_HEIGHT) / 2.))
                        .w(px(PANEL_WIDTH))
                        .child(content),
                )
                .into_any_element(),
        )
    }

    fn render_strip(&self) -> Option<AnyElement> {
        let out = (self.tuck.value / TUCK_DISTANCE - 0.7) / 0.3;
        if !self.tucked || out <= 0. {
            return None;
        }
        let height = paint::strip_height(self.height.value);
        let rect = paint::strip_rect(height);
        let asks = self
            .snapshot
            .seats
            .iter()
            .any(|seat| seat.mood == Mood::Waiting);
        Some(
            div()
                .debug_selector(|| "dock-strip".into())
                .absolute()
                .left(px(rect.x))
                .top(px(rect.y))
                .opacity(out.min(1.))
                .child(paint::strip(height, asks, tokens().body))
                .into_any_element(),
        )
    }

    /// Follows the button while it is down, wherever the pointer goes.
    fn follow_drag(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        self.drag.as_ref()?;
        let view = cx.entity();
        Some(
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    let moves = view.clone();
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase.capture() {
                            moves.update(cx, |this, cx| {
                                if event.pressed_button == Some(MouseButton::Left) {
                                    let y = f32::from(event.position.y) - MARGIN;
                                    this.dragging(y, window, cx);
                                } else {
                                    this.end_drag(window, cx);
                                }
                            });
                        }
                    });
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                        if phase.capture() && event.button == MouseButton::Left {
                            view.update(cx, |this, cx| this.end_drag(window, cx));
                        }
                    });
                },
            )
            .absolute()
            .size_full(),
        )
    }
}

/// Records where an element was drawn.
fn measure(into: Rc<RefCell<Vec<Bounds<Pixels>>>>) -> impl IntoElement {
    canvas(
        move |bounds, _, _| into.borrow_mut().push(bounds),
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

impl Focusable for DockView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DockView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        gpui::frame_stats::count("render:dock");
        let now = Instant::now();
        let passed = self
            .last_frame
            .map_or(Duration::ZERO, |last| now.duration_since(last));
        let moving = self.advance(passed, cx);
        self.last_frame = moving.then_some(now);
        if moving {
            window.request_animation_frame();
        }
        self.typing = self.composer.read(cx).focus_handle(cx).is_focused(window);
        self.sync_window(moving, window, cx);

        let tokens = tokens();
        let values = self.values();
        let tuck = self.tuck.value.max(0.);
        let entries = self.entries(cx);
        let hidden = self.tucked && tuck >= TUCK_DISTANCE - 1.;
        let stage = (!hidden).then(|| {
            div()
                .absolute()
                .left(px(tuck))
                .top_0()
                .size_full()
                .child(paint::body(values, tokens.body, self.grip.value()))
                .child(
                    div()
                        .id("dock-body")
                        .debug_selector(|| "dock-body".into())
                        .absolute()
                        .left(px(DOCK_LEFT))
                        .top(px(shape::dock_span(values.height, 0.).0))
                        .w(px(DOCK_WIDTH))
                        .h(px(values.height))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|this, event: &MouseDownEvent, window, cx| {
                                let at: P = p(
                                    f32::from(event.position.x) - MARGIN,
                                    f32::from(event.position.y) - MARGIN,
                                );
                                this.open_menu(Kind::Dock, at, window, cx);
                            }),
                        ),
                )
                .child(self.render_handle(cx))
                .child(self.render_list(cx))
                .child(self.render_add(cx))
                .children(self.render_shelf(cx))
                .children(self.render_panel(&values, cx))
        });
        let scrim = self.menu.is_some().then(|| {
            div()
                .id("dock-menu-scrim")
                .absolute()
                .left(px(-MARGIN))
                .top(px(-MARGIN))
                .w(px(native::WIDTH))
                .h(px(native::HEIGHT))
                .occlude()
                .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.close_menu(window, cx);
                }))
        });
        let menu = self.render_menu(entries, cx);
        div()
            .id("dock-root")
            .debug_selector(|| "dock-root".into())
            .key_context("Dock")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .overflow_hidden()
            .font_family(crate::fonts::UI)
            .text_color(tokens.text)
            .capture_key_down(cx.listener(Self::key))
            // Files open where there is an editor for them.
            .on_action(
                cx.listener(|this, _: &crate::file_editor::OpenPath, window, cx| {
                    if let Some(id) = this.chat_seat().cloned() {
                        this.choose(super::menu::Choice::Open(id), window, cx);
                    }
                }),
            )
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.hovered = *hovered;
                this.stir(cx);
            }))
            .children(self.follow_drag(cx))
            .child(
                div()
                    .absolute()
                    .left(px(MARGIN))
                    .top(px(MARGIN))
                    .w(px(SIDE))
                    .h(px(PANEL_HEIGHT))
                    .children(stage)
                    .children(self.render_strip())
                    .children(scrim)
                    .children(menu),
            )
    }
}
