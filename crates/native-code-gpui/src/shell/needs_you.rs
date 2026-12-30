//! The app's side of "Needs you": gathers what every chat, broker and Bot is
//! waiting on into one board, resolves items where they live, and serves the
//! `inbox.*` actions. The model and its rules are `native_code_core::needs_you`.

use super::*;
use crate::{
    bots::BotCards,
    needs_you::{Event, NeedsYou},
    notifications::{approvals::SessionInputs, delivery},
};
use native_code_core::agent::Decision;
use native_code_core::{
    needs_you::{
        self as model, Action, Actor, Board, BotRef, Filter, Item, Kind, Origin, PendingCard,
        Source,
    },
    vault::RequestDecision,
};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// How often the brokers, which send no events, are read while the window is
/// active; hidden windows fall back to a slow safety poll.
const POLL: Duration = Duration::from_millis(2000);
const HIDDEN_POLL: Duration = Duration::from_secs(5);
/// How long the stored rows of a Bot chat that is not in memory stay good.
const STORED_CARDS_TTL: Duration = Duration::from_secs(60);
/// How often an open view redraws so its ages stay current.
const AGE_TICK: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(super) struct State {
    pub(super) board: Board,
    pub(super) view: Option<Entity<NeedsYou>>,
    /// The last known choices of each Bot chat, by session.
    cards: HashMap<i64, Vec<PendingCard>>,
    /// What each stored chat looked like when its choices were last read.
    cards_seen: HashMap<i64, (u64, u64, u64)>,
    cards_read: Option<Instant>,
    cards_revision: u64,
    reading: bool,
    /// Project and harness of Bot chats never opened, so the store is asked once.
    unopened: HashMap<i64, (String, String)>,
    /// Every Bot chat has been read once, so an empty board means empty.
    loaded: bool,
    /// Items that appear from now on are news; the ones found at launch are not.
    primed: bool,
    aged: Option<Instant>,
    poll: Option<gpui::Task<()>>,
}

impl State {
    pub(super) fn loaded(&self) -> bool {
        self.loaded && self.board.ready()
    }
}

