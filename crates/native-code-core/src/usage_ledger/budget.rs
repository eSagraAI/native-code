//! Spending budgets evaluated from the local usage ledger.
//!
//! A budget is a USD cap for a calendar period (local day, Monday-based week
//! or calendar month). The global rule applies to every turn; an optional
//! per-Bot rule adds a tighter cap on that Bot's turns. The ledger stays the
//! single source of truth for spend: budgets never re-price old rows.
//!
//! State markers (`warned_period`, `paused_period`, `resumed_period`) are
//! stored per scope and keyed by the period bounds, so crossing a threshold
//! alerts once per period and a manual resume lasts only for the current one.

use super::{format_percent, format_usd, local_day};
use chrono::{Datelike, Duration as Days, NaiveDate};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const BUDGET_VERSION: u32 = 1;
pub const DEFAULT_WARNING_PERCENT: f64 = 80.;
pub const MIN_WARNING_PERCENT: f64 = 1.;
pub const MAX_WARNING_PERCENT: f64 = 100.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BudgetPeriod {
    Daily,
    Weekly,
    #[default]
    Monthly,
}

impl BudgetPeriod {
    pub const ALL: [Self; 3] = [Self::Daily, Self::Weekly, Self::Monthly];

    pub fn id(self) -> &'static str {
        match self {
            Self::Daily => "daily",
            Self::Weekly => "weekly",
            Self::Monthly => "monthly",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Daily => "Daily",
            Self::Weekly => "Weekly",
            Self::Monthly => "Monthly",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        match id.trim().to_ascii_lowercase().as_str() {
            "daily" => Some(Self::Daily),
            "weekly" => Some(Self::Weekly),
            "monthly" => Some(Self::Monthly),
            _ => None,
        }
    }

    /// Inclusive local-day bounds for the period containing `day`.
    pub fn bounds_for_day(self, day: &str) -> Option<(String, String)> {
        let day = NaiveDate::parse_from_str(day.trim(), "%Y-%m-%d").ok()?;
        let (start, end) = match self {
            Self::Daily => (day, day),
            Self::Weekly => {
                let start = day - Days::days(day.weekday().num_days_from_monday() as i64);
                (start, start + Days::days(6))
            }
            Self::Monthly => {
                let start = day.with_day(1)?;
                let next = if start.month() == 12 {
                    NaiveDate::from_ymd_opt(start.year() + 1, 1, 1)?
                } else {
                    NaiveDate::from_ymd_opt(start.year(), start.month() + 1, 1)?
                };
                let end = next - Days::days(1);
                (start, end)
            }
        };
        Some((
            start.format("%Y-%m-%d").to_string(),
            end.format("%Y-%m-%d").to_string(),
        ))
    }

    /// Stable key for budget state markers; includes the period kind so
    /// changing a rule from monthly to daily never reuses the old markers.
    pub fn period_key(self, day: &str) -> Option<String> {
        let (start, _) = self.bounds_for_day(day)?;
        Some(format!("{}:{start}", self.id()))
    }

