//! Native interaction cards rendered above the composer: generalized
//! `ask_user` forms and the Vault's inline credential request. The card never
//! blocks the UI thread; its resolution wakes the bridge worker (or the Vault
//! service) and the conversation removes it.
use super::*;
use crate::input;
use crate::interaction_ui;
use crate::primitives::option_index_for_key;
use crate::theme::*;
use gpui::{
    Animation, AnimationExt, AnyElement, App, Context, Entity, EventEmitter, FocusHandle,
    Focusable, KeyDownEvent, Role, SharedString, Subscription, Window, div, prelude::*, px,
};
use native_code_core::interact::{AskDecision, AskItem, AskKind, AskOption, PendingAskView};
use native_code_core::vault::{EntryView, PendingRequestView, RequestDecision, VaultService};
use std::sync::Arc;

/// Waits for an ask/Vault change notification or the safety timeout.
pub(crate) async fn wait_for_changes(
    changes: &async_channel::Receiver<()>,
    timeout: Duration,
    executor: &gpui::BackgroundExecutor,
) {
    use std::{
        future::{Future, poll_fn},
        pin::pin,
        task::Poll,
    };
    let timer = executor.timer(timeout);
    let received = changes.recv();
    let mut timer = pin!(timer);
    let mut received = pin!(received);
    poll_fn(|cx| {
        if received.as_mut().poll(cx).is_ready() {
            return Poll::Ready(());
        }
        timer.as_mut().poll(cx).map(|_| ())
    })
    .await;
}

/// The oldest pending interaction for `session`, plus the total queue length.
/// Runs on the background executor: polling never blocks the UI thread.
pub(crate) fn pending_snapshot(session: i64) -> Option<(Request, usize)> {
    let mut requests: Vec<Request> = native_code_core::interact::ask_service()
        .pending_requests()
        .into_iter()
        .filter(|view| view.session == session)
        .map(|view| Request::Ask { view })
        .collect();
    let vault_service = native_code_core::vault::global();
    if let Some(service) = &vault_service {
        let pending: Vec<PendingRequestView> = service
            .pending_requests()
            .into_iter()
            .filter(|view| view.session == session)
            .collect();
        if !pending.is_empty() {
            let entries = service.list(None, None, None).unwrap_or_default();
            requests.extend(pending.into_iter().map(|view| Request::Vault {
                view,
                entries: entries.clone(),
                service: Some(service.clone()),
            }));
        }
    }
    requests.sort_by_key(Request::created_ms);
    let queue_len = requests.len();
    requests
        .into_iter()
        .next()
        .map(|request| (request, queue_len))
}

/// The pending `ask_user` or Vault request `id` of `session`, for a card shown
/// outside its conversation.
pub(crate) fn request_for(session: i64, id: &str) -> Option<Request> {
    if let Some(view) = native_code_core::interact::ask_service()
        .pending_requests()
        .into_iter()
        .find(|view| view.session == session && view.id == id)
    {
        return Some(Request::Ask { view });
    }
    let service = native_code_core::vault::global()?;
    let view = service
        .pending_requests()
        .into_iter()
        .find(|view| view.session == session && view.id == id)?;
    Some(Request::Vault {
        view,
        entries: service.list(None, None, None).unwrap_or_default(),
        service: Some(service),
    })
}

#[derive(Clone)]
pub(crate) enum Request {
    Ask {
        view: PendingAskView,
    },
    Vault {
        view: PendingRequestView,
        entries: Vec<EntryView>,
        service: Option<Arc<VaultService>>,
    },
}

impl Request {
    pub(crate) fn id(&self) -> &str {
        match self {
            Self::Ask { view } => &view.id,
            Self::Vault { view, .. } => &view.id,
        }
    }