impl Shell {
    pub(super) fn start_needs_you(&mut self, cx: &mut Context<Self>) {
        self.refresh_needs_you(cx);
        self.needs_you.poll = Some(cx.spawn(async move |this, cx| {
            loop {
                let active = this
                    .update(cx, |this, _| this.window_active)
                    .unwrap_or(false);
                cx.background_executor()
                    .timer(if active { POLL } else { HIDDEN_POLL })
                    .await;
                if this
                    .update(cx, |this, cx| this.refresh_needs_you(cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    pub(super) fn needs_you_count(&self) -> usize {
        self.needs_you.board.len()
    }

    /// Whether the user is looking at the inbox, so a toast would repeat it.
    pub(super) fn needs_you_on_screen(&self) -> bool {
        self.window_active
            && self.settings.is_none()
            && self.active_app_view == Some(app_views::AppView::NeedsYou)
    }

    /// Threads needing input, for the Dock and taskbar badge: the chats with an
    /// open request plus whatever the board holds beyond them.
    pub(super) fn needs_you_badge(&self, snapshots: &[SessionInputs]) -> usize {
        delivery::dock_badge_count(
            snapshots
                .iter()
                .filter_map(|s| Some((s.session_id.parse().ok()?, !s.pending.is_empty())))
                .chain(
                    self.needs_you
                        .board
                        .items()
                        .iter()
                        .map(|item| (item.origin.session, true)),
                ),
        )
    }

    /// Who a session belongs to. `None` for one this app knows nothing about.
    fn needs_you_origin(&self, session: i64, cx: &App) -> Option<Origin> {
        let chat = self.notification_chat(session, cx);
        let chat = chat.as_ref().map(|view| view.read(cx));
        let summary = chat
            .map(|chat| &chat.summary)
            .or_else(|| self.session_summaries.get(&session))?;
        let bot = self
            .bots
            .as_ref()
            .and_then(|bots| bots.read(cx).needs_you_bot(session));
        let title = match &bot {
            Some((bot, true)) => bot.name.clone(),
            _ => chat.map_or_else(|| summary.title.clone(), |c| c.display_title().to_owned()),
        };
        Some(Origin {
            session,
            title,
            project: summary.cwd.clone(),
            provider: summary.provider.clone(),
            bot: bot.map(|(bot, _)| bot),
        })
    }

    fn collect_needs_you(&mut self, cx: &mut Context<Self>) -> Vec<Item> {
        let mut items = Vec::new();
        for view in self.notification_chats(cx) {
            let chat = view.read(cx);
            let (approvals, questions) = chat.needs_you_inputs(cx);
            if approvals.is_empty() && questions.is_empty() {
                continue;
            }
            let Some(origin) = self.needs_you_origin(chat.summary.id, cx) else {
                continue;
            };
            items.extend(
                approvals
                    .iter()
                    .map(|approval| Item::approval(origin.clone(), approval)),
            );
            items.extend(
                questions
                    .iter()
                    .map(|question| Item::question(origin.clone(), question)),
            );
        }
        for ask in native_code_core::interact::ask_service().pending_requests() {
            if let Some(origin) = self.needs_you_origin(ask.session, cx) {
                items.push(Item::ask(origin, &ask));
            }
        }
        if let Some(vault) = native_code_core::vault::global() {
            for request in vault.pending_requests() {
                if let Some(origin) = self.needs_you_origin(request.session, cx) {
                    items.push(Item::secret(origin, &request));
                }
            }
        }
        self.collect_bot_cards(&mut items, cx);
        items
    }

    fn collect_bot_cards(&mut self, items: &mut Vec<Item>, cx: &mut Context<Self>) {
        let Some(bots) = self.bots.clone() else {
            self.needs_you.loaded = true;
            return;
        };
        let (live, stored) = bots.read(cx).needs_you_cards(cx);
        let revision = bots.read(cx).cards_revision;
        let stale = self.needs_you.cards_revision != revision
            || self
                .needs_you
                .cards_read
                .is_none_or(|at| at.elapsed() >= STORED_CARDS_TTL)
            || stored
                .iter()
                .any(|(_, session)| !self.needs_you.cards.contains_key(session));
        let mut bots: Vec<(BotRef, i64, Vec<PendingCard>)> = Vec::new();
        for BotCards {
            bot,
            session,
            cards,
        } in live
        {
            // Remembered, so a chat leaving memory does not flicker.
            self.needs_you.cards.insert(session, cards.clone());
            self.needs_you.cards_seen.remove(&session);
            bots.push((bot, session, cards));
        }
        for (bot, session) in &stored {
            if let Some(cards) = self.needs_you.cards.get(session) {
                bots.push((bot.clone(), *session, cards.clone()));
            }
        }
        for (bot, session, cards) in bots {
            let Some(mut origin) = self.needs_you_origin(session, cx).or_else(|| {
                // A Bot whose chat was never opened has no summary yet.
                if !self.needs_you.unopened.contains_key(&session) {
                    let summary = crate::runtime::read_store(&self.store)
                        .lock()
                        .ok()
                        .and_then(|store| store.bot_session(session).ok().flatten())?;
                    self.needs_you
                        .unopened
                        .insert(session, (summary.cwd, summary.provider));
                }
                let (project, provider) = self.needs_you.unopened.get(&session)?.clone();
                Some(Origin {
                    session,
                    title: bot.name.clone(),
                    project,
                    provider,
                    bot: None,
                })
            }) else {
                continue;
            };
            origin.bot = Some(bot);
            items.extend(cards.iter().map(|card| Item::card(origin.clone(), card)));
        }
        if !stale {
            self.needs_you.loaded = true;
        } else if stored.is_empty() {
            self.needs_you.cards_revision = revision;
            self.needs_you.cards_read = Some(Instant::now());
            self.needs_you.loaded = true;
        } else if !self.needs_you.reading {
            self.read_stored_cards(stored, revision, cx);
        }
    }

    /// Reads the choices of Bot chats that are not in memory, off the UI thread.
    fn read_stored_cards(
        &mut self,
        stored: Vec<(BotRef, i64)>,
        revision: u64,
        cx: &mut Context<Self>,
    ) {
        self.needs_you.reading = true;
        let store = self.store.clone();
        let seen = self.needs_you.cards_seen.clone();
        let work = cx.background_executor().spawn(async move {
            let mut found = Vec::new();
            for (_, session) in stored {
                // Hold the store only for one query at a time: decoding every
                // stored history under one guard starved all other readers.
                let reader = crate::runtime::read_store(&store);
                let revision = match reader.lock() {
                    Ok(db) => db.bot_work_revision(session).ok().flatten(),
                    Err(_) => {
                        found.push((session, None, Vec::new()));
                        continue;
                    }
                };
                if revision.is_some() && seen.get(&session) == revision.as_ref() {
                    continue;
                }
                let rows = match reader.lock() {
                    Ok(db) => db.load(session).map(|transcript| transcript.rows),
                    Err(_) => {
                        // Contention is transient: clear the revision so the
                        // next refresh retries instead of caching empty cards.
                        found.push((session, None, Vec::new()));
                        continue;
                    }
                };
                let cards = rows
                    .map(|rows| model::pending_cards(&rows))
                    .unwrap_or_default();
                found.push((session, revision, cards));
            }
            found
        });
        cx.spawn(async move |this, cx| {
            let found = work.await;
            let _ = this.update(cx, |this, cx| {
                for (session, revision, cards) in found {
                    this.needs_you.cards.insert(session, cards);
                    match revision {
                        Some(revision) => this.needs_you.cards_seen.insert(session, revision),
                        None => this.needs_you.cards_seen.remove(&session),
                    };
                }
                this.needs_you.cards_read = Some(Instant::now());
                this.needs_you.cards_revision = revision;
                this.needs_you.reading = false;
                this.needs_you.loaded = true;
                this.refresh_needs_you(cx);
            });
        })
        .detach();
    }

    /// Re-reads every source and publishes what changed. Cheap when nothing
    /// did: the view and the chrome are only redrawn on a new revision.
    pub(crate) fn refresh_needs_you(&mut self, cx: &mut Context<Self>) {
        let was_loaded = self.needs_you.loaded();
        let items = self.collect_needs_you(cx);
        let delta = self
            .needs_you
            .board
            .sync(items, native_code_core::time::now_ms());
        let loaded = self.needs_you.loaded();
        if self.needs_you.primed {
            for id in &delta.added {
                self.announce_needs_you(id, cx);
            }
        }
        self.needs_you.primed |= loaded;
        let aged = self.needs_you.view.is_some()
            && self
                .needs_you
                .aged
                .is_none_or(|at| at.elapsed() >= AGE_TICK);
        if delta.changed || loaded != was_loaded || aged {
            self.publish_needs_you(cx);
        }
    }

    fn publish_needs_you(&mut self, cx: &mut Context<Self>) {
        self.needs_you.aged = Some(Instant::now());
        if let Some(view) = self.needs_you.view.clone() {
            let items: Vec<Item> = self
                .needs_you
                .board
                .ordered()
                .into_iter()
                .cloned()
                .collect();
            let loaded = self.needs_you.loaded();
            view.update(cx, |view, cx| view.set_items(items, loaded, cx));
        }
        self.invalidate_chrome(cx);
        cx.notify();
    }

    /// The toast and cue for a request the conversation pipeline does not
    /// announce: provider approvals and questions already do.
    fn announce_needs_you(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(item) = self.needs_you.board.get(id) else {
            return;
        };
        if item.source == Source::Provider {
            return;
        }
        let session = item.origin.session;
        let body = format!("{}: {}", item.kind.label(), item.title);
        let summary = self
            .notification_chat(session, cx)
            .map(|view| view.read(cx).summary.clone())
            .or_else(|| self.session_summaries.get(&session).cloned());
        if let Some(summary) = summary {
            self.deliver_session_notice(
                &summary,
                "agentInput",
                &body,
                Some(crate::sound::Cue::Input),
                cx,
            );
        }
    }

    /// Takes `action` on an item where it lives, as its own card would.
    pub(crate) fn resolve_needs_you(
        &mut self,
        id: &str,
        action: &Action,
        actor: Actor,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let item = self
            .needs_you
            .board
            .get(id)
            .cloned()
            .ok_or("That request is no longer waiting for an answer.")?;
        model::authorize(&item, action, actor)?;
        let session = item.origin.session;
        let request = item.request_id.clone();
        const GONE: &str = "The agent is no longer waiting for this.";
        match (item.source, item.kind) {
            (Source::Provider, Kind::Approval) => {
                let decision = match action {
                    Action::Allow => Decision::Allow,
                    Action::AllowSession => Decision::Session,
                    _ => Decision::Deny,
                };
                let chat = self.notification_chat(session, cx).ok_or(GONE)?;
                if !chat.update(cx, |chat, cx| {
                    chat.decide_notification_request(&request, decision, cx)
                }) {
                    return Err(GONE.into());
                }
            }
            (Source::Provider, _) => {
                let answers = match action {
                    Action::Answer(answers) => Some(answers.clone()),
                    _ => None,
                };
                let chat = self.notification_chat(session, cx).ok_or(GONE)?;
                if !chat.update(cx, |chat, cx| chat.answer_question(&request, answers, cx)) {
                    return Err(GONE.into());
                }
            }
            (Source::AskUser, _) => {
                use native_code_core::interact::{AskDecision, ask_service};
                let decision = match action {
                    Action::Answer(answers) => AskDecision::Answer {
                        answers: answers.clone(),
                    },
                    _ => AskDecision::Cancel,
                };
                ask_service().resolve_request(&request, decision)?;
            }
            (Source::Vault, _) => {
                native_code_core::vault::global()
                    .ok_or("The vault service is unavailable.")?
                    .resolve_request(&request, RequestDecision::Deny)?;
            }
            (Source::ChatCard, _) => {
                let bot = item.origin.bot.as_ref().ok_or(GONE)?.id.clone();
                let bots = self.bots.clone().ok_or(GONE)?;
                match action {
                    Action::Choose(reply) => {
                        bots.update(cx, |bots, cx| bots.needs_you_choose(&bot, reply, cx));
                        // The reply answers every card of that chat.
                        self.needs_you.cards.remove(&session);
                    }
                    _ => {
                        bots.update(cx, |bots, cx| {
                            bots.needs_you_dismiss_card(&bot, session, &request, cx)
                        })?;
                        if let Some(cards) = self.needs_you.cards.get_mut(&session) {
                            cards.retain(|card| card.id != request);
                        }
                    }
                }
            }
        }
        self.needs_you_resolved(id, cx);
        Ok(())
    }

    /// Drops an answered item at once, ahead of the next read of its source.
    pub(super) fn needs_you_resolved(&mut self, id: &str, cx: &mut Context<Self>) {
        self.needs_you.board.resolve(id);
        self.publish_needs_you(cx);
    }

    /// `inbox.list` and `inbox.resolve`. `caller` is the asking session, or
    /// zero for an external client, which sees everything.
    pub(crate) fn needs_you_api(
        &mut self,
        caller: i64,
        action: &str,
        input: &Value,
        cx: &mut Context<Self>,
    ) -> Result<Value, String> {
        self.refresh_needs_you(cx);
        let may_grant = self.workspace.preferences.inbox_agent_grants;
        let items = self.needs_you.board.items();
        let bots = self.bots.as_ref().map(|bots| bots.read(cx));
        // What the caller sees, and which of it is the caller itself.
        let mut visible = HashSet::new();
        let mut own = HashSet::new();
        for item in items {
            let session = item.origin.session;
            let as_bot = bots.and_then(|bots| bots.needs_you_visible_to(caller, item));
            let seen = caller == 0
                || as_bot.unwrap_or_else(|| {
                    self.session_summaries.get(&caller).is_some_and(|summary| {
                        native_code_core::files::path_key(&summary.cwd)
                            == native_code_core::files::path_key(&item.origin.project)
                    })
                });
            if seen {
                visible.insert(item.id.clone());
            }
            if bots.is_some_and(|bots| bots.needs_you_is_self(caller, session)) {
                own.insert(item.id.clone());
            }
        }
        let actor = |item: &Item| Actor::Agent {
            session: if own.contains(&item.id) {
                item.origin.session
            } else {
                caller
            },
            may_grant,
        };
        match action {
            "inbox.list" => Ok(model::list_json(
                &self.needs_you.board,
                &Filter::parse(input)?,
                actor,
                native_code_core::time::now_ms(),
                |item| visible.contains(&item.id),
            )),
            "inbox.resolve" => {
                let id = input["id"].as_str().ok_or("Provide id, from inbox.list")?;
                let item = self
                    .needs_you
                    .board
                    .get(id)
                    .filter(|item| visible.contains(&item.id))
                    .ok_or("That request is not waiting, or is outside your scope.")?;
                let action = model::parse_action(item, input)?;
                let actor = actor(item);
                self.resolve_needs_you(id, &action, actor, cx)?;
                Ok(json!({"id": id, "action": action.id(), "resolved": true}))
            }
            _ => Err("Unknown inbox action".into()),
        }
    }

    /// Debug-only screenshot fixture: open the interactions preview with its
    /// composer surfaces and seed the sessions the inbox and questions show.
    #[cfg(debug_assertions)]
    pub(crate) fn seed_interactions_fixture(
        &mut self,
        parent: i64,
        approval: i64,
        question: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(chat) = self.ensure_session(parent, cx) {
            chat.update(cx, |chat, cx| chat.fixture_preview_running(cx));
        }
        if let Some(chat) = self.ensure_session(approval, cx) {
            chat.update(cx, |chat, cx| chat.fixture_preview_approval(cx));
        }
        if let Some(chat) = self.ensure_session(question, cx) {
            chat.update(cx, |chat, cx| chat.fixture_preview_question(cx));
        }
        self.refresh_needs_you(cx);
        self.activate_session(parent, window, cx);
    }

    pub(crate) fn open_needs_you(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prepare_app_view(window, cx);
        if self.needs_you.view.is_none() {
            let view = cx.new(NeedsYou::new);
            self.app_view_events.push(cx.subscribe_in(
                &view,
                window,
                |this, view, event: &Event, window, cx| match event {
                    Event::Close => this.close_app_view(window, cx),
                    Event::Open(session) => {
                        this.open_notice_target(delivery::Target::Session(*session), cx)
                    }
                    Event::Resolve { id, action } => {
                        if let Err(error) = this.resolve_needs_you(id, action, Actor::User, cx) {
                            view.update(cx, |view, cx| view.set_error(error, cx));
                        }
                    }
                    Event::Resolved(id) => this.needs_you_resolved(id, cx),
                    Event::KeepOpen { session, request } => {
                        if let Some(chat) = this.notification_chat(*session, cx) {
                            chat.update(cx, |chat, cx| chat.keep_question_open(request, cx));
                        }
                    }
                },
            ));
            self.needs_you.view = Some(view);
        }
        self.refresh_needs_you(cx);
        self.publish_needs_you(cx);
        self.show_app_view(app_views::AppView::NeedsYou, window, cx);
    }

    /// Opens the inbox from the floating dock, bringing the window forward.
    pub(super) fn dock_open_needs_you(&mut self, cx: &mut Context<Self>) {
        let Some(handle) = self.window_handle else {
            return;
        };
        let entity = cx.entity();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                crate::tray::show(window);
                window.activate_window();
                entity.update(cx, |shell, cx| {
                    shell.window_visible = true;
                    shell.open_needs_you(window, cx);
                });
            });
        });
    }

    #[cfg(test)]
    pub(crate) fn needs_you_for_test(&self) -> (Vec<Item>, Option<Entity<NeedsYou>>) {
        (
            self.needs_you.board.items().to_vec(),
            self.needs_you.view.clone(),
        )
    }
}
