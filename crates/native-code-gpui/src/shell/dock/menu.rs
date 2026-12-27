//! The dock's menus: one component for the seats, the body, the add button and
//! the chat's header.
use super::{
    motion::Ease,
    shape::{DOCK_LEFT, MARGIN, P, PANEL_HEIGHT, Rect},
    tokens::{Tokens, tokens},
    view::DockView,
    *,
};
use std::time::Duration;

const PADDING: f32 = 6.;
const ROW: f32 = 32.;
const LINE: f32 = 13.;
const SEARCH: f32 = 38.;
const TALLEST: f32 = 332.;
/// Lists this long get a search field.
const SEARCHABLE: usize = 9;
const OPENING: Duration = Duration::from_millis(150);

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Kind {
    Seat(SeatId),
    Dock,
    Add,
    Chat(SeatId),
    /// A Bot's chats.
    Threads(String),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Choice {
    Open(SeatId),
    OpenWindow(SeatId),
    AskScreen(SeatId),
    Stop(SeatId),
    Keep(String),
    Remove(String),
    Dismiss(i64),
    NeedsYou,
    Settings,
    Hide,
    Thread(String, String),
    NewThread(String),
}

#[derive(Clone)]
pub(super) enum Entry {
    Item(Box<Item>),
    Line,
    Note(&'static str),
}

#[derive(Clone)]
pub(super) struct Item {
    pub label: String,
    pub choice: Choice,
    icon: Option<&'static str>,
    face: Option<Seat>,
    detail: String,
    checked: bool,
    mood: Mood,
}

fn item(icon: &'static str, label: &str, choice: Choice) -> Entry {
    Entry::Item(Box::new(Item {
        label: label.into(),
        choice,
        icon: Some(icon),
        face: None,
        detail: String::new(),
        checked: false,
        mood: Mood::Idle,
    }))
}

pub(super) struct Menu {
    pub kind: Kind,
    /// The corner it grows from, in the stage.
    pub at: P,
    /// The highlighted item, counting only items.
    pub lit: Option<usize>,
    pub opened: Ease,
    pub focus: FocusHandle,
    pub search: Option<Entity<input::Input>>,
    scroll: gpui::ScrollHandle,
    _search: Option<Subscription>,
}

impl Menu {
    fn width(&self) -> f32 {
        match self.kind {
            Kind::Threads(_) => 320.,
            Kind::Add => 232.,
            _ => 220.,
        }
    }

    /// Where it goes: beside the dock, or under the header button it belongs
    /// to, and always inside the window.
    pub(super) fn rect(&self, entries: &[Entry]) -> Rect {
        let rows: f32 = entries
            .iter()
            .map(|entry| {
                if matches!(entry, Entry::Line) {
                    LINE
                } else {
                    ROW
                }
            })
            .sum();
        let search = if self.search.is_some() { SEARCH } else { 0. };
        let (w, h) = (self.width(), rows.min(TALLEST) + search + PADDING * 2. + 2.);
        let (x, y) = match self.kind {
            Kind::Threads(_) => (self.at.x, self.at.y),
            Kind::Chat(_) => (self.at.x - w, self.at.y),
            Kind::Add => (DOCK_LEFT - 12. - w, self.at.y - h),
            _ => (DOCK_LEFT - 12. - w, self.at.y - PADDING - ROW / 2.),
        };
        let top = 8. - MARGIN;
        Rect {
            x,
            y: y.min(PANEL_HEIGHT - top - h).max(top),
            w,
            h,
        }
    }
}

impl DockView {
    pub(super) fn open_menu(
        &mut self,
        kind: Kind,
        at: P,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.menu.as_ref().is_some_and(|menu| menu.kind == kind) {
            self.close_menu(window, cx);
            return;
        }
        self.engage(window, cx);
        let focus = cx.focus_handle();
        let search = (kind == Kind::Add && self.snapshot.away.len() >= SEARCHABLE).then(|| {
            cx.new(|cx| input::Input::field("Search Bots", "Search Bots", content(0.45), cx))
        });
        let events = search.as_ref().map(|search| {
            cx.subscribe(search, |this, _, _: &input::Changed, cx| {
                if let Some(menu) = &mut this.menu {
                    menu.lit = Some(0);
                }
                cx.notify();
            })
        });
        window.focus(
            &search
                .as_ref()
                .map_or_else(|| focus.clone(), |search| search.read(cx).focus_handle(cx)),
            cx,
        );
        let mut opened = Ease::rest(0.);
        opened.go(1., OPENING, cx.reduce_motion());
        self.menu = Some(Menu {
            kind,
            at,
            lit: None,
            opened,
            focus,
            search,
            scroll: gpui::ScrollHandle::new(),
            _search: events,
        });
        self.stir(cx);
    }

    /// Closes the menu and gives focus back to what it came from.
    pub(super) fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.take().is_none() {
            return;
        }
        if self.chat_seat().is_some() {
            self.focus_composer(window, cx);
        } else {
            self.release(window, cx);
        }
        self.stir(cx);
    }

    /// The open menu's rows, read again on every draw so they never go stale.
    pub(super) fn entries(&self, cx: &App) -> Vec<Entry> {
        let Some(menu) = &self.menu else {
            return Vec::new();
        };
        match &menu.kind {
            Kind::Seat(id) => {
                let mut entries = self.seat_entries(id, false);
                entries.push(item("eye-off", "Hide dock", Choice::Hide));
                entries
            }
            Kind::Chat(id) => self.seat_entries(id, true),
            Kind::Dock => {
                let mut entries = Vec::new();
                if self.snapshot.needs_you > 0 {
                    let label = format!("Needs you ({})", self.snapshot.needs_you);
                    entries.push(item("alert-circle", &label, Choice::NeedsYou));
                    entries.push(Entry::Line);
                }
                entries.push(item("settings", "Dock settings", Choice::Settings));
                entries.push(item("eye-off", "Hide dock", Choice::Hide));
                entries
            }
            Kind::Add => {
                let query = menu
                    .search
                    .as_ref()
                    .map(|search| search.read(cx).content.trim().to_lowercase())
                    .unwrap_or_default();
                let mut entries: Vec<_> = self
                    .snapshot
                    .away
                    .iter()
                    .filter(|bot| bot.label.to_lowercase().contains(&query))
                    .map(|bot| {
                        let seat = Seat::bot(bot.clone(), true);
                        Entry::Item(Box::new(Item {
                            label: bot.label.clone(),
                            choice: Choice::Keep(bot.id.clone()),
                            icon: None,
                            mood: seat.mood,
                            face: Some(seat),
                            detail: String::new(),
                            checked: false,
                        }))
                    })
                    .collect();
                if entries.is_empty() {
                    entries.push(Entry::Note(if query.is_empty() {
                        "Every Bot is in the dock"
                    } else {
                        "No Bots found"
                    }));
                }
                entries.push(Entry::Line);
                entries.push(item("settings", "Dock settings", Choice::Settings));
                entries
            }
            Kind::Threads(bot) => self.thread_entries(bot, cx),
        }
    }

    /// What can be done with a seat, from its own menu or its chat's.
    fn seat_entries(&self, id: &SeatId, chat: bool) -> Vec<Entry> {
        let seat = self.seat(id);
        let working = seat.is_some_and(|seat| matches!(seat.mood, Mood::Working | Mood::Waiting));
        let mut entries = vec![
            item(
                "maximize-2",
                "Open in Native Code",
                Choice::Open(id.clone()),
            ),
            item(
                "app-window",
                "Open in a window",
                Choice::OpenWindow(id.clone()),
            ),
        ];
        if self.asks_screen {
            entries.push(item(
                "browser-crop",
                "Ask the screen",
                Choice::AskScreen(id.clone()),
            ));
        }
        if working && !chat {
            entries.push(item("stop", "Stop", Choice::Stop(id.clone())));
        }
        entries.push(Entry::Line);
        match id {
            SeatId::Bot(bot) if seat.is_some_and(|seat| seat.fixed) => {
                entries.push(item(
                    "minus",
                    "Remove from dock",
                    Choice::Remove(bot.clone()),
                ));
            }
            SeatId::Bot(bot) => {
                entries.push(item("plus", "Keep in dock", Choice::Keep(bot.clone())));
            }
            SeatId::Thread(thread) if seat.is_some_and(|seat| seat.mood == Mood::Done) => {
                entries.push(item("check", "Mark as seen", Choice::Dismiss(*thread)));
            }
            SeatId::Thread(_) if chat => {
                entries.pop();
            }
            SeatId::Thread(_) => {}
        }
        entries
    }

    fn thread_entries(&self, id: &str, cx: &App) -> Vec<Entry> {
        let Some(bots) = self
            .owner
            .upgrade()
            .and_then(|shell| shell.read(cx).bots.clone())
        else {
            return Vec::new();
        };
        let bots = bots.read(cx);
        let Some(bot) = bots.roster.get(id) else {
            return Vec::new();
        };
        let now = native_code_core::time::now_ms();
        let mut threads: Vec<_> = bot.live_threads().collect();
        threads.sort_by_key(|thread| (!thread.is_main(), std::cmp::Reverse(thread.updated_at)));
        let mut entries: Vec<_> = threads
            .into_iter()
            .map(|thread| {
                let unread = bots.thread_unread(bot, &thread.id, cx);
                Entry::Item(Box::new(Item {
                    label: thread.label().to_owned(),
                    choice: Choice::Thread(id.to_owned(), thread.id.clone()),
                    icon: Some("message-square"),
                    face: None,
                    detail: if thread.is_main() {
                        String::new()
                    } else {
                        crate::status::relative_time(thread.updated_at, now)
                    },
                    checked: bot.selected_thread() == thread.id,
                    mood: match bots.thread_state(bot, &thread.id, cx) {
                        "waiting" | "blocked" => Mood::Waiting,
                        "working" | "thinking" => Mood::Working,
                        _ if unread > 0 => Mood::Unread(unread),
                        _ => Mood::Idle,
                    },
                }))
            })
            .collect();
        entries.insert(1, item("plus", "New chat", Choice::NewThread(id.into())));
        if entries.len() > 2 {
            entries.insert(2, Entry::Line);
        }
        entries
    }

    pub(super) fn items(entries: &[Entry]) -> Vec<Item> {
        entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Item(item) => Some((**item).clone()),
                _ => None,
            })
            .collect()
    }

    /// Moves the highlight, wrapping at both ends.
    pub(super) fn light(&mut self, down: bool, cx: &mut Context<Self>) {
        let entries = self.entries(cx);
        let count = Self::items(&entries).len();
        let Some(menu) = self.menu.as_mut().filter(|_| count > 0) else {
            return;
        };
        let lit = match (menu.lit, down) {
            (None, true) => 0,
            (None, false) => count - 1,
            (Some(at), true) => (at + 1) % count,
            (Some(at), false) => (at + count - 1) % count,
        };
        menu.lit = Some(lit);
        let row = entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| matches!(entry, Entry::Item(_)))
            .nth(lit)
            .map(|(row, _)| row);
        if let Some(row) = row {
            menu.scroll.scroll_to_item(row);
        }
        cx.notify();
    }

    pub(super) fn choose_lit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lit = self.menu.as_ref().and_then(|menu| menu.lit);
        let chosen = lit.and_then(|at| Self::items(&self.entries(cx)).into_iter().nth(at));
        if let Some(item) = chosen {
            self.choose(item.choice, window, cx);
        }
    }

    pub(super) fn choose(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(window, cx);
        let Some(shell) = self.owner.upgrade() else {
            return;
        };
        match choice {
            Choice::Open(id) => {
                self.leave_chat(window, cx);
                shell.update(cx, |shell, cx| shell.dock_open_seat(&id, cx));
            }
            Choice::OpenWindow(id) => {
                self.leave_chat(window, cx);
                shell.update(cx, |shell, cx| shell.dock_open_window(&id, cx));
            }
            Choice::AskScreen(id) => {
                self.close_chat(window, cx);
                shell.update(cx, |shell, cx| shell.dock_ask_screen(id, cx));
            }
            Choice::Stop(id) => shell.update(cx, |shell, cx| shell.dock_stop(&id, cx)),
            Choice::Dismiss(id) => {
                shell.update(cx, |shell, cx| shell.dock_seen(&SeatId::Thread(id), cx));
            }
            Choice::Keep(bot) => {
                let mut kept = self.kept();
                kept.push(bot);
                shell.update(cx, |shell, cx| shell.dock_keep(kept, cx));
            }
            Choice::Remove(bot) => {
                if self.chat_seat() == Some(&SeatId::Bot(bot.clone())) {
                    self.close_chat(window, cx);
                }
                let mut kept = self.kept();
                kept.retain(|id| *id != bot);
                shell.update(cx, |shell, cx| shell.dock_keep(kept, cx));
            }
            Choice::NeedsYou => shell.update(cx, |shell, cx| shell.dock_open_needs_you(cx)),
            Choice::Settings => shell.update(cx, |shell, cx| shell.dock_open_settings(cx)),
            Choice::Hide => shell.update(cx, |shell, cx| shell.dock_hide(cx)),
            Choice::Thread(bot, thread) => {
                self.show_thread(&bot, &thread, window, cx);
            }
            Choice::NewThread(bot) => {
                let bots = shell.read(cx).bots.clone();
                let created = bots
                    .map(|bots| bots.update(cx, |bots, cx| bots.add_thread(&bot, "", None, cx)));
                match created {
                    Some(Ok(thread)) => self.show_thread(&bot, &thread.id, window, cx),
                    Some(Err(error)) => self.set_error(Some(error), cx),
                    None => {}
                }
            }
        }
    }

    pub(super) fn render_menu(
        &self,
        entries: Vec<Entry>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.menu.as_ref()?;
        let tokens = tokens();
        let rect = menu.rect(&entries);
        let opened = menu.opened.value();
        let mut at = 0;
        let rows: Vec<_> = entries
            .into_iter()
            .map(|entry| match entry {
                Entry::Line => div()
                    .h(px(LINE))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .child(div().h(px(1.)).w_full().bg(tokens.edge))
                    .into_any_element(),
                Entry::Note(text) => div()
                    .h(px(ROW))
                    .flex_shrink_0()
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .text_size(px(13.))
                    .text_color(tokens.muted)
                    .child(text)
                    .into_any_element(),
                Entry::Item(item) => {
                    at += 1;
                    self.menu_row(*item, at - 1, menu.lit == Some(at - 1), &tokens, cx)
                }
            })
            .collect();
        Some(
            div()
                .id("dock-menu")
                .debug_selector(|| "dock-menu".into())
                .role(Role::Menu)
                .track_focus(&menu.focus)
                .occlude()
                .absolute()
                .left(px(rect.x + (1. - opened) * 4.))
                .top(px(rect.y))
                .w(px(rect.w))
                .h(px(rect.h))
                .opacity(opened)
                .p(px(PADDING))
                .flex()
                .flex_col()
                .rounded(px(14.))
                .border_1()
                .border_color(tokens.edge_strong)
                .bg(tokens.menu)
                .shadow(vec![
                    BoxShadow::new(px(0.), px(8.), gpui::black().opacity(0.28))
                        .blur_radius(px(24.)),
                ])
                .capture_action(cx.listener(|this, _: &input::Up, _, cx| {
                    this.light(false, cx);
                    cx.stop_propagation();
                }))
                .capture_action(cx.listener(|this, _: &input::Down, _, cx| {
                    this.light(true, cx);
                    cx.stop_propagation();
                }))
                .capture_action(cx.listener(|this, _: &input::Submit, window, cx| {
                    this.choose_lit(window, cx);
                    cx.stop_propagation();
                }))
                .children(menu.search.as_ref().map(|search| {
                    div()
                        .h(px(SEARCH - 6.))
                        .mb(px(6.))
                        .px(px(10.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(8.))
                        .bg(tokens.control)
                        .child(icon("search", 14.).text_color(tokens.muted))
                        .child(div().flex_1().min_w_0().child(search.clone()))
                }))
                .child(
                    div()
                        .id("dock-menu-list")
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .overflow_y_scroll()
                        .track_scroll(&menu.scroll)
                        .children(rows),
                )
                .into_any_element(),
        )
    }

    fn menu_row(
        &self,
        item: Item,
        at: usize,
        lit: bool,
        tokens: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let choice = item.choice;
        let mark = match item.mood {
            Mood::Waiting => Some(tokens.waiting),
            Mood::Working => Some(tokens.success),
            Mood::Unread(_) | Mood::Done => Some(rgb(super::tokens::UNREAD.0).into()),
            Mood::Idle => None,
        };
        div()
            .id(SharedString::from(format!("dock-menu-item-{at}")))
            .debug_selector(move || format!("dock-menu-item-{at}"))
            .role(if item.checked {
                Role::MenuItemRadio
            } else {
                Role::MenuItem
            })
            .aria_label(item.label.clone())
            .h(px(ROW))
            .flex_shrink_0()
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(10.))
            .cursor_pointer()
            .text_size(px(14.))
            .line_height(px(20.))
            .text_color(tokens.text)
            .when(lit, |d| d.bg(tokens.wash))
            .children(item.icon.map(|path| {
                icon(path, 16.).text_color(if lit { tokens.text } else { tokens.muted })
            }))
            .children(item.face.as_ref().map(|seat| seat.face(20., true, tokens)))
            .child(div().flex_1().min_w_0().truncate().child(item.label))
            .children(mark.map(|color| div().size(px(7.)).flex_shrink_0().rounded_full().bg(color)))
            .when(!item.detail.is_empty(), |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(12.))
                        .text_color(tokens.dim)
                        .child(item.detail),
                )
            })
            .when(item.checked, |d| {
                d.child(icon("check", 14.).text_color(tokens.muted))
            })
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if let Some(menu) = &mut this.menu {
                    if *hovered {
                        menu.lit = Some(at);
                    } else if menu.lit == Some(at) {
                        menu.lit = None;
                    }
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.choose(choice.clone(), window, cx);
            }))
            .into_any_element()
    }
}
