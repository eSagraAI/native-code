//! Persistent spending budgets backed by the local usage ledger.
use super::usage_ledger::has_ledger;
use super::Store;
use crate::usage_ledger::budget::overview_from_statuses;
use crate::usage_ledger::{
    local_day, BudgetBlock, BudgetConfig, BudgetEvaluation, BudgetEvent, BudgetEventKind,
    BudgetOverview, BudgetRule, BudgetScopeState, BudgetSpend, BudgetStatus, BudgetTarget,
};
use rusqlite::{params, Connection};
use std::collections::BTreeMap;

const BUDGET_SETTING: &str = "usage-budgets";

fn rule_for<'a>(config: &'a BudgetConfig, target: &BudgetTarget) -> Option<&'a BudgetRule> {
    match target {
        BudgetTarget::Global => config.global.as_ref(),
        BudgetTarget::Bot { id, .. } => config.bots.get(id),
    }
}

impl Store {
    /// Budget settings persisted in the native sidecar. A missing setting is a
    /// valid empty configuration; existing pricing/ledger data is untouched.
    pub fn usage_budget_config(&self) -> Result<BudgetConfig, String> {
        match self.setting(BUDGET_SETTING)? {
            Some(raw) if !raw.trim().is_empty() => BudgetConfig::from_json(&raw),
            _ => Ok(BudgetConfig::default()),
        }
    }

    pub fn save_usage_budget_config(&self, config: &BudgetConfig) -> Result<(), String> {
        self.save_setting(BUDGET_SETTING, &config.to_json()?)
    }

    /// Creates, replaces or removes one budget. Editing a rule clears a manual
    /// resume marker so the new cap takes effect immediately; removing it also
    /// drops threshold/pause markers for that scope.
    pub fn set_usage_budget(
        &self,
        target: &BudgetTarget,
        rule: Option<BudgetRule>,
    ) -> Result<BudgetConfig, String> {
        if let Some(rule) = &rule {
            rule.validate()?;
        }
        let mut config = self.usage_budget_config()?;
        let key = target.scope_key();
        match target {
            BudgetTarget::Global => config.global = rule.clone(),
            BudgetTarget::Bot { id, .. } => match &rule {
                Some(rule) => {
                    config.bots.insert(id.clone(), rule.clone());
                }
                None => {
                    config.bots.remove(id);
                }
            },
        }
        if rule.is_some() {
            if let Some(state) = config.state.get_mut(&key) {
                state.resumed_period = None;
            }
        } else {
            config.state.remove(&key);
        }
        self.save_usage_budget_config(&config)?;
        Ok(config)
    }

    pub fn usage_budget_status(
        &self,
        target: &BudgetTarget,
        now_ms: i64,
    ) -> Result<Option<BudgetStatus>, String> {
        let config = self.usage_budget_config()?;
        let Some(rule) = rule_for(&config, target) else {
            return Ok(None);
        };
        self.usage_budget_status_on_day(&config, target, rule, &local_day(now_ms))
            .map(Some)
    }

    pub fn usage_budget_overview(
        &self,
        bots: &[(String, String)],
        now_ms: i64,
    ) -> Result<BudgetOverview, String> {
        let config = self.usage_budget_config()?;
        self.usage_budget_overview_on_day(config, bots, &local_day(now_ms))
    }

    /// Computes statuses and persists any newly crossed period markers. Each
    /// warning and pause event is returned once per period.
    pub fn evaluate_usage_budgets(
        &self,
        bots: &[(String, String)],
        now_ms: i64,
    ) -> Result<BudgetEvaluation, String> {
        self.evaluate_usage_budgets_on_day(bots, &local_day(now_ms))
    }

    fn evaluate_usage_budgets_on_day(
        &self,
        bots: &[(String, String)],
        day: &str,
    ) -> Result<BudgetEvaluation, String> {
        let config = self.usage_budget_config()?;
        let original = config.clone();
        let evaluation = self.evaluate_with_config_on_day(config, bots, day)?;
        if evaluation.overview.config != original {
            self.save_usage_budget_config(&evaluation.overview.config)?;
        }
        Ok(evaluation)
    }

