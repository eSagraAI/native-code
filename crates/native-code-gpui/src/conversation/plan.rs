//! The per-thread agent plan card above the composer. Its items are real
//! To-dos linked to the session, so checking one here updates the To-dos
//! board and changes made in the board flow back through the change ping.
use super::*;
use gpui::{Animation, AnimationExt, AnyElement, Context, Role, div, prelude::*, px, relative};
use native_code_core::session_plan::SessionPlanView;
use native_code_core::todos::TodoStatus;
use std::time::Duration;

const PLAN_ANIM: Duration = Duration::from_millis(220);

impl Conversation {
    pub(crate) fn apply_session_plan(
        &mut self,
        plan: Option<SessionPlanView>,
        cx: &mut Context<Self>,
    ) {
        if self.session_plan == plan {
            return;
        }
        self.session_plan = plan;
        if self.plan_error.is_some() {
            self.plan_error = None;
        }
        self.plan_revision = self.plan_revision.wrapping_add(1);
        cx.notify();
    }

    fn toggle_plan_step(&mut self, todo_id: String, done: bool, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let session = self.summary.id;
        let work = cx.background_executor().spawn(async move {
            let guard = locked(&store)?;
            native_code_core::session_plan::toggle_step(&guard, session, &todo_id, done)
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => this.plan_error = None,
                    Err(error) => this.plan_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The compact plan card, hidden entirely when the thread has no plan.
    pub(crate) fn session_plan_card(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let plan = self.session_plan.clone()?;
        if plan.steps.is_empty() {
            return None;
        }
        let (done, total) = plan.progress();
        let percent = plan.percent();
        let complete = done == total;
        let current = plan
            .current_step()
            .map(|step| step.title.clone())
            .unwrap_or_else(|| "All steps complete".into());
        let collapsed = self.plan_collapsed;
        let revision = self.plan_revision;
        let reduced = cx.reduce_motion();
        let sections = plan.sections();
        let status_tone = if complete {
            crate::status::State::Completed.tone()
        } else {
            picked_accent()
        };
        let top_row = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(crate::interaction_ui::icon_tile(
                "list-bullet",
                status_tone,
                28.,
            ))
            .child(
                div()
                    .min_w(px(0.))
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .min_w(px(0.))
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(13.))
                                    .line_height(px(18.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(content(0.96))
                                    .child(plan.title.clone()),
                            )
                            .child(crate::interaction_ui::pill(
                                format!("{done}/{total}"),
                                if complete {
                                    crate::status::State::Completed.tone()
                                } else {
                                    content(0.6)
                                },
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(px(16.))
                            .text_color(if complete {
                                content(0.5)
                            } else {
                                content(0.66)
                            })
                            .truncate()
                            .child(if complete {
                                "All steps complete".into()
                            } else {
                                format!("Now: {current}")
                            }),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .id("session-plan-toggle")
                    .debug_selector(|| "session-plan-toggle".into())
                    .role(Role::Button)
                    .aria_label(if collapsed {
                        "Expand plan"
                    } else {
                        "Collapse plan"
                    })
                    .aria_expanded(!collapsed)
                    .tab_index(0)
                    .focus(crate::primitives::focus_ring)
                    .cursor_pointer()
                    .size(px(26.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.))
                    .text_color(content(0.45))
                    .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
                    .child(icon(
                        if collapsed {
                            "chevron-down"
                        } else {
                            "chevron-up"
                        },
                        13.,
                    ))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.plan_collapsed = !this.plan_collapsed;
                        cx.notify();
                    }))
                    .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            this.plan_collapsed = !this.plan_collapsed;
                            cx.notify();
                        }
                    })),
            );
        let progress_fill = div()
            .id("session-plan-progress")
            .debug_selector(|| "session-plan-progress".into())
            .h_full()
            .w(relative(percent as f32 / 100.))
            .rounded_full()
            .bg(if complete {
                content(0.75)
            } else {
                picked_accent()
            });
        let progress_fill = if reduced {
            progress_fill.into_any_element()
        } else {
            progress_fill
                .with_animation(
                    ("session-plan-progress", revision),
                    Animation::new(PLAN_ANIM).with_easing(crate::interaction_ui::ease_out),
                    |d, t| d.opacity(0.6 + 0.4 * t),
                )
                .into_any_element()
        };
        let header = div().flex().flex_col().gap(px(8.)).child(top_row).child(
            div()
                .h(px(4.))
                .w_full()
                .rounded_full()
                .overflow_hidden()
                .bg(content(0.08))
                .child(progress_fill),
        );
        let mut card = div()
            .id("session-plan-card")
            .debug_selector(|| "session-plan-card".into())
            .mb(px(6.))
            .relative()
            .px(px(12.))
            .py(px(10.))
            .rounded(px(crate::interaction_ui::CARD_RADIUS))
            .border_1()
            .border_color(content(if complete { 0.08 } else { 0.11 }))
            .shadow(vec![gpui::BoxShadow {
                color: gpui::hsla(0., 0., 0., if is_light() { 0.08 } else { 0.18 }),
                offset: gpui::point(px(0.), px(6.)),
                blur_radius: px(18.),
                spread_radius: px(-8.),
                inset: false,
            }])
            .occlude()
            .role(Role::Group)
            .aria_label(format!("Plan: {} ({done} of {total} done)", plan.title))
            .flex()
            .flex_col()
            .gap(px(9.))
            .child(crate::interaction_ui::card_surface(
                crate::interaction_ui::CARD_RADIUS,
            ))
            .child(header)
            .when_some(self.plan_error.clone(), |d, error| {
                d.child(crate::interaction_ui::error_line(
                    "session-plan-error",
                    error,
                ))
            });
        if !collapsed {
            if !plan.explanation.trim().is_empty() {
                card = card.child(
                    div()
                        .text_size(px(11.5))
                        .line_height(px(16.5))
                        .text_color(content(0.52))
                        .line_clamp(2)
                        .child(plan.explanation.clone()),
                );
            }
            let mut list = div()
                .id("session-plan-steps")
                .debug_selector(|| "session-plan-steps".into())
                .max_h(px(220.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(2.));
            for (section, steps) in sections {
                let key = section.clone().unwrap_or_default();
                let closed = self.plan_closed_sections.contains(&key);
                if section.is_some() {
                    let count = steps.len();
                    let done_here = steps
                        .iter()
                        .filter(|step| step.status == TodoStatus::Done)
                        .count();
                    let section_key = key.clone();
                    list = list.child(
                        div()
                            .id(SharedString::from(format!("plan-section-{key}")))
                            .role(Role::Button)
                            .aria_label(section.clone().unwrap_or_default())
                            .tab_index(0)
                            .focus(crate::primitives::focus_ring)
                            .cursor_pointer()
                            .mt(px(5.))
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .px(px(4.))
                            .py(px(3.))
                            .rounded(px(6.))
                            .hover(|s| s.bg(content(0.05)))
                            .child(
                                icon(
                                    if closed {
                                        "chevron-right"
                                    } else {
                                        "chevron-down"
                                    },
                                    10.,
                                )
                                .text_color(content(0.38)),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(content(0.5))
                                    .child(section.unwrap_or_default()),
                            )
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(content(0.35))
                                    .child(format!("{done_here}/{count}")),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.plan_closed_sections.remove(&section_key) {
                                    this.plan_closed_sections.insert(section_key.clone());
                                }
                                cx.notify();
                            })),
                    );
                    if closed {
                        continue;
                    }
                }
                for step in steps {
                    let id = step.id.clone();
                    let done_step = step.status == TodoStatus::Done;
                    let in_progress = step.status == TodoStatus::InProgress;
                    let status_icon = if done_step {
                        "check"
                    } else if in_progress {
                        "loader"
                    } else {
                        "circle-dashed-hi"
                    };
                    let status_color = if done_step {
                        content(0.5)
                    } else if in_progress {
                        picked_accent()
                    } else {
                        content(0.32)
                    };
                    let step_index = plan
                        .steps
                        .iter()
                        .position(|candidate| candidate.id == step.id)
                        .unwrap_or(0);
                    let row = div()
                        .flex()
                        .items_start()
                        .gap(px(9.))
                        .px(px(6.))
                        .py(px(6.))
                        .rounded(px(9.))
                        .when(in_progress, |d| {
                            d.bg(content(0.045)).border_1().border_color(content(0.08))
                        })
                        .child(
                            div()
                                .id(SharedString::from(format!("plan-step-{}", step.id)))
                                .debug_selector(move || format!("session-plan-step-{step_index}"))
                                .role(Role::CheckBox)
                                .aria_label(step.title.clone())
                                .aria_toggled(if done_step {
                                    gpui::Toggled::True
                                } else {
                                    gpui::Toggled::False
                                })
                                .tab_index(0)
                                .focus(crate::primitives::focus_ring)
                                .cursor_pointer()
                                .mt(px(1.))
                                .size(px(18.))
                                .flex_shrink_0()
                                .rounded(px(6.))
                                .border_1()
                                .border_color(if done_step {
                                    content(0.38)
                                } else if in_progress {
                                    picked_accent().opacity(0.5)
                                } else {
                                    content(0.14)
                                })
                                .bg(if done_step {
                                    content(0.88)
                                } else {
                                    content(0.02)
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|s| s.bg(content(0.1)))
                                .when(in_progress && !reduced, |d| {
                                    d.child(crate::session_mark::spinner(
                                        SharedString::from(format!("plan-step-spin-{step_index}")),
                                        crate::pulse::Rate::Half,
                                    ))
                                })
                                .when(in_progress && reduced, |d| {
                                    d.child(icon(status_icon, 11.).text_color(status_color))
                                })
                                .when(!in_progress, |d| {
                                    d.child(icon(status_icon, 11.).text_color(if done_step {
                                        crate::interaction_ui::inverse_ink()
                                    } else {
                                        status_color
                                    }))
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.toggle_plan_step(id.clone(), !done_step, cx);
                                }))
                                .on_key_down({
                                    let id = step.id.clone();
                                    cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                                        if matches!(event.keystroke.key.as_str(), "enter" | "space")
                                        {
                                            cx.stop_propagation();
                                            this.toggle_plan_step(id.clone(), !done_step, cx);
                                        }
                                    })
                                }),
                        )
                        .child(
                            div()
                                .min_w(px(0.))
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(1.))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .line_height(px(17.))
                                        .text_color(if done_step {
                                            content(0.45)
                                        } else if in_progress {
                                            content(0.98)
                                        } else {
                                            content(0.8)
                                        })
                                        .when(done_step, |d| d.line_through())
                                        .child(step.title.clone()),
                                )
                                .when(!step.detail.trim().is_empty() && !done_step, |d| {
                                    d.child(
                                        div()
                                            .text_size(px(10.5))
                                            .line_height(px(14.))
                                            .text_color(content(0.45))
                                            .child(step.detail.clone()),
                                    )
                                }),
                        )
                        .when(in_progress, |d| {
                            d.child(crate::interaction_ui::pill("Now", picked_accent()))
                        });
                    list = list.child(row);
                }
            }
            card = card.child(list);
        }
        Some(card.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext};
    use native_code_core::session_plan;
    use native_code_core::store::Store;
    use serde_json::json;
    use std::path::Path;
    use std::sync::Mutex;

    fn click(visual: &mut VisualTestContext, selector: &'static str) {
        visual.refresh().unwrap();
        let bounds = visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing debug selector {selector}"));
        visual.simulate_click(bounds.center(), Default::default());
        visual.refresh().unwrap();
    }

    #[gpui::test]
    fn plan_card_tracks_live_todos_and_hides_when_cleared(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let store = Arc::new(Mutex::new(Store::open(Path::new(":memory:")).unwrap()));
        let summary = locked(&store)
            .unwrap()
            .create("codex", "/work/plan-app")
            .unwrap();
        let plan = {
            let guard = locked(&store).unwrap();
            session_plan::apply_update(
                &guard,
                summary.id,
                Some("codex"),
                Some("/work/plan-app"),
                &json!({
                    "title": "Ship the plan panel",
                    "explanation": "Visible above the composer",
                    "steps": [
                        {"title": "Build card", "status": "in_progress", "section": "UI"},
                        {"title": "Write tests", "status": "pending", "section": "QA"}
                    ]
                }),
            )
            .unwrap()
            .unwrap()
        };
        let first_id = plan.steps[0].id.clone();
        let second_id = plan.steps[1].id.clone();
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| Conversation::new(summary.clone(), store.clone(), cx))
            })
            .unwrap()
        });
        window
            .update(cx, |view, _, cx| {
                view.loaded = true;
                view.status = "Ready".into();
                cx.notify();
            })
            .unwrap();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();
        cx.run_until_parked();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("session-plan-card").is_some());
        assert!(visual.debug_bounds("session-plan-step-0").is_some());
        let label = window
            .update(cx, |view, _, cx| {
                assert_eq!(view.session_plan.as_ref().unwrap().steps.len(), 2);
                assert_eq!(view.session_plan.as_ref().unwrap().percent(), 0);
                cx.notify();
                view.session_plan.as_ref().unwrap().title.clone()
            })
            .unwrap();
        assert_eq!(label, "Ship the plan panel");

        // Marking a step done from the panel persists to the shared To-do row.
        click(visual, "session-plan-step-0");
        for _ in 0..40 {
            cx.run_until_parked();
            let todo = locked(&store)
                .unwrap()
                .get_todo(&first_id)
                .unwrap()
                .unwrap();
            if todo.status == TodoStatus::Done {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            locked(&store)
                .unwrap()
                .get_todo(&first_id)
                .unwrap()
                .unwrap()
                .status,
            TodoStatus::Done
        );
        visual.refresh().unwrap();
        cx.run_until_parked();
        visual.refresh().unwrap();
        let plan = window
            .update(cx, |view, _, cx| {
                cx.notify();
                view.session_plan.clone().unwrap()
            })
            .unwrap();
        assert_eq!(plan.progress(), (1, 2));
        visual.refresh().unwrap();
        visual.run_until_parked();
        visual.refresh().unwrap();
        let progress = visual.debug_bounds("session-plan-progress").unwrap();
        assert!(
            progress.size.width > px(0.),
            "the progress fill reflects completed steps"
        );
        // Collapsing hides the steps; expanding restores them in place.
        click(visual, "session-plan-toggle");
        assert!(visual.debug_bounds("session-plan-steps").is_none());
        click(visual, "session-plan-toggle");
        assert!(visual.debug_bounds("session-plan-steps").is_some());

        // A change from the To-dos board (or a tool) reloads the same panel.
        locked(&store)
            .unwrap()
            .complete_todo(&second_id, true)
            .unwrap();
        for _ in 0..40 {
            cx.run_until_parked();
            let display = window
                .update(cx, |view, _, _| view.session_plan.clone())
                .unwrap();
            if display.is_some_and(|plan| plan.progress() == (2, 2)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        window
            .update(cx, |view, _, _| {
                assert_eq!(view.session_plan.as_ref().unwrap().progress(), (2, 2));
            })
            .unwrap();

        // Clearing the plan hides the card entirely.
        session_plan::apply_update(
            &locked(&store).unwrap(),
            summary.id,
            Some("codex"),
            Some("/work/plan-app"),
            &json!({"clear": true}),
        )
        .unwrap();
        for _ in 0..40 {
            cx.run_until_parked();
            let cleared = window
                .update(cx, |view, _, cx| {
                    cx.notify();
                    view.session_plan.is_none()
                })
                .unwrap();
            if cleared {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("session-plan-card").is_none());
    }
}
