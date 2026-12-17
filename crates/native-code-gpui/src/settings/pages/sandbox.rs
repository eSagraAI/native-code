//! Settings -> Sandbox Providers: connect cloud sandboxes, validate a key, and
//! manage the machines each provider holds.
//!
//! All network work runs on the background executor; the page keeps a snapshot
//! of the provider views and their sandboxes and never holds an API key beyond
//! the input the user is typing.
use super::super::widgets::{note, primary_button, secondary_button};
use super::super::{Section, SettingsView};
use crate::theme::*;
use gpui::{
    AnyElement, ClipboardItem, Context, Div, FontWeight, SharedString, Task, div, prelude::*, px,
    rgb,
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

    fn label(self, provider: ProviderId) -> &'static str {
        match self {
            Self::Key => "API key",
            Self::Base => "Base URL",
            Self::Data => "Sandbox host",
            Self::Template => "Default template",
            Self::Region => match provider {
                ProviderId::E2b => "Sandbox domain",
                _ => "Region",
            },
        }
    }
}

fn service() -> Option<Arc<SandboxService>> {
    native_code_core::sandbox::global()
}

fn state_tint(state: State) -> gpui::Hsla {
    match state {
        State::Running => rgb(0x34d399).into(),
        State::Creating => rgb(0xfbbf24).into(),
        State::Stopped | State::Paused => content(0.55),
        State::Error => rgb(0xf87171).into(),
        State::Deleting | State::Unknown => content(0.4),
    }
}

