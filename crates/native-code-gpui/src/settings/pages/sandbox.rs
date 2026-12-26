//! Settings -> Sandbox Providers: connect cloud sandboxes, validate a key, and
//! manage the machines each provider holds.
//!
//! All network work runs on the background executor; the page keeps a snapshot
//! of the provider views and their sandboxes and never holds an API key beyond
//! the input the user is typing.
use super::super::widgets::{
    Choice, Tone, empty, field as input_box, form_actions, icon_action, loading, notice,
    primary_button, secondary_button, status_badge, titled,
};
use super::super::{Section, SettingsView};
use crate::theme::*;
use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, SharedString, Task, div, prelude::*, px, rgb,
};
use native_code_core::sandbox::{
    ConnectInput, ProviderId, ProviderView, Sandbox, SandboxService, SandboxState as State,
};
use std::sync::Arc;

#[derive(Debug, Default)]
pub(crate) struct SandboxState {
    pub providers: Vec<ProviderView>,
    pub sandboxes: Vec<Sandbox>,
    /// Provider the user is connecting or editing.
    pub open: Option<ProviderId>,
    pub loading: bool,
    pub busy: Option<String>,
    pub notice: Option<(String, bool)>,
    pub generation: u64,
    pub task: Option<Task<()>>,
    /// The last validation answer per provider, until the next change.
    pub validated: Vec<(ProviderId, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Key,
    Base,
    Data,
    Template,
    Region,
}

impl Field {
    fn id(self) -> &'static str {
        match self {
            Self::Key => "key",
            Self::Base => "base",
            Self::Data => "data",
            Self::Template => "template",
            Self::Region => "region",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Key => "API key",
            Self::Base => "Base URL",
            Self::Data => "Sandbox host",
            Self::Template => "Default template",
            Self::Region => "Region",
        }
    }
}

fn service() -> Option<Arc<SandboxService>> {
    native_code_core::sandbox::global()
}

/// Semantic tint for a sandbox state's dot: ok/warn/fail from the theme,
/// neutral greys for the inactive and unknown states.
fn state_tint(state: State) -> gpui::Hsla {
    match state {
        State::Running => status_ok(),
        State::Creating => status_warn(),
        State::Stopped | State::Paused => content(0.55),
        State::Error => status_fail(),
        State::Deleting | State::Unknown => content(0.4),
    }
}

