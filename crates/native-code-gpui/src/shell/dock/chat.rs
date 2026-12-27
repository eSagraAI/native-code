//! The chat that opens beside the dock: a light view of a conversation's last
//! messages, what it waits on, and a composer.
use super::{
    menu::{Choice, Kind},
    paint,
    shape::{P, PANEL_HEIGHT, PANEL_WIDTH, p},
    tokens::{Tokens, mix, tokens},
    view::DockView,
    *,
};
use crate::{markdown, markdown_model, transcript::attachments};
use gpui::Hsla;
use native_code_core::{
    needs_you::{self, Action, Actor},
    transcript::Row,
};
use std::{
    rc::Rc,
    time::{Duration, Instant},
};

/// The dock shows the end of a conversation; the rest is in Native Code.
pub(super) const LIMIT: usize = 60;
/// Close enough to the end to keep following it.
const FOLLOW: f32 = 48.;
const HEADER: f32 = 54.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Side {
    Mine,
    Theirs,
    Error,
}

/// One bubble. `at` is its first row, which names it across updates.
#[derive(Clone)]
pub(super) struct Message {
    pub at: usize,
    pub side: Side,
    pub text: SharedString,
    pub files: usize,
    rows: Rc<[markdown::MarkdownRow]>,
}

impl Message {
    fn new(at: usize, side: Side, text: String, files: usize) -> Self {
        let rows = if side == Side::Theirs {
            markdown_model::parse_full(&text)
                .blocks
                .iter()
                .flat_map(|block| markdown::rows(&block.block))
                .collect()
        } else {
            Rc::from([])
        };
        Self {
            at,
            side,
            text: text.into(),
            files,
            rows,
        }
    }
}

/// The last messages of a transcript, and whether older ones were left out.
/// Messages that did not change keep their parsed text.
pub(super) fn read_messages(rows: &[Row], known: &[Message]) -> (Vec<Message>, bool) {
    let mut messages = Vec::new();
    let mut end = rows.len();
    while end > 0 {
        let at = rows[..end].iter().rposition(|row| row.first).unwrap_or(0);
        let side = match rows[at].role.as_str() {
            "user" => Side::Mine,
            "assistant" => Side::Theirs,
            "error" => Side::Error,
            _ => {
                end = at;
                continue;
            }
        };
        let raw: String = rows[at..end].iter().map(|row| row.text.as_str()).collect();
        let (text, files) = if side == Side::Mine {
            let (shown, files) = attachments::message(rows, end, &raw);
            (shown.unwrap_or(raw), files.len())
        } else {
            (raw, 0)
        };
        end = at;
        let text = text.trim();
        // Older versions saved a user's stop as an error.
        if (text.is_empty() && files == 0) || (side == Side::Error && text == "Stopped") {
            continue;
        }
        if messages.len() == LIMIT {
            messages.reverse();
            return (messages, true);
        }
        let same = known
            .iter()
            .find(|old| old.at == at && old.side == side && old.text == text);
        messages.push(match same {
            Some(old) => old.clone(),
            None => Message::new(at, side, text.to_owned(), files),
        });
    }
    messages.reverse();
    (messages, false)
}

/// A message on its way: sent from here, not yet in the transcript.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Pending {
    pub text: String,
    /// The transcript's length when it was sent.
    pub after: usize,
}

/// Drops the messages that reached the transcript.
pub(super) fn settle(pending: &mut Vec<Pending>, rows: &[Row]) {
    pending.retain(|message| {
        !rows
            .iter()
            .enumerate()
            .skip(message.after.min(rows.len()))
            .any(|(_, row)| {
                row.first
                    && row.role == "user"
                    && message.text.trim().starts_with(row.text.trim())
                    && !row.text.trim().is_empty()
            })
    });
}

