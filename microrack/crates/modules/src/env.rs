//! Env: a **polyphonic** ADSR envelope module (gate in → 0..10 V out). One ADSR
//! per voice, following the gate input's channel count. Defaults to a plucky
//! shape so a clock or MIDI gate produces notes.

use microrack_dsp::Adsr;
use microrack_engine::{Module, Port, ProcessArgs, PORT_MAX_CHANNELS};

/// Gate-driven ADSR, polyphonic, output 0..10 V per voice.
pub struct Env {
    ins: Vec<Port>,
    outs: Vec<Port>,
    adsrs: [Adsr; PORT_MAX_CHANNELS],
}

impl Env {
    /// Input port id (gate, high >= 1 V, polyphonic).
    pub const GATE: usize = 0;
    /// Output port id.
    pub const ENV: usize = 0;

    pub fn new() -> Self {
        let mut adsr = Adsr::new();
        adsr.set(0.005, 0.25, 0.0, 0.25); // plucky: fast attack, no sustain
        Self {
            ins: vec![Port::new(); 1],
            outs: vec![Port::new(); 1],
            adsrs: [adsr; PORT_MAX_CHANNELS],
        }
    }

    pub fn set_adsr(&mut self, attack: f32, decay: f32, sustain: f32, release: f32) {
        for adsr in self.adsrs.iter_mut() {
            adsr.set(attack, decay, sustain, release);
        }
    }
}

impl Default for Env {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for Env {
    fn process(&mut self, args: &ProcessArgs) {
        let channels = (self.ins[Self::GATE].channels() as usize).max(1);
        for c in 0..channels {
            let gate = self.ins[Self::GATE].get_voltage_channel(c) >= 1.0;
            self.adsrs[c].gate(gate);
            let level = self.adsrs[c].process(args.sample_time);
            self.outs[Self::ENV].set_voltage_channel(10.0 * level, c);
        }
        self.outs[Self::ENV].set_channels(channels as u8);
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

    fn args() -> ProcessArgs {
        ProcessArgs {
            sample_rate: 44100.0,
            sample_time: 1.0 / 44100.0,
            frame: 0,
        }
    }

    #[test]
    fn env_plucks_on_gate() {
        let mut e = Env::new();
        e.set_adsr(0.005, 0.1, 0.0, 0.1);

        // Hold the gate high ~20 ms: envelope should climb well above half.
        let mut peak = 0.0f32;
        for _ in 0..(44100 / 50) {
            e.ins[Env::GATE].set_voltage(10.0);
            e.process(&args());
            peak = peak.max(e.output(Env::ENV).get_voltage());
        }
        assert!(peak > 5.0, "envelope should rise above 5 V, peaked at {peak}");

        // Release: after ~0.5 s low it should fall back to ~0.
        for _ in 0..(44100 / 2) {
            e.ins[Env::GATE].set_voltage(0.0);
            e.process(&args());
        }
        assert!(e.output(Env::ENV).get_voltage() < 0.5);
    }

    #[test]
    fn env_is_polyphonic() {
        let mut e = Env::new();
        e.set_adsr(0.005, 0.1, 0.6, 0.1);
        // Two-voice gate: channel 0 held, channel 1 silent.
        e.ins[Env::GATE].channels = 2;
        e.ins[Env::GATE].voltages[0] = 10.0;
        e.ins[Env::GATE].voltages[1] = 0.0;

        for _ in 0..2000 {
            e.process(&args());
        }
        assert_eq!(e.output(Env::ENV).channels(), 2);
        assert!(e.output(Env::ENV).get_voltage_channel(0) > 4.0, "voice 0 should sound");
        assert!(e.output(Env::ENV).get_voltage_channel(1) < 0.5, "voice 1 should be silent");
    }
}
