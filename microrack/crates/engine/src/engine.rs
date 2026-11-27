//! The engine: builds a module graph, then drives it sample-by-sample across a
//! pool of worker threads using the two barriers from [`crate::barrier`].
//!
//! Faithful to VCV Rack's `Engine_stepFrame` / `Engine_stepWorker` /
//! `EngineWorker::run` / `Engine::stepBlock`, in safe Rust.

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use crate::barrier::{HybridBarrier, SpinBarrier};
use crate::module::{Module, Port, ProcessArgs};

/// Index of a module within a [`Graph`]/[`Engine`].
pub type ModuleId = usize;

/// A patch cable: copies one output port's voltages onto one input port.
#[derive(Clone, Copy, Debug)]
pub struct Cable {
    pub out_module: ModuleId,
    pub out_port: usize,
    pub in_module: ModuleId,
    pub in_port: usize,
}

/// A graph under construction. Add modules and cables, then hand it to
/// [`Engine::new`]. Once the engine starts, the graph is immutable.
#[derive(Default)]
pub struct Graph {
    modules: Vec<Box<dyn Module>>,
    cables: Vec<Cable>,
}

impl Graph {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_module(&mut self, module: Box<dyn Module>) -> ModuleId {
        let id = self.modules.len();
        self.modules.push(module);
        id
    }

    pub fn add_cable(&mut self, cable: Cable) {
        self.cables.push(cable);
    }
}

/// Shared, immutable-once-running engine state. Lives behind an `Arc` so worker
/// threads can reach it.
struct Inner {
    /// Each module is individually locked. Because the work-stealing index
    /// hands a given module to exactly one thread, these locks are uncontended;
    /// they stand in for VCV's raw module pointers and keep the hot loop in
    /// safe Rust.
    modules: Vec<Mutex<Box<dyn Module>>>,
    cables: Vec<Cable>,

    engine_barrier: SpinBarrier, // entry rendezvous
    worker_barrier: HybridBarrier, // exit rendezvous (carries yield())
    worker_module_index: AtomicUsize,

    running: AtomicBool,
    frame: AtomicI64,
    sample_rate_bits: AtomicU32,
    sample_time_bits: AtomicU32,
}

impl Inner {
    fn process_args(&self) -> ProcessArgs {
        ProcessArgs {
            sample_rate: f32::from_bits(self.sample_rate_bits.load(Ordering::Relaxed)),
            sample_time: f32::from_bits(self.sample_time_bits.load(Ordering::Relaxed)),
            frame: self.frame.load(Ordering::Relaxed),
        }
    }
}

/// Lock-free work-stealing: every thread (including thread 0) pulls module
/// indices off a single atomic counter until they are exhausted.
fn step_worker(inner: &Inner) {
    let args = inner.process_args();
    let n = inner.modules.len();
    loop {
        let i = inner.worker_module_index.fetch_add(1, Ordering::Relaxed);
        if i >= n {
            break;
        }
        let mut module = inner.modules[i].lock().unwrap();
        module.process(&args);
    }
}

/// Propagate every cable's output voltages onto its input, single-threaded,
/// between frames. Simplified: no stackable/polyphonic summing (VCV groups
/// cables by input and sums).
fn step_frame_cables(inner: &Inner) {
    for cable in &inner.cables {
        let (voltages, channels) = {
            let m = inner.modules[cable.out_module].lock().unwrap();
            let p = m.output(cable.out_port);
            (p.voltages, p.channels)
        };
        let mut m = inner.modules[cable.in_module].lock().unwrap();
        let p = m.input_mut(cable.in_port);
        p.voltages = voltages;
        p.channels = channels;
    }
}

/// One audio sample: release the workers, do a share of the work on thread 0,
/// rendezvous, then propagate cables. Mirrors `Engine_stepFrame`.
fn step_frame(inner: &Inner) {
    inner.worker_module_index.store(0, Ordering::Relaxed);
    inner.engine_barrier.wait(); // entry: release workers (and thread 0)
    step_worker(inner); // thread 0 pulls its share
    inner.worker_barrier.wait(); // exit: wait for all workers to finish
    step_frame_cables(inner);
    inner.frame.fetch_add(1, Ordering::Relaxed);
}

/// Worker thread body, mirroring `EngineWorker::run`.
fn worker_run(inner: Arc<Inner>) {
    loop {
        inner.engine_barrier.wait();
        if !inner.running.load(Ordering::Acquire) {
            return;
        }
        step_worker(&inner);
        inner.worker_barrier.wait();
    }
}

