//! Local token/cost dashboard, opened from the footer usage popover.
//! Aggregates come from SQLite (`usage_ledger`) on a background worker; no
//! transcript is replayed and nothing is recomputed per render.
use crate::{
    budget_ui::{progress_bar, status_summary, warning_banner},
    modal,
    runtime::{Database, locked},
    theme::*,
};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, FontWeight, Global, MouseButton, Role,
    SharedString, Window, div, prelude::*, px,
};
use native_code_core::{
    context::format_tokens,
    usage::{
        human_duration,
        subscriptions::{self, LocalSubscription, SubscriptionReport, SubscriptionState},
    },
    usage_ledger::{
        Breakdown, BreakdownRow, BudgetStatus, BudgetTarget, UsageRange, UsageSummary,
        display_harness, format_percent, format_usd, long_day_label, missing_usage_note,
        model_display_name, short_day_label, unpriced_models_note,
    },
};

struct Shared(Entity<UsageDashboard>);
impl Global for Shared {}

pub(crate) fn get(cx: &App) -> Option<Entity<UsageDashboard>> {
    cx.try_global::<Shared>().map(|shared| shared.0.clone())
}

pub(crate) fn install(store: Database, cx: &mut App) {
    if get(cx).is_some() {
        return;
    }
    let view = cx.new(|cx| UsageDashboard::new(store, cx));
    cx.set_global(Shared(view));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SortKey {
    Name,
    Cost,
    Share,
    Tokens,
    CacheHit,
}

impl SortKey {
    fn id(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Cost => "cost",
            Self::Share => "share",
            Self::Tokens => "tokens",
            Self::CacheHit => "cache-hit",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sort {
    key: SortKey,
    descending: bool,
}

pub(crate) struct UsageDashboard {
    store: Database,
    open: bool,
    range: UsageRange,
    summary: Option<UsageSummary>,
    budget: Option<BudgetStatus>,
    loading: bool,
    error: Option<String>,
    tab: Breakdown,
    sort: Sort,
    focus: FocusHandle,
    previous_focus: Option<FocusHandle>,
    focus_pending: bool,
    generation: u64,
    /// Local-only CLI subscription scan, refreshed on open/focus and when the
    /// stat signature of its config files changes.
    subscriptions: Option<SubscriptionReport>,
    subscriptions_loading: bool,
    subscription_signature: Option<u64>,
    subscriptions_generation: u64,
    watched_epoch: u64,
    last_day: String,
    /// RAII window-activation observer, held only while the modal is open so
    /// closing drops the subscription and unsubscribes from the window.
    activation: Option<gpui::Subscription>,
    _clock: gpui::Task<()>,
    #[cfg(test)]
    test_subscriptions: Option<SubscriptionReport>,
}

impl UsageDashboard {
    fn new(store: Database, cx: &mut Context<Self>) -> Self {
        let clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(1_500))
                    .await;
                if this.update(cx, |this, cx| this.poll_live(cx)).is_err() {
                    break;
                }
            }
        });
        Self {
            store,
            open: false,
            range: UsageRange::Today,
            summary: None,
            budget: None,
            loading: false,
            error: None,
            tab: Breakdown::Model,
            sort: Sort {
                key: SortKey::Cost,
                descending: true,
            },
            focus: cx.focus_handle(),
            previous_focus: None,
            focus_pending: false,
            generation: 0,
            subscriptions: None,
            subscriptions_loading: false,
            subscription_signature: None,
            subscriptions_generation: 0,
            watched_epoch: 0,
            last_day: String::new(),
            activation: None,
            _clock: clock,
            #[cfg(test)]
            test_subscriptions: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    pub(crate) fn open(&mut self, cx: &mut Context<Self>) {
        self.open = true;
        self.previous_focus = None;
        self.focus_pending = true;
        self.error = None;
        self.summary = None;
        self.subscription_signature = None;
        self.reload(cx);
        self.refresh_subscriptions(cx);
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.open = false;
        self.focus_pending = false;
        self.generation = self.generation.wrapping_add(1);
        self.loading = false;
        // Dropping the RAII subscription unsubscribes from window activation;
        // render registers a fresh observer the next time the modal opens.
        self.activation = None;
        if let Some(previous) = self.previous_focus.take() {
            window.focus(&previous, cx);
        }
        cx.notify();
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        self.error = None;
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let range = self.range;
        let store = self.store.clone();
        let now = native_code_core::time::now_ms().min(i64::MAX as u64) as i64;
        self.watched_epoch = crate::runtime::usage_epoch();
        self.last_day = native_code_core::usage_ledger::local_day(now);
        let work = cx.background_executor().spawn(async move {
            let db = locked(&store)?;
            let summary = db.usage_summary(range, now)?;
            let budget = db.usage_budget_status(&BudgetTarget::Global, now)?;
            Ok::<_, String>((summary, budget))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.loading = false;
                match result {
                    Ok((summary, budget)) => {
                        this.summary = Some(summary);
                        this.budget = budget;
                        this.error = None;
                    }
                    Err(error) => {
                        this.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn set_range(&mut self, range: UsageRange, cx: &mut Context<Self>) {
        if self.range == range {
            return;
        }
        self.range = range;
        self.summary = None;
        self.reload(cx);
    }

    /// Local-only subscription scan (stat signature first, then file reads on
    /// a background thread). Never calls provider endpoints.
    fn refresh_subscriptions(&mut self, cx: &mut Context<Self>) {
        #[cfg(test)]
        if let Some(report) = self.test_subscriptions.clone() {
            self.subscriptions = Some(report);
            self.subscriptions_loading = false;
            self.subscription_signature = Some(subscriptions::local_signature());
            cx.notify();
            return;
        }
        let signature = subscriptions::local_signature();
        self.subscription_signature = Some(signature);
        self.subscriptions_loading = true;
        self.subscriptions_generation = self.subscriptions_generation.wrapping_add(1);
        let generation = self.subscriptions_generation;
        let work = cx
            .background_executor()
            .spawn(async move { subscriptions::detect_local() });
        cx.spawn(async move |this, cx| {
            let report = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.subscriptions_generation != generation {
                    return;
                }
                this.subscriptions = Some(report);
                this.subscriptions_loading = false;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Cheap live check called by the open-dashboard clock and on window
    /// focus: reload the ledger aggregate only when a turn was recorded (or
    /// the local day rolled over), and re-scan subscriptions only when their
    /// local files' stat signature changed.
    fn poll_live(&mut self, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        let now = native_code_core::time::now_ms().min(i64::MAX as u64) as i64;
        let day = native_code_core::usage_ledger::local_day(now);
        let epoch = crate::runtime::usage_epoch();
        let signature = subscriptions::local_signature();
        let stale_numbers = epoch != self.watched_epoch || day != self.last_day;
        let stale_subscriptions = !self.subscriptions_loading
            && (self.subscription_signature != Some(signature) || self.subscriptions.is_none());
        if stale_numbers {
            self.reload(cx);
        }
        if stale_subscriptions {
            self.refresh_subscriptions(cx);
        }
    }

    fn set_tab(&mut self, tab: Breakdown, cx: &mut Context<Self>) {
        if self.tab != tab {
            self.tab = tab;
            cx.notify();
        }
    }

    fn sort_by(&mut self, key: SortKey, cx: &mut Context<Self>) {
        if self.sort.key == key {
            self.sort.descending = !self.sort.descending;
        } else {
            self.sort.key = key;
            self.sort.descending = !matches!(key, SortKey::Name);
        }
        cx.notify();
    }

    fn sorted_rows(&self, summary: &UsageSummary) -> Vec<BreakdownRow> {
        sorted_rows_for(self.tab, self.sort, summary)
    }

    fn header(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut ranges = Vec::new();
        for range in UsageRange::ALL {
            let selected = self.range == range;
            let id = SharedString::from(format!("usage-dashboard-range-{}", range.id()));
            ranges.push(
                div()
                    .id(id)
                    .debug_selector(move || format!("usage-dashboard-range-{}", range.id()))
                    .role(Role::Button)
                    .aria_label(format!("Show {}", range.label().to_lowercase()))
                    .aria_selected(selected)
                    .focusable()
                    .tab_index(0)
                    .focus_visible(crate::primitives::focus_ring)
                    .h(px(26.))
                    .px(px(10.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_size(px(11.5))
                    .line_height(px(16.))
                    .font_weight(if selected {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(content(if selected { 1. } else { 0.55 }))
                    .when(selected, |d| {
                        d.bg(content(0.12)).border_1().border_color(content(0.08))
                    })
                    .when(!selected, |d| {
                        d.hover(|s| s.bg(content(0.06)).text_color(content(0.85)))
                    })
                    .child(range.label())
                    .on_click(cx.listener(move |this, _, _, cx| this.set_range(range, cx)))
                    .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            this.set_range(range, cx);
                        }
                    })),
            );
        }
        let subtitle = match &self.summary {
            Some(summary) if !summary.is_empty() => {
                if summary.from_day == summary.to_day {
                    format!("Local ledger · {}", short_day_label(&summary.to_day))
                } else {
                    format!(
                        "Local ledger · {} – {}",
                        short_day_label(&summary.from_day),
                        short_day_label(&summary.to_day)
                    )
                }
            }
            _ => "Local token accounting and estimated API cost".into(),
        };
        div()
            .flex_shrink_0()
            .px(px(24.))
            .pt(px(20.))
            .pb(px(16.))
            .border_b_1()
            .border_color(content(0.07))
            .flex()
            .items_start()
            .gap(px(16.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(20.))
                            .line_height(px(26.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(1.))
                            .child("Usage dashboard"),
                    )
                    .child(
                        div()
                            .mt(px(3.))
                            .text_size(px(11.5))
                            .line_height(px(17.))
                            .text_color(content(0.52))
                            .child(subtitle),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .h(px(30.))
                            .rounded(px(10.))
                            .bg(content(0.035))
                            .border_1()
                            .border_color(content(0.07))
                            .p(px(2.))
                            .flex()
                            .items_center()
                            .gap(px(1.))
                            .children(ranges),
                    )
                    .child(self.icon_button(
                        "usage-dashboard-refresh",
                        "Refresh usage dashboard",
                        "usage-dashboard-refresh",
                        "refresh",
                        cx,
                        |this, _, cx| {
                            this.reload(cx);
                            this.refresh_subscriptions(cx);
                        },
                    ))
                    .child(self.icon_button(
                        "usage-dashboard-close",
                        "Close usage dashboard",
                        "usage-dashboard-close",
                        "close",
                        cx,
                        |this, window, cx| this.close(window, cx),
                    )),
            )
            .into_any_element()
    }

    fn icon_button(
        &self,
        id: &'static str,
        label: &'static str,
        selector: &'static str,
        glyph: &'static str,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let action = std::rc::Rc::new(action);
        let click = action.clone();
        let key = action;
        div()
            .id(id)
            .debug_selector(move || selector.to_owned())
            .role(Role::Button)
            .aria_label(label)
            .focusable()
            .tab_index(0)
            .focus_visible(crate::primitives::focus_ring)
            .size(px(28.))
            .rounded(px(8.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_color(content(0.6))
            .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
            .child(icon(glyph, 14.).text_color(content(0.62)))
            .on_click(cx.listener(move |this, _, window, cx| click(this, window, cx)))
            .on_key_down(
                cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        cx.stop_propagation();
                        key(this, window, cx);
                    }
                }),
            )
            .into_any_element()
    }

    fn budget_strip(&self) -> Option<AnyElement> {
        let status = self.budget.as_ref()?;
        let mut strip = div()
            .debug_selector(|| "usage-dashboard-budget".into())
            .rounded_lg()
            .border_1()
            .border_color(content(0.08))
            .bg(content(0.03))
            .px(px(14.))
            .py(px(11.))
            .flex()
            .flex_col()
            .gap(px(7.))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.88))
                            .child(status.target.scope_label(status.period)),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .text_color(content(0.55))
                            .child(status_summary(status)),
                    ),
            )
            .child(progress_bar("usage-dashboard-budget-bar", status, 7.));
        if status.warning || status.paused {
            strip = strip.child(warning_banner("usage-dashboard-budget-banner", status));
        }
        Some(strip.into_any_element())
    }
    fn content(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if self.loading && self.summary.is_none() {
            return loading_state(self.range);
        }
        if let Some(error) = &self.error
            && self.summary.is_none()
        {
            return error_state(error, cx);
        }
        let Some(summary) = self.summary.clone() else {
            return loading_state(self.range);
        };
        let missing_note = missing_usage_note(&summary.missing);
        if summary.is_empty() {
            return div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .pt(px(18.))
                .when_some(self.budget_strip(), |d, strip| d.child(strip))
                .when_some(self.subscriptions_card(), |d, card| d.child(card))
                .child(
                    div()
                        .debug_selector(|| "usage-dashboard-empty".into())
                        .rounded(px(14.))
                        .border_1()
                        .border_color(content(0.06))
                        .bg(content(0.025))
                        .py(px(44.))
                        .px(px(16.))
                        .flex()
                        .flex_col()
                        .items_center()
                        .text_center()
                        .child(
                            div()
                                .size(px(44.))
                                .rounded(px(12.))
                                .bg(content(0.05))
                                .border_1()
                                .border_color(content(0.07))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon("chart-square", 20.).text_color(content(0.55))),
                        )
                        .child(
                            div()
                                .mt(px(14.))
                                .text_size(px(14.))
                                .font_weight(FontWeight::MEDIUM)
                                .child("No token data yet"),
                        )
                        .child(
                            div()
                                .mt_1()
                                .max_w(px(380.))
                                .text_size(px(12.))
                                .line_height(px(18.))
                                .text_color(content(0.52))
                                .child("Turns appear here automatically once a provider reports token usage. Cost uses documented list prices; unknown models are left unpriced."),
                        ),
                )
                .when_some(missing_note.map(missing_note_strip), |d, strip| {
                    d.child(strip)
                })
                .into_any_element();
        }
        let mut column = div().flex().flex_col().gap(px(16.)).pt(px(18.));
        if let Some(strip) = self.budget_strip() {
            column = column.child(strip);
        }
        column = column.child(self.overview(&summary));
        column = column.child(self.totals(&summary));
        if let Some(card) = self.subscriptions_card() {
            column = column.child(card);
        }
        if let Some(note) = unpriced_models_note(&summary.unpriced_models) {
            column = column.child(
                div()
                    .id("usage-unpriced-note")
                    .debug_selector(|| "usage-unpriced-note".into())
                    .role(Role::Status)
                    .rounded(px(10.))
                    .bg(content(0.025))
                    .border_1()
                    .border_color(content(0.06))
                    .px(px(12.))
                    .py(px(9.))
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .child(icon("circle-alert", 13.).text_color(content(0.5)))
                    .child(
                        div()
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .text_color(content(0.58))
                            .child(note),
                    ),
            );
        }
        column = column.child(self.breakdown(&summary, cx));
        if let Some(note) = missing_note {
            column = column.child(missing_note_strip(note));
        }
        column.into_any_element()
    }

    /// Subscriptions detected purely from local CLI/provider files. Shows the
    /// plan label, signed-in/expired/key-present state, and where it came
    /// from; never opens a connection and never prints tokens.
    fn subscriptions_card(&self) -> Option<AnyElement> {
        let now = native_code_core::time::now_ms().min(i64::MAX as u64) as i64;
        let rows: Vec<AnyElement> = self
            .subscriptions
            .as_ref()
            .map(|report| {
                report
                    .subscriptions
                    .iter()
                    .enumerate()
                    .map(|(index, sub)| subscription_row(sub, index, now))
                    .collect()
            })
            .unwrap_or_default();
        let mut body = div()
            .id("usage-subscriptions")
            .debug_selector(|| "usage-subscriptions".into())
            .role(Role::Group)
            .aria_label("Subscriptions detected locally")
            .rounded(px(14.))
            .bg(content(0.035))
            .border_1()
            .border_color(content(0.07))
            .px(px(16.))
            .py(px(14.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .pb(px(8.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.92))
                            .child("Subscriptions"),
                    )
                    .child(
                        div()
                            .debug_selector(|| "usage-subscriptions-local-note".into())
                            .rounded_full()
                            .bg(content(0.06))
                            .border_1()
                            .border_color(content(0.06))
                            .px(px(8.))
                            .py(px(2.))
                            .text_size(px(10.))
                            .line_height(px(14.))
                            .text_color(content(0.5))
                            .child("Detected locally · no requests"),
                    ),
            );
        if self.subscriptions_loading && rows.is_empty() {
            body = body.child(
                div()
                    .debug_selector(|| "usage-subscriptions-loading".into())
                    .py(px(10.))
                    .text_size(px(11.5))
                    .text_color(content(0.5))
                    .child("Scanning local CLI credentials…"),
            );
        } else if rows.is_empty() {
            body = body.child(
                div()
                    .debug_selector(|| "usage-subscriptions-empty".into())
                    .py(px(10.))
                    .text_size(px(11.5))
                    .line_height(px(17.))
                    .text_color(content(0.5))
                    .child("No local CLI subscription or API key was found. Sign in with Claude Code, Codex, OpenCode Go, Devin or Pi and reopen this dashboard."),
            );
        } else {
            body = body.children(rows);
        }
        if let Some(report) = &self.subscriptions
            && !report.missing.is_empty()
            && report.has_any()
        {
            let names: Vec<&str> = report
                .missing
                .iter()
                .map(|id| subscription_provider_label(id))
                .collect();
            body = body.child(
                div()
                    .debug_selector(|| "usage-subscriptions-missing".into())
                    .mt(px(6.))
                    .pt(px(8.))
                    .border_t_1()
                    .border_color(content(0.05))
                    .text_size(px(10.5))
                    .line_height(px(15.))
                    .text_color(content(0.38))
                    .child(format!("Not detected locally: {}", names.join(", "))),
            );
        }
        Some(body.into_any_element())
    }

    fn overview(&self, summary: &UsageSummary) -> AnyElement {
        let max_cost = summary
            .days
            .iter()
            .map(|day| day.cost_usd)
            .fold(0_f64, f64::max);
        let single_day = summary.days.len() == 1;
        let bars = summary.days.iter().map(|day| {
            let ratio = if max_cost > 0. {
                (day.cost_usd / max_cost).clamp(0., 1.) as f32
            } else {
                0.
            };
            let height = if ratio > 0. {
                (ratio * 96.).max(4.)
            } else {
                2.
            };
            let today = day.day == summary.to_day;
            div()
                .flex_1()
                .when(single_day, |d| d.max_w(px(64.)))
                .h(px(104.))
                .flex()
                .items_end()
                .child(div().w_full().h(px(height)).rounded_t(px(3.)).bg(if today {
                    content(0.78)
                } else if ratio > 0. {
                    content(0.42)
                } else {
                    content(0.075)
                }))
        });
        let first = summary
            .days
            .first()
            .map(|day| short_day_label(&day.day))
            .unwrap_or_default();
        let middle = summary
            .days
            .get(summary.days.len() / 2)
            .map(|day| short_day_label(&day.day))
            .unwrap_or_default();
        let last = if summary.to_day.is_empty() {
            String::new()
        } else {
            format!("Today · {}", short_day_label(&summary.to_day))
        };
        let axis = if summary.from_day == summary.to_day {
            div()
                .mt(px(6.))
                .text_size(px(10.))
                .line_height(px(14.))
                .text_color(content(0.35))
                .child(format!("Today · {}", short_day_label(&summary.to_day)))
        } else {
            div()
                .mt(px(6.))
                .flex()
                .justify_between()
                .text_size(px(10.))
                .line_height(px(14.))
                .text_color(content(0.35))
                .child(first)
                .child(middle)
                .child(last)
        };
        let average = summary.totals.cost_usd / summary.range.days() as f64;
        let chart_description = format!(
            "Estimated daily cost chart from {} to {}; peak day {}.",
            summary.from_day,
            summary.to_day,
            format_usd(max_cost)
        );
        let unpriced_chip = (summary.totals.unpriced_turns > 0).then(|| {
            let count = summary.totals.unpriced_turns;
            let label = if count == 1 {
                "1 unpriced turn excluded".to_owned()
            } else {
                format!("{count} unpriced turns excluded")
            };
            div()
                .debug_selector(|| "usage-overview-unpriced".into())
                .mt(px(6.))
                .flex()
                .self_start()
                .items_center()
                .gap(px(5.))
                .rounded_full()
                .border_1()
                .border_color(content(0.12))
                .bg(content(0.045))
                .px(px(8.))
                .py(px(2.))
                .text_size(px(10.))
                .line_height(px(14.))
                .text_color(content(0.55))
                .child(label)
        });
        div()
            .flex()
            .gap(px(14.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .rounded(px(14.))
                    .bg(content(0.04))
                    .border_1()
                    .border_color(content(0.07))
                    .px(px(16.))
                    .py(px(14.))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .justify_between()
                            .gap(px(12.))
                            .child(
                                div()
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(content(0.52))
                                            .child("Estimated daily cost"),
                                    )
                                    .child(
                                        div()
                                            .debug_selector(|| "usage-total-cost".into())
                                            .mt(px(2.))
                                            .text_size(px(28.))
                                            .line_height(px(34.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(content(1.))
                                            .child(format_usd(summary.totals.cost_usd)),
                                    )
                                    .when_some(unpriced_chip, |d, chip| d.child(chip)),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(10.5))
                                    .line_height(px(15.))
                                    .text_color(content(0.42))
                                    .text_right()
                                    .child(format!("{} avg / day", format_usd(average)))
                                    .child(
                                        div()
                                            .mt(px(2.))
                                            .text_color(content(0.32))
                                            .child(format!("{} turns", summary.totals.turns)),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("usage-dashboard-chart")
                            .debug_selector(|| "usage-dashboard-chart".into())
                            .role(Role::Group)
                            .aria_label(chart_description)
                            .mt(px(14.))
                            .h(px(108.))
                            .w_full()
                            .flex()
                            .items_end()
                            .gap(px(if summary.days.len() > 14 { 2. } else { 6. }))
                            .children(bars),
                    )
                    .child(axis),
            )
            .into_any_element()
    }

    fn totals(&self, summary: &UsageSummary) -> AnyElement {
        let totals = &summary.totals;
        let primary = vec![
            stat_card(
                "usage-total-tokens",
                "Tokens (no cache reads)",
                format_tokens(totals.tokens_without_cache_reads()),
                "Input, cache creation and output",
            ),
            stat_card(
                "usage-total-cache-hit",
                "Cache hit rate",
                format_percent(totals.cache_hit_rate()),
                "Cache reads ÷ total prompt input",
            ),
            stat_card(
                "usage-total-processed",
                "Tokens processed (with cache reads)",
                format_tokens(totals.tokens_with_cache_reads()),
                "Includes prompt-cache reads",
            ),
        ];
        let priced_turns = totals.turns.saturating_sub(totals.unpriced_turns);
        let secondary = vec![
            stat_card(
                "usage-total-cache-read",
                "Cache read",
                format_tokens(totals.tokens.cache_read),
                "Prompt tokens reused from cache",
            ),
            stat_card(
                "usage-total-cache-write",
                "Cache creation",
                format_tokens(totals.tokens.cache_creation),
                "Prompt tokens written to cache",
            ),
            stat_card(
                "usage-total-input",
                "Input (uncached)",
                format_tokens(totals.tokens.input),
                "Fresh prompt tokens",
            ),
            stat_card(
                "usage-total-output",
                "Output",
                format_tokens(totals.tokens.output),
                "Generated tokens, including reasoning",
            ),
            stat_card(
                "usage-total-user-messages",
                "User messages",
                totals.user_messages.to_string(),
                "Prompts sent in captured turns",
            ),
            stat_card(
                "usage-total-assistant-messages",
                "Assistant messages",
                totals.assistant_messages.to_string(),
                "Replies in captured turns",
            ),
            stat_card(
                "usage-total-priced-turns",
                "Priced turns",
                format!("{priced_turns} / {}", totals.turns),
                "Turns with a documented list price",
            ),
            stat_card(
                "usage-total-unpriced-turns",
                "Unpriced turns",
                totals.unpriced_turns.to_string(),
                "Tokens counted; cost excludes them",
            ),
        ];
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .children(crate::primitives::grid_rows(primary, 3, px(10.))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .children(crate::primitives::grid_rows(secondary, 3, px(10.))),
            )
            .into_any_element()
    }

    fn breakdown(&self, summary: &UsageSummary, cx: &mut Context<Self>) -> AnyElement {
        let tabs: Vec<AnyElement> = Breakdown::ALL
            .into_iter()
            .map(|tab| {
                let selected = self.tab == tab;
                let id = SharedString::from(format!("usage-dashboard-tab-{}", tab.id()));
                div()
                    .id(id)
                    .debug_selector(move || format!("usage-dashboard-tab-{}", tab.id()))
                    .role(Role::Button)
                    .aria_label(format!("Breakdown by {}", tab.label().to_lowercase()))
                    .aria_selected(selected)
                    .focusable()
                    .tab_index(0)
                    .focus_visible(crate::primitives::focus_ring)
                    .h(px(26.))
                    .px(px(10.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_size(px(11.5))
                    .line_height(px(16.))
                    .font_weight(if selected {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(content(if selected { 1. } else { 0.55 }))
                    .when(selected, |d| {
                        d.bg(content(0.12)).border_1().border_color(content(0.08))
                    })
                    .when(!selected, |d| {
                        d.hover(|s| s.bg(content(0.06)).text_color(content(0.85)))
                    })
                    .child(tab.label())
                    .on_click(cx.listener(move |this, _, _, cx| this.set_tab(tab, cx)))
                    .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            this.set_tab(tab, cx);
                        }
                    }))
                    .into_any_element()
            })
            .collect();
        let rows = self.sorted_rows(summary);
        let table = if rows.is_empty() {
            div()
                .py(px(36.))
                .flex()
                .justify_center()
                .text_size(px(12.))
                .text_color(content(0.48))
                .child("No token data yet for this range.")
        } else {
            div().flex().flex_col().children(
                rows.iter()
                    .enumerate()
                    .map(|(index, row)| self.breakdown_row(row, index, summary)),
            )
        };
        div()
            .rounded(px(14.))
            .bg(content(0.035))
            .border_1()
            .border_color(content(0.07))
            .px(px(14.))
            .py(px(14.))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .child("Breakdown"),
                    )
                    .child(
                        div()
                            .h(px(30.))
                            .rounded(px(10.))
                            .bg(content(0.035))
                            .border_1()
                            .border_color(content(0.07))
                            .p(px(2.))
                            .flex()
                            .items_center()
                            .gap(px(1.))
                            .children(tabs),
                    ),
            )
            .child(self.table_header(cx))
            .child(div().h(px(1.)).bg(content(0.06)))
            .child(table)
            .into_any_element()
    }

    fn table_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let label = match self.tab {
            Breakdown::Model => "Model",
            Breakdown::Agent => "Agent",
            Breakdown::Day => "Day",
            Breakdown::Harness => "Harness",
        };
        div()
            .mt(px(12.))
            .h(px(30.))
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(10.5))
            .line_height(px(14.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(content(0.45))
            .child(self.sort_button(SortKey::Name, label, None, true, cx))
            .child(self.sort_button(SortKey::Cost, "Cost", Some(96.), false, cx))
            .child(self.sort_button(SortKey::Share, "Share", Some(116.), false, cx))
            .child(self.sort_button(SortKey::Tokens, "Tokens", Some(98.), false, cx))
            .child(self.sort_button(SortKey::CacheHit, "Cache hit rate", Some(92.), false, cx))
            .into_any_element()
    }

    fn sort_button(
        &self,
        key: SortKey,
        label: &'static str,
        width: Option<f32>,
        grow: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = self.sort.key == key;
        let chevron = if active {
            if self.sort.descending {
                Some("chevron-down")
            } else {
                Some("chevron-up")
            }
        } else {
            None
        };
        let selector = format!("usage-sort-{}", key.id());
        let label_text = label;
        div()
            .id(SharedString::from(format!("usage-sort-{}", key.id())))
            .debug_selector(move || selector.clone())
            .role(Role::Button)
            .aria_label(format!(
                "Sort by {label_text}{}",
                if active {
                    if self.sort.descending {
                        ", descending"
                    } else {
                        ", ascending"
                    }
                } else {
                    ""
                }
            ))
            .focusable()
            .tab_index(0)
            .focus_visible(crate::primitives::focus_ring)
            .when(grow, |d| d.flex_1().min_w_0())
            .when_some(width, |d, width| d.w(px(width)).flex_shrink_0())
            .h(px(26.))
            .px(px(4.))
            .rounded_md()
            .flex()
            .items_center()
            .when(!grow, |d| d.justify_end())
            .gap_1()
            .cursor_pointer()
            .text_color(content(if active { 0.78 } else { 0.45 }))
            .hover(|s| s.text_color(content(0.9)))
            .child(label)
            .when_some(chevron, |d, glyph| {
                d.child(icon(glyph, 11.).text_color(content(0.65)))
            })
            .on_click(cx.listener(move |this, _, _, cx| this.sort_by(key, cx)))
            .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    this.sort_by(key, cx);
                }
            }))
            .into_any_element()
    }

    fn breakdown_row(
        &self,
        row: &BreakdownRow,
        index: usize,
        summary: &UsageSummary,
    ) -> AnyElement {
        let name = match self.tab {
            Breakdown::Model => model_display_name(&row.key),
            Breakdown::Agent => row.key.clone(),
            Breakdown::Day => {
                if row.key == summary.to_day {
                    format!("Today · {}", long_day_label(&row.key))
                } else {
                    long_day_label(&row.key)
                }
            }
            Breakdown::Harness => display_harness(&row.key),
        };
        let all_unpriced = row.turns > 0 && row.unpriced_turns >= row.turns;
        let partially_unpriced = !all_unpriced && row.unpriced_turns > 0;
        let cost_text = if all_unpriced {
            "Unpriced".to_owned()
        } else {
            format_usd(row.cost_usd)
        };
        let cost_aria = if all_unpriced {
            format!("{name}: no known price for {} turns", row.turns)
        } else if partially_unpriced {
            format!(
                "{name}: {} estimated for priced turns; {} of {} turns unpriced",
                format_usd(row.cost_usd),
                row.unpriced_turns,
                row.turns
            )
        } else {
            format!("{name}: {} estimated", format_usd(row.cost_usd))
        };
        let share = row.share.clamp(0., 100.) as f32;
        let selector = format!("usage-breakdown-row-{index}");
        div()
            .id(SharedString::from(format!("usage-breakdown-row-{index}")))
            .debug_selector(move || selector.clone())
            .role(Role::Group)
            .aria_label(cost_aria)
            .h(px(38.))
            .flex()
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(content(0.04))
            .text_size(px(11.5))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(if all_unpriced { 0.62 } else { 0.86 }))
                            .child(name),
                    )
                    .when(all_unpriced, |d| {
                        d.child(
                            div()
                                .debug_selector(move || format!("usage-breakdown-unpriced-{index}"))
                                .flex_shrink_0()
                                .rounded(px(5.))
                                .border_1()
                                .border_color(content(0.10))
                                .bg(content(0.05))
                                .px(px(5.))
                                .py(px(1.))
                                .text_size(px(9.5))
                                .line_height(px(12.))
                                .text_color(content(0.5))
                                .child("No list price"),
                        )
                    })
                    .when(partially_unpriced, |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .rounded(px(5.))
                                .border_1()
                                .border_color(content(0.10))
                                .bg(content(0.05))
                                .px(px(5.))
                                .py(px(1.))
                                .text_size(px(9.5))
                                .line_height(px(12.))
                                .text_color(content(0.5))
                                .child(format!("{} unpriced", row.unpriced_turns)),
                        )
                    }),
            )
            .child(
                div()
                    .w(px(96.))
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .text_size(if all_unpriced { px(10.5) } else { px(11.5) })
                    .text_color(content(if all_unpriced { 0.42 } else { 0.82 }))
                    .child(cost_text),
            )
            .child(
                div()
                    .w(px(116.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(6.))
                    .child(
                        div()
                            .w(px(42.))
                            .h(px(4.))
                            .rounded_full()
                            .bg(content(0.08))
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(gpui::relative(share / 100.))
                                    .rounded_full()
                                    .bg(content(0.45)),
                            ),
                    )
                    .child(
                        div()
                            .w(px(46.))
                            .flex()
                            .justify_end()
                            .text_size(px(10.5))
                            .text_color(content(0.5))
                            .child(format_percent(row.share)),
                    ),
            )
            .child(
                div()
                    .w(px(98.))
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .child(format_tokens(row.tokens)),
            )
            .child(
                div()
                    .w(px(92.))
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .text_color(content(0.62))
                    .child(format_percent(row.cache_hit_rate)),
            )
            .into_any_element()
    }
}

