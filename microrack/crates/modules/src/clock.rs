//! Clock: emits a gate pulse at a settable rate. Drives S&H and envelopes — the
//! "information stream" whose start/stop evolves the black-box patch.

use microrack_dsp::Phasor;
use microrack_engine::{Module, ParamInfo, Port, ProcessArgs};

/// A pulse clock. The gate is high for `DUTY` of each cycle (enough for an
/// envelope to attack, short enough to pluck).
pub struct Clock {
    ins: Vec<Port>,
    outs: Vec<Port>,
    phasor: Phasor,
    rate: f32,
}

impl Clock {
    /// Input port id (1V/oct rate modulation).
    pub const RATE_CV: usize = 0;
    /// Output port id (0/10 V gate).
    pub const GATE: usize = 0;
    /// Parameter id: rate in Hz.
    pub const P_RATE: usize = 0;
    const DUTY: f32 = 0.1;

    pub fn new() -> Self {
        Self {
            ins: vec![Port::new(); 1],
            outs: vec![Port::new(); 1],
            phasor: Phasor::new(),
            rate: 2.0,
        }
    }

    /// Base rate in Hz.
    pub fn set_rate(&mut self, hz: f32) {
        self.rate = hz;
    }
}

impl Default for Clock {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for Clock {
    fn process(&mut self, args: &ProcessArgs) {
        let cv = self.ins[Self::RATE_CV].get_voltage();
        let freq = (self.rate * 2f32.powf(cv)).clamp(0.01, 100.0);
        let phase = self.phasor.advance(freq, args.sample_time);
        let gate = if phase < Self::DUTY { 10.0 } else { 0.0 };
        self.outs[Self::GATE].set_voltage(gate);
        self.outs[Self::GATE].set_channels(1);
    }

    fn input(&self, id: usize) -> &Port {
        &self.ins[id]
    }
    fn input_mut(&mut self, id: usize) -> &mut Port {
        &mut self.ins[id]
    }
    fn output(&self, id: usize) -> &Port {
        &self.outs[id]
    }

    fn num_params(&self) -> usize {
        1
    }
    fn param(&self, id: usize) -> f32 {
        if id == Self::P_RATE {
            self.rate
        } else {
            0.0
        }
    }
    fn set_param(&mut self, id: usize, value: f32) {
        if id == Self::P_RATE {
            self.rate = value.clamp(0.01, 100.0);
        }
    }
    fn param_info(&self, _id: usize) -> ParamInfo {
        ParamInfo::new("Rate", 0.1, 30.0, 2.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_ticks_at_rate() {
        let mut c = Clock::new();
        c.set_rate(5.0);
        let sr = 44100.0;
        let args = ProcessArgs {
            sample_rate: sr,
            sample_time: 1.0 / sr,
            frame: 0,
        };
        let mut edges = 0;
        let mut prev = 0.0;
        for _ in 0..(sr as usize) {
            c.process(&args);
            let g = c.output(Clock::GATE).get_voltage();
            if prev < 5.0 && g >= 5.0 {
                edges += 1;
            }
            prev = g;
        }
        assert!((edges - 5i32).abs() <= 1, "expected ~5 ticks/s, got {edges}");
    }

    #[test]
    fn rate_param_is_live_through_the_engine() {
        use microrack_engine::{Engine, Graph};
        let mut graph = Graph::new();
        let mut c = Clock::new();
        c.set_rate(2.0);
        let clk = graph.add_module(Box::new(c));
        let mut eng = Engine::new(graph, 1);
        eng.set_sample_rate(44100.0);

        assert!((eng.get_param(clk, Clock::P_RATE) - 2.0).abs() < 1e-6);

        // Change the rate live through the engine, then measure the new tempo.
        eng.set_param(clk, Clock::P_RATE, 8.0);
        let (mut edges, mut prev) = (0, 0.0);
        for _ in 0..44100 {
            eng.step_block(1);
            let gate = eng.read_output(clk, Clock::GATE).get_voltage();
            if prev < 5.0 && gate >= 5.0 {
                edges += 1;
            }
            prev = gate;
        }
        assert!((edges - 8i32).abs() <= 1, "live rate param should give ~8 ticks/s, got {edges}");
    }
}
