//! WebSocket relay: one host socket and one desktop-client socket per machine.
//!
//! The relay forwards text and binary frames between the pair without parsing
//! their contents; all confidentiality and authentication belong to
//! `native-code-cloud-protocol`. Control pings are generated here only to keep
//! NAT/proxy state alive and to detect dead TCP peers.
use crate::api::AppState;
use crate::limits::SocketQuota;
use axum::body::Bytes;
use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket};
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use native_code_cloud_protocol::MAX_FRAME_BYTES;
use native_code_cloud_protocol::{CLIENT_CLOSE_MACHINE_OFFLINE, CLIENT_CLOSE_REPLACED};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::mpsc;
use uuid::Uuid;

/// Close code when a host socket is replaced by a newer host connection.
pub const CLOSE_HOST_REPLACED: u16 = 4002;
/// Close code when a machine is deleted by its owner.
pub const CLOSE_MACHINE_DELETED: u16 = 4003;
/// Close code when the server is shutting down.
pub const CLOSE_GOING_AWAY: u16 = 1001;
/// Close code when a peer's outbound queue overflows (slow reader).
pub const CLOSE_OVERLOADED: u16 = 1013;
/// Close code when a peer exceeds the forwarded-frame quota (policy violation).
pub const CLOSE_POLICY_VIOLATION: u16 = 1008;

/// Most simultaneous relay sockets (hosts + clients) allowed per account.
pub const MAX_CONNECTIONS_PER_USER: usize = 64;
/// Most simultaneous relay sockets across the whole relay process.
pub const MAX_CONNECTIONS_TOTAL: usize = 4096;
/// Bounded per-connection outbound queue (frames). Combined with the 20 MiB
/// message limit this bounds buffered memory; an overflow closes the pairing.
pub const OUTBOUND_QUEUE: usize = 4;
/// Interval between relay-level WebSocket pings.
pub const PING_INTERVAL: Duration = Duration::from_secs(25);

enum Outbound {
    /// A text or binary frame to forward unchanged.
    Frame(Message),
    /// Ask the connection task to send a close frame and end.
    Close { code: u16, reason: &'static str },
}

struct Sender {
    id: u64,
    tx: mpsc::Sender<Outbound>,
}

struct MachineSlot {
    owner_sub: String,
    host: Option<Sender>,
    client: Option<Sender>,
    next_id: u64,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Live relay sockets indexed by machine id.
#[derive(Clone, Default)]
pub struct Hubs {
    inner: Arc<Mutex<HashMap<Uuid, Arc<Mutex<MachineSlot>>>>>,
}

/// Why forwarding a frame failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForwardError {
    /// The peer's bounded outbound queue is full; the slow pairing is closed.
    Overflow,
    /// The sending socket is no longer the registered one for its role.
    Gone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AttachClientError {
    Offline,
}

impl Hubs {
    pub fn new() -> Self {
        Self::default()
    }

    fn slot(&self, machine: Uuid, owner_sub: &str) -> Arc<Mutex<MachineSlot>> {
        let mut map = lock(&self.inner);
        map.entry(machine)
            .or_insert_with(|| {
                Arc::new(Mutex::new(MachineSlot {
                    owner_sub: owner_sub.to_owned(),
                    host: None,
                    client: None,
                    next_id: 1,
                }))
            })
            .clone()
    }

    fn existing(&self, machine: Uuid) -> Option<Arc<Mutex<MachineSlot>>> {
        lock(&self.inner).get(&machine).cloned()
    }

    /// Whether a host socket is currently attached to the machine.
    pub fn is_online(&self, machine: Uuid) -> bool {
        self.existing(machine)
            .is_some_and(|slot| lock(&slot).host.is_some())
    }

    /// Returns `(connections for owner_sub, total connections)`.
    pub fn connection_count(&self, owner_sub: &str) -> (usize, usize) {
        let slots: Vec<_> = {
            let map = lock(&self.inner);
            map.values().cloned().collect()
        };
        let mut mine = 0;
        let mut total = 0;
        for slot in slots {
            let slot = lock(&slot);
            let active = usize::from(slot.host.is_some()) + usize::from(slot.client.is_some());
            total += active;
            if slot.owner_sub == owner_sub {
                mine += active;
            }
        }
        (mine, total)
    }

    /// Registers a host socket, replacing any previous host (and its client).
    fn attach_host(&self, machine: Uuid, owner_sub: &str, tx: mpsc::Sender<Outbound>) -> u64 {
        let slot = self.slot(machine, owner_sub);
        let mut slot = lock(&slot);
        let id = slot.next_id;
        slot.next_id += 1;
        let old_host = slot.host.replace(Sender { id, tx });
        let old_client = slot.client.take();
        if let Some(old) = old_host {
            send_close(old, CLOSE_HOST_REPLACED, "host replaced");
        }
        if let Some(old) = old_client {
            send_close(old, CLOSE_HOST_REPLACED, "host replaced");
        }
        id
    }

