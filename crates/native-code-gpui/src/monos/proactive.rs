//! What a Bot says beyond its replies: progress notes under a running turn and
//! the short messages that come with proactive event cards. The per-Bot policy
//! is checked here, so nothing gets through by asking another way.
use super::*;
use native_code_core::mono::Proactivity;
use native_code_core::mono::proactivity::{self, Refusal};
use native_code_core::time::now_ms;
use serde_json::{Value, json};

/// A report prefix for a message that comes with a card but needs no
/// notification of its own.
pub(super) const QUIET_MESSAGE: &str = "mono-announce:";
/// One automation or webhook gets at most one message in this long; later
/// events still add their cards.
const COOLDOWN_MS: u64 = 10 * 60 * 1000;

impl Monos {
    /// `chat.note`: queues a progress note on the Bot's running turn. A refusal
    /// is an answer rather than an error, so the model doesn't retry it.
    pub(super) fn post_note(
        &mut self,
        session: i64,
        mono: &Mono,
        input: &Value,
        cx: &mut Context<Self>,
    ) -> Result<Value, String> {
        let now = now_ms();
        let card = proactivity::note_card(input, now)?;
        let refused = |reason: &str| Ok(json!({"posted": false, "reason": reason}));
        if mono.proactivity == Proactivity::Off {
            return refused("Proactivity is off for this Bot; just reply when you are done.");
        }
        if self.running.contains_key(&session) {
            return refused("Scheduled runs report when they finish; they take no progress notes.");
        }
        let chat = self
            .chats
            .get(&mono.id)
            .filter(|view| view.read(cx).summary.id == session)
            .cloned()
            .ok_or("Progress notes can only be posted from the Bot's own running turn")?;
        if chat.read(cx).mono_turn_unprompted() && mono.quiet_at(now) {
            return refused("Quiet hours: no unprompted notes. Reply when you are done.");
        }
        let limit = mono.notes_per_turn;
        match chat.update(cx, |view, _| view.mono_note(card.clone(), limit)) {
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
    pub(super) fn queue_announcement(&mut self, mono_id: &str, card: &Value, notify: bool) {
        let now = now_ms();
        let Some(mono) = self.roster.get(mono_id) else {
            return;
        };
        if !mono.speaks_unprompted(now) {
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
        let key = format!("{mono_id}:{source}");
        self.announced
            .retain(|_, at| now.saturating_sub(*at) < COOLDOWN_MS);
        if self.announced.contains_key(&key) {
            return;
        }
        self.announced.insert(key, now);
        if let Some(mono) = self.roster.get_mut(mono_id) {
            mono.pending_reports.push(if notify {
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
        mono_id: &str,
        card: Value,
        cx: &mut Context<Self>,
    ) {
        let Some(mono) = self.roster.get(mono_id) else {
            return;
        };
        let wanted = match card["lastRunStatus"].as_str() {
            Some("failed") => true,
            Some("succeeded") => mono.proactivity == Proactivity::Narrated,
            _ => false,
        };
        if mono.archived || !wanted || !mono.speaks_unprompted(now_ms()) {
            return;
        }
        let before = mono.pending_reports.len();
        self.queue_announcement(mono_id, &card, true);
        let Some(mono) = self.roster.get_mut(mono_id) else {
            return;
        };
        if mono.pending_reports.len() == before {
            return;
        }
        mono.pending_reports.push(format!("mono-card:{card}"));
        self.ensure_chat(mono_id, cx);
        self.save(cx);
        self.dispatch(mono_id, cx);
    }
}
