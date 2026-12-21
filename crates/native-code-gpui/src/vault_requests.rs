//! The native secret-request form agents open with the `vault_request` tool.
//!
//! The core service holds each pending request and blocks the bridge worker
//! until the user answers; this component polls the shared vault for pending
//! requests, shows the modal and resolves them. The secret value travels only
//! through [`RequestDecision::Approve`] into the core service: it is never
//! logged, persisted or emitted, and the input is wiped as soon as the
//! decision is sent.
use crate::{
    input::{self, Input},
    modal,
    theme::*,
};
use gpui::{
    AnyElement, AnyWindowHandle, Context, Entity, FocusHandle, Focusable, FontWeight, MouseButton,
    Role, SharedString, Subscription, Task, Toggled, Window, div, prelude::*, px,
};
use native_code_core::vault::{self, PendingRequestView, RequestDecision, VaultService};
use std::{sync::Arc, time::Duration};

/// How often the form polls the service for auto-lock ticks and new requests.
const POLL: Duration = Duration::from_millis(700);
/// The TTL choices, in seconds, with their labels.
const TTL_OPTIONS: [(u64, &str); 4] = [
    (300, "5 min"),
    (600, "10 min"),
    (1800, "30 min"),
    (3600, "60 min"),
];
/// The env var name when the agent did not suggest one.
const DEFAULT_ENV_NAME: &str = "VAULT_SECRET";

/// One open request and the form answering it.
struct Form {
    request: PendingRequestView,
    secret: Entity<Input>,
    env_name: Entity<Input>,
    save: bool,
    ttl_seconds: u64,
    busy: bool,
    error: Option<String>,
    /// The request vanished from the service while the form was open.
    expired: bool,
    /// Focus moves into the form on its first paint, which owns the Window.
    presented: bool,
    previous_focus: Option<FocusHandle>,
    window: Option<AnyWindowHandle>,
    _secret_changed: Subscription,
    _env_changed: Subscription,
}

pub(crate) struct VaultRequests {
    service: Option<Arc<VaultService>>,
    form: Option<Form>,
    _poll: Task<()>,
}

impl VaultRequests {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        let service = vault::global();
        let poll = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let service = this
                    .update(cx, |this, _| this.service.clone())
                    .ok()
                    .flatten();
                let Some(service) = service else {
                    break;
                };
                // Both calls block on the service's locks, so they run on the
                // background executor like every other vault call.
                let pending = cx
                    .background_executor()
                    .spawn(async move {
                        service.tick();
                        service.pending_requests()
                    })
                    .await;
                if this
                    .update(cx, |this, cx| this.sync_pending(pending, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            service,
            form: None,
            _poll: poll,
        }
    }

    /// Opens the form for the oldest pending request, or marks the open form
    /// expired when its request vanished (it expired or another window
    /// answered it). One form at a time: the next request opens on a later
    /// poll once this one closes.
    fn sync_pending(&mut self, pending: Vec<PendingRequestView>, cx: &mut Context<Self>) {
        if let Some(form) = &mut self.form {
            if !form.busy
                && !form.expired
                && !pending.iter().any(|request| request.id == form.request.id)
            {
                form.expired = true;
                // A secret typed into a dead request is wiped with it.
                form.secret
                    .update(cx, |input, cx| input.set_text(String::new(), cx));
                if form.error.is_none() {
                    form.error = Some(
                        "Esta solicitud ya no está pendiente: expiró o ya fue respondida.".into(),
                    );
                }
                cx.notify();
            }
            return;
        }
        if let Some(request) = pending.into_iter().next() {
            self.open(request, cx);
        }
    }

    fn open(&mut self, request: PendingRequestView, cx: &mut Context<Self>) {
        let secret = cx.new(|cx| {
            let mut input = Input::field("Secreto", "Escribe o pega el secreto", content(0.35), cx);
            input.set_font_size(12.);
            // Keep the value out of drawing, accessibility and clipboard.
            input.set_secret(true);
            input
        });
        let env_name = cx.new(|cx| {
            let mut input =
                Input::field("Variable de entorno", DEFAULT_ENV_NAME, content(0.35), cx);
            input.set_font_size(12.);
            input
        });
        env_name.update(cx, |input, cx| {
            input.set_text(
                request
                    .suggested_env_name
                    .clone()
                    .unwrap_or_else(|| DEFAULT_ENV_NAME.into()),
                cx,
            )
        });
        let secret_changed = cx.subscribe(&secret, |_, _, _: &input::Changed, cx| cx.notify());
        let env_changed = cx.subscribe(&env_name, |_, _, _: &input::Changed, cx| cx.notify());
        self.form = Some(Form {
            ttl_seconds: ttl_default(request.suggested_ttl_seconds),
            request,
            secret,
            env_name,
            save: true,
            busy: false,
            error: None,
            expired: false,
            presented: false,
            previous_focus: None,
            window: None,
            _secret_changed: secret_changed,
            _env_changed: env_changed,
        });
        cx.notify();
    }

