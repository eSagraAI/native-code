//! Premium connector tool card: brand mark, human action, state, duration and
//! a bounded, collapsible detail (slug, summarized arguments and output).
use super::super::{TranscriptView, tasks};
use super::brands;
use crate::activity;
use crate::theme::*;
use gpui::{AnyElement, Context, Role, Transformation, div, percentage, prelude::*, px};
use native_code_core::tool::{ConnectorPresentation, ToolCall, ToolState};
use std::time::Duration;

fn format_elapsed(duration: Duration) -> String {
    let ms = duration.as_millis();
    if ms < 1000 {
        return format!("{}ms", ms.max(1));
    }
    let secs = duration.as_secs_f32();
    if secs < 60. {
        if secs < 10. {
            format!("{secs:.1}s")
        } else {
            format!("{:.0}s", secs)
        }
    } else {
        let whole = duration.as_secs();
        format!("{}m {}s", whole / 60, whole % 60)
    }
}

fn state_word(state: &ToolState) -> &'static str {
    match state {
        ToolState::Running => "running",
        ToolState::Completed => "completed",
        ToolState::Failed => "failed",
        ToolState::Cancelled => "cancelled",
    }
}

impl TranscriptView {
    pub(super) fn connector_card(
        &mut self,
        tool: &ToolCall,
        connector: &ConnectorPresentation,
        start: usize,
        width: Option<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = tool.state.clone();
        let running = state == ToolState::Running;
        let failed = state == ToolState::Failed;
        let cancelled = state == ToolState::Cancelled;
        let neutral = brands::is_neutral(&connector.app_id);
        let monogram = brands::monogram_for(&connector.app_id, &connector.monogram);
        let elapsed = self.tool_elapsed(tool);
        let detail_key = format!("connector-detail:{start}:{}", tool.id);
        let detail_open = self.agent_panels.part_open(&detail_key, false);
        let rotation = self.agent_panels.progress(&detail_key, detail_open).2;
        let toggle_key = detail_key.clone();
        let reduced = cx.reduce_motion();
        let title = if running {
            format!("{}…", connector.title)
        } else {
            connector.title.clone()
        };
        let title_ink = if failed {
            status_fail()
        } else if cancelled {
            content(0.5)
        } else {
            content(0.72)
        };
        let status = match state {
            ToolState::Running if !reduced => div()
                .size(px(14.))
                .flex()
                .items_center()
                .justify_center()
                .child(crate::session_mark::spinner(
                    gpui::SharedString::from(format!("connector-spinner-{start}")),
                    crate::pulse::Rate::Half,
                ))
                .into_any_element(),
            ToolState::Running => icon("circle-dashed", 14.)
                .text_color(content(0.45))
                .into_any_element(),
            ToolState::Completed => icon("check", 14.)
                .text_color(status_ok())
                .into_any_element(),
            ToolState::Failed => icon("alert-circle", 14.)
                .text_color(status_fail())
                .into_any_element(),
            ToolState::Cancelled => icon("minus", 14.)
                .text_color(content(0.45))
                .into_any_element(),
        };
        let status_selector = state_word(&state);
        let status_badge = div()
            .debug_selector(move || format!("connector-state-{start}-{status_selector}"))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .child(status);

        let title_body: AnyElement = if running && !reduced {
            activity::shimmer(title, self.started_at.elapsed().as_secs_f32())
        } else {
            div().child(title).into_any_element()
        };

        let detail_toggle = div()
            .id(("connector-detail-toggle", start))
            .debug_selector(move || format!("connector-detail-toggle-{start}"))
            .role(Role::Button)
            .aria_label(if detail_open {
                "Hide connector details"
            } else {
                "Show connector details"
            })
            .aria_expanded(detail_open)
            .flex_shrink_0()
            .p(px(4.))
            .rounded(px(5.))
            .cursor_pointer()
            .hover(|style| style.bg(content(0.08)))
            .child(
                icon("chevron-right", 13.)
                    .text_color(content(0.45))
                    .with_transformation(Transformation::rotate(percentage(rotation * 0.25))),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_agent_part(toggle_key.clone(), !detail_open, start, cx);
            }));

        let header = div()
            .flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(px(8.))
            .child(brands::tile(
                &connector.app_id,
                &monogram,
                connector.accent,
                22.,
                neutral,
            ))
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .flex_1()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(12.5))
                            .line_height(px(18.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(if failed { content(0.55) } else { content(0.9) })
                            .child(connector.app_name.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(12.))
                            .text_color(content(0.28))
                            .child("·"),
                    )
                    .child(
                        div()
                            .debug_selector(move || format!("connector-title-{start}"))
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_size(px(12.5))
                            .line_height(px(18.))
                            .text_color(title_ink)
                            .child(title_body),
                    )
                    .when_some(connector.account.clone(), |d, account| {
                        d.child(
                            div()
                                .debug_selector(move || format!("connector-account-{start}"))
                                .flex_shrink_0()
                                .rounded(px(4.))
                                .bg(content(0.06))
                                .px(px(5.))
                                .py(px(1.))
                                .text_size(px(10.5))
                                .line_height(px(14.))
                                .text_color(content(0.52))
                                .child(account),
                        )
                    }),
            )
            .child(status_badge)
            .when_some(elapsed, |d, elapsed| {
                d.child(
                    div()
                        .debug_selector(move || format!("connector-duration-{start}"))
                        .flex_shrink_0()
                        .text_size(px(11.))
                        .line_height(px(16.))
                        .text_color(content(0.4))
                        .font_features(crate::right_panel::tabular())
                        .child(format_elapsed(elapsed)),
                )
            })
            .child(detail_toggle);

        let mut card = div()
            .id(("connector-card", start))
            .debug_selector(move || format!("connector-card-{start}"))
            .role(Role::Group)
            .aria_label(format!("{} {}", connector.app_name, connector.title))
            .w_full()
            .min_w_0()
            .rounded(px(10.))
            .border_1()
            .border_color(if failed {
                status_fail().opacity(0.28)
            } else {
                content(0.08)
            })
            .bg(if failed {
                if is_light() {
                    status_fail().opacity(0.035)
                } else {
                    status_fail().opacity(0.07)
                }
            } else {
                content(0.035)
            })
            .child(div().px(px(10.)).py(px(7.)).child(header));

        if detail_open {
            let event_value = {
                let output = connector.output_summary.trim();
                if output.is_empty() {
                    if failed {
                        "Failed with no output".to_owned()
                    } else if running {
                        "Still running…".to_owned()
                    } else {
                        "No output".to_owned()
                    }
                } else {
                    output.to_owned()
                }
            };
            let arguments = if connector.arguments_summary.trim().is_empty() {
                "None".to_owned()
            } else {
                connector.arguments_summary.clone()
            };
            let line = |kind: &'static str, label: &'static str, value: String, error: bool| {
                div()
                    .debug_selector(move || format!("connector-{kind}-{start}"))
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .min_w_0()
                    .w_full()
                    .child(
                        div()
                            .w(px(62.))
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .text_color(content(0.4))
                            .child(label),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .font_family(crate::fonts::mono())
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .text_color(if error { status_fail() } else { content(0.68) })
                            .child(value),
                    )
            };
            let detail_body = div()
                .id(("connector-detail-scroll", start))
                .debug_selector(move || format!("connector-detail-{start}"))
                .w_full()
                .min_w_0()
                .max_h(px(190.))
                .overflow_y_scroll()
                .border_t_1()
                .border_color(content(0.06))
                .px(px(10.))
                .pb(px(9.))
                .pt(px(7.))
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(line("slug", "Tool", connector.slug.clone(), false))
                .child(line("arguments", "Arguments", arguments, false))
                .child(line(
                    "output",
                    if failed { "Error" } else { "Result" },
                    event_value,
                    failed,
                ));
            let detail_width = width.unwrap_or_else(|| tasks::panel_width(self, start));
            card = card.child(tasks::disclosure(
                self,
                &detail_key,
                detail_open,
                detail_width,
                detail_body.into_any_element(),
            ));
        }
        card.into_any_element()
    }
}

/// Kept next to the card so tests can assert the same bounded format.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elapsed_formats_seconds_and_minutes() {
        assert_eq!(format_elapsed(Duration::from_millis(40)), "40ms");
        assert_eq!(format_elapsed(Duration::from_millis(1200)), "1.2s");
        assert_eq!(format_elapsed(Duration::from_secs(12)), "12s");
        assert_eq!(format_elapsed(Duration::from_secs(125)), "2m 5s");
    }
}