    /// Detaches a host socket if it is still the registered one, and closes any
    /// paired client with code 4004 (`machine offline`).
    fn detach_host(&self, machine: Uuid, conn_id: u64) {
        let Some(slot) = self.existing(machine) else {
            return;
        };
        let client = {
            let mut slot = lock(&slot);
            if slot.host.as_ref().map(|sender| sender.id) != Some(conn_id) {
                return;
            }
            slot.host = None;
            slot.client.take()
        };
        if let Some(client) = client {
            send_close(client, CLIENT_CLOSE_MACHINE_OFFLINE, "machine offline");
        }
    }

    /// Registers a desktop client, replacing the previous one with code 4001.
    fn attach_client(
        &self,
        machine: Uuid,
        owner_sub: &str,
        tx: mpsc::Sender<Outbound>,
    ) -> Result<u64, AttachClientError> {
        let slot = self.slot(machine, owner_sub);
        let mut slot = lock(&slot);
        if slot.host.is_none() {
            return Err(AttachClientError::Offline);
        }
        let id = slot.next_id;
        slot.next_id += 1;
        let old = slot.client.replace(Sender { id, tx });
        if let Some(old) = old {
            send_close(old, CLIENT_CLOSE_REPLACED, "replaced by a newer client");
        }
        Ok(id)
    }

    /// Detaches a client socket if it is still the registered one. The host
    /// socket stays open and waits for the next client.
    fn detach_client(&self, machine: Uuid, conn_id: u64) {
        let Some(slot) = self.existing(machine) else {
            return;
        };
        let mut slot = lock(&slot);
        if slot.client.as_ref().map(|sender| sender.id) == Some(conn_id) {
            slot.client = None;
        }
    }

    fn forward_from_host(
        &self,
        machine: Uuid,
        conn_id: u64,
        message: Message,
    ) -> Result<(), ForwardError> {
        let Some(slot) = self.existing(machine) else {
            return Err(ForwardError::Gone);
        };
        let slot = lock(&slot);
        if slot.host.as_ref().map(|sender| sender.id) != Some(conn_id) {
            return Err(ForwardError::Gone);
        }
        let Some(client) = slot.client.as_ref() else {
            // No desktop paired yet: the host has nothing to forward to.
            return Ok(());
        };
        client
            .tx
            .try_send(Outbound::Frame(message))
            .map_err(|_| ForwardError::Overflow)
    }

    fn forward_from_client(
        &self,
        machine: Uuid,
        conn_id: u64,
        message: Message,
    ) -> Result<(), ForwardError> {
        let Some(slot) = self.existing(machine) else {
            return Err(ForwardError::Gone);
        };
        let slot = lock(&slot);
        if slot.client.as_ref().map(|sender| sender.id) != Some(conn_id) {
            return Err(ForwardError::Gone);
        }
        let Some(host) = slot.host.as_ref() else {
            return Err(ForwardError::Gone);
        };
        host.tx
            .try_send(Outbound::Frame(message))
            .map_err(|_| ForwardError::Overflow)
    }

    /// Removes a machine's sockets (deletion) and asks both sides to close.
    pub fn close_machine(&self, machine: Uuid, code: u16, reason: &'static str) {
        let removed = { lock(&self.inner).remove(&machine) };
        let Some(slot) = removed else {
            return;
        };
        let (host, client) = {
            let mut slot = lock(&slot);
            (slot.host.take(), slot.client.take())
        };
        if let Some(host) = host {
            send_close(host, code, reason);
        }
        if let Some(client) = client {
            send_close(client, code, reason);
        }
    }

