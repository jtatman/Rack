//! A tiny 4-wide SIMD float, `F32x4`, plus vectorized `exp2`/`sin_2pi`.
//!
//! Stable Rust has no `std::simd`, so — exactly like VCV's own `simd::float_4`
//! wrapper around `__m128` — we define our own 4-lane type over `[f32; 4]`.
//! Element-wise ops on a fixed 4-array auto-vectorize to SSE/NEON at `-O3`, so
//! this stays zero-dependency while giving the compiler packed math to emit.
//!
//! The point: a 16-voice polyphonic oscillator costs 4 `F32x4` ops instead of
//! 16 scalar ones — the key CPU win for the Raspberry Pi target.

use core::ops::{Add, Div, Mul, Neg, Sub};

/// Four lanes of `f32`, 16-byte aligned.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C, align(16))]
pub struct F32x4(pub [f32; 4]);

/// A per-lane boolean mask (result of a comparison).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mask([bool; 4]);

impl Mask {
    /// Pick `a` where the lane is true, else `b`. A boolean pick (not an
    /// arithmetic blend), so a masked-off `inf`/`NaN` lane never leaks out.
    pub fn select(self, a: F32x4, b: F32x4) -> F32x4 {
        F32x4(core::array::from_fn(|i| if self.0[i] { a.0[i] } else { b.0[i] }))
    }

    pub fn to_array(self) -> [bool; 4] {
        self.0
    }
}

impl F32x4 {
    pub const LANES: usize = 4;

    pub fn splat(v: f32) -> Self {
        Self([v; 4])
    }
    pub fn new(a: f32, b: f32, c: f32, d: f32) -> Self {
        Self([a, b, c, d])
    }
    pub fn from_array(a: [f32; 4]) -> Self {
        Self(a)
    }
    pub fn to_array(self) -> [f32; 4] {
        self.0
    }
    pub fn lane(self, i: usize) -> f32 {
        self.0[i]
    }

    pub fn floor(self) -> Self {
        Self(core::array::from_fn(|i| self.0[i].floor()))
    }
    pub fn abs(self) -> Self {
        Self(core::array::from_fn(|i| self.0[i].abs()))
    }
    pub fn min(self, o: Self) -> Self {
        Self(core::array::from_fn(|i| self.0[i].min(o.0[i])))
    }
    pub fn max(self, o: Self) -> Self {
        Self(core::array::from_fn(|i| self.0[i].max(o.0[i])))
    }
    pub fn clamp(self, lo: Self, hi: Self) -> Self {
        self.max(lo).min(hi)
    }
    pub fn lt(self, o: Self) -> Mask {
        Mask(core::array::from_fn(|i| self.0[i] < o.0[i]))
    }
    pub fn gt(self, o: Self) -> Mask {
        Mask(core::array::from_fn(|i| self.0[i] > o.0[i]))
    }
}

impl Add for F32x4 {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self(core::array::from_fn(|i| self.0[i] + o.0[i]))
    }
}
impl Sub for F32x4 {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self(core::array::from_fn(|i| self.0[i] - o.0[i]))
    }
}
impl Mul for F32x4 {
    type Output = Self;
    fn mul(self, o: Self) -> Self {
        Self(core::array::from_fn(|i| self.0[i] * o.0[i]))
    }
}
impl Div for F32x4 {
    type Output = Self;
    fn div(self, o: Self) -> Self {
        Self(core::array::from_fn(|i| self.0[i] / o.0[i]))
    }
}
impl Neg for F32x4 {
    type Output = Self;
    fn neg(self) -> Self {
        Self(core::array::from_fn(|i| -self.0[i]))
    }
}

/// Vectorized `2^x`. Exact integer part via float-exponent bit construction,
/// fractional part via a degree-6 Taylor expansion of `exp(xf·ln2)` — accurate
/// to well under a cent for pitch. All four lanes compute in parallel.
pub fn exp2(x: F32x4) -> F32x4 {
    let x = x.clamp(F32x4::splat(-126.0), F32x4::splat(126.0));
    let xi = x.floor();
    let xf = x - xi;

    // 2^xf ≈ Horner of Taylor coefficients (ln2^k / k!).
    let poly = F32x4::splat(1.0)
        + xf * (F32x4::splat(0.6931472)
            + xf * (F32x4::splat(0.2402265)
                + xf * (F32x4::splat(0.0555041)
                    + xf * (F32x4::splat(0.0096181)
                        + xf * (F32x4::splat(0.0013333) + xf * F32x4::splat(0.0001540))))));

    // 2^xi by writing the IEEE-754 exponent field directly.
    let two_i = F32x4(core::array::from_fn(|i| {
        let e = (xi.0[i] as i32 + 127) << 23;
        f32::from_bits(e as u32)
    }));

    two_i * poly
}

