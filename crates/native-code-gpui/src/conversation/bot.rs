use super::*;
use gpui::{App, EntityInputHandler};
use native_code_core::bot::proactivity::{NoteInbox, Refusal};
use native_code_core::bot::{Bot, Message};
use std::path::PathBuf;
#[derive(Default)]
pub(super) struct ChatState {
    pub(super) pending: Vec<Message>,
    queue_scroll: gpui::ScrollHandle,
    queue_ids: Vec<String>,
    queue_list_focus: Option<gpui::FocusHandle>,
    queue_window: Option<gpui::AnyWindowHandle>,
    queue_focus: std::collections::HashMap<String, ([gpui::FocusHandle; 2], [Subscription; 2])>,
    pub(super) emoji: bool,
    pub(super) delivered: std::collections::HashSet<String>,
    pub(super) sending: Option<String>,
    pub(super) failed: Vec<(String, String)>,
    pub(super) external: Option<(String, bool)>,
    /// ModelPicker with `hideSettings`: the model list opens on its own.
    pub(super) models: Option<(Entity<ModelList>, Vec<Subscription>)>,
    /// The setting pills' anchors, by `ComposerMenu::Setting` index.
    pub(super) setting_anchors: Vec<AnchorSlot>,
    /// Unseen-row boundary waiting for history to finish loading before it
    /// reaches the transcript's NEW divider.
    pub(super) unread_from: Option<usize>,
    /// Where `chat.note` queues progress notes for the running turn.
    pub(super) notes: Option<NoteInbox>,
}
pub(crate) struct Submitted {
    pub text: String,
    pub attachments: Vec<PathBuf>,
    pub mode: native_code_core::delivery::SendMode,
}
pub(crate) struct QueueChanged {
    pub id: String,
    pub remove: bool,
}
impl EventEmitter<QueueChanged> for Conversation {}
impl EventEmitter<Submitted> for Conversation {}

/// The empty chat's suggestion chips: openers for a fresh conversation,
/// shaped by the Bot's projects. Clicking one prefill the composer.
fn greeting_suggestions(bot: &Bot) -> Vec<String> {
    let mut suggestions = Vec::new();
    if let Some(project) = bot.projects.first().and_then(|path| {
        std::path::Path::new(path)
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
    }) {
        suggestions.push(format!("Summarize what's happening in {project}"));
    } else {
        suggestions.push("What can you do in your workspace?".into());
    }
    suggestions.push("What can you do?".into());
    suggestions.push("Help me plan a task".into());
    suggestions
}
impl Conversation {
    #[cfg(test)]
    pub(crate) fn queue_test_focus(&self, id: &str, index: usize) -> gpui::FocusHandle {
        self.bot_ui.queue_focus[id].0[index].clone()
    }

    #[cfg(test)]
    pub(crate) fn queue_test_list_focus(&self) -> gpui::FocusHandle {
        self.bot_ui.queue_list_focus.as_ref().unwrap().clone()
    }

    /// App launches are saved before installing a view. Reuse the normal durable
    /// draft/queue path instead of submitting an unrecorded seed prompt.
    pub(crate) fn install_app_launch(
        &mut self,
        settings: Settings,
        send: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.history_ready() {
            self.defer_history_action(
                move |this, cx| this.install_app_launch(settings, send, cx),
                cx,
            );
            return;
        }
        self.install_transfer(settings, None, cx);
        if send {
            self.draft_action(true, cx);
        }
        cx.emit(SessionChanged);
    }
    /// A session a Bot starts on its machine, where the host keeps the drafts.
    pub(crate) fn install_remote_launch(
        &mut self,
        settings: Settings,
        prompt: String,
        send: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.history_ready() {
            self.defer_history_action(
                move |this, cx| this.install_remote_launch(settings, prompt, send, cx),
                cx,
            );
            return;
        }
        self.install_transfer(settings, None, cx);
        self.settings.remote_action =
            Some(serde_json::json!({"type":if send { "send" } else { "draft" }}));
        self.launch_prompt(prompt, cx);
        cx.emit(SessionChanged);
    }
    pub(crate) fn save_app_draft(&mut self, prompt: String, cx: &mut Context<Self>) {
        self.input
            .update(cx, |input, cx| input.set_text(prompt, cx));
        self.save_message_draft(cx);
    }
    pub(crate) fn stop_app_session(&mut self, cx: &mut Context<Self>) {
        if self.needs_history_restore() {
            self.stop_if_busy(cx);
            self.defer_history_action(|this, cx| this.stop_app_session(cx), cx);
            return;
        }
        self.stop_if_busy(cx);
        self.follow_ups.state.paused = true;
        self.follow_ups.ready = false;
        self.follow_ups.requested = None;
        self.save_follow_ups(cx);
    }
    pub(crate) fn bot_quote(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.input.read(cx).is_composing() {
            return;
        }
        self.input.update(cx, |i, cx| {
            i.set_text(
                native_code_core::composer::append_selection_quote(&i.content, text),
                cx,
            );
        });
        window.focus(&self.input.focus_handle(cx), cx);
    }
    /// A stop was requested and the runtime hasn't settled the turn yet: its
    /// rows and receipt aren't final, so completion reports must wait.
    pub(crate) fn bot_stopping(&self) -> bool {
        self.stopping
    }
    #[cfg(test)]
    pub(crate) fn bot_set_stopping(&mut self, stopping: bool) {
        self.stopping = stopping;
    }
    /// Test hook: put the chat in a live, steerable turn with a real control
    /// channel and return its receiver so tests observe the steer decision.
    #[cfg(test)]
    pub(crate) fn bot_test_steerable_turn(
        &mut self,
        provider: &str,
        cx: &mut Context<Self>,
    ) -> std::sync::mpsc::Receiver<Control> {
        self.summary.provider = provider.into();
        self.busy = true;
        self.follow_ups.ready = true;
        self.settings.usage_limit = None;
        let (tx, rx) = std::sync::mpsc::channel();
        self.controls = Some(tx);
        cx.notify();
        rx
    }
    #[cfg(test)]
    pub(crate) fn bot_test_set_provider(&mut self, provider: &str) {
        self.summary.provider = provider.into();
    }
    #[cfg(test)]
    pub(crate) fn bot_test_acknowledge_message(&mut self, id: &str, cx: &mut Context<Self>) {
        self.bot_message_delivered(id.to_owned(), cx);
        cx.emit(SessionChanged);
    }
    #[cfg(test)]
    pub(crate) fn bot_set_status(&mut self, status: &str) {
        self.status = status.to_owned();
    }
    pub(crate) fn bot_history_ready(&self) -> bool {
        self.history_ready()
    }
    /// Whether the last settled turn succeeded, with its status text for an
    /// actionable delegation failure when it did not.
    pub(crate) fn bot_outcome_status(&self) -> (bool, String) {
        (self.status == "Ready", self.status.clone())
    }
    pub(crate) fn bot_external_pending(&self) -> bool {
        self.bot_ui.external.is_some()
    }
    pub(crate) fn bot_external_send(
        &mut self,
        prompt: String,
        draft: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.busy
            || self.stopping
            || self.bot_ui.external.is_some()
            || !self.input.read(cx).content.trim().is_empty()
        {
            return Err("Session is busy or has an unsent draft".into());
        }
        self.bot_ui.external = Some((prompt, draft));
        if self.history_ready() {
            self.bot_flush_external(cx);
        } else {
            self.load(cx);
        }
        cx.emit(SessionChanged);
        Ok(())
    }
    pub(super) fn bot_flush_external(&mut self, cx: &mut Context<Self>) {
        if !self.history_ready() || self.stopping {
            return;
        }
        if let Some((prompt, draft)) = self.bot_ui.external.take() {
            if draft {
                self.input.update(cx, |i, cx| i.set_text(prompt, cx));
            } else {
                let mut settings = self.settings.clone();
                // External sends carry text only; never leak a prior turn's images.
                settings.attachments.clear();
                self.install_transfer(settings, Some(prompt), cx);
            }
        }
    }
    pub(crate) fn bot_attention(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        div()
            .child(self.approval_shelf(window, cx))
            .when_some(self.questions.front(), |d, (card, _)| {
                d.child(div().mb_2().child(card.clone()))
            })
            .into_any_element()
    }
    pub(crate) fn configure_bot(
        &mut self,
        bot: Bot,
        root: PathBuf,
        environment: std::collections::HashMap<String, String>,
        cx: &mut Context<Self>,
    ) {
        self.input
            .update(cx, |input, cx| input.bot_composer(&bot.label(), cx));
        let name = bot.label();
        self.transcript
            .update(cx, |t, _| t.bot_mode(&bot.mascot, bot.color, &name));
        self.settings.environment = environment;
        self.bot_ui.pending = bot.outbox.clone();
        self.bot_ui
            .delivered
            .retain(|id| bot.outbox.iter().any(|m| &m.id == id));
        self.sync_bot_pending(cx);
        let disabled_skills = bot.disabled_skills.clone();
        self.completion.update(cx, |completion, cx| {
            completion.set_bot_disabled_skills(disabled_skills, cx)
        });
        self.settings.bot = Some(native_code_core::agent::BotRuntime {
            bot,
            root,
            executable: std::env::current_exe().unwrap_or_default(),
        });
        cx.notify();
    }
    /// Test hook: expose whether the retired Thread notes panel is painted and
    /// which rows the transcript holds.
    #[cfg(test)]
    pub(crate) fn thread_notes_absent(&self, cx: &gpui::App) -> bool {
        !self
            .transcript
            .read(cx)
            .source_rows()
            .iter()
            .any(|row| row.text.contains("thread_notes") || row.text.contains("thread-notes"))
    }

