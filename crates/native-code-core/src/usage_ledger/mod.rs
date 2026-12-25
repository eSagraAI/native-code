//! Local per-turn token and estimated-cost ledger.
//!
//! Persisted in the native sidecar SQLite database (or the prototype database)
//! so the shared desktop schema stays untouched. Aggregates are computed by
//! indexed SQL queries instead of replaying conversation transcripts.
pub mod budget;
pub mod pricing;

pub use budget::{
    BotBudgetView, BudgetBlock, BudgetConfig, BudgetEvaluation, BudgetEvent, BudgetEventKind,
    BudgetOverview, BudgetPeriod, BudgetRule, BudgetScopeState, BudgetSpend, BudgetState,
    BudgetStatus, BudgetTarget, BUDGET_VERSION, DEFAULT_WARNING_PERCENT, MAX_WARNING_PERCENT,
    MIN_WARNING_PERCENT,
};
pub use pricing::{model_display_name, ModelPrice, PricingTable, Tokens};

use chrono::{Duration as Days, Local, NaiveDate, TimeZone};

/// One captured turn. `(session_id, turn_key)` is the idempotency key.
#[derive(Clone, Debug, PartialEq)]
pub struct UsageRecord {
    pub session_id: i64,
    pub turn_key: String,
    pub at_ms: i64,
    /// Local calendar day, `YYYY-MM-DD`.
    pub day: String,
    pub project: String,
    /// Bot/agent display name as captured in the ledger (kept for display and
    /// for rows written before `agent_id` existed).
    pub agent: String,
    /// Stable Bot id when the turn belonged to a Bot; empty for Main or old
    /// rows. Budget queries match either this id or the legacy agent name.
    pub agent_id: String,
    pub model: String,
    pub harness: String,
    pub tokens: Tokens,
    pub user_messages: u64,
    pub assistant_messages: u64,
    /// False when the provider emitted no token metrics; excluded from totals.
    pub has_token_data: bool,
    /// `None` when the model or a used token category has no documented price.
    pub cost_usd: Option<f64>,
}

