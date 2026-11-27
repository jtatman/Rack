//! Low-frequency oscillator: a slow, bipolar modulation source.
//!
//! Reuses the same [`microrack_dsp::Oscillator`] primitive as the VCO, just at
//! sub-audio rates. Free-running (no reset input yet); an optional rate CV shifts
//! the base rate at 1V/oct.

use microrack_dsp::Oscillator;
use microrack_engine::{Module, Port, ProcessArgs};

/// A simple bipolar sine LFO. Configure rate/amplitude before adding to a graph.
pub struct Lfo {
    ins: Vec<Port>,
    outs: Vec<Port>,
    osc: Oscillator,
    rate: f32,
    amplitude: f32,
}

impl Lfo {
    /// Input port id.
    pub const RATE_CV: usize = 0;
    /// Output port id (bipolar, ±amplitude volts).
    pub const SINE: usize = 0;

    pub fn new() -> Self {
        Self {
            ins: vec![Port::new(); 1],
            outs: vec![Port::new(); 1],
            osc: Oscillator::new(),
            rate: 2.0,
            amplitude: 5.0,
        }
    }

    /// Base rate in Hz.
    pub fn set_rate(&mut self, hz: f32) {
        self.rate = hz;
    }

    /// Output swing in volts (output is ±amplitude).
    pub fn set_amplitude(&mut self, volts: f32) {
        self.amplitude = volts;
    }
}

impl Default for Lfo {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for Lfo {
    fn process(&mut self, args: &ProcessArgs) {
        let cv = self.ins[Self::RATE_CV].get_voltage();
        let freq = (self.rate * 2f32.powf(cv)).clamp(0.01, 400.0);
        self.osc.set_freq(freq);
        self.osc.process(args.sample_time);
        self.outs[Self::SINE].set_voltage(self.amplitude * self.osc.sine());
        self.outs[Self::SINE].set_channels(1);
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use microrack_engine::{Engine, Graph};

    #[test]
    fn lfo_sweeps_slowly_and_bipolar() {
        let mut g = Graph::new();
        let mut lfo = Lfo::new();
        lfo.set_rate(1.0); // 1 Hz
        lfo.set_amplitude(5.0);
        let id = g.add_module(Box::new(lfo));
        let mut eng = Engine::new(g, 1);
        eng.set_sample_rate(44100.0);

        let mut min = f32::MAX;
        let mut max = f32::MIN;
        for _ in 0..44100 {
            // 1 s
            eng.step_block(1);
            let v = eng.read_output(id, Lfo::SINE).get_voltage();
            min = min.min(v);
            max = max.max(v);
        }
        assert!(max > 4.5 && min < -4.5, "LFO should swing ~±5V, got [{min}, {max}]");
    }
}