    /// The user's queued messages show in the transcript as bubbles; the one
    /// just delivered is already a transcript row.
    pub(super) fn sync_bot_pending(&mut self, cx: &mut Context<Self>) {
        let pending = self
            .bot_ui
            .pending
            .iter()
            .filter(|m| !m.internal && !self.bot_ui.delivered.contains(&m.id))
            .map(|m| crate::transcript::PendingMessage {
                id: m.id.clone(),
                text: m.text.clone().into(),
                error: m.error.clone(),
                sent_at: m.sent_at,
                attachments: m.attachments.iter().map(PathBuf::from).collect(),
                mode: m.mode,
                delivery: m.delivery,
            })
            .collect();
        self.transcript
            .update(cx, |t, cx| t.set_pending(pending, cx));
    }
    /// What dispatch will do with `message` if nothing changes before the
    /// durable outbox write completes, plus why steering is unavailable when
    /// the caller asked for it and the message must queue.
    pub(crate) fn bot_delivery_plan(
        &self,
        message: &Message,
        cx: &gpui::App,
    ) -> (native_code_core::delivery::DeliveryStatus, Option<String>) {
        use native_code_core::delivery::DeliveryStatus;
        if self.bot_ui.delivered.contains(&message.id) {
            return (DeliveryStatus::Delivered, None);
        }
        if !self.busy {
            return if self.bot_can_start() {
                (DeliveryStatus::Delivered, None)
            } else {
                (DeliveryStatus::Queued, None)
            };
        }
        if !message.mode.may_steer() {
            return (DeliveryStatus::Queued, None);
        }
        if self.bot_can_steer(message, cx) {
            return (DeliveryStatus::Steered, None);
        }
        let reason = if message.unattended && !self.settings.unattended {
            "This turn belongs to the user; queued for the next turn."
        } else if !native_code_core::engines::can_steer_harness(&self.summary.provider) {
            "This harness cannot steer an active turn; queued for the next turn."
        } else if self.stopping {
            "The active turn is stopping; queued for the next turn."
        } else if self.settings.usage_limit.is_some() {
            "The Bot is waiting on its usage limit; queued."
        } else if self
            .questions
            .iter()
            .any(|(card, _)| card.read(cx).blocks_steering())
        {
            "A question is waiting for your answer; queued for the next turn."
        } else if self.bot_ui.sending.is_some() {
            "Another message is being handed over; steering next."
        } else if !self.follow_ups.ready || self.controls.is_none() {
            "The active turn is not ready for steering yet; it will steer when ready, or queue for the next turn."
        } else {
            "Queued for the next turn."
        };
        (DeliveryStatus::Queued, Some(reason.into()))
    }
    pub(crate) fn bot_can_steer(&self, message: &Message, cx: &gpui::App) -> bool {
        self.busy
            && message.mode.may_steer()
            && message.delivery != native_code_core::delivery::DeliveryStatus::Steered
            && !(message.unattended && !self.settings.unattended)
            && self.bot_ui.sending.is_none()
            && self.follow_ups.ready
            && self.controls.is_some()
            && !self.stopping
            && self.settings.usage_limit.is_none()
            && !self.account_switching
            && native_code_core::engines::can_steer_harness(&self.summary.provider)
            && !self
                .questions
                .iter()
                .any(|(card, _)| card.read(cx).blocks_steering())
    }
    fn bot_can_start(&self) -> bool {
        !self.busy
            && !self.stopping
            && self.loaded
            && self.history_ready()
            && self.remote_ready()
            && self.settings.usage_limit.is_none()
            && !self.account_switching
    }
    pub(crate) fn bot_dispatch(&mut self, message: &Message, cx: &mut Context<Self>) -> bool {
        if self.bot_ui.delivered.contains(&message.id)
            // Steering it into a turn the user started would lend it their limits.
            || (self.busy && message.unattended && !self.settings.unattended)
            || (self.busy && !message.mode.may_steer())
        {
            return false;
        }
        // Its own turn is already running and hasn't reported it delivered.
        // Taken for a new send, it would steer into itself, or after a
        // provider switch, which stays armed until the turn takes it up, stop
        // the turn it just started before the new provider says a word.
        if self.busy && self.settings.bot_message_id.as_deref() == Some(message.id.as_str()) {
            return false;
        }
        if !self.history_ready() {
            self.load(cx);
            return false;
        }
        if self.settings.pending_provider_switch.is_some() && self.busy {
            self.stop(cx);
        }
        if self.stopping
            || !self.loaded
            || (!self.busy && !self.remote_ready())
            || self.settings.usage_limit.is_some()
            || self.account_switching
        {
            return false;
        }
        if self.busy {
            if message.delivery == native_code_core::delivery::DeliveryStatus::Steered
                || !self.bot_can_steer(message, cx)
            {
                return false;
            }
            let prepared = if self.is_remote() {
                message.text.clone()
            } else {
                self.completion.read(cx).prepare_prompt(&message.text)
            };
            let steer = native_code_core::follow_up::Message {
                id: message.id.clone(),
                text: message.text.clone(),
                sent_at: message.sent_at,
                prepared_prompt: (prepared != message.text).then_some(prepared),
                attachments: message.attachments.iter().map(PathBuf::from).collect(),
                steer: true,
                ..Default::default()
            };
            if self.controls.as_ref().is_some_and(|controls| {
                controls
                    .send(Control {
                        id: message.id.clone(),
                        decision: Decision::Steer(steer),
                    })
                    .is_ok()
            }) {
                self.bot_ui.sending = Some(message.id.clone());
                return true;
            }
            return false;
        }
        self.bot_ui.sending = None;
        self.settings.bot_message_id = Some(message.id.clone());
        self.settings.bot_sent_at = message.sent_at;
        self.settings.internal_message = message.internal;
        self.settings.unattended = message.unattended;
        self.settings.attachments = message.attachments.iter().map(PathBuf::from).collect();
        let bot_name = self
            .settings
            .bot
            .as_ref()
            .map(|context| context.bot.label())
            .unwrap_or_else(|| "Bot".into());
        let prompt = match (&message.room, &message.delegation) {
            (Some(room), _) => room.prompt(&bot_name, &message.text),
            (None, Some(delegation)) if delegation.is_reply => format!(
                "[Bot delegation reply from {}]\n{} answered the message you delegated through Native Code. Integrate this reply for the user; do not relay it back automatically.\n\n{}",
                delegation.from.name, delegation.from.name, message.text
            ),
            (None, Some(delegation)) => format!(
                "[Bot delegation from {}]\n{} (another Bot) sent you this message through Native Code's bots.send. Answer it directly and concisely; your final reply is delivered back to {} automatically. Delegate back only if the work truly needs it.\n\n{}",
                delegation.from.name, delegation.from.name, delegation.from.name, message.text
            ),
            (None, None) => message.text.clone(),
        };
        // A Bot turn owns only its queued message. The user's unsent composer
        // attachments stay in the composer, and the transport-only snapshot is
        // cleared once launch_prompt cloned it into the worker.
        let composer_attachments = std::mem::take(&mut self.attachments);
        self.launch_prompt(prompt, cx);
        self.attachments = composer_attachments;
        self.settings.attachments.clear();
        true
    }
    pub(crate) fn bot_rows<'a>(&self, cx: &'a App) -> &'a [native_code_core::transcript::Row] {
        self.transcript.read(cx).source_rows()
    }
    pub(crate) fn bot_patch_card(
        &mut self,
        index: usize,
        id: &str,
        value: serde_json::Value,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.history_ready() || self.stopping {
            self.load(cx);
            return Err("Conversation history is loading; retry the update when ready".into());
        }
        let current = self
            .transcript
            .read(cx)
            .source_rows()
            .get(index)
            .filter(|r| r.role == "bot-card")
            .and_then(|r| serde_json::from_str::<serde_json::Value>(&r.text).ok());
        if current.as_ref().and_then(|v| v["id"].as_str()) != Some(id) {
            return Ok(());
        }
        let row = native_code_core::transcript::Row {
            role: "bot-card".into(),
            text: value.to_string(),
            first: true,
            sent_at: self.transcript.read(cx).source_rows()[index].sent_at,
        };
        self.queue_card_write(index, vec![row.clone()], cx);
        self.transcript
            .update(cx, |t, cx| t.patch(index, vec![row], cx));
        cx.notify();
        Ok(())
    }
    /// Applies a card row in memory and commits it off the UI thread, in order
    /// with the conversation's other queued row writes.
    fn queue_card_write(
        &mut self,
        start: usize,
        rows: Vec<native_code_core::transcript::Row>,
        cx: &mut Context<Self>,
    ) {
        self.card_writes.write_rows(self.summary.id, start, rows);
        self.card_writes
            .drive(cx, |this, result, _, cx| match result {
                Ok(()) => {
                    if this.card_save_error.take().is_some() {
                        cx.notify();
                    }
                }
                Err(error) => {
                    let message = format!("Could not save the conversation: {error}");
                    if this.card_save_error.as_deref() != Some(message.as_str()) {
                        this.card_save_error = Some(message);
                        cx.notify();
                    }
                }
            });
    }
    pub(crate) fn bot_status(&self) -> &str {
        if self.needs_approval() || self.settings.usage_limit.is_some() {
            "needs-you"
        } else if self.responding() {
            "working"
        } else {
            "idle"
        }
    }
    /// What the Bot is up to in this chat, for every surface that lists it.
    pub(crate) fn bot_state(&self) -> &'static str {
        if self.needs_approval() {
            "waiting"
        } else if self.settings.usage_limit.is_some() {
            "blocked"
        } else if self.responding() {
            let status = self.status.to_ascii_lowercase();
            if status.starts_with("connecting")
                || status.starts_with("preparing")
                || status.contains("thinking")
            {
                "thinking"
            } else {
                "working"
            }
        } else if self.finished_at.is_some() {
            "done"
        } else {
            "idle"
        }
    }
    /// What the avatars inside this chat act out: they also talk while a reply
    /// is being written and listen while the user dictates.
    pub(crate) fn avatar_state(&self, cx: &App) -> &'static str {
        let is_replying = || {
            let rows = self.transcript.read(cx).source_rows();
            rows.last()
                .is_some_and(|row| row.role == "assistant" && !row.text.trim().is_empty())
        };
        match self.bot_state() {
            "working" if is_replying() => "responding",
            "idle" | "done" if self.dictation_active() => "listening",
            state => state,
        }
    }
    pub(crate) fn bot_model(&self) -> Option<String> {
        self.model.clone()
    }
    /// Marks the first unseen displayed row (the persisted `seen_rows` count)
    /// so the transcript draws its NEW divider, deferring until history loads.
    pub(crate) fn bot_unread_after(&mut self, rows: usize, cx: &mut Context<Self>) {
        if self.history_ready() {
            self.bot_ui.unread_from = None;
            self.transcript.update(cx, |transcript, cx| {
                transcript.set_unread_from(Some(rows), cx)
            });
        } else {
            self.bot_ui.unread_from = Some(rows);
        }
    }
    pub(crate) fn bot_clear_unread(&mut self, cx: &mut Context<Self>) {
        self.bot_ui.unread_from = None;
        self.transcript
            .update(cx, |transcript, cx| transcript.set_unread_from(None, cx));
    }
    pub(crate) fn branch_name(&self) -> Option<&str> {
        self.branch.as_deref()
    }
    pub(crate) fn bot_model_label(&self) -> SharedString {
        self.model_label()
    }
    /// The current effort/reasoning label (e.g. "High") for sidebar metadata.
    pub(crate) fn bot_effort_label(&self) -> Option<SharedString> {
        self.trigger_effort_label()
    }
    /// Plain one-line preview of the last assistant reply, for Bot cards.
    pub(crate) fn bot_snippet(&self, cx: &App) -> Option<String> {
        crate::preview_text::last_assistant_text(self.transcript.read(cx).source_rows(), 160)
    }
    /// This session has uncommitted or unpushed work from its own edits.
    pub(crate) fn has_uncommitted_changes(&self) -> bool {
        self.session_git.uncommitted() || self.session_unpushed
    }
    /// The latest turn's timing: start, completion and recorded duration.
    pub(crate) fn latest_turn_timing(&self) -> (Option<u64>, Option<u64>, u64) {
        self.settings
            .turns
            .iter()
            .max_by_key(|(turn, _)| **turn)
            .map(|(_, info)| (info.started_at, info.completed_at, info.duration_ms))
            .unwrap_or((None, None, 0))
    }
    /// The error line of a settled failed turn, without its trailing prose.
    pub(crate) fn error_line(&self, cx: &App) -> Option<String> {
        if self.busy {
            return None;
        }
        let (ok, status) = self.external_outcome(cx);
        if ok || status.starts_with("Stopped") {
            return None;
        }
        let line = status.lines().next().unwrap_or_default().trim();
        (!line.is_empty()).then(|| line.chars().take(160).collect())
    }
    /// Whether the running turn was started by the app rather than the user.
    pub(crate) fn bot_turn_unprompted(&self) -> bool {
        self.settings.internal_message
    }
    /// Queues a progress note for the running turn, which writes the row.
    pub(crate) fn bot_note(&mut self, card: serde_json::Value, limit: u32) -> Result<u32, Refusal> {
        match &self.bot_ui.notes {
            Some(notes) if self.busy && !self.stopping => notes.push(card, limit),
            _ => Err(Refusal::Closed),
        }
    }
    /// A running turn without a provider, for tests of what the app does
    /// while one is live.
    #[cfg(test)]
    pub(crate) fn bot_fake_turn(&mut self, unprompted: bool) -> NoteInbox {
        self.busy = true;
        self.settings.internal_message = unprompted;
        self.bot_ui.notes.insert(NoteInbox::default()).clone()
    }
    /// A run that ended well, without a provider behind it.
    #[cfg(test)]
    pub(crate) fn bot_fake_success(&mut self) {
        self.status = "Ready".into();
    }
    pub(crate) fn bot_stop(&mut self, cx: &mut Context<Self>) {
        self.stop_if_busy(cx);
    }
    pub(crate) fn bot_post(
        &mut self,
        role: &str,
        text: String,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.bot_post_inner(role, text, true, cx)
    }
    /// Appends a card row without emitting `SessionChanged`, so Bots can
    /// reconcile delegation cards while dispatching without re-entering
    /// `chat_changed`. The transcript and store are updated like `bot_post`.
    pub(crate) fn bot_append_card(
        &mut self,
        value: serde_json::Value,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.bot_post_inner("bot-card", value.to_string(), false, cx)
    }
    fn bot_post_inner(
        &mut self,
        role: &str,
        text: String,
        emit: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.history_ready() {
            self.load(cx);
            return Err("Conversation history is loading; retry the report when ready".into());
        }
        if self.busy || self.stopping {
            return Err("Wait for the current turn before posting a report".into());
        }
        let mut posted = native_code_core::transcript::Transcript::default();
        if role == "assistant" {
            // A posted report is its own completed run. Its boundary keeps a
            // later report from hiding the previous notification's final reply.
            posted.begin("bot-system");
            posted.append("[Scheduled Bot report]");
        }
        posted.begin(role);
        if role == "bot-card" {
            // Card JSON is one metadata row, including large summaries.
            posted.rows[0].text = text;
        } else {
            // Match the store's row boundaries so the next post starts after
            // the complete report, even when it spans multiple display rows.
            posted.append(&text);
        }
        let at = self.transcript.read(cx).source_rows().len();
        self.queue_card_write(at, posted.rows.clone(), cx);
        self.transcript
            .update(cx, |t, cx| t.patch(at, posted.rows, cx));
        self.summary.has_messages = true;
        if emit {
            cx.emit(SessionChanged);
        }
        cx.notify();
        Ok(())
    }
    pub(crate) fn bot_access_options(&self) -> Vec<MenuItem> {
        let provider = Kind::parse(&self.summary.provider).unwrap_or(Kind::Hermes);
        let mut items = vec![
            MenuAction::new("access:read-only", "Read-only")
                .icon("square-lock")
                .description("Inspect without changing files.")
                .checked(self.settings.access == AccessMode::ReadOnly)
                .into(),
        ];
        items.extend(ACCESS_MODES.iter().map(|(id, label, hint, glyph)| {
                    let hint = match (provider,*id) {
                        (Kind::Cursor,"supervised") => "Confirm commands using Cursor's permission policy; Cursor may accept edits automatically.",
                        (Kind::MistralVibe,"supervised") => "Vibe asks before tool calls via its Ask approval policy; edits are not auto-approved.",
                        (Kind::Pi | Kind::Omp,_) => "Tool confirmations follow this provider's configured extensions.",
                        _ => *hint,
                    };
                    let action = MenuAction::new(format!("access:{id}"), *label)
                        .icon(glyph)
                        .description(hint)
                        .checked(self.settings.access.id() == *id);
                    MenuItem::from(if *id == "full-access" {
                        action.icon_color(tint(AMBER_400, 0.9))
                    } else {
                        action
                    })
                }));
        if self.busy {
            items.push(MenuItem::Note("Changes apply to the next turn.".into()));
        }
        items
    }
    pub(crate) fn bot_access(
        &mut self,
        mode: native_code_core::agent::AccessMode,
        cx: &mut Context<Self>,
    ) {
        self.settings.access = mode;
        super::remember_access(mode, cx);
        self.save_settings(cx);
        cx.notify();
    }
    pub(crate) fn bot_delivered(&self) -> &std::collections::HashSet<String> {
        &self.bot_ui.delivered
    }
    pub(super) fn bot_message_delivered(&mut self, id: String, cx: &mut Context<Self>) {
        if self.bot_ui.sending.as_ref() == Some(&id) {
            self.bot_ui.sending = None;
        }
        self.bot_ui.delivered.insert(id);
        self.sync_bot_pending(cx);
    }
    /// Marks the queued messages its machine already has.
    pub(super) fn bot_accepted<'a>(
        &mut self,
        ids: impl Iterator<Item = &'a str>,
        cx: &mut Context<Self>,
    ) {
        for id in ids {
            if self.bot_ui.pending.iter().any(|message| message.id == id) {
                self.bot_message_delivered(id.into(), cx);
            }
        }
    }
    pub(super) fn bot_message_failed(&mut self, id: String, error: String) {
        if self.bot_ui.sending.as_ref() == Some(&id) {
            self.bot_ui.sending = None;
        }
        self.bot_ui.failed.push((id, error));
    }
    pub(crate) fn bot_take_failures(&mut self) -> Vec<(String, String)> {
        std::mem::take(&mut self.bot_ui.failed)
    }
    pub(crate) fn bot_model_options(&self) -> Vec<MenuItem> {
        let mut items: Vec<MenuAction> = Vec::new();
        if self.model_info().is_some_and(|m| !m.efforts.is_empty()) {
            items.push(
                MenuAction::new("reasoning", self.effort_setting_label())
                    .value(self.effort_label())
                    .submenu(self.effort_items()),
            );
        }
        if self.model_info().is_some_and(|m| m.fast) {
            items.push(MenuAction::new("fast", "Fast").toggle(self.settings.fast));
        }
        if let Some(model) = self.model_info().filter(|m| !m.tiers.is_empty()) {
            let mut tiers =
                vec![MenuAction::new("tier:", "Standard").checked(self.selected_tier().is_none())];
            tiers.extend(model.tiers.iter().map(|(id, name)| {
                MenuAction::new(format!("tier:{id}"), name.clone())
                    .checked(self.selected_tier() == Some(id.as_str()))
            }));
            items.push(
                MenuAction::new("service-tier", "Service Tier")
                    .value(
                        self.selected_tier()
                            .and_then(|id| model.tiers.iter().find(|(key, _)| key == id))
                            .map(|(_, label)| label.as_str())
                            .unwrap_or_else(|| self.selected_tier().unwrap_or("Standard"))
                            .to_owned(),
                    )
                    .submenu(tiers),
            );
        }
        if self.model_info().is_some_and(|m| m.thinking) {
            items.push(
                MenuAction::new("thinking", "Thinking")
                    .toggle(self.settings.thinking.unwrap_or(false)),
            );
        }
        if let Some(model) = self.model_info() {
            for control in &model.controls {
                if Kind::from_id(&self.summary.provider) == Kind::OpenCode && control.id == "agent"
                {
                    continue;
                }
                let selected = self
                    .settings
                    .model_settings
                    .get(&control.id)
                    .unwrap_or(&control.current);
                let label = match control.id.as_str() {
                    "effort" | "reasoning" => "Effort",
                    _ => &control.name,
                };
                if model_control_toggle(control) {
                    items.push(
                        MenuAction::new(format!("model-toggle:{}", control.id), label.to_owned())
                            .toggle(selected == "true"),
                    );
                    continue;
                }
                let choices = control
                    .choices
                    .iter()
                    .map(|(value, name)| {
                        let key =
                            serde_json::to_string(&(control.id.clone(), value.clone())).unwrap();
                        MenuAction::new(format!("model-setting:{key}"), name.clone())
                            .checked(selected == value)
                    })
                    .collect();
                items.push(
                    MenuAction::new(format!("model-control:{}", control.id), label.to_owned())
                        .value(
                            control
                                .choices
                                .iter()
                                .find(|(value, _)| value == selected)
                                .map(|(_, name)| name)
                                .unwrap_or(selected)
                                .clone(),
                        )
                        .submenu(choices),
                );
            }
        }
        items.sort_by_key(|action| {
            let key = action
                .id
                .strip_prefix("model-control:")
                .or_else(|| action.id.strip_prefix("model-toggle:"))
                .unwrap_or(&action.id);
            match key {
                "fast" => 0,
                "lead" => 1,
                "effort" => 2,
                "sidekick" => 3,
                "reasoning" if Kind::from_id(&self.summary.provider) == Kind::Codex => 5,
                "reasoning" => 4,
                "reasoningEffort" | "reasoning_effort" => 5,
                "service-tier" | "serviceTier" => 6,
                "thinking" => 7,
                "variant" => 8,
                "agent" => 9,
                "context" => 10,
                _ => 99,
            }
        });
        items.into_iter().map(MenuItem::from).collect()
    }
    pub(crate) fn bot_pick_model_option(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.busy || self.stopping {
            return Err("Wait for the current reply before changing model settings".into());
        }
        self.menu_choice(id, cx);
        cx.emit(SessionChanged);
        Ok(())
    }
    pub(crate) fn bot_config(
        &mut self,
        provider: String,
        model: Option<String>,
        values: std::collections::HashMap<String, String>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.busy || self.stopping {
            return Err("Wait for the current reply before changing models".into());
        }
        if self.summary.provider != provider {
            self.summary.provider = provider.clone();
            self.summary.provider_id = None;
            self.catalog.clear();
            if native_code_core::engines::is_custom_harness(&provider) {
                self.settings.account = Default::default();
            }
        }
        self.model = model;
        self.settings.effort = super::preferred_effort(&provider, cx);
        self.settings.fast = false;
        self.settings.thinking = None;
        self.settings.service_tier = None;
        if let Some(context) = &mut self.context {
            context.window = None;
        }
        self.settings.model_settings = values;
        self.resolved_model = None;
        self.refresh_catalog(cx);
        self.save_settings(cx);
        cx.emit(SessionChanged);
        cx.notify();
        Ok(())
    }
    pub(crate) fn bot_internal_queue_visible(message: &Message) -> bool {
        message.internal
            && (message.error.is_some()
                || message.delegation.is_some()
                || message.room.is_some()
                || message.delivery == native_code_core::delivery::DeliveryStatus::Steered)
    }
    fn bot_internal_queue_state(&self, message: &Message) -> String {
        use native_code_core::delivery::DeliveryStatus;
        match message.delivery {
            DeliveryStatus::Steered => "Steered into the active turn".into(),
            DeliveryStatus::Delivered => "Delivered".into(),
            DeliveryStatus::Failed => "Failed".into(),
            DeliveryStatus::Queued if message.mode.may_steer() => "Queued · steer requested".into(),
            DeliveryStatus::Queued => "Queued for the next turn".into(),
        }
    }
    pub(super) fn render_bot(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let queue_ids: Vec<_> = self
            .bot_ui
            .pending
            .iter()
            .filter(|m| Self::bot_internal_queue_visible(m))
            .map(|m| m.id.clone())
            .collect();
        let list_focus = self
            .bot_ui
            .queue_list_focus
            .get_or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone();
        if self.bot_ui.queue_ids != queue_ids {
            let queue_focused = list_focus.is_focused(window)
                || self
                    .bot_ui
                    .queue_focus
                    .values()
                    .any(|(handles, _)| handles.iter().any(|handle| handle.is_focused(window)));
            if queue_focused {
                let focus = if queue_ids.is_empty() {
                    self.input.focus_handle(cx)
                } else {
                    list_focus.clone()
                };
                window.focus(&focus, cx);
            }
            self.bot_ui.queue_scroll = gpui::ScrollHandle::new();
            self.bot_ui.queue_ids.clone_from(&queue_ids);
        }
        if self.bot_ui.queue_window != Some(window.window_handle()) {
            self.bot_ui.queue_focus.clear();
            self.bot_ui.queue_window = Some(window.window_handle());
        }
        self.bot_ui
            .queue_focus
            .retain(|id, _| queue_ids.contains(id));
        for id in &queue_ids {
            if !self.bot_ui.queue_focus.contains_key(id) {
                let handles = [
                    cx.focus_handle().tab_stop(true),
                    cx.focus_handle().tab_stop(true),
                ];
                let subscribe =
                    |handle: &gpui::FocusHandle, cx: &mut Context<Self>, window: &mut Window| {
                        let id = id.clone();
                        cx.on_focus(handle, window, move |this, _, cx| {
                            if let Some(index) = this
                                .bot_ui
                                .pending
                                .iter()
                                .filter(|m| Conversation::bot_internal_queue_visible(m))
                                .position(|m| m.id == id)
                            {
                                this.bot_ui.queue_scroll.scroll_to_top_of_item(index);
                                cx.notify();
                            }
                        })
                    };
                let subscriptions = [
                    subscribe(&handles[0], cx, window),
                    subscribe(&handles[1], cx, window),
                ];
                self.bot_ui
                    .queue_focus
                    .insert(id.clone(), (handles, subscriptions));
            }
        }
        let bot = self.settings.bot.as_ref().unwrap().bot.clone();
        let status = self.avatar_state(cx);
        let name = bot.label();
        // MausBot-grade copy: the composer addresses the bot by name.
        self.input.update(cx, |input, cx| {
            input.set_placeholder(format!("Send a message to {name}"), cx)
        });
        // BotHeader's greeting: it shows only before the first message.
        let body = if !self.summary.has_messages {
            let greeting = div().flex().flex_col().items_center().justify_center().px_6().py_12()
                .child(crate::bots::avatar::avatar(&bot.mascot, bot.color, status, 56., false))
                .child(div().mt(px(-8.)).h(px(32.)).px(px(14.)).flex().items_center().rounded_full().border_1().border_color(content(0.14)).bg(content(0.06)).text_size(px(13.)).font_weight(gpui::FontWeight::SEMIBOLD).child(name))
                .when(!bot.role.trim().is_empty(), |d| {
                    d.child(div().mt_2().max_w(px(384.)).text_center().text_size(px(12.5)).line_height(px(18.)).text_color(content(0.6)).child(bot.role.clone()))
                })
                .when(self.loading, |d| {
                    // While the history loads, the greeting breathes as
                    // skeletons instead of promising copy that is not ready.
                    d.child(div().mt_3().flex().flex_col().items_center().gap(px(8.))
                        .child(crate::primitives::skeleton("bot-greeting-skeleton-a", 280., 12.))
                        .child(crate::primitives::skeleton("bot-greeting-skeleton-b", 216., 12.)))
                })
                .when(!self.loading, |d| {
                    let copy = div().mt_3().max_w(px(384.)).text_center().text_size(px(13.)).line_height(px(21.)).text_color(content(0.5)).child(if bot.projects.is_empty(){"I work in my own workspace. Ask me anything, or add projects in my settings when you want me in a repo.".into()}else{format!("I can see every session, note and folder in {}. Ask what’s going on, or hand me work.",bot.projects.iter().map(|p|std::path::Path::new(p).file_name().unwrap_or_default().to_string_lossy()).collect::<Vec<_>>().join(", "))});
                    // Suggestion chips prefill the composer, ready to send.
                    let suggestions = div()
                        .mt_4()
                        .max_w(px(480.))
                        .flex()
                        .flex_wrap()
                        .justify_center()
                        .gap(px(8.))
                        .children(greeting_suggestions(&bot).into_iter().map(|suggestion| {
                            let text = suggestion.clone();
                            div()
                                .id(SharedString::from(format!("bot-greeting-suggestion-{suggestion}")))
                                .debug_selector({
                                    let suggestion = suggestion.clone();
                                    move || format!("bot-greeting-suggestion-{suggestion}")
                                })
                                .role(Role::Button)
                                .px(px(12.))
                                .py(px(6.))
                                .rounded_full()
                                .border_1()
                                .border_color(content(0.14))
                                .bg(content(0.04))
                                .text_size(px(12.))
                                .text_color(content(0.75))
                                .cursor_pointer()
                                .hover(|s| s.bg(content(0.09)).text_color(content(1.)))
                                .child(suggestion)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.input.update(cx, |input, cx| {
                                        input.set_text(text.clone(), cx)
                                    });
                                    let focus = this.input.read(cx).focus_handle(cx);
                                    window.focus(&focus, cx);
                                    cx.notify();
                                }))
                                .into_any_element()
                        }));
                    d.child(copy).child(suggestions)
                });
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(greeting)
                .into_any_element()
        } else {
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(
                    self.transcript
                        .clone()
                        .cached(StyleRefinement::default().size_full()),
                )
                .into_any_element()
        };
        self.attachment_drop_target("bot-chat", cx)
            .when_some(self.background_dim_veil(cx), |d, veil| d.child(veil))
            .when_some(self.ambient_backdrop(cx), |d, backdrop| {
                d.child(backdrop)
            })
            .capture_action(cx.listener(|this, _: &input::Paste, _, cx| {
                if this.paste_attachments(cx) {
                    cx.stop_propagation();
                }
            }))
            .size_full()
            .min_w_0()
            .flex()
            .flex_col()
            .when_some(self.menu.as_ref(), |d, menu| {
                d.child(
                    menu_popover(&menu.menu, Anchor::Slot(self.anchor(menu.kind).clone()), cx)
                        .side(Side::Top)
                        .when(menu.kind == ComposerMenu::Account, |p| {
                            p.width(250.).max_height(260.)
                        }),
                )
            })
            .children(self.model_list_popover(cx))
            .children(self.pinned_bar(cx))
            .child(body)
            .child(
                div()
                    .w_full()
                    .max_w(px(COMPOSER_COLUMN))
                    .mx_auto()
                    .px(px(10.))
                    .pb_1p5()
                    .flex()
                    .flex_col()
                    .when(!queue_ids.is_empty(), |d| d.child(
                        div()
                            .id("bot-internal-queue-list")
                            .debug_selector(|| "bot-internal-queue-list".into())
                            .focus_visible(|s| s.border_2().border_color(content(0.8)))
                            .track_focus(&list_focus)
                            .tab_index(0)
                            .track_scroll(&self.bot_ui.queue_scroll)
                            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                                let scroll = &this.bot_ui.queue_scroll;
                                let delta = match event.keystroke.key.as_str() {
                                    "up" => px(40.),
                                    "down" => px(-40.),
                                    "pageup" => px(160.),
                                    "pagedown" => px(-160.),
                                    _ => return,
                                };
                                let y = (scroll.offset().y + delta).max(-scroll.max_offset().y).min(px(0.));
                                scroll.set_offset(gpui::point(scroll.offset().x, y));
                                cx.stop_propagation();
                                cx.notify();
                            }))
                            .max_h(px(180.))
                            .overflow_y_scroll()
                            .children(
                                self.bot_ui
                                    .pending
                                    .iter()
                                    .filter(|m| Self::bot_internal_queue_visible(m))
                                    .map(|message| {
                                        let retry = message.id.clone();
                                        let remove = retry.clone();
                                        let focus = &self.bot_ui.queue_focus[&message.id].0;
                                        div()
                                            .id(SharedString::from(format!(
                                                "bot-queued-{}",
                                                message.id
                                            )))
                                            .debug_selector(|| "bot-internal-queue".into())
                                            .role(Role::Group)
                                            .aria_label(format!(
                                                "{}. {}",
                                                message
                                                    .delegation
                                                    .as_ref()
                                                    .map(|delegation| delegation.label())
                                                    .or_else(|| message.room.as_ref().map(|room| {
                                                        format!("Room: {}", room.room_name)
                                                    }))
                                                    .unwrap_or_else(|| "Completion update".into()),
                                                message
                                                    .error
                                                    .clone()
                                                    .unwrap_or_else(|| self.bot_internal_queue_state(message))
                                            ))
                                            .mb_1()
                                            .flex()
                                            .justify_end()
                                            .child(
                                                div()
                                                    .max_w(px(440.))
                                                    .px_3()
                                                    .py_2()
                                                    .rounded_xl()
                                                    .border_1()
                                                    .border_color(content(0.15))
                                                    .bg(content(0.04))
                                                    .text_size(px(13.))
                                                    .text_color(content(0.6))
                                                    .child(if message.internal {
                                                        message
                                                            .delegation
                                                            .as_ref()
                                                            .map(|delegation| delegation.label())
                                                            .or_else(|| {
                                                                message.room.as_ref().map(|room| {
                                                                    format!("Room: {}", room.room_name)
                                                                })
                                                            })
                                                            .unwrap_or_else(|| "Completion update".into())
                                                    } else {
                                                        message.text.clone()
                                                    })
                                                    .when(message.error.is_some(), |d| {
                                                        d.child(
                                                            div()
                                                                .flex()
                                                                .gap_2()
                                                                .child(
                                                                    icon_button(
                                                                        "bot-queue-retry",
                                                                        "Retry queued message",
                                                                        "refresh-cw",
                                                                    )
                                                                    .track_focus(&focus[0]).tab_index(0)
                                                                    .focus_visible(|s| s.border_2().border_color(content(0.8)))
                                                                    .debug_selector({ let id = message.id.clone(); move || format!("bot-queue-retry-{id}") })
                                                                    .on_click(cx.listener(
                                                                        move |_, _, _, cx| {
                                                                            cx.emit(QueueChanged {
                                                                                id: retry.clone(),
                                                                                remove: false,
                                                                            })
                                                                        },
                                                                    )),
                                                                )
                                                                .child(
                                                                    icon_button(
                                                                        "bot-queue-discard",
                                                                        "Discard queued message",
                                                                        "close",
                                                                    )
                                                                    .track_focus(&focus[1]).tab_index(0)
                                                                    .focus_visible(|s| s.border_2().border_color(content(0.8)))
                                                                    .debug_selector({ let id = message.id.clone(); move || format!("bot-queue-discard-{id}") })
                                                                    .on_click(cx.listener(
                                                                        move |_, _, _, cx| {
                                                                            cx.emit(QueueChanged {
                                                                                id: remove.clone(),
                                                                                remove: true,
                                                                            })
                                                                        },
                                                                    )),
                                                                ),
                                                        )
                                                    })
                                                    .child(
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "bot-internal-queue-status-{}",
                                                                message.id
                                                            )))
                                                            .debug_selector(|| {
                                                                "bot-internal-queue-status".into()
                                                            })
                                                            .text_size(px(11.))
                                                            .text_color(content(0.4))
                                                            .child(
                                                                message
                                                                    .error
                                                                    .clone()
                                                                    .unwrap_or_else(|| {
                                                                        self.bot_internal_queue_state(message)
                                                                    }),
                                                            ),
                                                    ),
                                            )
                                    }),
                            ),
                    ))
                    .when(!queue_ids.is_empty(), |d| {
                        d.child(div().text_size(px(11.)).text_color(content(0.5)).child("Scroll for queued updates"))
                    })
                    .children(self.usage_notice(true, cx))
                    .children(self.auth_notice(cx))
                    .child(self.approval_shelf(window, cx))
                    .when_some(self.interaction_overlay(), |d, card| d.child(card))
                    .child({
                        let composer = div()
                            .child(self.bot_composer_box(window, cx))
                            .into_any_element();
                        let focus = self.input.focus_handle(cx);
                        let card = self.questions.front().map(|(card, _)| card);
                        self.question_overlay
                            .wrap(composer, card, &focus, window, cx)
                    }),
            )
            .relative()
            .child(self.artifact_viewer())
            .into_any_element()
    }

    /// Whether the model list and a composer menu is open.
    #[cfg(test)]
    pub(crate) fn bot_menus_open(&self) -> (bool, bool) {
        (self.bot_ui.models.is_some(), self.menu.is_some())
    }
    /// `ModelPicker` with `hideSettings`: its trigger opens the model list.
    pub(super) fn toggle_bot_models(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.bot_ui.models.is_some() {
            self.close_bot_models(window, cx);
            return;
        }
        self.menu = None;
        self.completion
            .update(cx, |completion, cx| completion.dismiss(cx));
        self.git_picker = None;
        self.git_events = None;
        let provider = self.summary.provider.clone();
        let list = cx.new(|cx| {
            let hidden = cx
                .try_global::<crate::settings::Preferences>()
                .map(|p| p.hidden_for(&self.summary.cwd))
                .unwrap_or_default();
            ModelList::new_for(
                provider,
                self.model.clone(),
                &self.summary.cwd,
                self.settings.account.clone(),
                cx,
            )
            .hide_providers(hidden)
            .allow_provider_switch(true)
        });
        let events = vec![cx.subscribe_in(
            &list,
            window,
            |this, _, picked: &ModelPicked, window, cx| {
                if this.apply_model_pick(picked, cx) {
                    this.close_bot_models(window, cx);
                }
            },
        )];
        window.focus(&list.read(cx).search_focus(cx), cx);
        self.bot_ui.models = Some((list, events));
        cx.notify();
    }
    pub(super) fn model_list_popover(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (list, _) = self.bot_ui.models.as_ref()?;
        let this = cx.entity().downgrade();
        Some(
            popover("composer-models", Anchor::Slot(self.model_anchor.clone()))
                .side(Side::Top)
                .align(Align::End)
                .width(310.)
                .height(442.)
                .on_dismiss(move |window, cx| {
                    let _ = this.update(cx, |this, cx| this.close_bot_models(window, cx));
                })
                .child(list.clone())
                .into_any_element(),
        )
    }
    fn close_bot_models(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.bot_ui.models = None;
        window.focus(&self.input.focus_handle(cx), cx);
        cx.notify();
    }
    /// ModelControlPills' select menus: effort (with fast and service tier
    /// grouped under it), then each provider control.
    pub(super) fn bot_setting_menu(
        &self,
        ix: usize,
    ) -> (&'static str, Vec<MenuItem>, f32, MenuStyle) {
        let Some(model) = self.model_info() else {
            return ("Model setting", Vec::new(), 210., MenuStyle::Explorer);
        };
        let mut items = Vec::new();
        if ix == 0 {
            let group = |items: &mut Vec<MenuItem>, label: &str, rows: Vec<MenuAction>| {
                if !items.is_empty() {
                    items.push(MenuItem::Separator);
                }
                items.push(MenuItem::Header(label.to_owned().into()));
                items.extend(rows.into_iter().map(MenuItem::from));
            };
            if !model.efforts.is_empty() {
                group(&mut items, self.effort_setting_label(), self.effort_items());
            }
            if model.fast {
                group(
                    &mut items,
                    "Fast",
                    vec![
                        MenuAction::new("fast:on", "On").checked(self.settings.fast),
                        MenuAction::new("fast:off", "Off").checked(!self.settings.fast),
                    ],
                );
            }
            if !model.tiers.is_empty() {
                let mut tiers = vec![
                    MenuAction::new("tier:", "Standard").checked(self.selected_tier().is_none()),
                ];
                tiers.extend(model.tiers.iter().map(|(id, name)| {
                    MenuAction::new(format!("tier:{id}"), name.clone())
                        .checked(self.selected_tier() == Some(id.as_str()))
                }));
                group(&mut items, "Service Tier", tiers);
            }
            if items
                .iter()
                .filter(|i| matches!(i, MenuItem::Header(_)))
                .count()
                == 1
            {
                items.retain(|i| !matches!(i, MenuItem::Header(_)));
            }
            return ("Effort", items, 210., MenuStyle::Explorer);
        }
        if let Some(control) = model.controls.get(ix - 1) {
            let selected = self
                .settings
                .model_settings
                .get(&control.id)
                .unwrap_or(&control.current);
            items.extend(control.choices.iter().map(|(value, name)| {
                let key = serde_json::to_string(&(control.id.clone(), value.clone())).unwrap();
                MenuItem::from(
                    MenuAction::new(format!("model-setting:{key}"), name.clone())
                        .checked(selected == value),
                )
            }));
        }
        ("Model setting", items, 210., MenuStyle::Explorer)
    }
    /// The Bot composer: a floating rounded pill with the circular add
    /// button inside on the left, the field, the emoji/spark button and the
    /// white circular send arrow on the right. A quiet toolbar inside the
    /// pill keeps the model, effort, access, tools, Environment and context
    /// meter controls reachable.
    fn bot_composer_box(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let radius = 26.;
        let has_value = self.input.read(cx).has_message_text() || !self.attachments.is_empty();
        // As the session composer: setting pills only with controls beside
        // the model, otherwise the effort rides inside the model pill.
        let beside = cx
            .try_global::<crate::settings::Preferences>()
            .is_some_and(|p| p.model_controls == "beside");
        let trigger_effort = (!beside).then(|| self.trigger_effort_label()).flatten();
        let trigger_fast = self.trigger_fast(beside);
        let controls = if beside {
            self.model_controls(cx)
        } else {
            Vec::new()
        };
        let environment = self.environment_pill(cx);
        let models_open = self.menu_is(ComposerMenu::Model)
            || self.menu_is(ComposerMenu::Recent)
            || self.bot_ui.models.is_some();
        let focused = self.input.focus_handle(cx).is_focused(window);
        let look = self
            .settings
            .bot
            .as_ref()
            .map(|context| (context.bot.mascot.clone(), context.bot.color));
        let avatar_state = self.avatar_state(cx);
        let dictation_enabled = cx
            .try_global::<crate::settings::Preferences>()
            .is_none_or(|p| p.dictation);
        let dictation_button = dictation_enabled.then(|| self.dictation_button(cx));
        let dictation_status = self.dictation_status(cx);
        div()
            .id("bot-composer")
            .debug_selector(|| "bot-composer".into())
            .relative()
            .on_action(
                cx.listener(|this, _: &crate::shell::ToggleDictation, _, cx| {
                    this.toggle_dictation(cx);
                    cx.stop_propagation();
                }),
            )
            .when(self.dictation_active(), |d| {
                d.capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" {
                        cx.stop_propagation();
                        this.cancel_dictation(cx);
                    }
                }))
            })
            .rounded(px(radius))
            .border_1()
            .border_color(composer_border(focused))
            .shadow(composer_lift(focused, self.busy))
            .when(self.file_drag, |d| {
                d.border_color(accent_color().opacity(0.6))
            })
            .flex()
            .flex_col()
            .on_mouse_down(
                MouseButton::Left,
                // Keep a focus-tracking ancestor from taking focus back.
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.input.focus_handle(cx), cx);
                    window.prevent_default();
                }),
            )
            .child(self.composer_anchor.probe())
            .child(composer_surface(radius, focused))
            .children(self.attachment_chips(cx))
            .children(dictation_status)
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(8.))
                    .px(px(8.))
                    .pt(px(8.))
                    .pb(px(4.))
                    .child(
                        div()
                            .id("bot-attach")
                            .debug_selector(|| "bot-attach".into())
                            .role(Role::Button)
                            .aria_label("Attach files")
                            .group("bot-attach")
                            .flex_shrink_0()
                            .size(px(30.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .bg(content(0.06))
                            .hover(|s| s.bg(content(0.12)))
                            .child(
                                icon("plus", 16.)
                                    .text_color(content(0.6))
                                    .group_hover("bot-attach", |s| s.text_color(content(1.))),
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.choose_attachments(cx))),
                    )
                    .when_some(look, |d, (mascot, color)| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .size(px(26.))
                                .mb(px(1.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(crate::bots::avatar::avatar(
                                    &mascot,
                                    color,
                                    avatar_state,
                                    24.,
                                    false,
                                )),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .pb(px(3.))
                            .child(self.input.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .flex_shrink_0()
                            .child(
                                div()
                                    .id("bot-emoji")
                                    .debug_selector(|| "bot-emoji".into())
                                    .role(Role::Button)
                                    .aria_label("Add emoji")
                                    .group("bot-emoji")
                                    .size(px(30.))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .when(self.bot_ui.emoji, |d| d.bg(content(0.1)))
                                    .hover(|s| s.bg(content(0.09)))
                                    .child(
                                        icon("sparkles", 15.)
                                            .text_color(content(if self.bot_ui.emoji {
                                                1.
                                            } else {
                                                0.55
                                            }))
                                            .group_hover("bot-emoji", |s| {
                                                s.text_color(content(1.))
                                            }),
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if cfg!(target_os = "macos") {
                                            window.focus(&this.input.focus_handle(cx), cx);
                                            window.show_character_palette();
                                            return;
                                        }
                                        this.bot_ui.emoji = !this.bot_ui.emoji;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "bot-send".into())
                                    .flex_shrink_0()
                                    .child(self.action_circle(has_value, window, cx)),
                            ),
                    ),
            )
            .when(self.bot_ui.emoji, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(4.))
                        .px(px(12.))
                        .pb(px(6.))
                        .children(
                            ["👍", "❤️", "🙂", "🎉", "👀", "✨", "🙏", "🚀"]
                                .into_iter()
                                .enumerate()
                                .map(|(ix, emoji)| {
                                    div()
                                        .id(("bot-emoji", ix))
                                        .text_size(px(18.))
                                        .rounded_md()
                                        .px(px(4.))
                                        .hover(|s| s.bg(content(0.1)))
                                        .child(emoji)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.input.update(cx, |i, cx| {
                                                i.replace_text_in_range(None, emoji, window, cx)
                                            });
                                            this.bot_ui.emoji = false;
                                            cx.notify();
                                        }))
                                }),
                        ),
                )
            })
            .child(
                div()
                    .debug_selector(|| "bot-composer-toolbar".into())
                    .flex()
                    .items_center()
                    .gap_1()
                    .px(px(8.))
                    .pb(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                tool_pill("bot-model", "Model")
                                    .debug_selector(|| "bot-model".into())
                                    .min_w_0()
                                    .max_w(px(220.))
                                    .flex_shrink(1.)
                                    .aria_label(format!(
                                        "{}, {}{}",
                                        native_code_core::engines::harness_label(
                                            &self.summary.provider
                                        ),
                                        self.model_label(),
                                        trigger_effort
                                            .as_ref()
                                            .map(|effort| format!(", effort {effort}"))
                                            .unwrap_or_default()
                                    ))
                                    .aria_expanded(models_open)
                                    .child(self.model_anchor.probe())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.bot_ui.models = None;
                                        this.toggle_menu(ComposerMenu::Model, window, cx)
                                    }))
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(|this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.open_recent_models(window, cx)
                                        }),
                                    )
                                    .child(provider_icon(&self.summary.provider, 16.))
                                    .child(pill_label(self.model_label()))
                                    .when_some(trigger_effort, |d, effort| {
                                        d.child(
                                            div()
                                                .debug_selector(|| "bot-model-effort".into())
                                                .flex_shrink_0()
                                                .text_size(px(11.))
                                                .text_color(content(0.5))
                                                .child(effort),
                                        )
                                    })
                                    .when(trigger_fast, |d| d.child(fast_bolt()))
                                    .child(icon("chevron-down", 12.)),
                            )
                            .children(controls)
                            .child(
                                tool_pill("bot-access", "Access")
                                    .aria_label(format!("Access, {}", self.settings.access.label()))
                                    .aria_expanded(self.menu_is(ComposerMenu::Access))
                                    .child(self.access_anchor.probe())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_menu(ComposerMenu::Access, window, cx)
                                    }))
                                    .child(
                                        icon(
                                            match self.settings.access {
                                                AccessMode::FullAccess => "shield-alert",
                                                AccessMode::AutoAcceptEdits => "pencil-edit",
                                                AccessMode::Auto => "sparkles",
                                                _ => "square-lock",
                                            },
                                            14.,
                                        )
                                        .text_color(
                                            if self.settings.access == AccessMode::FullAccess {
                                                tint(AMBER_400, 0.9)
                                            } else {
                                                content(1.)
                                            },
                                        ),
                                    )
                                    .child(pill_label(self.settings.access.label()))
                                    .child(icon("chevron-down", 12.)),
                            )
                            .child(
                                tool_pill("bot-tools", "Tools")
                                    .debug_selector(|| "bot-tools".into())
                                    .aria_label("Browser and Computer Use tools")
                                    .aria_expanded(self.menu_is(ComposerMenu::Capabilities))
                                    .child(self.capabilities_anchor.probe())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_menu(ComposerMenu::Capabilities, window, cx)
                                    }))
                                    .child(icon("cursor-magic", 14.).text_color(content(0.55)))
                                    .child(pill_label("Tools"))
                                    .child(icon("chevron-down", 12.)),
                            )
                            .children(environment),
                    )
                    .children(dictation_button)
                    .child(self.bot_composer_tools(cx)),
            )
            .children(self.attachment_drop_overlay(14.))
            .into_any_element()
    }
    pub(super) fn model_controls(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let text_control = |id: SharedString, open: bool| {
            div()
                .id(id)
                .role(Role::Button)
                .flex_shrink_0()
                .h(px(26.))
                .min_w_0()
                .px(px(10.))
                .gap_1p5()
                .rounded_full()
                .flex()
                .items_center()
                .text_size(px(12.))
                .text_color(content(if open { 1. } else { 0.55 }))
                .when(open, |d| d.bg(content(0.08)))
                .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        };
        let model = self.model_info().cloned();
        let mut pills: Vec<AnyElement> = Vec::new();
        if let Some(model) = &model {
            let anchors = 1 + model.controls.len();
            if self.bot_ui.setting_anchors.len() < anchors {
                self.bot_ui
                    .setting_anchors
                    .resize_with(anchors, AnchorSlot::default);
            }
            let grouped = !model.efforts.is_empty() || !model.tiers.is_empty();
            if grouped {
                let open = self.menu_is(ComposerMenu::Setting(0));
                let (glyph, label, value) = if model.efforts.is_empty() {
                    (
                        "zap",
                        "Service Tier",
                        self.selected_tier()
                            .and_then(|id| model.tiers.iter().find(|(t, _)| t == id))
                            .map_or("Standard".into(), |(_, name)| name.clone()),
                    )
                } else {
                    (
                        "gauge",
                        self.effort_setting_label(),
                        self.effort_label().to_string(),
                    )
                };
                pills.push(
                    text_control("bot-effort".into(), open)
                        .max_w(px(112.))
                        .aria_label(format!("{label}: {value}"))
                        .aria_expanded(open)
                        .child(self.bot_ui.setting_anchors[0].probe())
                        .child(icon(glyph, 14.).text_color(content(if open { 1. } else { 0.55 })))
                        .child(div().min_w_0().truncate().child(value))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_menu(ComposerMenu::Setting(0), window, cx)
                        }))
                        .into_any_element(),
                );
            }
            if model.fast && !grouped {
                let on = self.settings.fast;
                pills.push(
                    text_control("bot-fast".into(), false)
                        .aria_label(format!("Fast mode: {}", if on { "On" } else { "Off" }))
                        .child(div().when(!on, |d| d.opacity(0.5)).child("Fast"))
                        .on_click(cx.listener(|this, _, _, cx| this.menu_choice("fast", cx)))
                        .into_any_element(),
                );
            }
            if model.thinking {
                let on = self.settings.thinking.unwrap_or(false);
                pills.push(
                    text_control("bot-thinking".into(), false)
                        .aria_label(format!("Thinking: {}", if on { "On" } else { "Off" }))
                        .child(div().when(!on, |d| d.opacity(0.5)).child("Thinking"))
                        .on_click(cx.listener(|this, _, _, cx| this.menu_choice("thinking", cx)))
                        .into_any_element(),
                );
            }
            for (ix, control) in model.controls.iter().enumerate() {
                if Kind::from_id(&self.summary.provider) == Kind::OpenCode && control.id == "agent"
                {
                    continue;
                }
                let kind = ComposerMenu::Setting(ix + 1);
                let toggle = model_control_toggle(control);
                let open = !toggle && self.menu_is(kind);
                let selected = self
                    .settings
                    .model_settings
                    .get(&control.id)
                    .unwrap_or(&control.current);
                let value = control
                    .choices
                    .iter()
                    .find(|(value, _)| value == selected)
                    .map_or(selected.clone(), |(_, name)| name.clone());
                let toggle_id = format!("model-toggle:{}", control.id);
                let on = selected == "true";
                let title = if toggle {
                    format!("{}: {}", control.name, if on { "On" } else { "Off" })
                } else {
                    format!("{}: {value}", control.name)
                };
                pills.push(
                    text_control(format!("bot-control-{ix}").into(), open)
                        .max_w(px(112.))
                        .aria_label(title)
                        .when(!toggle, |d| {
                            d.aria_expanded(open)
                                .child(self.bot_ui.setting_anchors[ix + 1].probe())
                        })
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .when(toggle && !on, |d| d.opacity(0.5))
                                .child(if toggle { control.name.clone() } else { value }),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if toggle {
                                this.menu_choice(&toggle_id, cx);
                            } else {
                                this.toggle_menu(kind, window, cx);
                            }
                        }))
                        .into_any_element(),
                );
            }
        }
        pills
    }
    /// Under the box: attach and emoji on the left, the context meter on the
    /// right.
    /// The context meter beside the Bot composer's toolbar controls.
    fn bot_composer_tools(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let ratio = self.context.and_then(|usage| usage.ratio());
        let headline = ratio
            .map(|r| format!("{:.0}% context used", r * 100.))
            .unwrap_or_else(|| "No context used yet".into());
        let detail = self.context.map(|usage| {
            format!(
                "{} / {} tokens",
                native_code_core::context::format_tokens(usage.used),
                native_code_core::context::format_tokens(usage.window.unwrap_or(0))
            )
        });
        div()
            .ml_auto()
            .min_w_0()
            .flex()
            .items_center()
            .gap_1()
            .child(
                // A Bot is one long conversation; this is how full its
                // current thread is. It rotates threads itself.
                div()
                    .id("bot-context-meter")
                    .debug_selector(|| "bot-context-meter".into())
                    .role(Role::Image)
                    .aria_label(format!(
                        "{headline}{}",
                        detail
                            .as_ref()
                            .map(|s| format!(", {s}"))
                            .unwrap_or_default()
                    ))
                    .flex_shrink_0()
                    .size(px(26.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|s| s.bg(content(0.08)))
                    .child(self.context_anchor.probe())
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        this.context_hovered = *hovered;
                        cx.notify();
                    }))
                    .child(crate::context_meter::ring(ratio.unwrap_or(0.)))
                    .when(self.context_hovered, |d| {
                        d.child(
                            popover(
                                "bot-context-tooltip",
                                Anchor::Slot(self.context_anchor.clone()),
                            )
                            .side(Side::Top)
                            .align(Align::End)
                            .max_width(240.)
                            .padding(10.)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .text_size(px(12.))
                                    .line_height(px(16.))
                                    .text_color(content(1.))
                                    .child(headline)
                                    .when_some(detail, |d, detail| {
                                        d.child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(content(0.5))
                                                .child(detail),
                                        )
                                    }),
                            ),
                        )
                    }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;
    use native_code_core::{store::Store, transcript::Transcript};
    use serde_json::json;
    use std::sync::Mutex;

    #[gpui::test]
    fn long_reports_preserve_card_and_follow_up_positions(cx: &mut TestAppContext) {
        for report in [
            "x".repeat(native_code_core::transcript::ROW_BYTES + 1),
            "A finding\n".repeat(26),
            "**Habit report**\n\n🙂 café 漢字\n\n".repeat(100),
        ] {
            let mut store = Store::open_desktop(Path::new(":memory:")).unwrap();
            let session = store.create("codex", "/project").unwrap();
            let mut history = Transcript::default();
            history.begin("user");
            history.append("Earlier question");
            history.begin("assistant");
            history.append("Earlier reply");
            store.write_rows(session.id, 0, &history.rows).unwrap();
            let chat = cx.new(|cx| Conversation::new(session, Arc::new(Mutex::new(store)), cx));
            let (card_index, card, rows) = chat.update(cx, |chat, cx| {
                chat.loaded = true;
                chat.transcript
                    .update(cx, |view, cx| view.patch(0, history.rows.clone(), cx));
                chat.bot_post("assistant", report.clone(), cx).unwrap();
                let card_index = chat.bot_rows(cx).len();
                let mut card = json!({
                    "id":"report-card", "type":"document", "documentId":"report-document",
                    "title":"Bug triage", "summary":"Detailed findings 🙂. ".repeat(200),
                });
                chat.bot_post("bot-card", card.to_string(), cx).unwrap();
                card["title"] = json!("Updated bug triage");
                chat.bot_patch_card(card_index, "report-card", card.clone(), cx)
                    .unwrap();
                chat.bot_post("assistant", "Another report".into(), cx)
                    .unwrap();

                let rows = chat.bot_rows(cx);
                assert_eq!(&rows[..history.rows.len()], history.rows);
                assert_eq!(rows[history.rows.len()].role, "bot-system");
                assert_eq!(
                    rows[history.rows.len()..card_index]
                        .iter()
                        .filter(|row| row.role == "assistant")
                        .map(|row| row.text.as_str())
                        .collect::<String>(),
                    report,
                );
                assert!(
                    rows.iter()
                        .filter(|row| row.role == "assistant")
                        .all(|row| {
                            row.text.len() <= native_code_core::transcript::ROW_BYTES
                                && row.text.matches('\n').count() <= 12
                        })
                );
                assert_eq!(rows.iter().filter(|row| row.role == "bot-card").count(), 1);
                assert_eq!(
                    serde_json::from_str::<serde_json::Value>(&rows[card_index].text).unwrap(),
                    card,
                );
                assert_eq!(rows.last().unwrap().text, "Another report");
                (card_index, card, rows.to_vec())
            });
            // Card rows are written on the session's queue; wait for the
            // background commits before comparing the stored copy.
            cx.run_until_parked();
            let (session_id, store) = cx.update(|cx| {
                let chat = chat.read(cx);
                assert!(chat.card_save_error.is_none());
                (chat.summary.id, chat.store.clone())
            });
            let mut reloaded = locked(&store).unwrap().load(session_id).unwrap().rows;
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&reloaded[card_index].text).unwrap(),
                card,
            );
            // Restoring the card id can change JSON object field order.
            reloaded[card_index].text = rows[card_index].text.clone();
            assert_eq!(
                reloaded, rows,
                "reloading keeps the displayed rows and their message boundaries",
            );
        }
    }

    #[gpui::test]
    fn bot_composer_offers_steer_and_queue_affordances(cx: &mut TestAppContext) {
        let store = Store::open(Path::new(":memory:")).unwrap();
        let summary = store.create("codex", "/project").unwrap();
        let store = Arc::new(Mutex::new(store));
        let window = cx.update(|cx| {
            input::bind(cx);
            crate::popover::bind(cx);
            cx.set_global(crate::settings::Preferences {
                follow_up: "steer".into(),
                ..Default::default()
            });
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    let mut chat = Conversation::new(summary, store, cx);
                    chat.loaded = true;
                    chat
                })
            })
            .unwrap()
        });
        window
            .update(cx, |chat, _, cx| {
                chat.settings.bot = Some(native_code_core::agent::BotRuntime {
                    bot: Bot {
                        name: "Brody".into(),
                        ..Default::default()
                    },
                    root: PathBuf::from("/project"),
                    executable: PathBuf::from("/bin/codex"),
                });
                chat.busy = true;
                assert_eq!(
                    chat.follow_up_action(false, cx),
                    Some(("Steer", "queue-steer"))
                );
                assert_eq!(
                    chat.follow_up_action(true, cx),
                    Some(("Queue", "queue-list")),
                    "holding Ctrl/Cmd flips Steer to Queue"
                );
                chat.summary.provider = "fixture".into();
                assert_eq!(
                    chat.follow_up_action(false, cx),
                    Some(("Queue", "queue-list")),
                    "a harness without steering only advertises Queue"
                );
            })
            .unwrap();
    }

    #[gpui::test]
    fn the_bot_composer_addresses_the_bot_by_name(cx: &mut TestAppContext) {
        let store = Store::open(Path::new(":memory:")).unwrap();
        let session = store.create("codex", "/project").unwrap();
        let store = Arc::new(Mutex::new(store));
        let window = cx.update(|cx| {
            input::bind(cx);
            crate::popover::bind(cx);
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| Conversation::new(session, store, cx))
            })
            .unwrap()
        });
        window
            .update(cx, |chat, _, cx| {
                let bot = Bot {
                    name: "Brody".into(),
                    ..Default::default()
                };
                chat.settings.bot = Some(native_code_core::agent::BotRuntime {
                    bot,
                    root: PathBuf::from("/project"),
                    executable: PathBuf::from("/bin/codex"),
                });
                cx.notify();
            })
            .unwrap();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();
        window
            .update(visual, |chat, _, cx| {
                assert_eq!(
                    chat.input.read(cx).placeholder_text(),
                    "Send a message to Brody",
                    "the composer addresses the bot by name"
                );
            })
            .unwrap();
    }

    #[gpui::test]
    fn bot_composer_dictation_shows_states_and_inserts_without_sending(cx: &mut TestAppContext) {
        use native_code_core::stt::{DictationEvent, DictationPhase};
        let store = Store::open(Path::new(":memory:")).unwrap();
        let summary = store.create("codex", "/project").unwrap();
        let store = Arc::new(Mutex::new(store));
        let window = cx.update(|cx| {
            input::bind(cx);
            crate::popover::bind(cx);
            let prefs = crate::settings::Preferences::default();
            crate::theme::configure(&prefs, false);
            cx.set_global(prefs);
            cx.set_reduce_motion(true);
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    let mut chat = Conversation::new(summary, store, cx);
                    chat.loaded = true;
                    chat.status = "Ready".into();
                    chat.summary.has_messages = true;
                    chat
                })
            })
            .unwrap()
        });
        window
            .update(cx, |chat, window, cx| {
                chat.configure_bot(
                    Bot {
                        name: "Brody".into(),
                        ..Default::default()
                    },
                    PathBuf::from("/project"),
                    Default::default(),
                    cx,
                );
                window.focus(&chat.input.focus_handle(cx), cx);
                cx.notify();
            })
            .unwrap();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(
            visual.debug_bounds("composer-dictation").is_some(),
            "the Bot composer offers the microphone button"
        );
        assert!(visual.debug_bounds("composer-dictation-status").is_none());

        // Recording + live partial shows the status strip and the stop face.
        window
            .update(visual, |chat, _, cx| {
                chat.input
                    .update(cx, |i, cx| i.set_text("Draft:".into(), cx));
                chat.apply_dictation_event(DictationEvent::Phase(DictationPhase::Listening), cx);
                chat.apply_dictation_event(DictationEvent::Partial("hello bot".into()), cx);
            })
            .unwrap();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("composer-dictation-status").is_some());
        window
            .update(visual, |chat, _, _| {
                assert_eq!(
                    chat.dictation.button_face(),
                    ("square", "Stop dictation", true)
                );
            })
            .unwrap();

        // Final text lands in the Bot's input and never sends the message.
        let before = window
            .update(visual, |chat, _, cx| chat.bot_rows(cx).len())
            .unwrap();
        window
            .update(visual, |chat, _, cx| {
                chat.apply_dictation_event(
                    DictationEvent::Final {
                        text: "hello bot".into(),
                        language: "en".into(),
                    },
                    cx,
                );
            })
            .unwrap();
        visual.refresh().unwrap();
        window
            .update(visual, |chat, _, cx| {
                assert_eq!(chat.input.read(cx).content.as_ref(), "Draft: hello bot");
                assert_eq!(chat.bot_rows(cx).len(), before, "dictation never sends");
                assert!(!chat.busy);
                assert_eq!(chat.dictation.ui, crate::dictation::DictationUi::Idle);
            })
            .unwrap();

        // Esc cancels the active dictation without touching the draft.
        window
            .update(visual, |chat, _, cx| {
                chat.apply_dictation_event(DictationEvent::Phase(DictationPhase::Listening), cx);
                chat.apply_dictation_event(DictationEvent::Partial("discard".into()), cx);
            })
            .unwrap();
        visual.refresh().unwrap();
        visual.simulate_keystrokes("escape");
        visual.run_until_parked();
        window
            .update(visual, |chat, _, cx| {
                assert_eq!(chat.input.read(cx).content.as_ref(), "Draft: hello bot");
                assert_eq!(chat.dictation.ui, crate::dictation::DictationUi::Idle);
                assert!(chat.dictation.partial.is_empty());
            })
            .unwrap();

        // The dictation preference hides the microphone in Bot chats too.
        cx.update(|cx| {
            cx.update_global::<crate::settings::Preferences, _>(|prefs, _| prefs.dictation = false)
        });
        window.update(visual, |_, _, cx| cx.notify()).unwrap();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("composer-dictation").is_none());
    }

    #[test]
    fn the_empty_chat_suggests_openers_shaped_by_the_bots_projects() {
        let mut bot = Bot::default();
        let suggestions = greeting_suggestions(&bot);
        assert_eq!(suggestions.len(), 3);
        assert!(
            suggestions
                .iter()
                .any(|suggestion| suggestion.contains("workspace")),
            "without projects the chips point at its own workspace: {suggestions:?}"
        );
        bot.projects = vec!["/work/atlas-app".into()];
        let suggestions = greeting_suggestions(&bot);
        assert_eq!(suggestions.len(), 3);
        assert_eq!(suggestions[0], "Summarize what's happening in atlas-app");
        assert!(
            suggestions
                .iter()
                .any(|suggestion| suggestion == "What can you do?")
        );
    }
}
