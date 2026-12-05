//! microrack-modules — concrete modules that wrap [`microrack_dsp`] primitives
//! onto the [`microrack_engine::Module`] trait.
//!
//! This is the "thin wrapper over a shared dsp library" architecture observed in
//! Bogaudio (see `bd memories osc-cv-fundamentals-for-microclone`). Each module
//! owns per-voice dsp state and maps CV ports to it in `process`.

pub mod clock;
pub mod cv_to_midi;
pub mod env;
pub mod lfo;
pub mod midi_to_cv;
pub mod mix;
pub mod quantize;
pub mod random;
pub mod vca;
pub mod vcf;
pub mod vco;

pub use clock::Clock;
pub use cv_to_midi::CvToMidi;
pub use env::Env;
pub use lfo::Lfo;
pub use midi_to_cv::{new_queue, MidiQueue, MidiToCv};
pub use mix::Mix;
pub use quantize::Quantize;
pub use random::Random;
pub use vca::Vca;
pub use vcf::Vcf;
pub use vco::Vco;
