//! The Bots' side of "Needs you": whose a session is, which suggested replies
//! are still open in their chats, and answering or dismissing them.

use super::*;
use native_code_core::needs_you::{Bot, Item, PendingCard, pending_cards};

/// One Bot chat's open choices.
pub(crate) struct BotCards {
    pub bot: Bot,
    pub session: i64,
    pub cards: Vec<PendingCard>,
}

fn bot(mono: &Mono) -> Bot {
    Bot {
        id: mono.id.clone(),
        name: mono.name.clone(),
    }
}

impl Monos {
    /// The Bot a session works for, and whether it is that Bot's own chat.
    /// Its habit runs and the threads it launched count as its work.
    pub(crate) fn needs_you_bot(&self, session: i64) -> Option<(Bot, bool)> {
        let monos = &self.roster.monos;
        if let Some(mono) = monos.iter().find(|m| m.session_id == Some(session)) {
            return Some((bot(mono), true));
        }
        monos
            .iter()
            .find(|m| {
                m.habit_sessions.contains(&session)
                    || m.launches.iter().any(|l| l.session_id == session)
            })
            .map(|mono| (bot(mono), false))
    }

    /// Open choices of the Bot chats in memory, and the sessions of the other
    /// Bots, whose rows only the store can answer for.
    pub(crate) fn needs_you_cards(&self, cx: &App) -> (Vec<BotCards>, Vec<(Bot, i64)>) {
        let mut loaded = Vec::new();
        let mut stored = Vec::new();
        if !self.prefs.monos {
            return (loaded, stored);
        }
        for mono in self.roster.monos.iter().filter(|m| !m.archived) {
            let Some(session) = mono.session_id else {
                continue;
            };
            let chat = self
                .chats
                .get(&mono.id)
                .map(|chat| chat.read(cx))
                .filter(|chat| chat.mono_history_ready());
            match chat {
                Some(chat) => loaded.push(BotCards {
                    bot: bot(mono),
                    session,
                    cards: pending_cards(chat.mono_rows(cx)),
                }),
                None => stored.push((bot(mono), session)),
            }
        }
        (loaded, stored)
    }

    /// Sends a suggested reply, as picking it in the chat does.
    pub(crate) fn needs_you_choose(&mut self, mono: &str, reply: &str, cx: &mut Context<Self>) {
        self.card_action(mono, &serde_json::json!({"type":"choice","text":reply}), cx);
    }

    /// Retires a card without replying. A chat in memory is patched in place;
    /// otherwise the stored row is rewritten off the UI thread.
    pub(crate) fn needs_you_dismiss_card(
        &mut self,
        mono_id: &str,
        session: i64,
        card_id: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if let Some(chat) = self.chats.get(mono_id).cloned()
            && chat.read(cx).mono_history_ready()
        {
            return match mono::cards::dismiss_row(chat.read(cx).mono_rows(cx), card_id)? {
                mono::cards::CardDismiss::AlreadyDismissed => Ok(()),
                mono::cards::CardDismiss::Dismissed { index, value } => {
                    chat.update(cx, |chat, cx| {
                        chat.mono_patch_card(index, card_id, value, cx)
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
            match mono::cards::dismiss_row(&rows, &card)? {
                mono::cards::CardDismiss::AlreadyDismissed => Ok(()),
                mono::cards::CardDismiss::Dismissed { index, value } => {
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
        self.roster.owner_of_session(caller).is_some_and(|mono| {
            mono.session_id == Some(session) || mono.habit_sessions.contains(&session)
        })
    }

    /// Whether the Bot working in `caller` may see an item: its own work and
    /// whatever waits in the projects assigned to it. `None` when no Bot owns
    /// the calling session.
    pub(crate) fn needs_you_visible_to(&self, caller: i64, item: &Item) -> Option<bool> {
        let mono = self.roster.owner_of_session(caller)?;
        Some(
            item.origin
                .bot
                .as_ref()
                .is_some_and(|bot| bot.id == mono.id)
                || mono.works_on(&self.root, &item.origin.project),
        )
    }
}
