//! The compose surface: a panel over the reading pane with To/Cc/Bcc,
//! subject, body and attachments. Nothing leaves the device without the
//! explicit confirmation dialog `confirm_send` raises before `send`.
use super::*;
use gpui::{AnyElement, SharedString, div, prelude::*, px};
use native_code_core::email::{ComposeAttachment, ComposeInput};

/// The state of one open compose panel.
pub(crate) struct Compose {
    draft_id: Option<i64>,
    account_id: String,
    to: Entity<Input>,
    cc: Entity<Input>,
    bcc: Entity<Input>,
    subject: Entity<Input>,
    body: Entity<Input>,
    attachments: Vec<ComposeAttachment>,
    show_cc: bool,
    sending: bool,
    saving: bool,
    error: Option<String>,
}

fn field(
    cx: &mut Context<Email>,
    label: &'static str,
    placeholder: &'static str,
    text: &str,
    multiline: bool,
) -> Entity<Input> {
    cx.new(|cx| {
        let mut input = if multiline {
            Input::multiline_field(label, placeholder, cx)
        } else {
            Input::field(label, placeholder, content(0.35), cx)
        };
        input.set_font_size(13.);
        if multiline {
            input.set_min_height(180.);
            input.set_max_height(420.);
        }
        if !text.is_empty() {
            input.set_text(text.to_owned(), cx);
        }
        input
    })
}

impl Email {
    /// A blank compose for the selected account.
    pub(crate) fn new_message(&mut self, cx: &mut Context<Self>) {
        let account_id = self.account_id.clone().unwrap_or_default();
        self.open_compose(
            ComposeInput {
                account_id,
                ..Default::default()
            },
            None,
            cx,
        );
    }

    fn open_compose(&mut self, input: ComposeInput, draft_id: Option<i64>, cx: &mut Context<Self>) {
        let compose = Compose {
            draft_id,
            account_id: input.account_id.clone(),
            to: field(cx, "To", "name@example.com", &input.to, false),
            cc: field(cx, "Cc", "name@example.com", &input.cc, false),
            bcc: field(cx, "Bcc", "name@example.com", &input.bcc, false),
            subject: field(cx, "Subject", "Subject", &input.subject, false),
            body: field(cx, "Body", "Write the message…", &input.body, true),
            attachments: input.attachments.clone(),
            show_cc: !input.cc.is_empty() || !input.bcc.is_empty(),
            sending: false,
            saving: false,
            error: None,
        };
        self.compose = Some(compose);
        cx.notify();
    }

    pub(crate) fn close_compose(&mut self, cx: &mut Context<Self>) {
        self.compose = None;
        cx.notify();
    }

