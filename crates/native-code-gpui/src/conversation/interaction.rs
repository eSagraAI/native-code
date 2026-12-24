//! Native interaction cards rendered above the composer: generalized
//! `ask_user` forms and the Vault's inline credential request. The card never
//! blocks the UI thread; its resolution wakes the bridge worker (or the Vault
//! service) and the conversation removes it.
use super::*;
use crate::input;
use crate::primitives::{keycap, option_index_for_key, option_keycap};
use crate::theme::*;
use gpui::{
    Animation, AnimationExt, AnyElement, App, Context, Entity, EventEmitter, FocusHandle,
    Focusable, Hsla, KeyDownEvent, Role, SharedString, Subscription, Window, div, prelude::*, px,
};
use native_code_core::interact::{AskDecision, AskItem, AskKind, AskOption, PendingAskView};
use native_code_core::vault::{EntryView, PendingRequestView, RequestDecision, VaultService};
use std::sync::Arc;
use std::time::Duration;

const RADIUS: f32 = crate::tokens::radius::LG;
const ENTER: Duration = Duration::from_millis(220);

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
        div()
            .id(("interaction-option", ix * 1024 + oi))
            .debug_selector(move || format!("interaction-option-{ix}-{oi}"))
            .role(if multiple {
                Role::CheckBox
            } else {
                Role::RadioButton
            })
            .aria_label(option.label.clone())
            .aria_selected(selected)
            .tab_index(0)
            .focus(crate::primitives::focus_ring)
            .group("interaction-option")
            .flex()
            .items_start()
            .gap(px(10.))
            .px(px(8.))
            .py(px(7.))
            .rounded(px(8.))
            .border_1()
            .border_color(if selected {
                content(0.18)
            } else {
                content(0.06)
            })
            .bg(content(if selected {
                0.07
            } else if highlighted {
                0.05
            } else {
                0.02
            }))
            .hover(|s| s.bg(content(0.06)))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.choose(ix, oi, cx)))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    this.choose(ix, oi, cx);
                    cx.stop_propagation();
                }
            }))
            .child(keycap(
                if selected && multiple {
                    icon("check", 12.)
                        .text_color(inverse_ink())
                        .into_any_element()
                } else {
                    div()
                        .child(option_keycap(oi).to_string())
                        .into_any_element()
                },
                selected,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .line_height(px(17.))
                            .text_color(content(if selected { 1. } else { 0.86 }))
                            .child(option.label.clone()),
                    )
                    .when(!option.description.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(11.))
                                .line_height(px(15.))
                                .text_color(content(0.5))
                                .child(option.description.clone()),
                        )
                    }),
            )
            .when(selected && !multiple, |d| {
                d.child(icon("check", 13.).text_color(content(0.7)))
            })
            .into_any_element()
    }

    fn ask_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let Request::Ask { view } = &self.request else {
            return div().into_any_element();
        };
        let items = view.items.clone();
        let mut body = div()
            .id("interaction-form")
            .px(px(14.))
            .pb(px(8.))
            .flex()
            .flex_col()
            .gap(px(12.));
        for (ix, item) in items.iter().enumerate() {
            let selected = self.selected.get(ix).cloned().unwrap_or_default();
            let multiple = item.multiple || item.kind == AskKind::MultiSelect;
            let block = div().flex().flex_col().gap(px(6.)).child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(content(0.96))
                            .child(item.prompt.clone()),
                    )
                    .when(!item.description.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(11.5))
                                .line_height(px(16.))
                                .text_color(content(0.5))
                                .child(item.description.clone()),
                        )
                    })
                    .when(multiple, |d| {
                        d.child(
                            div()
                                .text_size(px(11.))
                                .text_color(content(0.45))
                                .child("Select all that apply"),
                        )
                    }),
            );
            if !item.options.is_empty() {
                body = body.child(block.child(div().flex().flex_col().gap(px(3.)).children(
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
                )));
            } else {
                body = body.child(block);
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
                    .px(px(9.))
                    .py(px(6.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(content(0.1))
                    .bg(content(0.03));
                if item.allow_custom && item.kind != AskKind::Text {
                    shell = shell.child(
                        div()
                            .text_size(px(11.))
                            .text_color(content(0.4))
                            .child("Other"),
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
                body = body.child(shell);
            }
        }
        if let Some(error) = &self.error {
            body = body.child(
                div()
                    .id("interaction-error")
                    .role(Role::Alert)
                    .text_size(px(11.5))
                    .line_height(px(16.))
                    .text_color(status_fail())
                    .child(error.clone()),
            );
        }
        body.into_any_element()
    }

    fn vault_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let Request::Vault { view, entries, .. } = &self.request else {
            return div().into_any_element();
        };
        let entries = entries.clone();
        let mut body = div()
            .id("vault-interaction-form")
            .px(px(14.))
            .pb(px(8.))
            .flex()
            .flex_col()
            .gap(px(10.));
        let mut facts = div().flex().flex_col().gap(px(3.)).child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(content(0.96))
                        .child(view.name.clone()),
                )
                .child(
                    div()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(content(0.12))
                        .px(px(5.))
                        .py(px(1.))
                        .text_size(px(10.))
                        .text_color(content(0.55))
                        .child(view.kind.label()),
                ),
        );
        if !view.description.is_empty() {
            facts = facts.child(
                div()
                    .text_size(px(11.5))
                    .line_height(px(16.5))
                    .text_color(content(0.58))
                    .child(view.description.clone()),
            );
        }
        facts = facts.child(
            div()
                .text_size(px(11.5))
                .line_height(px(16.5))
                .text_color(content(0.72))
                .child(format!("Reason: {}", view.reason)),
        );
        body = body.child(facts);
        if !entries.is_empty() {
            let can_existing = true;
            let mut tabs = div()
                .flex()
                .gap(px(2.))
                .rounded(px(8.))
                .border_1()
                .border_color(content(0.1))
                .p(px(2.))
                .text_size(px(12.));
            for (mode, label) in [
                (VaultMode::New, "New secret".to_owned()),
                (
                    VaultMode::Existing,
                    format!("Use existing ({})", entries.len()),
                ),
            ] {
                if mode == VaultMode::Existing && !can_existing {
                    continue;
                }
                let selected = self.vault_mode == mode;
                tabs = tabs.child(
                    div()
                        .id(SharedString::from(format!(
                            "vault-interaction-mode-{}",
                            if mode == VaultMode::New {
                                "new"
                            } else {
                                "existing"
                            }
                        )))
                        .role(Role::RadioButton)
                        .aria_label(label.clone())
                        .aria_selected(selected)
                        .tab_index(0)
                        .focus(crate::primitives::focus_ring)
                        .flex_1()
                        .flex()
                        .justify_center()
                        .rounded(px(6.))
                        .px(px(10.))
                        .py(px(5.))
                        .when(selected, |d| d.bg(content(0.1)).text_color(content(1.)))
                        .when(!selected, |d| {
                            d.text_color(content(0.55))
                                .cursor_pointer()
                                .hover(|s| s.text_color(content(0.9)))
                        })
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_vault_mode(mode, cx);
                        }))
                        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                cx.stop_propagation();
                                this.set_vault_mode(mode, cx);
                            }
                        })),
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
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(content(0.12))
                    .bg(content(0.03))
                    .child(icon("key", 13.).text_color(content(0.45)));
                if let Some(field) = field {
                    input_box = input_box.child(div().flex_1().min_w_0().child(field));
                }
                body = body
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(content(0.5))
                                    .child("Secret value"),
                            )
                            .child(input_box)
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .line_height(px(15.))
                                    .text_color(content(0.4))
                                    .child("Encrypted in the vault. The agent receives only a handle, never this value."),
                            ),
                    );
            }
            VaultMode::Existing => {
                let selected_id = self.vault_selected.clone();
                let mut list = div()
                    .id("vault-existing-entries")
                    .max_h(px(190.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(3.));
                for entry in &entries {
                    let selected = selected_id.as_deref() == Some(entry.id.as_str());
                    let entry_id = entry.id.clone();
                    let label = entry.name.clone();
                    let meta = format!("{} · {} chars", entry.kind.label(), entry.length);
                    list = list.child(
                        div()
                            .id(SharedString::from(format!("vault-existing-{}", entry.id)))
                            .role(Role::RadioButton)
                            .aria_label(label.clone())
                            .aria_selected(selected)
                            .tab_index(0)
                            .focus(crate::primitives::focus_ring)
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .px(px(8.))
                            .py(px(7.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(if selected {
                                content(0.18)
                            } else {
                                content(0.06)
                            })
                            .bg(content(if selected { 0.07 } else { 0.02 }))
                            .cursor_pointer()
                            .hover(|s| s.bg(content(0.06)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.choose_existing(entry_id.clone(), cx);
                            }))
                            .on_key_down({
                                let entry_id = entry.id.clone();
                                cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                        cx.stop_propagation();
                                        this.choose_existing(entry_id.clone(), cx);
                                    }
                                })
                            })
                            .child(
                                div()
                                    .size(px(14.))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(content(if selected { 0.65 } else { 0.25 }))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(selected, |d| {
                                        d.child(div().size(px(6.)).rounded_full().bg(content(0.9)))
                                    }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .text_color(content(0.95))
                                            .truncate()
                                            .child(label),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(content(0.45))
                                            .truncate()
                                            .child(meta),
                                    ),
                            ),
                    );
                }
                body = body.child(list);
            }
        }
        if let Some(error) = &self.error {
            body = body.child(
                div()
                    .id("vault-interaction-error")
                    .role(Role::Alert)
                    .text_size(px(11.5))
                    .line_height(px(16.))
                    .text_color(status_fail())
                    .child(error.clone()),
            );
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
        let button = |id: &'static str, label: &'static str, primary: bool, danger: bool| {
            let mut button = div()
                .id(id)
                .debug_selector(move || id.into())
                .role(Role::Button)
                .aria_label(label)
                .flex_shrink_0()
                .h(px(28.))
                .px(px(12.))
                .rounded(px(7.))
                .flex()
                .items_center()
                .text_size(px(12.))
                .when(primary, |d| {
                    d.bg(content(0.9))
                        .text_color(inverse_ink())
                        .hover(|s| s.bg(content(0.78)))
                })
                .when(!primary, |d| {
                    d.border_1()
                        .border_color(content(0.12))
                        .text_color(if danger { content(0.75) } else { content(0.7) })
                        .hover(|s| {
                            if danger {
                                s.bg(status_fail().opacity(0.12)).text_color(status_fail())
                            } else {
                                s.bg(content(0.08)).text_color(content(1.))
                            }
                        })
                });
            if busy {
                button = button.opacity(0.45);
            } else if primary && !can_submit {
                button = button.opacity(0.4);
            } else {
                button = button
                    .cursor_pointer()
                    .tab_index(0)
                    .focus(crate::primitives::focus_ring);
            }
            button
        };
        let deny = button(
            if danger_deny {
                "vault-interaction-deny"
            } else {
                "interaction-cancel"
            },
            deny_label,
            false,
            danger_deny,
        )
        .when(!busy, |d| {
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
        let approve =
            button(submit_id, approve_label, true, false).when(!busy && can_submit, |d| {
                d.on_click(cx.listener(|this, _, _, cx| this.submit(cx)))
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            this.submit(cx);
                        }
                    }))
            });
        let mut row = div()
            .mt(px(4.))
            .pt(px(10.))
            .border_t_1()
            .border_color(content(0.06))
            .flex()
            .justify_end()
            .items_center()
            .gap(px(8.))
            .child(deny)
            .child(approve);
        if !reduced && self.resolved {
            row = row.opacity(0.5);
        }
        row.into_any_element()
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

