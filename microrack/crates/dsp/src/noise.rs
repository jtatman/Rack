//! White noise + sample-and-hold — the "CV randomizer" core that drives the
//! evolving black-box patch (see `bd memories micro-host-pi-black-box-vision`).

/// Fast white noise via xorshift32, output in `[-1, 1)`. Deterministic per seed.
#[derive(Clone, Debug)]
pub struct WhiteNoise {
    state: u32,
}

impl WhiteNoise {
    pub fn new(seed: u32) -> Self {
        Self {
            state: if seed == 0 { 0x1234_5678 } else { seed },
        }
    }

    pub fn next(&mut self) -> f32 {
        let mut x = self.state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.state = x;
        (x as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

impl Default for WhiteNoise {
    fn default() -> Self {
        Self::new(0)
    }
}

/// Sample-and-hold: latches `input` on each rising edge of `gate`, holds otherwise.
#[derive(Clone, Debug)]
pub struct SampleHold {
    value: f32,
    prev_gate: bool,
}

impl SampleHold {
    pub fn new() -> Self {
        Self {
            value: 0.0,
            prev_gate: false,
        }
    }

    pub fn process(&mut self, input: f32, gate: bool) -> f32 {
        if gate && !self.prev_gate {
            self.value = input;
        }
        self.prev_gate = gate;
        self.value
    }

    pub fn value(&self) -> f32 {
        self.value
    }
}

impl Default for SampleHold {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_is_bounded_and_varies() {
        let mut n = WhiteNoise::new(1);
        let mut min = f32::MAX;
        let mut max = f32::MIN;
        let mut last = n.next();
        let mut changed = false;
        for _ in 0..10_000 {
            let v = n.next();
            assert!((-1.0..1.0).contains(&v), "noise out of range: {v}");
            min = min.min(v);
            max = max.max(v);
            if v != last {
                changed = true;
            }
            last = v;
        }
        assert!(changed, "noise should vary");
        assert!(min < -0.5 && max > 0.5, "noise should span the range");
    }

    #[test]
    fn sample_hold_latches_on_rising_edge() {
        let mut sh = SampleHold::new();
        assert_eq!(sh.process(0.5, false), 0.0); // no trigger yet
        assert_eq!(sh.process(0.5, true), 0.5); // rising edge latches
        assert_eq!(sh.process(0.9, true), 0.5); // held (gate still high)
        assert_eq!(sh.process(0.9, false), 0.5); // held (gate low)
        assert_eq!(sh.process(0.3, true), 0.3); // new rising edge latches
    }
}
