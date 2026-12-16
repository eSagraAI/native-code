//! Detail drawer and project picker for the To-dos board.
use super::super::*;
use super::*;
use crate::popover::{Anchor, popover};
use gpui::{
    AnyElement, ClipboardItem, FontWeight, MouseButton, Role, SharedString, div, prelude::*, px,
    rgb,
};
use native_code_core::todos::{Todo, TodoPriority, TodoStatus};

#[derive(Clone)]
enum ProjectChoice {
    CurrentProject,
    Clear,
    Path(String),
}

impl Todos {
    pub(super) fn project_mark(&self, path: &str, side: f32) -> AnyElement {
        crate::project_settings::project_icon(
            &self.appearances.get(path).cloned().unwrap_or_default(),
            &native_code_core::files::leaf_name(path),
            side,
        )
    }

    fn section_label(text: &'static str) -> gpui::Div {
        div()
            .text_size(px(10.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(content(0.42))
            .child(text)
    }

    pub(super) fn detail_drawer(
        &self,
        todo: &Todo,
        width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let light = is_light();
        let id = todo.id.clone();
        let tone = status_tone(todo.status);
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
        let project_label = todo
            .project
            .as_deref()
            .map(native_code_core::files::leaf_name)
            .unwrap_or_else(|| "No project".into());
        let copy_name = todo.title.clone();
        let delete_confirm = self.delete_confirm.as_deref() == Some(todo.id.as_str());
        let danger: gpui::Hsla = rgb(0xf87171).into();
        let danger_text: gpui::Hsla = if light { rgb(0xa11d24).into() } else { danger };

        let status_pills =
            div()
                .flex()
                .flex_wrap()
                .gap(px(5.))
                .children(TodoStatus::ALL.into_iter().map(|status| {
                    let active = todo.status == status;
                    let pill_tone = status_tone(status);
                    let target_id = id.clone();
                    div()
                        .id(SharedString::from(format!(
                            "todo-detail-status-{}-{}",
                            target_id,
                            status.id()
                        )))
                        .debug_selector(move || format!("todo-detail-status-{}", status.id()))
                        .role(Role::Button)
                        .aria_label(format!("Set status {}", status.label()))
                        .aria_selected(active)
                        .cursor_pointer()
                        .h(px(26.))
                        .px(px(9.))
                        .rounded_full()
                        .border_1()
                        .border_color(if active {
                            pill_tone.opacity(0.55)
                        } else {
                            content(0.08)
                        })
                        .bg(if active {
                            pill_tone.opacity(if light { 0.11 } else { 0.18 })
                        } else {
                            content(0.03)
                        })
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .text_size(px(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if active { pill_tone } else { content(0.6) })
                        .hover(move |s| {
                            s.border_color(pill_tone.opacity(0.5))
                                .bg(pill_tone.opacity(if light { 0.08 } else { 0.12 }))
                        })
                        .child(div().size(px(5.)).rounded_full().bg(pill_tone))
                        .child(status.label())
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_status(&target_id, status, cx)
                        }))
                }));

        let priority_pills =
            div()
                .flex()
                .flex_wrap()
                .gap(px(5.))
                .children(TodoPriority::ALL.into_iter().map(|priority| {
                    let active = todo.priority == priority;
                    let pill_tone = if priority == TodoPriority::None {
                        content(0.65)
                    } else {
                        priority_tone(priority)
                    };
                    let target_id = id.clone();
                    div()
                        .id(SharedString::from(format!(
                            "todo-detail-priority-{}-{}",
                            target_id,
                            priority.id()
                        )))
                        .debug_selector(move || format!("todo-detail-priority-{}", priority.id()))
                        .role(Role::Button)
                        .aria_label(format!("Set priority {}", priority.label()))
                        .aria_selected(active)
                        .cursor_pointer()
                        .h(px(24.))
                        .px(px(8.))
                        .rounded_full()
                        .border_1()
                        .border_color(if active {
                            pill_tone.opacity(0.55)
                        } else {
                            content(0.075)
                        })
                        .bg(if active {
                            pill_tone.opacity(if light { 0.11 } else { 0.17 })
                        } else {
                            gpui::transparent_black()
                        })
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if active { pill_tone } else { content(0.58) })
                        .hover(move |s| s.bg(pill_tone.opacity(if light { 0.08 } else { 0.12 })))
                        .child(div().size(px(5.)).rounded_full().bg(pill_tone))
                        .child(if priority == TodoPriority::None {
                            "None"
                        } else {
                            priority.label()
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_priority(&target_id, priority, cx)
                        }))
                }));

        let tags = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(5.))
            .children(todo.tags.iter().enumerate().map(|(ix, tag)| {
                let tag_text = tag.clone();
                let tag_id = tag.clone();
                div()
                    .h(px(24.))
                    .max_w(px(160.))
                    .flex()
                    .items_center()
                    .gap(px(3.))
                    .rounded(px(7.))
                    .bg(content(0.06))
                    .pl(px(7.))
                    .pr(px(3.))
                    .text_size(px(10.5))
                    .text_color(content(0.68))
                    .child(div().truncate().child(format!("#{tag_text}")))
                    .child(
                        div()
                            .id(("todo-detail-tag-remove", ix))
                            .debug_selector({
                                let tag_id = tag_id.clone();
                                move || format!("todo-detail-tag-remove-{tag_id}")
                            })
                            .role(Role::Button)
                            .aria_label(format!("Remove #{tag_text}"))
                            .cursor_pointer()
                            .size(px(17.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .hover(|s| s.bg(content(0.12)))
                            .child(icon("close", 9.).text_color(content(0.55)))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.remove_tag(&tag_id, cx)),
                            ),
                    )
            }))
            .when(todo.tags.len() < todos::MAX_TAGS, |d| {
                d.child(div().min_w(px(84.)).flex_1().child(self.tag.clone()))
            });

        let thread_section: AnyElement = if let Some((session, session_title, provider)) = linked {
            div()
                .rounded(px(12.))
                .border_1()
                .border_color(content(0.08))
                .bg(content(0.035))
                .p(px(10.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            provider
                                .as_deref()
                                .map(|provider| provider_glyph(provider, 15.))
                                .unwrap_or_else(|| {
                                    icon("message-square", 14.)
                                        .text_color(accent_text())
                                        .into_any_element()
                                }),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(1.))
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(content(0.42))
                                        .child("LINKED THREAD"),
                                )
                                .child(
                                    div()
                                        .debug_selector(|| "todo-detail-linked-title".into())
                                        .truncate()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(content(0.9))
                                        .child(session_title),
                                ),
                        ),
                )
                .child(
                    div()
                        .id("todo-detail-open-thread")
                        .debug_selector(|| "todo-detail-open-thread".into())
                        .role(Role::Button)
                        .aria_label("Open thread")
                        .cursor_pointer()
                        .h(px(28.))
                        .rounded(px(8.))
                        .bg(accent_color().opacity(if light { 0.1 } else { 0.15 }))
                        .border_1()
                        .border_color(accent_color().opacity(0.32))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(6.))
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(accent_text())
                        .hover(|s| s.bg(accent_color().opacity(0.22)))
                        .child(icon("message-square", 12.).text_color(accent_text()))
                        .child("Open thread")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.flush(cx);
                            if this.dirty {
                                return;
                            }
                            cx.emit(Event::OpenThread(session));
                        })),
                )
                .into_any_element()
        } else {
            let selected_id = id.clone();
            let worktree_on = self.worktree_thread;
            let (bg, ink) = primary_action(true);
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(11.5))
                        .line_height(px(17.))
                        .text_color(content(0.5))
                        .child(
                            "No thread yet. Work on this opens a new conversation in the To-do's project, with its title and details already in the prompt.",
                        ),
                )
                .child(
                    div()
                        .id("todo-detail-worktree")
                        .debug_selector(|| "todo-detail-worktree".into())
                        .role(Role::Button)
                        .aria_label(format!(
                            "Start in a new git worktree: {}",
                            if worktree_on { "on" } else { "off" }
                        ))
                        .aria_selected(worktree_on)
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(2.))
                        .py(px(3.))
                        .rounded_md()
                        .hover(|s| s.bg(content(0.05)))
                        .child(
                            div()
                                .size(px(16.))
                                .flex_shrink_0()
                                .rounded(px(5.))
                                .border_1()
                                .border_color(if worktree_on {
                                    accent_color()
                                } else {
                                    content(0.22)
                                })
                                .bg(if worktree_on {
                                    accent_color().opacity(0.2)
                                } else {
                                    gpui::transparent_black()
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(worktree_on, |d| {
                                    d.child(icon("check", 11.).text_color(accent_text()))
                                }),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(1.))
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(content(0.78))
                                        .child("Start in a new git worktree"),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .line_height(px(14.5))
                                        .text_color(content(0.42))
                                        .child("Isolated checkout when this project is a Git repository."),
                                ),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.worktree_thread = !this.worktree_thread;
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .id("todo-detail-start-thread")
                        .debug_selector(|| "todo-detail-start-thread".into())
                        .role(Role::Button)
                        .aria_label("Work on this: open a new thread")
                        .cursor_pointer()
                        .h(px(32.))
                        .rounded(px(9.))
                        .bg(bg)
                        .text_color(ink)
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(6.))
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .hover(move |s| s.bg(accent_color().opacity(0.88)))
                        .child(icon("play", 13.).text_color(ink))
                        .child("Work on this")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.flush(cx);
                            if this.dirty {
                                return;
                            }
                            if let Some(todo) =
                                this.todos.iter().find(|todo| todo.id == selected_id).cloned()
                            {
                                cx.emit(Event::StartThread {
                                    todo: Box::new(todo),
                                    worktree: this.worktree_thread,
                                });
                            }
                        })),
                )
                .into_any_element()
        };

        let header = div()
            .flex_shrink_0()
            .px(px(16.))
            .h(px(46.))
            .border_b_1()
            .border_color(content(0.07))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().size(px(7.)).rounded_full().bg(tone))
            .child(
                div()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tone)
                    .child(todo.status.label()),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(content(0.38))
                    .child(format!("· Updated {}", relative_time(todo.updated_at))),
            )
            .child(div().flex_1())
            .child(
                icon_button("todo-detail-copy", "Copy to-do", "response-copy").on_click(
                    cx.listener(|this, _, _, cx| {
                        this.flush(cx);
                        if let Some(todo) = this
                            .todos
                            .iter()
                            .find(|todo| Some(&todo.id) == this.selected.as_ref())
                        {
                            let text = this.markdown(todo);
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                        }
                    }),
                ),
            )
            .child(
                icon_button("todo-detail-close", "Close to-do", "close")
                    .debug_selector(|| "todo-detail-close".into())
                    .on_click(cx.listener(|this, _, _, cx| this.close_detail(cx))),
            );

        let scroll = div()
            .id("todo-detail-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(16.))
            .py(px(12.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(Self::section_label("TITLE"))
                    .child(
                        div()
                            .rounded(px(10.))
                            .border_1()
                            .border_color(content(0.085))
                            .bg(content(0.028))
                            .px(px(9.))
                            .py(px(7.))
                            .child(self.title.clone()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(Self::section_label("STATUS"))
                    .child(status_pills),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(Self::section_label("PRIORITY"))
                    .child(priority_pills),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(Self::section_label("PROJECT"))
                    .child(
                        div()
                            .id("todo-detail-project")
                            .debug_selector(|| "todo-detail-project".into())
                            .role(Role::Button)
                            .aria_label(format!("Project: {project_label}"))
                            .relative()
                            .cursor_pointer()
                            .h(px(30.))
                            .px(px(9.))
                            .rounded(px(9.))
                            .border_1()
                            .border_color(content(0.085))
                            .bg(content(0.028))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.78))
                            .hover(|s| s.bg(content(0.06)).border_color(content(0.16)))
                            .child(self.detail_project_anchor.probe())
                            .child(
                                todo.project
                                    .as_deref()
                                    .map(|path| self.project_mark(path, 13.))
                                    .unwrap_or_else(|| icon("folder", 13.).into_any_element()),
                            )
                            .child(div().min_w_0().flex_1().truncate().child(project_label))
                            .child(icon("chevron-down", 11.).text_color(content(0.4)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_project_picker(PickerTarget::Detail, window, cx)
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(Self::section_label("TAGS"))
                    .child(tags),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(Self::section_label("DETAILS"))
                    .child(
                        div()
                            .rounded(px(10.))
                            .border_1()
                            .border_color(content(0.085))
                            .bg(content(0.028))
                            .px(px(9.))
                            .py(px(8.))
                            .min_h(px(104.))
                            .child(self.body.clone()),
                    )
                    .child(div().text_size(px(10.5)).text_color(content(0.35)).child(
                        "Markdown checklists and notes are welcome. Changes save as you type.",
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(Self::section_label("THREAD"))
                    .child(thread_section),
            );

        let footer = div()
            .flex_shrink_0()
            .px(px(16.))
            .py(px(10.))
            .border_t_1()
            .border_color(content(0.07))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(10.5))
                    .text_color(content(0.38))
                    .child(icon("clock", 11.))
                    .child(format!("Created {}", relative_time(todo.created_at))),
            )
            .child(div().flex_1())
            .child(
                div()
                    .id("todo-detail-delete")
                    .debug_selector(|| "todo-detail-delete".into())
                    .role(Role::Button)
                    .aria_label(if delete_confirm {
                        format!("Confirm delete {copy_name}")
                    } else {
                        format!("Delete {copy_name}")
                    })
                    .cursor_pointer()
                    .h(px(28.))
                    .px(px(9.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(danger_text)
                    .when(delete_confirm, |d| {
                        d.bg(danger_text.opacity(if light { 0.12 } else { 0.18 }))
                            .border_1()
                            .border_color(danger_text.opacity(0.4))
                    })
                    .hover(|s| s.bg(danger_text.opacity(if light { 0.1 } else { 0.16 })))
                    .child(icon("trash", 12.).text_color(danger_text))
                    .child(if delete_confirm {
                        "Confirm delete"
                    } else {
                        "Delete"
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.delete(cx))),
            );

        div()
            .id("todo-detail")
            .debug_selector(|| "todo-detail".into())
            .role(Role::Region)
            .aria_label(format!("To-do details: {}", todo.title))
            .relative()
            .w(px(width))
            .h_full()
            .flex_shrink_0()
            .min_h_0()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(content(0.08))
            .bg(if light {
                floating_fill()
            } else {
                content(0.03)
            })
            .shadow(vec![
                gpui::BoxShadow::new(px(-8.), px(0.), black(if light { 0.05 } else { 0.22 }))
                    .blur_radius(px(24.)),
            ])
            .child(header)
            .child(scroll)
            .child(footer)
            .with_animation(
                SharedString::from(format!("todo-detail-enter-{}", todo.id)),
                Animation::new(Duration::from_millis(240)).with_easing(ease_out),
                move |el, t| el.relative().left(px(14. * (1. - t))).opacity(t),
            )
            .into_any_element()
    }

    pub(super) fn project_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(target) = self.project_open.clone() else {
            return div().into_any_element();
        };
        let slot = match target {
            PickerTarget::Filter => self.project_anchor.clone(),
            PickerTarget::QuickAdd => self.quick_project_anchor.clone(),
            PickerTarget::Detail => self.detail_project_anchor.clone(),
        };
        let query = self.project_query.read(cx).content.trim().to_lowercase();
        let light = is_light();
        let current_project =
            Some(self.cwd.clone()).filter(|cwd| native_code_core::notes::is_project(cwd));
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut push_row = |ix: usize,
                            label: String,
                            sub: String,
                            active: bool,
                            choice: ProjectChoice,
                            icon_path: &'static str,
                            mark: Option<AnyElement>,
                            cx: &mut Context<Self>| {
            let target = target.clone();
            let choice = choice.clone();
            rows.push(
                div()
                    .id(("todo-project-option", ix))
                    .debug_selector(move || format!("todo-project-option-{ix}"))
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .aria_selected(active)
                    .cursor_pointer()
                    .px(px(9.))
                    .py(px(7.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(active, |d| {
                        d.bg(accent_color().opacity(if light { 0.1 } else { 0.15 }))
                    })
                    .when(!active, |d| d.hover(|s| s.bg(content(0.06))))
                    .child(mark.unwrap_or_else(|| {
                        icon(icon_path, 14.)
                            .text_color(content(0.48))
                            .into_any_element()
                    }))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if active { accent_text() } else { content(0.88) })
                                    .child(label),
                            )
                            .when(!sub.is_empty(), |d| {
                                d.child(
                                    div()
                                        .truncate()
                                        .text_size(px(10.))
                                        .text_color(content(0.4))
                                        .child(sub),
                                )
                            }),
                    )
                    .when(active, |d| {
                        d.child(icon("check", 12.).text_color(accent_text()))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| match &choice {
                        ProjectChoice::CurrentProject => {
                            this.quick_project = None;
                            this.project_open = None;
                            cx.notify();
                        }
                        ProjectChoice::Clear => this.choose_project(None, target.clone(), cx),
                        ProjectChoice::Path(path) => {
                            this.choose_project(Some(path.clone()), target.clone(), cx)
                        }
                    }))
                    .into_any_element(),
            );
        };
        let mut ix = 0usize;
        match target {
            PickerTarget::Filter => {
                push_row(
                    ix,
                    "All projects".into(),
                    "Every project and unassigned work".into(),
                    self.filter_project.is_none(),
                    ProjectChoice::Clear,
                    "dashboard",
                    None,
                    cx,
                );
                ix += 1;
            }
            PickerTarget::QuickAdd => {
                let (label, sub) = match &current_project {
                    Some(path) => (
                        format!(
                            "Current project · {}",
                            native_code_core::files::leaf_name(path)
                        ),
                        path.clone(),
                    ),
                    None => ("Current project".into(), "Uses the active workspace".into()),
                };
                push_row(
                    ix,
                    label,
                    sub,
                    self.quick_project.is_none(),
                    ProjectChoice::CurrentProject,
                    "folder-open",
                    None,
                    cx,
                );
                ix += 1;
                push_row(
                    ix,
                    "No project".into(),
                    "General work, outside a project".into(),
                    matches!(self.quick_project, Some(None)),
                    ProjectChoice::Clear,
                    "folder",
                    None,
                    cx,
                );
                ix += 1;
            }
            PickerTarget::Detail => {
                let active = self
                    .selected
                    .as_ref()
                    .and_then(|id| self.todos.iter().find(|todo| &todo.id == id))
                    .is_none_or(|todo| todo.project.is_none());
                push_row(
                    ix,
                    "No project".into(),
                    "General work, outside a project".into(),
                    active,
                    ProjectChoice::Clear,
                    "folder",
                    None,
                    cx,
                );
                ix += 1;
            }
        }
        for path in self.project_candidates() {
            let name = native_code_core::files::leaf_name(&path);
            if !query.is_empty()
                && !name.to_lowercase().contains(&query)
                && !path.to_lowercase().contains(&query)
            {
                continue;
            }
            let active = match target {
                PickerTarget::Filter => self.filter_project.as_deref().is_some_and(|selected| {
                    native_code_core::files::path_key(selected)
                        == native_code_core::files::path_key(&path)
                }),
                PickerTarget::QuickAdd => match &self.quick_project {
                    Some(Some(selected)) => {
                        native_code_core::files::path_key(selected)
                            == native_code_core::files::path_key(&path)
                    }
                    None => self.effective_quick_project().is_some_and(|selected| {
                        native_code_core::files::path_key(&selected)
                            == native_code_core::files::path_key(&path)
                    }),
                    Some(None) => false,
                },
                PickerTarget::Detail => self
                    .selected
                    .as_ref()
                    .and_then(|id| self.todos.iter().find(|todo| &todo.id == id))
                    .and_then(|todo| todo.project.as_deref())
                    .is_some_and(|selected| {
                        native_code_core::files::path_key(selected)
                            == native_code_core::files::path_key(&path)
                    }),
            };
            push_row(
                ix,
                name,
                path.clone(),
                active,
                ProjectChoice::Path(path.clone()),
                "folder",
                Some(self.project_mark(&path, 14.)),
                cx,
            );
            ix += 1;
        }
        if rows.is_empty() {
            rows.push(
                div()
                    .px(px(9.))
                    .py(px(10.))
                    .text_size(px(11.5))
                    .text_color(content(0.45))
                    .child("No projects match")
                    .into_any_element(),
            );
        }
        let weak = cx.weak_entity();
        popover("todo-project-picker", Anchor::Slot(slot))
            .width(300.)
            .max_height(360.)
            .on_dismiss(move |_, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.project_open = None;
                    cx.notify();
                });
            })
            .child(
                div()
                    .p(px(8.))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .h(px(30.))
                            .px(px(8.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(content(0.085))
                            .bg(content(0.03))
                            .mb(px(4.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(icon("search", 12.).text_color(content(0.4)))
                            .child(div().flex_1().min_w_0().child(self.project_query.clone())),
                    )
                    .children(rows),
            )
            .into_any_element()
    }
}
