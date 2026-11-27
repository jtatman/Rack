//! microrack-engine — the real-time module-graph engine.
//!
//! A faithful but **safe** Rust translation of VCV Rack's audio engine
//! (`src/engine/Engine.cpp`). The hot path processes the whole module graph
//! once per audio *sample*, in parallel across N threads, with two barrier
//! rendezvous per sample (entry + exit) and lock-free work-stealing to hand
//! modules to threads.
//!
//! Recipe reference: `bd memories rack-engine-worker-barrier-recipe`.
//!
//! What is faithful here:
//!   * [`SpinBarrier`] / [`HybridBarrier`] — the two production barrier designs,
//!     atomics + `spin_loop()` hint, with the Hybrid's `yield` escape hatch.
//!   * Work distribution is a single atomic index (`fetch_add`) — first-come,
//!     first-served, no static partition.
//!   * Two rendezvous per sample: `engine_barrier` (entry) then `worker_barrier`
//!     (exit); cables propagate single-threaded between frames.
//!
//! Where it is simplified (documented at each site):
//!   * Modules are each wrapped in a `Mutex` so the work-stealing loop is safe
//!     Rust; because the atomic index hands each module to exactly one thread,
//!     those mutexes are never contended (they replace VCV's raw pointers).
//!   * Cable propagation does not implement stackable/polyphonic summing.
//!   * `thread_count` is fixed when the engine starts (VCV relaunches workers
//!     per block to track a live setting).

pub mod barrier;
pub mod engine;
pub mod module;

pub use barrier::{HybridBarrier, SpinBarrier};
pub use engine::{Cable, Engine, Graph, ModuleId};
pub use module::{Module, ParamInfo, Port, ProcessArgs, PORT_MAX_CHANNELS};