    pub(crate) fn created_ms(&self) -> i64 {
        match self {
            Self::Ask { view } => view.created_ms,
            Self::Vault { view, .. } => view.created_ms,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VaultMode {
    New,
    Existing,
}

pub(crate) struct Resolved {
    pub id: String,
}

pub(crate) struct InteractionCard {
    request: Request,
    queue_len: usize,
    focus: FocusHandle,
    focused: bool,
    /// Selected option labels per Ask item.
    selected: Vec<Vec<String>>,
    /// Inputs for text questions or the free-form "Other" option per Ask item.
    inputs: Vec<Option<Entity<input::Input>>>,
    active_item: usize,
    highlighted: Option<usize>,
    vault_mode: VaultMode,
    vault_selected: Option<String>,
    vault_secret: Option<Entity<input::Input>>,
    busy: bool,
    resolved: bool,
    narrow: bool,
    error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Resolved> for InteractionCard {}

impl Focusable for InteractionCard {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl InteractionCard {
    pub(crate) fn new(request: Request, queue_len: usize, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = Vec::new();
        let selected = match &request {
            Request::Ask { view } => vec![Vec::new(); view.items.len()],
            Request::Vault { .. } => Vec::new(),
        };
        let inputs = match &request {
            Request::Ask { view } => view
                .items
                .iter()
                .enumerate()
                .map(|(ix, item)| {
                    let needs_input = item.kind == AskKind::Text || item.allow_custom;
                    if !needs_input {
                        return None;
                    }
                    let placeholder: SharedString = if item.kind == AskKind::Text {
                        item.placeholder
                            .clone()
                            .unwrap_or_else(|| "Type your answer".into())
                            .into()
                    } else {
                        "Something else".into()
                    };
                    let input = cx.new(|cx| {
                        let mut field = input::Input::field(
                            item.prompt.clone(),
                            placeholder,
                            content(0.35),
                            cx,
                        );
                        field.set_font_size(12.5);
                        field
                    });
                    subscriptions.push(cx.subscribe(
                        &input,
                        move |this, field, _: &input::Changed, cx| {
                            let text = field.read(cx).content.trim().to_owned();
                            if let Request::Ask { view } = &this.request
                                && let Some(item) = view.items.get(ix)
                                && !item.multiple
                                && item.kind != AskKind::Text
                                && !text.is_empty()
                                && let Some(selected) = this.selected.get_mut(ix)
                            {
                                selected.clear();
                            }
                            this.error = None;
                            cx.notify();
                        },
                    ));
                    subscriptions.push(cx.subscribe(
                        &input,
                        move |this, _, _: &input::Submitted, cx| {
                            if this.ask_ready(cx) {
                                this.submit(cx);
                            }
                        },
                    ));
                    Some(input)
                })
                .collect(),
            Request::Vault { .. } => Vec::new(),
        };
        let vault_entries = match &request {
            Request::Vault { entries, .. } => entries.clone(),
            Request::Ask { .. } => Vec::new(),
        };
        let vault_mode = VaultMode::New;
        let vault_secret = match &request {
            Request::Vault { view, .. } => {
                let input = cx.new(|cx| {
                    let mut field = input::Input::field(
                        view.name.clone(),
                        "Paste the secret value",
                        content(0.35),
                        cx,
                    );
                    field.set_font_size(12.5);
                    // Keep the secret out of drawing, accessibility and clipboard.
                    field.set_secret(true);
                    field
                });
                subscriptions.push(cx.subscribe(&input, |this, _, _: &input::Changed, cx| {
                    this.error = None;
                    cx.notify();
                }));
                subscriptions.push(cx.subscribe(&input, |this, _, _: &input::Submitted, cx| {
                    if this.vault_ready(cx) {
                        this.submit(cx);
                    }
                }));
                Some(input)
            }
            Request::Ask { .. } => None,
        };
        let vault_selected = vault_entries.first().map(|entry| entry.id.clone());
        Self {
            request,
            queue_len,
            focus: cx.focus_handle(),
            focused: false,
            selected,
            inputs,
            active_item: 0,
            highlighted: None,
            vault_mode,
            vault_selected,
            vault_secret,
            busy: false,
            resolved: false,
            narrow: false,
            error: None,
            _subscriptions: subscriptions,
        }
    }

    pub(crate) fn id(&self) -> &str {
        self.request.id()
    }

    /// Leaves the keyboard where it is when the card appears, for a list that
    /// shows it next to its own selection.
    pub(crate) fn hold_focus(&mut self) {
        self.focused = true;
    }

    #[cfg(test)]
    pub(crate) fn is_resolved(&self) -> bool {
        self.resolved
    }

    fn ask_items(&self) -> Option<&[AskItem]> {
        match &self.request {
            Request::Ask { view } => Some(&view.items),
            Request::Vault { .. } => None,
        }
    }

    fn input_answered(&self, ix: usize, cx: &App) -> bool {
        self.inputs
            .get(ix)
            .and_then(|input| input.as_ref())
            .is_some_and(|input| !input.read(cx).content.trim().is_empty())
    }

    fn answered(&self, ix: usize, cx: &App) -> bool {
        self.selected
            .get(ix)
            .is_some_and(|selected| !selected.is_empty())
            || self.input_answered(ix, cx)
    }

    fn ask_ready(&self, cx: &App) -> bool {
        let Some(items) = self.ask_items() else {
            return false;
        };
        if items.is_empty() {
            return false;
        }
        let mut any = false;
        for (ix, item) in items.iter().enumerate() {
            let answered = self.answered(ix, cx);
            if item.required && !answered {
                return false;
            }
            any |= answered;
        }
        any
    }

    fn ask_answers(&self, cx: &App) -> Vec<Vec<String>> {
        let Some(items) = self.ask_items() else {
            return Vec::new();
        };
        items
            .iter()
            .enumerate()
            .map(|(ix, item)| {
                let mut answers = self.selected.get(ix).cloned().unwrap_or_default();
                if item.kind == AskKind::Text {
                    return self
                        .inputs
                        .get(ix)
                        .and_then(|input| input.as_ref())
                        .map(|input| input.read(cx).content.trim().to_owned())
                        .filter(|text| !text.is_empty())
                        .map(|text| vec![text])
                        .unwrap_or_default();
                }
                let text = self
                    .inputs
                    .get(ix)
                    .and_then(|input| input.as_ref())
                    .map(|input| input.read(cx).content.trim().to_owned())
                    .unwrap_or_default();
                if item.allow_custom && !text.is_empty() {
                    if !item.multiple {
                        answers.clear();
                    }
                    answers.push(text);
                }
                answers
            })
            .collect()
    }

    fn vault_ready(&self, cx: &App) -> bool {
        let Request::Vault { .. } = &self.request else {
            return false;
        };
        match self.vault_mode {
            VaultMode::New => self
                .vault_secret
                .as_ref()
                .is_some_and(|input| !input.read(cx).content.trim().is_empty()),
            VaultMode::Existing => self.vault_selected.is_some(),
        }
    }

    fn any_input_focused(&self, window: &Window, cx: &App) -> bool {
        self.inputs
            .iter()
            .flatten()
            .any(|input| input.read(cx).focus_handle(cx).is_focused(window))
            || self
                .vault_secret
                .as_ref()
                .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window))
    }

    fn choose(&mut self, ix: usize, oi: usize, cx: &mut Context<Self>) {
        let items = self
            .ask_items()
            .map(<[AskItem]>::to_vec)
            .unwrap_or_default();
        let Some(item) = items.get(ix).cloned() else {
            return;
        };
        let Some(option) = item.options.get(oi) else {
            return;
        };
        self.active_item = ix;
        self.highlighted = Some(oi);
        self.error = None;
        let label = option.label.clone();
        if let Some(selected) = self.selected.get_mut(ix) {
            if item.multiple {
                if selected.contains(&label) {
                    selected.retain(|value| value != &label);
                } else {
                    selected.push(label);
                }
            } else {
                *selected = vec![label];
                if let Some(input) = self.inputs.get(ix).and_then(|input| input.as_ref()) {
                    input.update(cx, |field, cx| field.set_text(String::new(), cx));
                }
            }
        }
        // A single confirm/simple choice is answered with one click; forms
        // keep their explicit submit button so several answers travel together.
        if items.len() == 1
            && (item.kind == AskKind::Confirm
                || (item.kind == AskKind::Select && !item.allow_custom))
        {
            self.submit(cx);
            return;
        }
        cx.notify();
    }

    fn choose_existing(&mut self, entry_id: String, cx: &mut Context<Self>) {
        self.vault_selected = Some(entry_id);
        self.error = None;
        cx.notify();
    }

    fn set_vault_mode(&mut self, mode: VaultMode, cx: &mut Context<Self>) {
        self.vault_mode = mode;
        self.error = None;
        if mode == VaultMode::Existing
            && self.vault_selected.is_none()
            && let Request::Vault { entries, .. } = &self.request
        {
            self.vault_selected = entries.first().map(|entry| entry.id.clone());
        }
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.resolved {
            return;
        }
        let id = self.request.id().to_owned();
        let result = match self.request.clone() {
            Request::Ask { .. } => {
                native_code_core::interact::ask_service().resolve_request(&id, AskDecision::Cancel)
            }
            Request::Vault { service, .. } => match service {
                Some(service) => service.resolve_request(&id, RequestDecision::Deny),
                None => Err("The vault service is unavailable.".into()),
            },
        };
        self.wipe_secrets(cx);
        self.finish(result, id, cx);
    }

    fn wipe_secrets(&mut self, cx: &mut Context<Self>) {
        if let Some(input) = &self.vault_secret {
            input.update(cx, |field, cx| field.set_text(String::new(), cx));
        }
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.resolved {
            return;
        }
        let id = self.request.id().to_owned();
        let request = self.request.clone();
        let result = match request {
            Request::Ask { .. } => {
                if !self.ask_ready(cx) {
                    self.error = Some("Answer the required questions first.".into());
                    cx.notify();
                    return;
                }
                let answers = self.ask_answers(cx);
                native_code_core::interact::ask_service()
                    .resolve_request(&id, AskDecision::Answer { answers })
            }
            Request::Vault { view, service, .. } => {
                if !self.vault_ready(cx) {
                    self.error = Some(match self.vault_mode {
                        VaultMode::New => {
                            "Paste the secret value or choose an existing entry.".into()
                        }
                        VaultMode::Existing => "Choose an existing vault entry.".into(),
                    });
                    cx.notify();
                    return;
                }
                let env_name =
                    sanitize_env_name(view.suggested_env_name.as_deref().unwrap_or("VAULT_SECRET"))
                        .unwrap_or_else(|| "VAULT_SECRET".into());
                let ttl_seconds = view.suggested_ttl_seconds.clamp(
                    native_code_core::vault::MIN_TTL_SECONDS,
                    native_code_core::vault::MAX_TTL_SECONDS,
                );
                let decision = match self.vault_mode {
                    VaultMode::New => {
                        let value = self
                            .vault_secret
                            .as_ref()
                            .map(|input| input.read(cx).content.to_string())
                            .unwrap_or_default();
                        RequestDecision::Approve {
                            value,
                            save: true,
                            ttl_seconds,
                            env_name,
                        }
                    }
                    VaultMode::Existing => RequestDecision::ApproveExisting {
                        entry_id: self.vault_selected.clone().unwrap_or_default(),
                        ttl_seconds,
                        env_name,
                    },
                };
                // The input is wiped as soon as the decision owns the value.
                if let Some(input) = &self.vault_secret {
                    input.update(cx, |field, cx| field.set_text(String::new(), cx));
                }
                match service {
                    Some(service) => service.resolve_request(&id, decision),
                    None => Err("The vault service is unavailable.".into()),
                }
            }
        };
        self.finish(result, id, cx);
    }

    fn finish(&mut self, result: Result<(), String>, id: String, cx: &mut Context<Self>) {
        match result {
            Ok(()) => {
                self.busy = false;
                self.resolved = true;
                self.error = None;
                cx.emit(Resolved { id });
            }
            Err(error) => {
                self.busy = false;
                self.error = Some(error);
            }
        }
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let modifiers = &event.keystroke.modifiers;
        let key = event.keystroke.key.to_ascii_lowercase();
        if key == "escape" {
            self.cancel(cx);
            cx.stop_propagation();
            return;
        }
        if (modifiers.control || modifiers.platform) && key == "enter" {
            if self.ask_ready(cx) || self.vault_ready(cx) {
                self.submit(cx);
            }
            cx.stop_propagation();
            return;
        }
        if self.any_input_focused(window, cx) {
            return;
        }
        let Some(items) = self.ask_items().map(<[AskItem]>::to_vec) else {
            // Vault card: Enter on the card itself approves when ready. The
            // footer buttons handle their own Enter/Space and stop propagation.
            if key == "enter" && self.vault_ready(cx) {
                self.submit(cx);
                cx.stop_propagation();
            }
            return;
        };
        if items.is_empty() || modifiers.platform || modifiers.control || modifiers.alt {
            return;
        }
        let ix = self.active_item.min(items.len() - 1);
        let item = &items[ix];
        let count = item.options.len();
        match key.as_str() {
            "up" | "down" if count > 0 => {
                let next = match (self.highlighted, key.as_str()) {
                    (None, "down") => 0,
                    (None, _) => count - 1,
                    (Some(h), "down") => (h + 1) % count,
                    (Some(h), _) => (h + count - 1) % count,
                };
                self.highlighted = Some(next);
            }
            "enter" | "space" => {
                if let Some(h) = self.highlighted {
                    if h < count {
                        self.choose(ix, h, cx);
                    }
                } else if self.ask_ready(cx) {
                    self.submit(cx);
                }
            }
            "left" if ix > 0 => {
                self.active_item = ix - 1;
                self.highlighted = None;
            }
            "right" if ix + 1 < items.len() => {
                self.active_item = ix + 1;
                self.highlighted = None;
            }
            _ => match option_index_for_key(&key) {
                Some(n) if n < count => self.choose(ix, n, cx),
                _ => return,
            },
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn option_row(
        &self,
        ix: usize,
        oi: usize,
        option: &AskOption,
        multiple: bool,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let highlighted = self.active_item == ix && self.highlighted == Some(oi);
        let disabled = self.busy || self.resolved;
        let description = (!option.description.is_empty()).then(|| option.description.clone());
        interaction_ui::option_row(interaction_ui::OptionRow {
            id: ("interaction-option", ix * 1024 + oi).into(),
            debug: Some(format!("interaction-option-{ix}-{oi}").into()),
            label: option.label.clone().into(),
            description: description.map(Into::into),
            keycap: Some(crate::primitives::option_keycap(oi).to_string()),
            selected,
            highlighted,
            multiple,
            disabled,
            aria: if multiple {
                Role::CheckBox
            } else {
                Role::RadioButton
            },
        })
        .when(!disabled, |d| {
            d.on_click(cx.listener(move |this, _, _, cx| this.choose(ix, oi, cx)))
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        this.choose(ix, oi, cx);
                        cx.stop_propagation();
                    }
                }))
        })
        .when(disabled && selected, |d| d.border_color(content(0.2)))
        .into_any_element()
    }

    fn ask_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let Request::Ask { view } = &self.request else {
            return div().into_any_element();
        };
        let items = view.items.clone();
        let total = items.len();
        let disabled = self.busy || self.resolved;
        let mut body = div().id("interaction-form").flex().flex_col().gap(px(14.));
        for (ix, item) in items.iter().enumerate() {
            let selected = self.selected.get(ix).cloned().unwrap_or_default();
            let multiple = item.multiple || item.kind == AskKind::MultiSelect;
            let mut block = div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .when(ix > 0, |d| {
                    d.pt(px(13.)).border_t_1().border_color(content(0.06))
                })
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.))
                        .when(total > 1, |d| {
                            d.child(
                                div()
                                    .mt(px(1.))
                                    .size(px(19.))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(content(0.07))
                                    .border_1()
                                    .border_color(content(0.1))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(10.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(content(0.6))
                                    .child((ix + 1).to_string()),
                            )
                        })
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .flex_wrap()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .text_size(px(13.5))
                                                .line_height(px(19.))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(content(0.96))
                                                .child(item.prompt.clone()),
                                        )
                                        .when(item.required, |d| {
                                            d.child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .text_color(content(0.38))
                                                    .child("Required"),
                                            )
                                        })
                                        .when(multiple && item.options.len() > 1, |d| {
                                            d.child(interaction_ui::pill(
                                                "Select all that apply",
                                                content(0.55),
                                            ))
                                        }),
                                )
                                .when(!item.description.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .text_size(px(12.))
                                            .line_height(px(17.))
                                            .text_color(content(0.54))
                                            .child(item.description.clone()),
                                    )
                                }),
                        ),
                );
            if !item.options.is_empty() {
                block = block.child(div().flex().flex_col().gap(px(4.)).children(
                    item.options.iter().enumerate().map(|(oi, option)| {
                        self.option_row(
                            ix,
                            oi,
                            option,
                            multiple,
                            selected.contains(&option.label),
                            cx,
                        )
                    }),
                ));
            }
            let show_input = item.kind == AskKind::Text
                || (item.allow_custom && !matches!(item.kind, AskKind::Confirm));
            if show_input {
                let placeholder = if item.kind == AskKind::Text {
                    item.placeholder.as_deref().unwrap_or("Type your answer")
                } else {
                    "Something else"
                };
                let field = self
                    .inputs
                    .get(ix)
                    .and_then(|input| input.as_ref())
                    .cloned();
                let mut shell = div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .min_h(px(36.))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(content(0.1))
                    .bg(content(0.025))
                    .when(disabled, |d| d.opacity(0.55))
                    .child(
                        icon(
                            if item.kind == AskKind::Text {
                                "pencil-edit"
                            } else {
                                "comment-add"
                            },
                            13.,
                        )
                        .text_color(content(0.4)),
                    );
                if item.allow_custom && item.kind != AskKind::Text {
                    shell = shell.child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(10.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(content(0.42))
                            .child("OTHER"),
                    );
                }
                if let Some(field) = field {
                    shell = shell.child(div().flex_1().min_w_0().child(field));
                } else {
                    shell = shell.child(
                        div()
                            .text_size(px(12.))
                            .text_color(content(0.35))
                            .child(placeholder.to_owned()),
                    );
                }
                block = block.child(shell);
            }
            body = body.child(block);
        }
        if let Some(error) = &self.error {
            body = body.child(interaction_ui::error_line(
                "interaction-error",
                error.clone(),
            ));
        }
        body.into_any_element()
    }

    fn vault_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let Request::Vault { view, entries, .. } = &self.request else {
            return div().into_any_element();
        };
        let entries = entries.clone();
        let disabled = self.busy || self.resolved;
        let mut body = div()
            .id("vault-interaction-form")
            .flex()
            .flex_col()
            .gap(px(12.));
        // Requested credential: name, kind and why the agent wants it.
        let mut facts = div()
            .flex()
            .flex_col()
            .gap(px(7.))
            .rounded(px(12.))
            .border_1()
            .border_color(content(0.07))
            .bg(content(0.025))
            .px(px(12.))
            .py(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(14.))
                            .line_height(px(19.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(content(0.96))
                            .child(view.name.clone()),
                    )
                    .child(interaction_ui::pill(view.kind.label(), content(0.6))),
            );
        if !view.description.is_empty() {
            facts = facts.child(
                div()
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(content(0.58))
                    .child(view.description.clone()),
            );
        }
        facts = facts.child(
            div()
                .flex()
                .items_start()
                .gap(px(6.))
                .pt(px(2.))
                .child(
                    icon("chatting", 12.)
                        .flex_shrink_0()
                        .mt(px(1.5))
                        .text_color(content(0.42)),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .text_color(content(0.72))
                        .child(view.reason.clone()),
                ),
        );
        if let Some(machine) = &view.machine {
            facts = facts.child(
                div()
                    .debug_selector(|| "vault-machine".into())
                    .flex()
                    .items_start()
                    .gap(px(6.))
                    .child(
                        icon("desktop", 12.)
                            .flex_shrink_0()
                            .mt(px(2.5))
                            .text_color(content(0.42)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(content(0.72))
                            .child(format!(
                                "Used on {machine}, only inside the commands that need it"
                            )),
                    ),
            );
        }
        body = body.child(facts);
        // Mode switch: paste a new secret or reuse one already in the vault.
        if !entries.is_empty() {
            let mut tabs = div()
                .flex()
                .gap(px(2.))
                .rounded(px(10.))
                .border_1()
                .border_color(content(0.08))
                .bg(content(0.02))
                .p(px(2.))
                .text_size(px(12.));
            for (mode, label) in [
                (VaultMode::New, "New secret".to_owned()),
                (
                    VaultMode::Existing,
                    format!("Use existing ({})", entries.len()),
                ),
            ] {
                let selected = self.vault_mode == mode;
                let (tab_id, tab_debug) = if mode == VaultMode::New {
                    (
                        SharedString::from("vault-interaction-mode-new"),
                        "vault-interaction-mode-new",
                    )
                } else {
                    (
                        SharedString::from("vault-interaction-mode-existing"),
                        "vault-interaction-mode-existing",
                    )
                };
                tabs = tabs.child(
                    div()
                        .id(tab_id)
                        .debug_selector(move || tab_debug.into())
                        .role(Role::RadioButton)
                        .aria_label(label.clone())
                        .aria_selected(selected)
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .justify_center()
                        .rounded(px(8.))
                        .px(px(10.))
                        .py(px(6.))
                        .text_size(px(12.))
                        .font_weight(if selected {
                            gpui::FontWeight::MEDIUM
                        } else {
                            gpui::FontWeight::NORMAL
                        })
                        .when(selected, |d| d.bg(content(0.1)).text_color(content(1.)))
                        .when(!selected, |d| {
                            d.text_color(content(0.55))
                                .cursor_pointer()
                                .hover(|s| s.bg(content(0.05)).text_color(content(0.9)))
                        })
                        .child(label)
                        .when(!disabled, |d| {
                            d.tab_index(0)
                                .focus(crate::primitives::focus_ring)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.set_vault_mode(mode, cx);
                                }))
                                .on_key_down(cx.listener(
                                    move |this, event: &KeyDownEvent, _, cx| {
                                        if matches!(event.keystroke.key.as_str(), "enter" | "space")
                                        {
                                            cx.stop_propagation();
                                            this.set_vault_mode(mode, cx);
                                        }
                                    },
                                ))
                        }),
                );
            }
            body = body.child(tabs);
        }
        match self.vault_mode {
            VaultMode::New => {
                let field = self.vault_secret.clone();
                let mut input_box = div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .min_h(px(38.))
                    .px(px(11.))
                    .py(px(7.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(content(0.12))
                    .bg(content(0.025))
                    .when(disabled, |d| d.opacity(0.55))
                    .child(interaction_ui::icon_tile("square-lock", content(0.55), 24.));
                if let Some(field) = field {
                    input_box = input_box.child(div().flex_1().min_w_0().child(field));
                }
                body = body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(interaction_ui::section_label("Secret value"))
                        .child(input_box)
                        .child(
                            div()
                                .flex()
                                .items_start()
                                .gap(px(5.))
                                .child(
                                    icon("shield-alert", 11.)
                                        .flex_shrink_0()
                                        .mt(px(2.))
                                        .text_color(content(0.38)),
                                )
                                .child(interaction_ui::helper_text(
                                    "Encrypted in the vault. The agent receives only a handle, never this value.",
                                )),
                        ),
                );
            }
            VaultMode::Existing => {
                let selected_id = self.vault_selected.clone();
                let mut list = div()
                    .id("vault-existing-entries")
                    .max_h(px(196.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(4.));
                for entry in &entries {
                    let selected = selected_id.as_deref() == Some(entry.id.as_str());
                    let entry_id = entry.id.clone();
                    let meta = format!("{} · {} chars", entry.kind.label(), entry.length);
                    list = list.child(
                        interaction_ui::option_row(interaction_ui::OptionRow {
                            id: SharedString::from(format!("vault-existing-{}", entry.id)).into(),
                            debug: None,
                            label: entry.name.clone().into(),
                            description: Some(meta.into()),
                            keycap: None,
                            selected,
                            highlighted: false,
                            multiple: false,
                            disabled,
                            aria: Role::RadioButton,
                        })
                        .when(!disabled, |d| {
                            d.tab_index(0)
                                .focus(crate::primitives::focus_ring)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.choose_existing(entry_id.clone(), cx);
                                }))
                                .on_key_down({
                                    let entry_id = entry.id.clone();
                                    cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                                        if matches!(event.keystroke.key.as_str(), "enter" | "space")
                                        {
                                            cx.stop_propagation();
                                            this.choose_existing(entry_id.clone(), cx);
                                        }
                                    })
                                })
                        }),
                    );
                }
                body = body.child(list);
            }
        }
        if let Some(error) = &self.error {
            body = body.child(interaction_ui::error_line(
                "vault-interaction-error",
                error.clone(),
            ));
        }
        body.into_any_element()
    }

    fn footer(
        &self,
        deny_label: &'static str,
        approve_label: &'static str,
        can_submit: bool,
        danger_deny: bool,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = self.busy || self.resolved;
        let disabled = busy || !can_submit;
        let deny_kind = if danger_deny {
            interaction_ui::ButtonKind::Destructive
        } else {
            interaction_ui::ButtonKind::Secondary
        };
        let deny_id = if danger_deny {
            "vault-interaction-deny"
        } else {
            "interaction-cancel"
        };
        let deny = interaction_ui::button(deny_id, deny_label, deny_kind, busy).when(!busy, |d| {
            d.on_click(cx.listener(|this, _, _, cx| this.cancel(cx)))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        cx.stop_propagation();
                        this.cancel(cx);
                    }
                }))
        });
        let submit_id = if danger_deny {
            "vault-interaction-approve"
        } else {
            "interaction-submit"
        };
        let submit = interaction_ui::button(
            submit_id,
            approve_label,
            interaction_ui::ButtonKind::Primary,
            disabled,
        )
        .when(!busy, |d| {
            d.on_click(cx.listener(|this, _, _, cx| {
                if this.vault_ready(cx) || this.ask_ready(cx) {
                    this.submit(cx);
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    if this.vault_ready(cx) || this.ask_ready(cx) {
                        this.submit(cx);
                    }
                }
            }))
        })
        .when(busy, |d| {
            d.child(interaction_ui::spinner(
                SharedString::from(if danger_deny {
                    "vault-interaction-spinner"
                } else {
                    "interaction-spinner"
                }),
                reduced,
            ))
        })
        .when(self.resolved, |d| {
            d.child(icon("check", 12.).flex_shrink_0())
        });
        let hint = if self.resolved {
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        icon("check-circle-2", 14.)
                            .text_color(crate::status::State::Completed.tone()),
                    )
                    .child(div().text_size(px(11.5)).text_color(content(0.6)).child(
                        if danger_deny {
                            "Decision sent"
                        } else {
                            "Answer sent"
                        },
                    ))
                    .into_any_element(),
            )
        } else {
            Some(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_x(px(8.))
                    .gap_y(px(4.))
                    .text_size(px(11.))
                    .text_color(content(0.42))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(interaction_ui::hint_keycap("Esc", false))
                            .child("Cancel"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(content(0.5))
                                    .child("Ctrl+Enter"),
                            )
                            .child("Send"),
                    )
                    .into_any_element(),
            )
        };
        interaction_ui::footer(
            hint,
            vec![deny.into_any_element(), submit.into_any_element()],
            self.pad(),
        )
        .into_any_element()
    }

    fn pad(&self) -> f32 {
        interaction_ui::compact_pad(self.narrow)
    }
}

