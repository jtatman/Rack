//! Mix: sum all channels of a polyphonic input down to a mono output, with a
//! gain for headroom. Used to collapse the poly voices into the master out.

use microrack_engine::{Module, Port, ProcessArgs};

/// Polyphonic → mono summing mixer. `OUT = gain · Σ IN[c]`.
pub struct Mix {
    ins: Vec<Port>,
    outs: Vec<Port>,
    gain: f32,
}

impl Mix {
    /// Input / output port ids.
    pub const IN: usize = 0;
    pub const OUT: usize = 0;

    pub fn new() -> Self {
        Self {
            ins: vec![Port::new(); 1],
            outs: vec![Port::new(); 1],
            gain: 1.0,
        }
    }

    /// Output gain (headroom for many voices).
    pub fn set_gain(&mut self, gain: f32) {
        self.gain = gain;
    }
}

impl Default for Mix {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for Mix {
    fn process(&mut self, _args: &ProcessArgs) {
        let channels = self.ins[Self::IN].channels() as usize;
        let mut sum = 0.0;
        for c in 0..channels {
            sum += self.ins[Self::IN].get_voltage_channel(c);
        }
        self.outs[Self::OUT].set_voltage(sum * self.gain);
        self.outs[Self::OUT].set_channels(1);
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
    fn sums_polyphonic_channels() {
        let mut m = Mix::new();
        m.ins[Mix::IN].channels = 3;
        m.ins[Mix::IN].voltages[0] = 1.0;
        m.ins[Mix::IN].voltages[1] = 2.0;
        m.ins[Mix::IN].voltages[2] = 3.0;

        let args = ProcessArgs {
            sample_rate: 44100.0,
            sample_time: 1.0 / 44100.0,
            frame: 0,
        };
        m.process(&args);
        assert!((m.output(Mix::OUT).get_voltage() - 6.0).abs() < 1e-5);
        assert_eq!(m.output(Mix::OUT).channels(), 1);
    }
}
