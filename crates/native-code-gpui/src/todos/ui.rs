//! Board rendering for the To-dos destination.
mod detail;

use super::*;
use crate::theme::*;
use gpui::{
    Animation, AnimationExt, AnyElement, Focusable, FontWeight, MouseButton, Render, Role,
    SharedString, div, prelude::*, px, rgb,
};
use native_code_core::todos::{Todo, TodoPriority, TodoStatus};

pub(super) fn status_tone(status: TodoStatus) -> gpui::Hsla {
    let light = is_light();
    match status {
        TodoStatus::Backlog => {
            if light {
                rgb(0x556070).into()
            } else {
                rgb(0xa8b3c4).into()
            }
        }
        TodoStatus::Todo => accent_text(),
        TodoStatus::InProgress => crate::status::State::Running.tone(),
        TodoStatus::Done => crate::status::State::Completed.tone(),
    }
}

pub(super) fn priority_tone(priority: TodoPriority) -> gpui::Hsla {
    let light = is_light();
    match priority {
        TodoPriority::None => content(0.45),
        TodoPriority::Low => {
            if light {
                rgb(0x1f6f8b).into()
            } else {
                rgb(0x7dd3fc).into()
            }
        }
        TodoPriority::Medium => {
            if light {
                rgb(0x8a5a00).into()
            } else {
                rgb(0xfacc15).into()
            }
        }
        TodoPriority::High => {
            if light {
                rgb(0xaa3f0a).into()
            } else {
                rgb(0xfb923c).into()
            }
        }
        TodoPriority::Urgent => {
            if light {
                rgb(0xb4232a).into()
            } else {
                rgb(0xf87171).into()
            }
        }
    }
}

fn ease_out(t: f32) -> f32 {
    1. - (1. - t).powi(3)
}

fn chip(label: impl Into<String>, color: gpui::Hsla) -> gpui::Div {
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(4.))
        .px(px(7.))
        .py(px(2.))
        .rounded_full()
        .bg(color.opacity(if is_light() { 0.1 } else { 0.16 }))
        .text_size(px(10.5))
        .line_height(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .child(div().size(px(5.)).rounded_full().bg(color))
        .child(label.into())
}

pub(super) struct TodoGhost {
    title: String,
    priority: TodoPriority,
}

impl Render for TodoGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let tone = priority_tone(self.priority);
        div()
            .w(px(220.))
            .rounded(px(12.))
            .border_1()
            .border_color(accent_color().opacity(0.65))
            .bg(floating_fill())
            .shadow(vec![
                gpui::BoxShadow::new(px(0.), px(10.), black(if is_light() { 0.16 } else { 0.35 }))
                    .blur_radius(px(24.)),
            ])
            .px(px(11.))
            .py(px(9.))
            .flex()
            .items_center()
            .gap(px(8.))
            .text_color(content(0.96))
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(
                if self.priority == TodoPriority::None {
                    content(0.3)
                } else {
                    tone
                },
            ))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .child(self.title.clone()),
            )
    }
}

