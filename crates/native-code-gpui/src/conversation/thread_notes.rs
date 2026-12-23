//! The compact, monochrome "Thread notes" panel above the composer. Notes are
//! short user-fixed decisions/facts persisted per session and independent of a
//! Bot's memory; the store methods live in `native_code_core::store`.
use super::*;

impl Conversation {
    /// Toggles the panel and refreshes notes from the store when opening.
    fn toggle_thread_notes(&mut self, cx: &mut Context<Self>) {
        self.thread_notes_open = !self.thread_notes_open;
        if self.thread_notes_open {
            self.reload_thread_notes(cx);
        }
        cx.notify();
    }

    pub(crate) fn reload_thread_notes(&mut self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let session = self.summary.id;
        let work = cx
            .background_executor()
            .spawn(async move { locked(&store)?.thread_notes(session) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(notes) => {
                        this.thread_notes = notes;
                        this.thread_notes_error = None;
                    }
                    Err(error) => this.thread_notes_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_thread_note_editor(
        &mut self,
        edit: Option<String>,
        initial: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field = cx.new(|cx| {
            let mut field = input::Input::field(
                "Thread note",
                "Decision, fact or gotcha for this thread",
                content(0.35),
                cx,
            );
            field.set_text(initial, cx);
            field
        });
        let sub = cx.subscribe(&field, |this, _, _: &input::Submitted, cx| {
            this.save_thread_note(cx)
        });
        self.thread_notes_field = Some(field.clone());
        self._thread_notes_sub = Some(sub);
        self.thread_notes_edit = Some(edit.unwrap_or_default());
        self.thread_notes_error = None;
        window.focus(&field.focus_handle(cx), cx);
        cx.notify();
    }

    fn close_thread_note_editor(&mut self, cx: &mut Context<Self>) {
        self.thread_notes_field = None;
        self._thread_notes_sub = None;
        self.thread_notes_edit = None;
        self.thread_notes_error = None;
        cx.notify();
    }

    fn save_thread_note(&mut self, cx: &mut Context<Self>) {
        let Some(field) = self.thread_notes_field.clone() else {
            return;
        };
        let text = field.read(cx).content.trim().to_string();
        if text.is_empty() {
            self.thread_notes_error = Some("Write a short note first".into());
            cx.notify();
            return;
        }
        let edit = self.thread_notes_edit.clone();
        let store = self.store.clone();
        let session = self.summary.id;
        let work = cx.background_executor().spawn(async move {
            let guard = locked(&store)?;
            match edit.as_deref() {
                Some(id) if !id.is_empty() => {
                    guard.update_thread_note(session, id, &text)?;
                }
                _ => {
                    guard.add_thread_note(session, &text)?;
                }
            }
            guard.thread_notes(session)
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(notes) => {
                        this.thread_notes = notes;
                        this.thread_notes_field = None;
                        this._thread_notes_sub = None;
                        this.thread_notes_edit = None;
                        this.thread_notes_error = None;
                    }
                    Err(error) => this.thread_notes_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn delete_thread_note(&mut self, id: String, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let session = self.summary.id;
        let work = cx.background_executor().spawn(async move {
            let guard = locked(&store)?;
            guard.delete_thread_note(session, &id)?;
            guard.thread_notes(session)
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(notes) => {
                        this.thread_notes = notes;
                        this.thread_notes_error = None;
                    }
                    Err(error) => this.thread_notes_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn icon_action(
        selector: String,
        label: String,
        path: &'static str,
    ) -> gpui::Stateful<gpui::Div> {
        let debug = selector.clone();
        div()
            .id(SharedString::from(selector))
            .debug_selector(move || debug.clone())
            .role(Role::Button)
            .aria_label(label)
            .tab_index(0)
            .cursor_pointer()
            .size(px(22.))
            .rounded_md()
            .flex()
            .items_center()
            .justify_center()
            .text_color(content(0.4))
            .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
            .child(icon(path, 12.))
    }

    /// The collapsible thread-notes card, always available above the composer.
    pub(super) fn thread_notes_card(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.thread_notes_open;
        let notes = self.thread_notes.clone();
        let count = notes.len();
        let header = div()
            .id("thread-notes-toggle")
            .debug_selector(|| "thread-notes-toggle".into())
            .role(Role::Button)
            .aria_label(if open {
                "Collapse thread notes"
            } else {
                "Expand thread notes"
            })
            .aria_expanded(open)
            .tab_index(0)
            .focus(crate::primitives::focus_ring)
            .cursor_pointer()
            .flex()
            .items_center()
            .gap(px(7.))
            .py(px(1.))
            .child(icon("list-bullet", 13.).text_color(content(0.5)))
            .child(
                div()
                    .text_size(px(11.5))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(content(0.72))
                    .child("Thread notes"),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(content(0.4))
                    .child(count.to_string()),
            )
            .child(div().flex_1())
            .child(
                icon(if open { "chevron-up" } else { "chevron-down" }, 12.)
                    .text_color(content(0.4)),
            )
            .on_click(cx.listener(|this, _, _, cx| this.toggle_thread_notes(cx)))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    this.toggle_thread_notes(cx);
                }
            }));
        let mut card = div()
            .id("thread-notes-panel")
            .debug_selector(|| "thread-notes-panel".into())
            .mb(px(6.))
            .px(px(11.))
            .py(px(8.))
            .rounded(px(12.))
            .border_1()
            .border_color(content(0.09))
            .bg(composer_fill())
            .role(Role::Group)
            .aria_label(format!("Thread notes ({count})"))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(header);
        if !open {
            return card.into_any_element();
        }
        if notes.is_empty() && self.thread_notes_edit.is_none() {
            card = card.child(
                div()
                    .text_size(px(11.))
                    .line_height(px(16.))
                    .text_color(content(0.42))
                    .child("No notes yet. Fix a decision or fact for this thread."),
            );
        }
        for (index, note) in notes.iter().enumerate() {
            let edit_id = note.id.clone();
            let edit_text = note.text.clone();
            let delete_id = note.id.clone();
            let edit_selector = format!("thread-notes-edit-{index}");
            let delete_selector = format!("thread-notes-delete-{index}");
            let row = div()
                .id(("thread-notes-row", index))
                .debug_selector(move || format!("thread-notes-row-{index}"))
                .group("thread-note")
                .flex()
                .items_start()
                .gap(px(6.))
                .px(px(2.))
                .py(px(2.))
                .rounded_md()
                .hover(|s| s.bg(content(0.04)))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .text_size(px(11.5))
                        .line_height(px(17.))
                        .text_color(content(0.82))
                        .child(note.text.clone()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .opacity(0.)
                        .group_hover("thread-note", |s| s.opacity(1.))
                        .child(
                            Self::icon_action(
                                edit_selector,
                                "Edit thread note".into(),
                                "pencil-edit",
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.open_thread_note_editor(
                                        Some(edit_id.clone()),
                                        edit_text.clone(),
                                        window,
                                        cx,
                                    );
                                },
                            )),
                        )
                        .child(
                            Self::icon_action(
                                delete_selector,
                                "Delete thread note".into(),
                                "trash",
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.delete_thread_note(delete_id.clone(), cx);
                                },
                            )),
                        ),
                );
            card = card.child(row);
        }
        if let Some(field) = self.thread_notes_field.clone() {
            let editing = self
                .thread_notes_edit
                .as_deref()
                .is_some_and(|id| !id.is_empty());
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded_md()
                    .border_1()
                    .border_color(content(0.12))
                    .bg(content(0.03))
                    .px(px(8.))
                    .py(px(4.))
                    .child(div().flex_1().min_w_0().text_size(px(11.5)).child(field))
                    .child(
                        div()
                            .id("thread-notes-save")
                            .debug_selector(|| "thread-notes-save".into())
                            .role(Role::Button)
                            .aria_label("Save thread note")
                            .tab_index(0)
                            .cursor_pointer()
                            .px(px(7.))
                            .py(px(3.))
                            .rounded_md()
                            .bg(content(0.1))
                            .text_size(px(10.5))
                            .text_color(content(0.85))
                            .hover(|s| s.bg(content(0.16)).text_color(content(1.)))
                            .child(if editing { "Save" } else { "Add" })
                            .on_click(cx.listener(|this, _, _, cx| this.save_thread_note(cx))),
                    )
                    .child(
                        div()
                            .id("thread-notes-cancel")
                            .debug_selector(|| "thread-notes-cancel".into())
                            .role(Role::Button)
                            .aria_label("Cancel thread note")
                            .tab_index(0)
                            .cursor_pointer()
                            .size(px(22.))
                            .rounded_md()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(content(0.45))
                            .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
                            .child(icon("close", 11.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_thread_note_editor(cx);
                            })),
                    ),
            );
        } else {
            card = card.child(
                div()
                    .id("thread-notes-add")
                    .debug_selector(|| "thread-notes-add".into())
                    .role(Role::Button)
                    .aria_label("Add thread note")
                    .tab_index(0)
                    .cursor_pointer()
                    .self_start()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .px(px(4.))
                    .py(px(2.))
                    .rounded_md()
                    .text_size(px(10.5))
                    .text_color(content(0.55))
                    .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
                    .child(icon("plus", 11.))
                    .child("Add note")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_thread_note_editor(None, String::new(), window, cx);
                    })),
            );
        }
        if let Some(error) = self.thread_notes_error.clone() {
            card = card.child(
                div()
                    .text_size(px(10.5))
                    .line_height(px(14.))
                    .text_color(content(0.55))
                    .child(error),
            );
        }
        let _ = window;
        card.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext};
    use native_code_core::store::Store;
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

    fn wait_for<T>(
        cx: &mut TestAppContext,
        visual: &mut VisualTestContext,
        mut check: impl FnMut(&mut TestAppContext) -> Option<T>,
    ) -> T {
        for _ in 0..80 {
            cx.run_until_parked();
            if let Some(value) = check(cx) {
                return value;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        visual.refresh().unwrap();
        check(cx).expect("condition did not settle")
    }

    #[gpui::test]
    fn thread_notes_panel_adds_edits_and_deletes_notes(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_reduce_motion(true);
            input::bind(cx);
            crate::popover::bind(cx);
        });
        let store = Arc::new(Mutex::new(Store::open(Path::new(":memory:")).unwrap()));
        let summary = locked(&store)
            .unwrap()
            .create("codex", "/work/thread-notes-panel")
            .unwrap();
        let session = summary.id;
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
        visual.run_until_parked();
        visual.refresh().unwrap();
        // The discreet panel is always present but collapsed by default.
        assert!(visual.debug_bounds("thread-notes-panel").is_some());
        assert!(visual.debug_bounds("thread-notes-add").is_none());
        click(visual, "thread-notes-toggle");
        assert!(visual.debug_bounds("thread-notes-add").is_some());
        click(visual, "thread-notes-add");
        window
            .update(visual, |view, window, cx| {
                let field = view.thread_notes_field.clone().unwrap();
                window.focus(&field.focus_handle(cx), cx);
            })
            .unwrap();
        visual.simulate_input("Always keep the public API stable");
        visual.simulate_keystrokes("enter");
        let notes = wait_for(cx, visual, |_| {
            let notes = locked(&store).unwrap().thread_notes(session).unwrap();
            (!notes.is_empty()).then_some(notes)
        });
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].text, "Always keep the public API stable");
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("thread-notes-row-0").is_some());

        // Edit through the panel row action.
        click(visual, "thread-notes-edit-0");
        window
            .update(visual, |view, _, cx| {
                let field = view.thread_notes_field.clone().unwrap();
                field.update(cx, |field, cx| {
                    field.set_text(
                        "Always keep the public API stable and documented".to_string(),
                        cx,
                    )
                });
            })
            .unwrap();
        click(visual, "thread-notes-save");
        let notes = wait_for(cx, visual, |_| {
            let notes = locked(&store).unwrap().thread_notes(session).unwrap();
            (notes
                .first()
                .is_some_and(|note| note.text.ends_with("documented")))
            .then_some(notes)
        });
        assert_eq!(notes.len(), 1);
        assert_eq!(
            notes[0].text,
            "Always keep the public API stable and documented"
        );

        // Delete through the panel row action.
        click(visual, "thread-notes-delete-0");
        wait_for(cx, visual, |_| {
            locked(&store)
                .unwrap()
                .thread_notes(session)
                .unwrap()
                .is_empty()
                .then_some(())
        });
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("thread-notes-row-0").is_none());
    }
}
