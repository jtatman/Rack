//! Filters: a one-pole LP/HP and a state-variable filter (the VCF workhorse).

use crate::simd::{tan_0_halfpi, F32x4};
use core::f32::consts::PI;

/// One-pole smoothing filter. Cheap; good for CV smoothing and gentle tone.
#[derive(Clone, Debug)]
pub struct OnePole {
    a: f32, // feedback coefficient in [0, 1)
    z: f32, // state
}

impl OnePole {
    pub fn new() -> Self {
        Self { a: 0.0, z: 0.0 }
    }

    pub fn reset(&mut self) {
        self.z = 0.0;
    }

    pub fn set_cutoff(&mut self, cutoff: f32, dt: f32) {
        let fc = cutoff.max(0.0);
        self.a = (-2.0 * PI * fc * dt).exp().clamp(0.0, 1.0);
    }

    pub fn lowpass(&mut self, input: f32) -> f32 {
        self.z = input * (1.0 - self.a) + self.z * self.a;
        self.z
    }

    pub fn highpass(&mut self, input: f32) -> f32 {
        input - self.lowpass(input)
    }
}

impl Default for OnePole {
    fn default() -> Self {
        Self::new()
    }
}

/// Simultaneous low/band/high-pass outputs of the [`Svf`].
#[derive(Clone, Copy, Debug)]
pub struct SvfOut {
    pub lp: f32,
    pub bp: f32,
    pub hp: f32,
}

/// Topology-preserving (TPT) state-variable filter — the Zavalishin/Cytomic
/// design. Stable across the whole cutoff range, resonant, and cheap: the
/// natural VCF for the micro-clone.
#[derive(Clone, Debug)]
pub struct Svf {
    ic1eq: f32,
    ic2eq: f32,
    g: f32,
    k: f32,
}

impl Svf {
    pub fn new() -> Self {
        Self {
            ic1eq: 0.0,
            ic2eq: 0.0,
            g: 0.0,
            k: 2.0,
        }
    }

    pub fn reset(&mut self) {
        self.ic1eq = 0.0;
        self.ic2eq = 0.0;
    }

    /// `resonance` 0..1 maps to `k = 1/Q` from 2 (Q=0.5, flat) up to high Q.
    pub fn set(&mut self, cutoff: f32, resonance: f32, dt: f32) {
        let nyquist = 0.49 / dt;
        let fc = cutoff.clamp(1.0, nyquist);
        self.g = (PI * fc * dt).tan();
        let res = resonance.clamp(0.0, 0.99);
        self.k = 2.0 - 1.98 * res;
    }

    pub fn process(&mut self, v0: f32) -> SvfOut {
        let a1 = 1.0 / (1.0 + self.g * (self.g + self.k));
        let a2 = self.g * a1;
        let a3 = self.g * a2;
        let v3 = v0 - self.ic2eq;
        let v1 = a1 * self.ic1eq + a2 * v3;
        let v2 = self.ic2eq + a2 * self.ic1eq + a3 * v3;
        self.ic1eq = 2.0 * v1 - self.ic1eq;
        self.ic2eq = 2.0 * v2 - self.ic2eq;
        SvfOut {
            lp: v2,
            bp: v1,
            hp: v0 - self.k * v1 - v2,
        }
    }
}

impl Default for Svf {
    fn default() -> Self {
        Self::new()
    }
}

/// Simultaneous LP/BP/HP for four voices (the SIMD [`SvfOut`]).
#[derive(Clone, Copy, Debug)]
pub struct SvfOutX4 {
    pub lp: F32x4,
    pub bp: F32x4,
    pub hp: F32x4,
}

/// Four-voice TPT state-variable filter — the SIMD [`Svf`]. Uses the vectorized
/// `tan` for its `g` coefficient, so a whole polyphonic voice (VCO → VCF) runs
/// 4 lanes wide.
#[derive(Clone, Copy, Debug)]
pub struct SvfX4 {
    ic1eq: F32x4,
    ic2eq: F32x4,
    g: F32x4,
    k: F32x4,
}

impl SvfX4 {
    pub fn new() -> Self {
        Self {
            ic1eq: F32x4::splat(0.0),
            ic2eq: F32x4::splat(0.0),
            g: F32x4::splat(0.0),
            k: F32x4::splat(2.0),
        }
    }

    pub fn reset(&mut self) {
        self.ic1eq = F32x4::splat(0.0);
        self.ic2eq = F32x4::splat(0.0);
    }

