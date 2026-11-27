//! Voltage-controlled oscillator: 1V/oct pitch in, sine/saw/square out.

use microrack_dsp::{exp2, OscillatorX4, F32x4, FREQ_C4};
use microrack_engine::{Module, Port, ProcessArgs, PORT_MAX_CHANNELS};

/// A polyphonic **SIMD** VCO: 16 channels are processed as 4 × `F32x4` (4 voices
/// per lane), so full polyphony costs 4 oscillator ops instead of 16. Polyphony
/// follows the pitch input's channel count; with nothing patched it free-runs
/// one voice at 0 V = middle C.
pub struct Vco {
    ins: Vec<Port>,
    outs: Vec<Port>,
    oscs: [OscillatorX4; PORT_MAX_CHANNELS / 4],
}

impl Vco {
    /// Input port id.
    pub const PITCH: usize = 0;
    /// Output port ids.
    pub const SINE: usize = 0;
    pub const SAW: usize = 1;
    pub const SQUARE: usize = 2;

    pub fn new() -> Self {
        Self {
            ins: vec![Port::new(); 1],
            outs: vec![Port::new(); 3],
            oscs: [OscillatorX4::new(); PORT_MAX_CHANNELS / 4],
        }
    }
}

impl Default for Vco {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for Vco {
    fn process(&mut self, args: &ProcessArgs) {
        let channels = (self.ins[Self::PITCH].channels() as usize).max(1);
        let groups = channels.div_ceil(F32x4::LANES);
        let c4 = F32x4::splat(FREQ_C4);

        for grp in 0..groups {
            let base = grp * F32x4::LANES;
            // Pack four voices' pitch CV into one SIMD register.
            let volts = F32x4::from_array(core::array::from_fn(|lane| {
                let c = base + lane;
                if c < channels {
                    self.ins[Self::PITCH].get_voltage_channel(c)
                } else {
                    0.0
                }
            }));
            // freq = FREQ_C4 * 2^volts — four lanes at once.
            self.oscs[grp].set_freq(c4 * exp2(volts));
            self.oscs[grp].process(args.sample_time);

            // ±5 V audio, the usual VCV convention.
            let five = F32x4::splat(5.0);
            let sine = (self.oscs[grp].sine() * five).to_array();
            let saw = (self.oscs[grp].saw() * five).to_array();
            let square = (self.oscs[grp].square() * five).to_array();
            for lane in 0..F32x4::LANES {
                let c = base + lane;
                if c < channels {
                    self.outs[Self::SINE].set_voltage_channel(sine[lane], c);
                    self.outs[Self::SAW].set_voltage_channel(saw[lane], c);
                    self.outs[Self::SQUARE].set_voltage_channel(square[lane], c);
                }
            }
        }

        let ch = channels as u8;
        self.outs[Self::SINE].set_channels(ch);
        self.outs[Self::SAW].set_channels(ch);
        self.outs[Self::SQUARE].set_channels(ch);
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
    fn vco_oscillates_through_engine_at_c4() {
        let mut g = Graph::new();
        let vco = g.add_module(Box::new(Vco::new()));
        let mut eng = Engine::new(g, 1);
        eng.set_sample_rate(44100.0);

        let secs = 0.1;
        let n = (44100.0 * secs) as usize;
        let mut samples = Vec::with_capacity(n);
        for _ in 0..n {
            eng.step_block(1);
            samples.push(eng.read_output(vco, Vco::SAW).get_voltage());
        }

        // The saw should swing across most of ±5 V.
        let max = samples.iter().cloned().fold(f32::MIN, f32::max);
        let min = samples.iter().cloned().fold(f32::MAX, f32::min);
        assert!(max > 4.0 && min < -4.0, "saw should swing ~±5V, got [{min}, {max}]");

        // Free-running at 0 V pitch = middle C (~261.6 Hz); count rising crossings.
        let mut crossings = 0;
        for w in samples.windows(2) {
            if w[0] <= 0.0 && w[1] > 0.0 {
                crossings += 1;
            }
        }
        let hz = crossings as f32 / secs;
        assert!((hz - 261.6).abs() < 8.0, "VCO should run at ~C4, got {hz} Hz");
    }

    #[test]
    fn simd_vco_is_polyphonic() {
        // Two voices in one VCO at different pitches must come out at different
        // frequencies — proof the SIMD lanes are independent.
        let mut vco = Vco::new();
        vco.ins[Vco::PITCH].voltages[0] = 0.0; // ch0: C4
        vco.ins[Vco::PITCH].voltages[1] = 1.0; // ch1: C5 (one octave up)
        vco.ins[Vco::PITCH].channels = 2;

        let sr = 44100.0;
        let args = ProcessArgs {
            sample_rate: sr,
            sample_time: 1.0 / sr,
            frame: 0,
        };
        let secs = 0.1;
        let n = (sr * secs) as usize;
        let (mut cross0, mut cross1) = (0, 0);
        let (mut prev0, mut prev1) = (0.0f32, 0.0f32);
        for _ in 0..n {
            vco.process(&args);
            let s0 = vco.output(Vco::SAW).get_voltage_channel(0);
            let s1 = vco.output(Vco::SAW).get_voltage_channel(1);
            if prev0 <= 0.0 && s0 > 0.0 {
                cross0 += 1;
            }
            if prev1 <= 0.0 && s1 > 0.0 {
                cross1 += 1;
            }
            prev0 = s0;
            prev1 = s1;
        }
        let f0 = cross0 as f32 / secs;
        let f1 = cross1 as f32 / secs;
        assert!((f0 - 261.6).abs() < 8.0, "ch0 should be ~C4, got {f0} Hz");
        assert!((f1 - 523.25).abs() < 12.0, "ch1 should be ~C5, got {f1} Hz");
    }
}
