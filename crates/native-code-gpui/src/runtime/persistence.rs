//! UI batches stay responsive while the shared JSON transcript is saved at a
//! bounded cadence. Delivery receipts and settled turns always flush immediately.
use super::*;
use std::time::Instant;

// Match the desktop's routine-save window. Accepted messages and settled turns
// still commit immediately, independently of this streaming debounce.
const SHARED_SAVE_INTERVAL: Duration = Duration::from_millis(650);
/// A save rewrites the whole stored conversation while holding the store the
/// interface also reads. Long histories therefore save less often, so that
/// streaming keeps the store busy a twentieth of the time at most.
const SAVE_COST_FACTOR: u32 = 20;
const MAX_SAVE_INTERVAL: Duration = Duration::from_secs(5);

pub(super) struct PendingSave {
    from: Option<usize>,
    context_dirty: bool,
    last_flush: Instant,
    interval: Duration,
    /// What the last save took, once it had the store.
    cost: Duration,
    context_owner: Option<(String, String)>,
}

impl PendingSave {
    pub(super) fn new(shared: bool, now: Instant) -> Self {
        Self {
            from: None,
            context_dirty: false,
            last_flush: now,
            interval: if shared {
                SHARED_SAVE_INTERVAL
            } else {
                Duration::ZERO
            },
            cost: Duration::ZERO,
            context_owner: None,
        }
    }

    pub(super) fn own_context(&mut self, provider: &str, account: &str) {
        self.context_owner = Some((provider.into(), account.into()));
    }

    pub(super) fn changed(&mut self, row: usize) {
        self.from = Some(self.from.map_or(row, |old| old.min(row)));
    }

    pub(super) fn context_changed(&mut self) {
        self.context_dirty = true;
    }

    fn interval(&self) -> Duration {
        if self.interval.is_zero() {
            return self.interval;
        }
        (self.cost * SAVE_COST_FACTOR).clamp(self.interval, MAX_SAVE_INTERVAL)
    }

    pub(super) fn due(&self, boundary: bool, now: Instant) -> bool {
        (self.from.is_some() || self.context_dirty)
            && (boundary || now.saturating_duration_since(self.last_flush) >= self.interval())
    }

    pub(super) fn flush(
        &mut self,
        store: &Database,
        session: i64,
        transcript: &Transcript,
        context: &native_code_core::context::Usage,
        now: Instant,
    ) -> Result<(), String> {
        if self.from.is_none() && !self.context_dirty {
            return Ok(());
        }
        let started = Instant::now();
        if let Some(from) = self.from {
            write_rows_releasing_lock(store, session, from, &transcript.rows[from..])?;
        }
        if self.context_dirty {
            // One hold for the account/provider check and the write itself.
            let store = locked(store)?;
            let selected = if let Some((provider, account)) = &self.context_owner {
                store
                    .session_account_id(session)?
                    .is_some_and(|selected| selected == *account)
                    && store.session_provider_matches(session, provider)?
            } else {
                true
            };
            if selected {
                store.save_context_usage(session, context)?;
            }
        }
        // Keep pending changes after a failed write so final cleanup retries.
        self.from = None;
        self.context_dirty = false;
        self.last_flush = now;
        self.cost = started.elapsed();
        Ok(())
    }

    pub(super) fn accept(
        &mut self,
        store: &Database,
        session: i64,
        from: usize,
        transcript: &Transcript,
        message: &str,
        now: Instant,
    ) -> Result<(), String> {
        let from = self.from.map_or(from, |old| old.min(from));
        locked(store)?.write_rows_with_message(
            session,
            from,
            &transcript.rows[from..],
            Some(message),
        )?;
        self.from = None;
        self.last_flush = now;
        Ok(())
    }
}

