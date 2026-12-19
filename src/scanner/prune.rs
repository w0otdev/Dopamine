use super::delete_path_checked;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Barrier;

// NUL-terminated extended paths, ready to pass to delete_path_checked.
type Level = Vec<Box<[u16]>>;

/// Collect empty-directory candidates by depth as the workers find them.
/// A worker owns its levels until traversal ends, so adding a path never locks.
#[derive(Default)]
pub(super) struct PrunePlan {
    levels: Vec<Level>,
}

impl PrunePlan {
    fn level(&mut self, depth: usize) -> &mut Level {
        if self.levels.len() <= depth {
            self.levels.resize_with(depth + 1, Vec::new);
        }
        &mut self.levels[depth]
    }

    pub(super) fn add(&mut self, depth: u16, path: Box<[u16]>) {
        self.level(depth as usize).push(path);
    }

    pub(super) fn merge(&mut self, worker: Self) {
        for (depth, paths) in worker.levels.into_iter().enumerate() {
            self.level(depth).extend(paths);
        }
    }

    pub(super) fn remove_empty(self, workers: usize, cancel: &AtomicBool) {
        if self.levels.iter().all(|level| level.len() <= 32) {
            for path in self.levels.into_iter().rev().flatten() {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                delete_path_checked(&path, false);
            }
            return;
        }

        // Reuse the same threads across levels. Finish every child before any
        // worker attempts its parent, including during cancellation.
        let barrier = Barrier::new(workers);
        std::thread::scope(|scope| {
            let levels = &self.levels;
            let barrier = &barrier;
            for worker in 0..workers {
                scope.spawn(move || {
                    for level in levels.iter().rev() {
                        for path in level.iter().skip(worker).step_by(workers) {
                            if cancel.load(Ordering::Relaxed) {
                                break;
                            }
                            delete_path_checked(path, false);
                        }
                        barrier.wait();
                    }
                });
            }
        });
    }
}