impl Todos {
    pub(super) fn header(
        &self,
        compact: bool,
        scoped: &[Todo],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let light = is_light();
        let open = scoped.iter().filter(|todo| !todo.status.is_done()).count();
        let in_progress = scoped
            .iter()
            .filter(|todo| todo.status == TodoStatus::InProgress)
            .count();
        let done = scoped.iter().filter(|todo| todo.status.is_done()).count();
        let filter_label = self
            .filter_project
            .as_deref()
            .map(native_code_core::files::leaf_name)
            .unwrap_or_else(|| "All projects".into());
        let query_empty = self.query.read(cx).content.is_empty();
        let subtitle = if self.loading {
            "Loading to-dos…".to_owned()
        } else {
            format!("{open} open · {in_progress} in progress · {done} done")
        };
        let mut header = div()
            .flex_shrink_0()
            .px(px(22.))
            .pt(px(16.))
            .pb(px(12.))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(
                div()
                    .size(px(34.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(brand_cyan(if light { 0.26 } else { 0.34 }))
                    .bg(gpui::linear_gradient(
                        135.,
                        gpui::linear_color_stop(brand_cyan(if light { 0.14 } else { 0.2 }), 0.),
                        gpui::linear_color_stop(brand_azure(if light { 0.1 } else { 0.15 }), 1.),
                    ))
                    .child(icon("check-circle-2", 17.).text_color(accent_text())),
            )
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(
                        div()
                            .text_size(px(15.5))
                            .line_height(px(20.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(0.97))
                            .child("To-dos"),
                    )
                    .child(
                        div()
                            .debug_selector(|| "todos-subtitle".into())
                            .truncate()
                            .text_size(px(11.))
                            .line_height(px(15.))
                            .text_color(content(0.45))
                            .child(subtitle),
                    ),
            )
            .child(div().flex_1());
        let reduced = cx.reduce_motion();
        if !compact {
            header = header
                .when(open > 0, |d| {
                    d.child(chip(format!("{open} open"), accent_text()))
                })
                .when(in_progress > 0, |d| {
                    d.child(crate::status::chip_labeled(
                        ("todos-in-progress-chip", 0usize),
                        crate::status::State::Running,
                        format!("{in_progress} in progress"),
                        reduced,
                    ))
                })
                .when(done > 0, |d| {
                    d.child(crate::status::chip_labeled(
                        ("todos-done-chip", 0usize),
                        crate::status::State::Completed,
                        format!("{done} done"),
                        reduced,
                    ))
                });
        }
        header = header
            .child(
                div()
                    .id("todo-project-filter")
                    .debug_selector(|| "todo-project-filter".into())
                    .role(Role::Button)
                    .aria_label(format!("Filter by project: {filter_label}"))
                    .relative()
                    .cursor_pointer()
                    .h(px(30.))
                    .px(px(9.))
                    .rounded(px(9.))
                    .border_1()
                    .border_color(if self.filter_project.is_some() {
                        accent_color().opacity(0.45)
                    } else {
                        content(0.085)
                    })
                    .bg(if self.filter_project.is_some() {
                        accent_color().opacity(if light { 0.09 } else { 0.13 })
                    } else {
                        content(0.03)
                    })
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if self.filter_project.is_some() {
                        accent_text()
                    } else {
                        content(0.75)
                    })
                    .hover(|s| s.bg(content(0.06)).border_color(content(0.16)))
                    .child(self.project_anchor.probe())
                    .child(icon("folder", 13.).text_color(content(0.45)))
                    .child(div().max_w(px(130.)).truncate().child(filter_label))
                    .child(icon("chevron-down", 11.).text_color(content(0.4)))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_project_picker(PickerTarget::Filter, window, cx)
                    })),
            )
            .child(
                div()
                    .w(px(if compact { 150. } else { 210. }))
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(9.))
                    .border_1()
                    .border_color(content(0.085))
                    .bg(content(0.03))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(icon("search", 12.).text_color(content(0.4)))
                    .child(div().flex_1().min_w_0().child(self.query.clone()))
                    .when(!query_empty, |d| {
                        d.child(
                            div()
                                .id("todo-search-clear")
                                .role(Role::Button)
                                .aria_label("Clear search")
                                .cursor_pointer()
                                .size(px(18.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_md()
                                .hover(|s| s.bg(content(0.1)))
                                .child(icon("close", 10.).text_color(content(0.5)))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.query
                                        .update(cx, |input, cx| input.set_text(String::new(), cx));
                                    window.focus(&this.quick_add.focus_handle(cx), cx);
                                })),
                        )
                    }),
            );
        header.into_any_element()
    }

    pub(super) fn quick_add_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let light = is_light();
        let enabled = !self.quick_add.read(cx).content.trim().is_empty();
        let status = self.quick_status;
        let tone = status_tone(status);
        let project = self.effective_quick_project();
        let project_label = project
            .as_deref()
            .and_then(|path| {
                native_code_core::notes::is_project(path)
                    .then(|| native_code_core::files::leaf_name(path))
            })
            .unwrap_or_else(|| "No project".into());
        let (bg, ink) = primary_action(enabled);
        div()
            .flex_shrink_0()
            .px(px(22.))
            .pb(px(12.))
            .child(
                div()
                    .h(px(40.))
                    .px(px(10.))
                    .rounded(px(11.))
                    .border_1()
                    .border_color(content(0.085))
                    .bg(if light {
                        floating_fill()
                    } else {
                        content(0.032)
                    })
                    .shadow(vec![
                        gpui::BoxShadow::new(
                            px(0.),
                            px(3.),
                            black(if light { 0.04 } else { 0.16 }),
                        )
                        .blur_radius(px(12.)),
                    ])
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(icon("plus", 14.).text_color(content(0.42)))
                    .child(div().flex_1().min_w_0().child(self.quick_add.clone()))
                    .child(
                        div()
                            .id("todo-quick-status")
                            .debug_selector(|| "todo-quick-status".into())
                            .role(Role::Button)
                            .aria_label(format!("Target lane: {}", status.label()))
                            .cursor_pointer()
                            .h(px(24.))
                            .px(px(8.))
                            .rounded_full()
                            .bg(tone.opacity(if light { 0.09 } else { 0.15 }))
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tone)
                            .hover(|s| s.bg(tone.opacity(0.22)))
                            .child(div().size(px(5.)).rounded_full().bg(tone))
                            .child(status.label())
                            .on_click(cx.listener(|this, _, window, cx| {
                                let next = match this.quick_status {
                                    TodoStatus::Todo => TodoStatus::InProgress,
                                    TodoStatus::InProgress => TodoStatus::Backlog,
                                    TodoStatus::Backlog => TodoStatus::Todo,
                                    TodoStatus::Done => TodoStatus::Todo,
                                };
                                this.quick_status = next;
                                window.focus(&this.quick_add.focus_handle(cx), cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("todo-quick-project")
                            .debug_selector(|| "todo-quick-project".into())
                            .role(Role::Button)
                            .aria_label(format!("Project for new to-do: {project_label}"))
                            .relative()
                            .cursor_pointer()
                            .h(px(24.))
                            .px(px(8.))
                            .rounded_full()
                            .bg(content(0.05))
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .text_size(px(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.68))
                            .hover(|s| s.bg(content(0.09)))
                            .child(self.quick_project_anchor.probe())
                            .child(
                                project
                                    .as_deref()
                                    .map(|path| self.project_mark(path, 12.))
                                    .unwrap_or_else(|| icon("folder", 12.).into_any_element()),
                            )
                            .child(div().max_w(px(110.)).truncate().child(project_label))
                            .child(icon("chevron-down", 10.).text_color(content(0.4)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_project_picker(PickerTarget::QuickAdd, window, cx)
                            })),
                    )
                    .child(
                        div()
                            .id("todo-quick-add-button")
                            .debug_selector(|| "todo-quick-add-button".into())
                            .role(Role::Button)
                            .aria_label("Add to-do")
                            .h(px(26.))
                            .px(px(12.))
                            .rounded(px(8.))
                            .bg(bg)
                            .text_color(ink)
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .when(enabled, |d| {
                                d.cursor_pointer()
                                    .hover(move |s| s.bg(accent_color().opacity(0.88)))
                            })
                            .when(!enabled, |d| d.opacity(0.75))
                            .child("Add")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if this.quick_add.read(cx).content.trim().is_empty() {
                                    return;
                                }
                                this.add_quick(cx);
                                window.focus(&this.quick_add.focus_handle(cx), cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn error_banner(&self, error: String, cx: &mut Context<Self>) -> AnyElement {
        let danger: gpui::Hsla = rgb(0xf87171).into();
        div()
            .id("todo-error")
            .debug_selector(|| "todo-error".into())
            .role(Role::Alert)
            .flex_shrink_0()
            .mx(px(22.))
            .mb(px(10.))
            .px(px(10.))
            .py(px(7.))
            .rounded(px(9.))
            .bg(danger.opacity(0.1))
            .border_1()
            .border_color(danger.opacity(0.25))
            .flex()
            .items_center()
            .gap(px(7.))
            .text_size(px(11.5))
            .text_color(if is_light() {
                rgb(0x9f1d24).into()
            } else {
                danger
            })
            .child(icon("alert-circle", 13.))
            .child(div().flex_1().min_w_0().child(error))
            .child(
                div()
                    .id("todo-error-dismiss")
                    .role(Role::Button)
                    .aria_label("Dismiss error")
                    .cursor_pointer()
                    .size(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .hover(|s| s.bg(content(0.1)))
                    .child(icon("close", 10.))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.error = None;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    pub(super) fn board(
        &self,
        visible: &[Todo],
        filtered: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lanes = TodoStatus::ALL.into_iter().map(|status| {
            let mut items: Vec<Todo> = visible
                .iter()
                .filter(|todo| todo.status == status)
                .cloned()
                .collect();
            items.sort_by(|a, b| {
                a.position
                    .total_cmp(&b.position)
                    .then(a.created_at.cmp(&b.created_at))
                    .then(a.id.cmp(&b.id))
            });
            self.lane(status, items, filtered, cx)
        });
        div()
            .id("todo-board")
            .debug_selector(|| "todo-board".into())
            .role(Role::Region)
            .aria_label("To-dos board")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_x_scroll()
            .flex()
            .gap(px(12.))
            .px(px(18.))
            .pb(px(14.))
            .children(lanes)
            .into_any_element()
    }

    fn lane(
        &self,
        status: TodoStatus,
        items: Vec<Todo>,
        filtered: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let light = is_light();
        let tone = status_tone(status);
        let count = items.len();
        let label = status.label();
        let lane_id = status.id();
        let empty_hint = if filtered {
            "No matching to-dos"
        } else {
            match status {
                TodoStatus::Backlog => "Ideas and later work land here.",
                TodoStatus::Todo => "Nothing queued. Add a to-do or drop one here.",
                TodoStatus::InProgress => "Drag a card here when work starts.",
                TodoStatus::Done => "Completed work lands here.",
            }
        };
        let body = div()
            .id(SharedString::from(format!("todo-lane-scroll-{lane_id}")))
            .debug_selector({
                let lane_id = lane_id.to_owned();
                move || format!("todo-lane-scroll-{lane_id}")
            })
            .role(Role::ListBox)
            .aria_label(format!("{label} lane"))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(8.))
            .pb(px(10.))
            .pt(px(4.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .when(items.is_empty(), |d| {
                d.child(
                    div()
                        .mt(px(4.))
                        .h(px(88.))
                        .rounded(px(12.))
                        .border_1()
                        .border_color(content(0.07))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(6.))
                        .px(px(12.))
                        .text_align(gpui::TextAlign::Center)
                        .child(icon("circle-dashed-hi", 16.).text_color(content(0.3)))
                        .child(
                            div()
                                .text_size(px(11.))
                                .line_height(px(15.))
                                .text_color(content(0.4))
                                .child(empty_hint),
                        ),
                )
            })
            .children(items.iter().map(|todo| self.card(todo, cx)));
        div()
            .id(SharedString::from(format!("todo-lane-{lane_id}")))
            .debug_selector({
                let lane_id = lane_id.to_owned();
                move || format!("todo-lane-{lane_id}")
            })
            .role(Role::Region)
            .aria_label(format!("{label} lane"))
            .relative()
            .flex_1()
            .min_w(px(192.))
            .h_full()
            .min_h_0()
            .flex()
            .flex_col()
            .rounded(px(16.))
            .border_1()
            .border_color(content(if light { 0.08 } else { 0.075 }))
            .bg(content(if light { 0.026 } else { 0.022 }))
            .overflow_hidden()
            .drag_over::<TodoDrag>(move |style, _, _, _| {
                style
                    .border_color(tone.opacity(0.7))
                    .bg(tone.opacity(if light { 0.06 } else { 0.08 }))
            })
            .on_drop(cx.listener(move |this, drag: &TodoDrag, _, cx| {
                this.move_todo_drop(drag, status, None, cx);
            }))
            .child(div().absolute().top_0().left_0().right_0().h(px(86.)).bg(
                gpui::linear_gradient(
                    180.,
                    gpui::linear_color_stop(tone.opacity(if light { 0.075 } else { 0.11 }), 0.),
                    gpui::linear_color_stop(tone.opacity(0.), 1.),
                ),
            ))
            .child(
                div()
                    .h(px(42.))
                    .flex_shrink_0()
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(div().size(px(7.)).rounded_full().bg(tone))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(0.86))
                            .child(label),
                    )
                    .child(
                        div()
                            .debug_selector({
                                let lane_id = lane_id.to_owned();
                                move || format!("todo-lane-count-{lane_id}")
                            })
                            .min_w(px(20.))
                            .h(px(18.))
                            .px(px(6.))
                            .rounded_full()
                            .bg(content(0.06))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.55))
                            .child(count.to_string()),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .id(SharedString::from(format!("todo-lane-add-{lane_id}")))
                            .debug_selector({
                                let lane_id = lane_id.to_owned();
                                move || format!("todo-lane-add-{lane_id}")
                            })
                            .role(Role::Button)
                            .aria_label(format!("Add a to-do to {label}"))
                            .cursor_pointer()
                            .size(px(24.))
                            .rounded_md()
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|s| s.bg(content(0.1)))
                            .child(icon("plus", 13.).text_color(content(0.55)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.quick_status = status;
                                this.quick_project = Some(
                                    this.filter_project
                                        .clone()
                                        .or_else(|| Some(this.cwd.clone()))
                                        .filter(|path| native_code_core::notes::is_project(path)),
                                );
                                window.focus(&this.quick_add.focus_handle(cx), cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(body)
            .into_any_element()
    }

    fn card(&self, todo: &Todo, cx: &mut Context<Self>) -> AnyElement {
        let light = is_light();
        let id = todo.id.clone();
        let title = todo.title.clone();
        let done = todo.status.is_done();
        let status = todo.status;
        let done_tone = status_tone(TodoStatus::Done);
        let priority_tone = priority_tone(todo.priority);
        let preview = todo.preview();
        let project = todo.project.clone();
        let project_name = todo.project_name();
        let linked = todo.session_id.map(|session| {
            (
                session,
                self.sessions
                    .get(&session)
                    .cloned()
                    .unwrap_or_else(|| format!("Thread #{session}")),
                todo.session_provider.clone(),
            )
        });
        let updated = relative_time(todo.updated_at);
        let card_bg = if light {
            floating_fill()
        } else {
            content(0.046)
        };
        let card_border = content(if light { 0.09 } else { 0.085 });
        let shadow = if light {
            vec![gpui::BoxShadow::new(px(0.), px(2.), black(0.05)).blur_radius(px(8.))]
        } else {
            vec![gpui::BoxShadow::new(px(0.), px(2.), black(0.18)).blur_radius(px(10.))]
        };
        let complete_id = id.clone();
        let click_id = id.clone();
        let drag = TodoDrag {
            id: id.clone(),
            title: title.clone(),
            priority: todo.priority,
        };
        let drop_id = id.clone();
        let thread_id = id.clone();
        let start_id = id.clone();
        let debug_id = id.clone();
        let card_anim = SharedString::from(format!(
            "todo-card-enter-{}-{}-{}",
            todo.id,
            status.id(),
            todo.updated_at
        ));
        let check_anim = SharedString::from(format!("todo-check-{}", todo.id));
        let is_done_for_check = done;

        div()
            .id(SharedString::from(format!("todo-card-{id}")))
            .debug_selector(move || format!("todo-card-{debug_id}"))
            .group("todo-card")
            .role(Role::Button)
            .aria_label(format!(
                "{} · {} · {}",
                title,
                status.label(),
                todo.priority.label()
            ))
            .cursor_pointer()
            .w_full()
            .min_w_0()
            .rounded(px(12.))
            .border_1()
            .border_color(card_border)
            .bg(card_bg)
            .shadow(shadow)
            .px(px(10.))
            .py(px(10.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .hover(|s| {
                s.border_color(accent_color().opacity(0.42)).shadow(vec![
                    gpui::BoxShadow::new(px(0.), px(6.), black(if light { 0.08 } else { 0.26 }))
                        .blur_radius(px(18.)),
                ])
            })
            .drag_over::<TodoDrag>(move |style, _, _, _| {
                style
                    .border_color(accent_color())
                    .bg(accent_color().opacity(0.07))
            })
            .on_drag(drag, |drag, _, _, cx| {
                cx.new(|_| TodoGhost {
                    title: drag.title.clone(),
                    priority: drag.priority,
                })
            })
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(move |this, _, _, cx| this.select(click_id.clone(), cx)))
            .on_drop(cx.listener(move |this, drag: &TodoDrag, _, cx| {
                if drag.id == drop_id {
                    return;
                }
                let before = drop_id.clone();
                this.move_todo_drop(drag, status, Some(&before), cx);
            }))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .child(
                        div()
                            .id(format!("todo-complete-{id}"))
                            .debug_selector({
                                let id = id.clone();
                                move || format!("todo-complete-{id}")
                            })
                            .role(Role::Button)
                            .aria_label(if done {
                                format!("Reopen {title}")
                            } else {
                                format!("Complete {title}")
                            })
                            .cursor_pointer()
                            .flex_shrink_0()
                            .mt(px(1.))
                            .size(px(21.))
                            .rounded_full()
                            .border_1()
                            .border_color(if done {
                                done_tone.opacity(0.75)
                            } else {
                                content(0.24)
                            })
                            .bg(if done {
                                done_tone.opacity(if light { 0.14 } else { 0.22 })
                            } else {
                                gpui::transparent_black()
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(move |s| {
                                if done {
                                    s.border_color(done_tone)
                                } else {
                                    s.border_color(done_tone).bg(done_tone.opacity(0.12))
                                }
                            })
                            .child(div().flex().items_center().justify_center().with_animation(
                                check_anim,
                                Animation::new(Duration::from_millis(220)).with_easing(ease_out),
                                move |el, t| {
                                    if is_done_for_check {
                                        el.opacity(t)
                                            .relative()
                                            .top(px(2. * (1. - t)))
                                            .child(icon("check", 12.).text_color(done_tone))
                                    } else {
                                        el
                                    }
                                },
                            ))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.toggle_complete(&complete_id, cx);
                            })),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .line_clamp(2)
                            .text_ellipsis()
                            .text_size(px(12.8))
                            .line_height(px(17.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if done { content(0.52) } else { content(0.96) })
                            .child(title.clone()),
                    ),
            )
            .when(!preview.is_empty(), |d| {
                d.child(
                    div()
                        .pl(px(29.))
                        .line_clamp(2)
                        .text_ellipsis()
                        .text_size(px(11.))
                        .line_height(px(15.5))
                        .text_color(content(0.48))
                        .child(preview),
                )
            })
            .when(!todo.tags.is_empty(), |d| {
                d.child(
                    div()
                        .pl(px(29.))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(4.))
                        .children(todo.tags.iter().take(3).map(|tag| {
                            div()
                                .max_w(px(92.))
                                .truncate()
                                .rounded(px(5.))
                                .bg(content(0.06))
                                .px(px(5.))
                                .py(px(1.))
                                .text_size(px(9.5))
                                .text_color(content(0.52))
                                .child(format!("#{tag}"))
                        }))
                        .when(todo.tags.len() > 3, |d| {
                            d.child(
                                div()
                                    .text_size(px(9.5))
                                    .text_color(content(0.38))
                                    .child(format!("+{}", todo.tags.len() - 3)),
                            )
                        }),
                )
            })
            .child(
                div()
                    .pl(px(29.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .min_w_0()
                    .when(todo.priority != TodoPriority::None, |d| {
                        d.child(chip(todo.priority.label(), priority_tone))
                    })
                    .when_some(project_name.clone(), |d, name| {
                        d.child(
                            div()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .text_size(px(10.))
                                .text_color(content(0.45))
                                .child(
                                    project
                                        .as_deref()
                                        .map(|path| self.project_mark(path, 11.))
                                        .unwrap_or_else(|| icon("folder", 11.).into_any_element()),
                                )
                                .child(div().max_w(px(100.)).truncate().child(name)),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(3.))
                            .text_size(px(10.))
                            .text_color(content(0.36))
                            .child(icon("clock", 10.))
                            .child(updated),
                    ),
            )
            .when_some(linked, |d, (session, session_title, provider)| {
                d.child(
                    div()
                        .id(format!("todo-open-thread-{thread_id}"))
                        .debug_selector({
                            let thread_id = thread_id.clone();
                            move || format!("todo-open-thread-{thread_id}")
                        })
                        .role(Role::Button)
                        .aria_label(format!("Open linked thread: {session_title}"))
                        .cursor_pointer()
                        .h(px(26.))
                        .px(px(7.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(accent_color().opacity(if light { 0.2 } else { 0.26 }))
                        .bg(accent_color().opacity(if light { 0.07 } else { 0.11 }))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(10.8))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(accent_text())
                        .hover(|s| s.bg(accent_color().opacity(0.18)))
                        .child(
                            provider
                                .as_deref()
                                .map(|provider| provider_glyph(provider, 12.))
                                .unwrap_or_else(|| {
                                    icon("message-square", 12.)
                                        .text_color(accent_text())
                                        .into_any_element()
                                }),
                        )
                        .child(div().min_w_0().flex_1().truncate().child(session_title))
                        .child(icon("external-link", 11.).text_color(content(0.5)))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            cx.emit(Event::OpenThread(session));
                            this.error = None;
                        })),
                )
            })
            .when(todo.session_id.is_none(), |d| {
                d.child(
                    div()
                        .id(format!("todo-start-thread-{thread_id}"))
                        .debug_selector({
                            let thread_id = thread_id.clone();
                            move || format!("todo-start-thread-{thread_id}")
                        })
                        .role(Role::Button)
                        .aria_label(format!("Work on this to-do: {title}"))
                        .cursor_pointer()
                        .h(px(26.))
                        .px(px(7.))
                        .rounded(px(8.))
                        .bg(content(0.045))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(10.8))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(content(0.68))
                        .hover(|s| {
                            s.bg(accent_color().opacity(if light { 0.1 } else { 0.15 }))
                                .text_color(accent_text())
                        })
                        .child(icon("play", 11.).text_color(content(0.5)))
                        .child(div().flex_1().truncate().child("Work on this"))
                        .child(icon("chevron-right", 11.).text_color(content(0.4)))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.flush(cx);
                            if this.dirty {
                                return;
                            }
                            if let Some(todo) =
                                this.todos.iter().find(|todo| todo.id == start_id).cloned()
                            {
                                this.error = None;
                                cx.emit(Event::StartThread {
                                    todo: Box::new(todo),
                                    worktree: false,
                                });
                            }
                        })),
                )
            })
            .with_animation(
                card_anim,
                Animation::new(Duration::from_millis(220)).with_easing(ease_out),
                move |el, t| el.relative().top(px(6. * (1. - t))).opacity(t),
            )
            .into_any_element()
    }

    pub(super) fn empty_state(&self, kind: EmptyState, cx: &mut Context<Self>) -> AnyElement {
        let light = is_light();
        let (glyph, title, body, action) = match kind {
            EmptyState::Loading => (
                "loader",
                "Loading to-dos…",
                "Reading your board from the local database.",
                "",
            ),
            EmptyState::Clear => (
                "check-circle-2",
                "A clear board",
                "Add a to-do below, or ask any agent or bot to create one for you. Drag cards across lanes as work moves.",
                "Add your first to-do",
            ),
            EmptyState::NoMatches => (
                "search",
                "No to-dos match",
                "Try another search or clear the project filter to see the whole board.",
                "Clear filters",
            ),
            EmptyState::NoProject => (
                "folder",
                "No to-dos in this project",
                "Switch back to all projects to see the rest of your board.",
                "Show all projects",
            ),
        };
        let action_label = action;
        let mut panel = div()
            .w_full()
            .max_w(px(520.))
            .rounded(px(20.))
            .border_1()
            .border_color(content(if light { 0.08 } else { 0.075 }))
            .bg(if light {
                floating_fill()
            } else {
                content(0.028)
            })
            .shadow(vec![
                gpui::BoxShadow::new(px(0.), px(12.), black(if light { 0.05 } else { 0.2 }))
                    .blur_radius(px(30.)),
            ])
            .px(px(28.))
            .py(px(28.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.))
            .text_align(gpui::TextAlign::Center)
            .child(
                div()
                    .size(px(52.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(16.))
                    .border_1()
                    .border_color(brand_cyan(if light { 0.26 } else { 0.34 }))
                    .bg(gpui::linear_gradient(
                        135.,
                        gpui::linear_color_stop(brand_cyan(if light { 0.14 } else { 0.2 }), 0.),
                        gpui::linear_color_stop(brand_azure(if light { 0.1 } else { 0.15 }), 1.),
                    ))
                    .child(icon(glyph, 23.).text_color(accent_text())),
            )
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(content(0.95))
                    .child(title),
            )
            .child(
                div()
                    .max_w(px(380.))
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(content(0.52))
                    .child(body),
            );
        if matches!(kind, EmptyState::Clear) {
            panel = panel.child(
                div()
                    .mt(px(2.))
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(px(6.))
                    .children(
                        [
                            "Ask an agent: add a to-do…",
                            "Share it from a thread or Bot",
                            "Open a thread from any card",
                        ]
                        .map(|tip| {
                            div()
                                .rounded_full()
                                .border_1()
                                .border_color(content(0.075))
                                .bg(content(0.035))
                                .px(px(8.))
                                .py(px(3.))
                                .text_size(px(10.5))
                                .text_color(content(0.5))
                                .child(tip)
                        }),
                    ),
            );
        }
        if !action_label.is_empty() {
            let (bg, ink) = primary_action(true);
            let kind_for_click = kind;
            panel = panel.child(
                div()
                    .id("todo-empty-action")
                    .debug_selector(|| "todo-empty-action".into())
                    .role(Role::Button)
                    .aria_label(action_label)
                    .tab_index(0)
                    .focus(crate::primitives::focus_ring)
                    .cursor_pointer()
                    .mt(px(4.))
                    .h(px(30.))
                    .px(px(14.))
                    .rounded(px(9.))
                    .bg(bg)
                    .text_color(ink)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .hover(move |s| s.bg(accent_color().opacity(0.88)))
                    .child(action_label)
                    .on_click(
                        cx.listener(move |this, _, window, cx| match kind_for_click {
                            EmptyState::Clear => {
                                window.focus(&this.quick_add.focus_handle(cx), cx);
                                cx.notify();
                            }
                            EmptyState::NoMatches => this.clear_filters(cx),
                            EmptyState::NoProject => {
                                this.filter_project = None;
                                this.clear_filters(cx);
                            }
                            EmptyState::Loading => {}
                        }),
                    ),
            );
        }
        div()
            .id("todo-empty")
            .debug_selector(|| "todo-empty".into())
            .flex_1()
            .min_h_0()
            .flex()
            .items_center()
            .justify_center()
            .px(px(24.))
            .pb(px(16.))
            .child(panel)
            .into_any_element()
    }

    pub(super) fn open_project_picker(
        &mut self,
        target: PickerTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.project_open.as_ref() == Some(&target) {
            self.project_open = None;
        } else {
            self.project_open = Some(target);
            self.project_query
                .update(cx, |input, cx| input.set_text(String::new(), cx));
            window.focus(&self.project_query.focus_handle(cx), cx);
        }
        cx.notify();
    }
}

#[derive(Clone, Copy)]
pub(super) enum EmptyState {
    Loading,
    Clear,
    NoMatches,
    NoProject,
}

impl Render for Todos {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.blurs_bound {
            self.blurs_bound = true;
            self._subscriptions.push(cx.on_blur(
                &self.title.focus_handle(cx),
                window,
                |this, _, cx| this.flush(cx),
            ));
            self._subscriptions.push(cx.on_blur(
                &self.body.focus_handle(cx),
                window,
                |this, _, cx| this.flush(cx),
            ));
            self._subscriptions.push(cx.on_blur(
                &self.tag.focus_handle(cx),
                window,
                |this, _, cx| this.add_tag(cx),
            ));
        }
        let viewport = window.viewport_size().width.as_f32();
        let compact = viewport < 980.;
        let query = self.query.read(cx).content.to_lowercase();
        let scoped: Vec<Todo> = self
            .todos
            .iter()
            .filter(|todo| match &self.filter_project {
                Some(filter) => todo.project.as_deref().is_some_and(|project| {
                    native_code_core::files::path_key(project)
                        == native_code_core::files::path_key(filter)
                }),
                None => true,
            })
            .cloned()
            .collect();
        let visible: Vec<Todo> = scoped
            .iter()
            .filter(|todo| todo.matches(&query))
            .cloned()
            .collect();
        let filtered = !query.trim().is_empty() || self.filter_project.is_some();
        let selected = self
            .selected
            .as_ref()
            .and_then(|id| self.todos.iter().find(|todo| &todo.id == id).cloned());
        let detail_width = if compact { 320. } else { 360. };
        let header = self.header(compact, &scoped, cx);
        let quick_add = self.quick_add_bar(cx);
        let error = self.error.clone();
        let body: AnyElement = if self.loading && self.todos.is_empty() {
            self.empty_state(EmptyState::Loading, cx)
        } else if self.todos.is_empty() && !filtered {
            self.empty_state(EmptyState::Clear, cx)
        } else if scoped.is_empty() && self.filter_project.is_some() {
            self.empty_state(EmptyState::NoProject, cx)
        } else if visible.is_empty() && !scoped.is_empty() {
            self.empty_state(EmptyState::NoMatches, cx)
        } else if visible.is_empty() {
            self.empty_state(EmptyState::Clear, cx)
        } else {
            self.board(&visible, filtered, cx)
        };
        let root = div()
            .id("todos-view")
            .debug_selector(|| "todos-view".into())
            .role(Role::Region)
            .aria_label("To-dos")
            .size_full()
            .min_h_0()
            .relative()
            .flex()
            .flex_col()
            .bg(pane_fill())
            .text_color(content(1.))
            .overflow_hidden()
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                let command =
                    event.keystroke.modifiers.platform || event.keystroke.modifiers.control;
                if key == "escape" {
                    if this.project_open.is_some() {
                        this.project_open = None;
                    } else if this.selected.is_some() {
                        this.close_detail(cx);
                    } else {
                        this.flush(cx);
                        if !this.dirty {
                            cx.emit(Event::Close);
                        }
                    }
                    cx.stop_propagation();
                    cx.notify();
                } else if command && key == "s" {
                    this.flush(cx);
                    cx.stop_propagation();
                } else if command && key == "n" {
                    window.focus(&this.quick_add.focus_handle(cx), cx);
                    cx.stop_propagation();
                } else if command && key == "f" {
                    window.focus(&this.query.focus_handle(cx), cx);
                    cx.stop_propagation();
                } else if key == "backspace"
                    && this.tag.focus_handle(cx).is_focused(window)
                    && this.tag.read(cx).content.is_empty()
                    && let Some(tag) = this
                        .todos
                        .iter()
                        .find(|todo| Some(&todo.id) == this.selected.as_ref())
                        .and_then(|todo| todo.tags.last().cloned())
                {
                    this.remove_tag(&tag, cx);
                }
            }))
            .child(header)
            .child(quick_add)
            .when_some(error, |d, error| d.child(self.error_banner(error, cx)))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .flex()
                    .child(body)
                    .when_some(selected, |d, todo| {
                        d.child(self.detail_drawer(&todo, detail_width, cx))
                    }),
            );
        root.when(self.project_open.is_some(), |d| {
            d.child(self.project_picker(cx))
        })
    }
}