/// Saves rows through a prepared write so merging and JSON encoding happen
/// outside the writer lock. Blob sessions retry when another commit changed
/// the session since preparation; indexed and native stores use the regular
/// locked path.
fn write_rows_releasing_lock(
    store: &Database,
    session: i64,
    start: usize,
    rows: &[native_code_core::transcript::Row],
) -> Result<(), String> {
    for _ in 0..4 {
        let ticket = {
            let db = locked(store)?;
            db.write_ticket(session)
        };
        let Some(ticket) = ticket else {
            let mut db = locked(store)?;
            db.write_rows(session, start, rows)?;
            return Ok(());
        };
        let prepared = {
            let reader = crate::runtime::read_store(store);
            let db = reader.lock()?;
            db.prepare_shared_write(session, start, rows, None, ticket)?
        };
        let Some(prepared) = prepared else {
            let mut db = locked(store)?;
            db.write_rows(session, start, rows)?;
            return Ok(());
        };
        let mut db = locked(store)?;
        match db.commit_prepared_write(prepared)? {
            true => return Ok(()),
            false => continue,
        }
    }
    let mut db = locked(store)?;
    db.write_rows(session, start, rows)
}

pub(super) fn save_turn_receipt(
    store: &Database,
    session: i64,
    turn: usize,
    info: native_code_core::agent::TurnInfo,
) -> Result<(), String> {
    // Updates only this turn's receipt in the settings sidecar: the picker and
    // composer may change during the run, and their settings stay untouched.
    locked(store)?.save_turn_info(session, turn, &info)
}

/// Caches the settled reply's preview for Projects & threads so its list does
/// not have to decode conversations to show a snippet.
pub(super) fn save_turn_snippet(
    store: &Database,
    session: i64,
    snippet: &str,
) -> Result<(), String> {
    locked(store)?.update_session_snippet(session, snippet)
}

