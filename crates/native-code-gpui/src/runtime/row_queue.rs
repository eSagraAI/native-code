//! Serialized off-thread writes to one session's transcript rows.
//!
//! Callers apply the change in memory first and hand the store write to the
//! session's queue. Jobs run in order on the background executor; a failed job
//! stays at the head of the queue and is retried, and every attempt is
//! reported to the owner so the failure can be shown and the change kept for
//! the next retry.
use super::{Database, locked};
use gpui::Context;
use native_code_core::store::Store;
use native_code_core::transcript::Row;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Job = Arc<dyn Fn(&mut Store) -> Result<(), String> + Send + Sync + 'static>;

/// Automatic retries before the queue stops until the next enqueue.
const MAX_ATTEMPTS: u32 = 3;
const RETRY_DELAY: Duration = Duration::from_secs(1);

struct QueueState {
    pending: VecDeque<Job>,
    running: bool,
    attempts: u32,
    error: Option<String>,
    completed: u64,
}

/// Serialized writes for one session. Clones share the same queue.
#[derive(Clone)]
pub(crate) struct RowWriteQueue {
    store: Database,
    state: Arc<Mutex<QueueState>>,
}

impl RowWriteQueue {
    pub(crate) fn new(store: Database) -> Self {
        Self {
            store,
            state: Arc::new(Mutex::new(QueueState {
                pending: VecDeque::new(),
                running: false,
                attempts: 0,
                error: None,
                completed: 0,
            })),
        }
    }

    pub(crate) fn enqueue(
        &self,
        job: impl Fn(&mut Store) -> Result<(), String> + Send + Sync + 'static,
    ) {
        if let Ok(mut state) = self.state.lock() {
            state.pending.push_back(Arc::new(job));
            // The retry counter belongs to the head job; drive() resets it when
            // it restarts a stopped queue, never an enqueue during a retry wait.
        }
    }

    /// Queue `store.write_rows(session, start, rows)` after the caller already
    /// applied the rows in memory.
    pub(crate) fn write_rows(&self, session: i64, start: usize, rows: Vec<Row>) {
        self.enqueue(move |store| store.write_rows(session, start, &rows));
    }

    /// Drains queued jobs in order on the background executor. `on_settled`
    /// runs on the interface thread after each attempt; `will_retry` is true
    /// when a failed job stays at the head for another automatic attempt.
    pub(crate) fn drive<T: 'static>(
        &self,
        cx: &mut Context<T>,
        mut on_settled: impl FnMut(&mut T, Result<(), &str>, bool, &mut Context<T>) + 'static,
    ) {
        {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            if state.running || state.pending.is_empty() {
                return;
            }
            state.running = true;
            state.attempts = 0;
        }
        let queue = self.clone();
        cx.spawn(async move |this, cx| {
            loop {
                let job = {
                    let Ok(state) = queue.state.lock() else {
                        return;
                    };
                    state.pending.front().cloned()
                };
                let Some(job) = job else {
                    if let Ok(mut state) = queue.state.lock() {
                        state.running = false;
                    }
                    return;
                };
                let store = queue.store.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        let mut db = locked(&store)?;
                        job(&mut db)
                    })
                    .await;
                match result {
                    Ok(()) => {
                        if let Ok(mut state) = queue.state.lock() {
                            state.pending.pop_front();
                            state.attempts = 0;
                            state.error = None;
                            state.completed = state.completed.wrapping_add(1);
                        }
                        let _ = this.update(cx, |this, cx| on_settled(this, Ok(()), false, cx));
                    }
                    Err(error) => {
                        let will_retry = {
                            let Ok(mut state) = queue.state.lock() else {
                                return;
                            };
                            state.attempts += 1;
                            state.error = Some(error.clone());
                            state.attempts < MAX_ATTEMPTS
                        };
                        let _ = this.update(cx, |this, cx| {
                            on_settled(this, Err(error.as_str()), will_retry, cx)
                        });
                        if !will_retry {
                            if let Ok(mut state) = queue.state.lock() {
                                state.running = false;
                            }
                            return;
                        }
                        cx.background_executor().timer(RETRY_DELAY).await;
                    }
                }
            }
        })
        .detach();
    }
}

/// One [`RowWriteQueue`] per session on a shared store.
pub(crate) struct RowWriters {
    store: Database,
    queues: HashMap<i64, RowWriteQueue>,
}