    pub fn bounds_for_ms(self, now_ms: i64) -> (String, String, String) {
        let day = local_day(now_ms);
        match self.bounds_for_day(&day) {
            Some((from, to)) => {
                let key = self
                    .period_key(&day)
                    .unwrap_or_else(|| format!("{}:{from}", self.id()));
                (from, to, key)
            }
            None => (
                day.clone(),
                day.clone(),
                format!("{}:1970-01-01", self.id()),
            ),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetRule {
    #[serde(default)]
    pub period: BudgetPeriod,
    pub amount_usd: f64,
    #[serde(default = "default_warning_percent")]
    pub warning_percent: f64,
}

fn default_warning_percent() -> f64 {
    DEFAULT_WARNING_PERCENT
}

impl BudgetRule {
    pub fn new(period: BudgetPeriod, amount_usd: f64, warning_percent: f64) -> Self {
        Self {
            period,
            amount_usd,
            warning_percent,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if !self.amount_usd.is_finite() || self.amount_usd <= 0. {
            return Err("Budget amount must be a positive USD amount".into());
        }
        if !self.warning_percent.is_finite()
            || !(MIN_WARNING_PERCENT..=MAX_WARNING_PERCENT).contains(&self.warning_percent)
        {
            return Err(format!(
                "Warning threshold must be between {MIN_WARNING_PERCENT:.0}% and {MAX_WARNING_PERCENT:.0}%"
            ));
        }
        Ok(())
    }
}

impl Default for BudgetRule {
    fn default() -> Self {
        Self {
            period: BudgetPeriod::Monthly,
            amount_usd: 10.,
            warning_percent: DEFAULT_WARNING_PERCENT,
        }
    }
}

/// Persisted markers for one budget scope. Missing fields default to `None`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BudgetScopeState {
    /// Period key in which the threshold warning was already emitted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warned_period: Option<String>,
    /// Period key in which the budget automatically paused turns.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paused_period: Option<String>,
    /// Period key in which the user manually resumed despite the cap.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resumed_period: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BudgetConfig {
    pub version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub global: Option<BudgetRule>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub bots: BTreeMap<String, BudgetRule>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub state: BTreeMap<String, BudgetScopeState>,
}

impl Default for BudgetConfig {
    fn default() -> Self {
        Self {
            version: BUDGET_VERSION,
            global: None,
            bots: BTreeMap::new(),
            state: BTreeMap::new(),
        }
    }
}

impl BudgetConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != BUDGET_VERSION {
            return Err(format!(
                "Unsupported budget settings version {} (expected {BUDGET_VERSION})",
                self.version
            ));
        }
        if let Some(rule) = &self.global {
            rule.validate()?;
        }
        for (bot, rule) in &self.bots {
            if bot.trim().is_empty() {
                return Err("Budget Bot id cannot be empty".into());
            }
            rule.validate()
                .map_err(|error| format!("Bot {bot}: {error}"))?;
        }
        Ok(())
    }

    pub fn from_json(raw: &str) -> Result<Self, String> {
        let config: Self =
            serde_json::from_str(raw).map_err(|error| format!("Cannot read budgets: {error}"))?;
        config.validate()?;
        Ok(config)
    }

    pub fn to_json(&self) -> Result<String, String> {
        self.validate()?;
        serde_json::to_string(self).map_err(|error| error.to_string())
    }
}

/// Scope of a budget rule.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "scope", rename_all = "lowercase")]
pub enum BudgetTarget {
    Global,
    Bot {
        #[serde(rename = "botId")]
        id: String,
        #[serde(rename = "botName", default)]
        name: String,
    },
}

impl BudgetTarget {
    pub fn bot(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self::Bot {
            id: id.into(),
            name: name.into(),
        }
    }

    pub fn scope_key(&self) -> String {
        match self {
            Self::Global => "global".into(),
            Self::Bot { id, .. } => format!("bot:{id}"),
        }
    }

    pub fn bot_id(&self) -> Option<&str> {
        match self {
            Self::Bot { id, .. } => Some(id),
            Self::Global => None,
        }
    }

    pub fn display_name(&self) -> String {
        match self {
            Self::Global => "Global".into(),
            Self::Bot { id, name } => {
                let name = name.trim();
                if name.is_empty() {
                    id.clone()
                } else {
                    name.to_owned()
                }
            }
        }
    }

