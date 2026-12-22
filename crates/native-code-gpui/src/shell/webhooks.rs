//! Incoming webhook lifecycle: the local receiver starts while at least one
//! enabled webhook exists, restarts when its port/LAN settings change, and
//! hands verified events to a Bot chat or to matching automation runs.
use super::*;
use native_code_core::webhooks::{self, ServerStatus, WebhookEvent, WebhookServer};
use serde_json::json;

fn now_ms() -> i64 {
    native_code_core::time::now_ms().min(i64::MAX as u64) as i64
}

impl Shell {
    /// Called once during startup, after the automations service exists.
    pub(super) fn init_webhooks(&mut self, cx: &mut Context<Self>) {
        if cx.is_test() {
            return;
        }
        let Some(service) = native_code_core::webhooks::global() else {
            return;
        };
        self.webhook_service = Some(service);
        let slot = self.webhook_server.clone();
        cx.on_app_quit(move |_, cx| {
            let slot = slot.clone();
            cx.background_executor().spawn(async move {
                slot.lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .take();
            })
        })
        .detach();
        self.sync_webhook_server(true, cx);
    }

    /// Applies the saved receiver settings and the "first active webhook"
    /// rule. Re-starts only on a real change unless `force` is set.
    pub(crate) fn sync_webhook_server(&mut self, force: bool, cx: &mut Context<Self>) {
        let Some(service) = self.webhook_service.clone() else {
            return;
        };
        let settings = service.server_settings().unwrap_or_default();
        let any_enabled = service
            .enabled()
            .map(|items| !items.is_empty())
            .unwrap_or(false);
        let desired = (settings.port, settings.bind_lan, any_enabled);
        let running = self
            .webhook_server
            .lock()
            .map(|slot| slot.is_some())
            .unwrap_or(false);
        if !force && self.webhook_applied == Some(desired) && running == any_enabled {
            return;
        }
        self.webhook_applied = Some(desired);
        self.webhook_task = None;
        self.webhook_server
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take();
        if !any_enabled {
            service.set_server_status(ServerStatus {
                running: false,
                port: 0,
                preferred_port: settings.port,
                bind_lan: settings.bind_lan,
                fallback: false,
                error: None,
            });
            self.refresh_settings_after_webhooks(cx);
            return;
        }
        match WebhookServer::start(service, &settings) {
            Ok((server, events)) => {
                *self
                    .webhook_server
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner()) = Some(server);
                self.webhook_task = Some(cx.spawn(async move |this, cx| {
                    while let Ok(event) = events.recv().await {
                        if this
                            .update(cx, |this, cx| this.dispatch_webhook_event(event, cx))
                            .is_err()
                        {
                            break;
                        }
                    }
                }));
            }
            Err(_error) => {
                // The service status carries the clear binding error for the UI.
            }
        }
        self.refresh_settings_after_webhooks(cx);
    }

    fn refresh_settings_after_webhooks(&mut self, cx: &mut Context<Self>) {
        if let Some(settings) = self.settings.clone() {
            // The Settings view may be mid-update while it emits
            // `WebhooksChanged`; refresh it once that lease is released.
            cx.defer(move |cx| {
                settings.update(cx, |view, cx| view.webhooks_activity(cx));
            });
        }
        cx.notify();
    }

    fn finish_webhook_delivery(
        &self,
        webhook_id: &str,
        delivery_id: &str,
        status: &str,
        error: Option<&str>,
    ) {
        if let Some(service) = self.webhook_service.clone() {
            let _ = service.complete_delivery(webhook_id, delivery_id, status, error, now_ms());
        }
    }

    /// Dispatches one verified request on the main thread. Automation claims
    /// run on a worker; Bot delivery uses the Bot's normal outbox pipeline.
    pub(super) fn dispatch_webhook_event(&mut self, event: WebhookEvent, cx: &mut Context<Self>) {
        match event.webhook.destination {
            native_code_core::webhooks::Destination::Automation => {
                let automation_service = self.automation_state.service.clone();
                let store = self.store.clone();
                let webhook = event.webhook.clone();
                let delivery_id = event.delivery_id.clone();
                let payload = event.payload.clone();
                let raw_text = event.raw_text.clone();
                let event_name = event.event.clone();
                let received_at = event.received_at;
                let work = cx.background_executor().spawn(async move {
                    match automation_service {
                        Some(handle) => {
                            let mut service = handle
                                .lock()
                                .map_err(|_| "Automations are unavailable".to_string())?;
                            webhooks::claim_webhook_automations(
                                &mut service,
                                &webhook,
                                &delivery_id,
                                &payload,
                                raw_text.as_deref(),
                                &event_name,
                                received_at,
                            )
                        }
                        None => {
                            let path = locked(&store)?.database_path().to_path_buf();
                            let mut service = native_code_core::automations::Service::open(&path)?;
                            webhooks::claim_webhook_automations(
                                &mut service,
                                &webhook,
                                &delivery_id,
                                &payload,
                                raw_text.as_deref(),
                                &event_name,
                                received_at,
                            )
                        }
                    }
                });
                let webhook_id = event.webhook.id.clone();
                let delivery_id = event.delivery_id.clone();
                let target = event.webhook.target.clone();
                cx.spawn(async move |this, cx| {
                    let result = work.await;
                    let _ = this.update(cx, |this, cx| {
                        match result {
                            Ok(runs) if !runs.is_empty() => {
                                this.finish_webhook_delivery(
                                    &webhook_id,
                                    &delivery_id,
                                    "delivered",
                                    None,
                                );
                                for run in runs {
                                    this.launch_automation(run, false, cx);
                                }
                            }
                            Ok(_) => {
                                let error = format!(
                                    "No enabled automation has a webhook trigger for event \"{target}\"."
                                );
                                this.finish_webhook_delivery(
                                    &webhook_id,
                                    &delivery_id,
                                    "failed",
                                    Some(&error),
                                );
                            }
                            Err(error) => {
                                this.finish_webhook_delivery(
                                    &webhook_id,
                                    &delivery_id,
                                    "failed",
                                    Some(&error),
                                );
                            }
                        }
                        this.refresh_settings_after_webhooks(cx);
                    });
                })
                .detach();
            }
            native_code_core::webhooks::Destination::Bot => {
                let webhook = event.webhook.clone();
                let rendered = webhooks::compose_bot_message(
                    &webhook,
                    &event.payload,
                    event.raw_text.as_deref(),
                    &event.event,
                    &event.delivery_id,
                );
                let card = json!({
                    "id": format!("webhook-{}", event.delivery_id),
                    "type": "webhook",
                    "webhookId": webhook.id,
                    "deliveryId": event.delivery_id,
                    "name": webhook.name,
                    "event": event.event,
                    "status": "received",
                    "receivedAt": event.received_at,
                    "preview": native_code_core::webhooks::truncate_chars(&event.preview, 600),
                    "source": event.source,
                });
                let outcome = self
                    .monos
                    .clone()
                    .ok_or_else(|| "Bots are unavailable in this window.".to_string())
                    .and_then(|monos| {
                        monos.update(cx, |monos, cx| {
                            monos.deliver_webhook(&webhook, &event.delivery_id, rendered, card, cx)
                        })
                    });
                match outcome {
                    Ok(()) => {
                        self.finish_webhook_delivery(
                            &event.webhook.id,
                            &event.delivery_id,
                            "delivered",
                            None,
                        );
                    }
                    Err(error) => {
                        self.finish_webhook_delivery(
                            &event.webhook.id,
                            &event.delivery_id,
                            "failed",
                            Some(&error),
                        );
                    }
                }
                self.refresh_settings_after_webhooks(cx);
            }
        }
    }
}
