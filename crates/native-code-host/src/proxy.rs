//! Tools whose data stays on the desktop: the app itself, questions and plans,
//! mail, connected apps, artifacts and everything behind a key of the user's. A turn's call waits here until the
//! desktop that started the turn collects it over its own paired connection
//! and answers. The host never holds the credentials behind those services.
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::{Condvar, Mutex, MutexGuard, mpsc},
    time::{Duration, Instant},
};

const OFFLINE_AFTER: Duration = Duration::from_secs(12);
const POLL_WAIT: Duration = Duration::from_secs(20);
const MAX_WAITING: usize = 256;
/// What one call, or everything handed over at once, may weigh. Below what a
/// request between the two may carry.
const MAX_BYTES: usize = 12 * 1024 * 1024;

struct Call {
    id: String,
    device: String,
    session: String,
    kind: &'static str,
    payload: Value,
    bytes: usize,
    /// Carries its own identity, so a restarted desktop may run it again.
    repeatable: bool,
    /// The desktop process that collected it.
    client: Option<String>,
    reply: mpsc::Sender<Result<Value, String>>,
}

#[derive(Default)]
struct State {
    calls: Vec<Call>,
    seen: HashMap<String, Instant>,
}

#[derive(Default)]
pub struct Hub {
    state: Mutex<State>,
    arrived: Condvar,
}

pub struct Request<'a> {
    pub device: &'a str,
    pub session: &'a str,
    pub kind: &'static str,
    pub payload: Value,
    pub repeatable: bool,
    pub wait: Duration,
}

impl Hub {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub fn online(&self, device: &str) -> bool {
        self.lock()
            .seen
            .get(device)
            .is_some_and(|at| at.elapsed() < POLL_WAIT + OFFLINE_AFTER)
    }

    pub fn request(&self, request: Request) -> Result<Value, String> {
        let bytes = request.payload.to_string().len();
        if bytes > MAX_BYTES {
            return Err("This is too large to send to the desktop".into());
        }
        let id = uuid::Uuid::new_v4().to_string();
        let (reply, answer) = mpsc::channel();
        {
            let mut state = self.lock();
            if state.calls.len() >= MAX_WAITING {
                return Err("Too many calls are waiting for the desktop".into());
            }
            state.calls.push(Call {
                id: id.clone(),
                device: request.device.into(),
                session: request.session.into(),
                kind: request.kind,
                payload: request.payload,
                bytes,
                repeatable: request.repeatable,
                client: None,
                reply,
            });
        }
        self.arrived.notify_all();
        let started = Instant::now();
        loop {
            match answer.recv_timeout(Duration::from_millis(500)) {
                Ok(result) => return result,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("The turn ended before the desktop answered".into());
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            let waited = started.elapsed();
            let mut state = self.lock();
            let collected = state
                .calls
                .iter()
                .any(|call| call.id == id && call.client.is_some());
            let away = state
                .seen
                .get(request.device)
                .is_none_or(|at| at.elapsed() > OFFLINE_AFTER);
            if waited >= request.wait || (!collected && away && waited >= OFFLINE_AFTER) {
                state.calls.retain(|call| call.id != id);
                return Err(if collected {
                    "The desktop did not answer in time. Check whether it took effect before trying again.".into()
                } else {
                    "Native Code on the desktop is not connected to this machine right now, so this tool is unavailable. Continue without it, or try again later.".into()
                });
            }
        }
    }

    /// Waits for work for one desktop process. `active` names the calls it is
    /// still running, so a reply lost on the way is handed out again.
    pub fn poll(&self, device: &str, client: &str, active: &HashSet<String>) -> Vec<Value> {
        let deadline = Instant::now() + POLL_WAIT;
        let mut state = self.lock();
        state.calls.retain_mut(|call| {
            let Some(held) = call.client.as_deref().filter(|_| call.device == device) else {
                return true;
            };
            if held == client {
                if !active.contains(&call.id) {
                    call.client = None;
                }
            } else if call.repeatable {
                call.client = None;
            } else {
                let _ = call.reply.send(Err("Native Code restarted on the desktop while handling this. Check whether it took effect before trying again.".into()));
                return false;
            }
            true
        });
        loop {
            state.seen.insert(device.into(), Instant::now());
            let mut room = MAX_BYTES;
            let work: Vec<Value> = state
                .calls
                .iter_mut()
                .filter(|call| call.device == device && call.client.is_none())
                .take(16)
                .take_while(|call| {
                    let fits = call.bytes <= room;
                    room = room.saturating_sub(call.bytes);
                    fits
                })
                .map(|call| {
                    call.client = Some(client.into());
                    json!({"id":call.id,"sessionId":call.session,"kind":call.kind,"payload":call.payload})
                })
                .collect();
            let left = deadline.saturating_duration_since(Instant::now());
            if !work.is_empty() || left.is_zero() {
                return work;
            }
            // Refresh the presence mark while the desktop holds the line.
            let (next, _) = self
                .arrived
                .wait_timeout(state, left.min(Duration::from_secs(5)))
                .unwrap_or_else(|error| error.into_inner());
            state = next;
        }
    }

    pub fn reply(&self, device: &str, id: &str, result: Result<Value, String>) -> bool {
        let mut state = self.lock();
        let Some(at) = state
            .calls
            .iter()
            .position(|call| call.id == id && call.device == device)
        else {
            return false;
        };
        let call = state.calls.swap_remove(at);
        call.reply.send(result).is_ok()
    }

    /// Nothing waits for a turn that is over, or a device that was revoked.
    pub fn end(&self, matches: impl Fn(&str, &str) -> bool) {
        self.lock()
            .calls
            .retain(|call| !matches(&call.session, &call.device));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn call(hub: &Arc<Hub>, repeatable: bool) -> mpsc::Receiver<Result<Value, String>> {
        let hub = hub.clone();
        let (done, result) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = done.send(hub.request(Request {
                device: "mac",
                session: "s",
                kind: "app",
                payload: json!({"action":"todos.list"}),
                repeatable,
                wait: Duration::from_secs(20),
            }));
        });
        result
    }

