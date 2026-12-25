//! Shared monochrome budget progress and warning surfaces.
use crate::theme::*;
use gpui::{AnyElement, FontWeight, Role, SharedString, div, prelude::*, px, relative};
use native_code_core::usage_ledger::{BudgetStatus, format_percent, format_usd};

pub(crate) fn usage_share(status: &BudgetStatus) -> f32 {
    (status.percent_used / 100.).clamp(0., 1.) as f32
}

pub(crate) fn status_summary(status: &BudgetStatus) -> String {
    if status.paused {
        format!(
            "{} of {} · paused",
            format_usd(status.spent_usd),
            format_usd(status.amount_usd)
        )
    } else {
        format!(
            "{} of {} · {} left",
            format_usd(status.spent_usd),
            format_usd(status.amount_usd),
            format_usd(status.remaining_usd)
        )
    }
}

pub(crate) fn progress_bar(selector: &str, status: &BudgetStatus, height: f32) -> AnyElement {
    let selector = selector.to_owned();
    let element_id = SharedString::from(format!("budget-progress-{selector}"));
    let fill_selector = format!("{selector}-fill");
    let share = usage_share(status);
    let fill = if status.warning || status.paused {
        content(0.95)
    } else {
        content(0.62)
    };
    let aria = format!(
        "{}: {} used, {}",
        status.target.scope_label(status.period),
        format_percent(status.percent_used),
        status_summary(status)
    );
    div()
        .id(element_id)
        .debug_selector(move || selector.clone())
        .role(Role::Group)
        .aria_label(aria)
        .h(px(height))
        .w_full()
        .rounded_full()
        .bg(content(0.09))
        .overflow_hidden()
        .child(
            div()
                .debug_selector(move || fill_selector.clone())
                .h_full()
                .w(relative(share))
                .rounded_full()
                .bg(fill),
        )
        .into_any_element()
}

/// Banner for a crossed warning threshold or an exhausted/paused budget.
pub(crate) fn warning_banner(selector: &str, status: &BudgetStatus) -> AnyElement {
    let selector = selector.to_owned();
    let element_id = SharedString::from(format!("budget-banner-{selector}"));
    let paused = status.paused;
    let title = if paused {
        "Budget exceeded — new turns paused".to_owned()
    } else {
        "Budget warning".to_owned()
    };
    let detail = if paused {
        format!(
            "{} ({}). Raise the limit or resume it in Settings → Usage.",
            status.target.scope_label(status.period),
            status_summary(status)
        )
    } else {
        format!(
            "{} is {} used · {} left of {}.",
            status.target.scope_label(status.period),
            format_percent(status.percent_used),
            format_usd(status.remaining_usd),
            format_usd(status.amount_usd)
        )
    };
    let aria = format!("{title}. {detail}");
    div()
        .id(element_id)
        .debug_selector(move || selector.clone())
        .role(if paused { Role::Alert } else { Role::Status })
        .aria_label(aria)
        .rounded_lg()
        .border_1()
        .border_color(if paused { content(0.36) } else { content(0.2) })
        .bg(content(if paused { 0.08 } else { 0.045 }))
        .px(px(12.))
        .py(px(9.))
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(icon("circle-alert", 13.).text_color(content(0.85)))
                .child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(content(0.95))
                        .child(title),
                ),
        )
        .child(
            div()
                .text_size(px(11.))
                .line_height(px(16.))
                .text_color(content(0.62))
                .child(detail),
        )
        .into_any_element()
}