    /// Gate for new turns/messages. Returns the first blocking rule (global
    /// first, then the Bot override), if any.
    pub fn usage_budget_block(
        &self,
        bot: Option<(&str, &str)>,
        now_ms: i64,
    ) -> Result<Option<BudgetBlock>, String> {
        let config = self.usage_budget_config()?;
        self.usage_budget_block_on_day(&config, bot, &local_day(now_ms))
    }

    /// Manually allows a capped scope for the rest of the current period.
    pub fn resume_usage_budget(
        &self,
        target: &BudgetTarget,
        now_ms: i64,
    ) -> Result<BudgetStatus, String> {
        self.resume_usage_budget_on_day(target, &local_day(now_ms))
    }

    fn usage_budget_status_on_day(
        &self,
        config: &BudgetConfig,
        target: &BudgetTarget,
        rule: &BudgetRule,
        day: &str,
    ) -> Result<BudgetStatus, String> {
        let (from, to) = rule
            .period
            .bounds_for_day(day)
            .ok_or_else(|| format!("Invalid budget day: {day}"))?;
        let period_key = rule
            .period
            .period_key(day)
            .ok_or_else(|| format!("Invalid budget day: {day}"))?;
        let spend = self.budget_spend(target, &from, &to)?;
        let state = config
            .state
            .get(&target.scope_key())
            .cloned()
            .unwrap_or_default();
        Ok(crate::usage_ledger::budget::evaluate_status(
            target.clone(),
            rule,
            &state,
            from,
            to,
            period_key,
            spend,
        ))
    }

    fn usage_budget_overview_on_day(
        &self,
        config: BudgetConfig,
        bots: &[(String, String)],
        day: &str,
    ) -> Result<BudgetOverview, String> {
        let global = match &config.global {
            Some(rule) => {
                Some(self.usage_budget_status_on_day(&config, &BudgetTarget::Global, rule, day)?)
            }
            None => None,
        };
        let names: BTreeMap<&str, &str> = bots
            .iter()
            .map(|(id, name)| (id.as_str(), name.as_str()))
            .collect();
        let mut overrides = BTreeMap::new();
        for (id, rule) in &config.bots {
            let name = names.get(id.as_str()).copied().unwrap_or(id.as_str());
            let target = BudgetTarget::bot(id.clone(), name);
            overrides.insert(
                id.clone(),
                self.usage_budget_status_on_day(&config, &target, rule, day)?,
            );
        }
        Ok(overview_from_statuses(config, global, overrides, bots))
    }

    fn evaluate_with_config_on_day(
        &self,
        mut config: BudgetConfig,
        bots: &[(String, String)],
        day: &str,
    ) -> Result<BudgetEvaluation, String> {
        let global = match &config.global {
            Some(rule) => {
                Some(self.usage_budget_status_on_day(&config, &BudgetTarget::Global, rule, day)?)
            }
            None => None,
        };
        let names: BTreeMap<&str, &str> = bots
            .iter()
            .map(|(id, name)| (id.as_str(), name.as_str()))
            .collect();
        let mut configured_bots = BTreeMap::new();
        for (id, rule) in &config.bots {
            let name = names.get(id.as_str()).copied().unwrap_or(id.as_str());
            let target = BudgetTarget::bot(id.clone(), name);
            configured_bots.insert(
                id.clone(),
                self.usage_budget_status_on_day(&config, &target, rule, day)?,
            );
        }
        let mut statuses: Vec<&BudgetStatus> = Vec::new();
        if let Some(status) = &global {
            statuses.push(status);
        }
        statuses.extend(configured_bots.values());

        let mut events = Vec::new();
        for status in &statuses {
            let key = status.target.scope_key();
            let period = status.period_key.as_str();
            let state = config.state.entry(key).or_default();
            if status.paused {
                // A direct jump from below the threshold to over 100% emits a
                // single pause notice (never a duplicate warning).
                if state.paused_period.as_deref() != Some(period) {
                    state.paused_period = Some(status.period_key.clone());
                    state.warned_period = Some(status.period_key.clone());
                    events.push(BudgetEvent {
                        target: status.target.clone(),
                        kind: BudgetEventKind::Paused,
                        status: (*status).clone(),
                        message: status.paused_message(),
                    });
                } else if state.warned_period.as_deref() != Some(period)
                    && status.percent_used >= status.warning_percent
                {
                    state.warned_period = Some(status.period_key.clone());
                }
            } else if status.percent_used >= status.warning_percent
                && state.warned_period.as_deref() != Some(period)
            {
                state.warned_period = Some(status.period_key.clone());
                events.push(BudgetEvent {
                    target: status.target.clone(),
                    kind: BudgetEventKind::Warning,
                    status: (*status).clone(),
                    message: status.warning_message(),
                });
            }
        }
        let overview = overview_from_statuses(config, global, configured_bots, bots);
        Ok(BudgetEvaluation { overview, events })
    }