/// Vectorized `sin(2π·p)` for `p` in `[0, 1)` — the Padé approximant used by
/// VCV's VCO (accurate to ~1e-3, ample for audio).
pub fn sin_2pi(p: F32x4) -> F32x4 {
    let x = p - F32x4::splat(0.5);
    let x2 = x * x;
    let x3 = x2 * x;
    let x5 = x3 * x2;
    let num = F32x4::splat(-6.283185307) * x + F32x4::splat(33.19863968) * x3
        - F32x4::splat(32.44191367) * x5;
    let den =
        F32x4::splat(1.0) + F32x4::splat(1.296008659) * x2 + F32x4::splat(0.7028072946) * (x2 * x2);
    num / den
}

/// `sin(x)` for `x` in `[0, π/4]` (Taylor, ~1e-6 there).
fn sin_poly(x: F32x4) -> F32x4 {
    let x2 = x * x;
    x * (F32x4::splat(1.0)
        + x2 * (F32x4::splat(-1.0 / 6.0)
            + x2 * (F32x4::splat(1.0 / 120.0) + x2 * F32x4::splat(-1.0 / 5040.0))))
}

/// `cos(x)` for `x` in `[0, π/4]` (Taylor, ~1e-6 there).
fn cos_poly(x: F32x4) -> F32x4 {
    let x2 = x * x;
    F32x4::splat(1.0)
        + x2 * (F32x4::splat(-0.5)
            + x2 * (F32x4::splat(1.0 / 24.0) + x2 * F32x4::splat(-1.0 / 720.0)))
}

/// Vectorized `tan(x)` for `x` in `[0, π/2)` — what a state-variable filter needs
/// for `g = tan(π·fc·dt)`. Range-reduced to `[0, π/4]` via `tan(x) = cot(π/2 − x)`
/// so accuracy holds and the near-π/2 blow-up falls out as `cos/sin` of a small
/// angle (large but finite) with no division by a tiny cosine.
pub fn tan_0_halfpi(x: F32x4) -> F32x4 {
    let hi = x.gt(F32x4::splat(core::f32::consts::FRAC_PI_4));
    let y = hi.select(F32x4::splat(core::f32::consts::FRAC_PI_2) - x, x); // y in [0, π/4]
    let s = sin_poly(y);
    let c = cos_poly(y);
    // x ≤ π/4: tan = s/c ;  x > π/4: tan = cot(y) = c/s
    hi.select(c / s, s / c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arithmetic_is_lanewise() {
        let a = F32x4::new(1.0, 2.0, 3.0, 4.0);
        let b = F32x4::splat(2.0);
        assert_eq!((a + b).to_array(), [3.0, 4.0, 5.0, 6.0]);
        assert_eq!((a * b).to_array(), [2.0, 4.0, 6.0, 8.0]);
        assert_eq!((a - b).to_array(), [-1.0, 0.0, 1.0, 2.0]);
    }

    #[test]
    fn select_is_a_boolean_pick() {
        let a = F32x4::new(f32::INFINITY, 1.0, 2.0, 3.0);
        let b = F32x4::splat(9.0);
        // Lane 0 of `a` is inf but masked off -> must not poison the result.
        let m = F32x4::new(0.0, 5.0, 0.0, 5.0).gt(F32x4::splat(1.0));
        assert_eq!(m.select(a, b).to_array(), [9.0, 1.0, 9.0, 3.0]);
    }

    #[test]
    fn exp2_matches_powf() {
        for &v in &[-2.0f32, -1.0, -0.3, 0.0, 0.25, 0.5, 1.0, 2.0, 3.7] {
            let got = exp2(F32x4::splat(v)).lane(0);
            let want = 2f32.powf(v);
            let cents = 1200.0 * (got / want).log2().abs();
            assert!(cents < 1.0, "2^{v}: got {got}, want {want} ({cents} cents off)");
        }
    }

    #[test]
    fn sin_2pi_matches_sin() {
        for i in 0..100 {
            let p = i as f32 / 100.0;
            let got = sin_2pi(F32x4::splat(p)).lane(0);
            let want = (core::f32::consts::TAU * p).sin();
            assert!((got - want).abs() < 0.01, "sin_2pi({p}): got {got}, want {want}");
        }
    }

    #[test]
    fn tan_matches_std_up_to_near_half_pi() {
        // 0.01 .. 1.53 rad (just under π/2 ≈ 1.5708), the SVF's operating range.
        for i in 1..=153 {
            let x = i as f32 / 100.0;
            let got = tan_0_halfpi(F32x4::splat(x)).lane(0);
            let want = x.tan();
            let rel = ((got - want) / want).abs();
            assert!(rel < 1e-3, "tan({x}): got {got}, want {want} (rel {rel})");
        }
    }
}
