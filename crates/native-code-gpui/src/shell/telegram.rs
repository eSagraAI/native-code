//! Per-Bot Telegram runner lifecycle and dispatch: starts one long-poll worker
//! per enabled connection whose Bot is alive and not archived, routes
//! authorized messages into the Bot's outbox with a visible card and
//! untrusted-data envelope, handles Telegram commands on the main thread and
//! sends the Bot's replies back only to Telegram-originated turns.
use super::*;
use native_code_core::telegram::{
    self, RunnerOptions, TelegramEvent, TelegramIncoming, TelegramReply, TelegramService,
};
use serde_json::json;
use std::collections::HashSet;

impl Shell {
    /// Called once during startup, after the Vault and Bots exist.
    pub(super) fn init_telegram(&mut self, cx: &mut Context<Self>) {
        if cx.is_test() {
            return;
        }
        let Some(service) = native_code_core::telegram::global() else {
            return;
        };
        self.telegram_service = Some(service);
        let runtime = self.telegram_runtime.clone();
        cx.on_app_quit(move |_, _| {
            if let Ok(mut map) = runtime.lock() {
                for handle in map.values_mut() {
                    handle.stop();
                }
                map.clear();
            }
            async {}
        })
        .detach();
        self.sync_telegram_runtime(true, cx);
    }

    pub(crate) fn telegram_service(&self) -> Option<Arc<TelegramService>> {
        self.telegram_service
            .clone()
            .or_else(native_code_core::telegram::global)
    }

