//! Long-polling runner for per-Bot Telegram connections.
//!
//! One lightweight thread polls `getUpdates` for each enabled connection,
//! persists offsets/dedupe, routes pairing and unauthorized chats in core,
//! and forwards authorized messages to the app as [`TelegramEvent`]s.
//! 401/409 stop the worker with a clear error; 429 honors `retry_after`;
//! network errors and 5xx back off exponentially.
use super::api::TelegramError;
use super::service::TelegramService;
use super::types::TelegramEvent;
use super::types::UpdateRoute;
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Runtime tuning. Production uses Telegram's long-poll timeout (25s); tests
/// shrink the timeout and backoff so failure paths finish in milliseconds.
#[derive(Clone, Debug)]
pub struct RunnerOptions {
    pub poll_timeout_secs: u64,
    pub backoff_base_ms: u64,
    pub backoff_max_ms: u64,
}

impl Default for RunnerOptions {
    fn default() -> Self {
        Self {
            poll_timeout_secs: 25,
            backoff_base_ms: 1_000,
            backoff_max_ms: 60_000,
        }
    }
}

/// A running connection worker. Dropping it signals the thread to stop; the
/// shell keeps no join handles (the window may close mid long-poll).
pub struct RunnerHandle {
    pub bot_id: String,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl RunnerHandle {
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.handle.take();
    }

    /// Signals stop and waits for the worker (used by tests and clean
    /// shutdown after the poll has returned).
    pub fn stop_and_join(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }

    pub fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }
}

impl Drop for RunnerHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn sleep_interruptible(stop: &AtomicBool, duration: Duration) {
    let deadline = Instant::now() + duration;
    while !stop.load(Ordering::SeqCst) {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        let remaining = deadline.saturating_duration_since(now);
        thread::sleep(remaining.min(Duration::from_millis(100)));
    }
}

/// Spawns one polling worker for `bot_id`.
pub fn spawn_runner(
    service: Arc<TelegramService>,
    bot_id: String,
    options: RunnerOptions,
    events: async_channel::Sender<TelegramEvent>,
) -> RunnerHandle {
    let stop = Arc::new(AtomicBool::new(false));
    let owner = stop.clone();
    let thread_bot = bot_id.clone();
    let handle = thread::Builder::new()
        .name(format!(
            "nc-telegram-{}",
            thread_bot.chars().take(12).collect::<String>()
        ))
        .spawn(move || run_loop(service, thread_bot, options, events, owner))
        .ok();
    RunnerHandle {
        bot_id,
        stop,
        handle,
    }
}

fn run_loop(
    service: Arc<TelegramService>,
    bot_id: String,
    options: RunnerOptions,
    events: async_channel::Sender<TelegramEvent>,
    stop: Arc<AtomicBool>,
) {
    let mut backoff_ms = options.backoff_base_ms.max(1);
    let max_backoff = options.backoff_max_ms.max(backoff_ms);
    let mut last_neutral_reply: Option<(i64, Instant)> = None;
    while !stop.load(Ordering::SeqCst) {
        let Some(connection) = service.connection(&bot_id).ok().flatten() else {
            break;
        };
        if !connection.enabled {
            break;
        }
        let token = match service.reveal_token(&bot_id) {
            Ok(Some(token)) => token,
            Ok(None) => break,
            Err(error) => {
                let _ = service.set_state(&bot_id, "error", Some(&error));
                sleep_interruptible(&stop, Duration::from_millis(backoff_ms));
                backoff_ms = (backoff_ms * 2).min(max_backoff);
                continue;
            }
        };
        let offset = connection.last_update_id.saturating_add(1);
        let result = service
            .api()
            .get_updates(&token, offset, options.poll_timeout_secs);
        if stop.load(Ordering::SeqCst) {
            break;
        }
        match result {
            Ok(updates) => {
                backoff_ms = options.backoff_base_ms.max(1);
                let _ = service.set_state(&bot_id, "listening", None);
                let _ = events.try_send(TelegramEvent::Status {
                    bot_id: bot_id.clone(),
                });
                for update in updates {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    let Some(update_id) = update.get("update_id").and_then(Value::as_i64) else {
                        continue;
                    };
                    if !service.record_update(&bot_id, update_id).unwrap_or(false) {
                        continue;
                    }
                    let now = crate::time::now_ms().min(i64::MAX as u64) as i64;
                    match service.route_update(&bot_id, &update, now) {
                        Ok(UpdateRoute::Ignore) => {}
                        Ok(UpdateRoute::Message(incoming)) => {
                            if events.try_send(TelegramEvent::Message(incoming)).is_err()
                                && events.is_closed()
                            {
                                // The app closed its receiver; stop polling.
                                return;
                            }
                        }
                        Ok(UpdateRoute::Reply { chat_id, text }) => {
                            // Unknown chats get one neutral reply every 30s at
                            // most, so a stranger cannot turn the bot into a
                            // relay. Pairing confirmations always go out.
                            let paired_reply = text.starts_with('✅');
                            let now_instant = Instant::now();
                            let throttled = !paired_reply
                                && last_neutral_reply.is_some_and(|(last_chat, at)| {
                                    last_chat == chat_id
                                        && now_instant.duration_since(at) < Duration::from_secs(30)
                                });
                            if !throttled {
                                let _ = service.send_message(&bot_id, chat_id, &text);
                                last_neutral_reply = Some((chat_id, now_instant));
                            }
                        }
                        Err(_) => {}
                    }
                }
            }
            Err(TelegramError::Unauthorized(description)) => {
                let error = TelegramError::Unauthorized(description);
                let _ = service.set_state(&bot_id, "error", Some(&error.message()));
                let _ = events.try_send(TelegramEvent::Status {
                    bot_id: bot_id.clone(),
                });
                break;
            }
            Err(TelegramError::Conflict(description)) => {
                let error = TelegramError::Conflict(description);
                let _ = service.set_state(&bot_id, "error", Some(&error.message()));
                let _ = events.try_send(TelegramEvent::Status {
                    bot_id: bot_id.clone(),
                });
                break;
            }
            Err(error @ TelegramError::RateLimited { .. }) => {
                let retry = error.retry_after().unwrap_or(1).clamp(1, 300);
                let _ = service.set_state(&bot_id, "error", Some(&error.message()));
                let _ = events.try_send(TelegramEvent::Status {
                    bot_id: bot_id.clone(),
                });
                sleep_interruptible(&stop, Duration::from_secs(retry));
                if !stop.load(Ordering::SeqCst) {
                    let _ = service.set_state(&bot_id, "connecting", None);
                }
            }
            Err(error) => {
                let _ = service.set_state(&bot_id, "error", Some(&error.message()));
                let _ = events.try_send(TelegramEvent::Status {
                    bot_id: bot_id.clone(),
                });
                sleep_interruptible(&stop, Duration::from_millis(backoff_ms));
                backoff_ms = (backoff_ms * 2).min(max_backoff);
            }
        }
    }
}