    #[test]
    fn only_the_starting_desktop_collects_a_call_and_lost_replies_are_repeated() {
        let hub = Arc::new(Hub::default());
        let answer = call(&hub, true);
        let first = hub.poll("mac", "p1", &HashSet::new());
        let id = first[0]["id"].as_str().unwrap().to_owned();
        assert!(!hub.reply("other", &id, Ok(json!(1))));
        // The response never arrived: the same process gets the call again.
        assert_eq!(hub.poll("mac", "p1", &HashSet::new())[0]["id"], id.as_str());
        assert!(hub.reply("mac", &id, Ok(json!({"done":true}))));
        assert_eq!(answer.recv().unwrap().unwrap()["done"], true);
        assert!(!hub.reply("mac", &id, Ok(json!(1))));
    }

    #[test]
    fn large_calls_are_handed_over_a_few_at_a_time() {
        let hub = Arc::new(Hub::default());
        let send = |size: usize| {
            let hub = hub.clone();
            std::thread::spawn(move || {
                hub.request(Request {
                    device: "mac",
                    session: "s",
                    kind: "sandbox",
                    payload: json!("x".repeat(size)),
                    repeatable: false,
                    wait: Duration::from_secs(20),
                })
            })
        };
        assert!(send(MAX_BYTES).join().unwrap().is_err());
        let calls = [send(MAX_BYTES - 100), send(MAX_BYTES - 100)];
        while hub.lock().calls.len() < 2 {
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut held = HashSet::new();
        for _ in 0..2 {
            let work = hub.poll("mac", "p1", &held);
            assert_eq!(work.len(), 1);
            held.insert(work[0]["id"].as_str().unwrap().to_owned());
        }
        for id in &held {
            assert!(hub.reply("mac", id, Ok(json!(1))));
        }
        for call in calls {
            assert_eq!(call.join().unwrap().unwrap(), 1);
        }
    }

    #[test]
    fn a_restarted_desktop_never_repeats_a_call_that_may_have_run() {
        let hub = Arc::new(Hub::default());
        let answer = call(&hub, false);
        assert_eq!(hub.poll("mac", "p1", &HashSet::new()).len(), 1);
        let restarted = hub.clone();
        std::thread::spawn(move || restarted.poll("mac", "p2", &HashSet::new()));
        let error = answer.recv().unwrap().unwrap_err();
        assert!(error.contains("took effect"), "{error}");
    }
}
