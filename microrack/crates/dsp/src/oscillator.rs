//! Band-limited oscillator (sine / saw / square) using PolyBLEP.
//!
//! PolyBLEP is the compact, table-free anti-aliasing method — a good fit for a
//! small CPU target. It rounds off the hard steps of the naive saw/square so
//! they don't alias, using the phase increment (`delta`) as the transition
//! width. (VCV's VCO uses MinBLEP + lookup tables for a touch more quality at
//! higher cost; PolyBLEP is the pragmatic micro choice.)

use crate::phasor::Phasor;
use crate::simd::{sin_2pi, F32x4};
use core::f32::consts::TAU;

/// PolyBLEP residual at normalised phase `t` for a step of width `dt`.
fn poly_blep(t: f32, dt: f32) -> f32 {
    if dt <= 0.0 {
        return 0.0;
    }
    if t < dt {
        let x = t / dt;
        x + x - x * x - 1.0
    } else if t > 1.0 - dt {
        let x = (t - 1.0) / dt;
        x * x + x + x + 1.0
    } else {
        0.0
    }
}

/// A single-voice oscillator. Call [`set_freq`](Self::set_freq) then
/// [`process`](Self::process) once per sample; read waveforms afterwards.
#[derive(Clone, Debug)]
pub struct Oscillator {
    phasor: Phasor,
    freq: f32,
}

impl Oscillator {
    pub fn new() -> Self {
        Self {
            phasor: Phasor::new(),
            freq: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.phasor.reset();
    }

    pub fn set_freq(&mut self, freq: f32) {
        self.freq = freq;
    }

    pub fn freq(&self) -> f32 {
        self.freq
    }

    pub fn phase(&self) -> f32 {
        self.phasor.phase
    }

    /// Advance the oscillator by one sample of `dt` seconds.
    pub fn process(&mut self, dt: f32) {
        self.phasor.advance(self.freq, dt);
    }

    /// Pure sine, no band-limiting needed, range `[-1, 1]`.
    pub fn sine(&self) -> f32 {
        (TAU * self.phasor.phase).sin()
    }

    /// Band-limited sawtooth, range ~`[-1, 1]`.
    pub fn saw(&self) -> f32 {
        let t = self.phasor.phase;
        let dt = self.phasor.delta.abs();
        (2.0 * t - 1.0) - poly_blep(t, dt)
    }

    /// Band-limited square (50% duty), range ~`[-1, 1]`.
    pub fn square(&self) -> f32 {
        let t = self.phasor.phase;
        let dt = self.phasor.delta.abs();
        let mut v = if t < 0.5 { 1.0 } else { -1.0 };
        v += poly_blep(t, dt);
        let mut t2 = t + 0.5;
        if t2 >= 1.0 {
            t2 -= 1.0;
        }
        v -= poly_blep(t2, dt);
        v
    }
}

impl Default for Oscillator {
    fn default() -> Self {
        Self::new()
    }
}

/// Vectorized PolyBLEP residual for a 4-lane step. Branch-free via boolean
/// masks; a lane with `dt == 0` divides to ±inf but is masked off, so the pick
/// never yields NaN.
fn poly_blep_x4(t: F32x4, dt: F32x4) -> F32x4 {
    let one = F32x4::splat(1.0);
    let zero = F32x4::splat(0.0);
    // t < dt
    let a_x = t / dt;
    let a = a_x + a_x - a_x * a_x - one;
    // t > 1 - dt
    let b_x = (t - one) / dt;
    let b = b_x * b_x + b_x + b_x + one;
    let res = t.lt(dt).select(a, zero);
    t.gt(one - dt).select(b, res)
}

/// Four-voice SIMD oscillator — the polyphonic workhorse. Identical waveforms to
/// [`Oscillator`], computed for 4 voices at once (one `F32x4` instead of four
/// scalars). A 16-voice VCO is then just 4 of these.
#[derive(Clone, Copy, Debug)]
pub struct OscillatorX4 {
    phase: F32x4,
    delta: F32x4,
    freq: F32x4,
}

impl OscillatorX4 {
    pub fn new() -> Self {
        Self {
            phase: F32x4::splat(0.0),
            delta: F32x4::splat(0.0),
            freq: F32x4::splat(0.0),
        }
    }

