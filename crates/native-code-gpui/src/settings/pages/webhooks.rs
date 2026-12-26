//! Settings → Webhooks: the incoming-webhook registry, the local receiver
//! settings and the create/edit dialog. Secrets never reach this module in
//! clear text except to copy them to the clipboard on explicit user action;
//! listings show a fixed mask.
use super::super::widgets::{
    Choice, Tone, area, confirm, empty, field, labelled, loading, mark, note, notice,
    primary_button, secondary_button, status_badge, switch, titled,
};
use super::super::{Section, SettingsEvent, SettingsView};
use crate::input::Input;
use crate::theme::*;
use gpui::{
    AnyElement, ClipboardItem, Context, Div, Entity, FontWeight, Role, SharedString, Task, Window,
    div, prelude::*, px,
};
use native_code_core::webhooks::{
    self, Destination, ServerSettings, ServerStatus, WebhookDelivery, WebhookInput, WebhookService,
    WebhookView,
};
use std::sync::Arc;

const DIALOG_WIDTH: f32 = 540.;

#[derive(Debug, Default)]
pub(crate) struct WebhooksState {
    pub loaded: bool,
    pub loading: bool,
    pub items: Vec<WebhookView>,
    pub server: ServerStatus,
    pub deliveries: Vec<WebhookDelivery>,
    pub expanded: Option<String>,
    pub error: Option<String>,
    pub notice: Option<(String, bool)>,
    pub busy: Option<String>,
    pub generation: u64,
    /// Delivery/snapshot refresh task.
    pub task: Option<Task<()>>,
    /// Mutation task; kept apart so a refresh never cancels a running save.
    pub action_task: Option<Task<()>>,
    pub editor: Option<WebhookEditor>,
    pub confirm_delete: Option<String>,
    pub confirm_rotate: Option<String>,
    pub bind_lan_draft: bool,
    pub copied: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct WebhookEditor {
    pub id: Option<String>,
    pub destination: Destination,
    pub enabled: bool,
}

fn now_ms() -> i64 {
    native_code_core::time::now_ms().min(i64::MAX as u64) as i64
}

fn field_spec(key: &str) -> (&'static str, &'static str, bool) {
    match key {
        "webhook-port" => ("Receiver port", "38471", false),
        "webhook-name" => ("Webhook name", "GitHub deploys", false),
        "webhook-description" => ("Description", "Optional", false),
        "webhook-target" => ("Target", "Bot id or automation event name", false),
        "webhook-template" => (
            "Message template",
            "{{event}} on {{repository.full_name}}",
            false,
        ),
        _ => ("Value", "Value", false),
    }
}

fn status_tint(status: &str) -> gpui::Hsla {
    match status {
        "delivered" => status_ok(),
        "failed" => status_fail(),
        "received" | "rate_limited" => status_warn(),
        _ => content(0.5),
    }
}

impl SettingsView {
    pub(crate) fn webhook_service(&self) -> Option<Arc<WebhookService>> {
        self.ctx
            .webhooks
            .clone()
            .or_else(native_code_core::webhooks::global)
    }

    pub(crate) fn watch_webhooks(&mut self, cx: &mut Context<Self>) {
        if self.section != Section::Webhooks {
            return;
        }
        let Some(service) = self.webhook_service() else {
            self.webhooks.error =
                Some("The webhook service is unavailable on this machine.".into());
            self.webhooks.loaded = true;
            cx.notify();
            return;
        };
        if let Ok(settings) = service.server_settings() {
            self.webhooks.bind_lan_draft = settings.bind_lan;
            let port = self.webhook_input("webhook-port", cx);
            port.update(cx, |input, cx| {
                input.set_text(settings.port.to_string(), cx)
            });
        }
        self.refresh_webhooks(cx);
    }

    pub(crate) fn leave_webhooks(&mut self, cx: &mut Context<Self>) {
        self.webhooks.generation += 1;
        self.webhooks.task = None;
        self.webhooks.action_task = None;
        self.webhooks.loading = false;
        self.webhooks.busy = None;
        self.webhooks.loaded = false;
        self.webhooks.items.clear();
        self.webhooks.deliveries.clear();
        self.webhooks.expanded = None;
        self.webhooks.editor = None;
        self.webhooks.confirm_delete = None;
        self.webhooks.confirm_rotate = None;
        self.webhooks.notice = None;
        self.webhooks.error = None;
        self.webhooks.copied = None;
        self.webhooks.bind_lan_draft = false;
        let keys: Vec<String> = self
            .fields
            .keys()
            .filter(|key| key.starts_with("webhook-"))
            .cloned()
            .collect();
        for key in keys {
            if let Some(input) = self.fields.get(&key) {
                input.update(cx, |input, cx| input.set_text(String::new(), cx));
            }
        }
    }

