//! Local usage ledger in the native sidecar. Every turn is upserted by
//! `(session_id, turn_key)`, and dashboard aggregates run as indexed SQL.
use super::Store;
use crate::usage_ledger::{
    day_sequence, BreakdownRow, DailyUsage, MissingUsage, PricingTable, UsageRange, UsageRecord,
    UsageSummary, UsageTotals,
};
use rusqlite::{params, Connection};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS usage_ledger (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  session_id INTEGER NOT NULL,
  turn_key TEXT NOT NULL,
  at_ms INTEGER NOT NULL,
  day TEXT NOT NULL,
  project TEXT NOT NULL DEFAULT '',
  agent TEXT NOT NULL DEFAULT '',
  agent_id TEXT NOT NULL DEFAULT '',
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
CREATE INDEX IF NOT EXISTS usage_ledger_day_idx ON usage_ledger(day);
CREATE INDEX IF NOT EXISTS usage_ledger_model_day_idx ON usage_ledger(model, day);
CREATE INDEX IF NOT EXISTS usage_ledger_agent_day_idx ON usage_ledger(agent, day);
CREATE INDEX IF NOT EXISTS usage_ledger_harness_day_idx ON usage_ledger(harness, day);
";

pub(super) fn ensure(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(SCHEMA).map_err(|e| e.to_string())?;
    // Older sidecars kept only the display name. Add the stable Bot id in
    // place: existing rows keep their data and match budgets by name fallback.
    let mut stmt = conn
        .prepare("PRAGMA table_info(usage_ledger)")
        .map_err(|e| e.to_string())?;
    let columns = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    if !columns.iter().any(|column| column == "agent_id") {
        conn.execute(
            "ALTER TABLE usage_ledger ADD COLUMN agent_id TEXT NOT NULL DEFAULT ''",
            [],
        )
        .map_err(|e| e.to_string())?;
    }
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS usage_ledger_agent_id_day_idx ON usage_ledger(agent_id, day);",
    )
    .map_err(|e| e.to_string())
}

pub(super) fn has_ledger(conn: &Connection) -> Result<bool, String> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='usage_ledger')",
        [],
        |row| row.get(0),
    )
    .map_err(|e| e.to_string())
}

fn non_negative(value: i64) -> u64 {
    value.max(0) as u64
}

fn db_i64(value: u64) -> i64 {
    value.min(i64::MAX as u64) as i64
}