fn sorted_rows_for(tab: Breakdown, sort: Sort, summary: &UsageSummary) -> Vec<BreakdownRow> {
    let mut rows = summary.breakdown(tab).to_vec();
    let descending = sort.descending;
    rows.sort_by(|a, b| {
        let order = match sort.key {
            SortKey::Name => a.key.to_lowercase().cmp(&b.key.to_lowercase()),
            SortKey::Cost => a.cost_usd.total_cmp(&b.cost_usd),
            SortKey::Share => a.share.total_cmp(&b.share),
            SortKey::Tokens => a.tokens.cmp(&b.tokens),
            SortKey::CacheHit => a.cache_hit_rate.total_cmp(&b.cache_hit_rate),
        };
        let order = if descending { order.reverse() } else { order };
        order.then_with(|| a.key.cmp(&b.key))
    });
    rows
}

fn subscription_provider_label(id: &str) -> &str {
    match id {
        "claude" => "Claude Code",
        "codex" => "Codex",
        "opencode-go" => "OpenCode Go",
        "devin" => "Devin",
        "pi" => "Pi",
        other => other,
    }
}

fn subscription_row(sub: &LocalSubscription, index: usize, now: i64) -> AnyElement {
    let selector = format!("usage-subscription-row-{index}");
    let (tint, dot) = match sub.state {
        SubscriptionState::SignedIn => (status_ok(), "Signed in"),
        SubscriptionState::Expired => (status_warn(), "Expired"),
        SubscriptionState::KeyPresent => (content(0.62), "Key present"),
        SubscriptionState::Missing => (content(0.35), "Not detected"),
    };
    let expiry = match (sub.state, sub.expires_at) {
        (SubscriptionState::SignedIn, Some(at)) if at > now => {
            Some(format!("expires in {}", human_duration(at - now)))
        }
        (SubscriptionState::Expired, Some(_)) => Some("token expired · renews on next run".into()),
        _ => None,
    };
    let aria = format!(
        "{}: {} · {} · from {}{}",
        sub.provider_label,
        sub.plan,
        dot,
        sub.source,
        expiry
            .as_ref()
            .map(|value| format!(" · {value}"))
            .unwrap_or_default()
    );
    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector.clone())
        .role(Role::Group)
        .aria_label(aria)
        .py(px(8.))
        .border_t_1()
        .border_color(content(0.05))
        .flex()
        .items_center()
        .gap(px(10.))
        .child(
            div()
                .size(px(30.))
                .flex_shrink_0()
                .rounded(px(9.))
                .bg(content(0.05))
                .border_1()
                .border_color(content(0.07))
                .flex()
                .items_center()
                .justify_center()
                .child(provider_icon(
                    if sub.provider == "opencode-go" {
                        "opencode"
                    } else {
                        sub.provider.as_str()
                    },
                    15.,
                )),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(1.))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(7.))
                        .min_w_0()
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(content(0.9))
                                .child(sub.plan.clone()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(10.5))
                                .line_height(px(15.))
                                .text_color(content(0.46))
                                .child(format!("{} · {}", sub.provider_label, sub.source)),
                        ),
                )
                .when_some(expiry, |d, text| {
                    d.child(
                        div()
                            .text_size(px(10.))
                            .line_height(px(14.))
                            .text_color(content(0.38))
                            .child(text),
                    )
                }),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(5.))
                .rounded_full()
                .border_1()
                .border_color(tint.opacity(0.28))
                .bg(tint.opacity(0.08))
                .px(px(8.))
                .py(px(2.))
                .child(div().size(px(5.)).rounded_full().bg(tint))
                .child(
                    div()
                        .text_size(px(10.))
                        .line_height(px(14.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(content(0.78))
                        .child(dot),
                ),
        )
        .into_any_element()
}

