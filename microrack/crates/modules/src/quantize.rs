//! Quantize: snap a polyphonic 1V/oct pitch CV to a scale. Root and scale are
//! live params — the scale is an enumerated param (the kind a context menu lists).

use microrack_dsp::Quantizer;
use microrack_engine::{Module, ParamInfo, Port, ProcessArgs};

/// Scale options, indexed by the `Scale` param.
pub const SCALES: &[&str] = &["Chromatic", "Major", "Minor", "Min Pent", "Maj Pent"];
/// Root-note labels, indexed by the `Root` param.
pub const ROOTS: &[&str] = &[
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

fn build(root: u8, scale: usize) -> Quantizer {
    match scale {
        1 => Quantizer::major(root),
        2 => Quantizer::minor(root),
        3 => Quantizer::minor_pentatonic(root),
        4 => Quantizer::major_pentatonic(root),
        _ => Quantizer::chromatic(),
    }
}

/// Polyphonic pitch quantizer with Root + Scale params.
pub struct Quantize {
    ins: Vec<Port>,
    outs: Vec<Port>,
    root: u8,
    scale: usize,
    quantizer: Quantizer,
}

impl Quantize {
    /// Input / output port ids.
    pub const IN: usize = 0;
    pub const OUT: usize = 0;
    /// Parameter ids.
    pub const P_ROOT: usize = 0;
    pub const P_SCALE: usize = 1;

    pub fn new() -> Self {
        Self {
            ins: vec![Port::new(); 1],
            outs: vec![Port::new(); 1],
            root: 0,
            scale: 0,
            quantizer: build(0, 0),
        }
    }

    /// Root note, 0 = C .. 11 = B.
    pub fn set_root(&mut self, root: u8) {
        self.root = root % 12;
        self.quantizer = build(self.root, self.scale);
    }

    /// Scale index into [`SCALES`].
    pub fn set_scale(&mut self, scale: usize) {
        self.scale = scale.min(SCALES.len() - 1);
        self.quantizer = build(self.root, self.scale);
    }
}

impl Default for Quantize {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for Quantize {
    fn process(&mut self, _args: &ProcessArgs) {
        let channels = (self.ins[Self::IN].channels() as usize).max(1);
        for c in 0..channels {
            let v = self.ins[Self::IN].get_voltage_channel(c);
            self.outs[Self::OUT].set_voltage_channel(self.quantizer.quantize(v), c);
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

    fn num_params(&self) -> usize {
        2
    }
    fn param(&self, id: usize) -> f32 {
        match id {
            Self::P_ROOT => self.root as f32,
            Self::P_SCALE => self.scale as f32,
            _ => 0.0,
        }
    }
    fn set_param(&mut self, id: usize, value: f32) {
        match id {
            Self::P_ROOT => self.set_root(value.round().clamp(0.0, 11.0) as u8),
            Self::P_SCALE => self.set_scale(value.round().max(0.0) as usize),
            _ => {}
        }
    }
    fn param_info(&self, id: usize) -> ParamInfo {
        match id {
            Self::P_ROOT => ParamInfo::enumerated("Root", ROOTS, 0.0),
            _ => ParamInfo::enumerated("Scale", SCALES, 0.0),
        }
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
    fn quantizes_poly_input_to_scale() {
        let mut q = Quantize::new();
        q.set_scale(1); // C major
        q.ins[Quantize::IN].channels = 2;
        q.ins[Quantize::IN].voltages[0] = 1.0 / 12.0; // C# -> C
        q.ins[Quantize::IN].voltages[1] = 2.0 / 12.0; // D stays
        q.process(&args());
        assert!(q.output(Quantize::OUT).get_voltage_channel(0).abs() < 1e-6);
        assert!((q.output(Quantize::OUT).get_voltage_channel(1) - 2.0 / 12.0).abs() < 1e-6);
        assert_eq!(q.output(Quantize::OUT).channels(), 2);
    }

    #[test]
    fn scale_param_changes_the_snapping() {
        let mut q = Quantize::new(); // chromatic by default
        q.ins[Quantize::IN].channels = 1;
        q.ins[Quantize::IN].voltages[0] = 1.0 / 12.0; // C#

        // Chromatic: C# stays.
        q.process(&args());
        assert!((q.output(Quantize::OUT).get_voltage() - 1.0 / 12.0).abs() < 1e-6);

        // Switch to C major via the param: C# now snaps to C.
        q.set_param(Quantize::P_SCALE, 1.0);
        q.process(&args());
        assert!(q.output(Quantize::OUT).get_voltage().abs() < 1e-6);
    }
}