/// The engine. Thread 0 is the caller of [`step_block`](Self::step_block);
/// `thread_count - 1` worker threads are spawned on first use.
pub struct Engine {
    inner: Arc<Inner>,
    handles: Vec<JoinHandle<()>>,
    thread_count: usize,
    started: bool,
    sample_rate: f32,
}

impl Engine {
    /// Build an engine over a finished graph with `thread_count` total threads
    /// (clamped to at least 1; thread 0 is the caller).
    pub fn new(graph: Graph, thread_count: usize) -> Self {
        let thread_count = thread_count.max(1);
        let sample_rate = 44_100.0_f32;

        let modules = graph.modules.into_iter().map(Mutex::new).collect();
        let inner = Arc::new(Inner {
            modules,
            cables: graph.cables,
            engine_barrier: SpinBarrier::new(),
            worker_barrier: HybridBarrier::new(),
            worker_module_index: AtomicUsize::new(0),
            running: AtomicBool::new(false),
            frame: AtomicI64::new(0),
            sample_rate_bits: AtomicU32::new(sample_rate.to_bits()),
            sample_time_bits: AtomicU32::new((1.0 / sample_rate).to_bits()),
        });
        inner.engine_barrier.set_threads(thread_count);
        inner.worker_barrier.set_threads(thread_count);

        Engine {
            inner,
            handles: Vec::new(),
            thread_count,
            started: false,
            sample_rate,
        }
    }

    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        self.sample_rate = sample_rate;
        self.inner
            .sample_rate_bits
            .store(sample_rate.to_bits(), Ordering::Relaxed);
        self.inner
            .sample_time_bits
            .store((1.0 / sample_rate).to_bits(), Ordering::Relaxed);
    }

    pub fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    pub fn num_modules(&self) -> usize {
        self.inner.modules.len()
    }

    pub fn frame(&self) -> i64 {
        self.inner.frame.load(Ordering::Relaxed)
    }

    /// Process `frames` audio samples. Spawns the worker pool on first call,
    /// then yields it so idle cores are not pegged between blocks.
    pub fn step_block(&mut self, frames: usize) {
        self.ensure_started();
        for _ in 0..frames {
            step_frame(&self.inner);
        }
        self.inner.worker_barrier.yield_now();
    }

    /// Snapshot of an output port (safe between blocks: workers are idle).
    pub fn read_output(&self, id: ModuleId, port: usize) -> Port {
        self.inner.modules[id].lock().unwrap().output(port).clone()
    }

    /// Snapshot of an input port.
    pub fn read_input(&self, id: ModuleId, port: usize) -> Port {
        self.inner.modules[id].lock().unwrap().input(port).clone()
    }

    /// Number of parameters a module exposes.
    pub fn num_params(&self, id: ModuleId) -> usize {
        self.inner.modules[id].lock().unwrap().num_params()
    }
    /// Read a module parameter (safe between blocks, or live between samples).
    pub fn get_param(&self, id: ModuleId, param: usize) -> f32 {
        self.inner.modules[id].lock().unwrap().param(param)
    }
    /// Set a module parameter live — e.g. from a UI, a CLI, or an automation.
    pub fn set_param(&self, id: ModuleId, param: usize, value: f32) {
        self.inner.modules[id].lock().unwrap().set_param(param, value);
    }
    /// Metadata for a module parameter (what a control/context-menu would show).
    pub fn param_info(&self, id: ModuleId, param: usize) -> crate::ParamInfo {
        self.inner.modules[id].lock().unwrap().param_info(param)
    }

    fn ensure_started(&mut self) {
        if self.started {
            return;
        }
        self.started = true;
        self.inner.running.store(true, Ordering::Release);
        for id in 1..self.thread_count {
            let inner = Arc::clone(&self.inner);
            let handle = thread::Builder::new()
                .name(format!("worker-{id}"))
                .spawn(move || worker_run(inner))
                .expect("failed to spawn worker thread");
            self.handles.push(handle);
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        if !self.started {
            return;
        }
        // Signal stop, then cross the entry barrier once so every worker parked
        // there observes `running == false` and returns. Mirrors VCV shutdown.
        self.inner.running.store(false, Ordering::Release);
        self.inner.engine_barrier.wait();
        for handle in self.handles.drain(..) {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::module::Ports;
    use std::sync::atomic::AtomicUsize;

    /// Counts how many times it was processed.
    struct CounterModule {
        ports: Ports,
        calls: Arc<AtomicUsize>,
    }
    impl CounterModule {
        fn new(calls: Arc<AtomicUsize>) -> Self {
            Self {
                ports: Ports::new(1, 1),
                calls,
            }
        }
    }
    impl Module for CounterModule {
        fn process(&mut self, _args: &ProcessArgs) {
            self.calls.fetch_add(1, Ordering::SeqCst);
        }
        fn input(&self, id: usize) -> &Port {
            &self.ports.inputs[id]
        }
        fn input_mut(&mut self, id: usize) -> &mut Port {
            &mut self.ports.inputs[id]
        }
        fn output(&self, id: usize) -> &Port {
            &self.ports.outputs[id]
        }
    }

    /// Emits a constant voltage on output 0.
    struct SourceModule {
        ports: Ports,
        value: f32,
    }
    impl SourceModule {
        fn new(value: f32) -> Self {
            Self {
                ports: Ports::new(0, 1),
                value,
            }
        }
    }
    impl Module for SourceModule {
        fn process(&mut self, _args: &ProcessArgs) {
            self.ports.outputs[0].set_voltage(self.value);
        }
        fn input(&self, id: usize) -> &Port {
            &self.ports.inputs[id]
        }
        fn input_mut(&mut self, id: usize) -> &mut Port {
            &mut self.ports.inputs[id]
        }
        fn output(&self, id: usize) -> &Port {
            &self.ports.outputs[id]
        }
    }

    /// Copies input 0 to output 0.
    struct PassModule {
        ports: Ports,
    }
    impl PassModule {
        fn new() -> Self {
            Self {
                ports: Ports::new(1, 1),
            }
        }
    }
    impl Module for PassModule {
        fn process(&mut self, _args: &ProcessArgs) {
            let v = self.ports.inputs[0].get_voltage();
            self.ports.outputs[0].set_voltage(v);
        }
        fn input(&self, id: usize) -> &Port {
            &self.ports.inputs[id]
        }
        fn input_mut(&mut self, id: usize) -> &mut Port {
            &mut self.ports.inputs[id]
        }
        fn output(&self, id: usize) -> &Port {
            &self.ports.outputs[id]
        }
    }

    #[test]
    fn work_stealing_processes_each_module_once_per_frame() {
        for &threads in &[1usize, 2, 4, 6] {
            const M: usize = 50;
            const FRAMES: usize = 64;
            let mut graph = Graph::new();
            let mut calls = Vec::new();
            for _ in 0..M {
                let c = Arc::new(AtomicUsize::new(0));
                calls.push(c.clone());
                graph.add_module(Box::new(CounterModule::new(c)));
            }
            let mut engine = Engine::new(graph, threads);
            engine.step_block(FRAMES);
            for (i, c) in calls.iter().enumerate() {
                assert_eq!(
                    c.load(Ordering::SeqCst),
                    FRAMES,
                    "module {i} with {threads} threads"
                );
            }
            assert_eq!(engine.frame(), FRAMES as i64);
        }
    }

    #[test]
    fn cable_propagates_with_one_sample_latency() {
        let mut graph = Graph::new();
        let s = graph.add_module(Box::new(SourceModule::new(5.0)));
        let p = graph.add_module(Box::new(PassModule::new()));
        graph.add_cable(Cable {
            out_module: s,
            out_port: 0,
            in_module: p,
            in_port: 0,
        });
        let mut engine = Engine::new(graph, 2);

        engine.step_block(1);
        // Pass read its still-empty input this frame; cables then loaded 5.0.
        assert_eq!(engine.read_output(p, 0).get_voltage(), 0.0);
        assert_eq!(engine.read_input(p, 0).get_voltage(), 5.0);

        engine.step_block(1);
        // Now Pass reads 5.0 and emits it: the documented 1-sample latency.
        assert_eq!(engine.read_output(p, 0).get_voltage(), 5.0);
    }

    #[test]
    fn single_threaded_engine_still_runs() {
        let mut graph = Graph::new();
        let c = Arc::new(AtomicUsize::new(0));
        graph.add_module(Box::new(CounterModule::new(c.clone())));
        let mut engine = Engine::new(graph, 1);
        engine.step_block(10);
        assert_eq!(c.load(Ordering::SeqCst), 10);
    }
}