pub(super) struct Chat {
    pub seat: SeatId,
    pub pinned: bool,
    pub messages: Vec<Message>,
    pub error: Option<SharedString>,
    pub responding: bool,
    pub waiting: Vec<needs_you::Item>,
    shortened: bool,
    ready: bool,
    conversation: Option<Entity<Conversation>>,
    scroll: gpui::ScrollHandle,
    _watch: Vec<Subscription>,
}

impl Chat {
    pub(super) fn new(seat: SeatId) -> Self {
        Self {
            seat,
            pinned: false,
            messages: Vec::new(),
            error: None,
            responding: false,
            waiting: Vec::new(),
            shortened: false,
            ready: false,
            conversation: None,
            scroll: gpui::ScrollHandle::new(),
            _watch: Vec::new(),
        }
    }

    fn following(&self) -> bool {
        let left = self.scroll.max_offset().y + self.scroll.offset().y;
        left <= px(FOLLOW)
    }
}

impl DockView {
    /// Finds the open seat's conversation, watches it and reads it again.
    pub(super) fn refresh_chat(&mut self, cx: &mut Context<Self>) {
        let (Some(shell), Some(chat)) = (self.owner.upgrade(), &self.chat) else {
            return;
        };
        let seat = chat.seat.clone();
        let conversation = shell.update(cx, |shell, cx| shell.dock_chat(&seat, cx));
        let watched = self
            .chat
            .as_ref()
            .and_then(|chat| chat.conversation.clone());
        if conversation != watched {
            let watch = conversation
                .as_ref()
                .map(|conversation| {
                    let transcript = conversation.read(cx).transcript.clone();
                    vec![
                        cx.observe(conversation, |this, _, cx| this.read_chat(cx)),
                        cx.observe(&transcript, |this, _, cx| this.read_chat(cx)),
                    ]
                })
                .unwrap_or_default();
            if let Some(chat) = &mut self.chat {
                chat.conversation = conversation;
                chat.messages.clear();
                chat.error = None;
                chat._watch = watch;
                chat.scroll = gpui::ScrollHandle::new();
                chat.scroll.scroll_to_bottom();
            }
        }
        self.read_chat(cx);
    }

    pub(super) fn read_chat(&mut self, cx: &mut Context<Self>) {
        let (Some(shell), Some(chat)) = (self.owner.upgrade(), &mut self.chat) else {
            return;
        };
        let Some(conversation) = chat.conversation.clone() else {
            cx.notify();
            return;
        };
        let view = conversation.read(cx);
        let session = view.summary.id;
        let rows = view.bot_rows(cx);
        let follow = chat.following();
        let count = chat.messages.len();
        (chat.messages, chat.shortened) = read_messages(rows, &chat.messages);
        chat.responding = view.responding();
        chat.ready = view.bot_history_ready();
        chat.waiting = shell.read(cx).dock_requests(session);
        if let Some(pending) = self.pending.get_mut(&session) {
            settle(pending, rows);
            if pending.is_empty() {
                self.pending.remove(&session);
            }
        }
        if follow || count == 0 {
            chat.scroll.scroll_to_bottom();
        }
        if self.engaged && !view.responding() {
            self.mark_seen(cx);
        }
        cx.notify();
    }

    pub(super) fn mark_seen(&mut self, cx: &mut Context<Self>) {
        let (Some(shell), Some(seat)) = (self.owner.upgrade(), self.chat_seat().cloned()) else {
            return;
        };
        cx.defer(move |cx| {
            shell.update(cx, |shell, cx| shell.dock_seen(&seat, cx));
        });
    }

    fn session(&self, cx: &App) -> Option<i64> {
        let conversation = self.chat.as_ref()?.conversation.as_ref()?;
        Some(conversation.read(cx).summary.id)
    }

    pub(super) fn set_error(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        if let Some(chat) = &mut self.chat {
            chat.error = error.map(Into::into);
            chat.scroll.scroll_to_bottom();
        }
        cx.notify();
    }

