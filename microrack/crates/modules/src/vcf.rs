//! Voltage-controlled filter: audio in + 1V/oct cutoff CV, LP/BP/HP out.

use microrack_dsp::{exp2, SvfX4, F32x4};
use microrack_engine::{Module, ParamInfo, Port, ProcessArgs, PORT_MAX_CHANNELS};

/// A polyphonic **SIMD** state-variable VCF: 16 channels as 4 × `SvfX4`. Cutoff
/// tracks the CV input at 1V/oct around a base frequency (a mono CV is broadcast
/// to all voices). Base cutoff and resonance are live params.
pub struct Vcf {
    ins: Vec<Port>,
    outs: Vec<Port>,
    svfs: [SvfX4; PORT_MAX_CHANNELS / 4],
    base_cutoff: f32,
    resonance: f32,
}

impl Vcf {
    /// Input port ids.
    pub const AUDIO: usize = 0;
    pub const CUTOFF_CV: usize = 1;
    /// Output port ids.
    pub const LP: usize = 0;
    pub const BP: usize = 1;
    pub const HP: usize = 2;

    /// Parameter ids.
    pub const P_CUTOFF: usize = 0;
    pub const P_RESONANCE: usize = 1;

    pub fn new() -> Self {
        Self {
            ins: vec![Port::new(); 2],
            outs: vec![Port::new(); 3],
            svfs: [SvfX4::new(); PORT_MAX_CHANNELS / 4],
            base_cutoff: 1000.0,
            resonance: 0.2,
        }
    }
}

impl Default for Vcf {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for Vcf {
    fn process(&mut self, args: &ProcessArgs) {
        let channels = (self.ins[Self::AUDIO].channels() as usize).max(1);
        let groups = channels.div_ceil(F32x4::LANES);
        let base_cutoff = F32x4::splat(self.base_cutoff);
        let resonance = F32x4::splat(self.resonance);

        let cv_mono = self.ins[Self::CUTOFF_CV].channels() <= 1;
        let cv_broadcast = self.ins[Self::CUTOFF_CV].get_voltage();

        for grp in 0..groups {
            let base = grp * F32x4::LANES;
            let audio = F32x4::from_array(core::array::from_fn(|lane| {
                let c = base + lane;
                if c < channels {
                    self.ins[Self::AUDIO].get_voltage_channel(c)
                } else {
                    0.0
                }
            }));
            let cv = F32x4::from_array(core::array::from_fn(|lane| {
                let c = base + lane;
                if c >= channels {
                    0.0
                } else if cv_mono {
                    cv_broadcast
                } else {
                    self.ins[Self::CUTOFF_CV].get_voltage_channel(c)
                }
            }));
            // cutoff = BASE * 2^cv, four lanes at once.
            let cutoff =
                (base_cutoff * exp2(cv)).clamp(F32x4::splat(20.0), F32x4::splat(20_000.0));

            self.svfs[grp].set(cutoff, resonance, args.sample_time);
            let out = self.svfs[grp].process(audio);
            let lp = out.lp.to_array();
            let bp = out.bp.to_array();
            let hp = out.hp.to_array();
            for lane in 0..F32x4::LANES {
                let c = base + lane;
                if c < channels {
                    self.outs[Self::LP].set_voltage_channel(lp[lane], c);
                    self.outs[Self::BP].set_voltage_channel(bp[lane], c);
                    self.outs[Self::HP].set_voltage_channel(hp[lane], c);
                }
            }
        }

        let ch = channels as u8;
        self.outs[Self::LP].set_channels(ch);
        self.outs[Self::BP].set_channels(ch);
        self.outs[Self::HP].set_channels(ch);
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
            Self::P_CUTOFF => self.base_cutoff,
            Self::P_RESONANCE => self.resonance,
            _ => 0.0,
        }
    }
    fn set_param(&mut self, id: usize, value: f32) {
        match id {
            Self::P_CUTOFF => self.base_cutoff = value.clamp(20.0, 20_000.0),
            Self::P_RESONANCE => self.resonance = value.clamp(0.0, 0.99),
            _ => {}
        }
    }
    fn param_info(&self, id: usize) -> ParamInfo {
        match id {
            Self::P_RESONANCE => ParamInfo::new("Resonance", 0.0, 0.99, 0.2),
            _ => ParamInfo::new("Cutoff", 20.0, 20_000.0, 1000.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vco::Vco;
    use microrack_engine::{Cable, Engine, Graph};

    #[test]
    fn vcf_filters_a_cabled_vco() {
        let mut g = Graph::new();
        let vco = g.add_module(Box::new(Vco::new()));
        let vcf = g.add_module(Box::new(Vcf::new()));
        g.add_cable(Cable {
            out_module: vco,
            out_port: Vco::SAW,
            in_module: vcf,
            in_port: Vcf::AUDIO,
        });
        let mut eng = Engine::new(g, 1);
        eng.set_sample_rate(44100.0);

        let mut samples = Vec::new();
        for _ in 0..4410 {
            eng.step_block(1);
            samples.push(eng.read_output(vcf, Vcf::LP).get_voltage());
        }

        let max = samples.iter().cloned().fold(f32::MIN, f32::max);
        let min = samples.iter().cloned().fold(f32::MAX, f32::min);
        assert!(max != min, "filtered output should vary over time");
        assert!(max < 6.0 && min > -6.0, "filtered output should stay bounded, [{min}, {max}]");
    }
}