    /// Prefills a reply (or reply-all) from the open message.
    pub(crate) fn reply(&mut self, all: bool, cx: &mut Context<Self>) {
        let Some(id) = self.selected else {
            return;
        };
        let Some(service) = self.service() else {
            return;
        };
        if self.acting {
            return;
        }
        self.acting = true;
        let task = cx
            .background_executor()
            .spawn(async move { service.build_reply(id, all) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.acting = false;
                match result {
                    Ok(input) => this.open_compose(input, None, cx),
                    Err(error) => this.detail_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Prefills a forward from the open message.
    pub(crate) fn forward(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected else {
            return;
        };
        let Some(service) = self.service() else {
            return;
        };
        if self.acting {
            return;
        }
        self.acting = true;
        let task = cx
            .background_executor()
            .spawn(async move { service.build_forward(id) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.acting = false;
                match result {
                    Ok(input) => this.open_compose(input, None, cx),
                    Err(error) => this.detail_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Reopens a local draft in the composer.
    pub(crate) fn edit_draft(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected else {
            return;
        };
        let Some(service) = self.service() else {
            return;
        };
        if self.acting {
            return;
        }
        self.acting = true;
        let task = cx
            .background_executor()
            .spawn(async move { service.message(id) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.acting = false;
                match result {
                    Ok(Some(detail)) => {
                        let input = ComposeInput {
                            account_id: detail.summary.account_id.clone(),
                            to: detail.summary.to_addrs.join(", "),
                            cc: detail.cc_addrs.join(", "),
                            subject: detail.summary.subject.clone(),
                            body: detail.body_text.clone().unwrap_or_default(),
                            draft_id: Some(id),
                            ..Default::default()
                        };
                        this.open_compose(input, Some(id), cx);
                    }
                    Ok(None) => {
                        this.detail_error = Some("The draft is no longer available.".into())
                    }
                    Err(error) => this.detail_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn compose_input(&self, cx: &App) -> Option<ComposeInput> {
        let compose = self.compose.as_ref()?;
        Some(ComposeInput {
            account_id: compose.account_id.clone(),
            to: compose.to.read(cx).content.to_string(),
            cc: compose.cc.read(cx).content.to_string(),
            bcc: compose.bcc.read(cx).content.to_string(),
            subject: compose.subject.read(cx).content.to_string(),
            body: compose.body.read(cx).content.to_string(),
            draft_id: compose.draft_id,
            attachments: compose.attachments.clone(),
            ..Default::default()
        })
    }

    fn compose_busy(&self) -> bool {
        self.compose
            .as_ref()
            .is_some_and(|compose| compose.sending || compose.saving)
    }

    /// Saves the panel as a draft; nothing is sent.
    pub(crate) fn save_draft(&mut self, cx: &mut Context<Self>) {
        if self.compose_busy() {
            return;
        }
        let Some(input) = self.compose_input(cx) else {
            return;
        };
        let Some(service) = self.service() else {
            return;
        };
        if let Some(compose) = self.compose.as_mut() {
            compose.saving = true;
            compose.error = None;
        }
        let task = cx
            .background_executor()
            .spawn(async move { service.save_draft(&input) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(compose) = this.compose.as_mut() {
                    compose.saving = false;
                }
                match result {
                    Ok(_) => {
                        this.compose = None;
                        this.notice = Some("Draft saved.".into());
                        this.refresh(cx);
                    }
                    Err(error) => {
                        if let Some(compose) = this.compose.as_mut() {
                            compose.error = Some(error);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Asks once, clearly, before anything is sent.
    pub(crate) fn confirm_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.compose_busy() {
            return;
        }
        let Some(input) = self.compose_input(cx) else {
            return;
        };
        if input.to.trim().is_empty() && input.cc.trim().is_empty() && input.bcc.trim().is_empty() {
            if let Some(compose) = self.compose.as_mut() {
                compose.error = Some("Add at least one recipient before sending.".into());
            }
            cx.notify();
            return;
        }
        let detail = format!(
            "To: {}\nSubject: {}\n\nThe message leaves this device now.",
            input.to, input.subject
        );
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            "Send this message?",
            Some(&detail),
            &["Send", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if !matches!(answer.await, Ok(0)) {
                return;
            }
            let _ = this.update(cx, |this, cx| this.send(input, cx));
        })
        .detach();
    }

    /// Sends over SMTP; only ever reached through `confirm_send`.
    fn send(&mut self, input: ComposeInput, cx: &mut Context<Self>) {
        let Some(service) = self.service() else {
            return;
        };
        if let Some(compose) = self.compose.as_mut() {
            compose.sending = true;
            compose.error = None;
        }
        let task = cx
            .background_executor()
            .spawn(async move { service.send(&input) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(compose) = this.compose.as_mut() {
                    compose.sending = false;
                }
                match result {
                    Ok(()) => {
                        this.compose = None;
                        this.notice = Some("Message sent.".into());
                        this.refresh(cx);
                    }
                    Err(error) => {
                        if let Some(compose) = this.compose.as_mut() {
                            compose.error = Some(error);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Opens the file picker and attaches what the user picks.
    pub(crate) fn attach_files(&mut self, cx: &mut Context<Self>) {
        if self.compose_busy() {
            return;
        }
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach files".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await {
                let _ = this.update(cx, |this, cx| {
                    if let Some(compose) = this.compose.as_mut() {
                        for path in paths {
                            let filename = path
                                .file_name()
                                .map(|name| name.to_string_lossy().into_owned())
                                .unwrap_or_else(|| "attachment".into());
                            compose.attachments.push(ComposeAttachment {
                                path: path.to_string_lossy().into_owned(),
                                filename,
                            });
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn remove_attachment(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(compose) = self.compose.as_mut()
            && index < compose.attachments.len()
        {
            compose.attachments.remove(index);
        }
        cx.notify();
    }
}

/// One labelled row of the compose form.
fn form_row(label: &'static str, input: Entity<Input>) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .border_b_1()
        .border_color(content(0.07))
        .py(px(6.))
        .child(
            div()
                .w(px(52.))
                .flex_shrink_0()
                .text_size(px(12.))
                .text_color(content(0.45))
                .child(label),
        )
        .child(div().flex_1().min_w_0().child(input))
        .into_any_element()
}

/// The compose panel, drawn over the reading pane.
pub(crate) fn compose_view(email: &mut Email, cx: &mut Context<Email>) -> AnyElement {
    let Some(compose) = email.compose.as_ref() else {
        return div().into_any_element();
    };
    let title = if compose.draft_id.is_some() {
        "Edit draft"
    } else {
        "New message"
    };
    let account_label = email
        .accounts
        .iter()
        .find(|status| status.account.id == compose.account_id)
        .map(|status| status.account.address.clone())
        .unwrap_or_else(|| compose.account_id.clone());
    let busy = compose.sending || compose.saving;
    let to = compose.to.clone();
    let cc = compose.cc.clone();
    let bcc = compose.bcc.clone();
    let subject = compose.subject.clone();
    let body = compose.body.clone();
    let show_cc = compose.show_cc;
    let attachments = compose.attachments.clone();
    let error = compose.error.clone();
    let sending = compose.sending;
    let saving = compose.saving;
    div()
        .absolute()
        .inset_0()
        .bg(pane_fill())
        .flex()
        .flex_col()
        .child(
            div()
                .h(px(44.))
                .px(px(16.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(8.))
                .border_b_1()
                .border_color(content(0.07))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(14.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(content(0.45))
                        .child(account_label),
                )
                .child(
                    div()
                        .id("email-compose-close")
                        .role(gpui::Role::Button)
                        .aria_label("Close compose")
                        .size(px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.))
                        .text_color(content(0.6))
                        .cursor_pointer()
                        .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
                        .child(icon("close", 14.))
                        .on_click(cx.listener(|this, _, _, cx| this.close_compose(cx))),
                ),
        )
        .child(
            div()
                .id("email-compose-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(16.))
                .py(px(10.))
                .flex()
                .flex_col()
                .child(form_row("To", to))
                .when(!show_cc, |d| {
                    d.child(
                        div()
                            .id("email-compose-cc-toggle")
                            .role(gpui::Role::Button)
                            .aria_label("Show Cc and Bcc")
                            .py(px(4.))
                            .text_size(px(12.))
                            .text_color(accent_color())
                            .cursor_pointer()
                            .child("Show Cc/Bcc")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(compose) = this.compose.as_mut() {
                                    compose.show_cc = true;
                                }
                                cx.notify();
                            })),
                    )
                })
                .when(show_cc, |d| {
                    d.child(form_row("Cc", cc)).child(form_row("Bcc", bcc))
                })
                .child(form_row("Subject", subject))
                .child(div().py(px(8.)).flex_1().child(body))
                .when(!attachments.is_empty(), |d| {
                    d.child(div().flex().flex_wrap().gap(px(6.)).pb(px(8.)).children(
                        attachments.iter().enumerate().map(|(index, attachment)| {
                            let name = attachment.filename.clone();
                            div()
                                .id(SharedString::from(format!("email-attachment-{index}")))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(content(0.1))
                                .px(px(8.))
                                .py(px(3.))
                                .text_size(px(12.))
                                .text_color(content(0.7))
                                .child(icon("file", 12.))
                                .child(name)
                                .child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "email-attachment-remove-{index}"
                                        )))
                                        .role(gpui::Role::Button)
                                        .aria_label("Remove attachment")
                                        .text_color(content(0.4))
                                        .cursor_pointer()
                                        .hover(|s| s.text_color(content(1.)))
                                        .child(icon("x", 12.))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.remove_attachment(index, cx)
                                        })),
                                )
                        }),
                    ))
                })
                .when_some(error, |d, error| {
                    d.child(
                        div()
                            .py(px(6.))
                            .text_size(px(12.))
                            .text_color(status_fail())
                            .child(error),
                    )
                }),
        )
        .child(
            div()
                .h(px(52.))
                .px(px(16.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(8.))
                .border_t_1()
                .border_color(content(0.07))
                .child(
                    div()
                        .id("email-compose-attach")
                        .role(gpui::Role::Button)
                        .aria_label("Attach files")
                        .h(px(30.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .rounded(px(6.))
                        .text_size(px(12.))
                        .text_color(content(0.7))
                        .when(!busy, |d| d.cursor_pointer().hover(|s| s.bg(content(0.07))))
                        .child(icon("mono-attach", 14.))
                        .child("Attach")
                        .on_click(cx.listener(|this, _, _, cx| this.attach_files(cx))),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .id("email-compose-save")
                        .role(gpui::Role::Button)
                        .aria_label("Save draft")
                        .h(px(30.))
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(content(0.12))
                        .text_size(px(12.))
                        .text_color(content(0.7))
                        .when(!busy, |d| d.cursor_pointer().hover(|s| s.bg(content(0.07))))
                        .child(if saving { "Saving…" } else { "Save draft" })
                        .on_click(cx.listener(|this, _, _, cx| this.save_draft(cx))),
                )
                .child(
                    div()
                        .id("email-compose-send")
                        .role(gpui::Role::Button)
                        .aria_label("Send")
                        .h(px(30.))
                        .px(px(14.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .rounded(px(6.))
                        .bg(content(0.92))
                        .text_size(px(12.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(shell_fill())
                        .when(!busy, |d| d.cursor_pointer().hover(|s| s.bg(content(0.8))))
                        .when(busy, |d| d.opacity(0.5))
                        .child(icon("send", 13.))
                        .child(if sending { "Sending…" } else { "Send" })
                        .on_click(cx.listener(|this, _, window, cx| this.confirm_send(window, cx))),
                ),
        )
        .into_any_element()
}
