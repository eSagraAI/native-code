//! LiveFoldTitle's "running in background": once the agent has answered with
//! commands or subagents still going, they sit on the composer's ledge above
//! the message queue until they finish or the agent picks the thread back up.
use super::*;
use crate::status::{self, State};
use gpui::App;
use native_code_core::provider::BackgroundTask;
use native_code_core::transcript::{NoticeKind, NoticeStatus};
use std::time::Duration;

const ROW_HEIGHT: f32 = 28.;
/// More rows than this scroll inside the card.
const VISIBLE_ROWS: f32 = 3.;

/// One row of the Workers popover: a live background task or a recent job or
/// supervised-process notice from the current chat. Fields come only from
/// reliable sources (`background.tasks` and transcript notices); missing
/// durations/exit codes stay empty instead of being guessed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WorkerEntry {
    pub id: String,
    pub title: String,
    pub command: Option<String>,
    pub state: State,
    /// Exit code or elapsed clock when the source has one.
    pub meta: String,
    /// Transcript source offset for opening a notice's detail.
    pub source: Option<usize>,
}

#[derive(Default)]
pub(super) struct BackgroundTasks {
    pub tasks: Vec<BackgroundTask>,
    pub collapsed: bool,
    pub motion: composer_shelf::Motion,
}

impl Conversation {
    pub(super) fn set_background(&mut self, tasks: Vec<BackgroundTask>, cx: &mut Context<Self>) {
        let animate = !cx.reduce_motion();
        for task in &tasks {
            if !self.background.tasks.iter().any(|old| old.id == task.id) {
                self.background
                    .motion
                    .insert(&task.id, self.background.tasks.is_empty(), animate);
            }
        }
        self.background.tasks = tasks.clone();
        self.transcript
            .update(cx, |transcript, cx| transcript.set_running_jobs(tasks, cx));
        cx.notify();
    }

    /// The card tour's fixture: a command and a subagent still at work.
    pub(crate) fn fixture_running_jobs(&mut self, cx: &mut Context<Self>) {
        let now = native_code_core::time::now_ms();
        let task = |id: &str, description: &str, command: Option<&str>, ago: u64| BackgroundTask {
            id: id.into(),
            description: description.into(),
            agent: command.is_none(),
            command: command.map(str::to_owned),
            started_at: now.saturating_sub(ago),
        };
        self.set_background(
            vec![
                task(
                    "fixture-tests",
                    "Run the GPUI tests",
                    Some("cargo test -p native-code-gpui -- --test-threads=1"),
                    128_000,
                ),
                task("fixture-review", "Review the release plan", None, 37_000),
            ],
            cx,
        );
    }

    pub(super) fn clear_background(&mut self, cx: &mut Context<Self>) {
        self.background.tasks.clear();
        self.transcript.update(cx, |transcript, cx| {
            transcript.set_running_jobs(Vec::new(), cx)
        });
        cx.notify();
    }

