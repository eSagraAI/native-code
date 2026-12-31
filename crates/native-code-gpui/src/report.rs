//! Voluntary feedback dialog and opt-in crash report prompt.
//!
//! Nothing is sent automatically. The dialog shows the exact payload it will
//! post (including the full random install id) and only the Send button
//! starts a single background request. The crash prompt shows the sanitized
//! marker in editable fields; edits are sent verbatim.
use crate::{input::Input, theme::*};
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, Role,
    SharedString, Subscription, Task, Window, div, prelude::*, px,
};
use native_code_core::feedback::{
    self, CrashMarker, Kind, MAX_CONTACT_CHARS, MAX_MESSAGE_CHARS, Payload,
};
use std::path::PathBuf;

pub(crate) const MODAL_WIDTH: f32 = 560.;

pub(crate) enum ReportEvent {
    /// Dismissed without sending.
    Close,
    /// A report was accepted by the server.
    Sent,
    /// Trash the pending marker and turn voluntary reports off.
    DisableVoluntary,
}

pub(crate) enum ReportMode {
    Feedback,
    Crash(CrashMarker),
}

/// How the dialog was opened and where to persist the install id.
pub(crate) struct ReportConfig {
    pub data_dir: PathBuf,
    pub app_version: String,
    /// Overrides [`feedback::endpoint`] when set (tests and staging).
    pub endpoint: Option<String>,
}

impl ReportConfig {
    pub(crate) fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            app_version: crate::notifications::updater::version().to_owned(),
            endpoint: None,
        }
    }
}

pub(crate) struct ReportDialog {
    mode: ReportMode,
    data_dir: PathBuf,
    endpoint: String,
    app_version: String,
    install_id: Result<String, String>,
    occurred_at: String,
    message: Entity<Input>,
    contact: Entity<Input>,
    backtrace: Entity<Input>,
    log_tail: Entity<Input>,
    crash_location: Entity<Input>,
    crash_message: Entity<Input>,
    message_text: String,
    contact_text: String,
    crash: Option<CrashMarker>,
    sending: bool,
    /// `Some(Ok(id))` after the server accepted the report.
    pub(crate) outcome: Option<Result<Option<String>, String>>,
    _subscriptions: Vec<Subscription>,
    _task: Option<Task<()>>,
}

impl EventEmitter<ReportEvent> for ReportDialog {}
impl Focusable for ReportDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.message.focus_handle(cx)
    }
}