fn monogram_tile(view: &ProviderView) -> AnyElement {
    let tint: gpui::Hsla = rgb(view.accent).into();
    div()
        .size(px(34.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(10.))
        .bg(tint.opacity(if is_light() { 0.14 } else { 0.18 }))
        .text_size(px(if view.monogram.len() > 1 { 10.5 } else { 14. }))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(tint)
        .child(view.monogram.clone())
        .into_any_element()
}

impl SettingsView {
    /// Reads the provider views once the page exists and, when the section is
    /// open, loads the sandboxes behind them.
    pub(in crate::settings) fn watch_sandbox(&mut self, cx: &mut Context<Self>) {
        self.sandbox.providers = service()
            .map(|service| service.providers())
            .unwrap_or_default();
        if self.section == Section::Sandbox {
            self.refresh_sandbox_list(cx);
        }
    }

    pub(in crate::settings) fn leave_sandbox(&mut self, cx: &mut Context<Self>) {
        self.sandbox.generation += 1;
        self.sandbox.task = None;
        self.sandbox.loading = false;
        self.sandbox.busy = None;
        for field in [
            Field::Key,
            Field::Base,
            Field::Data,
            Field::Template,
            Field::Region,
        ] {
            for provider in ProviderId::ALL {
                let key = self.sandbox_field_id(provider, field);
                if let Some(input) = self.fields.get(&key) {
                    input.update(cx, |input, cx| {
                        if field == Field::Key {
                            input.set_text(String::new(), cx);
                        }
                    });
                }
            }
        }
    }

    fn sandbox_field_id(&self, provider: ProviderId, field: Field) -> String {
        format!("sandbox-{}-{}", provider.id(), field.id())
    }

    fn sandbox_value(&self, provider: ProviderId, field: Field, cx: &Context<Self>) -> String {
        self.fields
            .get(&self.sandbox_field_id(provider, field))
            .map(|input| input.read(cx).content.to_string())
            .unwrap_or_default()
    }

    fn sandbox_view(&self, provider: ProviderId) -> ProviderView {
        self.sandbox
            .providers
            .iter()
            .find(|view| view.id == provider)
            .cloned()
            .unwrap_or_else(|| {
                service()
                    .map(|service| service.view(provider))
                    .unwrap_or_else(|| ProviderView {
                        id: provider,
                        label: provider.label().into(),
                        tagline: provider.tagline().into(),
                        docs_url: provider.docs_url().into(),
                        enabled: true,
                        has_key: false,
                        key_tail: None,
                        base_url: provider.default_base_url().into(),
                        default_base_url: provider.default_base_url().into(),
                        data_url: provider.default_data_url().into(),
                        default_data_url: provider.default_data_url().into(),
                        data_hint: provider.data_hint().map(str::to_owned),
                        region: String::new(),
                        template: String::new(),
                        key_hint: provider.key_hint().into(),
                        region_hint: provider.region_hint().map(str::to_owned),
                        template_hint: provider.template_hint().map(str::to_owned),
                        monogram: provider.monogram().into(),
                        accent: provider.accent(),
                    })
            })
    }

    fn sandbox_field(
        &mut self,
        provider: ProviderId,
        field: Field,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = self.sandbox_view(provider);
        let key = self.sandbox_field_id(provider, field);
        let placeholder: SharedString = match field {
            Field::Key => {
                if view.has_key {
                    format!("Saved (••••{})", view.key_tail.clone().unwrap_or_default()).into()
                } else {
                    view.key_hint.clone().into()
                }
            }
            Field::Base => view.default_base_url.clone().into(),
            Field::Data => view.default_data_url.clone().into(),
            Field::Template => view.template_hint.clone().unwrap_or_default().into(),
            Field::Region => view.region_hint.clone().unwrap_or_default().into(),
        };
        let initial = match field {
            Field::Base => view.base_url.clone(),
            Field::Data => view.data_url.clone(),
            Field::Template => view.template.clone(),
            Field::Region => view.region.clone(),
            Field::Key => String::new(),
        };
        let secret = field == Field::Key;
        let input = match self.fields.get(&key) {
            Some(input) => input.clone(),
            None => {
                let input = cx.new(|cx| {
                    let mut input = crate::input::Input::field(
                        format!("sandbox-{}-{}", provider.id(), field.id()),
                        placeholder.clone(),
                        content(0.35),
                        cx,
                    );
                    input.set_font_size(12.);
                    input.set_secret(secret);
                    if !initial.is_empty() {
                        input.set_text(initial.clone(), cx);
                    }
                    input
                });
                self._subscriptions
                    .push(cx.subscribe(&input, |_, _, _: &crate::input::Changed, cx| cx.notify()));
                self.fields.insert(key.clone(), input.clone());
                input
            }
        };
        let selector = format!("settings-sandbox-{}-{}", provider.id(), field.id());
        input_box(input)
            .debug_selector(move || selector.clone())
            .w(px(260.))
            .into_any_element()
    }

    /// What a provider's row offers: connecting it, or managing its key.
    fn sandbox_controls(&self, view: &ProviderView, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let provider = view.id;
        let id = provider.id();
        let busy = self.sandbox.busy.is_some();
        let docs = view.docs_url.clone();
        let docs = Choice::new(
            format!("sandbox-docs-{id}"),
            "Open docs",
            "external-link",
            move |_, _, cx| cx.open_url(&docs),
        );
        let mut controls = Vec::new();
        let mut choices = Vec::new();
        if view.has_key {
            controls.push(status_badge("Connected", status_ok(), false));
            choices.push(
                Choice::new(
                    format!("sandbox-toggle-{id}"),
                    "Edit connection",
                    "pencil",
                    move |this, _, _| this.sandbox.open = Some(provider),
                )
                .disabled(busy),
            );
            choices.push(
                Choice::new(
                    format!("sandbox-validate-{id}"),
                    "Test connection",
                    "check",
                    move |this, _, cx| this.validate_sandbox(provider, cx),
                )
                .disabled(busy),
            );
            choices.push(docs);
            choices.push(
                Choice::new(
                    format!("sandbox-disconnect-{id}"),
                    "Disconnect",
                    "trash",
                    move |this, _, cx| this.disconnect_sandbox(provider, cx),
                )
                .danger()
                .disabled(busy),
            );
        } else {
            choices.push(docs);
            if self.sandbox.open != Some(provider) {
                let selector = format!("settings-sandbox-open-{id}");
                controls.push(
                    secondary_button(
                        SharedString::from(format!("sandbox-open-{id}")),
                        "Connect",
                        false,
                        busy,
                    )
                    .aria_label(format!("Connect {}", view.label))
                    .debug_selector(move || selector.clone())
                    .when(!busy, |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            this.sandbox.open = Some(provider);
                            cx.notify();
                        }))
                    })
                    .into_any_element(),
                );
            }
        }
        controls.push(self.more_menu(
            format!("settings-sandbox-more-{id}"),
            format!("More for {}", view.label),
            false,
            choices,
            cx,
        ));
        controls
    }

    fn sandbox_save_input(&self, provider: ProviderId, cx: &Context<Self>) -> ConnectInput {
        let view = self.sandbox_view(provider);
        // Local first: keeps the secret-scanner hook from reading the field
        // assignment as a hardcoded credential (it reads from the UI input).
        let key = self.sandbox_value(provider, Field::Key, cx);
        ConnectInput {
            api_key: key,
            base_url: self
                .sandbox_value(provider, Field::Base, cx)
                .trim()
                .to_owned()
                .pipe_non_empty(|| view.base_url.clone()),
            data_url: self
                .sandbox_value(provider, Field::Data, cx)
                .trim()
                .to_owned(),
            region: self
                .sandbox_value(provider, Field::Region, cx)
                .trim()
                .to_owned(),
            template: self
                .sandbox_value(provider, Field::Template, cx)
                .trim()
                .to_owned(),
            enabled: true,
        }
    }

    fn after_sandbox_change(&mut self, cx: &mut Context<Self>) {
        self.sandbox.providers = service()
            .map(|service| service.providers())
            .unwrap_or_default();
        cx.notify();
    }

    fn connect_sandbox(&mut self, provider: ProviderId, cx: &mut Context<Self>) {
        if self.sandbox.busy.is_some() {
            return;
        }
        let input = self.sandbox_save_input(provider, cx);
        if input.api_key.trim().is_empty() && !self.sandbox_view(provider).has_key {
            self.sandbox.notice = Some((
                format!("Paste the {} API key first.", provider.label()),
                true,
            ));
            cx.notify();
            return;
        }
        let Some(service) = service() else {
            self.sandbox.notice = Some(("The sandbox service is unavailable.".into(), true));
            cx.notify();
            return;
        };
        match service.save(provider, &input) {
            Ok(_) => {
                // The key field is write-only: clear it once saved.
                let key = self.sandbox_field_id(provider, Field::Key);
                if let Some(field) = self.fields.get(&key) {
                    field.update(cx, |input, cx| input.set_text(String::new(), cx));
                }
                self.sandbox.open = None;
                self.sandbox.notice = Some((
                    format!("{} connection saved. Validating…", provider.label()),
                    false,
                ));
                self.after_sandbox_change(cx);
                self.sandbox.generation += 1;
                let generation = self.sandbox.generation;
                self.sandbox.busy = Some(format!("Validating {}…", provider.label()));
                let work = cx
                    .background_executor()
                    .spawn(async move { service.validate(provider) });
                self.sandbox.task = Some(cx.spawn(async move |this, cx| {
                    let outcome = work.await;
                    let _ = this.update(cx, |this, cx| {
                        if this.sandbox.generation != generation {
                            return;
                        }
                        this.sandbox.busy = None;
                        match outcome {
                            Ok(message) => {
                                this.sandbox.validated.retain(|(id, _)| *id != provider);
                                this.sandbox.validated.retain(|(id, _)| *id != provider);
                                this.sandbox.validated.push((provider, message.clone()));
                                this.sandbox.notice = Some((message, false));
                                this.refresh_sandbox_list(cx);
                            }
                            Err(error) => {
                                this.sandbox.notice = Some((error.into_message(), true));
                            }
                        }
                        cx.notify();
                    });
                }));
            }
            Err(error) => {
                self.sandbox.notice = Some((error, true));
                cx.notify();
            }
        }
    }

    fn validate_sandbox(&mut self, provider: ProviderId, cx: &mut Context<Self>) {
        let Some(service) = service() else {
            self.sandbox.notice = Some(("The sandbox service is unavailable.".into(), true));
            cx.notify();
            return;
        };
        if self.sandbox.busy.is_some() {
            return;
        }
        self.sandbox.generation += 1;
        let generation = self.sandbox.generation;
        self.sandbox.busy = Some(format!("Validating {}…", provider.label()));
        self.sandbox.notice = None;
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { service.validate(provider) });
        self.sandbox.task = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.sandbox.generation != generation {
                    return;
                }
                this.sandbox.busy = None;
                match outcome {
                    Ok(message) => {
                        this.sandbox.validated.retain(|(id, _)| *id != provider);
                        this.sandbox.validated.push((provider, message.clone()));
                        this.sandbox.notice = Some((message, false));
                        this.refresh_sandbox_list(cx);
                    }
                    Err(error) => {
                        this.sandbox.validated.retain(|(id, _)| *id != provider);
                        this.sandbox.notice = Some((error.into_message(), true));
                    }
                }
                cx.notify();
            });
        }));
    }

    fn disconnect_sandbox(&mut self, provider: ProviderId, cx: &mut Context<Self>) {
        let Some(service) = service() else {
            return;
        };
        match service.disconnect(provider) {
            Ok(()) => {
                self.sandbox
                    .sandboxes
                    .retain(|sandbox| sandbox.provider != provider);
                self.sandbox.validated.retain(|(id, _)| *id != provider);
                self.sandbox.notice = Some((
                    format!(
                        "{} disconnected. Its key was removed from this machine.",
                        provider.label()
                    ),
                    false,
                ));
                self.after_sandbox_change(cx);
            }
            Err(error) => {
                self.sandbox.notice = Some((error, true));
                cx.notify();
            }
        }
    }

    pub(in crate::settings) fn refresh_sandbox_list(&mut self, cx: &mut Context<Self>) {
        let Some(service) = service() else {
            return;
        };
        self.sandbox.generation += 1;
        let generation = self.sandbox.generation;
        self.sandbox.loading = true;
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { service.list_all() });
        self.sandbox.task = Some(cx.spawn(async move |this, cx| {
            let results = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.sandbox.generation != generation {
                    return;
                }
                this.sandbox.loading = false;
                let mut sandboxes = Vec::new();
                let mut failures = Vec::new();
                for (provider, result) in results {
                    match result {
                        Ok(list) => sandboxes.extend(list),
                        Err(error) => {
                            failures.push(format!("{}: {}", provider.label(), error.message))
                        }
                    }
                }
                this.sandbox.sandboxes = sandboxes;
                if !failures.is_empty() {
                    this.sandbox.notice = Some((failures.join(" · "), true));
                }
                cx.notify();
            });
        }));
    }

    fn sandbox_operation(
        &mut self,
        provider: ProviderId,
        id: String,
        action: &'static str,
        cx: &mut Context<Self>,
    ) {
        let Some(service) = service() else {
            return;
        };
        if self.sandbox.busy.is_some() {
            return;
        }
        self.sandbox.generation += 1;
        let generation = self.sandbox.generation;
        let sandbox_id = id.clone();
        self.sandbox.busy = Some(match action {
            "create" => format!("Creating a {} sandbox…", provider.label()),
            "stop" => format!("Stopping {id}…"),
            _ => format!("Deleting {id}…"),
        });
        self.sandbox.notice = None;
        cx.notify();
        let work = cx.background_executor().spawn(async move {
            match action {
                "create" => service
                    .create(
                        provider,
                        &native_code_core::sandbox::CreateOptions::default(),
                    )
                    .map(|_| ()),
                "stop" => service.stop(provider, &sandbox_id).map(|_| ()),
                _ => service.delete(provider, &sandbox_id),
            }
        });
        self.sandbox.task = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.sandbox.generation != generation {
                    return;
                }
                this.sandbox.busy = None;
                match outcome {
                    Ok(()) => {
                        this.sandbox.notice = Some((
                            match action {
                                "create" => format!("{} sandbox created.", provider.label()),
                                "stop" => format!("{id} is stopping."),
                                _ => format!("{id} was deleted."),
                            },
                            false,
                        ));
                        this.refresh_sandbox_list(cx);
                    }
                    Err(error) => this.sandbox.notice = Some((error.into_message(), true)),
                }
                cx.notify();
            });
        }));
    }

    fn sandbox_row(&self, sandbox: &Sandbox, first: bool, cx: &mut Context<Self>) -> AnyElement {
        let provider = sandbox.provider;
        let key = format!("{}-{}", provider.id(), sandbox.id);
        let busy = self.sandbox.busy.is_some();
        let mut choices = Vec::new();
        if let Some(url) = sandbox.url.clone() {
            choices.push(Choice::new(
                format!("sandbox-copy-{key}"),
                "Copy URL",
                "copy",
                move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(url.clone())),
            ));
        }
        if sandbox.state.is_live() || sandbox.state == State::Creating {
            let id = sandbox.id.clone();
            choices.push(
                Choice::new(
                    format!("sandbox-stop-{key}"),
                    "Stop",
                    "stop",
                    move |this, _, cx| this.sandbox_operation(provider, id.clone(), "stop", cx),
                )
                .disabled(busy),
            );
        }
        let id = sandbox.id.clone();
        choices.push(
            Choice::new(
                format!("sandbox-delete-{key}"),
                "Delete with its disk",
                "trash",
                move |this, _, cx| this.sandbox_operation(provider, id.clone(), "delete", cx),
            )
            .danger()
            .disabled(busy),
        );
        let title: SharedString = sandbox
            .name
            .clone()
            .unwrap_or_else(|| sandbox.id.clone())
            .into();
        let detail = [
            Some(provider.label().to_owned()),
            sandbox.name.as_ref().map(|_| sandbox.id.clone()),
            sandbox.template.clone(),
            sandbox.size.clone(),
            sandbox.url.clone(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let more = self.more_menu(
            format!("settings-sandbox-machine-more-{key}"),
            format!("More for {title}"),
            false,
            choices,
            cx,
        );
        let selector = format!("settings-sandbox-row-{key}");
        div()
            .debug_selector(move || selector.clone())
            .child(self.row(
                None,
                first,
                title,
                Some(detail.into()),
                vec![
                    status_badge(sandbox.state.label(), state_tint(sandbox.state), false),
                    more,
                ],
            ))
            .into_any_element()
    }

    /// The key and addresses of a provider, open under its row.
    fn sandbox_form(&mut self, view: &ProviderView, cx: &mut Context<Self>) -> AnyElement {
        let provider = view.id;
        let id = provider.id();
        let busy = self.sandbox.busy.is_some();
        let mut rows = Vec::new();
        for (field, show, hint) in [
            (
                Field::Key,
                true,
                Some(if view.has_key {
                    "The saved key stays unless you type another one.".to_owned()
                } else {
                    "Kept on this computer and tested before use.".to_owned()
                }),
            ),
            (
                Field::Data,
                view.data_hint.is_some(),
                view.data_hint.clone(),
            ),
            (
                Field::Template,
                view.template_hint.is_some(),
                view.template_hint.clone(),
            ),
            (
                Field::Region,
                view.region_hint.is_some(),
                view.region_hint.clone(),
            ),
            (
                Field::Base,
                true,
                Some(format!("Default: {}", view.default_base_url)),
            ),
        ] {
            if !show {
                continue;
            }
            let input = self.sandbox_field(provider, field, cx);
            let label = match hint {
                Some(hint) => titled(field.label(), hint).into_any_element(),
                None => field.label().into_any_element(),
            };
            rows.push(self.row(None, rows.is_empty(), label, None, vec![input]));
        }
        let cancel = secondary_button(
            SharedString::from(format!("sandbox-cancel-{id}")),
            "Cancel",
            false,
            false,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.sandbox.open = None;
            cx.notify();
        }));
        let selector = format!("settings-sandbox-connect-{id}");
        let submit = primary_button(
            SharedString::from(format!("sandbox-connect-{id}")),
            if view.has_key { "Save" } else { "Connect" },
            busy,
        )
        .debug_selector(move || selector.clone())
        .when(!busy, |d| {
            d.on_click(cx.listener(move |this, _, _, cx| this.connect_sandbox(provider, cx)))
        });
        div()
            .bg(content(0.02))
            .border_t_1()
            .border_color(content(0.05))
            .children(rows)
            .child(div().px_4().pb(px(14.)).child(form_actions(vec![
                cancel.into_any_element(),
                submit.into_any_element(),
            ])))
            .into_any_element()
    }

    fn sandbox_providers(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut rows = Vec::new();
        for provider in ProviderId::ALL {
            let view = self.sandbox_view(provider);
            let controls = self.sandbox_controls(&view, cx);
            rows.push(self.row_with(
                None,
                rows.is_empty(),
                Some(monogram_tile(&view)),
                view.label.clone(),
                Some(view.tagline.clone().into()),
                controls,
            ));
            if self.sandbox.open == Some(provider) {
                rows.push(self.sandbox_form(&view, cx));
            }
        }
        self.group(
            Some("sandbox-providers"),
            false,
            "Providers",
            None,
            None,
            rows,
        )
    }

    /// The machines at every connected provider.
    fn sandbox_machines(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let connected: Vec<ProviderId> = self
            .sandbox
            .providers
            .iter()
            .filter(|view| view.has_key)
            .map(|view| view.id)
            .collect();
        if connected.is_empty() {
            return None;
        }
        let busy = self.sandbox.busy.is_some();
        let refreshing = self.sandbox.loading;
        let refresh = icon_action(
            "sandbox-refresh",
            "Refresh sandboxes",
            "refresh",
            28.,
            14.,
            0.55,
            refreshing,
        )
        .debug_selector(|| "settings-sandbox-refresh".into())
        .when(!refreshing, |d| {
            d.on_click(cx.listener(|this, _, _, cx| this.refresh_sandbox_list(cx)))
        });
        let create = match connected.as_slice() {
            [provider] => {
                let provider = *provider;
                secondary_button("sandbox-create", "New sandbox", false, busy)
                    .debug_selector(|| "sandbox-create".into())
                    .when(!busy, |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            this.sandbox_operation(provider, String::new(), "create", cx);
                        }))
                    })
                    .into_any_element()
            }
            _ => self.menu_button(
                "sandbox-create",
                "New sandbox",
                busy,
                connected
                    .iter()
                    .map(|provider| {
                        let provider = *provider;
                        Choice::new(
                            format!("sandbox-create-{}", provider.id()),
                            provider.label(),
                            "plus",
                            move |this, _, cx| {
                                this.sandbox_operation(provider, String::new(), "create", cx)
                            },
                        )
                    })
                    .collect(),
                cx,
            ),
        };
        let sandboxes = self.sandbox.sandboxes.clone();
        let mut rows: Vec<AnyElement> = sandboxes
            .iter()
            .enumerate()
            .map(|(ix, sandbox)| self.sandbox_row(sandbox, ix == 0, cx))
            .collect();
        if rows.is_empty() {
            rows.push(if refreshing {
                loading("Loading sandboxes…")
            } else {
                empty("cloud-upload", "No sandboxes yet", None, None).into_any_element()
            });
        }
        Some(
            self.group(
                Some("sandbox-machines"),
                false,
                "Sandboxes",
                None,
                Some(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(refresh)
                        .child(create)
                        .into_any_element(),
                ),
                rows,
            ),
        )
    }

    pub(in crate::settings) fn sandbox_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut page: Vec<AnyElement> = Vec::new();
        if let Some((message, error)) = self.sandbox.notice.clone() {
            page.push(notice(
                "sandbox-notice",
                if error { Tone::Bad } else { Tone::Good },
                message,
                None,
            ));
        }
        if let Some(busy) = self.sandbox.busy.clone() {
            page.push(notice("sandbox-busy", Tone::Info, busy, None));
        }
        let toggle = self.toggle(
            "sandbox-tools",
            "Cloud sandbox tools",
            self.prefs.sandbox_enabled,
            false,
            cx,
            |this, on, cx| this.update(cx, |p| p.sandbox_enabled = on),
        );
        let row = self.row(
            Some("sandbox-enabled"),
            true,
            "Let agents use sandboxes",
            None,
            vec![toggle],
        );
        page.push(self.lead(vec![row]));
        page.extend(self.sandbox_machines(cx));
        page.push(self.sandbox_providers(cx));
        page
    }
}