    pub(super) fn background_shelf(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let width = self.composer_anchor.get().map(|bounds| bounds.size.width);
        let tasks = &self.background.tasks;
        self.background.motion.retain(
            tasks.iter().map(|task| task.id.as_str()),
            !cx.reduce_motion() && width.is_some(),
        );
        if tasks.is_empty() {
            return div().into_any_element();
        }
        // Over a queued message the card tucks in behind it, a deck of two.
        let inset = if self.follow_ups.state.messages.is_empty() {
            px(8.)
        } else {
            px(20.)
        };
        let card_width = (width.unwrap_or_default() - inset * 2.).max(px(0.));
        let row_width = (card_width - px(22.)).max(px(0.));
        let count = tasks.len();
        // A lone task folds into the header: its title takes the subtitle's
        // place and its clock sits at the end, so the card stays one row.
        let single = (count == 1).then(|| &tasks[0]);
        let collapsible = count > 1;
        let collapsed = collapsible && self.background.collapsed;
        let title = if count == 1 {
            "Running in background".to_owned()
        } else {
            format!("{count} tasks running in background")
        };
        let agent = native_code_core::engines::harness_label(&self.summary.provider);
        let reduced = cx.reduce_motion();
        let header = div()
            .id("background-tasks-header")
            .debug_selector(|| "background-tasks-header".into())
            .role(Role::Button)
            .aria_label(title.clone())
            .when(collapsible, |d| d.aria_expanded(!collapsed))
            .h(px(ROW_HEIGHT))
            .flex()
            .items_center()
            .gap(px(6.))
            .when(collapsible, |d| {
                d.tab_index(0)
                    .focus_visible(|style| {
                        style.shadow(vec![crate::primitives::focus_ring_shadow()])
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.background.collapsed = !this.background.collapsed;
                        cx.notify();
                    }))
                    .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            this.background.collapsed = !this.background.collapsed;
                            cx.notify();
                            cx.stop_propagation();
                        }
                    }))
            })
            .child(status::state_ring(
                ("background-tasks-ring", 0usize),
                State::Running,
                16.,
                reduced,
            ))
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(content(0.86))
                    .child(title),
            )
            .when(count > 1, |d| {
                d.child(crate::interaction_ui::pill(
                    count.to_string(),
                    State::Running.tone(),
                ))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(content(0.35))
                    .child(if let Some(task) = single {
                        task.description.clone()
                    } else if collapsed {
                        tasks
                            .iter()
                            .map(|task| task.description.as_str())
                            .collect::<Vec<_>>()
                            .join(" · ")
                    } else {
                        format!("{agent} continues when they finish")
                    }),
            )
            .when_some(single, |d, task| d.child(live_clock(task, reduced)))
            .when(collapsible, |d| {
                d.child(
                    div()
                        .size(px(18.))
                        .flex_shrink_0()
                        .rounded_md()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(content(0.45))
                        .hover(|s| s.bg(content(0.08)).text_color(content(0.9)))
                        .child(icon(
                            if collapsed {
                                "chevron-up"
                            } else {
                                "chevron-down-2"
                            },
                            12.,
                        )),
                )
            });
        let rows = div()
            .id("background-tasks-rows")
            .debug_selector(|| "background-tasks-rows".into())
            .max_h(px(ROW_HEIGHT * VISIBLE_ROWS))
            .overflow_y_scroll()
            .children(tasks.iter().map(|task| {
                let row = background_row(task, reduced);
                self.background.motion.row(&task.id, row, row_width, window)
            }));
        let card = composer_shelf::card("background-tasks-card", self.classic_layout)
            .role(Role::Group)
            .aria_label("Background tasks")
            .child(header)
            .when(!collapsed && single.is_none(), |d| d.child(rows));
        composer_shelf::shelf("background-tasks")
            .px(inset)
            .child(self.background.motion.card(card, card_width, window))
            .into_any_element()
    }
}

fn background_row(task: &BackgroundTask, reduced: bool) -> gpui::Stateful<gpui::Div> {
    let command = task
        .command
        .as_deref()
        .map(first_line)
        .filter(|line| !line.is_empty());
    let aria = match command {
        Some(command) => format!("Background task: {} — {command}", task.description),
        None => format!("Background task: {}", task.description),
    };
    div()
        .id(SharedString::from(format!("background-{}", task.id)))
        .debug_selector({
            let id = task.id.clone();
            move || format!("background-task-{id}")
        })
        .role(Role::Group)
        .aria_label(aria)
        .h(px(ROW_HEIGHT))
        .min_h(px(ROW_HEIGHT))
        .px(px(4.))
        .mx(px(-4.))
        .min_w_0()
        .rounded(px(7.))
        .flex()
        .items_center()
        .gap(px(7.))
        .border_t_1()
        .border_color(content(0.05))
        .hover(|s| s.bg(content(0.03)))
        .child(status::state_ring(
            SharedString::from(format!("background-ring-{}", task.id)),
            State::Running,
            16.,
            reduced,
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(content(0.8))
                .child(task.description.clone()),
        )
        .child(live_clock(task, reduced))
}

/// Elapsed time beside the shared pulsing running dot, in tabular numerals.
fn live_clock(task: &BackgroundTask, reduced: bool) -> AnyElement {
    let started_at = task.started_at;
    let dot_color = State::Running.indicator();
    if reduced {
        let ms = native_code_core::time::now_ms().saturating_sub(started_at);
        return div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .debug_selector(|| "background-task-clock".into())
                    .text_size(px(11.))
                    .font_features(status::tabular())
                    .text_color(content(0.45))
                    .child(status::clock(ms)),
            )
            .child(status::dot(
                SharedString::from(format!("background-dot-{}", task.id)),
                State::Running,
                true,
                6.,
            ))
            .into_any_element();
    }
    crate::pulse::looping(
        SharedString::from(format!("background-clock-{}", task.id)),
        Duration::from_millis(1_000),
        crate::pulse::Rate::Low,
        move |phase| {
            let ms = native_code_core::time::now_ms().saturating_sub(started_at);
            let breath = 0.5 - 0.5 * (phase * std::f32::consts::TAU).cos();
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(11.))
                        .font_features(status::tabular())
                        .text_color(content(0.45))
                        .child(status::clock(ms)),
                )
                .child(
                    div()
                        .size(px(10.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(dot_color.opacity(0.25 * (1. - breath)))
                        .child(
                            div()
                                .size(px(5.))
                                .rounded_full()
                                .bg(dot_color.opacity(0.65 + 0.35 * breath)),
                        ),
                )
        },
    )
    .into_any_element()
}

