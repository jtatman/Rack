//! Linear ADSR envelope generator.

/// Which part of the envelope is currently running.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Idle,
    Attack,
    Decay,
    Sustain,
    Release,
}

/// A linear ADSR. Times are in seconds; `sustain` is a level in `[0, 1]`.
#[derive(Clone, Copy, Debug)]
pub struct Adsr {
    pub stage: Stage,
    level: f32,
    a: f32,
    d: f32,
    s: f32,
    r: f32,
}

impl Adsr {
    pub fn new() -> Self {
        Self {
            stage: Stage::Idle,
            level: 0.0,
            a: 0.01,
            d: 0.1,
            s: 0.7,
            r: 0.2,
        }
    }

    pub fn set(&mut self, attack: f32, decay: f32, sustain: f32, release: f32) {
        self.a = attack.max(1e-4);
        self.d = decay.max(1e-4);
        self.s = sustain.clamp(0.0, 1.0);
        self.r = release.max(1e-4);
    }

    /// Raise or lower the gate. A rising gate (re)starts the attack; a falling
    /// gate begins the release.
    pub fn gate(&mut self, on: bool) {
        if on {
            if self.stage == Stage::Idle || self.stage == Stage::Release {
                self.stage = Stage::Attack;
            }
        } else if self.stage != Stage::Idle {
            self.stage = Stage::Release;
        }
    }

    pub fn level(&self) -> f32 {
        self.level
    }

    /// Advance one sample and return the new level.
    pub fn process(&mut self, dt: f32) -> f32 {
        match self.stage {
            Stage::Idle => self.level = 0.0,
            Stage::Attack => {
                self.level += dt / self.a;
                if self.level >= 1.0 {
                    self.level = 1.0;
                    self.stage = Stage::Decay;
                }
            }
            Stage::Decay => {
                self.level -= dt * (1.0 - self.s) / self.d;
                if self.level <= self.s {
                    self.level = self.s;
                    self.stage = Stage::Sustain;
                }
            }
            Stage::Sustain => self.level = self.s,
            Stage::Release => {
                self.level -= dt / self.r; // full-scale per release time
                if self.level <= 0.0 {
                    self.level = 0.0;
                    self.stage = Stage::Idle;
                }
            }
        }
        self.level
    }
}

impl Default for Adsr {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rises_sustains_and_releases() {
        let dt = 1.0 / 1000.0; // 1 kHz for a fast test
        let mut e = Adsr::new();
        e.set(0.01, 0.02, 0.5, 0.05);

        e.gate(true);
        let mut peak = 0.0f32;
        for _ in 0..200 {
            peak = peak.max(e.process(dt));
        }
        assert!(peak > 0.95, "attack should reach ~1, peak = {peak}");
        assert!((e.level() - 0.5).abs() < 0.05, "should settle to sustain, got {}", e.level());

        e.gate(false);
        for _ in 0..200 {
            e.process(dt);
        }
        assert!(e.level() < 0.01, "release should fall to ~0, got {}", e.level());
        assert_eq!(e.stage, Stage::Idle);
    }
}