    fn usage_budget_block_on_day(
        &self,
        config: &BudgetConfig,
        bot: Option<(&str, &str)>,
        day: &str,
    ) -> Result<Option<BudgetBlock>, String> {
        if let Some(rule) = &config.global {
            let status =
                self.usage_budget_status_on_day(config, &BudgetTarget::Global, rule, day)?;
            if status.paused {
                return Ok(Some(BudgetBlock {
                    target: status.target.clone(),
                    message: status.paused_message(),
                    status,
                }));
            }
        }
        if let Some((id, name)) = bot {
            if let Some(rule) = config.bots.get(id) {
                let target = BudgetTarget::bot(id, name);
                let status = self.usage_budget_status_on_day(config, &target, rule, day)?;
                if status.paused {
                    return Ok(Some(BudgetBlock {
                        target: status.target.clone(),
                        message: status.paused_message(),
                        status,
                    }));
                }
            }
        }
        Ok(None)
    }

    fn resume_usage_budget_on_day(
        &self,
        target: &BudgetTarget,
        day: &str,
    ) -> Result<BudgetStatus, String> {
        let mut config = self.usage_budget_config()?;
        let rule = rule_for(&config, target)
            .cloned()
            .ok_or_else(|| "No budget is configured for this scope".to_owned())?;
        let status = self.usage_budget_status_on_day(&config, target, &rule, day)?;
        let key = target.scope_key();
        let state: &mut BudgetScopeState = config.state.entry(key).or_default();
        state.resumed_period = Some(status.period_key.clone());
        if status.warning {
            state.warned_period = Some(status.period_key.clone());
        }
        self.save_usage_budget_config(&config)?;
        self.usage_budget_status_on_day(&config, target, &rule, day)
    }

    fn budget_spend(
        &self,
        target: &BudgetTarget,
        from_day: &str,
        to_day: &str,
    ) -> Result<BudgetSpend, String> {
        let Some(conn) = self.native_db() else {
            return Ok(BudgetSpend::default());
        };
        if !has_ledger(conn)? {
            return Ok(BudgetSpend::default());
        }
        match target {
            BudgetTarget::Global => spend_query(
                conn,
                "SELECT COUNT(*), COALESCE(SUM(cost_usd),0.0),
                        COALESCE(SUM(CASE WHEN cost_usd IS NULL THEN 1 ELSE 0 END),0)
                 FROM usage_ledger
                 WHERE has_token_data=1 AND day>=?1 AND day<=?2",
                params![from_day, to_day],
            ),
            BudgetTarget::Bot { id, name } => spend_query(
                conn,
                "SELECT COUNT(*), COALESCE(SUM(cost_usd),0.0),
                        COALESCE(SUM(CASE WHEN cost_usd IS NULL THEN 1 ELSE 0 END),0)
                 FROM usage_ledger
                 WHERE has_token_data=1 AND day>=?1 AND day<=?2
                   AND (agent_id=?3 OR (agent_id='' AND agent=?4))",
                params![from_day, to_day, id, name],
            ),
        }
    }
}

