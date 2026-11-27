//! Random: the CV-randomizer core. On each clock edge it latches a new random
//! value; the STEPPED output jumps, the SMOOTH output glides toward it. Point
//! these at pitch, cutoff, level, ... and the patch wanders on its own.

use microrack_dsp::{OnePole, SampleHold, WhiteNoise};
use microrack_engine::{Module, Port, ProcessArgs};

/// A clocked random voltage source with stepped and smoothed outputs.
pub struct Random {
    ins: Vec<Port>,
    outs: Vec<Port>,
    noise: WhiteNoise,
    sh: SampleHold,
    slew: OnePole,
    range: f32,
    slew_hz: f32,
}

impl Random {
    /// Input port id (rising edge >= 1 V latches a new value).
    pub const CLOCK: usize = 0;
    /// Output port ids.
    pub const STEPPED: usize = 0;
    pub const SMOOTH: usize = 1;

    pub fn new() -> Self {
        Self {
            ins: vec![Port::new(); 1],
            outs: vec![Port::new(); 2],
            noise: WhiteNoise::new(0x2545_f491),
            sh: SampleHold::new(),
            slew: OnePole::new(),
            range: 5.0,
            slew_hz: 4.0,
        }
    }

    /// Output half-range in volts (outputs span ±range).
    pub fn set_range(&mut self, volts: f32) {
        self.range = volts;
    }

    /// Glide speed of the SMOOTH output, in Hz (lower = slower glide).
    pub fn set_slew(&mut self, hz: f32) {
        self.slew_hz = hz;
    }

    /// Reseed the noise so independent `Random` instances differ.
    pub fn set_seed(&mut self, seed: u32) {
        self.noise = WhiteNoise::new(seed);
    }
}

impl Default for Random {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for Random {
    fn process(&mut self, args: &ProcessArgs) {
        let gate = self.ins[Self::CLOCK].get_voltage() >= 1.0;
        let n = self.noise.next(); // advance every sample; latched one is fresh
        let held = self.sh.process(n, gate); // in [-1, 1)

        self.slew.set_cutoff(self.slew_hz, args.sample_time);
        let smoothed = self.slew.lowpass(held);

        self.outs[Self::STEPPED].set_voltage(self.range * held);
        self.outs[Self::STEPPED].set_channels(1);
        self.outs[Self::SMOOTH].set_voltage(self.range * smoothed);
        self.outs[Self::SMOOTH].set_channels(1);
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

    #[test]
    fn stepped_latches_on_clock_and_stays_in_range() {
        let mut r = Random::new();
        r.set_range(5.0);
        let sr = 44100.0;
        let args = ProcessArgs {
            sample_rate: sr,
            sample_time: 1.0 / sr,
            frame: 0,
        };

        let mut distinct: Vec<f32> = Vec::new();
        for i in 0..1000 {
            // A clock edge every 100 samples.
            let clk = if i % 100 == 0 { 10.0 } else { 0.0 };
            r.ins[Random::CLOCK].set_voltage(clk);
            r.process(&args);
            let v = r.output(Random::STEPPED).get_voltage();
            assert!(v.abs() <= 5.0 + 1e-3, "stepped out of range: {v}");
            if distinct.last().map(|&l| l != v).unwrap_or(true) {
                distinct.push(v);
            }
        }
        // Several distinct held values over 10 clock edges.
        assert!(distinct.len() >= 3, "expected the value to change, got {distinct:?}");
    }
}