impl ReportDialog {
    pub(crate) fn new(mode: ReportMode, config: ReportConfig, cx: &mut Context<Self>) -> Self {
        let install_id = feedback::ensure_install_id(&config.data_dir);
        let endpoint = config.endpoint.clone().unwrap_or_else(feedback::endpoint);
        let occurred_at = match &mode {
            ReportMode::Crash(marker) => marker.occurred_at.clone(),
            ReportMode::Feedback => feedback::now_rfc3339(),
        };
        let message = cx.new(|cx| {
            let mut input = Input::multiline_field(
                "Feedback message",
                "What happened? What did you expect?",
                cx,
            );
            input.set_font_size(13.);
            input.set_max_chars(MAX_MESSAGE_CHARS);
            input.set_max_height(220.);
            input
        });
        let contact = cx.new(|cx| {
            let mut input =
                Input::field("Contact (optional)", "Email or handle", content(0.35), cx);
            input.set_font_size(13.);
            input.set_max_chars(MAX_CONTACT_CHARS);
            input
        });
        let crash = match &mode {
            ReportMode::Crash(marker) => Some(marker.clone()),
            ReportMode::Feedback => None,
        };
        let backtrace = cx.new(|cx| {
            let mut input = Input::multiline_field("Crash backtrace", "", cx);
            input.set_font_size(11.);
            input.set_min_height(120.);
            input.set_max_height(240.);
            if let Some(marker) = &crash {
                input.set_text(marker.backtrace.clone(), cx);
            }
            input
        });
        let log_tail = cx.new(|cx| {
            let mut input = Input::multiline_field("Crash log tail", "", cx);
            input.set_font_size(11.);
            input.set_min_height(140.);
            input.set_max_height(280.);
            if let Some(marker) = &crash {
                input.set_text(marker.log_tail.clone(), cx);
            }
            input
        });
        let crash_location = cx.new(|cx| {
            let mut input = Input::field("Crash location", "", content(0.35), cx);
            input.set_font_size(12.);
            if let Some(marker) = &crash {
                input.set_text(marker.location.clone(), cx);
            }
            input
        });
        let crash_message = cx.new(|cx| {
            let mut input = Input::field("Crash message", "", content(0.35), cx);
            input.set_font_size(12.);
            if let Some(marker) = &crash {
                input.set_text(marker.message.clone(), cx);
            }
            input
        });
        let subscriptions = vec![
            cx.subscribe(&message, |this, input, _: &crate::input::Changed, cx| {
                this.message_text = input.read(cx).content.to_string();
                cx.notify();
            }),
            cx.subscribe(&contact, |this, input, _: &crate::input::Changed, cx| {
                this.contact_text = input.read(cx).content.to_string();
                cx.notify();
            }),
            cx.subscribe(&backtrace, |this, input, _: &crate::input::Changed, cx| {
                if let Some(crash) = &mut this.crash {
                    crash.backtrace = input.read(cx).content.to_string();
                }
                cx.notify();
            }),
            cx.subscribe(&log_tail, |this, input, _: &crate::input::Changed, cx| {
                if let Some(crash) = &mut this.crash {
                    crash.log_tail = input.read(cx).content.to_string();
                }
                cx.notify();
            }),
            cx.subscribe(
                &crash_location,
                |this, input, _: &crate::input::Changed, cx| {
                    if let Some(crash) = &mut this.crash {
                        crash.location = input.read(cx).content.to_string();
                    }
                    cx.notify();
                },
            ),
            cx.subscribe(
                &crash_message,
                |this, input, _: &crate::input::Changed, cx| {
                    if let Some(crash) = &mut this.crash {
                        crash.message = input.read(cx).content.to_string();
                    }
                    cx.notify();
                },
            ),
        ];
        Self {
            mode,
            data_dir: config.data_dir,
            endpoint,
            app_version: config.app_version,
            install_id,
            occurred_at,
            message,
            contact,
            backtrace,
            log_tail,
            crash_location,
            crash_message,
            message_text: String::new(),
            contact_text: String::new(),
            crash,
            sending: false,
            outcome: None,
            _subscriptions: subscriptions,
            _task: None,
        }
    }

    pub(crate) fn kind(&self) -> Kind {
        match self.mode {
            ReportMode::Feedback => Kind::Feedback,
            ReportMode::Crash(_) => Kind::Crash,
        }
    }

    /// The message shown in the "What will be sent" summary.
    fn message_line(&self) -> String {
        match &self.crash {
            Some(crash) if self.message_text.trim().is_empty() => feedback::crash_summary(crash),
            _ => self.message_text.clone(),
        }
    }

    /// Builds the exact payload the next Send will post, or the inline error
    /// that keeps Send disabled.
    pub(crate) fn payload(&self) -> Result<Payload, String> {
        let install_id = self.install_id.clone()?;
        match (&self.mode, &self.crash) {
            (ReportMode::Feedback, _) => feedback::build_feedback(
                install_id,
                self.app_version.clone(),
                self.message_text.clone(),
                self.contact_text.clone(),
                self.occurred_at.clone(),
            ),
            (ReportMode::Crash(_), Some(crash)) => feedback::build_crash(
                install_id,
                self.app_version.clone(),
                self.message_text.clone(),
                self.contact_text.clone(),
                self.occurred_at.clone(),
                crash.clone(),
            ),
            (ReportMode::Crash(_), None) => Err("The crash report is missing.".into()),
        }
    }

    fn validation_error(&self) -> Option<String> {
        match self.payload() {
            Ok(_) => None,
            Err(error) => Some(error),
        }
    }