    pub(super) fn submit(&mut self, cx: &mut Context<Self>) {
        let (Some(shell), Some(seat)) = (self.owner.upgrade(), self.chat_seat().cloned()) else {
            return;
        };
        let Some(text) = self.composer.update(cx, |input, cx| input.take(cx)) else {
            return;
        };
        self.drafts.remove(&seat);
        let session = self.session(cx);
        let after = self
            .chat
            .as_ref()
            .and_then(|chat| chat.conversation.as_ref())
            .map_or(0, |chat| chat.read(cx).bot_rows(cx).len());
        match shell.update(cx, |shell, cx| shell.dock_send(&seat, text.clone(), cx)) {
            Ok(()) => {
                if let Some(session) = session {
                    let pending = self.pending.entry(session).or_default();
                    pending.push(Pending { text, after });
                }
                self.set_error(None, cx);
            }
            Err(error) => {
                self.composer
                    .update(cx, |input, cx| input.set_text(text, cx));
                self.set_error(Some(error), cx);
            }
        }
        self.refresh_chat(cx);
    }

    /// Shows another of a Bot's chats, here and wherever else the Bot is open.
    pub(super) fn show_thread(
        &mut self,
        bot: &str,
        thread: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let bots = self
            .owner
            .upgrade()
            .and_then(|shell| shell.read(cx).bots.clone());
        if let Some(bots) = bots {
            bots.update(cx, |bots, cx| bots.dock_select_thread(bot, thread, cx));
        }
        self.refresh_chat(cx);
        self.focus_composer(window, cx);
    }

    fn resolve(&mut self, id: &str, action: Action, cx: &mut Context<Self>) {
        let Some(shell) = self.owner.upgrade() else {
            return;
        };
        let done = shell.update(cx, |shell, cx| {
            shell.resolve_needs_you(id, &action, Actor::User, cx)
        });
        self.set_error(done.err(), cx);
        self.refresh_chat(cx);
    }

    /// The panel's content, laid out at full size whatever the panel's is.
    pub(super) fn render_chat(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let chat = self.chat.as_ref()?;
        let tokens = tokens();
        let seat = self.seat(&chat.seat).cloned()?;
        Some(
            div()
                .id("dock-chat")
                .debug_selector(|| "dock-chat".into())
                .role(Role::Dialog)
                .aria_label(format!("Chat with {}", seat.name))
                .w(px(PANEL_WIDTH))
                .h(px(PANEL_HEIGHT))
                .flex()
                .flex_col()
                .text_color(tokens.text)
                .child(self.render_header(chat, &seat, &tokens, cx))
                .child(self.render_messages(chat, &seat, &tokens, cx))
                .children(
                    chat.waiting
                        .first()
                        .map(|item| self.render_request(chat, item, &tokens, cx)),
                )
                .child(self.render_composer(chat, &seat, &tokens, cx))
                .into_any_element(),
        )
    }

