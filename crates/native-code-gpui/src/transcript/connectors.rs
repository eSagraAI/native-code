//! Work in a connected app: the app's logo, its name and what is happening
//! there in plain words. Tool names and payloads never show; opening the row
//! lists each action with a short, redacted summary of what went in and out.
use super::activity_row::{ActivityRow, Seat, pair, state_mark, value};
use super::phases::{ConnectorRun, RunStep};
use super::*;
use crate::status::State;
use native_code_core::tool::ConnectorPresentation;

pub(super) fn state(state: &ToolState) -> State {
    match state {
        ToolState::Running => State::Running,
        ToolState::Completed => State::Completed,
        ToolState::Failed => State::Failed,
        ToolState::Cancelled => State::Cancelled,
    }
}

/// The reason a call failed, without the field names an API wraps it in.
fn reason(shown: &ConnectorPresentation) -> Option<String> {
    let text = shown
        .output_summary
        .split(" · ")
        .find_map(|part| {
            ["error: ", "message: ", "detail: "]
                .iter()
                .find_map(|key| part.strip_prefix(key))
        })
        .unwrap_or(&shown.output_summary)
        .trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// One fact per line. An answer that is only a message needs no field name.
fn facts_of(summary: &str) -> String {
    summary
        .split(" · ")
        .map(|part| {
            ["error: ", "message: "]
                .iter()
                .find_map(|key| part.strip_prefix(key))
                .unwrap_or(part)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Everything the detail summarizes, with the action's real name, to paste
/// into a bug report.
fn copy_text(run: &ConnectorRun) -> String {
    run.calls()
        .map(|(_, shown)| {
            [
                shown.slug.as_str(),
                &shown.arguments_summary,
                &shown.output_summary,
            ]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

impl TranscriptView {
    pub(super) fn connector_row(
        &mut self,
        run: &Arc<ConnectorRun>,
        seat: Seat,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let start = run.start;
        let app = run.app();
        let status = state(&run.state());
        let actions = run.calls().count();
        let failures = run
            .calls()
            .filter(|(call, _)| call.state == ToolState::Failed)
            .count();
        // Read every clock, so a call this view saw start keeps its duration.
        let mut elapsed: Option<std::time::Duration> = None;
        for (call, _) in run.calls() {
            if let Some(took) = self.tool_elapsed(call) {
                elapsed = Some(elapsed.unwrap_or_default() + took);
            }
        }
        let mut facts = Vec::new();
        if let Some(account) = &app.account {
            facts.push(account.clone());
        }
        // An earlier failure the agent got past is worth a word, not an alarm.
        if failures > 0 && status != State::Failed {
            facts.push(format!("{failures} failed"));
        }
        if actions > 1 {
            facts.push(format!("{actions} actions"));
        }
        if let Some(took) = elapsed.filter(|took| took.as_millis() >= 100) {
            facts.push(crate::status::duration(took.as_millis() as u64));
        }
        let note = (status == State::Failed)
            .then(|| run.calls().next_back().and_then(|(_, shown)| reason(shown)))
            .flatten();
        let row = ActivityRow {
            kind: "connector",
            start,
            seat,
            state: status,
            mark: Some(crate::brand_marks::mark(&app.app_id, &app.monogram, 18.)),
            subject: Some(app.app_name.clone().into()),
            phrase: run.phrase(),
            note,
            facts,
            detail: Some((format!("connector:{start}"), start)),
        };
        let run = run.clone();
        self.activity_row(row, move |this, cx| this.connector_detail(&run, cx), cx)
    }

    fn connector_detail(&mut self, run: &ConnectorRun, cx: &mut Context<Self>) -> gpui::Div {
        let start = run.start;
        let several = run.steps.len() > 1;
        let moving = !cx.reduce_motion();
        let mut body = div();
        for (index, step) in run.steps.iter().enumerate() {
            body = match step {
                RunStep::Thought { text, .. } => body.child(pair(
                    format!("connector-thought-{start}-{index}"),
                    "Thinking",
                    value(text.trim().to_owned(), content(0.6)),
                )),
                RunStep::Call { call, shown, at } => {
                    let status = state(&call.state);
                    let failed = status == State::Failed;
                    let mut fields = div().min_w_0().flex_1().flex().flex_col().gap(px(3.));
                    if several {
                        fields = fields.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.))
                                .line_height(px(18.))
                                .text_color(content(0.82))
                                .child(shown.title.clone()),
                        );
                    }
                    if !shown.arguments_summary.is_empty() {
                        fields = fields.child(pair(
                            format!("connector-request-{start}-{index}"),
                            "Request",
                            value(facts_of(&shown.arguments_summary), content(0.72)),
                        ));
                    }
                    let result = match (shown.output_summary.trim(), &status) {
                        ("", State::Running) => "Waiting for a reply".to_owned(),
                        ("", State::Failed) => "The app gave no reason".to_owned(),
                        ("", _) => "Nothing to show".to_owned(),
                        (text, _) => facts_of(text),
                    };
                    fields = fields.child(pair(
                        format!("connector-result-{start}-{index}"),
                        if failed { "Error" } else { "Result" },
                        value(
                            result,
                            if failed {
                                State::Failed.tone()
                            } else {
                                content(0.72)
                            },
                        ),
                    ));
                    body.child(
                        div()
                            .min_w_0()
                            .flex()
                            .items_start()
                            .gap(px(8.))
                            .when(several, |d| {
                                d.child(div().pt(px(3.)).child(state_mark(
                                    ("connector-step", *at),
                                    status,
                                    moving,
                                    12.,
                                )))
                            })
                            .child(fields),
                    )
                }
            };
        }
        body.child(div().flex().child(self.copy_button(
            "connector",
            start,
            "Copy details",
            copy_text(run),
            cx,
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(output: &str) -> ConnectorPresentation {
        let mut call = ToolCall::new("c", "connectors_execute");
        call.input = r#"{"tool_slug":"SLACK_SEND_MESSAGE","arguments":{"text":"Hi"}}"#.into();
        call.output = output.into();
        call.state = ToolState::Failed;
        call.connector().unwrap()
    }

    #[test]
    fn a_failure_says_why_without_the_wrapping_of_an_api() {
        assert_eq!(
            reason(&shown(r#"{"ok":false,"error":"channel_not_found"}"#)).as_deref(),
            Some("channel_not_found")
        );
        assert_eq!(
            facts_of("message: 2 mails · next: tok"),
            "2 mails\nnext: tok"
        );
        assert_eq!(
            reason(&shown("Not allowed to post here")).as_deref(),
            Some("Not allowed to post here")
        );
        assert_eq!(reason(&shown("")), None);
    }
}
