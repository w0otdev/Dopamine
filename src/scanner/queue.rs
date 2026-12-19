use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

const PROGRESS_INTERVAL: Duration = Duration::from_millis(30);

pub(super) fn worker_count() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(2, 6)
}

struct State<T> {
    tasks: Vec<T>,
    active: usize,
    waiting: usize,
}

impl<T> State<T> {
    fn finished(&self, cancel: &AtomicBool) -> bool {
        (self.tasks.is_empty() && self.active == 0) || cancel.load(Ordering::Relaxed)
    }
}

/// Directory traversal shared by the scan and cleanup workers. Only completion
/// interrupts the progress timer. New subdirectories wake idle workers directly.
pub(super) struct WorkQueue<T> {
    state: Mutex<State<T>>,
    available: Condvar,
    finished: Condvar,
}

impl<T> WorkQueue<T> {
    pub(super) fn new(tasks: Vec<T>) -> Self {
        Self {
            state: Mutex::new(State {
                tasks,
                active: 0,
                waiting: 0,
            }),
            available: Condvar::new(),
            finished: Condvar::new(),
        }
    }

    pub(super) fn work(&self, cancel: &AtomicBool, mut visit: impl FnMut(T, &mut Vec<T>)) {
        let mut children = Vec::with_capacity(32);
        let mut state = self.state.lock().unwrap();
        loop {
            if state.finished(cancel) {
                self.available.notify_all();
                self.finished.notify_one();
                return;
            }
            let Some(mut task) = state.tasks.pop() else {
                state.waiting += 1;
                state = self.available.wait(state).unwrap();
                state.waiting -= 1;
                continue;
            };
            state.active += 1;
            drop(state);

            // Descend single-child chains locally. The worker stays active until
            // all children have either been visited or returned to the queue.
            loop {
                visit(task, &mut children);
                if children.len() != 1 || cancel.load(Ordering::Relaxed) {
                    break;
                }
                task = children.pop().unwrap();
            }

            state = self.state.lock().unwrap();
            state.active -= 1;
            if !children.is_empty() && !cancel.load(Ordering::Relaxed) {
                // This worker takes the last child on the next iteration.
                let wake = (children.len() - 1).min(state.waiting);
                if state.tasks.is_empty() && children.len() > state.tasks.capacity() {
                    std::mem::swap(&mut state.tasks, &mut children);
                } else {
                    state.tasks.append(&mut children);
                }
                for _ in 0..wake {
                    self.available.notify_one();
                }
            }
        }
    }

    pub(super) fn report_progress(&self, cancel: &AtomicBool, mut report: impl FnMut()) {
        loop {
            let state = self.state.lock().unwrap();
            let (state, _) = self
                .finished
                .wait_timeout_while(state, PROGRESS_INTERVAL, |state| !state.finished(cancel))
                .unwrap();
            let done = state.finished(cancel);
            if done {
                self.available.notify_all();
            }
            drop(state);
            report();
            if done {
                return;
            }
        }
    }
}