fn first_line(command: &str) -> &str {
    command
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or(command)
        .trim()
}

impl Conversation {
    /// Active background tasks plus recent job/process notices of this chat,
    /// for the Workers popover. Only real data is reported: notices without a
    /// recorded time stay untimed, and completed jobs never invent a duration.
    pub(crate) fn workers(&self, cx: &App) -> Vec<WorkerEntry> {
        let now = native_code_core::time::now_ms();
        let mut entries = Vec::new();
        for task in &self.background.tasks {
            entries.push(WorkerEntry {
                id: format!("task:{}", task.id),
                title: task.description.clone(),
                command: task.command.clone(),
                state: State::Running,
                meta: status::clock(now.saturating_sub(task.started_at)),
                source: None,
            });
        }
        let transcript = self.transcript.read(cx);
        let rows = transcript.source_rows();
        let mut recent = Vec::new();
        for (at, row) in rows.iter().enumerate() {
            let Some(card) = crate::transcript::phases::job_at(rows, at) else {
                continue;
            };
            let state = State::from_notice(card.status);
            if state == State::Idle {
                continue;
            }
            let title = card.job_title.clone().unwrap_or_else(|| card.title.clone());
            let meta = match (card.status, card.exit_code) {
                (NoticeStatus::Failed, Some(code)) => format!("exit {code}"),
                (NoticeStatus::Running, _) => row
                    .sent_at
                    .map(|started| status::clock(now.saturating_sub(started)))
                    .unwrap_or_default(),
                (NoticeStatus::Completed, Some(code)) if card.kind == NoticeKind::Process => {
                    format!("exit {code}")
                }
                _ => String::new(),
            };
            recent.push(WorkerEntry {
                id: format!("notice:{at}"),
                title,
                command: card.command.clone(),
                state,
                meta,
                source: Some(at),
            });
        }
        recent.reverse();
        recent.truncate(10);
        entries.extend(recent);
        entries
    }

    /// Expands a notice in the transcript and scrolls it into view.
    pub(crate) fn open_worker_detail(&mut self, source: usize, cx: &mut Context<Self>) {
        self.transcript.update(cx, |transcript, cx| {
            transcript.open_notice_detail(source, cx)
        });
    }

    /// Brings the chat back to the composer shelf where live tasks show.
    pub(crate) fn focus_workers(&mut self, cx: &mut Context<Self>) {
        self.transcript
            .update(cx, |transcript, cx| transcript.jump_to_latest(cx));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext};
    use native_code_core::store::Store;
    use std::sync::Mutex;

    fn task(id: &str, agent: bool) -> BackgroundTask {
        BackgroundTask {
            id: id.into(),
            description: format!("Task {id}"),
            agent,
            command: (!agent).then(|| "npm run dev".into()),
            started_at: native_code_core::time::now_ms(),
        }
    }