    /// Escape and the Deny button choose Deny, the safe default; an expired
    /// request can only be closed.
    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &self.form else {
            return;
        };
        if form.busy {
            return;
        }
        if form.expired {
            self.close(window, cx);
            return;
        }
        self.deny(window, cx);
    }

    fn deny(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &self.form else {
            return;
        };
        if form.busy {
            return;
        }
        if form.expired {
            self.close(window, cx);
            return;
        }
        self.resolve(RequestDecision::Deny, cx);
    }

    fn approve(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &self.form else {
            return;
        };
        if form.busy || form.expired {
            return;
        }
        let value = form.secret.read(cx).content.to_string();
        if value.trim().is_empty() {
            return;
        }
        let env_name = {
            let raw = form.env_name.read(cx).content.trim().to_owned();
            if raw.is_empty() {
                DEFAULT_ENV_NAME.to_owned()
            } else {
                raw
            }
        };
        let decision = RequestDecision::Approve {
            value,
            save: form.save,
            ttl_seconds: form.ttl_seconds,
            env_name,
        };
        self.resolve(decision, cx);
    }

    /// Sends the decision on the background executor. The secret input is
    /// wiped as soon as the decision carries the value; the value itself
    /// moves only into [`RequestDecision`] and is never logged or persisted.
    fn resolve(&mut self, decision: RequestDecision, cx: &mut Context<Self>) {
        let Some(service) = self.service.clone() else {
            return;
        };
        let Some(form) = &mut self.form else {
            return;
        };
        if form.busy {
            return;
        }
        let id = form.request.id.clone();
        form.busy = true;
        form.error = None;
        form.secret.update(cx, |input, cx| {
            input.set_text(String::new(), cx);
            input.set_read_only(true);
        });
        form.env_name
            .update(cx, |input, _| input.set_read_only(true));
        let work = cx
            .background_executor()
            .spawn(async move { service.resolve_request(&id, decision) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let restore = this.update(cx, |this, cx| {
                let Some(form) = &mut this.form else {
                    return None;
                };
                form.busy = false;
                match result {
                    Ok(()) => {
                        let restore = match (form.previous_focus.clone(), form.window) {
                            (Some(focus), Some(handle)) => Some((focus, handle)),
                            _ => None,
                        };
                        this.form = None;
                        cx.notify();
                        restore
                    }
                    Err(error) => {
                        // The request expired or the vault locked: keep the
                        // form open with the error so the user can retry.
                        form.error = Some(error);
                        form.secret
                            .update(cx, |input, _| input.set_read_only(false));
                        form.env_name
                            .update(cx, |input, _| input.set_read_only(false));
                        cx.notify();
                        None
                    }
                }
            });
            if let Ok(Some((focus, handle))) = restore {
                let _ = handle.update(cx, |_, window, cx| window.focus(&focus, cx));
            }
        })
        .detach();
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(form) = self.form.take() {
            form.secret
                .update(cx, |input, cx| input.set_text(String::new(), cx));
            if let Some(previous) = form.previous_focus {
                window.focus(&previous, cx);
            }
        }
        cx.notify();
    }

    /// The scrim and the centered dialog, elevated over the whole window like
    /// the other shell overlays. A stray click on the scrim never answers the
    /// request: only Deny, Escape or the buttons do.
    pub(crate) fn overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let form = self.form.as_mut()?;
        // The poll opens the form without a Window; the first paint moves
        // focus into the secret field and remembers where to hand it back.
        if !form.presented {
            form.presented = true;
            form.previous_focus = window.focused(cx);
            form.window = Some(window.window_handle());
            let secret = form.secret.clone();
            window.focus(&secret.read(cx).focus_handle(cx), cx);
        }
        let request = form.request.clone();
        let busy = form.busy;
        let expired = form.expired;
        let save = form.save;
        let ttl_seconds = form.ttl_seconds;
        let error = form.error.clone();
        let secret = form.secret.clone();
        let env_name = form.env_name.clone();
        let value = secret.read(cx).content.to_string();
        let value_empty = value.trim().is_empty();
        let (segments, strength_label) = strength(&value);
        let meter_gray = match segments {
            1 => content(0.3),
            2 => content(0.5),
            _ => content(0.8),
        };
        let strength_ink = match segments {
            1 => status_fail(),
            2 => content(0.55),
            _ => status_ok(),
        };
        let approve_label = if save {
            "Guardar y permitir uso"
        } else {
            "Permitir uso"
        };
        let header = div()
            .p_4()
            .border_b_1()
            .border_color(content(0.1))
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(content(1.))
                    .child("Solicitud de secreto"),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(content(0.5))
                    .child(format!("Sesión {} · agente", request.session)),
            );
        let mut body = div().p_4().flex().flex_col().gap_3();
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(content(1.))
                        .child(request.name.clone()),
                )
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(content(0.55))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(content(0.12))
                        .px(px(6.))
                        .py(px(1.))
                        .child(request.kind.label()),
                ),
        );
        // The agent prefilled these; the user reads them, never edits them.
        if !request.description.is_empty() {
            body = body.child(read_only_row("Descripción", &request.description));
        }
        body = body.child(read_only_row("Motivo", &request.reason));
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(field_label("Secreto"))
                .child(
                    div()
                        .h(px(32.))
                        .px(px(10.))
                        .py_1()
                        .rounded_md()
                        .border_1()
                        .border_color(content(0.1))
                        .bg(content(0.04))
                        .child(secret.clone()),
                ),
        );
        if !value.is_empty() {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex().gap(px(3.)).children((0..4usize).map(|ix| {
                        div()
                            .h(px(3.))
                            .w(px(24.))
                            .rounded_full()
                            .bg(if ix < segments {
                                meter_gray
                            } else {
                                content(0.1)
                            })
                    })))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(strength_ink)
                            .child(strength_label),
                    ),
            );
        }
        body = body.child(
            div()
                .id("vault-request-save")
                .role(Role::CheckBox)
                .aria_label("Guardar en el vault")
                .aria_toggled(if save { Toggled::True } else { Toggled::False })
                .tab_index(0)
                .focus(crate::primitives::focus_ring)
                .flex()
                .items_center()
                .gap(px(8.))
                .when(busy, |d| d.opacity(0.4))
                .when(!busy, |d| {
                    d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                        if let Some(form) = &mut this.form {
                            form.save = !form.save;
                        }
                        cx.notify();
                    }))
                })
                .child(
                    div()
                        .size(px(16.))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(content(if save { 0.6 } else { 0.25 }))
                        .bg(if save { content(0.85) } else { content(0.04) })
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(save, |d| {
                            d.child(icon("check", 11.).text_color(floating_fill()))
                        }),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(content(0.8))
                        .child("Guardar en el vault"),
                ),
        );
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(field_label("Duración del permiso"))
                .child(
                    div()
                        .id("vault-request-ttl")
                        .role(Role::RadioGroup)
                        .aria_label("Duración del permiso")
                        .grid()
                        .grid_cols(4)
                        .gap(px(2.))
                        .rounded_md()
                        .border_1()
                        .border_color(content(0.1))
                        .p(px(2.))
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .children(TTL_OPTIONS.iter().map(|&(seconds, text)| {
                            let selected = ttl_seconds == seconds;
                            div()
                                .id(SharedString::from(format!("vault-request-ttl-{seconds}")))
                                .role(Role::RadioButton)
                                .aria_label(text)
                                .aria_selected(selected)
                                .tab_index(0)
                                .focus(crate::primitives::focus_ring)
                                .flex()
                                .justify_center()
                                .whitespace_nowrap()
                                .rounded(px(5.))
                                .px(px(10.))
                                .py_1()
                                .when(!busy, |d| d.cursor_pointer())
                                .map(|d| {
                                    if selected {
                                        d.bg(content(0.1)).text_color(content(1.))
                                    } else {
                                        d.text_color(content(0.5))
                                            .hover(|s| s.text_color(content(1.)))
                                    }
                                })
                                .child(text)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(form) = &mut this.form {
                                        if form.busy {
                                            return;
                                        }
                                        form.ttl_seconds = seconds;
                                    }
                                    cx.notify();
                                }))
                        })),
                ),
        );
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(field_label("Variable de entorno"))
                .child(
                    div()
                        .h(px(32.))
                        .px(px(10.))
                        .py_1()
                        .rounded_md()
                        .border_1()
                        .border_color(content(0.1))
                        .bg(content(0.04))
                        .font_family(crate::fonts::mono())
                        .child(env_name.clone()),
                ),
        );
        if let Some(error) = error {
            body = body.child(
                div()
                    .id("vault-request-error")
                    .role(Role::Alert)
                    .text_size(px(11.))
                    .line_height(px(16.))
                    .text_color(status_fail())
                    .child(error),
            );
        }
        let actions = if expired {
            div().flex().justify_end().child(
                modal::primary_button("vault-request-close", "Cerrar")
                    .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
            )
        } else {
            div()
                .flex()
                .justify_end()
                .items_center()
                .gap(px(8.))
                .child(
                    modal::disabled(modal::ghost_button("vault-request-deny", "Denegar"), busy)
                        .on_click(cx.listener(|this, _, window, cx| this.deny(window, cx))),
                )
                .child(
                    modal::disabled(
                        modal::primary_button("vault-request-approve", approve_label),
                        busy || value_empty,
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.approve(window, cx))),
                )
        };
        body = body.child(actions);
        let overlay = div()
            .absolute()
            .inset_0()
            .occlude()
            .child(modal::scrim("vault-request-scrim"))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("vault-request-dialog")
                    .debug_selector(|| "vault-request-dialog".into())
                    .role(Role::Dialog)
                    .aria_label("Solicitud de secreto")
                    .w(px(448.))
                    .max_w_full()
                    .relative()
                    .rounded(px(modal::RADIUS))
                    .border_1()
                    .border_color(content(modal::BORDER))
                    .child(modal::surface(modal::RADIUS - 1.))
                    // Escape reaches this dialog before the shell's own
                    // DismissMenu handler, so it answers Deny here.
                    .on_action(
                        cx.listener(|this, _: &crate::shell::DismissMenu, window, cx| {
                            this.escape(window, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .child(header)
                    .child(body),
            );
        Some(modal::window_overlay(window, overlay).into_any_element())
    }
}

fn field_label(text: &'static str) -> gpui::Div {
    div()
        .text_size(px(12.))
        .text_color(content(0.65))
        .child(text)
}

/// An agent-prefilled line the user reads but never edits.
fn read_only_row(label: &'static str, value: &str) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .text_size(px(11.))
                .text_color(content(0.5))
                .child(label),
        )
        .child(
            div()
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(content(0.85))
                .child(value.to_owned()),
        )
        .into_any_element()
}