    pub fn scope_label(&self, period: BudgetPeriod) -> String {
        match self {
            Self::Global => format!("Global {} budget", period.id()),
            Self::Bot { .. } => format!("{}'s {} budget", self.display_name(), period.id()),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BudgetState {
    #[default]
    Active,
    Paused,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BudgetSpend {
    pub cost_usd: f64,
    pub turns: u64,
    pub unpriced_turns: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetStatus {
    pub target: BudgetTarget,
    pub period: BudgetPeriod,
    pub amount_usd: f64,
    pub warning_percent: f64,
    pub from_day: String,
    pub to_day: String,
    pub period_key: String,
    pub spent_usd: f64,
    pub turns: u64,
    /// Turns with token data whose model or used category has no price. Their
    /// cost is excluded instead of invented as zero.
    pub unpriced_turns: u64,
    pub remaining_usd: f64,
    pub percent_used: f64,
    pub state: BudgetState,
    pub warning: bool,
    pub paused: bool,
    /// The user manually resumed this scope during the current period.
    pub resumed: bool,
}

impl BudgetStatus {
    pub fn exceeded(&self) -> bool {
        self.paused
    }

    pub fn warning_message(&self) -> String {
        format!(
            "Budget warning: {} is {} used ({} of {}; {} left).",
            self.target.scope_label(self.period),
            format_percent(self.percent_used),
            format_usd(self.spent_usd),
            format_usd(self.amount_usd),
            format_usd(self.remaining_usd),
        )
    }

    pub fn paused_message(&self) -> String {
        format!(
            "Budget exceeded: {} paused new turns ({} of {}). Raise the limit or resume it in Settings → Usage.",
            self.target.scope_label(self.period),
            format_usd(self.spent_usd),
            format_usd(self.amount_usd),
        )
    }

    pub fn warning_banner(&self) -> String {
        format!(
            "{} is {} used · {} left of {}",
            self.target.scope_label(self.period),
            format_percent(self.percent_used),
            format_usd(self.remaining_usd),
            format_usd(self.amount_usd),
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BudgetBlock {
    pub target: BudgetTarget,
    pub status: BudgetStatus,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BudgetEventKind {
    Warning,
    Paused,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BudgetEvent {
    pub target: BudgetTarget,
    pub kind: BudgetEventKind,
    pub status: BudgetStatus,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BudgetOverview {
    pub config: BudgetConfig,
    pub global: Option<BudgetStatus>,
    /// Runtime status for every known Bot, including those inheriting global.
    pub bot_effective: BTreeMap<String, BotBudgetView>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BudgetEvaluation {
    pub overview: BudgetOverview,
    /// Newly crossed threshold/pause notices for this evaluation. Persisted
    /// markers ensure each fires once per period.
    pub events: Vec<BudgetEvent>,
}

/// Effective view for one Bot: its override status (if any) plus the global
/// status that still applies to it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BotBudgetView {
    pub id: String,
    pub name: String,
    pub override_status: Option<BudgetStatus>,
    pub global_status: Option<BudgetStatus>,
}

impl BudgetOverview {
    /// The first active block for `bot_id` (the global cap first, then its
    /// override), or the global block alone when no Bot is named. Answers from
    /// the overview already in memory, without querying the store.
    pub fn block_for(&self, bot_id: Option<&str>) -> Option<BudgetBlock> {
        if let Some(view) = bot_id.and_then(|id| self.bot_effective.get(id)) {
            return view.block();
        }
        self.global
            .as_ref()
            .filter(|status| status.paused)
            .map(|status| BudgetBlock {
                target: status.target.clone(),
                status: status.clone(),
                message: status.paused_message(),
            })
    }
}

impl BotBudgetView {
    /// The first active block for this Bot: global first, then its override.
    pub fn block(&self) -> Option<BudgetBlock> {
        let status = [self.global_status.as_ref(), self.override_status.as_ref()]
            .into_iter()
            .flatten()
            .find(|status| status.paused)?;
        Some(BudgetBlock {
            target: status.target.clone(),
            status: status.clone(),
            message: status.paused_message(),
        })
    }

    pub fn status(&self) -> Option<&BudgetStatus> {
        self.override_status
            .as_ref()
            .or(self.global_status.as_ref())
    }
}

/// Computes a status from already-loaded spend and persisted markers.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_status(
    target: BudgetTarget,
    rule: &BudgetRule,
    state: &BudgetScopeState,
    from_day: String,
    to_day: String,
    period_key: String,
    spend: BudgetSpend,
) -> BudgetStatus {
    let spent = spend.cost_usd.max(0.);
    let remaining = (rule.amount_usd - spent).max(0.);
    let percent_used = if rule.amount_usd > 0. {
        spent / rule.amount_usd * 100.
    } else {
        0.
    };
    let resumed = state.resumed_period.as_deref() == Some(period_key.as_str());
    let paused = spent >= rule.amount_usd && !resumed;
    let warning = percent_used >= rule.warning_percent;
    BudgetStatus {
        target,
        period: rule.period,
        amount_usd: rule.amount_usd,
        warning_percent: rule.warning_percent,
        from_day,
        to_day,
        period_key,
        spent_usd: spent,
        turns: spend.turns,
        unpriced_turns: spend.unpriced_turns,
        remaining_usd: remaining,
        percent_used,
        state: if paused {
            BudgetState::Paused
        } else {
            BudgetState::Active
        },
        warning,
        paused,
        resumed,
    }
}

/// Pure overview computation used by UI surfaces; state-marker reconciliation
/// lives in the store helper that can persist changes.
pub fn overview_from_statuses(
    config: BudgetConfig,
    global: Option<BudgetStatus>,
    mut configured_bots: BTreeMap<String, BudgetStatus>,
    bots: &[(String, String)],
) -> BudgetOverview {
    let mut bot_effective = BTreeMap::new();
    for (id, name) in bots {
        let override_status = configured_bots.remove(id);
        bot_effective.insert(
            id.clone(),
            BotBudgetView {
                id: id.clone(),
                name: name.clone(),
                override_status,
                global_status: global.clone(),
            },
        );
    }
    for (id, status) in configured_bots {
        bot_effective.insert(
            id.clone(),
            BotBudgetView {
                id: id.clone(),
                name: status.target.display_name(),
                override_status: Some(status),
                global_status: global.clone(),
            },
        );
    }
    BudgetOverview {
        config,
        global,
        bot_effective,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn period_bounds_cover_daily_monday_weeks_and_calendar_months() {
        assert_eq!(
            BudgetPeriod::Daily.bounds_for_day("2026-12-25"),
            Some(("2026-12-25".into(), "2026-12-25".into()))
        );
        // 2026-12-25 is a Friday; its Monday-based week is Dec 21–27.
        assert_eq!(
            BudgetPeriod::Weekly.bounds_for_day("2026-12-25"),
            Some(("2026-12-21".into(), "2026-12-27".into()))
        );
        assert_eq!(
            BudgetPeriod::Weekly.bounds_for_day("2026-12-27"),
            Some(("2026-12-21".into(), "2026-12-27".into()))
        );
        assert_eq!(
            BudgetPeriod::Monthly.bounds_for_day("2026-12-25"),
            Some(("2026-12-01".into(), "2026-12-31".into()))
        );
        assert_eq!(
            BudgetPeriod::Monthly.bounds_for_day("2028-02-10"),
            Some(("2028-02-01".into(), "2028-02-29".into()))
        );
        assert_eq!(BudgetPeriod::Monthly.bounds_for_day("bad"), None);
        assert_ne!(
            BudgetPeriod::Daily.period_key("2026-12-01"),
            BudgetPeriod::Monthly.period_key("2026-12-01")
        );
    }

    #[test]
    fn config_defaults_accept_old_missing_fields_and_reject_bad_versions() {
        let empty = BudgetConfig::default();
        assert_eq!(empty.version, BUDGET_VERSION);
        assert!(empty.validate().is_ok());
        let parsed = BudgetConfig::from_json(
            r#"{"global":{"amountUsd":25.0},"bots":{"b1":{"period":"weekly","amountUsd":5.0,"warningPercent":90}}}"#,
        )
        .unwrap();
        let rule = parsed.global.unwrap();
        assert_eq!(rule.period, BudgetPeriod::Monthly);
        assert_eq!(rule.warning_percent, 80.);
        assert_eq!(parsed.bots["b1"].period, BudgetPeriod::Weekly);
        assert!(BudgetConfig::from_json(r#"{"version":2}"#).is_err());
        assert!(BudgetConfig::from_json(r#"{"global":{"amountUsd":0.0}}"#).is_err());
        assert!(
            BudgetConfig::from_json(r#"{"global":{"amountUsd":5.0,"warningPercent":150}}"#)
                .is_err()
        );
    }

    #[test]
    fn status_marks_threshold_pause_and_manual_resume() {
        let target = BudgetTarget::bot("b1", "Memoria");
        let rule = BudgetRule::new(BudgetPeriod::Monthly, 10., 80.);
        let mut state = BudgetScopeState::default();
        let status = evaluate_status(
            target.clone(),
            &rule,
            &state,
            "2026-12-01".into(),
            "2026-12-31".into(),
            "monthly:2026-12-01".into(),
            BudgetSpend {
                cost_usd: 8.,
                turns: 2,
                unpriced_turns: 0,
            },
        );
        assert!(status.warning);
        assert!(!status.paused);
        assert!((status.remaining_usd - 2.).abs() < 1e-9);
        assert!((status.percent_used - 80.).abs() < 1e-9);

        state.resumed_period = Some("monthly:2026-12-01".into());
        let paused = evaluate_status(
            target,
            &rule,
            &BudgetScopeState::default(),
            "2026-12-01".into(),
            "2026-12-31".into(),
            "monthly:2026-12-01".into(),
            BudgetSpend {
                cost_usd: 10.5,
                turns: 3,
                unpriced_turns: 1,
            },
        );
        assert!(paused.paused);
        assert_eq!(paused.state, BudgetState::Paused);
        assert_eq!(paused.remaining_usd, 0.);
        assert_eq!(paused.unpriced_turns, 1);
        assert!(paused.paused_message().contains("Budget exceeded"));
        assert!(paused.warning_message().contains("Budget warning"));

        let resumed = evaluate_status(
            BudgetTarget::bot("b1", "Memoria"),
            &rule,
            &state,
            "2026-12-01".into(),
            "2026-12-31".into(),
            "monthly:2026-12-01".into(),
            BudgetSpend {
                cost_usd: 10.5,
                turns: 3,
                unpriced_turns: 0,
            },
        );
        assert!(!resumed.paused);
        assert!(resumed.resumed);
        assert_eq!(resumed.state, BudgetState::Active);
    }

    #[test]
    fn overview_blocks_from_memory_like_the_store_query() {
        let rule = BudgetRule::new(BudgetPeriod::Daily, 1., 80.);
        let paused = evaluate_status(
            BudgetTarget::Global,
            &rule,
            &BudgetScopeState::default(),
            "2026-12-30".into(),
            "2026-12-30".into(),
            "daily:2026-12-30".into(),
            BudgetSpend {
                cost_usd: 1.5,
                turns: 1,
                unpriced_turns: 0,
            },
        );
        let active = evaluate_status(
            BudgetTarget::bot("b1", "One"),
            &rule,
            &BudgetScopeState::default(),
            "2026-12-30".into(),
            "2026-12-30".into(),
            "daily:2026-12-30".into(),
            BudgetSpend {
                cost_usd: 0.2,
                turns: 1,
                unpriced_turns: 0,
            },
        );
        let bots = [("b1".to_string(), "One".to_string())];
        let overview = overview_from_statuses(
            BudgetConfig::default(),
            Some(active.clone()),
            BTreeMap::from([("b1".to_string(), active.clone())]),
            &bots,
        );
        assert!(overview.block_for(None).is_none());
        assert!(overview.block_for(Some("b1")).is_none());
        // Unknown Bots inherit the global cap.
        assert!(overview.block_for(Some("missing")).is_none());
        let global_paused = overview_from_statuses(
            BudgetConfig::default(),
            Some(paused.clone()),
            BTreeMap::from([("b1".to_string(), active)]),
            &bots,
        );
        let block = global_paused.block_for(None).expect("global block");
        assert_eq!(block.target, BudgetTarget::Global);
        assert!(block.message.contains("Budget exceeded"));
        let bot_block = global_paused
            .block_for(Some("b1"))
            .expect("inherited block");
        assert_eq!(bot_block.target, BudgetTarget::Global);
        let unknown = global_paused
            .block_for(Some("missing"))
            .expect("unknown Bot inherits global");
        assert_eq!(unknown.target, BudgetTarget::Global);
        let bot_paused = evaluate_status(
            BudgetTarget::bot("b1", "One"),
            &rule,
            &BudgetScopeState::default(),
            "2026-12-30".into(),
            "2026-12-30".into(),
            "daily:2026-12-30".into(),
            BudgetSpend {
                cost_usd: 1.5,
                turns: 1,
                unpriced_turns: 0,
            },
        );
        let override_paused = overview_from_statuses(
            BudgetConfig::default(),
            Some(active_status()),
            BTreeMap::from([("b1".to_string(), bot_paused)]),
            &bots,
        );
        assert!(override_paused.block_for(None).is_none());
        assert!(override_paused.block_for(Some("missing")).is_none());
        assert_eq!(
            override_paused
                .block_for(Some("b1"))
                .expect("override block")
                .target,
            BudgetTarget::bot("b1", "One")
        );
    }

    fn active_status() -> BudgetStatus {
        evaluate_status(
            BudgetTarget::Global,
            &BudgetRule::new(BudgetPeriod::Daily, 1., 80.),
            &BudgetScopeState::default(),
            "2026-12-30".into(),
            "2026-12-30".into(),
            "daily:2026-12-30".into(),
            BudgetSpend {
                cost_usd: 0.1,
                turns: 1,
                unpriced_turns: 0,
            },
        )
    }
}