    /// Reconciles the running workers with the stored connections and the
    /// current roster. `force` restarts even when the connection set matches
    /// (used after connect/disconnect from the UI or app actions).
    pub(crate) fn sync_telegram_runtime(&mut self, force: bool, cx: &mut Context<Self>) {
        let Some(service) = self.telegram_service() else {
            return;
        };
        let connections = service.connections().unwrap_or_default();
        let active: HashSet<String> = self
            .bots
            .as_ref()
            .map(|bots| {
                bots.read(cx)
                    .roster
                    .bots
                    .iter()
                    .filter(|bot| !bot.archived)
                    .map(|bot| bot.id.clone())
                    .collect()
            })
            .unwrap_or_default();
        let desired: Vec<(String, String)> = connections
            .iter()
            .filter(|connection| connection.enabled && active.contains(&connection.bot_id))
            .map(|connection| {
                (
                    connection.bot_id.clone(),
                    connection.secret_entry_id.clone(),
                )
            })
            .collect();
        if !force && self.telegram_applied.as_ref() == Some(&desired) {
            return;
        }
        self.telegram_applied = Some(desired.clone());
        self.telegram_task = None;
        {
            let mut map = self
                .telegram_runtime
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            for handle in map.values_mut() {
                handle.stop();
            }
            map.clear();
        }
        if desired.is_empty() {
            self.refresh_settings_after_telegram(cx);
            return;
        }
        let (events, receiver) = async_channel::bounded::<TelegramEvent>(256);
        {
            let mut map = self
                .telegram_runtime
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            for (bot_id, _) in &desired {
                let handle = telegram::spawn_runner(
                    service.clone(),
                    bot_id.clone(),
                    RunnerOptions::default(),
                    events.clone(),
                );
                map.insert(bot_id.clone(), handle);
            }
        }
        drop(events);
        self.telegram_task = Some(cx.spawn(async move |this, cx| {
            while let Ok(event) = receiver.recv().await {
                if this
                    .update(cx, |shell, cx| shell.dispatch_telegram_event(event, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
        self.refresh_settings_after_telegram(cx);
    }

    fn refresh_settings_after_telegram(&mut self, cx: &mut Context<Self>) {
        if let Some(settings) = self.settings.clone() {
            cx.defer(move |cx| {
                settings.update(cx, |view, cx| view.telegram_activity(cx));
            });
        }
        cx.notify();
    }

    pub(super) fn dispatch_telegram_event(&mut self, event: TelegramEvent, cx: &mut Context<Self>) {
        match event {
            TelegramEvent::Status { .. } => self.refresh_settings_after_telegram(cx),
            TelegramEvent::Message(incoming) => self.handle_telegram_message(incoming, cx),
        }
    }

    fn send_telegram_text(
        &mut self,
        bot_id: String,
        chat_id: i64,
        text: String,
        cx: &mut Context<Self>,
    ) {
        let Some(service) = self.telegram_service() else {
            return;
        };
        let work = cx
            .background_executor()
            .spawn(async move { service.send_message(&bot_id, chat_id, &text) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            if let Err(error) = result {
                log::warn!("Telegram reply failed: {error}");
                let _ = this.update(cx, |shell, cx| shell.refresh_settings_after_telegram(cx));
            }
        })
        .detach();
    }

    pub(crate) fn send_telegram_reply(&mut self, reply: TelegramReply, cx: &mut Context<Self>) {
        self.send_telegram_text(reply.bot_id, reply.origin.chat_id, reply.text, cx);
    }

    fn handle_telegram_message(&mut self, mut incoming: TelegramIncoming, cx: &mut Context<Self>) {
        let Some(service) = self.telegram_service() else {
            return;
        };
        // Backend re-validation: the connection must still exist and be
        // enabled, and the chat must still be paired. The UI never gates this.
        let Ok(Some(connection)) = service.connection(&incoming.bot_id) else {
            return;
        };
        if !connection.enabled {
            return;
        }
        let Ok(Some(chat)) = service.chat(&incoming.bot_id, incoming.chat_id) else {
            return;
        };
        // Keep the latest bound thread from the database (it may have moved
        // through `/new` or the UI).
        incoming.thread_id = chat.thread_id.clone();
        let Some(bot) = self
            .bots
            .as_ref()
            .and_then(|manager| manager.read(cx).roster.get(&incoming.bot_id).cloned())
        else {
            return;
        };
        if bot.archived {
            return;
        }
        if !bot.is_live_thread(&incoming.thread_id) {
            let main = native_code_core::bot::threads::MAIN_THREAD.to_owned();
            if service
                .set_chat_thread(&incoming.bot_id, incoming.chat_id, &main)
                .is_ok()
            {
                incoming.thread_id = main;
            }
        }
        let text = incoming.text.trim().to_owned();
        let command = text
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .split('@')
            .next()
            .unwrap_or_default()
            .to_owned();
        match command.as_str() {
            "/help" | "/start" => {
                let reply = format!(
                    "{}\n\nCommands:\n/help — this message\n/new — start a new conversation\n/status — Bot and Telegram status\n/stop — stop the running turn\n\nSend any message to talk to the Bot.",
                    bot.label()
                );
                self.send_telegram_text(incoming.bot_id.clone(), incoming.chat_id, reply, cx);
            }
            "/status" => {
                let busy = self
                    .bots
                    .as_ref()
                    .is_some_and(|manager| manager.read(cx).bot_busy(&bot.id, cx));
                let thread_title = bot
                    .thread(&incoming.thread_id)
                    .map(|thread| {
                        let title = thread.title.trim();
                        if title.is_empty() {
                            thread.id.clone()
                        } else {
                            title.to_owned()
                        }
                    })
                    .unwrap_or_else(|| incoming.thread_id.clone());
                let state = match connection.state.as_str() {
                    "listening" => "Listening",
                    "connecting" => "Connecting",
                    "error" => "Error",
                    _ => connection.state.as_str(),
                };
                let mut reply = format!(
                    "Bot: {}\nTelegram: @{} ({state})\nChat: {}\nThread: {}\nTurn: {}",
                    bot.label(),
                    connection.username,
                    incoming.chat_id,
                    thread_title,
                    if busy { "working" } else { "idle" },
                );
                if let Some(error) = connection
                    .last_error
                    .as_deref()
                    .filter(|error| !error.trim().is_empty())
                {
                    reply.push_str(&format!("\nLast error: {error}"));
                }
                self.send_telegram_text(incoming.bot_id.clone(), incoming.chat_id, reply, cx);
            }
            "/new" => {
                let created = self
                    .bots
                    .as_ref()
                    .ok_or_else(|| "Bots are unavailable in this window.".to_string())
                    .and_then(|manager| {
                        manager.update(cx, |manager, cx| {
                            manager.add_thread(&incoming.bot_id, "", None, cx)
                        })
                    });
                match created {
                    Ok(thread) => match service.set_chat_thread(
                        &incoming.bot_id,
                        incoming.chat_id,
                        &thread.id,
                    ) {
                        Ok(_) => {
                            self.send_telegram_text(
                                incoming.bot_id.clone(),
                                incoming.chat_id,
                                "Started a new conversation. Messages from this chat now go there."
                                    .into(),
                                cx,
                            );
                        }
                        Err(error) => {
                            self.send_telegram_text(
                                incoming.bot_id.clone(),
                                incoming.chat_id,
                                format!("Could not bind the new conversation: {error}"),
                                cx,
                            );
                        }
                    },
                    Err(error) => {
                        self.send_telegram_text(
                            incoming.bot_id.clone(),
                            incoming.chat_id,
                            format!("Could not start a new conversation: {error}"),
                            cx,
                        );
                    }
                }
            }
            "/stop" => {
                let busy = self
                    .bots
                    .as_ref()
                    .is_some_and(|manager| manager.read(cx).bot_busy(&bot.id, cx));
                if busy {
                    if let Some(manager) = self.bots.as_ref() {
                        manager.update(cx, |manager, cx| {
                            manager.stop_bot(&incoming.bot_id, cx);
                        });
                    }
                    self.send_telegram_text(
                        incoming.bot_id.clone(),
                        incoming.chat_id,
                        "Stopping the running turn.".into(),
                        cx,
                    );
                } else {
                    self.send_telegram_text(
                        incoming.bot_id.clone(),
                        incoming.chat_id,
                        "No turn is running.".into(),
                        cx,
                    );
                }
            }
            _ => {
                let envelope = telegram::compose_bot_message(&bot.label(), &incoming);
                let received_at = native_code_core::time::now_ms();
                let card = json!({
                    "id": format!("telegram-{}-{}", incoming.chat_id, incoming.update_id),
                    "type": "telegram",
                    "botId": incoming.bot_id,
                    "chatId": incoming.chat_id,
                    "updateId": incoming.update_id,
                    "displayName": incoming.display_name,
                    "username": incoming.username,
                    "preview": telegram::truncate_chars(&incoming.text, 600),
                    "receivedAt": received_at,
                    "threadId": incoming.thread_id,
                });
                let outcome = self
                    .bots
                    .clone()
                    .ok_or_else(|| "Bots are unavailable in this window.".to_string())
                    .and_then(|manager| {
                        manager.update(cx, |manager, cx| {
                            manager.deliver_telegram(&incoming, envelope, card, cx)
                        })
                    });
                if let Err(error) = outcome {
                    self.send_telegram_text(
                        incoming.bot_id.clone(),
                        incoming.chat_id,
                        format!("This Bot can't answer right now: {error}"),
                        cx,
                    );
                }
            }
        }
    }
}