/// The TTL choice nearest to the agent's suggestion.
fn ttl_default(suggested: u64) -> u64 {
    TTL_OPTIONS
        .iter()
        .map(|(seconds, _)| *seconds)
        .min_by_key(|seconds| seconds.abs_diff(suggested))
        .unwrap_or(vault::DEFAULT_TTL_SECONDS)
}

/// A simple strength heuristic: length milestones plus character-class
/// diversity, mapped to 1-4 segments and a Spanish label.
fn strength(value: &str) -> (usize, &'static str) {
    if value.is_empty() {
        return (0, "");
    }
    let classes = [
        value.chars().any(|c| c.is_ascii_lowercase()),
        value.chars().any(|c| c.is_ascii_uppercase()),
        value.chars().any(|c| c.is_ascii_digit()),
        value.chars().any(|c| !c.is_ascii_alphanumeric()),
    ]
    .into_iter()
    .filter(|present| *present)
    .count();
    let score = usize::from(value.len() >= 8)
        + usize::from(value.len() >= 12)
        + usize::from(value.len() >= 16)
        + usize::from(classes >= 3);
    let segments = score.clamp(1, 4);
    let label = match segments {
        1 => "Débil",
        2 => "Aceptable",
        3 => "Fuerte",
        _ => "Muy fuerte",
    };
    (segments, label)
}