fn spend_query(
    conn: &Connection,
    sql: &str,
    params: impl rusqlite::Params,
) -> Result<BudgetSpend, String> {
    conn.query_row(sql, params, |row| {
        Ok(BudgetSpend {
            turns: row.get::<_, i64>(0)?.max(0) as u64,
            cost_usd: row.get::<_, f64>(1)?.max(0.),
            unpriced_turns: row.get::<_, i64>(2)?.max(0) as u64,
        })
    })
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage_ledger::{BudgetPeriod, BudgetState, Tokens, UsageRecord};
    use std::path::Path;

    fn record(
        session: i64,
        turn: &str,
        day: &str,
        agent: &str,
        agent_id: &str,
        model: &str,
    ) -> UsageRecord {
        UsageRecord {
            session_id: session,
            turn_key: turn.into(),
            at_ms: 0,
            day: day.into(),
            project: "/repo".into(),
            agent: agent.into(),
            agent_id: agent_id.into(),
            model: model.into(),
            harness: "claude".into(),
            tokens: Tokens {
                input: 1_000_000,
                output: 0,
                cache_read: 0,
                cache_creation: 0,
            },
            user_messages: 1,
            assistant_messages: 1,
            has_token_data: true,
            cost_usd: None,
        }
    }

    fn insert(store: &Store, mut row: UsageRecord) {
        row.estimate_cost(&store.usage_pricing().unwrap());
        store.record_usage(&row).unwrap();
    }

    fn bots() -> Vec<(String, String)> {
        vec![
            ("b1".into(), "Memoria".into()),
            ("b2".into(), "Developer".into()),
        ]
    }

    #[test]
    fn persists_global_and_bot_overrides_without_breaking_existing_settings() {
        let store = Store::open(Path::new(":memory:")).unwrap();
        assert_eq!(
            store.usage_budget_config().unwrap(),
            BudgetConfig::default()
        );
        store.save_setting("usage-pricing", "{}").unwrap();
        let config = store
            .set_usage_budget(
                &BudgetTarget::Global,
                Some(BudgetRule::new(BudgetPeriod::Monthly, 20., 80.)),
            )
            .unwrap();
        assert_eq!(config.global.unwrap().amount_usd, 20.);
        store
            .set_usage_budget(
                &BudgetTarget::bot("b1", "Memoria"),
                Some(BudgetRule::new(BudgetPeriod::Weekly, 5., 90.)),
            )
            .unwrap();
        let loaded = store.usage_budget_config().unwrap();
        assert_eq!(loaded.bots["b1"].amount_usd, 5.);
        assert_eq!(loaded.bots["b1"].period, BudgetPeriod::Weekly);
        assert_eq!(
            store.setting("usage-pricing").unwrap().as_deref(),
            Some("{}")
        );
        // Removing one scope leaves the other intact.
        store
            .set_usage_budget(&BudgetTarget::bot("b1", "Memoria"), None)
            .unwrap();
        let loaded = store.usage_budget_config().unwrap();
        assert!(loaded.bots.is_empty());
        assert!(loaded.global.is_some());
        assert!(store
            .set_usage_budget(
                &BudgetTarget::Global,
                Some(BudgetRule::new(BudgetPeriod::Daily, -1., 80.))
            )
            .is_err());
        store
            .save_setting(BUDGET_SETTING, r#"{"version":99}"#)
            .unwrap();
        assert!(store.usage_budget_config().is_err());
    }

    #[test]
    fn spends_from_ledger_globally_and_per_bot_with_unpriced_and_missing_data_edges() {
        let store = Store::open(Path::new(":memory:")).unwrap();
        // Sonnet 5: $2/MTok input. 1M input -> $2.00.
        insert(
            &store,
            record(1, "t1", "2026-12-20", "Memoria", "b1", "claude-sonnet-5"),
        );
        // 2M input -> $4.00 for another Bot.
        let mut row = record(2, "t2", "2026-12-20", "Developer", "b2", "claude-sonnet-5");
        row.tokens.input = 2_000_000;
        insert(&store, row);
        // Unknown model: counted as an unpriced turn, never invented as cost.
        insert(
            &store,
            record(3, "t3", "2026-12-20", "Memoria", "b1", "mystery-model"),
        );
        // Turn without token data: excluded from spend and unpriced counts.
        let mut missing = record(4, "t4", "2026-12-20", "Memoria", "b1", "claude-sonnet-5");
        missing.has_token_data = false;
        missing.tokens = Tokens::default();
        insert(&store, missing);
        // Outside the period: excluded from a daily budget.
        insert(
            &store,
            record(5, "t5", "2026-11-30", "Memoria", "b1", "claude-sonnet-5"),
        );

        let global = store
            .usage_budget_overview_on_day(
                BudgetConfig {
                    global: Some(BudgetRule::new(BudgetPeriod::Daily, 10., 80.)),
                    ..Default::default()
                },
                &bots(),
                "2026-12-20",
            )
            .unwrap()
            .global
            .unwrap();
        assert_eq!(global.turns, 3);
        assert_eq!(global.unpriced_turns, 1);
        assert!((global.spent_usd - 6.).abs() < 1e-9);
        assert_eq!(global.from_day, "2026-12-20");
        assert_eq!(global.to_day, "2026-12-20");

        let bot = store
            .usage_budget_overview_on_day(
                BudgetConfig {
                    bots: BTreeMap::from([(
                        "b1".into(),
                        BudgetRule::new(BudgetPeriod::Monthly, 10., 80.),
                    )]),
                    ..Default::default()
                },
                &bots(),
                "2026-12-20",
            )
            .unwrap()
            .bot_effective["b1"]
            .override_status
            .clone()
            .unwrap();
        assert_eq!(bot.turns, 2);
        assert_eq!(bot.unpriced_turns, 1);
        assert!((bot.spent_usd - 2.).abs() < 1e-9);
        assert_eq!(bot.from_day, "2026-12-01");
        assert_eq!(bot.to_day, "2026-12-31");
        assert!(!bot.paused);
        assert!(!bot.warning);
    }

    #[test]
    fn warning_fires_once_per_period_and_pause_resumes_until_next_period() {
        let store = Store::open(Path::new(":memory:")).unwrap();
        // $10 monthly budget, 80% warning. Each Sonnet row is $2.
        store
            .set_usage_budget(
                &BudgetTarget::Global,
                Some(BudgetRule::new(BudgetPeriod::Monthly, 10., 80.)),
            )
            .unwrap();
        for (ix, day) in ["2026-12-01", "2026-12-02", "2026-12-03", "2026-12-04"]
            .iter()
            .enumerate()
        {
            insert(
                &store,
                record(ix as i64 + 1, "t", day, "Main", "", "claude-sonnet-5"),
            );
        }
        // $8 spent = 80%: one warning event, none on repeat evaluation.
        let first = store
            .evaluate_usage_budgets_on_day(&bots(), "2026-12-05")
            .unwrap();
        assert_eq!(first.events.len(), 1);
        assert_eq!(first.events[0].kind, BudgetEventKind::Warning);
        assert!(first.events[0].message.contains("Budget warning"));
        assert!(store
            .usage_budget_block_on_day(&store.usage_budget_config().unwrap(), None, "2026-12-05")
            .unwrap()
            .is_none());
        let second = store
            .evaluate_usage_budgets_on_day(&bots(), "2026-12-05")
            .unwrap();
        assert!(second.events.is_empty());

        // Fifth $2 row reaches $10 = 100%: paused once, and new turns block.
        insert(
            &store,
            record(6, "t", "2026-12-05", "Main", "", "claude-sonnet-5"),
        );
        let paused = store
            .evaluate_usage_budgets_on_day(&bots(), "2026-12-05")
            .unwrap();
        assert_eq!(paused.events.len(), 1);
        assert_eq!(paused.events[0].kind, BudgetEventKind::Paused);
        assert_eq!(
            paused.overview.global.as_ref().unwrap().state,
            BudgetState::Paused
        );
        let block = store
            .usage_budget_block_on_day(&store.usage_budget_config().unwrap(), None, "2026-12-05")
            .unwrap()
            .unwrap();
        assert!(block.message.contains("Budget exceeded"));
        // Repeat evaluation does not duplicate the pause notice.
        let repeat = store
            .evaluate_usage_budgets_on_day(&bots(), "2026-12-05")
            .unwrap();
        assert!(repeat.events.is_empty());

        // Manual resume allows the rest of December, even while spend is above cap.
        let resumed = store
            .resume_usage_budget_on_day(&BudgetTarget::Global, "2026-12-06")
            .unwrap();
        assert_eq!(resumed.state, BudgetState::Active);
        assert!(resumed.resumed);
        assert!(store
            .usage_budget_block_on_day(&store.usage_budget_config().unwrap(), None, "2026-12-06")
            .unwrap()
            .is_none());

        // January starts a fresh period: spend is zero and the budget is active.
        let january = store
            .usage_budget_overview_on_day(
                store.usage_budget_config().unwrap(),
                &bots(),
                "2027-01-02",
            )
            .unwrap()
            .global
            .unwrap();
        assert_eq!(january.turns, 0);
        assert_eq!(january.spent_usd, 0.);
        assert_eq!(january.state, BudgetState::Active);
        assert!(!january.resumed);

        // New spend next month warns again because markers are period-keyed,
        // without clearing the persisted state from December.
        for i in 0..4 {
            insert(
                &store,
                record(7 + i, "t", "2027-01-02", "Main", "", "claude-sonnet-5"),
            );
        }
        let next = store
            .evaluate_usage_budgets_on_day(&bots(), "2027-01-02")
            .unwrap();
        assert!(next
            .events
            .iter()
            .any(|event| event.kind == BudgetEventKind::Warning));
    }

    #[test]
    fn raising_the_cap_or_editing_it_re_enforces_without_duplicate_warning() {
        let store = Store::open(Path::new(":memory:")).unwrap();
        store
            .set_usage_budget(
                &BudgetTarget::bot("b1", "Memoria"),
                Some(BudgetRule::new(BudgetPeriod::Daily, 5., 80.)),
            )
            .unwrap();
        for i in 0..3 {
            insert(
                &store,
                record(i + 1, "t", "2026-12-20", "Memoria", "b1", "claude-sonnet-5"),
            ); // $6
        }
        let evaluation = store
            .evaluate_usage_budgets_on_day(&bots(), "2026-12-20")
            .unwrap();
        assert!(evaluation
            .events
            .iter()
            .any(|event| event.kind == BudgetEventKind::Paused));
        let block = store
            .usage_budget_block_on_day(
                &store.usage_budget_config().unwrap(),
                Some(("b1", "Memoria")),
                "2026-12-20",
            )
            .unwrap()
            .unwrap();
        assert!(block.message.contains("Memoria"));
        assert!(block.message.contains("Budget exceeded"));

        // Raising the cap above spend clears the block; warning marker stays.
        store
            .set_usage_budget(
                &BudgetTarget::bot("b1", "Memoria"),
                Some(BudgetRule::new(BudgetPeriod::Daily, 7., 80.)),
            )
            .unwrap();
        let status = store
            .usage_budget_status_on_day(
                &store.usage_budget_config().unwrap(),
                &BudgetTarget::bot("b1", "Memoria"),
                &BudgetRule::new(BudgetPeriod::Daily, 7., 80.),
                "2026-12-20",
            )
            .unwrap();
        assert_eq!(status.state, BudgetState::Active);
        assert!(store
            .usage_budget_block_on_day(
                &store.usage_budget_config().unwrap(),
                Some(("b1", "Memoria")),
                "2026-12-20"
            )
            .unwrap()
            .is_none());
        // Lowering it below spend enforces the new cap (resume marker cleared).
        store
            .set_usage_budget(
                &BudgetTarget::bot("b1", "Memoria"),
                Some(BudgetRule::new(BudgetPeriod::Daily, 4., 80.)),
            )
            .unwrap();
        assert!(store
            .usage_budget_block_on_day(
                &store.usage_budget_config().unwrap(),
                Some(("b1", "Memoria")),
                "2026-12-20"
            )
            .unwrap()
            .is_some());
    }

    #[test]
    fn legacy_ledger_gains_agent_id_and_matches_old_rows_by_bot_name() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy-usage.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE usage_ledger (
                  id INTEGER PRIMARY KEY AUTOINCREMENT,
                  session_id INTEGER NOT NULL,
                  turn_key TEXT NOT NULL,
                  at_ms INTEGER NOT NULL,
                  day TEXT NOT NULL,
                  project TEXT NOT NULL DEFAULT '',
                  agent TEXT NOT NULL DEFAULT '',
                  model TEXT NOT NULL DEFAULT '',
                  harness TEXT NOT NULL DEFAULT '',
                  input_tokens INTEGER NOT NULL DEFAULT 0,
                  output_tokens INTEGER NOT NULL DEFAULT 0,
                  cache_read_tokens INTEGER NOT NULL DEFAULT 0,
                  cache_creation_tokens INTEGER NOT NULL DEFAULT 0,
                  user_messages INTEGER NOT NULL DEFAULT 0,
                  assistant_messages INTEGER NOT NULL DEFAULT 0,
                  has_token_data INTEGER NOT NULL DEFAULT 1,
                  cost_usd REAL,
                  UNIQUE(session_id, turn_key)
                );
                INSERT INTO usage_ledger(session_id,turn_key,at_ms,day,agent,model,input_tokens,cost_usd)
                VALUES(1,'old','0','2026-12-20','Memoria','claude-sonnet-5',1000000,2.0);",
            )
            .unwrap();
        }
        let store = Store::open(&path).unwrap();
        // Old row still counts for the Bot by matching its legacy name.
        store
            .set_usage_budget(
                &BudgetTarget::bot("b1", "Memoria"),
                Some(BudgetRule::new(BudgetPeriod::Monthly, 100., 80.)),
            )
            .unwrap();
        let status = store
            .usage_budget_status_on_day(
                &store.usage_budget_config().unwrap(),
                &BudgetTarget::bot("b1", "Memoria"),
                &BudgetRule::new(BudgetPeriod::Monthly, 100., 80.),
                "2026-12-20",
            )
            .unwrap();
        assert_eq!(status.turns, 1);
        assert!((status.spent_usd - 2.).abs() < 1e-9);
        // New rows follow the Bot id even after a rename.
        insert(
            &store,
            record(2, "new", "2026-12-20", "Memoria", "b1", "claude-sonnet-5"),
        );
        let status = store
            .usage_budget_status_on_day(
                &store.usage_budget_config().unwrap(),
                &BudgetTarget::bot("b1", "Memoria"),
                &BudgetRule::new(BudgetPeriod::Monthly, 100., 80.),
                "2026-12-20",
            )
            .unwrap();
        assert_eq!(status.turns, 2);
        assert!((status.spent_usd - 4.).abs() < 1e-9);
        let conn = Connection::open(&path).unwrap();
        let columns: Vec<String> = conn
            .prepare("PRAGMA table_info(usage_ledger)")
            .unwrap()
            .query_map([], |row| row.get(1))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(columns.iter().any(|column| column == "agent_id"));
        // Existing desktop/native rows were not deleted.
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM usage_ledger", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 2);
    }
}