    /// Re-reads the registry, receiver status and the expanded delivery log.
    pub(crate) fn refresh_webhooks(&mut self, cx: &mut Context<Self>) {
        if self.section != Section::Webhooks {
            return;
        }
        let Some(service) = self.webhook_service() else {
            return;
        };
        self.webhooks.generation += 1;
        let generation = self.webhooks.generation;
        let expanded = self.webhooks.expanded.clone();
        self.webhooks.loading = true;
        cx.notify();
        let work = cx.background_executor().spawn(async move {
            let views = service.views()?;
            let status = service.server_status();
            let deliveries = expanded
                .as_deref()
                .map(|id| service.deliveries(id, 20))
                .transpose()?
                .unwrap_or_default();
            Ok::<_, String>((views, status, deliveries))
        });
        self.webhooks.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.webhooks.generation != generation {
                    return;
                }
                this.webhooks.loading = false;
                match result {
                    Ok((views, status, deliveries)) => {
                        this.webhooks.items = views;
                        this.webhooks.server = status;
                        this.webhooks.deliveries = deliveries;
                        this.webhooks.error = None;
                        this.webhooks.loaded = true;
                    }
                    Err(error) => this.webhooks.error = Some(error),
                }
                cx.notify();
            });
        }));
    }

    /// Called by the shell when the receiver or a delivery changes while the
    /// page is open.
    pub(crate) fn webhooks_activity(&mut self, cx: &mut Context<Self>) {
        if self.section == Section::Webhooks {
            self.refresh_webhooks(cx);
        }
    }

    fn webhook_input(&mut self, key: &'static str, cx: &mut Context<Self>) -> Entity<Input> {
        if let Some(input) = self.fields.get(key) {
            return input.clone();
        }
        let (label, placeholder, _) = field_spec(key);
        let input = cx.new(|cx| {
            if key == "webhook-template" {
                let mut input = Input::multiline_field(label, placeholder, cx);
                input.set_font_size(12.);
                input.set_min_height(76.);
                input
            } else {
                let mut input = Input::field(label, placeholder, content(0.35), cx);
                input.set_font_size(12.);
                input
            }
        });
        self._subscriptions
            .push(cx.subscribe(&input, |_, _, _: &crate::input::Changed, cx| cx.notify()));
        self.fields.insert(key.to_owned(), input.clone());
        input
    }

    fn webhook_value(&self, key: &str, cx: &Context<Self>) -> String {
        self.fields
            .get(key)
            .map(|input| input.read(cx).content.to_string())
            .unwrap_or_default()
    }

    fn webhook_set_field(&mut self, key: &'static str, text: String, cx: &mut Context<Self>) {
        let input = self.webhook_input(key, cx);
        input.update(cx, |input, cx| input.set_text(text, cx));
    }

    fn webhook_clear_field(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(input) = self.fields.get(key) {
            input.update(cx, |input, cx| input.set_text(String::new(), cx));
        }
    }

    fn webhook_notice(&mut self, message: impl Into<String>, error: bool, cx: &mut Context<Self>) {
        self.webhooks.notice = Some((message.into(), error));
        cx.notify();
    }

    fn set_webhook_busy(&mut self, label: Option<&str>, cx: &mut Context<Self>) {
        self.webhooks.busy = label.map(str::to_owned);
        cx.notify();
    }

    /// Opens the create/edit dialog with its inputs seeded from `webhook`.
    fn open_webhook_editor(&mut self, webhook: Option<WebhookView>, cx: &mut Context<Self>) {
        self.webhooks.confirm_delete = None;
        self.webhooks.confirm_rotate = None;
        self.webhooks.notice = None;
        let default_bot = self
            .ctx
            .bots
            .iter()
            .find(|bot| !bot.archived)
            .map(|bot| bot.id.clone())
            .unwrap_or_default();
        let (editor, name, description, target, template) = match webhook {
            Some(webhook) => (
                WebhookEditor {
                    id: Some(webhook.id.clone()),
                    destination: webhook.destination,
                    enabled: webhook.enabled,
                },
                webhook.name,
                webhook.description,
                webhook.target,
                webhook.template,
            ),
            None => (
                WebhookEditor {
                    id: None,
                    destination: Destination::Bot,
                    enabled: true,
                },
                String::new(),
                String::new(),
                default_bot,
                String::new(),
            ),
        };
        for (key, value) in [
            ("webhook-name", name),
            ("webhook-description", description),
            ("webhook-target", target),
            ("webhook-template", template),
        ] {
            self.webhook_set_field(key, value, cx);
        }
        self.webhooks.editor = Some(editor);
        cx.notify();
    }

    fn close_webhook_editor(&mut self, cx: &mut Context<Self>) {
        self.webhooks.editor = None;
        for key in [
            "webhook-name",
            "webhook-description",
            "webhook-target",
            "webhook-template",
        ] {
            self.webhook_clear_field(key, cx);
        }
        cx.notify();
    }

    fn save_webhook_editor(&mut self, cx: &mut Context<Self>) {
        if self.webhooks.busy.is_some() {
            return;
        }
        let Some(editor) = self.webhooks.editor.clone() else {
            return;
        };
        let Some(service) = self.webhook_service() else {
            self.webhook_notice("The webhook service is unavailable.", true, cx);
            return;
        };
        let name = self.webhook_value("webhook-name", cx).trim().to_owned();
        let description = self
            .webhook_value("webhook-description", cx)
            .trim()
            .to_owned();
        let target = self.webhook_value("webhook-target", cx).trim().to_owned();
        let template = self.webhook_value("webhook-template", cx);
        if name.is_empty() {
            self.webhook_notice("Give this webhook a name.", true, cx);
            return;
        }
        if target.is_empty() {
            self.webhook_notice("Choose a Bot or enter the automation event name.", true, cx);
            return;
        }
        let input = WebhookInput {
            id: editor.id.clone().unwrap_or_default(),
            name,
            description,
            enabled: editor.enabled,
            destination: editor.destination,
            target,
            template,
        };
        let editing = editor.id.is_some();
        let input_enabled = input.enabled;
        self.set_webhook_busy(Some("Saving webhook…"), cx);
        self.webhooks.notice = None;
        let now = now_ms();
        let work = cx.background_executor().spawn(async move {
            if editing {
                service.update(&input, now).map(|_| ())
            } else {
                service.create(&input, now).map(|_| ())
            }
        });
        self.webhooks.action_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.webhooks.busy = None;
                match result {
                    Ok(()) => {
                        this.webhooks.editor = None;
                        for key in [
                            "webhook-name",
                            "webhook-description",
                            "webhook-target",
                            "webhook-template",
                        ] {
                            this.webhook_clear_field(key, cx);
                        }
                        let message = if editing {
                            "Webhook saved."
                        } else if input_enabled {
                            "Webhook created. Copy its URL and secret into your external service."
                        } else {
                            "Webhook created while paused. Enable it when your service is ready."
                        };
                        this.webhooks.notice = Some((message.into(), false));
                        cx.emit(SettingsEvent::WebhooksChanged);
                    }
                    Err(error) => this.webhooks.notice = Some((error, true)),
                }
                this.refresh_webhooks(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn toggle_webhook(&mut self, id: String, enabled: bool, cx: &mut Context<Self>) {
        if self.webhooks.busy.is_some() {
            return;
        }
        let Some(service) = self.webhook_service() else {
            return;
        };
        self.set_webhook_busy(
            Some(if enabled {
                "Enabling webhook…"
            } else {
                "Pausing webhook…"
            }),
            cx,
        );
        let target = id.clone();
        let now = now_ms();
        let work = cx
            .background_executor()
            .spawn(async move { service.set_enabled(&target, enabled, now).map(|_| ()) });
        self.webhooks.action_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.webhooks.busy = None;
                match result {
                    Ok(()) => {
                        this.webhooks.notice = Some((
                            if enabled {
                                "Webhook enabled."
                            } else {
                                "Webhook paused."
                            }
                            .into(),
                            false,
                        ));
                        cx.emit(SettingsEvent::WebhooksChanged);
                    }
                    Err(error) => this.webhooks.notice = Some((error, true)),
                }
                this.refresh_webhooks(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn rotate_webhook_secret(&mut self, id: String, cx: &mut Context<Self>) {
        if self.webhooks.busy.is_some() {
            return;
        }
        let Some(service) = self.webhook_service() else {
            return;
        };
        self.webhooks.confirm_rotate = None;
        self.set_webhook_busy(Some("Rotating secret…"), cx);
        let now = now_ms();
        let target = id.clone();
        let work = cx.background_executor().spawn(async move {
            // Drop the new value here; the UI reveals it only when copied.
            let _secret = service.rotate_secret(&target, now)?;
            Ok::<_, String>(())
        });
        self.webhooks.action_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.webhooks.busy = None;
                match result {
                    Ok(()) => {
                        this.webhooks.notice = Some((
                            "Secret rotated. Copy the new secret and update your external service."
                                .into(),
                            false,
                        ));
                        cx.emit(SettingsEvent::WebhooksChanged);
                    }
                    Err(error) => this.webhooks.notice = Some((error, true)),
                }
                this.refresh_webhooks(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn copy_webhook_secret(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(service) = self.webhook_service() else {
            return;
        };
        self.webhooks.notice = None;
        let target = id.clone();
        let work = cx
            .background_executor()
            .spawn(async move { service.reveal_secret(&target) });
        self.webhooks.action_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(secret) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(secret.to_string()));
                        this.webhooks.copied = Some(id);
                        this.webhooks.notice = Some((
                            "Secret copied to the clipboard. Treat it like a password.".into(),
                            false,
                        ));
                    }
                    Err(error) => this.webhooks.notice = Some((error, true)),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn delete_webhook(&mut self, id: String, cx: &mut Context<Self>) {
        if self.webhooks.busy.is_some() {
            return;
        }
        let Some(service) = self.webhook_service() else {
            return;
        };
        self.webhooks.confirm_delete = None;
        self.set_webhook_busy(Some("Deleting webhook…"), cx);
        let target = id.clone();
        let work = cx
            .background_executor()
            .spawn(async move { service.delete(&target) });
        self.webhooks.action_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.webhooks.busy = None;
                match result {
                    Ok(()) => {
                        if this.webhooks.expanded.as_deref() == Some(id.as_str()) {
                            this.webhooks.expanded = None;
                        }
                        this.webhooks.notice = Some(("Webhook deleted.".into(), false));
                        cx.emit(SettingsEvent::WebhooksChanged);
                    }
                    Err(error) => this.webhooks.notice = Some((error, true)),
                }
                this.refresh_webhooks(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn test_webhook(&mut self, id: String, cx: &mut Context<Self>) {
        if self.webhooks.busy.is_some() {
            return;
        }
        let Some(service) = self.webhook_service() else {
            return;
        };
        self.set_webhook_busy(Some("Sending signed test…"), cx);
        let now = now_ms();
        let target = id;
        let work = cx
            .background_executor()
            .spawn(async move { webhooks::self_test(&service, &target, now) });
        self.webhooks.action_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.webhooks.busy = None;
                match result {
                    Ok(value) => {
                        let status = value["status"].as_u64().unwrap_or(202);
                        this.webhooks.notice = Some((
                            format!(
                                "Signed test accepted (HTTP {status}). Open Deliveries to see the result."
                            ),
                            false,
                        ));
                    }
                    Err(error) => this.webhooks.notice = Some((error, true)),
                }
                this.refresh_webhooks(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn save_receiver_settings(&mut self, cx: &mut Context<Self>) {
        if self.webhooks.busy.is_some() {
            return;
        }
        let Some(service) = self.webhook_service() else {
            return;
        };
        let raw = self.webhook_value("webhook-port", cx);
        let Ok(port) = raw.trim().parse::<u16>() else {
            self.webhook_notice("Enter a port from 1 to 65535.", true, cx);
            return;
        };
        if port == 0 {
            self.webhook_notice("Enter a port from 1 to 65535.", true, cx);
            return;
        }
        let settings = ServerSettings {
            port,
            bind_lan: self.webhooks.bind_lan_draft,
        };
        self.set_webhook_busy(Some("Applying receiver settings…"), cx);
        let work = cx
            .background_executor()
            .spawn(async move { service.set_server_settings(&settings) });
        self.webhooks.action_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.webhooks.busy = None;
                match result {
                    Ok(()) => {
                        this.webhooks.notice = Some(("Receiver settings applied.".into(), false));
                        cx.emit(SettingsEvent::WebhooksChanged);
                    }
                    Err(error) => this.webhooks.notice = Some((error, true)),
                }
                this.refresh_webhooks(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn toggle_webhook_deliveries(&mut self, id: String, cx: &mut Context<Self>) {
        self.webhooks.confirm_delete = None;
        self.webhooks.confirm_rotate = None;
        if self.webhooks.expanded.as_deref() == Some(id.as_str()) {
            self.webhooks.expanded = None;
            self.webhooks.deliveries.clear();
            cx.notify();
        } else {
            self.webhooks.expanded = Some(id);
            self.refresh_webhooks(cx);
        }
    }

    /// Escape inside Settings closes the dialog or inline confirmation first.
    pub(crate) fn dismiss_webhooks_transient(&mut self, cx: &mut Context<Self>) -> bool {
        if self.webhooks.editor.is_some() {
            self.close_webhook_editor(cx);
            return true;
        }
        if self.webhooks.confirm_delete.take().is_some()
            || self.webhooks.confirm_rotate.take().is_some()
        {
            cx.notify();
            return true;
        }
        false
    }

    fn webhook_field_box(&mut self, key: &'static str, cx: &mut Context<Self>) -> Div {
        let input = self.webhook_input(key, cx);
        let selector = format!("settings-{key}");
        if key == "webhook-template" {
            area(input)
        } else {
            field(input)
        }
        .debug_selector(move || selector.clone())
    }

    fn destination_label(&self, webhook: &WebhookView) -> String {
        match webhook.destination {
            Destination::Bot => {
                let name = self
                    .ctx
                    .bots
                    .iter()
                    .find(|bot| bot.id == webhook.target)
                    .map(|bot| bot.name.clone())
                    .unwrap_or_else(|| webhook.target.clone());
                name
            }
            Destination::Automation => format!("Event “{}”", webhook.target),
        }
    }

    /// How the last request went, or that none has come.
    fn webhook_last_delivery(&self, webhook: &WebhookView) -> AnyElement {
        let Some(at) = webhook.last_delivery_at else {
            return status_badge("No deliveries yet", content(0.45), false);
        };
        let status = webhook
            .last_delivery_status
            .as_deref()
            .unwrap_or("received");
        let label = match status {
            "delivered" => "Delivered",
            "failed" => "Failed",
            "received" => "Received",
            _ => status,
        };
        let age = crate::artifacts::relative_time(at.max(0) as u64);
        status_badge(format!("{label} {age}"), status_tint(status), false)
    }

    fn webhook_deliveries_panel(&self, webhook_id: &str) -> AnyElement {
        let deliveries: Vec<&WebhookDelivery> = self
            .webhooks
            .deliveries
            .iter()
            .filter(|delivery| delivery.webhook_id == webhook_id)
            .collect();
        if deliveries.is_empty() {
            return div()
                .debug_selector(|| "webhook-deliveries-empty".into())
                .child(note("Nothing yet. Use Send test to try it."))
                .into_any_element();
        }
        div()
            .id("webhook-deliveries-panel")
            .debug_selector(|| "webhook-deliveries-panel".into())
            .mx_4()
            .mb_4()
            .max_h(px(230.))
            .overflow_y_scroll()
            .rounded_lg()
            .bg(content(0.03))
            .children(deliveries.into_iter().enumerate().map(|(index, delivery)| {
                let id = delivery.id.clone();
                let payload = delivery.payload.clone();
                let error = delivery.error.clone();
                div()
                    .debug_selector({
                        let id = id.clone();
                        move || format!("webhook-delivery-{id}")
                    })
                    .when(index > 0, |d| d.border_t_1().border_color(content(0.06)))
                    .px(px(10.))
                    .py(px(8.))
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(px(11.))
                            .text_color(content(0.45))
                            .child(status_badge(
                                delivery.status_label(),
                                status_tint(&delivery.status),
                                true,
                            ))
                            .child(format!("HTTP {}", delivery.status_code))
                            .when(!delivery.event.trim().is_empty(), |d| {
                                d.child(format!("· {}", delivery.event.trim()))
                            })
                            .child(format!(
                                "· {}",
                                crate::artifacts::relative_time(delivery.received_at.max(0) as u64)
                            ))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .child(format!("· {}", delivery.delivery_key)),
                            ),
                    )
                    .when_some(error, |d, error| {
                        d.child(
                            div()
                                .text_size(px(11.))
                                .text_color(status_fail())
                                .child(error),
                        )
                    })
                    .when(!payload.trim().is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(11.))
                                .line_height(px(16.))
                                .text_color(content(0.62))
                                .child(payload),
                        )
                    })
                    .into_any_element()
            }))
            .into_any_element()
    }

    fn webhook_row(
        &mut self,
        webhook: WebhookView,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = webhook.id.clone();
        let enabled = webhook.enabled;
        let expanded = self.webhooks.expanded.as_deref() == Some(id.as_str());
        let confirming_delete = self.webhooks.confirm_delete.as_deref() == Some(id.as_str());
        let confirming_rotate = self.webhooks.confirm_rotate.as_deref() == Some(id.as_str());
        let has_url = webhook.url.is_some();
        let url_text = webhook.url.clone().unwrap_or_else(|| webhook.path.clone());
        // Each row owns a uniquely identified switch so multiple webhooks
        // never collide on the same GPUI element id.
        let toggle = {
            let selector = format!("webhook-toggle-{id}");
            let target = id.clone();
            switch(
                SharedString::from(selector.clone()),
                format!("Use {}", webhook.name),
                enabled,
                busy,
            )
            .debug_selector(move || selector.clone())
            .when(!busy, |d| {
                d.on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_webhook(target.clone(), !enabled, cx)
                }))
            })
        };
        let menu = {
            let (secret, rotate, test, deliveries, delete) =
                (id.clone(), id.clone(), id.clone(), id.clone(), id.clone());
            let edit = webhook.clone();
            self.more_menu(
                SharedString::from(format!("webhook-more-{id}")),
                format!("More for {}", webhook.name),
                busy,
                vec![
                    Choice::new(
                        format!("webhook-edit-{id}"),
                        "Edit…",
                        "pencil",
                        move |this, _, cx| this.open_webhook_editor(Some(edit.clone()), cx),
                    ),
                    Choice::new(
                        format!("webhook-test-{id}"),
                        "Send test",
                        "zap",
                        move |this, _, cx| this.test_webhook(test.clone(), cx),
                    )
                    .disabled(!enabled),
                    Choice::new(
                        format!("webhook-deliveries-{id}"),
                        if expanded {
                            "Hide deliveries"
                        } else {
                            "Deliveries"
                        },
                        "clock",
                        move |this, _, cx| this.toggle_webhook_deliveries(deliveries.clone(), cx),
                    ),
                    Choice::new(
                        format!("webhook-copy-secret-{id}"),
                        "Copy secret",
                        "copy",
                        move |this, _, cx| this.copy_webhook_secret(secret.clone(), cx),
                    ),
                    Choice::new(
                        format!("webhook-rotate-{id}"),
                        "Rotate secret…",
                        "refresh-cw",
                        move |this, _, cx| {
                            this.webhooks.confirm_delete = None;
                            this.webhooks.confirm_rotate = Some(rotate.clone());
                            cx.notify();
                        },
                    ),
                    Choice::new(
                        format!("webhook-delete-{id}"),
                        "Delete…",
                        "trash",
                        move |this, _, cx| {
                            this.webhooks.confirm_rotate = None;
                            this.webhooks.confirm_delete = Some(delete.clone());
                            cx.notify();
                        },
                    )
                    .danger(),
                ],
                cx,
            )
        };
        let copy = {
            let (url, copied) = (url_text.clone(), id.clone());
            let selector = format!("webhook-copy-url-{id}");
            secondary_button(
                SharedString::from(selector.clone()),
                "Copy URL",
                false,
                busy || !has_url,
            )
            .debug_selector(move || selector.clone())
            .when(!busy && has_url, |d| {
                d.on_click(cx.listener(move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                    this.webhooks.copied = Some(copied.clone());
                    this.webhook_notice("URL copied.", false, cx);
                }))
            })
        };
        let mut line = format!("Wakes {}", self.destination_label(&webhook));
        if !webhook.description.trim().is_empty() {
            line = format!("{line} · {}", webhook.description.trim());
        }
        let head = self.row_with(
            None,
            true,
            Some(mark(icon("zap", 15.).text_color(content(0.7))).into_any_element()),
            webhook.name.clone(),
            Some(line.into()),
            vec![
                self.webhook_last_delivery(&webhook),
                div()
                    .debug_selector(|| "webhook-toggle".into())
                    .child(toggle)
                    .into_any_element(),
                div()
                    .debug_selector(|| "webhook-actions".into())
                    .child(menu)
                    .into_any_element(),
            ],
        );
        let mut row = div()
            .debug_selector(|| "webhook-card".into())
            .flex()
            .flex_col()
            .child(head)
            .child(
                div()
                    .debug_selector(|| "webhook-url".into())
                    .pl(px(64.))
                    .pr_4()
                    .pb_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(content(if has_url { 0.65 } else { 0.4 }))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .font_family(crate::fonts::mono())
                            .child(url_text),
                    )
                    .child(copy),
            );
        if let Some(error) = webhook
            .last_delivery_error
            .as_deref()
            .filter(|error| !error.trim().is_empty())
        {
            row = row.child(
                div()
                    .pl(px(64.))
                    .pr_4()
                    .pb_3()
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(status_fail())
                    .child(error.to_owned()),
            );
        }
        if confirming_rotate {
            let target = id.clone();
            row = row.child(confirm(
                "Rotate this secret? The service is refused until you give it the new one.",
                vec![
                    secondary_button(
                        SharedString::from(format!("webhook-cancel-rotate-{id}")),
                        "Cancel",
                        false,
                        busy,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.webhooks.confirm_rotate = None;
                        cx.notify();
                    }))
                    .into_any_element(),
                    primary_button(
                        SharedString::from(format!("webhook-confirm-rotate-{id}")),
                        "Rotate",
                        busy,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.rotate_webhook_secret(target.clone(), cx)
                    }))
                    .into_any_element(),
                ],
            ));
        }
        if confirming_delete {
            let target = id.clone();
            row = row.child(confirm(
                "Delete this webhook, its deliveries and its secret? This cannot be undone.",
                vec![
                    secondary_button(
                        SharedString::from(format!("webhook-cancel-delete-{id}")),
                        "Cancel",
                        false,
                        busy,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.webhooks.confirm_delete = None;
                        cx.notify();
                    }))
                    .into_any_element(),
                    secondary_button(
                        SharedString::from(format!("webhook-confirm-delete-{id}")),
                        "Delete",
                        true,
                        busy,
                    )
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.delete_webhook(target.clone(), cx)),
                    )
                    .into_any_element(),
                ],
            ));
        }
        if expanded {
            row = row.child(self.webhook_deliveries_panel(&webhook.id));
        }
        row.into_any_element()
    }

    fn receiver_group(&mut self, service: &WebhookService, cx: &mut Context<Self>) -> AnyElement {
        let status = self.webhooks.server.clone();
        let error = status
            .error
            .clone()
            .or_else(|| service.server_status().error.clone());
        let any_active = self.webhooks.items.iter().any(|webhook| webhook.enabled);
        let (state, tint) = if !status.running {
            if error.is_some() {
                ("Unavailable", status_fail())
            } else if any_active {
                ("Starting", status_warn())
            } else {
                ("Off until a webhook is on", content(0.45))
            }
        } else if status.bind_lan {
            ("Open to your network", status_warn())
        } else {
            ("Running", status_ok())
        };
        let mut children: Vec<AnyElement> = Vec::new();
        let address = status.running.then(|| {
            let base = status.base_url().unwrap_or_default();
            match status.lan_url() {
                Some(lan) => format!("{base} · {lan}"),
                None => base,
            }
        });
        children.push(
            div()
                .debug_selector(|| "webhook-receiver-address".into())
                .child(self.row(
                    None,
                    true,
                    "Status",
                    address.map(Into::into),
                    vec![status_badge(state, tint, false)],
                ))
                .into_any_element(),
        );
        if let Some(error) = error.clone() {
            children.push(
                div()
                    .debug_selector(|| "webhook-receiver-error".into())
                    .px_4()
                    .pb_3()
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(status_fail())
                    .child(error)
                    .into_any_element(),
            );
        }
        let port_field = self
            .webhook_field_box("webhook-port", cx)
            .w(px(96.))
            .into_any_element();
        let busy = self.webhooks.busy.is_some();
        children.push(self.row(
            Some("webhooks-port"),
            false,
            titled("Port", "If it is busy, another free port is used."),
            None,
            vec![
                port_field,
                secondary_button("webhook-apply-port", "Apply", false, busy)
                    .on_click(cx.listener(|this, _, _, cx| this.save_receiver_settings(cx)))
                    .into_any_element(),
            ],
        ));
        let bind_lan = self.webhooks.bind_lan_draft;
        let toggle = self.toggle(
            "webhook-lan",
            "Allow your network",
            bind_lan,
            busy,
            cx,
            |this, on, cx| {
                this.webhooks.bind_lan_draft = on;
                this.save_receiver_settings(cx);
            },
        );
        children.push(self.row(
            Some("webhooks-lan"),
            false,
            "Allow your network",
            Some("Only on networks you trust. Requests must still be signed.".into()),
            vec![toggle],
        ));
        self.group(
            Some("webhooks-receiver"),
            false,
            "Receiver",
            None,
            None,
            children,
        )
    }

    pub(crate) fn webhooks_page(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut page: Vec<AnyElement> = Vec::new();
        if let Some((message, error)) = self.webhooks.notice.clone() {
            page.push(notice(
                "webhook-notice",
                if error { Tone::Bad } else { Tone::Good },
                message,
                None,
            ));
        }
        if let Some(busy) = self.webhooks.busy.clone() {
            page.push(notice("webhook-busy", Tone::Info, busy, None));
        }
        let Some(service) = self.webhook_service() else {
            page.push(self.lead(vec![note("Webhooks are not available on this PC.")]));
            return page;
        };
        if !self.webhooks.loaded && self.webhooks.loading {
            page.push(self.lead(vec![loading("Loading webhooks…")]));
            return page;
        }
        if let Some(error) = self.webhooks.error.clone() {
            page.push(notice("webhook-error", Tone::Bad, error, None));
        }
        let busy = self.webhooks.busy.is_some();
        let items = self.webhooks.items.clone();
        let rows = if items.is_empty() {
            vec![
                empty(
                    "zap",
                    "No webhooks yet",
                    Some("Create one and give its URL and secret to GitHub, Stripe, CI or your own script.".into()),
                    None,
                )
                .into_any_element(),
            ]
        } else {
            items
                .into_iter()
                .enumerate()
                .map(|(ix, webhook)| {
                    div()
                        .when(ix > 0, |d| d.border_t_1().border_color(content(0.05)))
                        .child(self.webhook_row(webhook, busy, cx))
                        .into_any_element()
                })
                .collect()
        };
        page.push(self.group(
            Some("webhooks-list"),
            true,
            titled(
                "Your webhooks",
                "Requests need a valid HMAC-SHA256 signature. What they bring reaches agents marked as untrusted.",
            ),
            None,
            None,
            rows,
        ));
        page.push(self.receiver_group(&service, cx));
        page
    }

    /// New webhook, beside the page's name.
    pub(super) fn webhooks_action(&self, cx: &mut Context<Self>) -> AnyElement {
        let disabled = self.webhooks.busy.is_some() || self.webhook_service().is_none();
        primary_button("webhooks-new", "New webhook", disabled)
            .debug_selector(|| "webhooks-new".into())
            .when(!disabled, |d| {
                d.on_click(cx.listener(|this, _, _, cx| this.open_webhook_editor(None, cx)))
            })
            .into_any_element()
    }

    /// The create/edit dialog, painted over the whole Settings viewport.
    pub(crate) fn webhooks_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let editor = self.webhooks.editor.clone()?;
        if self.section != Section::Webhooks {
            return None;
        }
        let busy = self.webhooks.busy.is_some();
        let viewport = window.viewport_size();
        let width = DIALOG_WIDTH.min((viewport.width.as_f32() - 24.).max(0.));
        let max_height = (viewport.height.as_f32() - 32.).max(0.);
        let destination = editor.destination;
        let destination_value = match destination {
            Destination::Bot => "bot",
            Destination::Automation => "automation",
        };
        let segmented = self.segmented(
            "webhook-destination",
            "Destination",
            destination_value,
            &[("bot", "Bot"), ("automation", "Automation event")],
            cx,
            |this, value, cx| {
                let Some(editor) = this.webhooks.editor.as_mut() else {
                    return;
                };
                let next = if value == "automation" {
                    Destination::Automation
                } else {
                    Destination::Bot
                };
                if editor.destination != next {
                    editor.destination = next;
                    if next == Destination::Bot {
                        let default_bot = this
                            .ctx
                            .bots
                            .iter()
                            .find(|bot| !bot.archived)
                            .map(|bot| bot.id.clone())
                            .unwrap_or_default();
                        this.webhook_set_field("webhook-target", default_bot, cx);
                    } else {
                        this.webhook_set_field("webhook-target", String::new(), cx);
                    }
                }
                cx.notify();
            },
        );
        let name = self
            .webhook_field_box("webhook-name", cx)
            .into_any_element();
        let description = self
            .webhook_field_box("webhook-description", cx)
            .into_any_element();
        let target_text = self.webhook_value("webhook-target", cx);
        let target_input = self
            .webhook_field_box("webhook-target", cx)
            .into_any_element();
        let bot_chips: Vec<AnyElement> = if destination == Destination::Bot {
            self.ctx
                .bots
                .iter()
                .filter(|bot| !bot.archived)
                .take(8)
                .enumerate()
                .map(|(index, bot)| {
                    let selected = bot.id == target_text;
                    let id = bot.id.clone();
                    secondary_button(("webhook-bot-choice", index), bot.name.clone(), false, busy)
                        .when(selected, |d| d.bg(content(0.12)).text_color(content(1.)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(editor) = this.webhooks.editor.as_mut() {
                                editor.destination = Destination::Bot;
                            }
                            this.webhook_set_field("webhook-target", id.clone(), cx);
                            cx.notify();
                        }))
                        .into_any_element()
                })
                .collect()
        } else {
            Vec::new()
        };
        let template = self
            .webhook_field_box("webhook-template", cx)
            .into_any_element();
        let enabled = editor.enabled;
        let enabled_toggle = self.toggle(
            "webhook-edit-enabled",
            "Webhook enabled",
            enabled,
            busy,
            cx,
            |this, on, cx| {
                if let Some(editor) = &mut this.webhooks.editor {
                    editor.enabled = on;
                }
                cx.notify();
            },
        );
        let title = if editor.id.is_some() {
            "Edit webhook"
        } else {
            "New webhook"
        };
        let save = primary_button(
            "webhook-edit-save",
            if busy { "Saving…" } else { "Save" },
            busy,
        )
        .debug_selector(|| "webhook-edit-save".into())
        .on_click(cx.listener(|this, _, _, cx| this.save_webhook_editor(cx)));
        let cancel = secondary_button("webhook-edit-cancel", "Cancel", false, busy)
            .debug_selector(|| "webhook-edit-cancel".into())
            .on_click(cx.listener(|this, _, _, cx| this.close_webhook_editor(cx)));
        let (target_label, target_help) = match destination {
            Destination::Bot => ("Bot", "The event arrives in its chat, as untrusted data."),
            Destination::Automation => (
                "Event name",
                "Add a Webhook trigger with this name to an automation.",
            ),
        };
        Some(
            div()
                .id("webhook-editor-overlay")
                .debug_selector(|| "webhook-editor-overlay".into())
                .absolute()
                .inset_0()
                .occlude()
                .child(crate::modal::scrim("webhook-editor-scrim"))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.close_webhook_editor(cx);
                    }),
                )
                .child(
                    div()
                        .id("webhook-editor-dialog")
                        .debug_selector(|| "webhook-editor-dialog".into())
                        .role(Role::Dialog)
                        .aria_label(title)
                        .relative()
                        .w(px(width))
                        .max_h(px(max_height))
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .rounded(px(16.))
                        .shadow_2xl()
                        .border_1()
                        .border_color(content(0.08))
                        .bg(shell_fill())
                        .text_color(content(1.))
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex_shrink_0()
                                .px(px(18.))
                                .py(px(14.))
                                .border_b_1()
                                .border_color(content(0.07))
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(15.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .id("webhook-editor-close")
                                        .role(Role::Button)
                                        .aria_label("Close")
                                        .size(px(26.))
                                        .rounded(px(6.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_color(content(0.5))
                                        .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
                                        .child(icon("close", 14.))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.close_webhook_editor(cx)
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .id("webhook-editor-scroll")
                                .debug_selector(|| "webhook-editor-scroll".into())
                                .min_h_0()
                                .overflow_y_scroll()
                                .p(px(18.))
                                .flex()
                                .flex_col()
                                .gap_4()
                                .child(labelled("Name", name))
                                .child(labelled("Description", description))
                                .child(labelled("Wakes", div().flex().child(segmented)))
                                .child(labelled(
                                    titled(target_label, target_help),
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_2()
                                        .when(!bot_chips.is_empty(), |d| {
                                            d.child(
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .gap(px(6.))
                                                    .children(bot_chips),
                                            )
                                        })
                                        .child(target_input),
                                ))
                                .child(labelled(
                                    titled(
                                        "Message",
                                        "Leave empty for the whole payload. Use {{payload}}, {{text}}, {{event}}, {{delivery}}, {{webhook.name}} or any path in the payload.",
                                    ),
                                    template,
                                ))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .child(enabled_toggle)
                                        .child(
                                            div()
                                                .text_size(px(12.))
                                                .text_color(content(0.72))
                                                .child("Enabled"),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .px(px(18.))
                                .py(px(12.))
                                .border_t_1()
                                .border_color(content(0.07))
                                .flex()
                                .items_center()
                                .justify_end()
                                .gap(px(8.))
                                .child(cancel)
                                .child(save),
                        ),
                )
                .into_any_element(),
        )
    }
}