    /// Per-lane cutoff and resonance. `resonance` 0..1 → `k = 1/Q`.
    pub fn set(&mut self, cutoff: F32x4, resonance: F32x4, dt: f32) {
        let nyquist = F32x4::splat(0.49 / dt);
        let fc = cutoff.clamp(F32x4::splat(1.0), nyquist);
        self.g = tan_0_halfpi(F32x4::splat(PI) * fc * F32x4::splat(dt));
        let res = resonance.clamp(F32x4::splat(0.0), F32x4::splat(0.99));
        self.k = F32x4::splat(2.0) - F32x4::splat(1.98) * res;
    }

    pub fn process(&mut self, v0: F32x4) -> SvfOutX4 {
        let one = F32x4::splat(1.0);
        let two = F32x4::splat(2.0);
        let a1 = one / (one + self.g * (self.g + self.k));
        let a2 = self.g * a1;
        let a3 = self.g * a2;
        let v3 = v0 - self.ic2eq;
        let v1 = a1 * self.ic1eq + a2 * v3;
        let v2 = self.ic2eq + a2 * self.ic1eq + a3 * v3;
        self.ic1eq = two * v1 - self.ic1eq;
        self.ic2eq = two * v2 - self.ic2eq;
        SvfOutX4 {
            lp: v2,
            bp: v1,
            hp: v0 - self.k * v1 - v2,
        }
    }
}

impl Default for SvfX4 {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn svf_lowpass_passes_dc() {
        let dt = 1.0 / 48000.0;
        let mut f = Svf::new();
        f.set(1000.0, 0.0, dt);
        let mut lp = 0.0;
        for _ in 0..4000 {
            lp = f.process(1.0).lp;
        }
        assert!((lp - 1.0).abs() < 0.05, "DC should pass, lp = {lp}");
    }

    #[test]
    fn svf_lowpass_blocks_nyquist() {
        let dt = 1.0 / 48000.0;
        let mut f = Svf::new();
        f.set(1000.0, 0.0, dt);
        let mut peak = 0.0f32;
        for i in 0..4000 {
            let x = if i % 2 == 0 { 1.0 } else { -1.0 }; // ~Nyquist
            let o = f.process(x).lp;
            if i > 2000 {
                peak = peak.max(o.abs());
            }
        }
        assert!(peak < 0.2, "Nyquist should be attenuated, peak = {peak}");
    }

    #[test]
    fn onepole_lowpass_passes_dc() {
        let dt = 1.0 / 48000.0;
        let mut f = OnePole::new();
        f.set_cutoff(500.0, dt);
        let mut y = 0.0;
        for _ in 0..4000 {
            y = f.lowpass(1.0);
        }
        assert!((y - 1.0).abs() < 0.05, "DC should pass, y = {y}");
    }

    #[test]
    fn svf_x4_lanes_are_independent_lowpass() {
        let dt = 1.0 / 48000.0;
        let mut f = SvfX4::new();
        f.set(
            F32x4::from_array([200.0, 1000.0, 4000.0, 8000.0]),
            F32x4::splat(0.0),
            dt,
        );
        // DC passes on every lane.
        let mut lp = F32x4::splat(0.0);
        for _ in 0..8000 {
            lp = f.process(F32x4::splat(1.0)).lp;
        }
        for lane in 0..4 {
            assert!((lp.lane(lane) - 1.0).abs() < 0.05, "lane {lane} DC lp = {}", lp.lane(lane));
        }
        // Nyquist is blocked on every lane.
        f.reset();
        let mut peak = [0f32; 4];
        for i in 0..8000 {
            let x = if i % 2 == 0 {
                F32x4::splat(1.0)
            } else {
                F32x4::splat(-1.0)
            };
            let o = f.process(x).lp;
            if i > 4000 {
                for (l, p) in peak.iter_mut().enumerate() {
                    *p = p.max(o.lane(l).abs());
                }
            }
        }
        for (l, p) in peak.iter().enumerate() {
            assert!(*p < 0.3, "lane {l} Nyquist not blocked: {p}");
        }
    }

    #[test]
    fn svf_x4_matches_scalar() {
        let dt = 1.0 / 48000.0;
        let mut sx = SvfX4::new();
        sx.set(F32x4::splat(1200.0), F32x4::splat(0.3), dt);
        let mut sc = Svf::new();
        sc.set(1200.0, 0.3, dt);

        let (mut sum_d, mut sum_s, mut ph) = (0.0f32, 0.0f32, 0.0f32);
        for _ in 0..8000 {
            ph += 220.0 * dt;
            ph -= ph.floor();
            let x = 2.0 * ph - 1.0; // 220 Hz saw
            let a = sx.process(F32x4::splat(x)).lp.lane(0);
            let b = sc.process(x).lp;
            sum_d += (a - b) * (a - b);
            sum_s += b * b;
        }
        let rel = (sum_d / sum_s).sqrt();
        assert!(rel < 0.02, "SIMD SVF should track scalar within 2%, rel diff {rel}");
    }
}
