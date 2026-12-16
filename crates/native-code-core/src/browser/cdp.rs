//! Thread-safe Chrome DevTools Protocol connection over a loopback WebSocket.
//!
//! A single reader thread resolves command replies and forwards events to the
//! browser pump. Commands may be issued from UI workers and model tools at the
//! same time; every call carries an optional flat `sessionId`.
use super::ws::{self, WsWriter};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::Duration,
};

pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Debug)]
pub struct CdpEvent {
    pub method: String,
    pub params: Value,
    pub session_id: Option<String>,
}

pub struct CdpConnection {
    writer: Arc<WsWriter>,
    next_id: AtomicU64,
    pending: Mutex<HashMap<u64, mpsc::SyncSender<Result<Value, String>>>>,
    alive: AtomicBool,
}

impl CdpConnection {
    pub fn connect(
        url: &str,
        timeout: Duration,
    ) -> Result<(Arc<Self>, mpsc::Receiver<CdpEvent>), String> {
        let (mut reader, writer) = ws::connect(url, timeout)?;
        let (events_tx, events_rx) = mpsc::channel();
        let connection = Arc::new(Self {
            writer: writer.clone(),
            next_id: AtomicU64::new(1),
            pending: Mutex::new(HashMap::new()),
            alive: AtomicBool::new(true),
        });
        let reader_connection = connection.clone();
        thread::Builder::new()
            .name("nc-cdp-reader".into())
            .spawn(move || {
                while let Ok(text) = reader.read_text(&writer) {
                    let value: Value = match serde_json::from_str(&text) {
                        Ok(value) => value,
                        Err(_) => continue,
                    };
                    let reply_id = value
                        .get("id")
                        .and_then(Value::as_u64)
                        .filter(|_| value.get("method").is_none());
                    if let Some(id) = reply_id {
                        let reply = if let Some(error) = value.get("error") {
                            let message = error["message"]
                                .as_str()
                                .unwrap_or("DevTools command failed");
                            let detail = error["data"].as_str().unwrap_or("");
                            Err(if detail.is_empty() {
                                message.to_owned()
                            } else {
                                format!("{message} ({detail})")
                            })
                        } else {
                            Ok(value.get("result").cloned().unwrap_or(Value::Null))
                        };
                        if let Ok(mut pending) = reader_connection.pending.lock() {
                            if let Some(tx) = pending.remove(&id) {
                                let _ = tx.send(reply);
                            }
                        }
                        continue;
                    }
                    let Some(method) = value.get("method").and_then(Value::as_str) else {
                        continue;
                    };
                    let event = CdpEvent {
                        method: method.to_owned(),
                        params: value.get("params").cloned().unwrap_or(Value::Null),
                        session_id: value
                            .get("sessionId")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                    };
                    if events_tx.send(event).is_err() {
                        break;
                    }
                }
                reader_connection.alive.store(false, Ordering::Release);
                if let Ok(mut pending) = reader_connection.pending.lock() {
                    for (_, tx) in pending.drain() {
                        let _ = tx.send(Err("Browser connection closed".into()));
                    }
                }
            })
            .map_err(|e| format!("Cannot start the browser reader: {e}"))?;
        Ok((connection, events_rx))
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }

    pub fn call(
        &self,
        method: &str,
        params: Value,
        session_id: Option<&str>,
    ) -> Result<Value, String> {
        self.call_timeout(method, params, session_id, DEFAULT_TIMEOUT)
    }

    pub fn call_timeout(
        &self,
        method: &str,
        params: Value,
        session_id: Option<&str>,
        timeout: Duration,
    ) -> Result<Value, String> {
        if !self.is_alive() {
            return Err("Browser connection closed".into());
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::sync_channel(1);
        self.pending
            .lock()
            .map_err(|_| "Browser connection state unavailable".to_owned())?
            .insert(id, tx);
        let mut message = json!({"id": id, "method": method, "params": params});
        if let Some(session_id) = session_id {
            message["sessionId"] = json!(session_id);
        }
        if let Err(error) = self.writer.send_text(&message.to_string()) {
            self.pending.lock().ok().map(|mut p| p.remove(&id));
            return Err(error);
        }
        match rx.recv_timeout(timeout) {
            Ok(reply) => reply,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                self.pending.lock().ok().map(|mut p| p.remove(&id));
                Err(format!(
                    "DevTools {method} timed out after {:.1}s",
                    timeout.as_secs_f32()
                ))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err("Browser connection closed while waiting for DevTools".into())
            }
        }
    }

    pub fn close(&self) {
        self.alive.store(false, Ordering::Release);
        self.writer.close();
    }
}

impl Drop for CdpConnection {
    fn drop(&mut self) {
        self.writer.shutdown();
    }
}