    /// Sends once on a background thread. Never retries.
    pub(crate) fn send(&mut self, cx: &mut Context<Self>) {
        if self.sending || self.outcome.is_some() {
            return;
        }
        let payload = match self.payload() {
            Ok(payload) => payload,
            Err(error) => {
                self.outcome = Some(Err(error));
                cx.notify();
                return;
            }
        };
        let endpoint = self.endpoint.clone();
        let kind = payload.kind;
        let data_dir = self.data_dir.clone();
        self.sending = true;
        self.outcome = None;
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { feedback::send_to(&endpoint, &payload) });
        self._task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.sending = false;
                match result {
                    Ok(receipt) => {
                        if kind == Kind::Crash {
                            let _ = feedback::clear_crash_marker(&data_dir);
                        } else {
                            this.message_text.clear();
                            this.message
                                .update(cx, |input, cx| input.set_text(String::new(), cx));
                        }
                        this.outcome = Some(Ok(receipt.id));
                        cx.emit(ReportEvent::Sent);
                    }
                    Err(error) => this.outcome = Some(Err(error)),
                }
                cx.notify();
            });
        }));
    }

    /// "Don't send": deletes the pending marker (if any) and closes.
    pub(crate) fn discard(&mut self, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        if matches!(self.mode, ReportMode::Crash(_)) {
            let _ = feedback::clear_crash_marker(&self.data_dir);
        }
        cx.emit(ReportEvent::Close);
    }

    pub(crate) fn disable_voluntary(&mut self, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        if matches!(self.mode, ReportMode::Crash(_)) {
            let _ = feedback::clear_crash_marker(&self.data_dir);
        }
        cx.emit(ReportEvent::DisableVoluntary);
    }

    pub(crate) fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        cx.emit(ReportEvent::Close);
    }

    fn success_id_label(&self) -> Option<String> {
        match &self.outcome {
            Some(Ok(None)) => Some("The report was received.".to_owned()),
            Some(Ok(Some(id))) => Some(format!("The report was received (id: {id}).")),
            _ => None,
        }
    }
}

/// One row of the exact sent-data summary.
fn summary_row(label: &'static str, value: impl Into<SharedString>) -> AnyElement {
    let value = value.into();
    div()
        .flex()
        .gap_2()
        .items_start()
        .text_size(px(12.))
        .line_height(px(17.))
        .child(
            div()
                .w(px(96.))
                .flex_shrink_0()
                .text_color(content(0.45))
                .child(label),
        )
        .child(
            div()
                .min_w_0()
                .flex_1()
                .font_family(crate::fonts::mono())
                .text_color(content(0.85))
                .child(value),
        )
        .into_any_element()
}

fn editable_box(input: Entity<Input>, min_height: f32) -> AnyElement {
    div()
        .rounded_lg()
        .border_1()
        .border_color(content(0.1))
        .bg(content(0.04))
        .px(px(10.))
        .py(px(7.))
        .min_h(px(min_height))
        .child(input)
        .into_any_element()
}

fn field_label(text: &'static str, hint: Option<&'static str>) -> AnyElement {
    div()
        .flex()
        .items_baseline()
        .gap_2()
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(content(0.85))
        .child(text)
        .when_some(hint, |d, hint| {
            d.child(
                div()
                    .text_size(px(11.))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(content(0.45))
                    .child(hint),
            )
        })
        .into_any_element()
}

