//! What a Bot says beyond its replies: progress notes under a running turn and
//! the short messages that come with proactive event cards. The per-Bot policy
//! is checked here, so nothing gets through by asking another way.
use super::*;
use native_code_core::bot::Proactivity;
use native_code_core::bot::proactivity::{self, Refusal};
use native_code_core::time::now_ms;
use serde_json::{Value, json};

/// A report prefix for a message that comes with a card but needs no
/// notification of its own.
pub(super) const QUIET_MESSAGE: &str = "bot-announce:";
/// One automation or webhook gets at most one message in this long; later
/// events still add their cards.
const COOLDOWN_MS: u64 = 10 * 60 * 1000;

impl Bots {
    /// `chat.note`: queues a progress note on the Bot's running turn. A refusal
    /// is an answer rather than an error, so the model doesn't retry it.
    pub(super) fn post_note(
        &mut self,
        session: i64,
        bot: &Bot,
        input: &Value,
        cx: &mut Context<Self>,
    ) -> Result<Value, String> {
        let now = now_ms();
        let card = proactivity::note_card(input, now)?;
        let refused = |reason: &str| Ok(json!({"posted": false, "reason": reason}));
        if bot.proactivity == Proactivity::Off {
            return refused("Proactivity is off for this Bot; just reply when you are done.");
        }
        if self.running.contains_key(&session) {
            return refused("Scheduled runs report when they finish; they take no progress notes.");
        }
        let chat = self
            .chats
            .get(&bot.id)
            .filter(|view| view.read(cx).summary.id == session)
            .cloned()
            .ok_or("Progress notes can only be posted from the Bot's own running turn")?;
        if chat.read(cx).bot_turn_unprompted() && bot.quiet_at(now) {
            return refused("Quiet hours: no unprompted notes. Reply when you are done.");
        }
        let limit = bot.notes_per_turn;
        match chat.update(cx, |view, _| view.bot_note(card.clone(), limit)) {
            Ok(count) => Ok(json!({
                "posted": true,
                "note": card["id"],
                "remaining": limit.saturating_sub(count),
            })),
            Err(Refusal::Full) => refused(&format!(
                "This turn already has its {limit} progress notes; finish with your reply."
            )),
            Err(Refusal::Closed) => {
                Err("Progress notes can only be posted while a turn is running".into())
            }
        }
    }

    /// Queues the message that goes ahead of `card` in the Bot's chat, when the
    /// Bot's policy lets it speak unprompted. `notify` is false for events whose
    /// own turn will notify.
    pub(super) fn queue_announcement(&mut self, bot_id: &str, card: &Value, notify: bool) {
        let now = now_ms();
        let Some(bot) = self.roster.get(bot_id) else {
            return;
        };
        if !bot.speaks_unprompted(now) {
            return;
        }
        let Some(text) = proactivity::announcement(card) else {
            return;
        };
        let source = card["webhookId"]
            .as_str()
            .or_else(|| card["automationId"].as_str())
            .or_else(|| card["id"].as_str())
            .unwrap_or_default();
        let key = format!("{bot_id}:{source}");
        self.announced
            .retain(|_, at| now.saturating_sub(*at) < COOLDOWN_MS);
        if self.announced.contains_key(&key) {
            return;
        }
        self.announced.insert(key, now);
        if let Some(bot) = self.roster.get_mut(bot_id) {
            bot.pending_reports.push(if notify {
                text
            } else {
                format!("{QUIET_MESSAGE}{text}")
            });
        }
    }

    /// A run of a Bot's automation settled. Failures are worth a message; a
    /// routine success only for a Bot set to narrate. The automation's card
    /// moves down to sit under the message.
    pub(crate) fn automation_run_finished(
        &mut self,
        bot_id: &str,
        card: Value,
        cx: &mut Context<Self>,
    ) {
        let Some(bot) = self.roster.get(bot_id) else {
            return;
        };
        let wanted = match card["lastRunStatus"].as_str() {
            Some("failed") => true,
            Some("succeeded") => bot.proactivity == Proactivity::Narrated,
            _ => false,
        };
        if bot.archived || !wanted || !bot.speaks_unprompted(now_ms()) {
            return;
        }
        let before = bot.pending_reports.len();
        self.queue_announcement(bot_id, &card, true);
        let Some(bot) = self.roster.get_mut(bot_id) else {
            return;
        };
        if bot.pending_reports.len() == before {
            return;
        }
        bot.pending_reports.push(format!("bot-card:{card}"));
        self.ensure_chat(bot_id, cx);
        self.save(cx);
        self.dispatch(bot_id, cx);
    }
}