impl Conversation {
    /// Applies the latest pending ask/vault snapshot for this session. Keeps an
    /// open card stable across polls and opens the next queued request when the
    /// current one is answered or disappears (expired/cancelled elsewhere).
    pub(crate) fn sync_interaction(
        &mut self,
        snapshot: Option<(Request, usize)>,
        cx: &mut Context<Self>,
    ) {
        if let Some((card, _)) = &self.interaction_card {
            let current = card.read(cx).id().to_owned();
            if snapshot
                .as_ref()
                .is_some_and(|(request, _)| request.id() == current)
            {
                return;
            }
            // The card was answered in another surface, expired, or its turn
            // ended: drop it so the next pending request can take its place.
            self.interaction_card = None;
            if self.busy && self.approvals.is_empty() && self.questions.is_empty() {
                self.status = "Working…".into();
            }
            cx.emit(SessionChanged);
            cx.notify();
        }
        let Some((request, queue_len)) = snapshot else {
            return;
        };
        let vault = matches!(request, Request::Vault { .. });
        let card = cx.new(|cx| InteractionCard::new(request, queue_len, cx));
        let events = cx.subscribe(&card, |this, _, resolved: &Resolved, cx| {
            let matches = this
                .interaction_card
                .as_ref()
                .is_some_and(|(card, _)| card.read(cx).id() == resolved.id);
            if !matches {
                return;
            }
            this.interaction_card = None;
            if this.busy {
                this.status = if !this.approvals.is_empty() {
                    "Waiting for approval"
                } else if !this.questions.is_empty() {
                    "Waiting for your answer"
                } else {
                    "Working…"
                }
                .into();
            }
            cx.emit(SessionChanged);
            cx.notify();
            this.refresh_interaction(cx);
        });
        self.interaction_card = Some((card, vec![events]));
        self.status = if vault {
            "Waiting for your secret"
        } else {
            "Waiting for your answer"
        }
        .into();
        cx.emit(SessionChanged);
        cx.notify();
    }

