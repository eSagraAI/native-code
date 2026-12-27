//! The "Needs you" page: every request waiting on the user, grouped by Bot or
//! thread on the left, with the selected one answerable on the right.
//!
//! It only shows a snapshot. The shell owns the board and resolves items where
//! they live; `ask_user`, Vault and provider questions are answered with the
//! same cards the conversation uses.

use crate::{
    conversation::interaction::{InteractionCard, Resolved, request_for},
    interaction_ui,
    primitives::{option_index_for_key, option_keycap},
    questions::{Answered, KeptOpen, QuestionCard},
    shell::DismissMenu,
    theme::*,
    tokens::space,
};
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    KeyDownEvent, MouseButton, Role, ScrollHandle, SharedString, Subscription, Window, div,
    prelude::*, px,
};
use native_code_core::{
    agent::{Question, QuestionItem, QuestionOption},
    needs_you::{Action, Item, Kind, Source, age_label},
};

const LIST_WIDTH: f32 = 340.;
const DETAIL_WIDTH: f32 = 720.;

pub(crate) enum Event {
    Close,
    /// Jump to the thread or Bot chat of this session.
    Open(i64),
    Resolve {
        id: String,
        action: Action,
    },
    /// An embedded card answered its request itself.
    Resolved(String),
    /// The user is working on a timed provider question.
    KeepOpen {
        session: i64,
        request: String,
    },
}

/// The card answering the selected item, kept while it stays selected so typed
/// text survives updates.
enum Embedded {
    Broker(Entity<InteractionCard>),
    Provider(Entity<QuestionCard>),
}

impl Embedded {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self {
            Self::Broker(card) => card.focus_handle(cx),
            Self::Provider(card) => card.focus_handle(cx),
        }
    }
}

pub(crate) struct NeedsYou {
    /// In the board's grouped order.
    items: Vec<Item>,
    loaded: bool,
    selected: Option<String>,
    embedded: Option<(String, Embedded, Vec<Subscription>)>,
    error: Option<String>,
    focus: FocusHandle,
    list_scroll: ScrollHandle,
    narrow: bool,
}

impl EventEmitter<Event> for NeedsYou {}

impl Focusable for NeedsYou {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn kind_icon(kind: Kind) -> &'static str {
    match kind {
        Kind::Approval => "alert-circle",
        Kind::Question => "message-square",
        Kind::Choice => "check-circle-2",
        Kind::Secret => "square-lock",
    }
}

fn project_name(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
}

/// A provider question rebuilt for its card.
fn question(item: &Item) -> Question {
    Question {
        id: item.request_id.clone(),
        title: String::new(),
        items: item
            .prompts
            .iter()
            .map(|prompt| QuestionItem {
                id: prompt.id.clone(),
                prompt: prompt.prompt.clone(),
                multiple: prompt.multiple,
                allow_custom: prompt.allow_custom,
                options: prompt
                    .options
                    .iter()
                    .map(|option| QuestionOption {
                        id: option.label.clone(),
                        label: option.label.clone(),
                        description: option.description.clone(),
                    })
                    .collect(),
            })
            .collect(),
        auto_resolve_at: None,
    }
}