    fn render_header(
        &self,
        chat: &Chat,
        seat: &Seat,
        tokens: &Tokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let subtitle = match &seat.id {
            SeatId::Bot(id) => {
                let id = id.clone();
                let open = matches!(
                    self.menu.as_ref().map(|menu| &menu.kind),
                    Some(Kind::Threads(_))
                );
                div()
                    .id("dock-chat-threads")
                    .debug_selector(|| "dock-chat-threads".into())
                    .role(Role::Button)
                    .aria_label("Switch chat")
                    .aria_expanded(open)
                    .tab_index(0)
                    .cursor_pointer()
                    .max_w_full()
                    .ml(px(-6.))
                    .px(px(6.))
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .rounded(px(6.))
                    .text_color(tokens.muted)
                    .hover(|s| s.bg(tokens.wash).text_color(tokens.text))
                    .when(open, |d| d.bg(tokens.wash).text_color(tokens.text))
                    .focus_visible(|s| s.shadow(vec![ring(tokens)]))
                    .child(div().min_w_0().truncate().child(self.thread_label(&id, cx)))
                    .child(icon("chevron-down", 12.).text_color(tokens.muted))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let kind = Kind::Threads(id.clone());
                        this.open_menu(kind, p(48., HEADER), window, cx);
                    }))
                    .into_any_element()
            }
            SeatId::Thread(_) => div()
                .truncate()
                .text_color(tokens.muted)
                .child(seat.line(native_code_core::time::now_ms()))
                .into_any_element(),
        };
        let more = chat.seat.clone();
        div()
            .h(px(HEADER))
            .flex_shrink_0()
            .pt(px(12.))
            .pb(px(8.))
            .pl(px(16.))
            .pr(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(seat.face(34., false, tokens))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .items_start()
                    .text_size(px(13.))
                    .line_height(px(18.))
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(seat.name.clone()),
                    )
                    .child(subtitle),
            )
            .child(
                round_button("dock-chat-more", "More", "more-horizontal", false, tokens).on_click(
                    cx.listener(move |this, _, window, cx| {
                        let at: P = p(PANEL_WIDTH - 12., HEADER - 6.);
                        this.open_menu(Kind::Chat(more.clone()), at, window, cx);
                    }),
                ),
            )
            .child(
                round_button(
                    "dock-chat-pin",
                    if chat.pinned {
                        "Unpin chat"
                    } else {
                        "Keep open"
                    },
                    if chat.pinned { "pin-off" } else { "pin" },
                    chat.pinned,
                    tokens,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(chat) = &mut this.chat {
                        chat.pinned = !chat.pinned;
                    }
                    cx.notify();
                })),
            )
            .child(
                round_button("dock-chat-close", "Close chat", "x", false, tokens)
                    .on_click(cx.listener(|this, _, window, cx| this.close_chat(window, cx))),
            )
    }

    fn thread_label(&self, id: &str, cx: &App) -> String {
        self.owner
            .upgrade()
            .and_then(|shell| shell.read(cx).bots.clone())
            .and_then(|bots| {
                let bot = bots.read(cx).roster.get(id)?;
                Some(bot.thread(bot.selected_thread())?.label().to_owned())
            })
            .unwrap_or_else(|| "Main chat".into())
    }

    fn render_messages(
        &self,
        chat: &Chat,
        seat: &Seat,
        tokens: &Tokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let light = crate::theme::is_light();
        let theirs = mix(
            tokens.surface,
            rgb(seat.color()).into(),
            if light { 0.22 } else { 0.3 },
        );
        let bubble = |mine: bool| {
            div()
                .max_w(px((PANEL_WIDTH - 32.) * 0.85))
                .px(px(12.))
                .py(px(8.))
                .rounded(px(20.))
                .bg(if mine { tokens.raised } else { theirs })
                .text_size(px(14.))
                .line_height(px(22.))
        };
        let line = |mine: bool| {
            div()
                .w_full()
                .flex_shrink_0()
                .flex()
                .when(mine, |d| d.justify_end())
        };
        let now = Instant::now();
        let mut rows: Vec<AnyElement> = Vec::new();
        if chat.shortened {
            let id = chat.seat.clone();
            rows.push(
                text_button("dock-chat-earlier", "Earlier messages", tokens)
                    .self_center()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.choose(Choice::Open(id.clone()), window, cx);
                    }))
                    .into_any_element(),
            );
        }
        for message in &chat.messages {
            let at = message.at;
            rows.push(match message.side {
                Side::Mine => line(true)
                    .child(
                        bubble(true)
                            .debug_selector(move || format!("dock-message-{at}"))
                            .when(!message.text.is_empty(), |d| d.child(message.text.clone()))
                            .when(message.files > 0, |d| d.child(files(message.files, tokens))),
                    )
                    .into_any_element(),
                Side::Theirs => line(false)
                    .child(
                        bubble(false)
                            .debug_selector(move || format!("dock-message-{at}"))
                            .min_w_0()
                            .child(prose(message, now)),
                    )
                    .into_any_element(),
                Side::Error => error_line(message.text.clone(), tokens),
            });
        }
        let pending = self
            .session(cx)
            .and_then(|session| self.pending.get(&session));
        for message in pending.into_iter().flatten() {
            rows.push(
                line(true)
                    .opacity(0.6)
                    .child(bubble(true).child(message.text.clone()))
                    .into_any_element(),
            );
        }
        if chat.responding && chat.waiting.is_empty() {
            rows.push(
                line(false)
                    .child(
                        bubble(false)
                            .debug_selector(|| "dock-typing".into())
                            .h(px(38.))
                            .flex()
                            .items_center()
                            .child(typing(tokens.text)),
                    )
                    .into_any_element(),
            );
        }
        if let Some(error) = &chat.error {
            rows.push(error_line(error.clone(), tokens));
        }
        let empty = rows.is_empty();
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .id("dock-chat-messages")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&chat.scroll)
                    .child(
                        div()
                            .min_h_full()
                            .w_full()
                            .px(px(16.))
                            .pt(px(8.))
                            .pb(px(12.))
                            .flex()
                            .flex_col()
                            .justify_end()
                            .gap(px(8.))
                            .children(rows),
                    ),
            )
            .when(empty && chat.ready, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(12.))
                        .text_size(px(14.))
                        .text_color(tokens.muted)
                        .child(seat.face(64., false, tokens))
                        .child("No messages yet"),
                )
            })
            .when(chat.scroll.offset().y < px(-1.), |d| {
                d.child(paint::fade(true, 32., tokens.body))
            })
            .when(!chat.following(), |d| {
                d.child(paint::fade(false, 32., tokens.body))
            })
    }

    /// What the conversation waits on. Yes or no, and one question with set
    /// answers, are settled here; the rest opens in Native Code.
    fn render_request(
        &self,
        chat: &Chat,
        item: &needs_you::Item,
        tokens: &Tokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let answer = |label: &str, action: Action, strong: bool, cx: &mut Context<Self>| {
            let id = item.id.clone();
            let name = format!("dock-answer-{}", label.to_lowercase().replace(' ', "-"));
            pill_button(name, label, strong, tokens).on_click(cx.listener(move |this, _, _, cx| {
                this.resolve(&id, action.clone(), cx);
            }))
        };
        let question = match item.prompts.as_slice() {
            [prompt] if !prompt.multiple && !prompt.options.is_empty() => Some(prompt),
            _ => None,
        };
        let mut buttons = Vec::new();
        match item.kind {
            needs_you::Kind::Approval => {
                buttons.push(answer("Deny", Action::Deny, false, cx));
                if item.can_remember {
                    buttons.push(answer("Allow for session", Action::AllowSession, false, cx));
                }
                buttons.push(answer("Allow", Action::Allow, true, cx));
            }
            needs_you::Kind::Question | needs_you::Kind::Choice if question.is_some() => {
                for option in question.iter().flat_map(|prompt| &prompt.options) {
                    let action = if item.kind == needs_you::Kind::Choice {
                        Action::Choose(option.label.clone())
                    } else {
                        Action::Answer(vec![vec![option.label.clone()]])
                    };
                    buttons.push(answer(&option.label, action, false, cx));
                }
            }
            _ => {}
        }
        if buttons.is_empty() {
            let id = chat.seat.clone();
            buttons.push(
                pill_button(
                    "dock-answer-open".into(),
                    "Open in Native Code",
                    true,
                    tokens,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.choose(Choice::Open(id.clone()), window, cx);
                })),
            );
        }
        let title = question.map_or(&item.title, |prompt| &prompt.prompt);
        div()
            .debug_selector(|| "dock-request".into())
            .flex_shrink_0()
            .mx(px(12.))
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .rounded(px(12.))
            .bg(tokens.surface)
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .pt(px(2.))
                            .child(icon("circle-alert", 16.).text_color(tokens.waiting)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .line_clamp(3)
                                    .child(title.clone()),
                            )
                            .when(!item.summary.is_empty() && item.summary != *title, |d| {
                                d.child(
                                    div()
                                        .line_clamp(4)
                                        .text_color(tokens.muted)
                                        .child(item.summary.clone()),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .id("dock-request-answers")
                    .max_h(px(108.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(px(6.))
                    .children(buttons),
            )
    }

    fn render_composer(
        &self,
        chat: &Chat,
        seat: &Seat,
        tokens: &Tokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let input = self.composer.read(cx);
        let empty = input.content.trim().is_empty();
        let tall = input.height() > 24.;
        let stop = empty && chat.responding;
        let id = seat.id.clone();
        div()
            .debug_selector(|| "dock-composer".into())
            .flex_shrink_0()
            .mx(px(12.))
            .mt(px(8.))
            .mb(px(12.))
            .min_h(px(40.))
            .p(px(5.))
            .pl(px(14.))
            .flex()
            .items_end()
            .gap(px(8.))
            .rounded(px(if tall { 14. } else { 20. }))
            .border_1()
            .border_color(if self.typing {
                tokens.dim
            } else {
                tokens.edge_strong
            })
            .bg(tokens.surface)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .py(px(4.))
                    .child(self.composer.clone()),
            )
            .child(
                div()
                    .id("dock-send")
                    .debug_selector(|| "dock-send".into())
                    .role(Role::Button)
                    .aria_label(if stop { "Stop" } else { "Send" })
                    .tab_index(0)
                    .size(px(28.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(tokens.text)
                    .when(empty && !stop, |d| d.opacity(0.35))
                    .when(!empty || stop, |d| {
                        d.cursor_pointer().hover(|s| s.opacity(0.85))
                    })
                    .focus_visible(|s| s.border_2().border_color(tokens.dim))
                    .child(
                        icon(if stop { "stop" } else { "arrow-up" }, 16.)
                            .text_color(tokens.inverse),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.focus_composer(window, cx);
                        if !stop {
                            this.submit(cx);
                        } else if let Some(shell) = this.owner.upgrade() {
                            shell.update(cx, |shell, cx| shell.dock_stop(&id, cx));
                        }
                    })),
            )
    }
}

/// The keyboard focus ring, inside the edge so nothing clips it.
pub(super) fn ring(tokens: &Tokens) -> BoxShadow {
    BoxShadow::new(px(0.), px(0.), tokens.muted)
        .spread_radius(px(1.5))
        .inset()
}

fn round_button(
    id: &'static str,
    label: &'static str,
    path: &'static str,
    on: bool,
    tokens: &Tokens,
) -> gpui::Stateful<gpui::Div> {
    let tokens = *tokens;
    div()
        .id(id)
        .debug_selector(move || id.into())
        .group(id)
        .role(Role::Button)
        .aria_label(label)
        .tab_index(0)
        .cursor_pointer()
        .size(px(30.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .when(on, |d| d.bg(tokens.surface))
        .hover(move |s| s.bg(tokens.surface))
        .focus_visible(move |s| s.shadow(vec![ring(&tokens)]))
        .child(
            icon(path, 16.)
                .text_color(if on { tokens.text } else { tokens.muted })
                .group_hover(id, move |s| s.text_color(tokens.text)),
        )
}

fn text_button(
    id: &'static str,
    label: &'static str,
    tokens: &Tokens,
) -> gpui::Stateful<gpui::Div> {
    let tokens = *tokens;
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(Role::Button)
        .aria_label(label)
        .tab_index(0)
        .cursor_pointer()
        .px(px(10.))
        .py(px(4.))
        .rounded_full()
        .text_size(px(12.))
        .text_color(tokens.muted)
        .hover(move |s| s.bg(tokens.wash).text_color(tokens.text))
        .focus_visible(move |s| s.shadow(vec![ring(&tokens)]))
        .child(label)
}

fn pill_button(
    id: String,
    label: &str,
    strong: bool,
    tokens: &Tokens,
) -> gpui::Stateful<gpui::Div> {
    let tokens = *tokens;
    let selector = id.clone();
    div()
        .id(SharedString::from(id))
        .debug_selector(move || selector)
        .role(Role::Button)
        .aria_label(label.to_owned())
        .tab_index(0)
        .cursor_pointer()
        .max_w_full()
        .h(px(30.))
        .px(px(12.))
        .flex()
        .items_center()
        .rounded(px(8.))
        .text_size(px(13.))
        .line_height(px(18.))
        .font_weight(FontWeight::MEDIUM)
        .map(|d| {
            if strong {
                d.bg(tokens.text)
                    .text_color(tokens.inverse)
                    .hover(|s| s.opacity(0.88))
            } else {
                d.bg(tokens.control_active)
                    .text_color(tokens.text)
                    .hover(move |s| s.bg(tokens.control_active.blend(tokens.wash)))
            }
        })
        .focus_visible(move |s| s.shadow(vec![ring(&tokens)]))
        .child(div().min_w_0().truncate().child(label.to_owned()))
}

fn error_line(text: SharedString, tokens: &Tokens) -> AnyElement {
    div()
        .debug_selector(|| "dock-error".into())
        .flex_shrink_0()
        .text_size(px(13.))
        .line_height(px(18.))
        .text_color(tokens.danger)
        .child(text)
        .into_any_element()
}

fn files(count: usize, tokens: &Tokens) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(13.))
        .text_color(tokens.muted)
        .child(icon("file-text", 14.).text_color(tokens.muted))
        .child(if count == 1 {
            "1 file".to_owned()
        } else {
            format!("{count} files")
        })
}

/// Three dots that hop in turn while an answer is on its way.
fn typing(color: Hsla) -> impl IntoElement {
    crate::pulse::looping(
        "dock-typing",
        Duration::from_secs(1),
        crate::pulse::Rate::Smooth,
        move |fraction| {
            div()
                .flex()
                .gap(px(4.))
                .children((0..3).map(|index| {
                    let up = seats::hop(fraction - index as f32 * 0.15);
                    div()
                        .relative()
                        .top(px(-3. * up))
                        .size(px(6.))
                        .rounded_full()
                        .bg(color.opacity(0.45 + 0.4 * up))
                }))
                .into_any()
        },
    )
}

fn prose(message: &Message, now: Instant) -> AnyElement {
    let at = message.at;
    let mut body = div().min_w_0().flex().flex_col();
    for (index, row) in message.rows.iter().enumerate() {
        let part = match &row.part {
            markdown::Part::Code { fence, lines } => div()
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .px(px(10.))
                .py(px(8.))
                .rounded(px(10.))
                .bg(content(0.08))
                .child(markdown::code_lines(fence, lines.clone(), None, "", false))
                .into_any_element(),
            _ => markdown::body(
                row,
                format!("dock-md-{at}-{index}").into(),
                markdown::Tone::Reply,
                None,
                now,
            ),
        };
        body = body.child(
            div()
                .min_w_0()
                .flex()
                .pt(px(if index == 0 { 0. } else { row.gap }))
                .pl(px(row.indent.saturating_sub(1) as f32 * 18.))
                .when(row.quote > 0, |d| {
                    d.pl(px(10.)).border_l_2().border_color(content(0.25))
                })
                .when(row.indent > 0, |d| {
                    d.child(
                        div()
                            .w(px(18.))
                            .flex_shrink_0()
                            .text_color(content(0.7))
                            .child(row.marker.clone().unwrap_or_default()),
                    )
                })
                .child(div().flex_1().min_w_0().child(part)),
        );
    }
    body.into_any_element()
}