impl Render for ReportDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kind = self.kind();
        let heading = match kind {
            Kind::Feedback => "Send feedback",
            Kind::Crash => "Native Code quit unexpectedly last time",
        };
        let intro = match kind {
            Kind::Feedback => {
                "Nothing is sent automatically. Review exactly what will be sent below, then press Send."
            }
            Kind::Crash => {
                "You turned on voluntary reports, so Native Code saved a sanitized crash record on this PC. Review and edit everything below before sending. Nothing leaves this PC until you press Send report."
            }
        };
        let sending = self.sending;
        let sent = self.outcome.is_some();
        let validation = self.validation_error();
        let install_id = match &self.install_id {
            Ok(id) => id.clone(),
            Err(error) => format!("(unavailable: {error})"),
        };
        let os_arch = format!("{} {}", feedback::os_name(), feedback::arch_name());
        let contact_display = if self.contact_text.is_empty() {
            "(not provided)".to_owned()
        } else {
            self.contact_text.clone()
        };
        let message_text = self.message_text.clone();
        let message_line = self.message_line();
        let message_count = message_text.chars().count();

        let mut column = div()
            .id("report-scroll")
            .relative()
            .flex()
            .flex_col()
            .min_h_0()
            .flex_1()
            .overflow_y_scroll();

        column = column.child(
            div()
                .px(px(20.))
                .pt(px(18.))
                .pb(px(12.))
                .child(
                    div()
                        .text_size(px(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(heading),
                )
                .child(
                    div()
                        .mt(px(4.))
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .text_color(content(0.55))
                        .child(intro),
                ),
        );

        if let Some(confirmation) = self.success_id_label() {
            column = column.child(
                div()
                    .mx(px(20.))
                    .mb(px(12.))
                    .rounded_lg()
                    .bg(status_ok().opacity(0.12))
                    .px_3()
                    .py_2()
                    .text_size(px(12.5))
                    .text_color(content(0.9))
                    .debug_selector(|| "report-success".into())
                    .child(confirmation),
            );
        } else if let Some(Ok(_)) = self.outcome {
            // Success shown above.
        }
        if let Some(Err(error)) = &self.outcome
            && !sending
        {
            column = column.child(
                div()
                    .mx(px(20.))
                    .mb(px(12.))
                    .rounded_lg()
                    .bg(status_fail().opacity(0.12))
                    .px_3()
                    .py_2()
                    .text_size(px(12.5))
                    .text_color(content(0.9))
                    .debug_selector(|| "report-error".into())
                    .child(error.clone()),
            );
        }

        // Editable inputs.
        column = column.child(
            div()
                .px(px(20.))
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(field_label(
                    match kind {
                        Kind::Feedback => "Message",
                        Kind::Crash => "Note (optional)",
                    },
                    Some(match kind {
                        Kind::Feedback => "required",
                        Kind::Crash => "sent as the report message",
                    }),
                ))
                .child(editable_box(self.message.clone(), 110.))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .text_size(px(11.))
                        .text_color(if message_count > MAX_MESSAGE_CHARS {
                            status_fail()
                        } else {
                            content(0.45)
                        })
                        .debug_selector(|| "report-message-count".into())
                        .child(format!("{message_count}/{MAX_MESSAGE_CHARS}")),
                ),
        );
        column = column.child(
            div()
                .px(px(20.))
                .mt(px(10.))
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(field_label("Contact (optional)", Some("max 200 chars")))
                .child(editable_box(self.contact.clone(), 32.)),
        );

        if let Some(crash) = &self.crash {
            column = column.child(
                div()
                    .px(px(20.))
                    .mt(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Crash details (editable)"),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(px(16.))
                            .text_color(content(0.5))
                            .child("Edit or delete anything below. Only what remains in these fields is sent."),
                    )
                    .child(field_label("Message", Some("from the panic hook")))
                    .child(editable_box(self.crash_message.clone(), 32.))
                    .child(field_label("Location", None))
                    .child(editable_box(self.crash_location.clone(), 32.))
                    .child(field_label(
                        "Backtrace",
                        Some("exact content, scrollable"),
                    ))
                    .child(editable_box(self.backtrace.clone(), 130.))
                    .child(field_label(
                        "Log tail",
                        Some("exact content, scrollable"),
                    ))
                    .child(editable_box(self.log_tail.clone(), 150.))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(px(16.))
                            .text_color(content(0.5))
                            .child(format!(
                                "Recorded at {} · Native Code {} · {} {}",
                                crash.occurred_at, crash.app_version, crash.os, crash.arch
                            )),
                    ),
            );
        }

        // Exact payload summary.
        let mut summary = div()
            .px(px(20.))
            .pt(px(14.))
            .debug_selector(|| "report-summary".into())
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("What will be sent"),
            )
            .child(summary_row("Kind", kind.as_str()))
            .child(summary_row("Message", message_line.clone()))
            .child(summary_row("Contact", contact_display.clone()))
            .child(summary_row("App version", self.app_version.clone()))
            .child(summary_row("OS / arch", os_arch.clone()))
            .child(summary_row("Install ID", install_id.clone()))
            .child(summary_row("Timestamp", self.occurred_at.clone()));
        if kind == Kind::Crash {
            summary = summary.child(summary_row(
                "Crash data",
                "the editable crash fields above (backtrace, log tail, message, location)",
            ));
        } else {
            summary = summary.child(summary_row(
                "Extra",
                "none: no logs, no files, no account data",
            ));
        }
        if let Some(validation) = &validation
            && self.outcome.is_none()
        {
            column = column.child(
                div()
                    .px(px(20.))
                    .pt(px(8.))
                    .text_size(px(12.))
                    .text_color(status_warn())
                    .debug_selector(|| "report-validation".into())
                    .child(validation.clone()),
            );
        }
        column = column.child(summary);

        let can_send = !sending && !sent && validation.is_none();
        let send_disabled = !can_send;
        let send_label = if sending {
            "Sending…"
        } else {
            match kind {
                Kind::Feedback => "Send",
                Kind::Crash => "Send report",
            }
        };
        let send = crate::modal::primary_button("report-send", send_label)
            .debug_selector(|| "report-send".into())
            .aria_label(send_label);
        let send = crate::modal::disabled(send, send_disabled).when(can_send, |d| {
            d.on_click(cx.listener(|this, _, _, cx| this.send(cx)))
        });

        let footer = div()
            .relative()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(20.))
            .py(px(14.))
            .border_t_1()
            .border_color(content(0.08))
            .when(kind == Kind::Crash, |d| {
                d.child(
                    crate::modal::ghost_button(
                        "report-disable-voluntary",
                        "Turn off voluntary reports",
                    )
                    .debug_selector(|| "report-disable-voluntary".into())
                    .on_click(cx.listener(|this, _, _, cx| this.disable_voluntary(cx))),
                )
            })
            .child(div().flex_1())
            .child(
                crate::modal::ghost_button(
                    "report-cancel",
                    match (kind, sent) {
                        (Kind::Crash, false) => "Don't send",
                        (_, true) => "Close",
                        _ => "Cancel",
                    },
                )
                .debug_selector(|| "report-cancel".into())
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.outcome.is_some() {
                        this.cancel(cx)
                    } else {
                        this.discard(cx)
                    }
                })),
            )
            .child(send);

        let card = div()
            .id("report-dialog")
            .role(Role::Dialog)
            .aria_label(heading)
            .debug_selector(|| "report-dialog".into())
            .relative()
            .w(px(MODAL_WIDTH))
            .max_w_full()
            .max_h((window.viewport_size().height * 0.88).min(px(720.)))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(crate::modal::RADIUS))
            .border_1()
            .border_color(content(crate::modal::BORDER))
            .text_color(content(1.))
            .shadow_lg()
            .child(crate::modal::surface(crate::modal::RADIUS - 1.))
            .child(column)
            .child(footer);

        div()
            .id("report-overlay")
            .debug_selector(|| "report-overlay".into())
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    if this.outcome.is_some() {
                        this.cancel(cx);
                    } else {
                        this.discard(cx);
                    }
                    cx.stop_propagation();
                }
            }))
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .child(crate::modal::scrim("report-scrim"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .max_w_full()
                    .p(px(16.))
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(card),
            )
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.outcome.is_some() && !this.sending {
                        this.cancel(cx);
                    } else {
                        this.discard(cx);
                    }
                }),
            )
    }
}