impl NeedsYou {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        Self {
            items: Vec::new(),
            loaded: false,
            selected: None,
            embedded: None,
            error: None,
            focus: cx.focus_handle(),
            list_scroll: ScrollHandle::new(),
            narrow: false,
        }
    }

    fn index_of(&self, id: &str) -> Option<usize> {
        self.items.iter().position(|item| item.id == id)
    }

    fn selected_item(&self) -> Option<&Item> {
        let id = self.selected.as_deref()?;
        self.items.iter().find(|item| item.id == id)
    }

    /// Shows a new snapshot. An answered selection moves to its neighbour.
    pub(crate) fn set_items(&mut self, items: Vec<Item>, loaded: bool, cx: &mut Context<Self>) {
        let previous = self.selected.as_deref().and_then(|id| self.index_of(id));
        self.items = items;
        self.loaded = loaded;
        let kept = self
            .selected
            .as_deref()
            .is_some_and(|id| self.index_of(id).is_some());
        if !kept {
            let next = previous
                .unwrap_or(0)
                .min(self.items.len().saturating_sub(1));
            self.selected = self.items.get(next).map(|item| item.id.clone());
            self.error = None;
        }
        self.embed(cx);
        cx.notify();
    }

    pub(crate) fn set_error(&mut self, error: String, cx: &mut Context<Self>) {
        self.error = Some(error);
        cx.notify();
    }

    fn select(&mut self, id: String, cx: &mut Context<Self>) {
        if self.selected.as_ref() != Some(&id) {
            self.selected = Some(id);
            self.error = None;
            self.embed(cx);
        }
        cx.notify();
    }

    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let count = self.items.len();
        if count == 0 {
            return;
        }
        let current = self.selected.as_deref().and_then(|id| self.index_of(id));
        let next = match current {
            Some(index) if forward => (index + 1).min(count - 1),
            Some(index) => index.saturating_sub(1),
            None => 0,
        };
        self.list_scroll.scroll_to_item(next);
        self.select(self.items[next].id.clone(), cx);
    }

    /// Builds the card for the selected item, if it is answered with one.
    fn embed(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.selected_item().cloned() else {
            self.embedded = None;
            return;
        };
        if self
            .embedded
            .as_ref()
            .is_some_and(|(id, ..)| id == &item.id)
        {
            return;
        }
        self.embedded = match (item.source, item.kind) {
            (Source::AskUser | Source::Vault, _) => {
                request_for(item.origin.session, &item.request_id).map(|request| {
                    let card = cx.new(|cx| {
                        let mut card = InteractionCard::new(request, 1, cx);
                        card.hold_focus();
                        card
                    });
                    let id = item.id.clone();
                    let resolved = cx.subscribe(&card, move |_, _, _: &Resolved, cx| {
                        cx.emit(Event::Resolved(id.clone()));
                    });
                    (item.id.clone(), Embedded::Broker(card), vec![resolved])
                })
            }
            (Source::Provider, Kind::Question) => {
                let card = cx.new(|cx| {
                    let mut card = QuestionCard::new(question(&item), cx);
                    card.hold_focus();
                    card
                });
                let id = item.id.clone();
                let answered = cx.subscribe(&card, move |_, _, reply: &Answered, cx| {
                    cx.emit(Event::Resolve {
                        id: id.clone(),
                        action: reply
                            .answers
                            .clone()
                            .map_or(Action::Dismiss, Action::Answer),
                    });
                });
                let kept = cx.subscribe(&card, |_, _, _: &KeptOpen, _| {});
                Some((
                    item.id.clone(),
                    Embedded::Provider(card),
                    vec![answered, kept],
                ))
            }
            _ => None,
        };
    }

    fn resolve(&mut self, action: Action, cx: &mut Context<Self>) {
        if let Some(id) = self.selected.clone() {
            self.error = None;
            cx.emit(Event::Resolve { id, action });
        }
    }

    fn open_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(item) = self.selected_item() {
            cx.emit(Event::Open(item.origin.session));
        }
    }

    fn keep_open(&mut self, cx: &mut Context<Self>) {
        if let Some(item) = self.selected_item()
            && item.source == Source::Provider
            && item.kind == Kind::Question
        {
            cx.emit(Event::KeepOpen {
                session: item.origin.session,
                request: item.request_id.clone(),
            });
        }
    }

    /// The list's keys. A focused card or field keeps its own.
    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let modifiers = &event.keystroke.modifiers;
        if !self.focus.is_focused(window)
            || modifiers.platform
            || modifiers.control
            || modifiers.alt
        {
            return;
        }
        let key = event.keystroke.key.as_str();
        let Some(item) = self.selected_item().cloned() else {
            return;
        };
        match key {
            "up" | "k" => self.step(false, cx),
            "down" | "j" => self.step(true, cx),
            "o" => self.open_selected(cx),
            "enter" => match &self.embedded {
                Some((_, card, _)) => window.focus(&card.focus_handle(cx), cx),
                // Never grant on Enter: approvals and replies take their key.
                None => return,
            },
            "a" if item.kind == Kind::Approval => self.resolve(Action::Allow, cx),
            "s" if item.kind == Kind::Approval && item.can_remember => {
                self.resolve(Action::AllowSession, cx)
            }
            "d" if item.kind == Kind::Approval => self.resolve(Action::Deny, cx),
            _ if item.kind == Kind::Choice => {
                let reply = option_index_for_key(key)
                    .filter(|_| key.chars().all(|c| c.is_ascii_digit()))
                    .and_then(|ix| item.prompts.first()?.options.get(ix))
                    .map(|option| option.label.clone());
                match reply {
                    Some(reply) => self.resolve(Action::Choose(reply), cx),
                    None => return,
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Escape steps back: from a card to the list, from the list out.
    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus.is_focused(window) {
            cx.emit(Event::Close);
        } else {
            window.focus(&self.focus, cx);
        }
    }

    fn row(&self, item: &Item, now: u64, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.selected.as_ref() == Some(&item.id);
        let id = item.id.clone();
        let selector = item.id.clone();
        let tone = match item.kind {
            Kind::Approval => status_warn(),
            Kind::Secret => status_warn(),
            _ => picked_accent(),
        };
        div()
            .id(SharedString::from(format!("needs-you-row-{}", item.id)))
            .debug_selector(move || format!("needs-you-row-{selector}"))
            .role(Role::ListItem)
            .aria_label(format!("{}: {}", item.kind.label(), item.title))
            .aria_selected(selected)
            .cursor_pointer()
            .relative()
            .flex()
            .items_start()
            .gap(px(10.))
            .mx(px(8.))
            .mb(px(2.))
            .px(px(10.))
            .py(px(9.))
            .rounded(px(11.))
            .border_1()
            .border_color(content(if selected { 0.16 } else { 0. }))
            .bg(content(if selected { 0.075 } else { 0. }))
            .when(selected, |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(10.))
                        .bottom(px(10.))
                        .w(px(2.))
                        .rounded_full()
                        .bg(tone),
                )
            })
            .when(!selected, |d| d.hover(|s| s.bg(content(0.045))))
            .child(interaction_ui::icon_tile(kind_icon(item.kind), tone, 26.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .font_weight(if selected {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(content(if selected { 1. } else { 0.86 }))
                            .child(item.title.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .text_size(px(11.))
                            .line_height(px(15.))
                            .text_color(content(0.44))
                            .child(item.kind.label())
                            .when(!item.origin.project.trim().is_empty(), |d| {
                                d.child(div().size(px(2.5)).rounded_full().bg(content(0.28)))
                                    .child(
                                        div()
                                            .min_w(px(0.))
                                            .truncate()
                                            .child(project_name(&item.origin.project).to_owned()),
                                    )
                            }),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .pt(px(1.))
                    .text_size(px(10.5))
                    .text_color(content(0.42))
                    .child(age_label(item.since_ms, now)),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus, cx);
                this.select(id.clone(), cx);
            }))
            .into_any_element()
    }

    fn group_header(item: &Item, count: usize) -> AnyElement {
        let bot = item.origin.bot.is_some();
        let project = project_name(&item.origin.project).to_owned();
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(18.))
            .pt(px(14.))
            .pb(px(6.))
            .child(icon(if bot { "chatting" } else { "folder-01" }, 13.).text_color(content(0.45)))
            .child(
                div()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(content(0.72))
                    .child(item.group_label().to_owned()),
            )
            .child(
                div()
                    .min_w(px(0.))
                    .flex_1()
                    .truncate()
                    .text_size(px(11.))
                    .text_color(content(0.35))
                    .child(if bot { "Bot".to_owned() } else { project }),
            )
            .child(interaction_ui::pill(count.to_string(), content(0.55)))
            .into_any_element()
    }

    fn list(&self, now: u64, cx: &mut Context<Self>) -> AnyElement {
        let mut children: Vec<AnyElement> = Vec::new();
        let mut group = None;
        for item in &self.items {
            let key = item.group_key();
            if group.as_ref() != Some(&key) {
                let count = self
                    .items
                    .iter()
                    .filter(|other| other.group_key() == key)
                    .count();
                children.push(Self::group_header(item, count));
                group = Some(key);
            }
            children.push(self.row(item, now, cx));
        }
        div()
            .id("needs-you-list")
            .role(Role::List)
            .when(self.narrow, |d| {
                d.w_full()
                    .flex_shrink_0()
                    .max_h(px(200.))
                    .border_b_1()
                    .border_color(content(0.07))
            })
            .when(!self.narrow, |d| {
                d.w(px(LIST_WIDTH))
                    .flex_shrink_0()
                    .h_full()
                    .border_r_1()
                    .border_color(content(0.07))
            })
            .overflow_y_scroll()
            .track_scroll(&self.list_scroll)
            .flex()
            .flex_col()
            .pb(px(12.))
            .children(children)
            .into_any_element()
    }

    fn approval_body(&self, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .when(!item.summary.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(interaction_ui::section_label("COMMAND OR ACTION"))
                        .child(
                            div()
                                .id("needs-you-detail-text")
                                .role(Role::Label)
                                .aria_label(item.summary.clone())
                                .max_h(px(320.))
                                .overflow_y_scroll()
                                .rounded(px(11.))
                                .border_1()
                                .border_color(content(0.08))
                                .bg(content(0.025))
                                .px(px(12.))
                                .py(px(10.))
                                .font_family(crate::fonts::mono())
                                .text_size(px(12.))
                                .line_height(px(18.))
                                .text_color(content(0.82))
                                .child(item.summary.clone()),
                        ),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::SM + 2.))
                    .child(
                        interaction_ui::button(
                            "needs-you-allow",
                            "Allow once",
                            interaction_ui::ButtonKind::Primary,
                            false,
                        )
                        .child(interaction_ui::hint_keycap("A", true))
                        .on_click(cx.listener(|this, _, _, cx| this.resolve(Action::Allow, cx)))
                        .on_key_down(cx.listener(
                            |this, event: &KeyDownEvent, _, cx| {
                                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                    cx.stop_propagation();
                                    this.resolve(Action::Allow, cx);
                                }
                            },
                        )),
                    )
                    .when(item.can_remember, |d| {
                        d.child(
                            interaction_ui::button(
                                "needs-you-session",
                                "Allow for this session",
                                interaction_ui::ButtonKind::Secondary,
                                false,
                            )
                            .child(interaction_ui::hint_keycap("S", false))
                            .on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.resolve(Action::AllowSession, cx)
                                }),
                            )
                            .on_key_down(cx.listener(
                                |this, event: &KeyDownEvent, _, cx| {
                                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                        cx.stop_propagation();
                                        this.resolve(Action::AllowSession, cx);
                                    }
                                },
                            )),
                        )
                    })
                    .child(
                        interaction_ui::button(
                            "needs-you-deny",
                            "Deny",
                            interaction_ui::ButtonKind::Destructive,
                            false,
                        )
                        .child(interaction_ui::hint_keycap("D", false))
                        .on_click(cx.listener(|this, _, _, cx| this.resolve(Action::Deny, cx)))
                        .on_key_down(cx.listener(
                            |this, event: &KeyDownEvent, _, cx| {
                                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                    cx.stop_propagation();
                                    this.resolve(Action::Deny, cx);
                                }
                            },
                        )),
                    ),
            )
            .into_any_element()
    }

    fn choice_body(&self, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let options = item
            .prompts
            .first()
            .map(|prompt| prompt.options.clone())
            .unwrap_or_default();
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .when(!item.summary.is_empty(), |d| {
                d.child(
                    div()
                        .id("needs-you-detail-text")
                        .max_h(px(280.))
                        .overflow_y_scroll()
                        .text_size(px(13.))
                        .line_height(px(20.))
                        .text_color(content(0.75))
                        .child(item.summary.clone()),
                )
            })
            .child(div().flex().flex_col().gap(px(5.)).children(
                options.into_iter().enumerate().map(|(ix, option)| {
                    let reply = option.label.clone();
                    let key = option_keycap(ix).to_string();
                    interaction_ui::option_row(interaction_ui::OptionRow {
                        id: ("needs-you-choice", ix).into(),
                        debug: Some(format!("needs-you-choice-{ix}").into()),
                        label: option.label.clone().into(),
                        description: (!option.description.is_empty())
                            .then(|| option.description.clone().into()),
                        keycap: Some(key),
                        selected: false,
                        highlighted: false,
                        multiple: false,
                        disabled: false,
                        aria: Role::Button,
                    })
                    .tab_index(0)
                    .focus(crate::primitives::focus_ring)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.resolve(Action::Choose(reply.clone()), cx)
                    }))
                    .on_key_down(cx.listener(
                        move |this, event: &KeyDownEvent, _, cx| {
                            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                cx.stop_propagation();
                                let reply = option.label.clone();
                                this.resolve(Action::Choose(reply), cx);
                            }
                        },
                    ))
                }),
            ))
            .child(
                div().flex().child(
                    interaction_ui::button(
                        "needs-you-dismiss",
                        "Dismiss",
                        interaction_ui::ButtonKind::Quiet,
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.resolve(Action::Dismiss, cx)))
                    .on_key_down(cx.listener(
                        |this, event: &KeyDownEvent, _, cx| {
                            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                cx.stop_propagation();
                                this.resolve(Action::Dismiss, cx);
                            }
                        },
                    )),
                ),
            )
            .into_any_element()
    }

    fn detail(&self, item: &Item, now: u64, cx: &mut Context<Self>) -> AnyElement {
        let origin = &item.origin;
        let who = match &origin.bot {
            Some(bot) if bot.name != origin.title => format!("{} · {}", bot.name, origin.title),
            _ => origin.title.clone(),
        };
        let waited = match age_label(item.since_ms, now).as_str() {
            "now" => "just now".to_owned(),
            age => format!("waiting {age}"),
        };
        let context = [
            who,
            project_name(&origin.project).to_owned(),
            native_code_core::engines::harness_label(&origin.provider),
            waited,
        ]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        let tone = match item.kind {
            Kind::Approval | Kind::Secret => status_warn(),
            _ => picked_accent(),
        };
        let body = match (&self.embedded, item.kind) {
            (Some((id, card, _)), _) if id == &item.id => match card {
                Embedded::Broker(card) => card.clone().into_any_element(),
                Embedded::Provider(card) => card.clone().into_any_element(),
            },
            (_, Kind::Approval) => self.approval_body(item, cx),
            (_, Kind::Choice) => self.choice_body(item, cx),
            _ => div()
                .text_size(px(12.5))
                .text_color(content(0.5))
                .child("This request can only be answered in its thread.")
                .into_any_element(),
        };
        let pad = if self.narrow { 16. } else { 28. };
        div()
            .id("needs-you-detail")
            .debug_selector(|| "needs-you-detail".into())
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .overflow_y_scroll()
            .px(px(pad))
            .py(px(if self.narrow { 16. } else { 22. }))
            .child(
                div()
                    .w_full()
                    .max_w(px(DETAIL_WIDTH))
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(12.))
                            .child(interaction_ui::icon_tile(kind_icon(item.kind), tone, 34.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .line_height(px(14.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(content(0.48))
                                                    .child(item.kind.label().to_uppercase()),
                                            )
                                            .child(interaction_ui::pill(
                                                "Waiting for you",
                                                crate::status::State::NeedsYou.tone(),
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(18.))
                                            .line_height(px(24.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(content(0.98))
                                            .child(item.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .line_height(px(17.))
                                            .text_color(content(0.48))
                                            .child(context),
                                    ),
                            )
                            .child(
                                interaction_ui::button(
                                    "needs-you-open",
                                    "Open thread",
                                    interaction_ui::ButtonKind::Secondary,
                                    false,
                                )
                                .child(interaction_ui::hint_keycap("O", false))
                                .on_click(cx.listener(|this, _, _, cx| this.open_selected(cx)))
                                .on_key_down(cx.listener(
                                    |this, event: &KeyDownEvent, _, cx| {
                                        if matches!(event.keystroke.key.as_str(), "enter" | "space")
                                        {
                                            cx.stop_propagation();
                                            this.open_selected(cx);
                                        }
                                    },
                                )),
                            ),
                    )
                    .child(
                        div()
                            .capture_any_mouse_down(
                                cx.listener(|this, _, _, cx| this.keep_open(cx)),
                            )
                            .child(body),
                    )
                    .when_some(self.error.clone(), |d, error| {
                        d.child(interaction_ui::error_line("needs-you-error", error))
                    }),
            )
            .into_any_element()
    }

    fn placeholder(
        id: &'static str,
        glyph: &'static str,
        title: &'static str,
        detail: &'static str,
    ) -> AnyElement {
        div()
            .id(id)
            .debug_selector(move || id.into())
            .role(Role::Status)
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .px(px(24.))
            .text_center()
            .child(interaction_ui::icon_tile(glyph, picked_accent(), 48.))
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(content(0.94))
                    .child(title),
            )
            .child(
                div()
                    .max_w(px(380.))
                    .text_size(px(12.5))
                    .line_height(px(18.))
                    .text_color(content(0.48))
                    .child(detail),
            )
            .into_any_element()
    }
}

impl Render for NeedsYou {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.narrow = window.viewport_size().width < px(900.);
        let now = native_code_core::time::now_ms();
        let count = self.items.len();
        let body = if let Some(item) = self.selected_item().cloned() {
            div()
                .flex_1()
                .min_h(px(0.))
                .flex()
                .when(self.narrow, |d| d.flex_col())
                .child(self.list(now, cx))
                .child(self.detail(&item, now, cx))
                .into_any_element()
        } else if self.loaded {
            Self::placeholder(
                "needs-you-empty",
                "check-circle-2",
                "Nothing needs you",
                "Approvals, questions, secret requests and suggested replies from every thread and Bot show up here.",
            )
        } else {
            Self::placeholder(
                "needs-you-loading",
                "clock",
                "Checking every thread and Bot…",
                "Gathering what is waiting for your answer.",
            )
        };
        div()
            .id("needs-you")
            .debug_selector(|| "needs-you".into())
            .key_context("NeedsYou")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_action(cx.listener(|this, _: &DismissMenu, window, cx| {
                this.dismiss(window, cx);
                cx.stop_propagation();
            }))
            // A card's Escape would cancel its request; here it only steps back.
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    this.dismiss(window, cx);
                    cx.stop_propagation();
                }
                this.keep_open(cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if !this.focus.contains_focused(window, cx) {
                        window.focus(&this.focus, cx);
                    }
                }),
            )
            .size_full()
            .flex()
            .flex_col()
            .bg(pane_fill())
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(px(10.))
                    .px(px(18.))
                    .py(px(12.))
                    .border_b_1()
                    .border_color(content(0.07))
                    .child(crate::interaction_ui::icon_tile(
                        "alert-circle",
                        crate::status::State::NeedsYou.tone(),
                        26.,
                    ))
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(0.98))
                            .child("Needs you"),
                    )
                    .when(count > 0, |d| {
                        d.child(crate::interaction_ui::pill(
                            count.to_string(),
                            crate::status::State::NeedsYou.tone(),
                        ))
                    })
                    .child(div().flex_1())
                    .when(count > 0, |d| {
                        d.child(
                            div()
                                .text_size(px(11.))
                                .line_height(px(16.))
                                .text_color(content(0.38))
                                .child(if self.narrow {
                                    "↑↓ move · Enter answer · Esc close"
                                } else {
                                    "↑↓ move · Enter answer · O open thread · Esc close"
                                }),
                        )
                    }),
            )
            .child(body)
    }
}
