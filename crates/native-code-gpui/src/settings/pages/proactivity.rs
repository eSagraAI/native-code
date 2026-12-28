//! Settings → Proactivity: the master switch, topic filters, the follow-up
//! board (pending/history), notice hours and level, sources and the agent
//! selection. The page emits settings and board actions to the shell; the Bot
//! manager is the single writer of the persisted policy and board.
use crate::{
    settings::{
        BotSetting, SettingsEvent, SettingsView,
        widgets::{
            self, Tone, card, empty, mark, note, secondary_button, secondary_icon_button, switch,
        },
    },
    theme::*,
};
use gpui::{AnyElement, Context, FontWeight, Role, SharedString, div, prelude::*, px, rgb};
use native_code_core::proactivity::{
    Board, NoticeLevel, Notices, Proposal, Settings, Source, Status, Topic,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ProactivityTab {
    #[default]
    Topics,
    Following,
    Notices,
    Sources,
}

impl ProactivityTab {
    fn id(self) -> &'static str {
        match self {
            Self::Topics => "topics",
            Self::Following => "following",
            Self::Notices => "notices",
            Self::Sources => "sources",
        }
    }
    fn parse(value: &str) -> Self {
        match value {
            "following" => Self::Following,
            "notices" => Self::Notices,
            "sources" => Self::Sources,
            _ => Self::Topics,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum FollowingTab {
    #[default]
    Pending,
    History,
}

impl FollowingTab {
    fn id(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::History => "history",
        }
    }
    fn parse(value: &str) -> Self {
        if value == "history" {
            Self::History
        } else {
            Self::Pending
        }
    }
}

/// Page-local UI state. The policy and board live in `SettingsContext`.
#[derive(Default)]
pub(crate) struct ProactivityState {
    tab: ProactivityTab,
    following_tab: FollowingTab,
    /// `None` lists every agent; `Some(id)` filters to one.
    agent_filter: Option<String>,
    clear_confirm: bool,
}

impl ProactivityState {
    /// Settings search jumps straight to the tab that holds the revealed row.
    pub(crate) fn reveal(&mut self, setting: &str) {
        self.clear_confirm = false;
        match setting {
            "proactivity-enabled"
            | "proactivity-topics"
            | "proactivity-topic-deadlines"
            | "proactivity-topic-replies"
            | "proactivity-topic-next-steps"
            | "proactivity-topic-ideas" => self.tab = ProactivityTab::Topics,
            "proactivity-following" => self.tab = ProactivityTab::Following,
            "proactivity-notices"
            | "proactivity-notices-enabled"
            | "proactivity-notices-from"
            | "proactivity-notices-to"
            | "proactivity-level" => self.tab = ProactivityTab::Notices,
            "proactivity-sources"
            | "proactivity-source-chats"
            | "proactivity-source-memory"
            | "proactivity-source-email"
            | "proactivity-source-automations" => self.tab = ProactivityTab::Sources,
            "proactivity-agents" | "proactivity-lead" => self.tab = ProactivityTab::Topics,
            _ => {}
        }
    }
    pub(crate) fn reset_transient(&mut self) {
        self.clear_confirm = false;
    }
}

fn topic_icon(topic: Topic) -> &'static str {
    match topic {
        Topic::Deadlines => "clock",
        Topic::Replies => "message-square",
        Topic::NextSteps => "chart-square",
        Topic::Ideas => "sparkles",
    }
}
fn topic_tint(topic: Topic) -> gpui::Hsla {
    match topic {
        Topic::Deadlines => rgb(0xf59e0b).into(),
        Topic::Replies => rgb(0x2dd4bf).into(),
        Topic::NextSteps => rgb(0x60a5fa).into(),
        Topic::Ideas => rgb(0xd946ef).into(),
    }
}

impl SettingsView {
    pub(super) fn proactivity_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let settings = self.ctx.proactivity.clone();
        let board = self.ctx.proactivity_board.clone();
        let live_bots: Vec<BotSetting> = self
            .ctx
            .bots
            .iter()
            .filter(|bot| !bot.archived)
            .cloned()
            .collect();
        if self.proactivity.agent_filter.as_deref().is_some_and(|id| {
            !self.ctx.bots.iter().any(|bot| bot.id == id)
                && !board
                    .pending
                    .iter()
                    .chain(board.history.iter())
                    .any(|item| item.agent_id == id)
        }) {
            self.proactivity.agent_filter = None;
        }
        let mut page: Vec<AnyElement> = Vec::new();
        page.push(self.proactivity_master(&settings, cx));
        if settings.enabled && settings.agents(&proactivity_roster(&live_bots)).is_empty() {
            page.push(
                div()
                    .pt_4()
                    .child(widgets::notice(
                        "settings-proactivity-no-agent",
                        Tone::Warn,
                        "Turn on at least one agent below so Proactivity has someone to run it.",
                        None,
                    ))
                    .into_any_element(),
            );
        }
        let tab = self.proactivity.tab;
        page.push(
            div()
                .pt_5()
                .pb_4()
                .child(self.segmented(
                    "proactivity-tabs",
                    "Proactivity sections",
                    tab.id(),
                    &[
                        ("topics", "Topics"),
                        ("following", "Following"),
                        ("notices", "Notices"),
                        ("sources", "Sources"),
                    ],
                    cx,
                    |this, value, cx| {
                        this.proactivity.tab = ProactivityTab::parse(value);
                        this.proactivity.clear_confirm = false;
                        cx.notify();
                    },
                ))
                .into_any_element(),
        );
        match tab {
            ProactivityTab::Topics => page.push(self.proactivity_topics(&settings, cx)),
            ProactivityTab::Following => {
                page.push(self.proactivity_following(&board, &settings, cx))
            }
            ProactivityTab::Notices => page.push(self.proactivity_notices(&settings, cx)),
            ProactivityTab::Sources => page.push(self.proactivity_sources(&settings, cx)),
        }
        page.push(self.proactivity_agents(&settings, &live_bots, cx));
        page.push(self.proactivity_privacy());
        page
    }

    fn proactivity_emit(&mut self, mut next: Settings, cx: &mut Context<Self>) {
        next.notices.normalize();
        self.ctx.proactivity = next.clone();
        cx.emit(SettingsEvent::Proactivity(Box::new(next)));
        cx.notify();
    }

    fn proactivity_master(&self, settings: &Settings, cx: &mut Context<Self>) -> AnyElement {
        let on = settings.enabled;
        div()
            .debug_selector(|| "settings-proactivity-master".into())
            .child(
        card()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .py_4()
                    .child(
                        div()
                            .size(px(38.))
                            .flex_shrink_0()
                            .rounded(px(11.))
                            .bg(widgets::accent(0.16))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon("sparkles", 18.).text_color(widgets::accent(1.))),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .text_size(px(13.5))
                                    .line_height(px(19.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(content(0.95))
                                    .child("Proactivity"),
                            )
                            .child(
                                div()
                                    .mt(px(2.))
                                    .text_size(px(12.))
                                    .line_height(px(17.))
                                    .text_color(content(0.45))
                                    .child(
                                        "Your agents can write to you on their own with a question, a heads-up or a draft.",
                                    ),
                            ),
                    )
                    .child(
                        switch(
                            SharedString::from("toggle-proactivity-enabled"),
                            "Proactivity",
                            on,
                            false,
                        )
                        .debug_selector(|| "settings-toggle-proactivity-enabled".into())
                        .on_click(cx.listener(|this, _, _, cx| {
                            let mut next = this.ctx.proactivity.clone();
                            next.enabled = !next.enabled;
                            this.proactivity_emit(next, cx);
                        })),
                    ),
            )
            )
            .into_any_element()
    }

    fn proactivity_topics(&self, settings: &Settings, cx: &mut Context<Self>) -> AnyElement {
        let mut rows: Vec<AnyElement> = Vec::new();
        for (ix, topic) in Topic::ALL.into_iter().enumerate() {
            let on = settings.topics.enabled(topic);
            let id: &'static str = match topic {
                Topic::Deadlines => "proactivity-topic-deadlines",
                Topic::Replies => "proactivity-topic-replies",
                Topic::NextSteps => "proactivity-topic-next-steps",
                Topic::Ideas => "proactivity-topic-ideas",
            };
            let toggle = switch(
                SharedString::from(format!("toggle-{id}")),
                topic.label(),
                on,
                false,
            )
            .debug_selector(move || format!("settings-toggle-{id}"))
            .on_click(cx.listener(move |this, _, _, cx| {
                let mut next = this.ctx.proactivity.clone();
                let value = !next.topics.enabled(topic);
                next.topics.set(topic, value);
                this.proactivity_emit(next, cx);
            }))
            .into_any_element();
            rows.push(
                self.row_with(
                    Some(id),
                    ix == 0,
                    Some(
                        mark(icon(topic_icon(topic), 16.).text_color(topic_tint(topic)))
                            .into_any_element(),
                    ),
                    topic.label(),
                    Some(SharedString::from(topic.example())),
                    vec![toggle],
                ),
            );
        }
        self.lead(rows)
    }

    fn proactivity_following(
        &self,
        board: &Board,
        settings: &Settings,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let filter = self.proactivity.agent_filter.clone();
        let list_tab = self.proactivity.following_tab;
        let mut agents: Vec<(String, String)> = self
            .ctx
            .bots
            .iter()
            .map(|bot| (bot.id.clone(), bot.name.clone()))
            .collect();
        for item in board.pending.iter().chain(board.history.iter()) {
            if !agents.iter().any(|(id, _)| id == &item.agent_id) {
                agents.push((item.agent_id.clone(), item.agent_id.clone()));
            }
        }
        let agent_name = |id: &str| {
            agents
                .iter()
                .find(|(candidate, _)| candidate == id)
                .map_or_else(|| id.to_owned(), |(_, name)| name.clone())
        };
        let mut filter_options: Vec<(String, SharedString, Option<AnyElement>)> =
            vec![(String::new(), SharedString::from("All agents"), None)];
        for (id, name) in &agents {
            filter_options.push((id.clone(), SharedString::from(name.clone()), None));
        }
        let filter_value = filter.clone().unwrap_or_default();
        let header = div()
            .relative()
            .child(self.reveal_probe("proactivity-following"))
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_4()
            .py_3()
            .border_b_1()
            .border_color(content(0.05))
            .child(div().flex_1().min_w(px(140.)).child(self.segmented(
                "proactivity-following-tabs",
                "Follow-up lists",
                list_tab.id(),
                &[("pending", "Pending"), ("history", "History")],
                cx,
                |this, value, cx| {
                    this.proactivity.following_tab = FollowingTab::parse(value);
                    this.proactivity.clear_confirm = false;
                    cx.notify();
                },
            )))
            .child(self.select(
                "proactivity-agent-filter",
                "Filter by agent",
                &filter_value,
                filter_options,
                Some(190.),
                cx,
                |this, value, cx| {
                    this.proactivity.agent_filter = (!value.is_empty()).then_some(value);
                    this.proactivity.clear_confirm = false;
                    cx.notify();
                },
            ));
        let items: Vec<&Proposal> = match list_tab {
            FollowingTab::Pending => board.pending_for(filter.as_deref()),
            FollowingTab::History => board.history_for(filter.as_deref()),
        };
        let has_items = !items.is_empty();
        let clear = secondary_button("proactivity-clear", "Clear", false, !has_items)
            .debug_selector(|| "proactivity-clear".into())
            .when(has_items, |d| {
                d.on_click(cx.listener(|this, _, _, cx| {
                    this.proactivity.clear_confirm = !this.proactivity.clear_confirm;
                    cx.notify();
                }))
            })
            .into_any_element();
        let header = header.child(clear);
        let scope = filter
            .as_deref()
            .map(agent_name)
            .unwrap_or_else(|| "all agents".into());
        let mut children: Vec<AnyElement> = vec![header.into_any_element()];
        if self.proactivity.clear_confirm && has_items {
            let (pending, history) = match list_tab {
                FollowingTab::Pending => (true, false),
                FollowingTab::History => (false, true),
            };
            let list_name = match list_tab {
                FollowingTab::Pending => "pending follow-ups",
                FollowingTab::History => "history",
            };
            let agent = filter.clone();
            let action = crate::bots::ProactivityAction::Clear {
                agent: agent.clone(),
                pending,
                history,
            };
            children.push(
                widgets::confirm(
                    format!("Clear {list_name} for {scope}? This cannot be undone."),
                    vec![
                        secondary_button("proactivity-clear-cancel", "Cancel", false, false)
                            .debug_selector(|| "proactivity-clear-cancel".into())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.proactivity.clear_confirm = false;
                                cx.notify();
                            }))
                            .into_any_element(),
                        secondary_button("proactivity-clear-confirm", "Clear", true, false)
                            .debug_selector(|| "proactivity-clear-confirm".into())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let removed = this.ctx.proactivity_board.clear(
                                    agent.as_deref(),
                                    pending,
                                    history,
                                );
                                if removed > 0 {
                                    cx.emit(SettingsEvent::ProactivityAction(action.clone()));
                                }
                                this.proactivity.clear_confirm = false;
                                cx.notify();
                            }))
                            .into_any_element(),
                    ],
                )
                .into_any_element(),
            );
        }
        if items.is_empty() {
            let (icon_path, title, hint) = match list_tab {
                FollowingTab::Pending => (
                    "inbox-hi",
                    if filter.is_some() {
                        "Nothing pending for this agent"
                    } else {
                        "Nothing pending"
                    },
                    "Questions, heads-ups and drafts from your agents land here for review.",
                ),
                FollowingTab::History => (
                    "archive",
                    if filter.is_some() {
                        "No history for this agent"
                    } else {
                        "No history yet"
                    },
                    "Follow-ups you finish or dismiss stay here for reference.",
                ),
            };
            let empty_selector = format!("proactivity-empty-{}", list_tab.id());
            children.push(
                div()
                    .debug_selector(move || empty_selector.clone())
                    .child(empty(icon_path, title, Some(hint.into()), None))
                    .into_any_element(),
            );
        } else {
            for (ix, item) in items.into_iter().enumerate() {
                children.push(self.proactivity_item(ix, item, &agent_name(&item.agent_id), cx));
            }
        }
        let _ = settings;
        card().children(children).into_any_element()
    }

    fn proactivity_item(
        &self,
        ix: usize,
        item: &Proposal,
        agent_name: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pending = item.status == Status::Pending;
        let item_id = item.id.clone();
        let open_id = item.id.clone();
        let done_id = item.id.clone();
        let dismiss_id = item.id.clone();
        let mut controls: Vec<AnyElement> = Vec::new();
        if pending {
            controls.push(
                secondary_icon_button(
                    SharedString::from(format!("proactivity-done-{}", item.id)),
                    "Mark done",
                    "check",
                    14.,
                    false,
                    false,
                )
                .debug_selector({
                    let selector = format!("proactivity-done-{}", item.id);
                    move || selector.clone()
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    let id = done_id.clone();
                    let now = native_code_core::time::now_ms();
                    if this.ctx.proactivity_board.complete(&id, now).is_some() {
                        cx.emit(SettingsEvent::ProactivityAction(
                            crate::bots::ProactivityAction::Complete(id),
                        ));
                    }
                    cx.notify();
                }))
                .into_any_element(),
            );
            controls.push(
                secondary_icon_button(
                    SharedString::from(format!("proactivity-dismiss-{}", item.id)),
                    "Dismiss",
                    "close",
                    14.,
                    false,
                    false,
                )
                .debug_selector({
                    let selector = format!("proactivity-dismiss-{}", item.id);
                    move || selector.clone()
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    let id = dismiss_id.clone();
                    let now = native_code_core::time::now_ms();
                    if this.ctx.proactivity_board.dismiss(&id, now).is_some() {
                        cx.emit(SettingsEvent::ProactivityAction(
                            crate::bots::ProactivityAction::Dismiss(id),
                        ));
                    }
                    cx.notify();
                }))
                .into_any_element(),
            );
        }
        controls.push(
            secondary_icon_button(
                SharedString::from(format!("proactivity-open-{}", item.id)),
                "Open in chat",
                "chevron-right",
                14.,
                false,
                false,
            )
            .debug_selector({
                let selector = format!("proactivity-open-{}", item.id);
                move || selector.clone()
            })
            .on_click(cx.listener(move |_this, _, _, cx| {
                let id = open_id.clone();
                cx.emit(SettingsEvent::ProactivityOpen(id));
                cx.notify();
            }))
            .into_any_element(),
        );
        let meta = div()
            .text_size(px(11.))
            .line_height(px(16.))
            .text_color(content(0.42))
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(6.))
            .child(div().text_color(content(0.6)).child(agent_name.to_owned()))
            .child("·")
            .child(item.topic.label())
            .when(!item.source.is_empty(), |d| {
                d.child("·").child(
                    div()
                        .min_w_0()
                        .max_w(px(340.))
                        .truncate()
                        .child(item.source.clone()),
                )
            })
            .when(!pending, |d| d.child("·").child(item.status.label()));
        div()
            .id(SharedString::from(format!("proactivity-item-{item_id}")))
            .debug_selector({
                let selector = format!("proactivity-item-{}", item.id);
                move || selector.clone()
            })
            .role(Role::ListItem)
            .aria_label(format!(
                "{} · {} · {}",
                item.title,
                agent_name,
                item.topic.label()
            ))
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(14.))
            .gap_y_2()
            .px_4()
            .py(px(12.))
            .when(ix > 0, |d| d.border_t_1().border_color(content(0.05)))
            .child(
                mark(icon(topic_icon(item.topic), 16.).text_color(topic_tint(item.topic)))
                    .into_any_element(),
            )
            .child(
                div()
                    .min_w(px(180.))
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(19.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.95))
                            .child(item.title.clone()),
                    )
                    .when(!item.detail.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(12.))
                                .line_height(px(17.))
                                .text_color(content(0.55))
                                .line_clamp(3)
                                .child(item.detail.clone()),
                        )
                    })
                    .child(meta),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .children(controls),
            )
            .into_any_element()
    }

    fn proactivity_notices(&self, settings: &Settings, cx: &mut Context<Self>) -> AnyElement {
        let notices = &settings.notices;
        let on = notices.enabled;
        let toggle = switch(
            SharedString::from("toggle-proactivity-notices"),
            "Notify me",
            on,
            false,
        )
        .debug_selector(|| "settings-toggle-proactivity-notices".into())
        .on_click(cx.listener(|this, _, _, cx| {
            let mut next = this.ctx.proactivity.clone();
            next.notices.enabled = !next.notices.enabled;
            this.proactivity_emit(next, cx);
        }))
        .into_any_element();
        let timezone = format!(
            "Local time · {}",
            native_code_core::proactivity::timezone_label()
        );
        let level = self.segmented(
            "proactivity-level",
            "Notice level",
            notices.level.id(),
            &[
                ("quiet", "Quiet"),
                ("normal", "Normal"),
                ("frequent", "Frequent"),
            ],
            cx,
            |this, value, cx| {
                let Some(level) = NoticeLevel::parse(value) else {
                    return;
                };
                let mut next = this.ctx.proactivity.clone();
                next.notices.level = level;
                this.proactivity_emit(next, cx);
            },
        );
        let from = self.proactivity_time(true, notices, on, cx);
        let to = self.proactivity_time(false, notices, on, cx);
        let rows = vec![
            self.row_with(
                Some("proactivity-notices-enabled"),
                true,
                None,
                "Notify me",
                Some(SharedString::from(timezone)),
                vec![toggle],
            ),
            self.row(
                Some("proactivity-notices-from"),
                false,
                "Send notices from",
                None,
                vec![from],
            )
            .into_any_element(),
            self.row(
                Some("proactivity-notices-to"),
                false,
                "Send notices until",
                None,
                vec![to],
            )
            .into_any_element(),
            self.row(
                Some("proactivity-level"),
                false,
                "Notice level",
                Some(SharedString::from(notices.level.description())),
                vec![level],
            ),
        ];
        let _ = settings;
        card().children(rows).into_any_element()
    }

    fn proactivity_time(
        &self,
        start: bool,
        notices: &Notices,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let value = if start { &notices.from } else { &notices.to };
        let end = if start { "from" } else { "to" };
        let step = |direction: &'static str,
                    label: &'static str,
                    delta: i32,
                    cx: &mut Context<Self>|
         -> AnyElement {
            let selector = format!("proactivity-{end}-{direction}");
            let aria = if delta < 0 {
                "30 minutes earlier"
            } else {
                "30 minutes later"
            };
            secondary_button(SharedString::from(selector.clone()), label, false, false)
                .aria_label(format!("Send notices {aria}"))
                .debug_selector(move || selector.clone())
                .when(!enabled, |d| d.opacity(0.45))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let mut next = this.ctx.proactivity.clone();
                    next.notices = next.notices.nudged(start, delta);
                    this.proactivity_emit(next, cx);
                }))
                .into_any_element()
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .when(!enabled, |d| d.opacity(0.6))
            .child(step("earlier", "−", -30, cx))
            .child(
                div()
                    .font_features(crate::right_panel::tabular())
                    .text_size(px(12.5))
                    .text_color(content(0.95))
                    .child(value.clone()),
            )
            .child(step("later", "+", 30, cx))
            .into_any_element()
    }

    fn proactivity_sources(&self, settings: &Settings, cx: &mut Context<Self>) -> AnyElement {
        let rows = Source::ALL
            .iter()
            .enumerate()
            .map(|(ix, source)| {
                let source = *source;
                let on = settings.sources.enabled(source);
                let id: &'static str = match source {
                    Source::Chats => "proactivity-source-chats",
                    Source::Memory => "proactivity-source-memory",
                    Source::Email => "proactivity-source-email",
                    Source::Automations => "proactivity-source-automations",
                };
                let icon_path = match source {
                    Source::Chats => "chat",
                    Source::Memory => "file-text",
                    Source::Email => "inbox-hi",
                    Source::Automations => "zap",
                };
                let toggle = switch(
                    SharedString::from(format!("toggle-{id}")),
                    source.label(),
                    on,
                    false,
                )
                .debug_selector(move || format!("settings-toggle-{id}"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let mut next = this.ctx.proactivity.clone();
                    let value = !next.sources.enabled(source);
                    next.sources.set(source, value);
                    this.proactivity_emit(next, cx);
                }))
                .into_any_element();
                self.row_with(
                    Some(id),
                    ix == 0,
                    Some(mark(icon(icon_path, 15.).text_color(content(0.75))).into_any_element()),
                    source.label(),
                    Some(SharedString::from(source.description())),
                    vec![toggle],
                )
            })
            .collect::<Vec<_>>();
        let mut rows = rows;
        rows.push(
            div()
                .border_t_1()
                .border_color(content(0.05))
                .child(note(
                    "Permissions are inherited from each Bot. Proactivity never grants new access.",
                ))
                .into_any_element(),
        );
        self.lead(rows)
    }

    fn proactivity_agents(
        &self,
        settings: &Settings,
        bots: &[BotSetting],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lead = settings.lead.clone();
        let lead_name = lead
            .as_deref()
            .and_then(|id| bots.iter().find(|bot| bot.id == id))
            .map_or("No agent selected", |bot| bot.name.as_str());
        let mut children: Vec<AnyElement> = Vec::new();
        if bots.is_empty() {
            children.push(
                empty(
                    "bot",
                    "No agents yet",
                    Some("Create a Bot first; Proactivity writes through your Bots.".into()),
                    None,
                )
                .into_any_element(),
            );
        } else {
            let mut options: Vec<(String, SharedString, Option<AnyElement>)> = Vec::new();
            if lead.is_none() {
                options.push((String::new(), SharedString::from("Choose an agent"), None));
            }
            for bot in bots {
                options.push((bot.id.clone(), SharedString::from(bot.name.clone()), None));
            }
            let selected = lead.clone().unwrap_or_default();
            let select = self.select(
                "proactivity-lead",
                "Lead agent",
                &selected,
                options,
                Some(210.),
                cx,
                |this, value, cx| {
                    if value.trim().is_empty() {
                        return;
                    }
                    let mut next = this.ctx.proactivity.clone();
                    next.set_lead(&value);
                    this.proactivity_emit(next, cx);
                },
            );
            children.push(self.row(
                Some("proactivity-lead"),
                true,
                "Lead agent",
                Some(SharedString::from(format!(
                    "Coordinates checks and wins duplicate proposals. Current lead: {lead_name}."
                ))),
                vec![select],
            ));
            let members: Vec<&BotSetting> = bots
                .iter()
                .filter(|bot| lead.as_deref() != Some(bot.id.as_str()))
                .collect();
            if members.is_empty() && bots.len() == 1 {
                children.push(
                    div()
                        .border_t_1()
                        .border_color(content(0.05))
                        .child(note(
                            "Add another Bot to include more agents beside the lead.",
                        ))
                        .into_any_element(),
                );
            }
            for bot in members {
                let on = settings.is_selected(&bot.id);
                let bot_id = bot.id.clone();
                let ai = format!("proactivity-agent-{}", bot.id);
                let toggle = switch(
                    SharedString::from(format!("toggle-{ai}")),
                    format!("Include {} in Proactivity", bot.name),
                    on,
                    false,
                )
                .debug_selector({
                    let selector = format!("settings-toggle-{ai}");
                    move || selector.clone()
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    let id = bot_id.clone();
                    let mut next = this.ctx.proactivity.clone();
                    let on = !next.is_selected(&id);
                    next.set_agent(&id, on);
                    this.proactivity_emit(next, cx);
                }))
                .into_any_element();
                children.push(
                    self.row_with(
                        None,
                        false,
                        Some(
                            div()
                                .size(px(22.))
                                .flex_shrink_0()
                                .rounded_full()
                                .child(crate::bots::avatar::avatar(
                                    &bot.mascot,
                                    bot.color,
                                    "idle",
                                    22.,
                                    true,
                                ))
                                .into_any_element(),
                        ),
                        bot.name.clone(),
                        Some(SharedString::from(if on {
                            "Also proposes follow-ups under the lead's coordination."
                        } else {
                            "Not included in Proactivity."
                        })),
                        vec![toggle],
                    ),
                );
            }
        }
        div()
            .pt(px(30.))
            .child(
                widgets::group_title(
                    "Agents",
                    Some(SharedString::from(
                        "Who may write to you. The lead coordinates the rest; every proposal shows which agent sent it.",
                    )),
                    None,
                ),
            )
            .child(card().children(children))
            .into_any_element()
    }

    fn proactivity_privacy(&self) -> AnyElement {
        div()
            .debug_selector(|| "settings-proactivity-privacy".into())
            .pt_6()
            .px_1()
            .flex()
            .items_start()
            .gap_2()
            .child(
                icon("shield", 14.)
                    .text_color(content(0.35))
                    .mt(px(1.)),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .text_size(px(11.5))
                    .line_height(px(17.))
                    .text_color(content(0.42))
                    .child(
                        "Your agents' model providers review short excerpts of the selected messages, which may use part of your plan or credits. Cost budgets, redaction, quiet hours and notice limits still apply, and Proactivity never grants new permissions.",
                    ),
            )
            .into_any_element()
    }
}

/// Cheap roster view for the local "agents empty" check: only ids and archive
/// state matter, so the page owns no full Bot list.
fn proactivity_roster(bots: &[BotSetting]) -> native_code_core::bot::Roster {
    let mut roster = native_code_core::bot::Roster::default();
    roster.bots = bots
        .iter()
        .map(|bot| native_code_core::bot::Bot {
            id: bot.id.clone(),
            archived: bot.archived,
            ..Default::default()
        })
        .collect();
    roster
}