/// Focuses the message field once the dialog is on screen.
pub(crate) fn focus_dialog(dialog: &Entity<ReportDialog>, window: &mut Window, cx: &mut App) {
    let handle = dialog.read(cx).message.focus_handle(cx);
    window.focus(&handle, cx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext};
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, Ordering},
        },
        time::Duration,
    };

    static NEXT_TEMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "native-code-report-{tag}-{}-{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    struct MockServer {
        url: String,
        requests: Arc<Mutex<Vec<String>>>,
        stop: Arc<AtomicBool>,
        handle: Option<std::thread::JoinHandle<()>>,
    }

    impl MockServer {
        fn start(id: &str) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let address = listener.local_addr().unwrap();
            let requests = Arc::new(Mutex::new(Vec::new()));
            let stop = Arc::new(AtomicBool::new(false));
            let thread_requests = requests.clone();
            let thread_stop = stop.clone();
            let body = format!(r#"{{"id":"{id}"}}"#);
            let handle = std::thread::spawn(move || {
                while !thread_stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                            let mut request = Vec::new();
                            let mut buffer = [0u8; 4096];
                            let mut header_end = None;
                            let mut expected = 0usize;
                            loop {
                                let read = stream.read(&mut buffer).unwrap_or(0);
                                if read == 0 {
                                    break;
                                }
                                request.extend_from_slice(&buffer[..read]);
                                if header_end.is_none() {
                                    if let Some(index) =
                                        request.windows(4).position(|window| window == b"\r\n\r\n")
                                    {
                                        header_end = Some(index + 4);
                                        let head = String::from_utf8_lossy(&request[..index]);
                                        expected = head
                                            .lines()
                                            .find_map(|line| {
                                                line.to_ascii_lowercase()
                                                    .strip_prefix("content-length:")
                                                    .and_then(|value| {
                                                        value.trim().parse::<usize>().ok()
                                                    })
                                            })
                                            .unwrap_or(0);
                                    }
                                }
                                if let Some(end) = header_end {
                                    if request.len() >= end + expected {
                                        break;
                                    }
                                }
                            }
                            thread_requests
                                .lock()
                                .unwrap()
                                .push(String::from_utf8_lossy(&request).into_owned());
                            let response = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                                body.len()
                            );
                            let _ = stream.write_all(response.as_bytes());
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self {
                url: format!("http://{address}/nc-feedback/v1/feedback"),
                requests,
                stop,
                handle: Some(handle),
            }
        }

        fn requests(&self) -> Vec<String> {
            self.requests.lock().unwrap().clone()
        }

        fn finish(mut self) -> Vec<String> {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(handle) = self.handle.take() {
                handle.join().unwrap();
            }
            self.requests()
        }
    }

    impl Drop for MockServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn config(dir: PathBuf, endpoint: String) -> ReportConfig {
        let mut config = ReportConfig::new(dir);
        config.app_version = "0.9.4".to_owned();
        config.endpoint = Some(endpoint);
        config
    }

    fn click(visual: &mut VisualTestContext, selector: &'static str) {
        let bounds = visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} should be rendered"));
        visual.simulate_click(bounds.center(), Default::default());
        visual.run_until_parked();
    }

    fn wait_until(
        visual: &mut VisualTestContext,
        view: &Entity<ReportDialog>,
        done: impl Fn(&ReportDialog) -> bool,
    ) -> bool {
        for _ in 0..400 {
            visual.run_until_parked();
            if view.read_with(visual, |dialog, _| done(dialog)) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    fn set_message(visual: &mut VisualTestContext, view: &Entity<ReportDialog>, text: &str) {
        view.update(visual, |dialog, cx| {
            dialog
                .message
                .update(cx, |input, cx| input.set_text(text.to_owned(), cx));
        });
        visual.run_until_parked();
    }

    fn parse_request(request: &str) -> (String, serde_json::Value) {
        let (head, body) = request.split_once("\r\n\r\n").unwrap();
        (head.to_owned(), serde_json::from_str(body).unwrap())
    }

    #[gpui::test]
    fn send_posts_exactly_one_schema_payload_and_shows_confirmation(cx: &mut TestAppContext) {
        let dir = temp_dir("send");
        let expected_id = feedback::ensure_install_id(&dir).unwrap();
        let server = MockServer::start("fb_123");
        let (view, visual) = cx.add_window_view(|_, cx| {
            ReportDialog::new(
                ReportMode::Feedback,
                config(dir.clone(), server.url.clone()),
                cx,
            )
        });
        visual.run_until_parked();
        // The full random UUID is shown as-is, never truncated.
        view.read_with(visual, |dialog, _| {
            let shown = dialog.install_id.clone().unwrap();
            assert_eq!(shown, expected_id);
            assert_eq!(shown.len(), 36);
            let parts: Vec<&str> = shown.split('-').collect();
            assert_eq!(
                parts.iter().map(|part| part.len()).collect::<Vec<_>>(),
                vec![8, 4, 4, 4, 12]
            );
            assert!(shown.chars().all(|c| c.is_ascii_hexdigit() || c == '-'));
            assert_eq!(parts[2].as_bytes()[0], b'4', "uuid v4: {shown}");
            assert!(matches!(parts[3].as_bytes()[0], b'8' | b'9' | b'a' | b'b'));
        });
        assert!(visual.debug_bounds("report-summary").is_some());
        set_message(visual, &view, "The button did nothing");
        view.update(visual, |dialog, cx| {
            dialog
                .contact
                .update(cx, |input, cx| input.set_text("me@example.com".into(), cx));
        });
        visual.run_until_parked();
        click(visual, "report-send");
        assert!(
            wait_until(visual, &view, |dialog| {
                matches!(dialog.outcome, Some(Ok(_)))
            }),
            "send should finish"
        );
        view.read_with(visual, |dialog, cx| {
            assert_eq!(dialog.outcome, Some(Ok(Some("fb_123".to_owned()))));
            // Success clears the message.
            assert_eq!(dialog.message_text, "");
            assert_eq!(dialog.message.read(cx).content.as_ref(), "");
        });
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("report-success").is_some());
        let requests = server.finish();
        assert_eq!(requests.len(), 1, "exactly one POST");
        let (head, body) = parse_request(&requests[0]);
        assert!(
            head.starts_with("POST /nc-feedback/v1/feedback HTTP/1.1"),
            "{head}"
        );
        let lower = head.to_ascii_lowercase();
        assert!(lower.contains("content-type: application/json"));
        assert!(lower.contains("user-agent: nativecode/0.9.4"));
        assert!(!lower.contains("cookie"));
        assert_eq!(body["schema"], 1);
        assert_eq!(body["kind"], "feedback");
        assert_eq!(body["install_id"], expected_id);
        assert_eq!(body["app_version"], "0.9.4");
        assert_eq!(body["message"], "The button did nothing");
        assert_eq!(body["contact"], "me@example.com");
        assert_eq!(body["details"], serde_json::json!({}));
        let timestamp = body["occurred_at"].as_str().unwrap();
        assert!(timestamp.ends_with('Z'), "{timestamp}");
        assert_eq!(timestamp.len(), 20, "{timestamp}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn cancel_and_disabled_send_never_post(cx: &mut TestAppContext) {
        let dir = temp_dir("cancel");
        let server = MockServer::start("nope");
        let (view, visual) = cx.add_window_view(|_, cx| {
            ReportDialog::new(
                ReportMode::Feedback,
                config(dir.clone(), server.url.clone()),
                cx,
            )
        });
        visual.run_until_parked();
        set_message(visual, &view, "");
        let payload_error = view.read_with(visual, |dialog, _| dialog.payload().unwrap_err());
        assert!(payload_error.contains("message"), "{payload_error}");
        click(visual, "report-cancel");
        std::thread::sleep(Duration::from_millis(120));
        visual.run_until_parked();
        assert!(server.requests().is_empty(), "Cancel must not post");
        server.finish();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn max_length_validation_blocks_send(cx: &mut TestAppContext) {
        let dir = temp_dir("limits");
        let server = MockServer::start("nope");
        let (view, visual) = cx.add_window_view(|_, cx| {
            ReportDialog::new(
                ReportMode::Feedback,
                config(dir.clone(), server.url.clone()),
                cx,
            )
        });
        visual.run_until_parked();
        let too_long = "a".repeat(MAX_MESSAGE_CHARS + 1);
        set_message(visual, &view, &too_long);
        view.read_with(visual, |dialog, _| {
            assert!(dialog.validation_error().is_some());
        });
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("report-validation").is_some());
        click(visual, "report-send");
        std::thread::sleep(Duration::from_millis(100));
        visual.run_until_parked();
        assert!(
            server.requests().is_empty(),
            "over-limit message must not post"
        );
        set_message(visual, &view, &"a".repeat(MAX_MESSAGE_CHARS));
        let contact_too_long = "c".repeat(MAX_CONTACT_CHARS + 1);
        view.update(visual, |dialog, cx| {
            dialog
                .contact
                .update(cx, |input, cx| input.set_text(contact_too_long, cx));
        });
        visual.run_until_parked();
        view.read_with(visual, |dialog, _| {
            assert!(dialog.validation_error().is_some());
        });
        view.update(visual, |dialog, cx| {
            dialog
                .contact
                .update(cx, |input, cx| input.set_text(String::new(), cx));
        });
        visual.run_until_parked();
        view.read_with(visual, |dialog, _| {
            assert!(dialog.validation_error().is_none());
        });
        server.finish();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn crash_preview_edits_are_sent_verbatim_and_marker_is_removed(cx: &mut TestAppContext) {
        let dir = temp_dir("crash");
        let marker = feedback::build_crash_marker(
            "0.9.4",
            "2026-12-31T10:00:00Z",
            "boom at /home/alice/app",
            "/home/alice/src/main.rs:1:1",
            "   0: begin_panic\n   1: main",
            "line one\nline two\nline three",
            Some("/home/alice"),
            Some("alice"),
        );
        feedback::write_crash_marker(&dir, &marker).unwrap();
        let stored = feedback::crash_marker_path(&dir);
        assert!(stored.exists());
        let server = MockServer::start("crash_7");
        let (view, visual) = cx.add_window_view(|_, cx| {
            ReportDialog::new(
                ReportMode::Crash(marker.clone()),
                config(dir.clone(), server.url.clone()),
                cx,
            )
        });
        visual.run_until_parked();
        // Every line of the exact backtrace and log tail is in the editable fields.
        view.read_with(visual, |dialog, cx| {
            assert_eq!(dialog.backtrace.read(cx).content.as_ref(), marker.backtrace);
            assert_eq!(dialog.log_tail.read(cx).content.as_ref(), marker.log_tail);
        });
        assert!(visual.debug_bounds("report-summary").is_some());
        // Edit the preview: remove a log line and add a note.
        view.update(visual, |dialog, cx| {
            dialog
                .log_tail
                .update(cx, |input, cx| input.set_text("line three".into(), cx));
        });
        set_message(visual, &view, "I was opening a project");
        visual.run_until_parked();
        click(visual, "report-send");
        assert!(
            wait_until(visual, &view, |dialog| {
                matches!(dialog.outcome, Some(Ok(_)))
            }),
            "crash report should finish"
        );
        let requests = server.finish();
        assert_eq!(requests.len(), 1, "exactly one POST");
        let (_, body) = parse_request(&requests[0]);
        assert_eq!(body["schema"], 1);
        assert_eq!(body["kind"], "crash");
        assert_eq!(body["message"], "I was opening a project");
        assert_eq!(body["contact"], "");
        assert_eq!(body["occurred_at"], "2026-12-31T10:00:00Z");
        assert_eq!(body["details"]["crash"]["backtrace"], marker.backtrace);
        assert_eq!(body["details"]["crash"]["log_tail"], "line three");
        assert_eq!(body["details"]["crash"]["message"], "boom at ~/app");
        assert!(!stored.exists(), "the marker is deleted after sending");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn crash_dont_send_and_disable_never_post_and_remove_the_marker(cx: &mut TestAppContext) {
        let dir = temp_dir("crash-cancel");
        let marker = feedback::build_crash_marker(
            "0.9.4",
            "2026-12-31T10:00:00Z",
            "boom",
            "main.rs:1:1",
            "backtrace",
            "log tail",
            None,
            None,
        );
        let server = MockServer::start("nope");
        let (view, visual) = cx.add_window_view(|_, cx| {
            ReportDialog::new(
                ReportMode::Crash(marker.clone()),
                config(dir.clone(), server.url.clone()),
                cx,
            )
        });
        visual.run_until_parked();
        feedback::write_crash_marker(&dir, &marker).unwrap();
        click(visual, "report-cancel");
        assert!(!feedback::crash_marker_path(&dir).exists());
        std::thread::sleep(Duration::from_millis(80));
        visual.run_until_parked();
        assert!(server.requests().is_empty(), "Don't send must not post");
        drop(view);

        let (view, visual) = cx.add_window_view(|_, cx| {
            ReportDialog::new(
                ReportMode::Crash(marker.clone()),
                config(dir.clone(), server.url.clone()),
                cx,
            )
        });
        visual.run_until_parked();
        feedback::write_crash_marker(&dir, &marker).unwrap();
        click(visual, "report-disable-voluntary");
        assert!(!feedback::crash_marker_path(&dir).exists());
        std::thread::sleep(Duration::from_millis(80));
        visual.run_until_parked();
        assert!(server.requests().is_empty(), "disabling must not post");
        server.finish();
        drop(view);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
