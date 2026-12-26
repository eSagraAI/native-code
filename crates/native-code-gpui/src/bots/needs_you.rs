//! The Bots' side of "Needs you": whose a session is, which suggested replies
//! are still open in their chats, and answering or dismissing them.

use super::*;
use native_code_core::needs_you::{BotRef, Item, PendingCard, pending_cards};

/// One Bot chat's open choices.
pub(crate) struct BotCards {
    pub bot: BotRef,
    pub session: i64,
    pub cards: Vec<PendingCard>,
}

fn bot_ref(bot: &Bot) -> BotRef {
    BotRef {
        id: bot.id.clone(),
        name: bot.name.clone(),
    }
}

impl Bots {
    /// The Bot a session works for, and whether it is that Bot's own chat.
    /// Its habit runs and the threads it launched count as its work.
    pub(crate) fn needs_you_bot(&self, session: i64) -> Option<(BotRef, bool)> {
        let bots = &self.roster.bots;
        if let Some(bot) = bots.iter().find(|m| m.session_id == Some(session)) {
            return Some((bot_ref(bot), true));
        }
        bots.iter()
            .find(|m| {
                m.habit_sessions.contains(&session)
                    || m.launches.iter().any(|l| l.session_id == session)
            })
            .map(|bot| (bot_ref(bot), false))
    }

    /// Open choices of the Bot chats in memory, and the sessions of the other
    /// Bots, whose rows only the store can answer for.
    pub(crate) fn needs_you_cards(&self, cx: &App) -> (Vec<BotCards>, Vec<(BotRef, i64)>) {
        let mut loaded = Vec::new();
        let mut stored = Vec::new();
        if !self.prefs.bots {
            return (loaded, stored);
        }
        for bot in self.roster.bots.iter().filter(|m| !m.archived) {
            let Some(session) = bot.session_id else {
                continue;
            };
            let chat = self
                .chats
                .get(&bot.id)
                .map(|chat| chat.read(cx))
                .filter(|chat| chat.bot_history_ready());
            match chat {
                Some(chat) => loaded.push(BotCards {
                    bot: bot_ref(bot),
                    session,
                    cards: pending_cards(chat.bot_rows(cx)),
                }),
                None => stored.push((bot_ref(bot), session)),
            }
        }
        (loaded, stored)
    }

    /// Sends a suggested reply, as picking it in the chat does.
    pub(crate) fn needs_you_choose(&mut self, bot: &str, reply: &str, cx: &mut Context<Self>) {
        self.card_action(bot, &serde_json::json!({"type":"choice","text":reply}), cx);
    }

    /// Retires a card without replying. A chat in memory is patched in place;
    /// otherwise the stored row is rewritten off the UI thread.
    pub(crate) fn needs_you_dismiss_card(
        &mut self,
        bot_id: &str,
        session: i64,
        card_id: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if let Some(chat) = self.chats.get(bot_id).cloned()
            && chat.read(cx).bot_history_ready()
        {
            return match bot::cards::dismiss_row(chat.read(cx).bot_rows(cx), card_id)? {
                bot::cards::CardDismiss::AlreadyDismissed => Ok(()),
                bot::cards::CardDismiss::Dismissed { index, value } => {
                    chat.update(cx, |chat, cx| {
                        chat.bot_patch_card(index, card_id, value, cx)
                    })?;
                    self.save(cx);
                    Ok(())
                }
            };
        }
        let store = self.store.clone();
        let card = card_id.to_owned();
        self.cards_revision += 1;
        let work = cx.background_executor().spawn(async move {
            let mut db = locked(&store)?;
            let rows = db.load(session)?.rows;
            match bot::cards::dismiss_row(&rows, &card)? {
                bot::cards::CardDismiss::AlreadyDismissed => Ok(()),
                bot::cards::CardDismiss::Dismissed { index, value } => {
                    let mut row = rows[index].clone();
                    row.text = value.to_string();
                    db.write_rows(session, index, std::slice::from_ref(&row))
                }
            }
        });
        cx.spawn(async move |this, cx| {
            if let Err(error) = work.await {
                let _ = this.update(cx, |this, cx| {
                    this.error = Some(error);
                    cx.notify();
                });
            }
        })
        .detach();
        Ok(())
    }

    /// Whether `session` is the caller's Bot itself: its chat or a habit run.
    /// A Bot may not resolve what it is asking from any of them.
    pub(crate) fn needs_you_is_self(&self, caller: i64, session: i64) -> bool {
        self.roster.owner_of_session(caller).is_some_and(|bot| {
            bot.session_id == Some(session) || bot.habit_sessions.contains(&session)
        })
    }

    /// Whether the Bot working in `caller` may see an item: its own work and
    /// whatever waits in the projects assigned to it. `None` when no Bot owns
    /// the calling session.
    pub(crate) fn needs_you_visible_to(&self, caller: i64, item: &Item) -> Option<bool> {
        let caller = self.roster.owner_of_session(caller)?;
        Some(
            item.origin
                .bot
                .as_ref()
                .is_some_and(|bot| bot.id == caller.id)
                || caller.works_on(&self.root, &item.origin.project),
        )
    }
}