    pub fn set_freq(&mut self, freq: F32x4) {
        self.freq = freq;
    }

    pub fn process(&mut self, dt: f32) {
        self.delta = (self.freq * F32x4::splat(dt)).clamp(F32x4::splat(-0.5), F32x4::splat(0.5));
        self.phase = self.phase + self.delta;
        self.phase = self.phase - self.phase.floor();
    }

    pub fn sine(&self) -> F32x4 {
        sin_2pi(self.phase)
    }

    pub fn saw(&self) -> F32x4 {
        let t = self.phase;
        let dt = self.delta.abs();
        (F32x4::splat(2.0) * t - F32x4::splat(1.0)) - poly_blep_x4(t, dt)
    }

    pub fn square(&self) -> F32x4 {
        let t = self.phase;
        let dt = self.delta.abs();
        let base = t
            .lt(F32x4::splat(0.5))
            .select(F32x4::splat(1.0), F32x4::splat(-1.0));
        let b1 = poly_blep_x4(t, dt);
        let t2 = t + F32x4::splat(0.5);
        let t2 = t2 - t2.floor();
        let b2 = poly_blep_x4(t2, dt);
        base + b1 - b2
    }
}

impl Default for OscillatorX4 {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count_rising_zero_crossings<F: Fn(&Oscillator) -> f32>(freq: f32, secs: f32, f: F) -> f32 {
        let sr = 48000.0;
        let dt = 1.0 / sr;
        let n = (sr * secs) as usize;
        let mut o = Oscillator::new();
        o.set_freq(freq);
        let mut prev = 0.0;
        let mut crossings = 0;
        for i in 0..n {
            o.process(dt);
            let s = f(&o);
            if i > 0 && prev <= 0.0 && s > 0.0 {
                crossings += 1;
            }
            prev = s;
        }
        crossings as f32 / secs
    }

    #[test]
    fn sine_hits_target_frequency() {
        let hz = count_rising_zero_crossings(440.0, 1.0, |o| o.sine());
        assert!((hz - 440.0).abs() < 2.0, "sine freq {hz}");
    }

    #[test]
    fn saw_hits_target_frequency_and_is_bounded() {
        let sr = 48000.0;
        let dt = 1.0 / sr;
        let mut o = Oscillator::new();
        o.set_freq(220.0);
        let mut min = f32::MAX;
        let mut max = f32::MIN;
        for _ in 0..48000 {
            o.process(dt);
            let s = o.saw();
            min = min.min(s);
            max = max.max(s);
        }
        // PolyBLEP can overshoot slightly; allow a small margin.
        assert!(max <= 1.2 && min >= -1.2, "saw range [{min}, {max}]");
        assert!(max > 0.8 && min < -0.8, "saw should span most of [-1,1]");
    }

    #[test]
    fn square_is_bipolar() {
        let hz = count_rising_zero_crossings(330.0, 1.0, |o| o.square());
        assert!((hz - 330.0).abs() < 2.0, "square freq {hz}");
    }

    #[test]
    fn simd_oscillator_lanes_match_scalar() {
        // Four voices at different frequencies in one OscillatorX4 must track
        // four independent scalar oscillators lane-for-lane.
        let dt = 1.0 / 48000.0;
        let freqs = [110.0, 220.0, 440.0, 880.0];
        let mut sx = OscillatorX4::new();
        sx.set_freq(F32x4::from_array(freqs));
        let mut scal: Vec<Oscillator> = freqs
            .iter()
            .map(|&f| {
                let mut o = Oscillator::new();
                o.set_freq(f);
                o
            })
            .collect();

        for _ in 0..2000 {
            sx.process(dt);
            for o in scal.iter_mut() {
                o.process(dt);
            }
            let s_sine = sx.sine().to_array();
            let s_saw = sx.saw().to_array();
            let s_sq = sx.square().to_array();
            for lane in 0..4 {
                assert!((s_sine[lane] - scal[lane].sine()).abs() < 0.02, "sine lane {lane}");
                assert!((s_saw[lane] - scal[lane].saw()).abs() < 0.02, "saw lane {lane}");
                assert!((s_sq[lane] - scal[lane].square()).abs() < 0.05, "square lane {lane}");
            }
        }
    }
}
