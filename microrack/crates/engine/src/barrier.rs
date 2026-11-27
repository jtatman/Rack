//! Barrier designs ported from VCV Rack (`src/engine/Engine.cpp`).
//!
//! The engine rendezvouses every thread twice per audio sample, i.e. about
//! `2 * sampleRate` times per second (~88,200/s at 44.1 kHz). At that rate a
//! mutex/condvar syscall per crossing would dominate the budget, so the hot
//! barriers spin on atomics. The `HybridBarrier` additionally offers `yield`,
//! which lets all threads drop to a condvar when the engine is about to be
//! idle, so cores are not pegged at 100% between blocks.

use std::hint::spin_loop;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};

/// Multi-phase barrier based on spin-locking (VCV `SpinBarrier`).
///
/// Every participating thread calls [`wait`](Self::wait). The last thread to
/// arrive resets the count and advances the phase, which releases the others
/// that are spinning on the phase value.
pub struct SpinBarrier {
    threads: AtomicUsize,
    count: AtomicUsize,
    phase: AtomicUsize,
}

impl SpinBarrier {
    pub const fn new() -> Self {
        Self {
            threads: AtomicUsize::new(0),
            count: AtomicUsize::new(0),
            phase: AtomicUsize::new(0),
        }
    }

    pub fn set_threads(&self, threads: usize) {
        self.threads.store(threads, Ordering::Relaxed);
    }

    pub fn wait(&self) {
        let threads = self.threads.load(Ordering::Relaxed);
        let current_phase = self.phase.load(Ordering::Acquire);

        if self.count.fetch_add(1, Ordering::AcqRel) + 1 >= threads {
            // Last thread in: reset count, advance phase (releases spinners).
            self.count.store(0, Ordering::Release);
            self.phase.fetch_add(1, Ordering::Release);
            return;
        }

        loop {
            if self.phase.load(Ordering::Acquire) != current_phase {
                return;
            }
            spin_loop();
        }
    }
}

impl Default for SpinBarrier {
    fn default() -> Self {
        Self::new()
    }
}

/// Barrier that spin-locks until [`yield_now`](Self::yield_now) is called, then
/// all threads switch to a mutex/condvar for that crossing (VCV `HybridBarrier`).
///
/// `yield_now` should be called when it is likely all threads will block for a
/// while and continuing to spin would just waste power.
pub struct HybridBarrier {
    threads: AtomicUsize,
    count: AtomicUsize,
    phase: AtomicUsize,
    yielded: AtomicBool,
    mutex: Mutex<()>,
    cv: Condvar,
}

impl HybridBarrier {
    pub fn new() -> Self {
        Self {
            threads: AtomicUsize::new(0),
            count: AtomicUsize::new(0),
            phase: AtomicUsize::new(0),
            yielded: AtomicBool::new(false),
            mutex: Mutex::new(()),
            cv: Condvar::new(),
        }
    }

    pub fn set_threads(&self, threads: usize) {
        self.threads.store(threads, Ordering::Relaxed);
    }

    /// Request that the next barrier crossing use the condvar path.
    pub fn yield_now(&self) {
        self.yielded.store(true, Ordering::Release);
    }

    pub fn wait(&self) {
        let threads = self.threads.load(Ordering::Relaxed);
        let current_phase = self.phase.load(Ordering::Acquire);

        if self.count.fetch_add(1, Ordering::AcqRel) + 1 >= threads {
            // Last thread in.
            self.count.store(0, Ordering::Release);

            if self.yielded.load(Ordering::Acquire) {
                // Take the lock so a waiter cannot miss the notify.
                let _lock = self.mutex.lock().unwrap();
                self.yielded.store(false, Ordering::Release);
                self.phase.fetch_add(1, Ordering::Release);
                self.cv.notify_all();
                return;
            }

            self.phase.fetch_add(1, Ordering::Release);
            return;
        }

        // Spin until the phase changes, or until yield() flips us to the cv path.
        loop {
            if self.phase.load(Ordering::Acquire) != current_phase {
                return;
            }
            if self.yielded.load(Ordering::Acquire) {
                break;
            }
            spin_loop();
        }

        // yield() was requested: wait on the condvar for the phase to advance.
        let mut lock = self.mutex.lock().unwrap();
        while self.phase.load(Ordering::Acquire) == current_phase {
            lock = self.cv.wait(lock).unwrap();
        }
    }
}

impl Default for HybridBarrier {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;

    #[test]
    fn spin_barrier_synchronizes_all_threads_each_round() {
        const T: usize = 4;
        const ROUNDS: usize = 200;
        let barrier = Arc::new(SpinBarrier::new());
        barrier.set_threads(T);
        let counters: Arc<Vec<AtomicUsize>> =
            Arc::new((0..ROUNDS).map(|_| AtomicUsize::new(0)).collect());

        let mut handles = Vec::new();
        for _ in 0..T {
            let b = barrier.clone();
            let c = counters.clone();
            handles.push(thread::spawn(move || {
                for r in 0..ROUNDS {
                    c[r].fetch_add(1, Ordering::SeqCst);
                    b.wait();
                    // Every thread incremented this round before anyone passed.
                    assert_eq!(c[r].load(Ordering::SeqCst), T, "round {r}");
                    b.wait();
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
    }

    #[test]
    fn hybrid_barrier_synchronizes_all_threads_each_round() {
        const T: usize = 4;
        const ROUNDS: usize = 200;
        let barrier = Arc::new(HybridBarrier::new());
        barrier.set_threads(T);
        let counters: Arc<Vec<AtomicUsize>> =
            Arc::new((0..ROUNDS).map(|_| AtomicUsize::new(0)).collect());

        let mut handles = Vec::new();
        for _ in 0..T {
            let b = barrier.clone();
            let c = counters.clone();
            handles.push(thread::spawn(move || {
                for r in 0..ROUNDS {
                    c[r].fetch_add(1, Ordering::SeqCst);
                    b.wait();
                    assert_eq!(c[r].load(Ordering::SeqCst), T, "round {r}");
                    b.wait();
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
    }

    #[test]
    fn hybrid_barrier_cv_path_after_yield_still_releases() {
        // Drive the condvar path: one thread yields, then all cross.
        const T: usize = 3;
        let barrier = Arc::new(HybridBarrier::new());
        barrier.set_threads(T);
        barrier.yield_now();

        let mut handles = Vec::new();
        for _ in 0..T {
            let b = barrier.clone();
            handles.push(thread::spawn(move || {
                b.wait(); // must not hang
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
    }
}