/// Captures the settled turn in the local usage ledger. Missing provider
/// metrics are still recorded (`has_token_data = false`) so the dashboard can
/// disclose excluded turns per provider.
#[allow(clippy::too_many_arguments)]
pub(super) fn record_turn_usage(
    store: &Database,
    session: i64,
    project: &str,
    bot_name: Option<&str>,
    bot_id: Option<&str>,
    turn: usize,
    info: &native_code_core::agent::TurnInfo,
    transcript: &Transcript,
    turn_start: usize,
) -> Result<(), String> {
    use native_code_core::usage_ledger::{PricingTable, Tokens, UsageRecord};
    let store = locked(store)?;
    let raw_model = info
        .model_id
        .as_deref()
        .map(str::trim)
        .filter(|model| !model.is_empty())
        .or_else(|| Some(info.model.trim()).filter(|model| !model.is_empty()))
        .unwrap_or("unknown");
    let model = PricingTable::normalize_model(raw_model);
    let model = if model.is_empty() {
        "unknown".to_owned()
    } else {
        model
    };
    let harness = if info.provider.trim().is_empty() {
        "unknown".to_owned()
    } else {
        info.provider.trim().to_owned()
    };
    let roster = native_code_core::bot::Roster::load(&store).ok();
    let explicit = bot_name
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned);
    let owner = roster
        .as_ref()
        .and_then(|roster| roster.owner_of_session(session));
    let agent = explicit
        .clone()
        .or_else(|| {
            owner
                .map(|bot| bot.name.trim().to_owned())
                .filter(|name| !name.is_empty())
        })
        .unwrap_or_else(|| "Main".into());
    let agent_id = bot_id
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            explicit.as_ref().and_then(|name| {
                roster.as_ref()?.bots.iter().find_map(|bot| {
                    (bot.name.trim() == name || bot.label() == *name).then(|| bot.id.clone())
                })
            })
        })
        .or_else(|| owner.map(|bot| bot.id.clone()))
        .unwrap_or_default();
    let completed = info
        .completed_at
        .or(info.started_at)
        .unwrap_or_else(native_code_core::time::now_ms);
    let at_ms = i64::try_from(completed).unwrap_or(i64::MAX);
    let day = native_code_core::usage_ledger::local_day(at_ms);
    let turn_key = info
        .provider_turn_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(|id| format!("turn:{id}"))
        .unwrap_or_else(|| format!("row:{turn}"));
    let turning = transcript.rows.get(turn_start..).unwrap_or(&[]);
    let user_messages = turning
        .iter()
        .filter(|row| row.first && row.role == "user")
        .count() as u64;
    let assistant_messages = turning
        .iter()
        .filter(|row| row.first && row.role == "assistant" && !row.text.trim().is_empty())
        .count() as u64;
    let metrics = info.metrics.filter(|metrics| metrics.reported());
    let has_token_data = metrics.is_some();
    let tokens = metrics.map(Tokens::from_metrics).unwrap_or_default();
    let pricing = store
        .usage_pricing()
        .unwrap_or_else(|_| PricingTable::builtin());
    let mut record = UsageRecord {
        session_id: session,
        turn_key,
        at_ms,
        day,
        project: project.to_owned(),
        agent,
        agent_id,
        model,
        harness,
        tokens,
        user_messages,
        assistant_messages,
        has_token_data,
        cost_usd: None,
    };
    record.estimate_cost(&pricing);
    let result = store.record_usage(&record);
    if result.is_ok() {
        super::note_usage_recorded();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use native_code_core::follow_up::{Message, State};

    fn conversation() -> (Database, i64, Transcript) {
        let mut store = Store::open_desktop(std::path::Path::new(":memory:")).unwrap();
        let session = store.create("codex", "/project").unwrap();
        let mut transcript = Transcript::default();
        transcript.begin("user");
        transcript.append("Prompt");
        transcript.begin("assistant");
        store.write_rows(session.id, 0, &transcript.rows).unwrap();
        (Arc::new(Mutex::new(store)), session.id, transcript)
    }

    #[test]
    fn token_batches_coalesce_but_final_stop_flush_preserves_all_pending_rows() {
        let (store, id, mut transcript) = conversation();
        let now = Instant::now();
        let mut pending = PendingSave::new(true, now);
        for text in ["One ", "two ", "three"] {
            pending.changed(transcript.append(text));
        }
        assert!(!pending.due(false, now + Duration::from_millis(200)));
        assert!(!pending.due(false, now + Duration::from_millis(600)));
        assert!(pending.due(true, now + Duration::from_millis(200)));
        assert!(pending.due(false, now + SHARED_SAVE_INTERVAL));
        assert!(
            locked(&store).unwrap().load(id).unwrap().rows[1]
                .text
                .is_empty()
        );
        let stopped = transcript.begin("error");
        transcript.append("Stopped");
        pending.changed(stopped);
        pending
            .flush(&store, id, &transcript, &Default::default(), now)
            .unwrap();
        assert_eq!(
            locked(&store).unwrap().load(id).unwrap().rows,
            transcript.rows
        );
        assert!(!pending.due(true, now));
    }

    #[test]
    fn accepted_queue_message_flushes_prior_tokens_and_its_receipt_atomically() {
        let (store, id, mut transcript) = conversation();
        locked(&store)
            .unwrap()
            .save_follow_ups(
                id,
                &State {
                    revision: 1,
                    messages: vec![Message {
                        id: "queued".into(),
                        text: "Next".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            )
            .unwrap();
        let now = Instant::now();
        let mut pending = PendingSave::new(true, now);
        pending.changed(transcript.append("Still streaming"));
        let from = transcript.begin("user");
        transcript.append("Next");
        pending
            .accept(&store, id, from, &transcript, "queued", now)
            .unwrap();
        let store = locked(&store).unwrap();
        assert_eq!(store.load(id).unwrap().rows, transcript.rows);
        assert!(store.follow_ups(id).unwrap().messages.is_empty());
        assert_eq!(
            store
                .setting(&format!("bot-delivered:{id}:queued"))
                .unwrap(),
            Some("1".into())
        );
    }

    #[test]
    fn expensive_saves_are_spaced_out_but_boundaries_still_commit_at_once() {
        let now = Instant::now();
        let after = |ms| now + Duration::from_millis(ms);
        let mut pending = PendingSave::new(true, now);
        pending.changed(0);
        pending.cost = Duration::from_millis(5);
        assert!(pending.due(false, after(650)));
        pending.cost = Duration::from_millis(100);
        assert!(!pending.due(false, after(1_999)));
        assert!(pending.due(false, after(2_000)));
        assert!(pending.due(true, after(1)));
        pending.cost = Duration::from_secs(3);
        assert!(!pending.due(false, after(4_999)));
        assert!(pending.due(false, after(5_000)));
    }

    #[test]
    fn legacy_row_store_keeps_incremental_save_behavior() {
        let now = Instant::now();
        let mut pending = PendingSave::new(false, now);
        pending.changed(0);
        assert!(pending.due(false, now));
    }

    #[test]
    fn settled_turn_receipt_persists_without_a_view_and_keeps_newer_picker_settings() {
        let (store, id, transcript) = conversation();
        let mut settings = locked(&store).unwrap().agent_settings(id).unwrap().unwrap();
        settings.revision = 42;
        settings.model = Some("next-turn-model".into());
        locked(&store)
            .unwrap()
            .save_agent_settings(id, &settings)
            .unwrap();
        let started_at = transcript.rows[0].sent_at.unwrap();
        save_turn_receipt(
            &store,
            id,
            1,
            native_code_core::agent::TurnInfo {
                provider: "codex".into(),
                model: "Turn Model".into(),
                model_id: Some("turn-model".into()),
                provider_turn_id: Some("turn-id".into()),
                started_at: Some(started_at),
                duration_ms: 9000,
                duration_known: true,
                completed_at: Some(started_at + 9000),
                metrics: Some(native_code_core::agent::TurnMetrics {
                    output_tokens: 5,
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .unwrap();
        let store = locked(&store).unwrap();
        let saved = store.agent_settings(id).unwrap().unwrap();
        assert_eq!(saved.revision, 42);
        assert_eq!(saved.model.as_deref(), Some("next-turn-model"));
        assert_eq!(saved.turns[&1].model, "Turn Model");
        assert_eq!(saved.turns[&1].duration_ms, 9000);
        assert_eq!(saved.turns[&1].provider_turn_id.as_deref(), Some("turn-id"));
        assert_eq!(store.load(id).unwrap().rows, transcript.rows);
    }

    #[test]
    fn turn_usage_ledger_records_tokens_messages_bot_model_cost_and_missing_providers() {
        use native_code_core::{
            agent::{TurnInfo, TurnMetrics},
            usage_ledger::UsageRange,
        };
        let store = Arc::new(Mutex::new(
            Store::open(std::path::Path::new(":memory:")).unwrap(),
        ));
        let session = locked(&store).unwrap().create("claude", "/repo").unwrap();
        let mut transcript = Transcript::default();
        transcript.begin("user");
        transcript.append("Prompt");
        transcript.begin("assistant");
        transcript.append("Answer");
        let completed = 1_797_806_400_000_u64;
        let info = TurnInfo {
            provider: "claude".into(),
            model: "Sonnet".into(),
            model_id: Some("claude:claude-sonnet-5".into()),
            provider_turn_id: Some("turn-1".into()),
            started_at: Some(completed - 1_000),
            completed_at: Some(completed),
            duration_ms: 1_000,
            duration_known: true,
            metrics: Some(TurnMetrics {
                input_tokens: 1_000_000,
                output_tokens: 500_000,
                cache_read_tokens: 1_000_000,
                cache_write_tokens: 0,
                cache_hit_percent: Some(50.),
            }),
            ..Default::default()
        };
        record_turn_usage(
            &store,
            session.id,
            "/repo",
            Some("Memoria"),
            Some("bot-memoria"),
            1,
            &info,
            &transcript,
            0,
        )
        .unwrap();
        // Re-recording the same provider turn or session row is idempotent.
        record_turn_usage(
            &store,
            session.id,
            "/repo",
            Some("Memoria"),
            Some("bot-memoria"),
            1,
            &info,
            &transcript,
            0,
        )
        .unwrap();
        let day = native_code_core::usage_ledger::local_day(completed as i64);
        let summary = locked(&store)
            .unwrap()
            .usage_summary_between(UsageRange::Today, &day, &day)
            .unwrap();
        assert_eq!(summary.totals.turns, 1);
        assert_eq!(summary.totals.tokens.input, 1_000_000);
        assert_eq!(summary.totals.tokens.output, 500_000);
        assert_eq!(summary.totals.tokens.cache_read, 1_000_000);
        assert_eq!(summary.totals.user_messages, 1);
        assert_eq!(summary.totals.assistant_messages, 1);
        // Claude Sonnet 5: $2 input, $10 output, $0.20 cache read per MTok.
        assert!((summary.totals.cost_usd - 7.2).abs() < 1e-9);
        assert_eq!(summary.by_model[0].key, "claude-sonnet-5");
        assert_eq!(summary.by_agent[0].key, "Memoria");
        assert_eq!(summary.by_harness[0].key, "claude");

        // A provider turn with no token metadata is stored for disclosure but
        // excluded from totals.
        let missing = TurnInfo {
            provider: "mistral-vibe".into(),
            model: "mistral-large-4".into(),
            provider_turn_id: Some("turn-2".into()),
            started_at: Some(completed),
            completed_at: Some(completed + 1_000),
            metrics: None,
            ..Default::default()
        };
        record_turn_usage(
            &store,
            session.id,
            "/repo",
            Some("Memoria"),
            Some("bot-memoria"),
            2,
            &missing,
            &transcript,
            0,
        )
        .unwrap();
        let summary = locked(&store)
            .unwrap()
            .usage_summary_between(UsageRange::Today, &day, &day)
            .unwrap();
        assert_eq!(summary.totals.turns, 1);
        assert_eq!(summary.missing.len(), 1);
        assert_eq!(summary.missing[0].harness, "mistral-vibe");
        assert_eq!(
            native_code_core::usage_ledger::missing_usage_note(&summary.missing).unwrap(),
            "Some turns with Mistral Vibe have no token data. These totals do not include them."
        );

        // Without an explicit Bot context, a Bot's own chat resolves from the roster.
        let mut roster = native_code_core::bot::Roster::default();
        let bot = roster.create(Vec::new());
        let bot_id = bot.id.clone();
        {
            let bot = roster.get_mut(&bot_id).unwrap();
            bot.name = "Developer".into();
            bot.session_id = Some(session.id);
        }
        roster.save(&locked(&store).unwrap()).unwrap();
        let mut bot_turn = info.clone();
        bot_turn.provider_turn_id = Some("turn-3".into());
        record_turn_usage(
            &store,
            session.id,
            "/repo",
            None,
            None,
            3,
            &bot_turn,
            &transcript,
            0,
        )
        .unwrap();
        let summary = locked(&store)
            .unwrap()
            .usage_summary_between(UsageRange::Today, &day, &day)
            .unwrap();
        assert_eq!(summary.totals.turns, 2);
        assert!(summary.by_agent.iter().any(|row| row.key == "Developer"));
    }

    #[test]
    fn cancelled_initial_delivery_replays_accepted_rows_in_the_final_update() {
        let (store, id, history) = conversation();
        let mut summary = locked(&store).unwrap().sessions().unwrap().pop().unwrap();
        // Even a regression in cancellation must never launch a real provider.
        summary.provider = "invalid-test-provider".into();
        let (tx, rx) = async_channel::bounded(8);
        let (_control, controls) = std::sync::mpsc::channel();
        run_turn(
            summary,
            "Accepted before stopping".into(),
            Settings::default(),
            controls,
            store.clone(),
            Arc::new(AtomicBool::new(true)),
            tx,
        );
        let result = rx.try_recv().unwrap();
        assert!(result.finished);
        assert_eq!(result.status, "Ready");
        assert_eq!(result.start, history.rows.len());
        assert_eq!(result.rows.len(), 2);
        assert_eq!(result.rows[0].text, "Accepted before stopping");
        assert_eq!(result.rows[1].role, "assistant");
        let mut visible = history.rows;
        visible.extend(result.rows);
        assert_eq!(visible, locked(&store).unwrap().load(id).unwrap().rows);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn rejected_preflight_preserves_existing_history_without_a_provider_launch() {
        let (store, id, transcript) = conversation();
        let summary = locked(&store).unwrap().sessions().unwrap().pop().unwrap();
        let (tx, rx) = async_channel::bounded(2);
        let (_control, controls) = std::sync::mpsc::channel();
        run_turn(
            summary,
            "Unsent".into(),
            Settings {
                worktree_removed: true,
                bot_message_id: Some("not-accepted".into()),
                ..Default::default()
            },
            controls,
            store.clone(),
            Arc::new(AtomicBool::new(false)),
            tx,
        );
        let result = rx.try_recv().unwrap();
        assert!(result.finished);
        assert!(result.status.contains("worktree"));
        assert!(result.rows.is_empty());
        assert!(
            result.delivered.is_none(),
            "Rejected messages must stay queued"
        );
        assert_eq!(
            locked(&store).unwrap().load(id).unwrap().rows,
            transcript.rows
        );
    }

    #[test]
    fn worktree_creation_follows_message_acceptance_and_reports_the_checkout_in_the_final_update() {
        let root = std::env::temp_dir().join(format!(
            "native-code-optimistic-worktree-{}",
            native_code_core::bot::new_id()
        ));
        let repo = root.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        for args in [
            vec!["init", "-q"],
            vec![
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "--allow-empty",
                "-qm",
                "Initial",
            ],
        ] {
            let result = std::process::Command::new("git")
                .current_dir(&repo)
                .args(args)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
        }
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let mut summary = store.create("codex", repo.to_str().unwrap()).unwrap();
        summary.provider = "invalid-test-provider".into();
        let id = summary.id;
        let store = Arc::new(Mutex::new(store));
        let (tx, rx) = async_channel::bounded(8);
        let (_control, controls) = std::sync::mpsc::channel();
        run_turn(
            summary,
            "Create the checkout".into(),
            Settings {
                new_worktree: true,
                ..Default::default()
            },
            controls,
            store.clone(),
            Arc::new(AtomicBool::new(false)),
            tx,
        );
        let first = rx.try_recv().unwrap();
        assert!(!first.finished);
        assert_eq!(first.status, "Creating worktree…");
        assert_eq!(first.rows[0].text, "Create the checkout");
        assert!(first.worktree_cwd.is_none());
        let created = rx.try_recv().unwrap();
        let cwd = created.worktree_cwd.unwrap();
        assert!(std::path::Path::new(&cwd).is_dir());
        let finished = rx.try_recv().unwrap();
        assert!(finished.finished);
        assert_eq!(finished.worktree_cwd.as_deref(), Some(cwd.as_str()));
        let store = locked(&store).unwrap();
        let settings = store.agent_settings(id).unwrap().unwrap();
        assert!(!settings.new_worktree);
        assert_eq!(settings.worktree_cwd.as_deref(), Some(cwd.as_str()));
        let rows = store.load(id).unwrap().rows;
        assert_eq!(
            rows.iter()
                .filter(|row| row.first && row.is_prompt())
                .count(),
            1
        );
        assert_eq!(rows[0].text, "Create the checkout");
        std::fs::remove_dir_all(root).unwrap();
    }
}