    /// Closes every socket (graceful shutdown).
    pub fn close_all(&self, code: u16, reason: &'static str) {
        let slots: Vec<_> = {
            let mut map = lock(&self.inner);
            map.drain().map(|(_, slot)| slot).collect()
        };
        for slot in slots {
            let (host, client) = {
                let mut slot = lock(&slot);
                (slot.host.take(), slot.client.take())
            };
            if let Some(host) = host {
                send_close(host, code, reason);
            }
            if let Some(client) = client {
                send_close(client, code, reason);
            }
        }
    }
}

fn send_close(conn: Sender, code: u16, reason: &'static str) {
    // If the bounded queue is full the Sender is dropped right after this,
    // closing the channel, and the connection task ends on its next `recv`.
    let _ = conn.tx.try_send(Outbound::Close { code, reason });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Host,
    Client,
}

fn forward(
    hubs: &Hubs,
    role: Role,
    machine: Uuid,
    conn_id: u64,
    message: Message,
) -> Result<(), ForwardError> {
    match role {
        Role::Host => hubs.forward_from_host(machine, conn_id, message),
        Role::Client => hubs.forward_from_client(machine, conn_id, message),
    }
}

fn close_for(role: Role, error: ForwardError) -> Option<(u16, &'static str)> {
    match (role, error) {
        (_, ForwardError::Overflow) => Some((CLOSE_OVERLOADED, "overloaded")),
        (Role::Client, ForwardError::Gone) => {
            Some((CLIENT_CLOSE_MACHINE_OFFLINE, "machine offline"))
        }
        (Role::Host, ForwardError::Gone) => None,
    }
}

/// Serves the host (`machine`) socket for one connection.
pub async fn serve_machine(state: AppState, machine: Uuid, owner_sub: String, socket: WebSocket) {
    let (tx, rx) = mpsc::channel(OUTBOUND_QUEUE);
    let conn_id = state.hubs.attach_host(machine, &owner_sub, tx);
    let _ = state.store.touch_machine(machine, Utc::now()).await;
    pump(&state, machine, conn_id, Role::Host, owner_sub, socket, rx).await;
    state.hubs.detach_host(machine, conn_id);
    let _ = state.store.touch_machine(machine, Utc::now()).await;
}

/// Serves a desktop (`client`) socket for one connection.
pub async fn serve_client(state: AppState, machine: Uuid, owner_sub: String, socket: WebSocket) {
    let (tx, rx) = mpsc::channel(OUTBOUND_QUEUE);
    let conn_id = match state.hubs.attach_client(machine, &owner_sub, tx) {
        Ok(conn_id) => conn_id,
        Err(AttachClientError::Offline) => {
            let mut socket = socket;
            let _ = socket
                .send(Message::Close(Some(CloseFrame {
                    code: CLIENT_CLOSE_MACHINE_OFFLINE,
                    reason: Utf8Bytes::from_static("machine offline"),
                })))
                .await;
            return;
        }
    };
    pump(
        &state,
        machine,
        conn_id,
        Role::Client,
        owner_sub,
        socket,
        rx,
    )
    .await;
    state.hubs.detach_client(machine, conn_id);
}

async fn pump(
    state: &AppState,
    machine: Uuid,
    conn_id: u64,
    role: Role,
    owner_sub: String,
    socket: WebSocket,
    mut rx: mpsc::Receiver<Outbound>,
) {
    let limits = state.limits.limits();
    let mut socket_quota = SocketQuota::new(limits.frames_per_socket, limits.window);
    let (mut sink, mut stream) = socket.split();
    let mut ping = tokio::time::interval(PING_INTERVAL);
    ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    ping.tick().await; // The first tick completes immediately.

    let mut closing: Option<(u16, &'static str)> = None;
    loop {
        tokio::select! {
            incoming = stream.next() => {
                let Some(result) = incoming else { break; };
                let Ok(message) = result else { break; };
                match message {
                    Message::Text(text) => {
                        if text.len() > MAX_FRAME_BYTES {
                            closing = Some((1009, "frame too large"));
                            break;
                        }
                        if !state.limits.allow_frame(&owner_sub, &mut socket_quota) {
                            closing = Some((CLOSE_POLICY_VIOLATION, "frame rate limit exceeded"));
                            break;
                        }
                        if let Err(error) = forward(&state.hubs, role, machine, conn_id, Message::Text(text)) {
                            closing = close_for(role, error);
                            break;
                        }
                    }
                    Message::Binary(bytes) => {
                        if bytes.len() > MAX_FRAME_BYTES {
                            closing = Some((1009, "frame too large"));
                            break;
                        }
                        if !state.limits.allow_frame(&owner_sub, &mut socket_quota) {
                            closing = Some((CLOSE_POLICY_VIOLATION, "frame rate limit exceeded"));
                            break;
                        }
                        if let Err(error) = forward(&state.hubs, role, machine, conn_id, Message::Binary(bytes)) {
                            closing = close_for(role, error);
                            break;
                        }
                    }
                    // axum answers Ping frames automatically; Pong frames carry
                    // no relay-level state.
                    Message::Ping(_) | Message::Pong(_) => {}
                    Message::Close(_) => break,
                }
            }
            outbound = rx.recv() => {
                match outbound {
                    Some(Outbound::Frame(frame)) => {
                        if sink.send(frame).await.is_err() {
                            break;
                        }
                    }
                    Some(Outbound::Close { code, reason }) => {
                        closing = Some((code, reason));
                        break;
                    }
                    None => break,
                }
            }
            _ = ping.tick() => {
                if sink.send(Message::Ping(Bytes::new())).await.is_err() {
                    break;
                }
                let store = state.store.clone();
                tokio::spawn(async move {
                    let _ = store.touch_machine(machine, Utc::now()).await;
                });
            }
        }
    }

    if let Some((code, reason)) = closing {
        let _ = sink
            .send(Message::Close(Some(CloseFrame {
                code,
                reason: Utf8Bytes::from_static(reason),
            })))
            .await;
        let _ = sink.flush().await;
    }
}