fn inverse_ink() -> Hsla {
    let mut ink = shell_fill();
    ink.a = 1.;
    ink
}

fn ease_out(t: f32) -> f32 {
    1. - (1. - t).powi(3)
}

impl Render for InteractionCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focused {
            self.focused = true;
            let focus = self.focus.clone();
            window.defer(cx, move |window, cx| window.focus(&focus, cx));
        }
        let (icon_path, title, subtitle) = match &self.request {
            Request::Ask { view } => {
                let subtitle = if !view.description.is_empty() {
                    view.description.clone()
                } else if !view.title.trim().is_empty() && view.title != "The agent has a question"
                {
                    view.title.clone()
                } else {
                    String::new()
                };
                ("sparkles", "Question from the agent".to_owned(), subtitle)
            }
            Request::Vault { view, .. } => (
                "key",
                "Secret requested".to_owned(),
                if view.description.is_empty() {
                    "The agent is asking for a credential. It never sees the value.".to_owned()
                } else {
                    view.description.clone()
                },
            ),
        };
        let queue = (self.queue_len > 1).then(|| format!("1 of {}", self.queue_len));
        let reduced = cx.reduce_motion();
        let vault = matches!(&self.request, Request::Vault { .. });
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
        let header = div()
            .px(px(14.))
            .pt(px(12.))
            .pb(px(8.))
            .flex()
            .items_start()
            .gap(px(10.))
            .child(
                div()
                    .size(px(28.))
                    .flex_shrink_0()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(content(0.1))
                    .bg(content(0.05))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(icon_path, 14.).text_color(content(0.72))),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(content(0.96))
                            .child(title.clone()),
                    )
                    .when(!subtitle.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(11.5))
                                .line_height(px(16.))
                                .text_color(content(0.5))
                                .line_clamp(2)
                                .child(subtitle),
                        )
                    }),
            )
            .when_some(queue, |d, queue| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .rounded_full()
                        .border_1()
                        .border_color(content(0.12))
                        .px(px(7.))
                        .py(px(2.))
                        .text_size(px(10.5))
                        .text_color(content(0.55))
                        .child(queue),
                )
            })
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_size(px(10.5))
                    .text_color(content(0.45))
                    .child(div().size(px(5.)).rounded_full().bg(content(0.55)))
                    .child("Waiting for you"),
            );
        let card = div()
            .id(SharedString::from(format!(
                "interaction-card-{}",
                self.request.id()
            )))
            .debug_selector(|| "interaction-card".into())
            .key_context("InteractionCard")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_action(cx.listener(|this, _: &crate::shell::DismissMenu, _, cx| {
                this.cancel(cx);
                cx.stop_propagation();
            }))
            .role(Role::Group)
            .aria_label(title.clone())
            .relative()
            .w_full()
            .mb(px(8.))
            .rounded(px(RADIUS))
            .border_1()
            .border_color(content(0.12))
            .shadow(vec![gpui::BoxShadow {
                color: gpui::hsla(0., 0., 0., 0.16),
                offset: gpui::point(px(0.), px(6.)),
                blur_radius: px(20.),
                spread_radius: px(-6.),
                inset: false,
            }])
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if !this.focused {
                        this.focused = true;
                    }
                    let _ = (this, cx);
                }),
            )
            .child(composer_surface_div())
            .child(
                div()
                    .relative()
                    .child(header)
                    .child(
                        div()
                            .id("interaction-scroll")
                            .max_h(px(340.))
                            .overflow_y_scroll()
                            .child(body),
                    )
                    .child(div().px(px(14.)).pb(px(10.)).child(footer)),
            );
        if reduced || self.busy {
            card.into_any_element()
        } else {
            card.with_animation(
                SharedString::from(format!("interaction-card-enter-{}", self.request.id())),
                Animation::new(ENTER).with_easing(ease_out),
                |d, t| d.opacity(t).top(px(4. * (1. - t))),
            )
            .into_any_element()
        }
    }
}

/// The card's surface, matching the composer's frosted fill.
fn composer_surface_div() -> AnyElement {
    let fill = composer_fill();
    let blur = composer_blur();
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let surface = gpui::fill(bounds, fill).corner_radii(px(RADIUS - 1.));
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            let surface = if blur > 0. {
                surface.border_color(gpui::backdrop_blur_marker(blur * window.scale_factor()))
            } else {
                surface
            };
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            let _ = blur;
            window.paint_quad(surface);
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext};
    use native_code_core::interact::{AskInput, AskItem, AskKind, AskOption};
    use native_code_core::vault::{EntryInput, EntryKind, Scope, SecretRequestInput};
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::LazyLock;
    use std::sync::Mutex;

    static CARD_TEST_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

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
        let _guard = CARD_TEST_LOCK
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
        let _guard = CARD_TEST_LOCK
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
        service.ensure_ready().unwrap();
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
        window
            .update(cx, |card, _, cx| {
                card.set_vault_mode(VaultMode::Existing, cx);
            })
            .unwrap();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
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
}