impl Store {
    /// Upserts one captured turn. Re-recording the same session and turn or
    /// provider message id rewrites it instead of duplicating totals.
    pub fn record_usage(&self, record: &UsageRecord) -> Result<(), String> {
        let Some(conn) = self.native_db() else {
            return Ok(());
        };
        ensure(conn)?;
        let day = if record.day.is_empty() {
            crate::usage_ledger::local_day(record.at_ms)
        } else {
            record.day.clone()
        };
        conn.execute(
            "INSERT INTO usage_ledger(
                session_id,turn_key,at_ms,day,project,agent,agent_id,model,harness,
                input_tokens,output_tokens,cache_read_tokens,cache_creation_tokens,
                user_messages,assistant_messages,has_token_data,cost_usd
             ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)
             ON CONFLICT(session_id,turn_key) DO UPDATE SET
                at_ms=excluded.at_ms, day=excluded.day, project=excluded.project,
                agent=excluded.agent, agent_id=excluded.agent_id,
                model=excluded.model, harness=excluded.harness,
                input_tokens=excluded.input_tokens, output_tokens=excluded.output_tokens,
                cache_read_tokens=excluded.cache_read_tokens,
                cache_creation_tokens=excluded.cache_creation_tokens,
                user_messages=excluded.user_messages,
                assistant_messages=excluded.assistant_messages,
                has_token_data=excluded.has_token_data, cost_usd=excluded.cost_usd",
            params![
                record.session_id,
                record.turn_key,
                record.at_ms,
                day,
                record.project,
                record.agent,
                record.agent_id,
                record.model,
                record.harness,
                db_i64(record.tokens.input),
                db_i64(record.tokens.output),
                db_i64(record.tokens.cache_read),
                db_i64(record.tokens.cache_creation),
                db_i64(record.user_messages),
                db_i64(record.assistant_messages),
                i64::from(record.has_token_data),
                record.cost_usd,
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Built-in prices merged with the optional `usage-pricing` JSON setting.
    pub fn usage_pricing(&self) -> Result<PricingTable, String> {
        let table = PricingTable::builtin();
        match self.setting("usage-pricing")? {
            Some(raw) if !raw.trim().is_empty() => table.with_overrides_json(&raw),
            _ => Ok(table),
        }
    }

    /// Validates and stores a pricing override under `usage-pricing`.
    pub fn save_usage_pricing_override(&self, raw: &str) -> Result<(), String> {
        PricingTable::builtin().with_overrides_json(raw)?;
        self.save_setting("usage-pricing", raw)
    }

    /// Aggregates the local ledger for a range ending on `now_ms`'s local day.
    pub fn usage_summary(&self, range: UsageRange, now_ms: i64) -> Result<UsageSummary, String> {
        let (from_day, to_day) = range.bounds(now_ms);
        self.usage_summary_between(range, &from_day, &to_day)
    }

    /// Deterministic aggregate for explicit inclusive local-day bounds.
    pub fn usage_summary_between(
        &self,
        range: UsageRange,
        from_day: &str,
        to_day: &str,
    ) -> Result<UsageSummary, String> {
        let empty = || empty_summary(range, from_day, to_day);
        let Some(conn) = self.native_db() else {
            return Ok(empty());
        };
        if !has_ledger(conn)? {
            return Ok(empty());
        }
        let mut summary = empty();
        summary.missing = missing_usage(conn, from_day, to_day)?;
        summary.totals = totals(conn, from_day, to_day)?;
        if summary.totals.turns == 0 {
            return Ok(summary);
        }
        let daily = daily_usage(conn, from_day, to_day)?;
        for day in &mut summary.days {
            if let Some(row) = daily.iter().find(|row| row.day == day.day) {
                *day = row.clone();
            }
        }
        summary.by_model = breakdown(conn, "model", "Unknown model", from_day, to_day)?;
        summary.by_agent = breakdown(conn, "agent", "Unknown agent", from_day, to_day)?;
        summary.by_day = breakdown(conn, "day", "Unknown day", from_day, to_day)?;
        summary.by_harness = breakdown(conn, "harness", "Unknown", from_day, to_day)?;
        summary.unpriced_models = unpriced_models(conn, from_day, to_day)?;
        Ok(summary)
    }
}

fn empty_summary(range: UsageRange, from_day: &str, to_day: &str) -> UsageSummary {
    UsageSummary {
        range,
        from_day: from_day.to_owned(),
        to_day: to_day.to_owned(),
        days: day_sequence(from_day, to_day)
            .into_iter()
            .map(|day| DailyUsage {
                day,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }
}

fn totals(conn: &Connection, from_day: &str, to_day: &str) -> Result<UsageTotals, String> {
    conn.query_row(
        "SELECT COUNT(*), COALESCE(SUM(cost_usd),0.0),
                COALESCE(SUM(CASE WHEN cost_usd IS NULL THEN 1 ELSE 0 END),0),
                COALESCE(SUM(input_tokens),0), COALESCE(SUM(output_tokens),0),
                COALESCE(SUM(cache_read_tokens),0), COALESCE(SUM(cache_creation_tokens),0),
                COALESCE(SUM(user_messages),0), COALESCE(SUM(assistant_messages),0)
         FROM usage_ledger
         WHERE has_token_data=1 AND day>=?1 AND day<=?2",
        params![from_day, to_day],
        |row| {
            Ok(UsageTotals {
                turns: non_negative(row.get(0)?),
                cost_usd: row.get::<_, f64>(1)?.max(0.),
                unpriced_turns: non_negative(row.get(2)?),
                tokens: crate::usage_ledger::Tokens {
                    input: non_negative(row.get(3)?),
                    output: non_negative(row.get(4)?),
                    cache_read: non_negative(row.get(5)?),
                    cache_creation: non_negative(row.get(6)?),
                },
                user_messages: non_negative(row.get(7)?),
                assistant_messages: non_negative(row.get(8)?),
            })
        },
    )
    .map_err(|e| e.to_string())
}

fn daily_usage(conn: &Connection, from_day: &str, to_day: &str) -> Result<Vec<DailyUsage>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT day, COUNT(*), COALESCE(SUM(cost_usd),0.0),
                    COALESCE(SUM(CASE WHEN cost_usd IS NULL THEN 1 ELSE 0 END),0),
                    COALESCE(SUM(input_tokens + output_tokens + cache_creation_tokens),0),
                    COALESCE(SUM(input_tokens + output_tokens + cache_read_tokens + cache_creation_tokens),0)
             FROM usage_ledger
             WHERE has_token_data=1 AND day>=?1 AND day<=?2
             GROUP BY day ORDER BY day",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![from_day, to_day], |row| {
            Ok(DailyUsage {
                day: row.get(0)?,
                turns: non_negative(row.get(1)?),
                cost_usd: row.get::<_, f64>(2)?.max(0.),
                unpriced_turns: non_negative(row.get(3)?),
                tokens_without_cache_reads: non_negative(row.get(4)?),
                tokens_with_cache_reads: non_negative(row.get(5)?),
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

fn breakdown(
    conn: &Connection,
    column: &str,
    unknown: &str,
    from_day: &str,
    to_day: &str,
) -> Result<Vec<BreakdownRow>, String> {
    let mut stmt = conn
        .prepare(&format!(
            "SELECT COALESCE({column},''), COUNT(*), COALESCE(SUM(cost_usd),0.0),
                    COALESCE(SUM(CASE WHEN cost_usd IS NULL THEN 1 ELSE 0 END),0),
                    COALESCE(SUM(input_tokens),0), COALESCE(SUM(output_tokens),0),
                    COALESCE(SUM(cache_read_tokens),0), COALESCE(SUM(cache_creation_tokens),0)
             FROM usage_ledger
             WHERE has_token_data=1 AND day>=?1 AND day<=?2
             GROUP BY {column}"
        ))
        .map_err(|e| e.to_string())?;
    let mapped = stmt
        .query_map(params![from_day, to_day], |row| {
            let key: String = row.get(0)?;
            let totals = UsageTotals {
                turns: non_negative(row.get(1)?),
                cost_usd: row.get::<_, f64>(2)?.max(0.),
                unpriced_turns: non_negative(row.get(3)?),
                tokens: crate::usage_ledger::Tokens {
                    input: non_negative(row.get(4)?),
                    output: non_negative(row.get(5)?),
                    cache_read: non_negative(row.get(6)?),
                    cache_creation: non_negative(row.get(7)?),
                },
                ..Default::default()
            };
            Ok((key, totals))
        })
        .map_err(|e| e.to_string())?;
    let mut groups: Vec<(String, UsageTotals)> = mapped
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|(key, totals)| {
            let key = if key.trim().is_empty() {
                unknown.to_owned()
            } else {
                key
            };
            (key, totals)
        })
        .collect();
    let total_cost: f64 = groups.iter().map(|(_, totals)| totals.cost_usd).sum();
    let total_tokens: u64 = groups
        .iter()
        .map(|(_, totals)| totals.tokens_without_cache_reads())
        .sum();
    let mut rows: Vec<BreakdownRow> = groups
        .drain(..)
        .map(|(key, totals)| {
            let tokens = totals.tokens_without_cache_reads();
            let share = if total_cost > 0. {
                totals.cost_usd / total_cost * 100.
            } else if total_tokens > 0 {
                tokens as f64 / total_tokens as f64 * 100.
            } else {
                0.
            };
            BreakdownRow {
                key,
                cost_usd: totals.cost_usd,
                share,
                tokens,
                tokens_with_cache_reads: totals.tokens_with_cache_reads(),
                cache_hit_rate: totals.cache_hit_rate(),
                turns: totals.turns,
                unpriced_turns: totals.unpriced_turns,
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        b.cost_usd
            .total_cmp(&a.cost_usd)
            .then_with(|| b.tokens.cmp(&a.tokens))
            .then_with(|| a.key.cmp(&b.key))
    });
    Ok(rows)
}

fn missing_usage(
    conn: &Connection,
    from_day: &str,
    to_day: &str,
) -> Result<Vec<MissingUsage>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT COALESCE(harness,''), COUNT(*) FROM usage_ledger
             WHERE has_token_data=0 AND day>=?1 AND day<=?2
             GROUP BY harness ORDER BY COUNT(*) DESC, harness ASC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![from_day, to_day], |row| {
            let harness: String = row.get(0)?;
            Ok(MissingUsage {
                harness: if harness.trim().is_empty() {
                    "unknown".into()
                } else {
                    harness
                },
                turns: non_negative(row.get(1)?),
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

fn unpriced_models(conn: &Connection, from_day: &str, to_day: &str) -> Result<Vec<String>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT DISTINCT COALESCE(model,'') FROM usage_ledger
             WHERE has_token_data=1 AND cost_usd IS NULL AND day>=?1 AND day<=?2
             ORDER BY COALESCE(model,'') LIMIT 12",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![from_day, to_day], |row| {
            let model: String = row.get(0)?;
            Ok(if model.trim().is_empty() {
                "unknown".into()
            } else {
                model
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage_ledger::{local_day, Tokens};

    fn record(
        session: i64,
        turn: &str,
        day: &str,
        agent: &str,
        model: &str,
        harness: &str,
    ) -> UsageRecord {
        UsageRecord {
            session_id: session,
            turn_key: turn.into(),
            at_ms: 0,
            day: day.into(),
            project: "/repo".into(),
            agent: agent.into(),
            agent_id: if agent == "Main" {
                String::new()
            } else {
                format!("bot-{agent}")
            },
            model: model.into(),
            harness: harness.into(),
            tokens: Tokens {
                input: 1_000_000,
                output: 500_000,
                cache_read: 2_000_000,
                cache_creation: 100_000,
            },
            user_messages: 1,
            assistant_messages: 2,
            has_token_data: true,
            cost_usd: None,
        }
    }

    #[test]
    fn ledger_upserts_by_session_turn_and_aggregates_indexed_ranges() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let pricing = store.usage_pricing().unwrap();
        let mut first = record(
            1,
            "turn:2",
            "2026-12-20",
            "Memoria",
            "claude-opus-5-5",
            "claude",
        );
        first.estimate_cost(&pricing);
        store.record_usage(&first).unwrap();
        // A retry of the same turn replaces it rather than doubling totals.
        first.tokens.output = 1_000_000;
        first.estimate_cost(&pricing);
        store.record_usage(&first).unwrap();
        let mut second = record(
            1,
            "turn:3",
            "2026-12-20",
            "Developer",
            "claude-sonnet-5",
            "claude",
        );
        second.tokens.cache_creation = 0;
        second.estimate_cost(&pricing);
        store.record_usage(&second).unwrap();
        let mut yesterday = record(2, "turn:1", "2026-12-19", "Memoria", "gpt-5.4", "codex");
        yesterday.tokens.cache_creation = 0;
        yesterday.estimate_cost(&pricing);
        store.record_usage(&yesterday).unwrap();
        // A turn without token data is persisted for the provider note but
        // excluded from every total and breakdown.
        let missing = UsageRecord {
            session_id: 3,
            turn_key: "turn:1".into(),
            at_ms: 0,
            day: "2026-12-20".into(),
            project: "/repo".into(),
            agent: "Main".into(),
            agent_id: String::new(),
            model: "mistral-large-4".into(),
            harness: "mistral-vibe".into(),
            tokens: Tokens::default(),
            user_messages: 1,
            assistant_messages: 0,
            has_token_data: false,
            cost_usd: None,
        };
        store.record_usage(&missing).unwrap();

        let summary = store
            .usage_summary_between(UsageRange::SevenDays, "2026-12-14", "2026-12-20")
            .unwrap();
        assert_eq!(summary.totals.turns, 3);
        assert_eq!(summary.totals.user_messages, 3);
        assert_eq!(summary.totals.assistant_messages, 6);
        assert_eq!(summary.days.len(), 7);
        assert_eq!(summary.days.last().unwrap().day, "2026-12-20");
        assert_eq!(summary.days.last().unwrap().turns, 2);
        assert_eq!(summary.days[5].turns, 1);
        let opus = pricing
            .estimate_usd("claude-opus-5-5", &first.tokens)
            .unwrap();
        let sonnet = pricing
            .estimate_usd("claude-sonnet-5", &second.tokens)
            .unwrap();
        let gpt = pricing.estimate_usd("gpt-5.4", &yesterday.tokens).unwrap();
        assert!((summary.totals.cost_usd - (opus + sonnet + gpt)).abs() < 1e-9);
        assert_eq!(summary.by_model.len(), 3);
        assert_eq!(summary.by_model[0].key, "claude-opus-5-5");
        assert_eq!(summary.by_model[0].turns, 1);
        assert!(
            (summary.by_model[0].share + summary.by_model[1].share + summary.by_model[2].share
                - 100.)
                .abs()
                < 1e-6
        );
        assert_eq!(summary.by_agent.len(), 2);
        assert_eq!(summary.by_harness.len(), 2);
        assert_eq!(summary.by_day.len(), 2);
        assert_eq!(summary.missing.len(), 1);
        assert_eq!(summary.missing[0].harness, "mistral-vibe");
        assert_eq!(summary.missing[0].turns, 1);

        let today = store
            .usage_summary_between(UsageRange::Today, "2026-12-20", "2026-12-20")
            .unwrap();
        assert_eq!(today.totals.turns, 2);
        assert_eq!(today.missing.len(), 1);
        let none = store
            .usage_summary_between(UsageRange::Today, "2026-12-01", "2026-12-01")
            .unwrap();
        assert!(none.is_empty());
        assert_eq!(none.days.len(), 1);
    }

    #[test]
    fn unknown_models_are_counted_but_unpriced_and_overrides_apply() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let mut row = record(
            1,
            "turn:1",
            "2026-12-20",
            "Main",
            "mystery-model",
            "opencode",
        );
        row.estimate_cost(&store.usage_pricing().unwrap());
        assert_eq!(row.cost_usd, None);
        store.record_usage(&row).unwrap();
        let summary = store
            .usage_summary_between(UsageRange::Today, "2026-12-20", "2026-12-20")
            .unwrap();
        assert_eq!(summary.totals.turns, 1);
        assert_eq!(summary.totals.cost_usd, 0.);
        assert_eq!(summary.totals.unpriced_turns, 1);
        assert_eq!(summary.by_model[0].unpriced_turns, 1);
        assert_eq!(summary.unpriced_models, ["mystery-model"]);

        store
            .save_usage_pricing_override(
                r#"{"models":{"mystery-model":{"label":"Mystery","input":2.0,"output":4.0,"cacheRead":0.5,"cacheWrite":1.0}}}"#,
            )
            .unwrap();
        let pricing = store.usage_pricing().unwrap();
        assert_eq!(pricing.label("mystery-model"), "Mystery");
        let mut priced = row.clone();
        priced.turn_key = "turn:2".into();
        priced.estimate_cost(&pricing);
        assert!(priced.cost_usd.unwrap() > 0.);
        store.record_usage(&priced).unwrap();
        let summary = store
            .usage_summary_between(UsageRange::Today, "2026-12-20", "2026-12-20")
            .unwrap();
        assert_eq!(summary.totals.turns, 2);
        assert_eq!(summary.totals.unpriced_turns, 1);
        assert!(summary.totals.cost_usd > 0.);
        assert!(store.save_usage_pricing_override("{bad").is_err());
    }

    #[test]
    fn local_day_and_desktop_sidecar_keep_the_shared_schema_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("native-code.db");
        let store = Store::open_desktop(&path).unwrap();
        let day = local_day(1_767_225_600_000);
        assert_eq!(day.len(), 10);
        let mut row = record(1, "turn:1", &day, "Memoria", "claude-sonnet-5", "claude");
        row.estimate_cost(&store.usage_pricing().unwrap());
        store.record_usage(&row).unwrap();
        let summary = store
            .usage_summary_between(UsageRange::Today, &day, &day)
            .unwrap();
        assert_eq!(summary.totals.turns, 1);
        assert!(summary.totals.cost_usd > 0.);
        drop(store);
        // The desktop database gains no ledger table; it lives in the sidecar.
        let desktop = Connection::open(&path).unwrap();
        let tables: i64 = desktop
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name='usage_ledger'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(tables, 0);
    }
}
