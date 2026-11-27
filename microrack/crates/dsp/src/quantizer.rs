//! Pitch quantizer: snaps a 1V/octave CV to the nearest note of a scale, turning
//! continuous pitch wander into in-key melodies.

/// A set of allowed pitch classes (0..11). `quantize` snaps CV to the nearest.
#[derive(Clone, Debug)]
pub struct Quantizer {
    allowed: [bool; 12],
}

impl Quantizer {
    /// Chromatic — every semitone allowed (rounds to the nearest semitone).
    pub fn chromatic() -> Self {
        Self { allowed: [true; 12] }
    }

    /// Build from a `root` pitch class (0 = C .. 11 = B) and `intervals` in
    /// semitones from the root. An empty result falls back to chromatic.
    pub fn from_scale(root: u8, intervals: &[u8]) -> Self {
        let mut allowed = [false; 12];
        for &iv in intervals {
            allowed[(root as usize + iv as usize) % 12] = true;
        }
        if allowed.iter().all(|&a| !a) {
            allowed = [true; 12];
        }
        Self { allowed }
    }

    pub fn major(root: u8) -> Self {
        Self::from_scale(root, &[0, 2, 4, 5, 7, 9, 11])
    }
    pub fn minor(root: u8) -> Self {
        Self::from_scale(root, &[0, 2, 3, 5, 7, 8, 10])
    }
    pub fn minor_pentatonic(root: u8) -> Self {
        Self::from_scale(root, &[0, 3, 5, 7, 10])
    }
    pub fn major_pentatonic(root: u8) -> Self {
        Self::from_scale(root, &[0, 2, 4, 7, 9])
    }

    pub fn is_allowed(&self, pitch_class: usize) -> bool {
        self.allowed[pitch_class % 12]
    }

    /// Snap `volts` (1V/oct; MIDI note 60 = 0 V) to the nearest allowed note.
    /// Searches outward from the rounded semitone; ties prefer the lower note.
    pub fn quantize(&self, volts: f32) -> f32 {
        let semi = (volts * 12.0).round() as i32;
        for d in 0..=6 {
            for &s in &[semi - d, semi + d] {
                let pc = ((s % 12) + 12) % 12;
                if self.allowed[pc as usize] {
                    return s as f32 / 12.0;
                }
            }
        }
        volts
    }
}

impl Default for Quantizer {
    fn default() -> Self {
        Self::chromatic()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chromatic_rounds_to_semitone() {
        let q = Quantizer::chromatic();
        assert!((q.quantize(0.0)).abs() < 1e-6); // C
        assert!((q.quantize(0.4 / 12.0)).abs() < 1e-6); // 0.4 semi -> C
        assert!((q.quantize(1.04 / 12.0) - 1.0 / 12.0).abs() < 1e-6); // ~C# -> C#
    }

    #[test]
    fn snaps_to_nearest_scale_note() {
        let q = Quantizer::major(0); // C major: 0,2,4,5,7,9,11
        assert!((q.quantize(1.0 / 12.0)).abs() < 1e-6); // C# -> C (tie, lower)
        assert!((q.quantize(2.0 / 12.0) - 2.0 / 12.0).abs() < 1e-6); // D stays
        assert!((q.quantize(6.0 / 12.0) - 5.0 / 12.0).abs() < 1e-6); // F# -> F (tie, lower)
    }

    #[test]
    fn output_is_always_in_scale() {
        let q = Quantizer::minor_pentatonic(0); // C,D#,F,G,A#
        for i in -240..=240 {
            let v = i as f32 / 120.0; // -2 .. 2 V
            let semi = (q.quantize(v) * 12.0).round() as i32;
            let pc = (((semi % 12) + 12) % 12) as usize;
            assert!(q.is_allowed(pc), "pc {pc} not in scale for {v} V");
        }
    }
}
