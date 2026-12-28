//! Bot-side Proactivity orchestration: persisted policy and follow-up board,
//! delivery into each Bot's main chat, and the app action that lets an agent
//! propose a follow-up directly.
use super::*;
use native_code_core::proactivity as product;
use native_code_core::proactivity::{Board, Proposal, Raw, Settings};
use serde_json::{Value, json};

/// Pending report marker for a proactive follow-up. The dispatch loop strips
/// it before posting so the chat only shows the Bot's message.
pub(super) const PROACTIVE_REPORT: &str = "proactive-report:";

/// Board changes the Settings page can ask for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ProactivityAction {
    Complete(String),
    Dismiss(String),
    Clear {
        agent: Option<String>,
        pending: bool,
        history: bool,
    },
}

impl Bots {
    pub(crate) fn proactivity_settings(&self) -> &Settings {
        &self.proactivity
    }
    pub(crate) fn proactivity_board(&self) -> &Board {
        &self.proactivity_board
    }
    /// Replaces the global policy after normalizing it against the roster and
    /// persists it. The Settings page emits one of these per control change.
    pub(crate) fn set_proactivity(&mut self, mut settings: Settings, cx: &mut Context<Self>) {
        settings.normalize(&self.roster);
        if settings == self.proactivity {
            return;
        }
        self.proactivity = settings;
        self.persist_proactivity(cx);
    }
    pub(crate) fn proactivity_action(&mut self, action: ProactivityAction, cx: &mut Context<Self>) {
        let now = native_code_core::time::now_ms();
        let changed = match action {
            ProactivityAction::Complete(id) => self.proactivity_board.complete(&id, now).is_some(),
            ProactivityAction::Dismiss(id) => self.proactivity_board.dismiss(&id, now).is_some(),
            ProactivityAction::Clear {
                agent,
                pending,
                history,
            } => {
                self.proactivity_board
                    .clear(agent.as_deref(), pending, history)
                    > 0
            }
        };
        if changed {
            self.persist_proactivity(cx);
        }
    }
    fn persist_proactivity(&mut self, cx: &mut Context<Self>) -> bool {
        let saved = locked(&self.store).and_then(|db| {
            product::save(&db, &self.proactivity)?;
            product::save_board(&db, &self.proactivity_board)
        });
        let ok = match saved {
            Ok(()) => true,
            Err(error) => {
                self.error = Some(error);
                false
            }
        };
        self.changed(cx);
        cx.emit(ProactivityChanged);
        ok
    }
    /// Shows the Bot chat/thread a follow-up points at, so the Settings board
    /// can open the source without hiding which Bot proposed it.
    pub(crate) fn open_followup(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(proposal) = self
            .proactivity_board
            .pending
            .iter()
            .chain(self.proactivity_board.history.iter())
            .find(|item| item.id == id)
            .cloned()
        else {
            return false;
        };
        let Some(bot) = self.roster.get(&proposal.agent_id).cloned() else {
            return false;
        };
        if bot.archived {
            return false;
        }
        let thread = proposal.thread.clone().or_else(|| {
            proposal
                .session
                .and_then(|session| bot.thread_of_session(session).map(str::to_owned))
        });
        if let Some(thread) = thread
            && bot.is_live_thread(&thread)
        {
            self.select_thread(&proposal.agent_id, &thread, window, cx);
            return true;
        }
        self.open(&proposal.agent_id, window, cx);
        true
    }
    /// App action `proactivity.propose`: an agent or automation files a real
    /// follow-up through the same admission, dedupe and notice rules as a
    /// scheduled check. Returns the admitted proposal and whether it was
    /// delivered as a chat notice now.
    pub(crate) fn propose_followup(
        &mut self,
        input: &Value,
        fallback_agent: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Result<Value, String> {
        let raw = product::raw_from_value(input)?;
        let mut settings = self.proactivity.clone();
        settings.normalize(&self.roster);
        let agent = input
            .get("agent")
            .or_else(|| input.get("agentId"))
            .or_else(|| input.get("botId"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .or_else(|| fallback_agent.map(str::to_owned))
            .or_else(|| settings.agents(&self.roster).into_iter().next())
            .ok_or_else(|| {
                "No agent is selected for Proactivity. Choose a lead first.".to_owned()
            })?;
        if !settings.agents(&self.roster).contains(&agent) {
            return Err(format!("Agent {agent} is not selected for Proactivity"));
        }
        let now = native_code_core::time::now_ms();
        let previous_board = self.proactivity_board.clone();
        let proposal = product::admit(
            &settings,
            &self.roster,
            &mut self.proactivity_board,
            &agent,
            &raw,
            now,
        )
        .map_err(|rejection| rejection.message().to_owned())?;
        let delivered = self
            .proactivity_board
            .mark_delivered(&settings, &self.roster, now);
        let delivered_now = delivered.iter().any(|item| item.id == proposal.id);
        if !self.persist_proactivity(cx) {
            self.proactivity_board = previous_board;
            return Err(self
                .error
                .clone()
                .unwrap_or_else(|| "Could not save the follow-up proposal".to_owned()));
        }
        self.queue_followups(delivered, cx);
        Ok(json!({"proposal": proposal, "delivered": delivered_now}))
    }
    /// Marks an agent check as started so the next tick does not claim it
    /// again while the side session runs.
    pub(super) fn mark_proactivity_started(
        &mut self,
        agent: &str,
        now: u64,
        cx: &mut Context<Self>,
    ) {
        self.proactivity_board.mark_started(agent, now);
        let saved =
            locked(&self.store).and_then(|db| product::save_board(&db, &self.proactivity_board));
        if let Err(error) = saved {
            self.error = Some(error);
        }
        cx.emit(ProactivityChanged);
    }
    /// A check with nothing to look at cost no model call; count it as quiet
    /// so the interval backs off.
    pub(super) fn mark_proactivity_quiet(&mut self, agent: &str, now: u64, cx: &mut Context<Self>) {
        self.proactivity_board.mark_check(agent, now, false);
        self.persist_proactivity(cx);
    }
    /// Settles a proactivity run: admit its parsed proposals under the
    /// deterministic multi-agent policy, record the check and deliver any
    /// follow-ups that may become chat notices now.
    pub(super) fn finish_proactivity_run(
        &mut self,
        agent: &str,
        raws: Vec<Raw>,
        cx: &mut Context<Self>,
    ) {
        let now = native_code_core::time::now_ms();
        let previous_settings = self.proactivity.clone();
        let previous_board = self.proactivity_board.clone();
        let mut settings = self.proactivity.clone();
        settings.normalize(&self.roster);
        self.proactivity = settings.clone();
        let admitted = product::plan(
            &settings,
            &self.roster,
            &mut self.proactivity_board,
            &[(agent.to_owned(), raws)],
            now,
        );
        self.proactivity_board
            .mark_check(agent, now, !admitted.is_empty());
        let delivered = self
            .proactivity_board
            .mark_delivered(&settings, &self.roster, now);
        if !self.persist_proactivity(cx) {
            self.proactivity = previous_settings;
            self.proactivity_board = previous_board;
            return;
        }
        self.queue_followups(delivered, cx);
    }
    /// Delivers pending follow-ups that became eligible without a new model
    /// run: the notice window opened, a Bot left its quiet hours, a cooldown
    /// expired, or notices were turned back on. Runs on the scheduler tick.
    pub(super) fn flush_proactivity_notices(&mut self, cx: &mut Context<Self>) {
        if !self.proactivity.enabled {
            return;
        }
        let settings = self.proactivity.clone();
        let now = native_code_core::time::now_ms();
        let previous_board = self.proactivity_board.clone();
        let delivered = self
            .proactivity_board
            .mark_delivered(&settings, &self.roster, now);
        if delivered.is_empty() {
            return;
        }
        if !self.persist_proactivity(cx) {
            self.proactivity_board = previous_board;
            return;
        }
        self.queue_followups(delivered, cx);
    }
    /// Queues each delivered follow-up as a message in its Bot's main chat.
    /// `save` dispatches the pending report once the roster is persisted, and
    /// `NotificationProactivity` reaches the shell when it is actually posted.
    fn queue_followups(&mut self, delivered: Vec<Proposal>, cx: &mut Context<Self>) {
        if delivered.is_empty() {
            return;
        }
        let mut touched = Vec::new();
        for proposal in delivered {
            let Some(bot) = self.roster.get_mut(&proposal.agent_id) else {
                continue;
            };
            if bot.archived {
                continue;
            }
            bot.pending_reports.push(format!(
                "{PROACTIVE_REPORT}{}\n{}",
                proposal.id,
                proposal.message()
            ));
            touched.push(bot.id.clone());
        }
        for bot in touched {
            self.ensure_chat(&bot, cx);
        }
        self.save(cx);
        self.changed(cx);
    }
}