    /// One-shot refresh, used right after answering so the next queued card
    /// appears without waiting for the periodic poll.
    pub(crate) fn refresh_interaction(&mut self, cx: &mut Context<Self>) {
        let session = self.summary.id;
        let work = cx
            .background_executor()
            .spawn(async move { pending_snapshot(session) });
        cx.spawn(async move |this, cx| {
            let snapshot = work.await;
            let _ = this.update(cx, |this, cx| this.sync_interaction(snapshot, cx));
        })
        .detach();
    }

    /// The inline interaction card above the composer, when one is pending.
    pub(crate) fn interaction_overlay(&self) -> Option<AnyElement> {
        let (card, _) = self.interaction_card.as_ref()?;
        Some(card.clone().into_any_element())
    }
}

fn sanitize_env_name(name: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty() || name.len() > 64 {
        return None;
    }
    let mut chars = name.chars();
    let first = chars.next()?;
    if !(first.is_ascii_alphabetic() || first == '_') {
        return None;
    }
    chars
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        .then(|| name.to_owned())
}

impl Render for InteractionCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focused {
            self.focused = true;
            let focus = self.focus.clone();
            window.defer(cx, move |window, cx| window.focus(&focus, cx));
        }
        self.narrow = interaction_ui::is_narrow(Some(window.viewport_size().width));
        let reduced = cx.reduce_motion();
        let vault = matches!(&self.request, Request::Vault { .. });
        let (glyph, overline, title, subtitle) = match &self.request {
            Request::Ask { view } => {
                let has_title =
                    !view.title.trim().is_empty() && view.title != "The agent has a question";
                let title = if has_title {
                    view.title.clone()
                } else {
                    "Question from the agent".to_owned()
                };
                let subtitle = view.description.clone();
                (
                    "sparkles",
                    "QUESTION FROM THE AGENT".to_owned(),
                    title,
                    subtitle,
                )
            }
            Request::Vault { view, .. } => (
                "square-lock",
                "VAULT REQUEST".to_owned(),
                "Secret requested".to_owned(),
                if view.description.is_empty() {
                    "The agent is asking for a credential. It never sees the value.".to_owned()
                } else {
                    view.description.clone()
                },
            ),
        };
        let active_state = if self.resolved {
            crate::status::State::Completed
        } else {
            crate::status::State::NeedsYou
        };
        let mut right = div().flex().flex_col().items_end().gap(px(5.));
        if self.queue_len > 1 {
            right = right.child(interaction_ui::pill(
                format!("1 of {}", self.queue_len),
                content(0.55),
            ));
        }
        right = right.child(
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .child(interaction_ui::attention_dot(
                    SharedString::from(format!("interaction-wait-dot-{}", self.request.id())),
                    active_state,
                    reduced,
                ))
                .child(
                    div()
                        .text_size(px(10.5))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(if self.resolved {
                            crate::status::State::Completed.tone()
                        } else {
                            content(0.5)
                        })
                        .child(if self.resolved {
                            "Answered"
                        } else {
                            "Waiting for you"
                        }),
                ),
        );
        let pad = self.pad();
        let body = if vault {
            self.vault_body(cx)
        } else {
            self.ask_body(cx)
        };
        let approve_label = match (&self.request, self.vault_mode) {
            (Request::Vault { .. }, VaultMode::New) => "Save and allow",
            (Request::Vault { .. }, VaultMode::Existing) => "Allow use",
            _ => "Send answer",
        };
        let footer = self.footer(
            if vault { "Deny" } else { "Cancel" },
            approve_label,
            if vault {
                self.vault_ready(cx)
            } else {
                self.ask_ready(cx)
            },
            vault,
            reduced,
            cx,
        );
        let header = interaction_ui::header(
            interaction_ui::Header {
                overline: Some(overline.into()),
                title: title.clone().into(),
                subtitle: (!subtitle.is_empty()).then(|| subtitle.into()),
                glyph,
                glyph_tone: picked_accent(),
                right: Some(right.into_any_element()),
            },
            self.narrow,
        );
        let scroll = div()
            .id("interaction-scroll")
            .max_h(px(if self.narrow { 300. } else { 360. }))
            .overflow_y_scroll()
            .px(px(pad))
            .pb(px(6.))
            .min_w_0()
            .child(body);
        let card = interaction_ui::card_shell(
            SharedString::from(format!("interaction-card-{}", self.request.id())),
            self.focus.is_focused(window),
        )
        .debug_selector(|| "interaction-card".into())
        .key_context("InteractionCard")
        .track_focus(&self.focus)
        .on_key_down(cx.listener(Self::key))
        .on_action(cx.listener(|this, _: &crate::shell::DismissMenu, _, cx| {
            this.cancel(cx);
            cx.stop_propagation();
        }))
        .role(Role::Group)
        .aria_label(title)
        .mb(px(8.))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                if !this.any_input_focused(window, cx) && !this.focus.is_focused(window) {
                    window.focus(&this.focus, cx);
                }
            }),
        )
        .child(
            div()
                .relative()
                .flex()
                .flex_col()
                .min_w_0()
                .child(header)
                .child(scroll)
                .child(footer),
        );
        if reduced || self.busy {
            card.into_any_element()
        } else {
            card.with_animation(
                SharedString::from(format!("interaction-card-enter-{}", self.request.id())),
                Animation::new(interaction_ui::ENTER).with_easing(interaction_ui::ease_out),
                |d, t| d.opacity(t).top(px(5. * (1. - t))),
            )
            .into_any_element()
        }
    }
}

