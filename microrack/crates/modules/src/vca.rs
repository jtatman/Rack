//! VCA: amplitude controlled by CV (10 V = unity gain). Lets envelopes and
//! random CV shape dynamics.

use microrack_engine::{Module, Port, ProcessArgs};

/// Voltage-controlled amplifier. `OUT = AUDIO * clamp(CV / 10, 0, 1)`, per voice.
/// A mono CV is broadcast to all audio channels.
pub struct Vca {
    ins: Vec<Port>,
    outs: Vec<Port>,
}

impl Vca {
    /// Input port ids.
    pub const AUDIO: usize = 0;
    pub const CV: usize = 1;
    /// Output port id.
    pub const OUT: usize = 0;

    pub fn new() -> Self {
        Self {
            ins: vec![Port::new(); 2],
            outs: vec![Port::new(); 1],
        }
    }
}

impl Default for Vca {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for Vca {
    fn process(&mut self, _args: &ProcessArgs) {
        let channels = (self.ins[Self::AUDIO].channels() as usize).max(1);
        let cv_mono = self.ins[Self::CV].channels() <= 1;

        for c in 0..channels {
            let audio = self.ins[Self::AUDIO].get_voltage_channel(c);
            let cv = if cv_mono {
                self.ins[Self::CV].get_voltage()
            } else {
                self.ins[Self::CV].get_voltage_channel(c)
            };
            let gain = (cv / 10.0).clamp(0.0, 1.0);
            self.outs[Self::OUT].set_voltage_channel(audio * gain, c);
        }
        self.outs[Self::OUT].set_channels(channels as u8);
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
    fn unity_cv_passes_signal() {
        let mut vca = Vca::new();
        vca.ins[Vca::AUDIO].set_voltage(5.0);
        vca.ins[Vca::CV].set_voltage(10.0);
        vca.process(&args());
        assert!((vca.output(Vca::OUT).get_voltage() - 5.0).abs() < 1e-4);
    }

    #[test]
    fn zero_cv_silences_signal() {
        let mut vca = Vca::new();
        vca.ins[Vca::AUDIO].set_voltage(5.0);
        vca.ins[Vca::CV].set_voltage(0.0);
        vca.process(&args());
        assert!(vca.output(Vca::OUT).get_voltage().abs() < 1e-4);
    }

    #[test]
    fn half_cv_halves_signal() {
        let mut vca = Vca::new();
        vca.ins[Vca::AUDIO].set_voltage(4.0);
        vca.ins[Vca::CV].set_voltage(5.0);
        vca.process(&args());
        assert!((vca.output(Vca::OUT).get_voltage() - 2.0).abs() < 1e-4);
    }
}