impl RowWriters {
    pub(crate) fn new(store: Database) -> Self {
        Self {
            store,
            queues: HashMap::new(),
        }
    }

    pub(crate) fn queue(&mut self, session: i64) -> RowWriteQueue {
        self.queues
            .entry(session)
            .or_insert_with(|| RowWriteQueue::new(self.store.clone()))
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext, Context, IntoElement, Render, TestAppContext, Window, div};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Owner {
        events: Vec<String>,
    }
    impl Render for Owner {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    #[gpui::test]
    fn failed_jobs_are_reported_retried_and_run_in_order(cx: &mut TestAppContext) {
        let store = Arc::new(Mutex::new(
            Store::open(std::path::Path::new(":memory:")).unwrap(),
        ));
        let queue = RowWriteQueue::new(store);
        let first_attempts = Arc::new(AtomicUsize::new(0));
        let order = Arc::new(Mutex::new(Vec::<&'static str>::new()));
        let first = first_attempts.clone();
        let first_order = order.clone();
        queue.enqueue(move |_| {
            if first.fetch_add(1, Ordering::SeqCst) < 2 {
                return Err("busy".into());
            }
            first_order.lock().unwrap().push("one");
            Ok(())
        });
        let second_order = order.clone();
        queue.enqueue(move |_| {
            second_order.lock().unwrap().push("two");
            Ok(())
        });
        let view = cx.new(|_| Owner { events: Vec::new() });
        view.update(cx, |_, cx| {
            queue.drive(cx, |this, result, will_retry, _| {
                this.events.push(match result {
                    Ok(()) => "ok".into(),
                    Err(error) => format!("err {error} retry={will_retry}"),
                });
            });
        });
        cx.run_until_parked();
        for _ in 0..2 {
            cx.executor().advance_clock(RETRY_DELAY);
            cx.run_until_parked();
        }
        let events = cx.update(|cx| view.read(cx).events.clone());
        assert_eq!(
            events,
            vec![
                "err busy retry=true".to_owned(),
                "err busy retry=true".to_owned(),
                "ok".to_owned(),
                "ok".to_owned(),
            ]
        );
        assert_eq!(order.lock().unwrap().as_slice(), ["one", "two"]);
        assert_eq!(first_attempts.load(Ordering::SeqCst), 3);
        let state = queue.state.lock().unwrap();
        assert!(state.pending.is_empty());
        assert!(!state.running);
        assert_eq!(state.completed, 2);
    }

    #[gpui::test]
    fn a_failed_head_stays_queued_until_a_new_change_retries_it(cx: &mut TestAppContext) {
        let store = Arc::new(Mutex::new(
            Store::open(std::path::Path::new(":memory:")).unwrap(),
        ));
        let queue = RowWriteQueue::new(store);
        let release = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let attempts = Arc::new(AtomicUsize::new(0));
        let ran_second = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let gate = release.clone();
        let tries = attempts.clone();
        queue.enqueue(move |_| {
            tries.fetch_add(1, Ordering::SeqCst);
            if !gate.load(Ordering::SeqCst) {
                return Err("still broken".into());
            }
            Ok(())
        });
        let ran = ran_second.clone();
        queue.enqueue(move |_| {
            ran.store(true, Ordering::SeqCst);
            Ok(())
        });
        let view = cx.new(|_| Owner { events: Vec::new() });
        view.update(cx, |_, cx| {
            queue.drive(cx, |_, _, _, _| {});
        });
        cx.run_until_parked();
        for _ in 0..2 {
            cx.executor().advance_clock(RETRY_DELAY);
            cx.run_until_parked();
        }
        assert_eq!(attempts.load(Ordering::SeqCst), 3);
        assert!(
            !ran_second.load(Ordering::SeqCst),
            "a failed head blocks the tail"
        );
        assert_eq!(queue.state.lock().unwrap().pending.len(), 2);
        // The store recovers and the next change retries the failed head first.
        release.store(true, Ordering::SeqCst);
        queue.enqueue(|_| Ok(()));
        view.update(cx, |_, cx| {
            queue.drive(cx, |_, _, _, _| {});
        });
        cx.run_until_parked();
        assert!(ran_second.load(Ordering::SeqCst));
        let state = queue.state.lock().unwrap();
        assert!(state.pending.is_empty());
        assert_eq!(state.completed, 3);
    }
}
