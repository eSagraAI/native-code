//! One Bot at a time on the shared screen. A fair queue: the turn that asked
//! first drives next, a turn that stops using the screen loses it to whoever
//! waits, and a long session yields between calls.
use std::{
    collections::VecDeque,
    sync::{Condvar, Mutex, MutexGuard},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug)]
pub struct LeaseRules {
    /// A holder this quiet gives way to someone waiting.
    pub idle: Duration,
    /// A holder this old gives way at its next call when someone waits.
    pub turn: Duration,
    /// A waiter that stopped asking loses its place.
    pub forget: Duration,
}

impl Default for LeaseRules {
    fn default() -> Self {
        Self {
            idle: Duration::from_secs(45),
            turn: Duration::from_secs(300),
            forget: Duration::from_secs(30),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Busy {
    pub holder: String,
    /// 1 is next.
    pub position: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Granted {
    /// The Bot that used the screen before, when it is a different one and its
    /// apps still have to be closed.
    pub previous: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QueueView {
    pub holder: Option<String>,
    pub waiting: Vec<String>,
}

struct Holder {
    session: i64,
    label: String,
    since: Instant,
    used: Instant,
    in_flight: usize,
}

struct Waiter {
    session: i64,
    label: String,
    seen: Instant,
    /// Blocked inside `acquire` right now.
    blocked: usize,
}

#[derive(Default)]
struct State {
    holder: Option<Holder>,
    waiting: VecDeque<Waiter>,
    last_bot: Option<String>,
}

#[derive(Default)]
pub struct ScreenQueue {
    state: Mutex<State>,
    changed: Condvar,
    rules: LeaseRules,
}

impl ScreenQueue {
    #[cfg(test)]
    pub fn new(rules: LeaseRules) -> Self {
        Self {
            rules,
            ..Default::default()
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Takes the screen for one call, waiting up to `wait`. The caller must
    /// pair a grant with [`Self::finish`]. A refusal keeps the place in line, so
    /// asking again soon continues the wait instead of starting over.
    pub fn acquire(
        &self,
        session: i64,
        bot: &str,
        label: &str,
        wait: Duration,
    ) -> Result<Granted, Busy> {
        let deadline = Instant::now() + wait;
        let mut state = self.lock();
        let mut blocked = false;
        loop {
            let now = Instant::now();
            let forget = self.rules.forget;
            state
                .waiting
                .retain(|waiter| waiter.blocked > 0 || now.duration_since(waiter.seen) < forget);
            let others = state.waiting.iter().any(|w| w.session != session);
            if let Some(holder) = &mut state.holder {
                if holder.session == session {
                    let overdue =
                        others && holder.in_flight == 0 && now - holder.since > self.rules.turn;
                    if !overdue {
                        holder.used = now;
                        holder.in_flight += 1;
                        return Ok(Granted { previous: None });
                    }
                    state.holder = None;
                } else if holder.in_flight == 0 && now - holder.used > self.rules.idle {
                    state.holder = None;
                }
            }
            let place = match state.waiting.iter().position(|w| w.session == session) {
                Some(place) => place,
                None => {
                    state.waiting.push_back(Waiter {
                        session,
                        label: label.to_owned(),
                        seen: now,
                        blocked: 0,
                    });
                    state.waiting.len() - 1
                }
            };
            state.waiting[place].seen = now;
            if !blocked {
                state.waiting[place].blocked += 1;
                blocked = true;
            }
            if state.holder.is_none() && place == 0 {
                state.waiting.pop_front();
                let previous = state.last_bot.replace(bot.to_owned()).filter(|b| b != bot);
                state.holder = Some(Holder {
                    session,
                    label: label.to_owned(),
                    since: now,
                    used: now,
                    in_flight: 1,
                });
                return Ok(Granted { previous });
            }
            if state.holder.is_none() {
                // Someone ahead was just let in; make sure it notices.
                self.changed.notify_all();
            }
            if now >= deadline {
                state.waiting[place].blocked -= 1;
                return Err(Busy {
                    holder: state
                        .holder
                        .as_ref()
                        .map(|holder| holder.label.clone())
                        .or_else(|| state.waiting.front().map(|w| w.label.clone()))
                        .unwrap_or_default(),
                    position: place + 1,
                });
            }
            // Idle and turn limits expire without a notification.
            let nap = (deadline - now).min(Duration::from_millis(500));
            state = self
                .changed
                .wait_timeout(state, nap)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    /// One call ended; the session keeps the screen.
    pub fn finish(&self, session: i64) {
        let mut state = self.lock();
        if let Some(holder) = state.holder.as_mut().filter(|h| h.session == session) {
            holder.in_flight = holder.in_flight.saturating_sub(1);
            holder.used = Instant::now();
        }
        drop(state);
        self.changed.notify_all();
    }

    /// The session is done with the screen: its turn ended or it said so.
    pub fn release(&self, session: i64) -> bool {
        let mut state = self.lock();
        state
            .waiting
            .retain(|w| w.session != session || w.blocked > 0);
        let held = state.holder.as_ref().is_some_and(|h| h.session == session);
        if held {
            state.holder = None;
        }
        drop(state);
        self.changed.notify_all();
        held
    }

    pub fn view(&self) -> QueueView {
        let state = self.lock();
        QueueView {
            holder: state.holder.as_ref().map(|h| h.label.clone()),
            waiting: state.waiting.iter().map(|w| w.label.clone()).collect(),
        }
    }

    /// Labels of everyone else holding or waiting for the screen besides
    /// `session`. Used to refuse stopping/restarting a desktop in use.
    pub fn others(&self, session: i64) -> Vec<String> {
        let state = self.lock();
        let mut others = Vec::new();
        if let Some(holder) = &state.holder {
            if holder.session != session {
                others.push(holder.label.clone());
            }
        }
        for waiter in &state.waiting {
            if waiter.session != session && !others.contains(&waiter.label) {
                others.push(waiter.label.clone());
            }
        }
        others
    }

    /// 1-based place in line when `session` is waiting, None when not queued.
    pub fn position(&self, session: i64) -> Option<usize> {
        let state = self.lock();
        state
            .waiting
            .iter()
            .position(|waiter| waiter.session == session)
            .map(|place| place + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::Arc, thread};

    const NOW: Duration = Duration::ZERO;

    fn rules(idle: u64, turn: u64) -> LeaseRules {
        LeaseRules {
            idle: Duration::from_millis(idle),
            turn: Duration::from_millis(turn),
            forget: Duration::from_secs(30),
        }
    }

    #[test]
    fn one_turn_drives_and_the_rest_wait_in_order() {
        let queue = ScreenQueue::default();
        assert_eq!(
            queue.acquire(1, "a", "Ada", NOW),
            Ok(Granted { previous: None })
        );
        queue.finish(1);
        // Between calls the screen is still Ada's.
        let busy = queue.acquire(2, "b", "Bo", NOW).unwrap_err();
        assert_eq!((busy.holder.as_str(), busy.position), ("Ada", 1));
        assert_eq!(queue.acquire(3, "c", "Cy", NOW).unwrap_err().position, 2);
        // Asking again keeps the place.
        assert_eq!(queue.acquire(2, "b", "Bo", NOW).unwrap_err().position, 1);
        assert!(queue.acquire(1, "a", "Ada", NOW).is_ok());
        queue.finish(1);
        assert!(queue.release(1));
        // Cy may not jump ahead of Bo.
        assert_eq!(queue.acquire(3, "c", "Cy", NOW).unwrap_err().position, 2);
        assert_eq!(
            queue
                .acquire(2, "b", "Bo", NOW)
                .unwrap()
                .previous
                .as_deref(),
            Some("a")
        );
        assert_eq!(queue.view().waiting, ["Cy"]);
    }

    #[test]
    fn two_threads_of_one_bot_queue_without_a_handoff() {
        let queue = ScreenQueue::default();
        queue.acquire(1, "a", "Ada", NOW).unwrap();
        assert!(queue.acquire(2, "a", "Ada", NOW).is_err());
        queue.release(1);
        assert_eq!(queue.acquire(2, "a", "Ada", NOW).unwrap().previous, None);
    }

    #[test]
    fn a_quiet_holder_yields_but_never_during_a_call() {
        let queue = ScreenQueue::new(rules(30, 60_000));
        queue.acquire(1, "a", "Ada", NOW).unwrap();
        thread::sleep(Duration::from_millis(60));
        assert!(queue.acquire(2, "b", "Bo", NOW).is_err(), "call in flight");
        queue.finish(1);
        thread::sleep(Duration::from_millis(60));
        assert!(queue.acquire(2, "b", "Bo", NOW).is_ok());
    }

    #[test]
    fn a_long_session_yields_between_calls_only_when_someone_waits() {
        let queue = ScreenQueue::new(rules(60_000, 20));
        queue.acquire(1, "a", "Ada", NOW).unwrap();
        queue.finish(1);
        thread::sleep(Duration::from_millis(40));
        assert!(queue.acquire(1, "a", "Ada", NOW).is_ok(), "nobody waits");
        queue.finish(1);
        assert!(queue.acquire(2, "b", "Bo", NOW).is_err());
        let busy = queue.acquire(1, "a", "Ada", NOW).unwrap_err();
        assert_eq!((busy.holder.as_str(), busy.position), ("Bo", 2));
        assert!(queue.acquire(2, "b", "Bo", NOW).is_ok());
    }

    #[test]
    fn a_blocked_waiter_wakes_up_and_calls_never_overlap() {
        let queue = Arc::new(ScreenQueue::default());
        let driving = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let threads: Vec<_> = (0..6)
            .map(|n| {
                let (queue, driving) = (queue.clone(), driving.clone());
                thread::spawn(move || {
                    let bot = format!("bot{n}");
                    queue
                        .acquire(n, &bot, &bot, Duration::from_secs(20))
                        .unwrap();
                    use std::sync::atomic::Ordering::SeqCst;
                    assert_eq!(driving.fetch_add(1, SeqCst), 0, "two Bots at once");
                    thread::sleep(Duration::from_millis(5));
                    driving.fetch_sub(1, SeqCst);
                    queue.finish(n);
                    queue.release(n);
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        assert_eq!(queue.view(), QueueView::default());
    }
}