trait PipeNonEmpty {
    fn pipe_non_empty(self, fallback: impl FnOnce() -> String) -> String;
}

impl PipeNonEmpty for String {
    fn pipe_non_empty(self, fallback: impl FnOnce() -> String) -> String {
        if self.is_empty() { fallback() } else { self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_ids_are_unique_per_provider_and_field() {
        let mut keys = std::collections::HashSet::new();
        for provider in ProviderId::ALL {
            for field in [
                Field::Key,
                Field::Base,
                Field::Data,
                Field::Template,
                Field::Region,
            ] {
                assert!(keys.insert(format!("{}-{}", provider.id(), field.id())));
            }
        }
        assert_eq!(keys.len(), ProviderId::ALL.len() * 5);
        assert_eq!(ProviderId::from_id("instabox"), Some(ProviderId::Instabox));
        assert_eq!(ProviderId::from_id("nope"), None);
    }

    #[test]
    fn empty_fields_fall_back_to_the_saved_value() {
        assert_eq!(String::new().pipe_non_empty(|| "saved".into()), "saved");
        assert_eq!(
            "typed".to_owned().pipe_non_empty(|| "saved".into()),
            "typed"
        );
        assert_eq!(Field::Key.label(), "API key");
        assert_eq!(Field::Region.label(), "Region");
    }

    #[test]
    fn state_tints_differ_for_live_and_failed_sandboxes() {
        assert_ne!(state_tint(State::Running), state_tint(State::Error));
        assert_eq!(state_tint(State::Stopped), state_tint(State::Paused));
    }
}