fn badge(label: impl Into<SharedString>, tint: gpui::Hsla, filled: bool) -> AnyElement {
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(5.))
        .rounded_full()
        .border_1()
        .border_color(tint.opacity(0.35))
        .when(filled, |d| d.bg(tint.opacity(0.12)))
        .px(px(8.))
        .py(px(2.))
        .text_size(px(11.))
        .line_height(px(15.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(tint)
        .child(div().size(px(5.)).rounded_full().bg(tint))
        .child(label.into())
        .into_any_element()
}

fn monogram_tile(view: &ProviderView) -> AnyElement {
    let tint: gpui::Hsla = rgb(view.accent).into();
    div()
        .size(px(34.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(9.))
        .border_1()
        .border_color(tint.opacity(0.35))
        .bg(tint.opacity(if is_light() { 0.14 } else { 0.2 }))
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

    fn sandbox_field(&mut self, provider: ProviderId, field: Field, cx: &mut Context<Self>) -> Div {
        let view = self.sandbox_view(provider);
        let key = self.sandbox_field_id(provider, field);
        let placeholder: SharedString = match field {
            Field::Key => {
                if view.has_key {
                    format!(
                        "Stored (••••{}) — type to replace",
                        view.key_tail.clone().unwrap_or_default()
                    )
                    .into()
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
        div()
            .debug_selector(move || selector.clone())
            .w(px(260.))
            .h(px(30.))
            .flex()
            .items_center()
            .rounded_md()
            .border_1()
            .border_color(content(0.12))
            .bg(content(0.03))
            .px(px(8.))
            .child(input)
    }

    fn sandbox_buttons(&self, provider: ProviderId, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let view = self.sandbox_view(provider);
        let busy = self.sandbox.busy.is_some();
        let mut controls = Vec::new();
        if view.has_key {
            controls.push(
                secondary_button(
                    SharedString::from(format!("sandbox-toggle-{}", provider.id())),
                    "Edit",
                    false,
                    busy,
                )
                .child("Edit")
                .when(!busy, |d| {
                    d.on_click(cx.listener(move |this, _, _, cx| {
                        this.sandbox.open = if this.sandbox.open == Some(provider) {
                            None
                        } else {
                            Some(provider)
                        };
                        cx.notify();
                    }))
                })
                .into_any_element(),
            );
            controls.push(
                secondary_button(
                    SharedString::from(format!("sandbox-validate-{}", provider.id())),
                    "Validate",
                    false,
                    busy,
                )
                .child("Validate")
                .when(!busy, |d| {
                    d.on_click(cx.listener(move |this, _, _, cx| {
                        this.validate_sandbox(provider, cx);
                    }))
                })
                .into_any_element(),
            );
            controls.push(
                secondary_button(
                    SharedString::from(format!("sandbox-disconnect-{}", provider.id())),
                    "Disconnect",
                    true,
                    busy,
                )
                .child("Disconnect")
                .when(!busy, |d| {
                    d.on_click(cx.listener(move |this, _, _, cx| {
                        this.disconnect_sandbox(provider, cx);
                    }))
                })
                .into_any_element(),
            );
        } else {
            controls.push(
                primary_button(
                    SharedString::from(format!("sandbox-connect-{}", provider.id())),
                    "Connect",
                    busy,
                )
                .child("Connect")
                .when(!busy, |d| {
                    d.on_click(cx.listener(move |this, _, _, cx| {
                        this.connect_sandbox(provider, cx);
                    }))
                })
                .into_any_element(),
            );
        }
        controls
    }

    fn sandbox_save_input(&self, provider: ProviderId, cx: &Context<Self>) -> ConnectInput {
        let view = self.sandbox_view(provider);
        ConnectInput {
            api_key: self.sandbox_value(provider, Field::Key, cx),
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

    fn sandbox_row(&self, sandbox: &Sandbox, cx: &mut Context<Self>) -> AnyElement {
        let provider = sandbox.provider;
        let id = sandbox.id.clone();
        let busy = self.sandbox.busy.is_some();
        let stop_id = id.clone();
        let delete_id = id.clone();
        let url = sandbox.url.clone();
        let copy_url = url.clone();
        let title: SharedString = match &sandbox.name {
            Some(name) => format!("{name} · {}", sandbox.id).into(),
            None => sandbox.id.clone().into(),
        };
        let detail: SharedString = {
            let mut parts = vec![sandbox.state.label().to_owned()];
            if let Some(template) = &sandbox.template {
                parts.push(template.clone());
            }
            if let Some(size) = &sandbox.size {
                parts.push(size.clone());
            }
            if let Some(url) = &url {
                parts.push(url.clone());
            }
            parts.join(" · ").into()
        };
        let mut controls = Vec::new();
        if let Some(url) = copy_url {
            controls.push(
                secondary_button(
                    SharedString::from(format!("sandbox-copy-{}-{}", provider.id(), sandbox.id)),
                    "Copy URL",
                    false,
                    false,
                )
                .child("Copy URL")
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                })
                .into_any_element(),
            );
        }
        if sandbox.state.is_live() || sandbox.state == State::Creating {
            let stop = self.sandbox_control(
                format!("sandbox-stop-{}-{}", provider.id(), sandbox.id),
                "Stop",
                false,
                busy,
                cx,
                move |this, cx| this.sandbox_operation(provider, stop_id.clone(), "stop", cx),
            );
            controls.push(stop);
        }
        controls.push(self.sandbox_control(
            format!("sandbox-delete-{}-{}", provider.id(), sandbox.id),
            "Delete",
            true,
            busy,
            cx,
            move |this, cx| this.sandbox_operation(provider, delete_id.clone(), "delete", cx),
        ));
        let selector = format!("settings-sandbox-row-{}-{}", provider.id(), sandbox.id);
        div()
            .debug_selector(move || selector.clone())
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .py(px(10.))
            .border_t_1()
            .border_color(content(0.05))
            .child(
                div()
                    .size(px(6.))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(state_tint(sandbox.state)),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.5))
                            .line_height(px(18.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.95))
                            .child(title),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .text_color(content(0.45))
                            .child(detail),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .children(controls),
            )
            .into_any_element()
    }

    fn sandbox_control(
        &self,
        id: String,
        label: &'static str,
        danger: bool,
        disabled: bool,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        secondary_button(SharedString::from(id), label, danger, disabled)
            .child(label)
            .when(!disabled, |d| {
                d.on_click(cx.listener(move |this, _, _, cx| action(this, cx)))
            })
            .into_any_element()
    }

    fn sandbox_provider_card(
        &mut self,
        provider: ProviderId,
        first: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = self.sandbox_view(provider);
        let connected = view.has_key;
        let open = self.sandbox.open == Some(provider) || !connected;
        let tile = monogram_tile(&view);
        let label = view.label.clone();
        let base = view.base_url.clone();
        let title = div()
            .flex()
            .items_center()
            .gap_3()
            .child(tile)
            .child(
                div()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .line_height(px(19.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(content(1.))
                                    .child(label.clone()),
                            )
                            .child(if connected {
                                badge("Connected", rgb(0x34d399).into(), true)
                            } else {
                                badge("Not connected", content(0.5), false)
                            }),
                    )
                    .when(connected, |d| {
                        d.child(
                            div()
                                .truncate()
                                .max_w(px(420.))
                                .text_size(px(11.5))
                                .line_height(px(16.))
                                .text_color(content(0.45))
                                .child(base),
                        )
                    }),
            )
            .into_any_element();
        let docs: SharedString = view.docs_url.clone().into();
        let docs_button = secondary_button(
            SharedString::from(format!("sandbox-docs-{}", provider.id())),
            "Docs",
            false,
            false,
        )
        .child(icon("external-link", 12.))
        .child("Docs")
        .on_click(move |_, _, cx| cx.open_url(docs.as_ref()))
        .into_any_element();
        let mut action = vec![docs_button];
        action.extend(self.sandbox_buttons(provider, cx));

        let mut children: Vec<AnyElement> = Vec::new();
        if open {
            let mut first_row = true;
            for (field, show) in [
                (Field::Key, true),
                (Field::Base, true),
                (Field::Data, view.data_hint.is_some()),
                (Field::Template, view.template_hint.is_some()),
                (Field::Region, view.region_hint.is_some()),
            ] {
                if !show {
                    continue;
                }
                let input = self.sandbox_field(provider, field, cx);
                let hint: Option<SharedString> = match field {
                    Field::Key if view.has_key => {
                        Some("A stored key is kept unless you type a new one.".into())
                    }
                    Field::Base => Some(format!("Default: {}", view.default_base_url).into()),
                    Field::Data => view.data_hint.clone().map(Into::into),
                    Field::Template => view.template_hint.clone().map(Into::into),
                    Field::Region => view.region_hint.clone().map(Into::into),
                    _ => None,
                };
                children.push(self.row(
                    None,
                    first_row,
                    field.label(provider),
                    hint,
                    vec![input.into_any_element()],
                ));
                first_row = false;
            }
        }
        if connected {
            let sandboxes: Vec<Sandbox> = self
                .sandbox
                .sandboxes
                .iter()
                .filter(|sandbox| sandbox.provider == provider)
                .cloned()
                .collect();
            let count = sandboxes.len();
            let create_id = format!("sandbox-create-{}", provider.id());
            let create = primary_button(
                SharedString::from(create_id),
                "New sandbox",
                self.sandbox.busy.is_some(),
            )
            .child("New sandbox")
            .when(self.sandbox.busy.is_none(), |d| {
                d.on_click(cx.listener(move |this, _, _, cx| {
                    this.sandbox_operation(provider, String::new(), "create", cx);
                }))
            });
            let refresh = secondary_button(
                SharedString::from(format!("sandbox-refresh-{}", provider.id())),
                "Refresh",
                false,
                self.sandbox.loading,
            )
            .child("Refresh")
            .when(!self.sandbox.loading, |d| {
                d.on_click(cx.listener(|this, _, _, cx| this.refresh_sandbox_list(cx)))
            });
            children.push(self.row(
                None,
                children.is_empty(),
                "Sandboxes",
                Some(if count == 0 {
                    "No sandboxes yet at this provider.".into()
                } else {
                    format!("{count} listed").into()
                }),
                vec![create.into_any_element(), refresh.into_any_element()],
            ));
            for sandbox in &sandboxes {
                let row = self.sandbox_row(sandbox, cx);
                children.push(row);
            }
        } else {
            children.push(note(
                "Paste the API key above and choose Connect: Native Code calls the provider directly and keeps the key on this machine.",
            ));
        }
        let described = Some(SharedString::from(view.tagline.clone()));
        self.group(
            Some("sandbox-providers"),
            first,
            title,
            described,
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .children(action)
                    .into_any_element(),
            ),
            children,
        )
    }

    pub(in crate::settings) fn sandbox_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.sandbox.providers = service()
            .map(|service| service.providers())
            .unwrap_or_default();
        let mut page: Vec<AnyElement> = Vec::new();
        page.push(self.group(
            Some("sandbox-enabled"),
            true,
            "Cloud sandbox tools",
            Some(
                "Offer the sandbox tools to threads and Bots. A provider still has to be connected below."
                    .into(),
            ),
            None,
            vec![self.row(
                Some("sandbox-enabled"),
                true,
                "Offer sandbox tools to agents",
                Some("Thread and Bot overrides live in Computer Use.".into()),
                vec![self.toggle(
                    "sandbox-tools",
                    "Cloud sandbox tools",
                    self.prefs.sandbox_enabled,
                    false,
                    cx,
                    |this, on, cx| this.update(cx, |p| p.sandbox_enabled = on),
                )],
            )],
        ));
        if let Some((message, error)) = self.sandbox.notice.clone() {
            page.push(
                div()
                    .mb_4()
                    .rounded_lg()
                    .border_1()
                    .border_color(if error {
                        rgb(0xf87171).opacity(0.4)
                    } else {
                        rgb(0x34d399).opacity(0.35)
                    })
                    .bg(if error {
                        rgb(0xf87171).opacity(0.08)
                    } else {
                        rgb(0x34d399).opacity(0.08)
                    })
                    .px_3()
                    .py_2()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(if error {
                        rgb(0xf87171).into()
                    } else {
                        content(0.8)
                    })
                    .child(message)
                    .into_any_element(),
            );
        }
        if let Some(busy) = self.sandbox.busy.clone() {
            page.push(
                div()
                    .mb_4()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(12.))
                    .text_color(content(0.6))
                    .child(icon("loader", 13.))
                    .child(busy)
                    .into_any_element(),
            );
        }
        let connected = self
            .sandbox
            .providers
            .iter()
            .filter(|view| view.has_key)
            .count();
        if connected == 0 {
            page.push(
                div()
                    .mb_5()
                    .rounded_lg()
                    .border_1()
                    .border_color(content(0.08))
                    .bg(content(0.03))
                    .px_4()
                    .py_3()
                    .text_size(px(12.))
                    .line_height(px(19.))
                    .text_color(content(0.55))
                    .child("No provider is connected yet. Add a key to any provider below: Native Code validates it before offering the sandbox tools to your agents.")
                    .into_any_element(),
            );
        }
        for (index, provider) in ProviderId::ALL.into_iter().enumerate() {
            let card = self.sandbox_provider_card(provider, index == 0 && connected == 0, cx);
            page.push(card);
        }
        page.push(
            div()
                .pt_6()
                .text_size(px(11.5))
                .line_height(px(17.))
                .text_color(content(0.4))
                .child("Agents reach these providers through the native_code_sandbox tools and the `native-code sandbox` CLI. Deleting a sandbox removes its disk.")
                .into_any_element(),
        );
        page
    }
}

/// Small helper so an empty field falls back to the saved value.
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
        assert_eq!(ProviderId::from_id("boat"), Some(ProviderId::Boat));
        assert_eq!(ProviderId::from_id("nope"), None);
    }

    #[test]
    fn empty_fields_fall_back_to_the_saved_value() {
        assert_eq!(String::new().pipe_non_empty(|| "saved".into()), "saved");
        assert_eq!(
            "typed".to_owned().pipe_non_empty(|| "saved".into()),
            "typed"
        );
        assert_eq!(Field::Key.label(ProviderId::Boat), "API key");
        assert_eq!(Field::Region.label(ProviderId::E2b), "Sandbox domain");
    }

    #[test]
    fn state_tints_differ_for_live_and_failed_sandboxes() {
        assert_ne!(state_tint(State::Running), state_tint(State::Error));
        assert_eq!(state_tint(State::Stopped), state_tint(State::Paused));
    }
}