impl UsageRecord {
    pub fn estimate_cost(&mut self, pricing: &PricingTable) {
        self.cost_usd = if self.has_token_data {
            pricing.estimate_usd(&self.model, &self.tokens)
        } else {
            None
        };
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum UsageRange {
    #[default]
    Today,
    SevenDays,
    ThirtyDays,
}

impl UsageRange {
    pub const ALL: [Self; 3] = [Self::Today, Self::SevenDays, Self::ThirtyDays];

    pub fn id(self) -> &'static str {
        match self {
            Self::Today => "today",
            Self::SevenDays => "7d",
            Self::ThirtyDays => "30d",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Today => "Today",
            Self::SevenDays => "7 days",
            Self::ThirtyDays => "30 days",
        }
    }

    pub fn days(self) -> u32 {
        match self {
            Self::Today => 1,
            Self::SevenDays => 7,
            Self::ThirtyDays => 30,
        }
    }

    /// Inclusive local-day bounds ending on the day containing `now_ms`.
    pub fn bounds(self, now_ms: i64) -> (String, String) {
        let today = Local
            .timestamp_millis_opt(now_ms)
            .single()
            .map(|time| time.date_naive())
            .unwrap_or_else(|| Local::now().date_naive());
        (
            (today - Days::days(i64::from(self.days()) - 1))
                .format("%Y-%m-%d")
                .to_string(),
            today.format("%Y-%m-%d").to_string(),
        )
    }
}

pub fn local_day(at_ms: i64) -> String {
    Local
        .timestamp_millis_opt(at_ms)
        .single()
        .map(|time| time.format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| "1970-01-01".into())
}

/// Every local day from `from` through `to`, inclusive. Empty if either bound
/// is malformed or reversed.
pub fn day_sequence(from: &str, to: &str) -> Vec<String> {
    let Ok(mut day) = NaiveDate::parse_from_str(from, "%Y-%m-%d") else {
        return Vec::new();
    };
    let Ok(end) = NaiveDate::parse_from_str(to, "%Y-%m-%d") else {
        return Vec::new();
    };
    let mut days = Vec::new();
    while day <= end && days.len() < 400 {
        days.push(day.format("%Y-%m-%d").to_string());
        day += Days::days(1);
    }
    days
}

pub fn short_day_label(day: &str) -> String {
    NaiveDate::parse_from_str(day, "%Y-%m-%d")
        .map(|date| date.format("%b %-d").to_string())
        .unwrap_or_else(|_| day.to_owned())
}

pub fn long_day_label(day: &str) -> String {
    NaiveDate::parse_from_str(day, "%Y-%m-%d")
        .map(|date| date.format("%b %-d, %Y").to_string())
        .unwrap_or_else(|_| day.to_owned())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UsageTotals {
    pub turns: u64,
    pub cost_usd: f64,
    /// Turns with token data whose model or token category has no known price.
    pub unpriced_turns: u64,
    pub tokens: Tokens,
    pub user_messages: u64,
    pub assistant_messages: u64,
}

impl UsageTotals {
    /// Tokens processed without re-reading the prompt cache.
    pub fn tokens_without_cache_reads(&self) -> u64 {
        self.tokens
            .input
            .saturating_add(self.tokens.output)
            .saturating_add(self.tokens.cache_creation)
    }

    /// All processed tokens, including cache reads.
    pub fn tokens_with_cache_reads(&self) -> u64 {
        self.tokens_without_cache_reads()
            .saturating_add(self.tokens.cache_read)
    }

    /// Cache reads as a share of total prompt input (uncached + writes + reads).
    pub fn cache_hit_rate(&self) -> f64 {
        let input = self
            .tokens
            .input
            .saturating_add(self.tokens.cache_creation)
            .saturating_add(self.tokens.cache_read);
        if input == 0 {
            0.
        } else {
            self.tokens.cache_read as f64 / input as f64 * 100.
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DailyUsage {
    pub day: String,
    pub cost_usd: f64,
    pub turns: u64,
    pub unpriced_turns: u64,
    pub tokens_without_cache_reads: u64,
    pub tokens_with_cache_reads: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BreakdownRow {
    pub key: String,
    pub cost_usd: f64,
    pub share: f64,
    /// Tokens without cache reads, matching the headline total.
    pub tokens: u64,
    pub tokens_with_cache_reads: u64,
    pub cache_hit_rate: f64,
    pub turns: u64,
    pub unpriced_turns: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Breakdown {
    Model,
    Agent,
    Day,
    Harness,
}

impl Breakdown {
    pub const ALL: [Self; 4] = [Self::Model, Self::Agent, Self::Day, Self::Harness];

    pub fn id(self) -> &'static str {
        match self {
            Self::Model => "model",
            Self::Agent => "agent",
            Self::Day => "day",
            Self::Harness => "harness",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Model => "Model",
            Self::Agent => "Agent",
            Self::Day => "Day",
            Self::Harness => "Harness",
        }
    }

    pub fn rows(self, summary: &UsageSummary) -> &[BreakdownRow] {
        match self {
            Self::Model => &summary.by_model,
            Self::Agent => &summary.by_agent,
            Self::Day => &summary.by_day,
            Self::Harness => &summary.by_harness,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MissingUsage {
    pub harness: String,
    pub turns: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UsageSummary {
    pub range: UsageRange,
    pub from_day: String,
    pub to_day: String,
    /// Every day in the range, including zero-usage days, for the daily chart.
    pub days: Vec<DailyUsage>,
    pub totals: UsageTotals,
    pub by_model: Vec<BreakdownRow>,
    pub by_agent: Vec<BreakdownRow>,
    pub by_day: Vec<BreakdownRow>,
    pub by_harness: Vec<BreakdownRow>,
    pub missing: Vec<MissingUsage>,
    pub unpriced_models: Vec<String>,
}

impl UsageSummary {
    pub fn is_empty(&self) -> bool {
        self.totals.turns == 0
    }

    pub fn breakdown(&self, tab: Breakdown) -> &[BreakdownRow] {
        tab.rows(self)
    }
}

pub fn display_harness(harness: &str) -> String {
    let trimmed = harness.trim();
    if trimmed.is_empty() {
        return "Unknown".into();
    }
    crate::provider::Kind::parse(trimmed)
        .map(|kind| kind.label().to_owned())
        .unwrap_or_else(|| trimmed.to_owned())
}

/// Dynamic note for providers that emitted turns without token metadata.
pub fn missing_usage_note(missing: &[MissingUsage]) -> Option<String> {
    if missing.is_empty() {
        return None;
    }
    let mut names: Vec<String> = Vec::new();
    for row in missing {
        let name = display_harness(&row.harness);
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let joined = match names.as_slice() {
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        many => {
            let (last, rest) = many.split_last()?;
            format!("{} and {last}", rest.join(", "))
        }
    };
    Some(format!(
        "Some turns with {joined} have no token data. These totals do not include them."
    ))
}

pub fn unpriced_models_note(models: &[String]) -> Option<String> {
    if models.is_empty() {
        return None;
    }
    let names: Vec<String> = models
        .iter()
        .map(|model| model_display_name(model))
        .collect();
    Some(format!(
        "No known price for {}. Tokens are counted; cost excludes those turns.",
        names.join(", ")
    ))
}

/// Display helper for estimated USD totals: cents normally, four decimals for
/// sub-cent amounts so tiny local turns remain legible.
pub fn format_usd(cost: f64) -> String {
    if !cost.is_finite() || cost <= 0. {
        "$0.00".into()
    } else if cost < 0.01 {
        format!("${cost:.4}")
    } else {
        format!("${cost:.2}")
    }
}

pub fn format_percent(value: f64) -> String {
    if value.is_finite() {
        format!("{value:.1}%")
    } else {
        "0.0%".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_use_inclusive_local_days_and_fill_missing_dates() {
        let today = Local
            .with_ymd_and_hms(2026, 12, 20, 12, 0, 0)
            .single()
            .unwrap()
            .timestamp_millis();
        assert_eq!(
            UsageRange::Today.bounds(today),
            ("2026-12-20".into(), "2026-12-20".into())
        );
        assert_eq!(
            UsageRange::SevenDays.bounds(today),
            ("2026-12-14".into(), "2026-12-20".into())
        );
        assert_eq!(
            UsageRange::ThirtyDays.bounds(today),
            ("2026-11-21".into(), "2026-12-20".into())
        );
        let days = day_sequence("2026-12-18", "2026-12-20");
        assert_eq!(days, ["2026-12-18", "2026-12-19", "2026-12-20"]);
        assert!(day_sequence("bad", "2026-12-20").is_empty());
        assert!(day_sequence("2026-12-20", "2026-12-18").is_empty());
        assert_eq!(short_day_label("2026-12-20"), "Dec 20");
        assert_eq!(long_day_label("2026-12-20"), "Dec 20, 2026");
    }

    #[test]
    fn totals_derive_cache_free_processed_tokens_and_hit_rate() {
        let totals = UsageTotals {
            turns: 2,
            cost_usd: 1.25,
            unpriced_turns: 1,
            tokens: Tokens {
                input: 100,
                output: 50,
                cache_read: 850,
                cache_creation: 50,
            },
            user_messages: 3,
            assistant_messages: 2,
        };
        assert_eq!(totals.tokens_without_cache_reads(), 200);
        assert_eq!(totals.tokens_with_cache_reads(), 1050);
        assert!((totals.cache_hit_rate() - 85.).abs() < 1e-9);
        assert_eq!(UsageTotals::default().cache_hit_rate(), 0.);
        assert_eq!(format_usd(0.), "$0.00");
        assert_eq!(format_usd(0.0042), "$0.0042");
        assert_eq!(format_usd(1.236), "$1.24");
        assert_eq!(format_percent(85.0), "85.0%");
    }

    #[test]
    fn missing_provider_note_lists_each_provider_once() {
        assert_eq!(missing_usage_note(&[]), None);
        let one = missing_usage_note(&[
            MissingUsage {
                harness: "mistral-vibe".into(),
                turns: 2,
            },
            MissingUsage {
                harness: "mistral-vibe".into(),
                turns: 1,
            },
        ])
        .unwrap();
        assert_eq!(
            one,
            "Some turns with Mistral Vibe have no token data. These totals do not include them."
        );
        let two = missing_usage_note(&[
            MissingUsage {
                harness: "opencode".into(),
                turns: 1,
            },
            MissingUsage {
                harness: "mistral-vibe".into(),
                turns: 1,
            },
        ])
        .unwrap();
        assert!(two.contains("OpenCode and Mistral Vibe"));
        assert_eq!(unpriced_models_note(&[]), None);
        assert_eq!(
            unpriced_models_note(&["mystery-model".into()]).unwrap(),
            "No known price for mystery-model. Tokens are counted; cost excludes those turns."
        );
    }

    #[test]
    fn record_cost_is_withheld_without_token_data_or_known_price() {
        let pricing = PricingTable::builtin();
        let mut record = UsageRecord {
            session_id: 7,
            turn_key: "turn:one".into(),
            at_ms: 0,
            day: "2026-12-20".into(),
            project: "/repo".into(),
            agent: "Memoria".into(),
            agent_id: "bot-memoria".into(),
            model: "claude-sonnet-5".into(),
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
        };
        record.estimate_cost(&pricing);
        assert_eq!(record.cost_usd, Some(2.0));
        record.model = "unlisted-model".into();
        record.estimate_cost(&pricing);
        assert_eq!(record.cost_usd, None);
        record.model = "claude-sonnet-5".into();
        record.has_token_data = false;
        record.estimate_cost(&pricing);
        assert_eq!(record.cost_usd, None);
    }
}
