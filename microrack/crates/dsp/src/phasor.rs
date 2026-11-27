//! Normalised phase accumulator — the heart of every oscillator/LFO.

/// Accumulates phase in `[0, 1)` at a given frequency. Keeps the last phase
/// increment (`delta`) so band-limited oscillators can size their correction.
#[derive(Clone, Debug)]
pub struct Phasor {
    pub phase: f32,
    pub delta: f32,
}

impl Phasor {
    pub fn new() -> Self {
        Self {
            phase: 0.0,
            delta: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.phase = 0.0;
        self.delta = 0.0;
    }

    /// Advance by `freq * dt` (clamped to a stable range) and wrap into `[0, 1)`.
    /// Returns the new phase. Negative frequencies run the phasor backwards.
    pub fn advance(&mut self, freq: f32, dt: f32) -> f32 {
        self.delta = (freq * dt).clamp(-0.5, 0.5);
        self.phase += self.delta;
        self.phase -= self.phase.floor(); // wraps both directions
        self.phase
    }
}

impl Default for Phasor {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_into_unit_interval() {
        let mut p = Phasor::new();
        for _ in 0..1000 {
            let ph = p.advance(1000.0, 1.0 / 48000.0);
            assert!((0.0..1.0).contains(&ph), "phase out of range: {ph}");
        }
    }

    #[test]
    fn completes_expected_cycles() {
        // 100 Hz for 1 s at 48 kHz should wrap ~100 times.
        let dt = 1.0 / 48000.0;
        let mut p = Phasor::new();
        let mut wraps = 0;
        let mut prev = 0.0;
        for _ in 0..48000 {
            let ph = p.advance(100.0, dt);
            if ph < prev {
                wraps += 1;
            }
            prev = ph;
        }
        assert!((wraps - 100i32).abs() <= 1, "expected ~100 wraps, got {wraps}");
    }
}