fn stat_card(
    selector: &'static str,
    label: &'static str,
    value: String,
    hint: &'static str,
) -> AnyElement {
    div()
        .debug_selector(move || selector.to_owned())
        .rounded(px(12.))
        .bg(content(0.035))
        .border_1()
        .border_color(content(0.06))
        .px(px(12.))
        .py(px(10.))
        .flex()
        .flex_col()
        .min_w_0()
        .child(
            div()
                .text_size(px(10.5))
                .line_height(px(14.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(content(0.5))
                .child(label),
        )
        .child(
            div()
                .mt(px(3.))
                .text_size(px(19.))
                .line_height(px(24.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(content(0.95))
                .child(value),
        )
        .child(
            div()
                .mt(px(2.))
                .text_size(px(10.))
                .line_height(px(14.))
                .text_color(content(0.38))
                .child(hint),
        )
        .into_any_element()
}

fn missing_note_strip(note: String) -> AnyElement {
    div()
        .id("usage-missing-note")
        .debug_selector(|| "usage-missing-note".into())
        .role(Role::Status)
        .rounded(px(10.))
        .bg(content(0.035))
        .border_1()
        .border_color(status_warn().opacity(0.28))
        .px(px(12.))
        .py(px(9.))
        .flex()
        .items_start()
        .gap(px(8.))
        .child(icon("alert-circle", 14.).text_color(status_warn()))
        .child(
            div()
                .text_size(px(11.))
                .line_height(px(17.))
                .text_color(content(0.72))
                .child(note),
        )
        .into_any_element()
}

fn loading_state(range: UsageRange) -> AnyElement {
    div()
        .id("usage-dashboard-loading")
        .debug_selector(|| "usage-dashboard-loading".into())
        .role(Role::Status)
        .aria_label("Loading usage")
        .py(px(52.))
        .flex()
        .flex_col()
        .items_center()
        .child(crate::pulse::looping(
            "usage-dashboard-spinner",
            std::time::Duration::from_secs(1),
            crate::pulse::Rate::Smooth,
            |delta| {
                icon("refresh-cw", 22.)
                    .text_color(content(0.55))
                    .with_transformation(gpui::Transformation::rotate(gpui::percentage(delta)))
            },
        ))
        .child(
            div()
                .mt_3()
                .text_size(px(12.5))
                .text_color(content(0.68))
                .child(format!("Loading {} usage…", range.label().to_lowercase())),
        )
        .into_any_element()
}

fn error_state(error: &str, cx: &mut Context<UsageDashboard>) -> AnyElement {
    div()
        .id("usage-dashboard-error")
        .debug_selector(|| "usage-dashboard-error".into())
        .role(Role::Alert)
        .py(px(44.))
        .flex()
        .flex_col()
        .items_center()
        .text_center()
        .child(icon("alert-circle", 22.).text_color(status_fail()))
        .child(
            div()
                .mt_3()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .child("Couldn’t load usage"),
        )
        .child(
            div()
                .mt_1()
                .max_w(px(360.))
                .text_size(px(11.5))
                .line_height(px(17.))
                .text_color(content(0.55))
                .child(error.to_owned()),
        )
        .child(
            div()
                .id("usage-dashboard-retry")
                .debug_selector(|| "usage-dashboard-retry".into())
                .role(Role::Button)
                .aria_label("Try again")
                .focusable()
                .tab_index(0)
                .focus_visible(crate::primitives::focus_ring)
                .mt_4()
                .h(px(30.))
                .px(px(14.))
                .rounded_lg()
                .bg(content(1.))
                .text_color(crate::theme::background_base())
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|s| s.bg(content(0.85)))
                .child("Try again")
                .on_click(cx.listener(|this, _, _, cx| this.reload(cx)))
                .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        cx.stop_propagation();
                        this.reload(cx);
                    }
                })),
        )
        .into_any_element()
}

