//! microrack-dsp — the DSP primitive library for the micro-clone.
//!
//! Mirrors the pattern learned from ESeries/Fundamental and Bogaudio (see
//! `bd memories osc-cv-fundamentals-for-microclone`): a small library of
//! primitives (phase accumulator, band-limited oscillator, filters, envelope,
//! noise) that modules wrap thinly. Pure `std`, no external dependencies.
//!
//! Scalar for now (one voice at a time). The natural next step for the Pi
//! target is SIMD polyphony (process 4 voices per lane via `std::simd` or the
//! `wide` crate), exactly as VCV's VCO does with `simd::float_4`.

pub mod envelope;
pub mod filter;
pub mod midi;
pub mod noise;
pub mod oscillator;
pub mod phasor;
pub mod quantizer;
pub mod simd;

pub use envelope::{Adsr, Stage};
pub use filter::{OnePole, Svf, SvfOut, SvfOutX4, SvfX4};
pub use midi::{MidiMessage, MidiVoice, PolyMidiVoice};
pub use noise::{SampleHold, WhiteNoise};
pub use oscillator::{Oscillator, OscillatorX4};
pub use phasor::Phasor;
pub use quantizer::Quantizer;
pub use simd::{exp2, sin_2pi, tan_0_halfpi, F32x4};

/// Middle C in Hz — the 0 V reference for 1V/octave, matching VCV's `dsp::FREQ_C4`.
pub const FREQ_C4: f32 = 261.6256;

/// Convert a 1V/octave control voltage to frequency in Hz: `FREQ_C4 * 2^volts`.
pub fn v_oct_to_freq(volts: f32) -> f32 {
    FREQ_C4 * 2f32.powf(volts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v_oct_maps_octaves() {
        assert!((v_oct_to_freq(0.0) - FREQ_C4).abs() < 1e-3);
        assert!((v_oct_to_freq(1.0) - 2.0 * FREQ_C4).abs() < 1e-2);
        assert!((v_oct_to_freq(-1.0) - 0.5 * FREQ_C4).abs() < 1e-2);
    }
}
