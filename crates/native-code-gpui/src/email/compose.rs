//! The compose surface: a floating sheet over the Email view with To/Cc/Bcc,
//! subject, body and attachments. Nothing leaves the device without the
//! explicit confirmation dialog `confirm_send` raises before `send`.
use super::*;
use gpui::{AnyElement, FontWeight, Role, SharedString, div, prelude::*, px};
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
    /// The inline "Send this message?" confirmation sheet is open.
    pub(crate) confirming: bool,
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
            input.set_min_height(200.);
            input.set_max_height(460.);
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
            confirming: false,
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
                    Err(error) => this.error = Some(error),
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
                    Err(error) => this.error = Some(error),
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
                    Ok(None) => this.error = Some("The draft is no longer available.".into()),
                    Err(error) => this.error = Some(error),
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

    /// Validates the recipient and opens the inline approval sheet. Nothing
    /// leaves the device until the user presses "Send now". This mirrors
    /// OpenBot's send-approval card: recipients, subject and body are shown
    /// at the point of risk before the message is sent.
    pub(crate) fn confirm_send(&mut self, cx: &mut Context<Self>) {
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
        if let Some(compose) = self.compose.as_mut() {
            compose.error = None;
            compose.confirming = true;
        }
        cx.notify();
    }

    /// Backs out of the send confirmation without sending.
    fn cancel_send(&mut self, cx: &mut Context<Self>) {
        if let Some(compose) = self.compose.as_mut() {
            compose.confirming = false;
        }
        cx.notify();
    }

    /// The only path that actually sends: reached from the explicit
    /// "Send now" button of the confirmation sheet.
    fn send_confirmed(&mut self, cx: &mut Context<Self>) {
        if self.compose_busy() {
            return;
        }
        let Some(input) = self.compose_input(cx) else {
            return;
        };
        if let Some(compose) = self.compose.as_mut() {
            compose.confirming = false;
        }
        self.send(input, cx);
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
        .gap(px(10.))
        .border_b_1()
        .border_color(content(0.06))
        .py(px(8.))
        .child(
            div()
                .w(px(64.))
                .flex_shrink_0()
                .text_size(px(11.5))
                .line_height(px(16.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(content(0.42))
                .child(label),
        )
        .child(div().flex_1().min_w_0().child(input))
        .into_any_element()
}

/// The compose panel, drawn over the Email view as a focused sheet.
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
    let confirming = compose.confirming;
    let from_label = account_label.clone();
    let confirm_overlay: Option<AnyElement> = if confirming {
        let to = compose.to.read(cx).content.to_string();
        let cc = compose.cc.read(cx).content.to_string();
        let bcc = compose.bcc.read(cx).content.to_string();
        let subject = compose.subject.read(cx).content.to_string();
        let body = compose.body.read(cx).content.to_string();
        let body_preview: String = body.chars().take(600).collect();
        let line = |label: &'static str, value: String| -> AnyElement {
            let shown = if value.trim().is_empty() {
                "(none)".to_owned()
            } else {
                value
            };
            div()
                .flex()
                .items_start()
                .gap(px(12.))
                .child(
                    div()
                        .w(px(52.))
                        .flex_shrink_0()
                        .pt(px(1.))
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(content(0.42))
                        .child(label),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .text_color(content(0.9))
                        .whitespace_normal()
                        .child(shown),
                )
                .into_any_element()
        };
        let mut rows: Vec<AnyElement> = vec![line("From", from_label)];
        rows.push(line("To", to));
        if !cc.trim().is_empty() {
            rows.push(line("Cc", cc));
        }
        if !bcc.trim().is_empty() {
            rows.push(line("Bcc", bcc));
        }
        rows.push(line("Subject", subject));
        Some(
            div()
                .debug_selector(|| "email-compose-confirm".into())
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .bg(pane_fill())
                .child(
                    div()
                        .h(px(56.))
                        .px(px(20.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .border_b_1()
                        .border_color(content(0.07))
                        .child(
                            div()
                                .size(px(28.))
                                .flex_shrink_0()
                                .rounded(px(8.))
                                .bg(content(0.06))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon("send", 14.).text_color(content(0.75))),
                        )
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(content(0.95))
                                .child("Send this message?"),
                        ),
                )
                .child(
                    div()
                        .id("email-compose-confirm-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .px(px(20.))
                        .py(px(16.))
                        .flex()
                        .flex_col()
                        .gap(px(14.))
                        .children(rows)
                        .child(
                            div()
                                .rounded(px(10.))
                                .border_1()
                                .border_color(content(0.07))
                                .bg(content(0.03))
                                .px(px(12.))
                                .py(px(10.))
                                .max_h(px(220.))
                                .overflow_hidden()
                                .text_size(px(12.))
                                .line_height(px(18.))
                                .text_color(content(0.68))
                                .whitespace_normal()
                                .child(if body_preview.trim().is_empty() {
                                    "(empty body)".to_owned()
                                } else {
                                    body_preview
                                }),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .line_height(px(16.))
                                .text_color(content(0.45))
                                .child("The message leaves this device now. This can't be undone."),
                        ),
                )
                .child(
                    div()
                        .h(px(60.))
                        .px(px(20.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.))
                        .border_t_1()
                        .border_color(content(0.07))
                        .child(
                            super::ui::small_button(
                                "email-compose-confirm-cancel",
                                "Back",
                                None,
                                false,
                            )
                            .h(px(32.))
                            .border_color(gpui::transparent_black())
                            .bg(content(0.06))
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_send(cx))),
                        )
                        .child(
                            super::ui::small_button(
                                "email-compose-confirm-send",
                                "Send now",
                                Some("send"),
                                true,
                            )
                            .debug_selector(|| "email-compose-confirm-send".into())
                            .h(px(32.))
                            .px(px(15.))
                            .on_click(cx.listener(|this, _, _, cx| this.send_confirmed(cx))),
                        ),
                )
                .into_any_element(),
        )
    } else {
        None
    };
    div()
        .debug_selector(|| "email-compose-panel".into())
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(black(0.4))
        .p(px(20.))
        .child(
            div()
                .debug_selector(|| "email-compose-card".into())
                .w_full()
                .max_w(px(760.))
                .h_full()
                .max_h(px(720.))
                .rounded(px(16.))
                .border_1()
                .border_color(content(0.1))
                .relative()
                .bg(pane_fill())
                .overflow_hidden()
                .flex()
                .flex_col()
                .shadow(vec![
                    gpui::BoxShadow::new(px(0.), px(18.), black(0.38)).blur_radius(px(44.)),
                ])
                .child(
                    div()
                        .h(px(56.))
                        .px(px(20.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .border_b_1()
                        .border_color(content(0.07))
                        .child(
                            div()
                                .size(px(28.))
                                .flex_shrink_0()
                                .rounded(px(8.))
                                .bg(content(0.06))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon("pencil-edit", 14.).text_color(content(0.7))),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(content(0.95))
                                .child(title),
                        )
                        .child(
                            div()
                                .max_w(px(240.))
                                .truncate()
                                .h(px(22.))
                                .px(px(8.))
                                .rounded_full()
                                .bg(content(0.04))
                                .flex()
                                .items_center()
                                .text_size(px(11.))
                                .text_color(content(0.45))
                                .child(account_label),
                        )
                        .child(
                            super::ui::icon_action(
                                "email-compose-close",
                                "Close compose",
                                "close",
                                false,
                            )
                            .debug_selector(|| "email-compose-close".into())
                            .size(px(28.))
                            .border_color(gpui::transparent_black())
                            .bg(gpui::transparent_black())
                            .on_click(cx.listener(|this, _, _, cx| this.close_compose(cx))),
                        ),
                )
                .child(
                    div()
                        .id("email-compose-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .px(px(20.))
                        .pt(px(6.))
                        .pb(px(10.))
                        .flex()
                        .flex_col()
                        .child(form_row("To", to))
                        .when(!show_cc, |d| {
                            d.child(
                                div()
                                    .id("email-compose-cc-toggle")
                                    .role(Role::Button)
                                    .aria_label("Show Cc and Bcc")
                                    .tab_index(0)
                                    .focus_visible(crate::primitives::focus_ring)
                                    .self_start()
                                    .py(px(6.))
                                    .px(px(2.))
                                    .rounded(px(5.))
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(accent_color())
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(content(1.)))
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
                        .child(div().py(px(12.)).flex_1().flex().child(body))
                        .when(!attachments.is_empty(), |d| {
                            d.child(div().flex().flex_wrap().gap(px(8.)).pb(px(8.)).children(
                                attachments.iter().enumerate().map(|(index, attachment)| {
                                    let name = attachment.filename.clone();
                                    let remove_label = "Remove attachment";
                                    div()
                                        .id(SharedString::from(format!("email-attachment-{index}")))
                                        .flex()
                                        .items_center()
                                        .gap(px(7.))
                                        .h(px(32.))
                                        .pl(px(9.))
                                        .pr(px(5.))
                                        .rounded(px(9.))
                                        .border_1()
                                        .border_color(content(0.08))
                                        .bg(content(0.03))
                                        .text_size(px(12.))
                                        .text_color(content(0.75))
                                        .child(icon("file", 13.).text_color(content(0.5)))
                                        .child(div().max_w(px(220.)).truncate().child(name))
                                        .child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "email-attachment-remove-{index}"
                                                )))
                                                .role(Role::Button)
                                                .aria_label(remove_label)
                                                .tab_index(0)
                                                .focus_visible(crate::primitives::focus_ring)
                                                .size(px(22.))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .rounded(px(6.))
                                                .text_color(content(0.42))
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    s.bg(content(0.08)).text_color(content(1.))
                                                })
                                                .tooltip(super::ui::tooltip(remove_label))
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
                                    .py(px(8.))
                                    .flex()
                                    .items_center()
                                    .gap(px(7.))
                                    .text_size(px(12.))
                                    .text_color(status_fail())
                                    .child(icon("alert-circle", 13.))
                                    .child(error),
                            )
                        }),
                )
                .child(
                    div()
                        .h(px(60.))
                        .px(px(20.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .border_t_1()
                        .border_color(content(0.07))
                        .child(
                            super::ui::small_button(
                                "email-compose-attach",
                                "Attach",
                                Some("bot-attach"),
                                false,
                            )
                            .h(px(32.))
                            .border_color(gpui::transparent_black())
                            .bg(content(0.06))
                            .when(busy, |d| d.opacity(0.45))
                            .on_click(cx.listener(|this, _, _, cx| this.attach_files(cx))),
                        )
                        .child(div().flex_1())
                        .child(
                            super::ui::small_button(
                                "email-compose-save",
                                if saving { "Saving…" } else { "Save draft" },
                                None,
                                false,
                            )
                            .h(px(32.))
                            .border_color(gpui::transparent_black())
                            .bg(content(0.06))
                            .when(busy, |d| d.opacity(0.45))
                            .on_click(cx.listener(|this, _, _, cx| this.save_draft(cx))),
                        )
                        .child(
                            super::ui::small_button(
                                "email-compose-send",
                                if sending { "Sending…" } else { "Send" },
                                Some("send"),
                                true,
                            )
                            .debug_selector(|| "email-compose-send".into())
                            .h(px(32.))
                            .px(px(15.))
                            .when(busy, |d| d.opacity(0.5))
                            .on_click(cx.listener(|this, _, _, cx| this.confirm_send(cx))),
                        ),
                )
                .when_some(confirm_overlay, |d, overlay| d.child(overlay)),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn send_requires_the_inline_confirmation(cx: &mut TestAppContext) {
        let (view, visual) = cx.add_window_view(|_, cx| Email::new(cx));
        view.update(visual, |email, cx| {
            email.new_message(cx);
            // Without any recipient the sheet never opens and an error shows.
            email.confirm_send(cx);
            let compose = email.compose.as_ref().expect("compose open");
            assert!(!compose.confirming);
            assert!(
                compose.error.as_deref().unwrap_or("").contains("recipient"),
                "missing-recipient error: {:?}",
                compose.error
            );
            let compose = email.compose.as_mut().expect("compose open");
            compose
                .to
                .update(cx, |input, cx| input.set_text("bob@example.com".into(), cx));
            compose
                .subject
                .update(cx, |input, cx| input.set_text("Hello".into(), cx));
            compose
                .body
                .update(cx, |input, cx| input.set_text("Body".into(), cx));
            email.confirm_send(cx);
            let compose = email.compose.as_ref().expect("compose open");
            assert!(compose.confirming, "the approval sheet opens first");
            assert!(compose.error.is_none());
        });
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("email-compose-confirm").is_some());
        assert!(visual.debug_bounds("email-compose-confirm-send").is_some());
        // Backing out keeps the composer open and drops the confirmation.
        view.update(visual, |email, cx| email.cancel_send(cx));
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("email-compose-confirm").is_none());
        assert!(view.read_with(visual, |email, _| email.compose.is_some()));
    }
}