impl Render for UsageDashboard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().into_any_element();
        }
        if self.activation.is_none() {
            self.activation = Some(cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.poll_live(cx);
                }
                cx.notify();
            }));
        }
        if self.focus_pending {
            self.focus_pending = false;
            let weak = cx.weak_entity();
            window.defer(cx, move |window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if !this.open {
                        return;
                    }
                    if let Some(previous) = window.focused(cx).filter(|focus| *focus != this.focus)
                    {
                        this.previous_focus = Some(previous);
                    }
                    window.focus(&this.focus, cx);
                    cx.notify();
                });
            });
        }
        let card = div()
            .id("usage-dashboard-card")
            .role(Role::Dialog)
            .aria_label("Usage dashboard")
            .track_focus(&self.focus)
            .relative()
            .w(px(960.))
            .max_w(gpui::relative(0.94))
            .max_h(gpui::relative(0.92))
            .rounded(px(modal::RADIUS))
            .border_1()
            .border_color(content(modal::BORDER))
            .shadow(vec![
                gpui::BoxShadow::new(px(0.), px(24.), black(0.34))
                    .blur_radius(px(56.))
                    .spread_radius(px(-14.)),
            ])
            .child(modal::surface(modal::RADIUS - 1.))
            .text_color(content(1.))
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    this.close(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(self.header(cx))
            .child(
                div()
                    .id("usage-dashboard-scroll")
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .px(px(24.))
                    .pb(px(24.))
                    .child(self.content(cx)),
            );
        div()
            .debug_selector(|| "usage-dashboard-modal".into())
            .absolute()
            .inset_0()
            .occlude()
            .child(modal::scrim("usage-dashboard-scrim"))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.close(window, cx);
                }),
            )
            .child(card)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::Database;
    use native_code_core::{
        store::Store,
        usage_ledger::{PricingTable, Tokens, UsageRange, UsageRecord},
    };
    use std::sync::{Arc, Mutex};

    fn seeded_store() -> (Database, String) {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let pricing = PricingTable::builtin();
        let today = chrono::Local::now().date_naive();
        let day = today.format("%Y-%m-%d").to_string();
        let yesterday = (today - chrono::Duration::days(1))
            .format("%Y-%m-%d")
            .to_string();
        let mut first = UsageRecord {
            session_id: 1,
            turn_key: "turn:1".into(),
            at_ms: 0,
            day: day.clone(),
            project: "/repo".into(),
            agent: "Memoria".into(),
            agent_id: "bot-memoria".into(),
            model: "claude-opus-5-5".into(),
            harness: "claude".into(),
            tokens: Tokens {
                input: 1_000_000,
                output: 200_000,
                cache_read: 2_000_000,
                cache_creation: 100_000,
            },
            user_messages: 1,
            assistant_messages: 2,
            has_token_data: true,
            cost_usd: None,
        };
        first.estimate_cost(&pricing);
        store.record_usage(&first).unwrap();
        let mut second = UsageRecord {
            session_id: 2,
            turn_key: "turn:1".into(),
            at_ms: 0,
            day: yesterday,
            project: "/repo".into(),
            agent: "Developer".into(),
            agent_id: "bot-developer".into(),
            model: "gpt-5.4".into(),
            harness: "codex".into(),
            tokens: Tokens {
                input: 500_000,
                output: 100_000,
                cache_read: 0,
                cache_creation: 0,
            },
            user_messages: 1,
            assistant_messages: 1,
            has_token_data: true,
            cost_usd: None,
        };
        second.estimate_cost(&pricing);
        store.record_usage(&second).unwrap();
        let missing = UsageRecord {
            session_id: 3,
            turn_key: "turn:1".into(),
            at_ms: 0,
            day: day.clone(),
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
        let store: Database = Arc::new(Mutex::new(store));
        (store, day)
    }

    #[gpui::test]
    fn dashboard_renders_totals_chart_breakdown_and_missing_note(cx: &mut gpui::TestAppContext) {
        let (store, day) = seeded_store();
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| UsageDashboard::new(store.clone(), cx))
            })
            .unwrap()
        });
        window
            .update(cx, |dashboard, _, cx| {
                dashboard.open(cx);
            })
            .unwrap();
        cx.run_until_parked();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("usage-dashboard-modal").is_some());
        assert!(visual.debug_bounds("usage-total-cost").is_some());
        assert!(visual.debug_bounds("usage-dashboard-chart").is_some());
        assert!(visual.debug_bounds("usage-total-tokens").is_some());
        assert!(visual.debug_bounds("usage-total-cache-hit").is_some());
        assert!(visual.debug_bounds("usage-total-processed").is_some());
        assert!(visual.debug_bounds("usage-total-cache-read").is_some());
        assert!(visual.debug_bounds("usage-total-cache-write").is_some());
        assert!(visual.debug_bounds("usage-total-input").is_some());
        assert!(visual.debug_bounds("usage-total-output").is_some());
        assert!(visual.debug_bounds("usage-total-user-messages").is_some());
        assert!(
            visual
                .debug_bounds("usage-total-assistant-messages")
                .is_some()
        );
        // The totals lay out in three equal flex columns, with the second
        // group on its own row.
        let first = visual.debug_bounds("usage-total-tokens").unwrap();
        let second = visual.debug_bounds("usage-total-cache-hit").unwrap();
        let third = visual.debug_bounds("usage-total-processed").unwrap();
        assert_eq!(first.top(), second.top());
        assert_eq!(second.top(), third.top());
        assert!(second.left() > first.left());
        assert!(third.left() > second.left());
        assert!(
            (first.size.width - second.size.width).abs() <= px(1.),
            "first {} second {} third {}",
            first.size.width,
            second.size.width,
            third.size.width
        );
        assert!(
            (second.size.width - third.size.width).abs() <= px(1.),
            "first {} second {} third {}",
            first.size.width,
            second.size.width,
            third.size.width
        );
        let cache_read = visual.debug_bounds("usage-total-cache-read").unwrap();
        assert!(cache_read.top() > first.top());
        assert_eq!(cache_read.left(), first.left());
        assert!(
            (cache_read.size.width - first.size.width).abs() <= px(1.),
            "first {} cache_read {}",
            first.size.width,
            cache_read.size.width
        );
        assert!(visual.debug_bounds("usage-sort-cost").is_some());
        assert!(visual.debug_bounds("usage-breakdown-row-0").is_some());
        assert!(visual.debug_bounds("usage-missing-note").is_some());
        // Multi-day range keeps today's ledger and exposes every range button.
        let today = visual.debug_bounds("usage-dashboard-range-today").unwrap();
        visual.simulate_click(today.center(), Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("usage-dashboard-range-7d").is_some());
        assert!(visual.debug_bounds("usage-dashboard-range-30d").is_some());
        // Sorting by name and switching tabs stays responsive.
        let agent_tab = visual.debug_bounds("usage-dashboard-tab-agent").unwrap();
        visual.simulate_click(agent_tab.center(), Default::default());
        visual.run_until_parked();
        let name_header = visual.debug_bounds("usage-sort-name").unwrap();
        visual.simulate_click(name_header.center(), Default::default());
        visual.run_until_parked();
        window
            .update(visual, |dashboard, _, _| {
                assert_eq!(dashboard.tab, Breakdown::Agent);
                assert_eq!(dashboard.sort.key, SortKey::Name);
                assert!(!dashboard.sort.descending);
                let summary = dashboard.summary.as_ref().unwrap();
                assert_eq!(summary.to_day, day);
                assert_eq!(summary.by_agent[0].key, "Memoria");
                assert_eq!(summary.by_model[0].key, "claude-opus-5-5");
            })
            .unwrap();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("usage-dashboard-modal").is_some());
    }

    #[gpui::test]
    fn dashboard_renders_empty_state_for_no_ledger_rows(cx: &mut gpui::TestAppContext) {
        let store: Database = Arc::new(Mutex::new(
            Store::open(std::path::Path::new(":memory:")).unwrap(),
        ));
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| UsageDashboard::new(store, cx))
            })
            .unwrap()
        });
        window
            .update(cx, |dashboard, _, cx| dashboard.open(cx))
            .unwrap();
        cx.run_until_parked();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("usage-dashboard-empty").is_some());
        assert!(visual.debug_bounds("usage-dashboard-chart").is_none());
        assert!(visual.debug_bounds("usage-subscriptions").is_some());
        window
            .update(visual, |dashboard, _, _| {
                assert!(
                    dashboard.activation.is_some(),
                    "open dashboard observes window activation"
                );
            })
            .unwrap();
        window
            .update(visual, |dashboard, window, cx| {
                assert_eq!(dashboard.range, UsageRange::Today);
                dashboard.close(window, cx);
                assert!(
                    dashboard.activation.is_none(),
                    "closing drops the activation subscription"
                );
            })
            .unwrap();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("usage-dashboard-modal").is_none());
    }

    fn subscription_fixture() -> SubscriptionReport {
        SubscriptionReport {
            subscriptions: vec![
                LocalSubscription {
                    provider: "claude".into(),
                    provider_label: "Claude Code".into(),
                    plan: "Claude Pro".into(),
                    state: SubscriptionState::SignedIn,
                    source: ".credentials.json".into(),
                    expires_at: None,
                },
                LocalSubscription {
                    provider: "opencode-go".into(),
                    provider_label: "OpenCode".into(),
                    plan: "OpenCode Go".into(),
                    state: SubscriptionState::KeyPresent,
                    source: "OpenCode auth file".into(),
                    expires_at: None,
                },
                LocalSubscription {
                    provider: "codex".into(),
                    provider_label: "Codex".into(),
                    plan: "ChatGPT Plus".into(),
                    state: SubscriptionState::Expired,
                    source: "auth.json".into(),
                    expires_at: Some(1),
                },
            ],
            missing: vec!["devin", "pi"],
        }
    }

    #[gpui::test]
    fn dashboard_shows_subscriptions_and_marks_unpriced_rows(cx: &mut gpui::TestAppContext) {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let pricing = PricingTable::builtin();
        let day = chrono::Local::now()
            .date_naive()
            .format("%Y-%m-%d")
            .to_string();
        let mut priced = UsageRecord {
            session_id: 1,
            turn_key: "priced".into(),
            at_ms: 0,
            day: day.clone(),
            project: "/repo".into(),
            agent: "Main".into(),
            agent_id: String::new(),
            model: "claude-opus-5-6".into(),
            harness: "claude".into(),
            tokens: Tokens {
                input: 1_000_000,
                output: 100_000,
                cache_read: 0,
                cache_creation: 0,
            },
            user_messages: 1,
            assistant_messages: 1,
            has_token_data: true,
            cost_usd: None,
        };
        priced.estimate_cost(&pricing);
        assert!(priced.cost_usd.is_some(), "new Claude Opus 5.6 is priced");
        store.record_usage(&priced).unwrap();
        let mut local = priced.clone();
        local.session_id = 2;
        local.turn_key = "local".into();
        local.model = "qwen4-35b-a3b-gsq-rco-iq3_xxs".into();
        local.harness = "omp".into();
        local.estimate_cost(&pricing);
        assert_eq!(local.cost_usd, None, "local model stays unpriced");
        store.record_usage(&local).unwrap();
        let store: Database = Arc::new(Mutex::new(store));
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    let mut dashboard = UsageDashboard::new(store.clone(), cx);
                    dashboard.test_subscriptions = Some(subscription_fixture());
                    dashboard
                })
            })
            .unwrap()
        });
        window
            .update(cx, |dashboard, _, cx| dashboard.open(cx))
            .unwrap();
        cx.run_until_parked();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        visual.refresh().unwrap();
        for selector in [
            "usage-subscriptions",
            "usage-subscriptions-local-note",
            "usage-subscription-row-0",
            "usage-subscription-row-1",
            "usage-subscription-row-2",
            "usage-total-priced-turns",
            "usage-total-unpriced-turns",
            "usage-overview-unpriced",
            "usage-unpriced-note",
            "usage-breakdown-unpriced-1",
        ] {
            assert!(
                visual.debug_bounds(selector).is_some(),
                "{selector} should render"
            );
        }
        // The priced model is first (cost desc) and the unpriced local model
        // second; the subscription card sits above the unpriced note/table.
        let subs = visual.debug_bounds("usage-subscriptions").unwrap();
        let note = visual.debug_bounds("usage-unpriced-note").unwrap();
        assert!(subs.bottom() <= note.top());
        window
            .update(visual, |dashboard, _, _| {
                let report = dashboard.subscriptions.as_ref().unwrap();
                assert_eq!(report.subscriptions[0].plan, "Claude Pro");
                assert_eq!(report.subscriptions[1].state, SubscriptionState::KeyPresent);
                let summary = dashboard.summary.as_ref().unwrap();
                assert_eq!(summary.totals.turns, 2);
                assert_eq!(summary.totals.unpriced_turns, 1);
                assert!(summary.totals.cost_usd > 0.);
            })
            .unwrap();
    }

    #[gpui::test]
    fn dashboard_refreshes_live_when_a_new_turn_is_recorded(cx: &mut gpui::TestAppContext) {
        let (store, day) = seeded_store();
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    let mut dashboard = UsageDashboard::new(store.clone(), cx);
                    dashboard.test_subscriptions = Some(SubscriptionReport::default());
                    dashboard
                })
            })
            .unwrap()
        });
        window
            .update(cx, |dashboard, _, cx| dashboard.open(cx))
            .unwrap();
        cx.run_until_parked();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        window
            .update(visual, |dashboard, _, _| {
                assert_eq!(dashboard.summary.as_ref().unwrap().totals.turns, 1);
            })
            .unwrap();
        let pricing = PricingTable::builtin();
        let mut extra = UsageRecord {
            session_id: 99,
            turn_key: "live".into(),
            at_ms: 0,
            day,
            project: "/repo".into(),
            agent: "Main".into(),
            agent_id: String::new(),
            model: "claude-sonnet-5-6".into(),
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
        extra.estimate_cost(&pricing);
        locked(&store).unwrap().record_usage(&extra).unwrap();
        crate::runtime::note_usage_recorded();
        // Advance the open dashboard's live clock; no manual poll/reload.
        visual
            .executor()
            .advance_clock(std::time::Duration::from_millis(1_600));
        visual.run_until_parked();
        visual.run_until_parked();
        visual.refresh().unwrap();
        window
            .update(visual, |dashboard, _, _| {
                let summary = dashboard.summary.as_ref().unwrap();
                assert_eq!(summary.totals.turns, 2);
                assert!(summary.totals.cost_usd >= 2.0);
                assert!(dashboard.loading == false);
            })
            .unwrap();
    }

    #[test]
    fn breakdown_sorting_orders_numeric_columns_and_names() {
        let (store, day) = seeded_store();
        let now = native_code_core::time::now_ms().min(i64::MAX as u64) as i64;
        let (from, to) = UsageRange::SevenDays.bounds(now);
        let summary = locked(&store)
            .unwrap()
            .usage_summary_between(UsageRange::SevenDays, &from, &to)
            .unwrap();
        assert_eq!(to, day);
        let cost_desc = Sort {
            key: SortKey::Cost,
            descending: true,
        };
        let rows = sorted_rows_for(Breakdown::Model, cost_desc, &summary);
        assert_eq!(rows[0].key, "claude-opus-5-5");
        let rows = sorted_rows_for(
            Breakdown::Model,
            Sort {
                key: SortKey::Tokens,
                descending: false,
            },
            &summary,
        );
        assert!(rows[0].tokens <= rows[rows.len() - 1].tokens);
        let rows = sorted_rows_for(
            Breakdown::Agent,
            Sort {
                key: SortKey::Name,
                descending: false,
            },
            &summary,
        );
        assert_eq!(rows[0].key, "Developer");
        assert_eq!(rows[1].key, "Memoria");
    }
}