    #[gpui::test]
    fn background_work_sits_on_the_ledge_steers_new_messages_and_clears_on_stop(
        cx: &mut TestAppContext,
    ) {
        let store = Store::open(Path::new(":memory:")).unwrap();
        let summary = store.create("claude", "/tmp").unwrap();
        let window = cx.update(|cx| {
            input::bind(cx);
            cx.set_reduce_motion(true);
            cx.set_global(crate::settings::Preferences {
                follow_up: "queue".into(),
                ..Default::default()
            });
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    let mut view = Conversation::new(summary, Arc::new(Mutex::new(store)), cx);
                    view.loaded = true;
                    view.summary.has_messages = true;
                    view.busy = true;
                    view.set_background(vec![task("dev", false), task("review", true)], cx);
                    view
                })
            })
            .unwrap()
        });
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("background-task-dev").is_some());
        assert!(visual.debug_bounds("background-task-review").is_some());

        let header = visual.debug_bounds("background-tasks-header").unwrap();
        visual.simulate_click(header.center(), Default::default());
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("background-task-dev").is_none());
        assert!(visual.debug_bounds("background-tasks-header").is_some());

        window
            .update(visual, |view, _, cx| {
                view.enqueue_follow_up("Is the server up?".into(), None, cx);
                assert!(
                    view.follow_ups.state.messages[0].steer,
                    "a message must not wait behind a server that never ends"
                );
                view.stop(cx);
                assert!(view.background.tasks.is_empty());
            })
            .unwrap();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("background-tasks-header").is_none());
    }

    #[gpui::test]
    fn ledge_rows_are_compact_and_scroll_after_three(cx: &mut TestAppContext) {
        let store = Store::open(Path::new(":memory:")).unwrap();
        let summary = store.create("claude", "/tmp").unwrap();
        let window = cx.update(|cx| {
            cx.set_reduce_motion(true);
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    let mut view = Conversation::new(summary, Arc::new(Mutex::new(store)), cx);
                    view.loaded = true;
                    view.summary.has_messages = true;
                    view.set_background(
                        vec![
                            task("one", false),
                            task("two", true),
                            task("three", false),
                            task("four", true),
                            task("five", false),
                        ],
                        cx,
                    );
                    view
                })
            })
            .unwrap()
        });
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();
        let header = visual.debug_bounds("background-tasks-header").unwrap();
        assert!(header.size.height <= px(ROW_HEIGHT));
        let row = visual.debug_bounds("background-task-one").unwrap();
        assert!(row.size.height <= px(ROW_HEIGHT));
        let rows = visual.debug_bounds("background-tasks-rows").unwrap();
        assert!(
            rows.size.height <= px(ROW_HEIGHT * VISIBLE_ROWS),
            "more than three rows scroll inside the ledge"
        );
        window
            .update(visual, |view, _, cx| {
                let workers = view.workers(cx);
                assert_eq!(workers.len(), 5, "the Workers popover keeps the full list");
                assert_eq!(workers[0].command.as_deref(), Some("npm run dev"));
            })
            .unwrap();
    }

    #[gpui::test]
    fn a_lone_task_folds_into_the_header(cx: &mut TestAppContext) {
        let store = Store::open(Path::new(":memory:")).unwrap();
        let summary = store.create("claude", "/tmp").unwrap();
        let window = cx.update(|cx| {
            cx.set_reduce_motion(true);
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    let mut view = Conversation::new(summary, Arc::new(Mutex::new(store)), cx);
                    view.loaded = true;
                    view.summary.has_messages = true;
                    view.set_background(vec![task("dev", false)], cx);
                    view
                })
            })
            .unwrap()
        });
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("background-tasks-header").is_some());
        assert!(visual.debug_bounds("background-task-dev").is_none());
    }

    #[test]
    fn elapsed_reads_as_a_running_clock() {
        assert_eq!(status::clock(4_200), "0:04");
        assert_eq!(status::clock(72_000), "1:12");
        assert_eq!(status::clock(3_660_000), "1:01:00");
        assert_eq!(first_line("\n  npm run dev\nsecond"), "npm run dev");
    }

    #[gpui::test]
    fn workers_snapshot_lists_active_tasks_and_recent_job_notices(cx: &mut TestAppContext) {
        let store = Store::open(Path::new(":memory:")).unwrap();
        let summary = store.create("claude", "/tmp").unwrap();
        let window = cx.update(|cx| {
            input::bind(cx);
            cx.set_reduce_motion(true);
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    let mut view = Conversation::new(summary, Arc::new(Mutex::new(store)), cx);
                    view.loaded = true;
                    view.summary.has_messages = true;
                    let interjection = |custom_type: &str, text: &str| {
                        let note = native_code_core::transcript::Interjection {
                            text: text.into(),
                            custom_type: custom_type.into(),
                            severity: None,
                        };
                        native_code_core::transcript::Row {
                            role: "interjection".into(),
                            text: serde_json::to_string(&note).unwrap(),
                            first: true,
                            sent_at: None,
                        }
                    };
                    let rows = vec![
                        native_code_core::transcript::Row {
                            role: "user".into(),
                            text: "Run checks".into(),
                            first: true,
                            sent_at: None,
                        },
                        interjection(
                            "async-result",
                            "<system-notice>\nBackground job cargo-check (cargo check -p app) has completed.\nResume your work using the result below.\nFinished `dev` profile in 1.2s\n\nexit=0\n</system-notice>",
                        ),
                        interjection(
                            "async-notify",
                            "<system-notice>\nBackground job npm-run (npm run build) is still running.\n</system-notice>",
                        ),
                        interjection(
                            "launch-completion",
                            "Supervised process nc-app failed with exit code 255.",
                        ),
                    ];
                    view.transcript.update(cx, |transcript, cx| {
                        transcript.patch(0, rows, cx);
                    });
                    view.set_background(vec![task("dev", false)], cx);
                    view
                })
            })
            .unwrap()
        });
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        window
            .update(visual, |view, _, cx| {
                let workers = view.workers(cx);
                assert_eq!(workers.len(), 4, "1 active task + 3 recent notices");
                assert_eq!(workers[0].state, State::Running);
                assert_eq!(workers[0].title, "Task dev");
                assert_eq!(workers[0].source, None);
                assert_eq!(workers[0].command.as_deref(), Some("npm run dev"));
                assert!(
                    workers[0]
                        .meta
                        .chars()
                        .all(|ch| ch.is_ascii_digit() || ch == ':')
                );
                assert_eq!(workers[1].title, "nc-app");
                assert_eq!(workers[1].state, State::Failed);
                assert_eq!(workers[1].meta, "exit 255");
                assert!(workers[1].source.is_some());
                assert_eq!(workers[2].title, "npm run build");
                assert_eq!(workers[2].state, State::Running);
                assert_eq!(
                    workers[2].meta, "",
                    "a notice without a recorded time must not invent a duration"
                );
                assert_eq!(workers[3].title, "Cargo check");
                assert_eq!(workers[3].state, State::Completed);
                assert_eq!(
                    workers[3].meta, "",
                    "completed notices have no duration in core"
                );
                assert!(workers[3].source.is_some());
            })
            .unwrap();
    }

    #[gpui::test]
    fn workers_include_a_long_job_report_split_across_rows(cx: &mut TestAppContext) {
        let store = Store::open(Path::new(":memory:")).unwrap();
        let summary = store.create("claude", "/tmp").unwrap();
        let window = cx.update(|cx| {
            input::bind(cx);
            cx.set_reduce_motion(true);
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    let mut view = Conversation::new(summary, Arc::new(Mutex::new(store)), cx);
                    view.loaded = true;
                    view.summary.has_messages = true;
                    let note = native_code_core::transcript::Interjection {
                        text: format!(
                            "<system-notice>\nBackground job cargo-test (cargo test -- {} ) has completed.\nResume your work using the result below.\nFinished `dev` profile in 1.24s\n\nexit=0\n</system-notice>",
                            "filter ".repeat(400)
                        ),
                        custom_type: "async-result".into(),
                        severity: None,
                    };
                    let mut transcript = native_code_core::transcript::Transcript::default();
                    transcript.begin("user");
                    transcript.append("Run checks");
                    transcript.begin("interjection");
                    transcript.append(&serde_json::to_string(&note).unwrap());
                    assert!(transcript.rows.len() > 2, "fixture splits the report");
                    view.transcript.update(cx, |view, cx| {
                        view.patch(0, transcript.rows, cx);
                    });
                    view
                })
            })
            .unwrap()
        });
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        window
            .update(visual, |view, _, cx| {
                let workers = view.workers(cx);
                assert_eq!(workers.len(), 1);
                assert_eq!(workers[0].title, "Cargo test");
                assert_eq!(workers[0].state, State::Completed);
                assert_eq!(workers[0].source, Some(1));
            })
            .unwrap();
    }
}