/// Serializes tests that use the process-wide `ask_user` / Vault brokers:
/// their pending requests are shared by every test in the binary.
#[cfg(test)]
pub(crate) static INTERACT_TEST_LOCK: std::sync::LazyLock<std::sync::Mutex<()>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(()));

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{
        Bounds, TestAppContext, VisualTestContext, WindowBounds, WindowOptions, point, size,
    };
    use native_code_core::interact::{AskInput, AskItem, AskKind, AskOption};
    use native_code_core::vault::{EntryInput, EntryKind, Scope, SecretRequestInput};
    use std::cell::RefCell;
    use std::rc::Rc;

    fn option(label: &str) -> AskOption {
        AskOption {
            id: label.to_lowercase(),
            label: label.into(),
            description: String::new(),
        }
    }

    fn item(id: &str, prompt: &str, kind: AskKind) -> AskItem {
        AskItem {
            id: id.into(),
            prompt: prompt.into(),
            description: String::new(),
            kind,
            multiple: kind == AskKind::MultiSelect,
            allow_custom: matches!(kind, AskKind::Text | AskKind::Select | AskKind::MultiSelect),
            required: true,
            placeholder: None,
            options: Vec::new(),
        }
    }

    fn click(visual: &mut VisualTestContext, selector: &'static str) {
        visual.refresh().unwrap();
        let bounds = visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing debug selector {selector}"));
        visual.simulate_click(bounds.center(), Default::default());
        visual.refresh().unwrap();
    }

    #[gpui::test]
    fn ask_card_collects_a_form_and_returns_answers_to_the_waiting_tool(cx: &mut TestAppContext) {
        let _guard = INTERACT_TEST_LOCK
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        cx.update(|cx| cx.set_reduce_motion(true));
        let mut select = item("db", "Which database?", AskKind::Select);
        select.options = vec![option("SQLite"), option("Postgres")];
        let mut multi = item("targets", "Targets?", AskKind::MultiSelect);
        multi.options = vec![option("Web"), option("Desktop")];
        let text = item("notes", "Release notes?", AskKind::Text);
        let input = AskInput {
            title: "Release".into(),
            description: "Confirm the rollout".into(),
            items: vec![select, multi, text],
        };
        let worker_input = input.clone();
        let worker = std::thread::spawn(move || {
            native_code_core::interact::ask_service().ask(41, worker_input, Duration::from_secs(10))
        });
        let mut view = None;
        for _ in 0..400 {
            view = native_code_core::interact::ask_service()
                .pending_requests()
                .into_iter()
                .find(|request| request.session == 41);
            if view.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let request = Request::Ask {
            view: view.unwrap(),
        };
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| InteractionCard::new(request, 2, cx))
            })
            .unwrap()
        });
        let resolved = Rc::new(RefCell::new(Vec::new()));
        let sink = resolved.clone();
        let _sub = window
            .update(cx, |_, _, cx| {
                cx.subscribe(&cx.entity(), move |_, _, event: &Resolved, _| {
                    sink.borrow_mut().push(event.id.clone());
                })
            })
            .unwrap();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("interaction-card").is_some());
        // Pick Postgres (single select, allow custom keeps submit explicit).
        click(visual, "interaction-option-0-1");
        click(visual, "interaction-option-1-0");
        click(visual, "interaction-option-1-1");
        window
            .update(visual, |card, _, cx| {
                let field = card.inputs[2].as_ref().unwrap();
                field.update(cx, |field, cx| {
                    field.set_text("Ship it".into(), cx);
                });
                assert!(card.ask_ready(cx));
            })
            .unwrap();
        click(visual, "interaction-submit");
        let outcome = worker.join().unwrap().unwrap();
        assert_eq!(outcome.status, "answered");
        assert_eq!(outcome.answers["db"], "Postgres");
        assert_eq!(
            outcome.answers["targets"],
            serde_json::json!(["Web", "Desktop"])
        );
        assert_eq!(outcome.answers["notes"], "Ship it");
        assert_eq!(resolved.borrow().len(), 1);
    }

    #[gpui::test]
    fn confirm_choice_answers_on_click_and_cancel_denies(cx: &mut TestAppContext) {
        let _guard = INTERACT_TEST_LOCK
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        cx.update(|cx| cx.set_reduce_motion(true));
        // One-click Yes/No confirmation.
        let input = AskInput {
            title: "Deploy".into(),
            description: String::new(),
            items: vec![AskItem {
                options: vec![option("Yes"), option("No")],
                ..item("ok", "Deploy now?", AskKind::Confirm)
            }],
        };
        let worker = std::thread::spawn(move || {
            native_code_core::interact::ask_service().ask(42, input, Duration::from_secs(10))
        });
        let mut view = None;
        for _ in 0..400 {
            view = native_code_core::interact::ask_service()
                .pending_requests()
                .into_iter()
                .find(|request| request.session == 42);
            if view.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    InteractionCard::new(
                        Request::Ask {
                            view: view.unwrap(),
                        },
                        1,
                        cx,
                    )
                })
            })
            .unwrap()
        });
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        click(visual, "interaction-option-0-0");
        let outcome = worker.join().unwrap().unwrap();
        assert_eq!(outcome.answers["ok"], "Yes");

        // Cancelling returns a clean error to the waiting agent.
        let input = AskInput {
            title: "Other".into(),
            description: String::new(),
            items: vec![item("notes", "Anything?", AskKind::Text)],
        };
        let worker = std::thread::spawn(move || {
            native_code_core::interact::ask_service().ask(43, input, Duration::from_secs(10))
        });
        let mut view = None;
        for _ in 0..400 {
            view = native_code_core::interact::ask_service()
                .pending_requests()
                .into_iter()
                .find(|request| request.session == 43);
            if view.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    InteractionCard::new(
                        Request::Ask {
                            view: view.unwrap(),
                        },
                        1,
                        cx,
                    )
                })
            })
            .unwrap()
        });
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        click(visual, "interaction-cancel");
        let error = worker.join().unwrap().unwrap_err();
        assert!(error.contains("cancelled"));
    }

    #[gpui::test]
    fn vault_card_saves_new_secret_or_uses_existing_entry(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let dir = std::env::temp_dir().join(format!(
            "native-code-interaction-card-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let service =
            Arc::new(native_code_core::vault::VaultService::start(dir.join("vault")).unwrap());
        // A passphrase keeps the test away from the user's own keyring.
        service
            .initialize(
                native_code_core::vault::KeyMode::Passphrase,
                Some("fixture-passphrase"),
            )
            .unwrap();
        let existing = service
            .add_entry(EntryInput {
                name: "Stripe".into(),
                kind: EntryKind::ApiKey,
                value: Some("fixture-existing-0001".into()),
                notes: String::new(),
                tags: Vec::new(),
                scope: Scope::Global,
            })
            .unwrap();

        // Existing entry: select it and allow use without retyping the secret.
        let worker = {
            let service = service.clone();
            std::thread::spawn(move || {
                service.request_secret(
                    51,
                    SecretRequestInput {
                        name: "Stripe".into(),
                        kind: EntryKind::ApiKey,
                        description: "Use the saved key".into(),
                        reason: "Run a billing check".into(),
                        scope: Scope::Global,
                        ttl_seconds: 600,
                        env_name: Some("STRIPE_KEY".into()),
                        machine: Some("MacBook".into()),
                    },
                    Duration::from_secs(10),
                )
            })
        };
        let mut view = None;
        for _ in 0..400 {
            view = service.pending_requests().into_iter().next();
            if view.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let service_handle = service.clone();
        let request = Request::Vault {
            view: view.unwrap(),
            entries: service.list(None, None, None).unwrap(),
            service: Some(service_handle),
        };
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| InteractionCard::new(request, 1, cx))
            })
            .unwrap()
        });
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();
        assert!(
            visual.debug_bounds("vault-machine").is_some(),
            "the card names the machine that will use it"
        );
        click(visual, "vault-interaction-mode-existing");
        window
            .read_with(visual, |card, _| {
                assert!(matches!(card.vault_mode, VaultMode::Existing));
                assert!(card.vault_selected.is_some());
            })
            .unwrap();
        click(visual, "vault-interaction-approve");
        let outcome = worker.join().unwrap().unwrap();
        assert_eq!(outcome.entry_id.as_deref(), Some(existing.id.as_str()));
        assert_eq!(service.list(None, None, None).unwrap().len(), 1);
        assert!(
            !serde_json::to_string(&outcome)
                .unwrap()
                .contains("fixture-existing-0001")
        );

        // New secret: masked input goes straight to the vault; the agent gets a handle.
        let worker = {
            let service = service.clone();
            std::thread::spawn(move || {
                service.request_secret(
                    52,
                    SecretRequestInput {
                        name: "OpenAI".into(),
                        kind: EntryKind::ApiKey,
                        description: String::new(),
                        reason: "Call the API".into(),
                        scope: Scope::Global,
                        ttl_seconds: 600,
                        env_name: Some("OPENAI_API_KEY".into()),
                        machine: None,
                    },
                    Duration::from_secs(10),
                )
            })
        };
        let mut view = None;
        for _ in 0..400 {
            view = service.pending_requests().into_iter().next();
            if view.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let request = Request::Vault {
            view: view.unwrap(),
            entries: service.list(None, None, None).unwrap(),
            service: Some(service.clone()),
        };
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| InteractionCard::new(request, 1, cx))
            })
            .unwrap()
        });
        window
            .update(cx, |card, _, cx| {
                let input = card.vault_secret.as_ref().unwrap();
                input.update(cx, |field, cx| {
                    field.set_text("fixture-new-secret-0002".into(), cx);
                });
            })
            .unwrap();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        click(visual, "vault-interaction-approve");
        let outcome = worker.join().unwrap().unwrap();
        assert_eq!(outcome.status, "approved");
        assert!(
            !serde_json::to_string(&outcome)
                .unwrap()
                .contains("fixture-new-secret-0002")
        );
        assert_eq!(service.list(None, None, None).unwrap().len(), 2);
        window
            .update(cx, |card, _, cx| {
                assert!(
                    card.vault_secret
                        .as_ref()
                        .unwrap()
                        .read(cx)
                        .content
                        .is_empty()
                );
                assert!(card.is_resolved());
            })
            .unwrap();
    }

    #[gpui::test]
    fn a_card_fits_a_narrow_window_and_surfaces_validation_errors(cx: &mut TestAppContext) {
        let _guard = INTERACT_TEST_LOCK
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        cx.update(|cx| cx.set_reduce_motion(true));
        let input = AskInput {
            title: "Deploy target".into(),
            description: "Where should this go?".into(),
            items: vec![item("target", "Which environment?", AskKind::Text)],
        };
        let worker = std::thread::spawn(move || {
            native_code_core::interact::ask_service().ask(44, input, Duration::from_secs(10))
        });
        let mut view = None;
        for _ in 0..400 {
            view = native_code_core::interact::ask_service()
                .pending_requests()
                .into_iter()
                .find(|request| request.session == 44);
            if view.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let request = Request::Ask {
            view: view.unwrap(),
        };
        let window = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(360.), px(700.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| cx.new(|cx| InteractionCard::new(request, 1, cx)),
            )
            .unwrap()
        });
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();
        let card = visual.debug_bounds("interaction-card").unwrap();
        assert!(
            card.size.width <= px(360.),
            "the interaction card fits a 360px window: {card:?}"
        );
        // Submitting an unanswered required question surfaces the inline error.
        window
            .update(visual, |card, _, cx| card.submit(cx))
            .unwrap();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("interaction-error").is_some());
        let card = visual.debug_bounds("interaction-card").unwrap();
        for selector in ["interaction-cancel", "interaction-submit"] {
            let bounds = visual
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("missing {selector}"));
            assert!(
                bounds.left() >= card.left()
                    && bounds.right() <= card.right()
                    && bounds.bottom() <= card.bottom(),
                "{selector} stays inside the card at narrow width"
            );
        }
        // Typing clears the error and lets the primary action submit.
        window
            .update(visual, |card, _, cx| {
                card.inputs[0].as_ref().unwrap().update(cx, |field, cx| {
                    field.set_text("staging".into(), cx);
                });
            })
            .unwrap();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("interaction-error").is_none());
        click(visual, "interaction-submit");
        let outcome = worker.join().unwrap().unwrap();
        assert_eq!(outcome.answers["target"], "staging");
        assert!(visual.debug_bounds("interaction-card").is_some());
        window
            .update(visual, |card, _, _| {
                assert!(card.is_resolved());
                assert!(!card.busy);
            })
            .unwrap();
    }
}
