//! MIDI → CV module. A backend (or a test, or the offline melody player) pushes
//! [`MidiMessage`]s onto a shared queue; this module drains the queue each sample
//! and outputs **polyphonic** pitch / gate / velocity CV (plus a mono mod).
//!
//! Set the voice count with [`set_voices`](MidiToCv::set_voices) (default 1 =
//! monophonic). Held notes are spread across the output channels, which the
//! SIMD VCO/VCF then process 4 voices per lane.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use microrack_dsp::{MidiMessage, PolyMidiVoice};
use microrack_engine::{Module, Port, ProcessArgs};

/// A thread-safe queue of incoming MIDI messages. The live backend (or a test)
/// pushes; the module drains. Clone the handle to share it.
pub type MidiQueue = Arc<Mutex<VecDeque<MidiMessage>>>;

/// Create an empty shared MIDI queue.
pub fn new_queue() -> MidiQueue {
    Arc::new(Mutex::new(VecDeque::new()))
}

/// MIDI → CV. A pure source module (no inputs); drains its queue and emits CV.
pub struct MidiToCv {
    ins: Vec<Port>, // none — this is a source
    outs: Vec<Port>,
    voice: PolyMidiVoice,
    queue: MidiQueue,
}

impl MidiToCv {
    /// Output port ids (PITCH/GATE/VELOCITY are polyphonic; MOD is mono).
    pub const PITCH: usize = 0;
    pub const GATE: usize = 1;
    pub const VELOCITY: usize = 2;
    pub const MOD: usize = 3;

    /// Create with its own fresh queue (monophonic by default).
    pub fn new() -> Self {
        Self::with_queue(new_queue())
    }

    /// Create reading from an existing shared queue (so a backend can push to it).
    pub fn with_queue(queue: MidiQueue) -> Self {
        Self {
            ins: Vec::new(),
            outs: vec![Port::new(); 4],
            voice: PolyMidiVoice::new(1),
            queue,
        }
    }

    /// Number of polyphony voices (1 = mono). Clamped to 1..=16.
    pub fn set_voices(&mut self, voices: usize) {
        self.voice.set_channels(voices);
    }

    /// A clone of the shared queue handle, for pushing messages in.
    pub fn queue(&self) -> MidiQueue {
        Arc::clone(&self.queue)
    }
}

impl Default for MidiToCv {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for MidiToCv {
    fn process(&mut self, _args: &ProcessArgs) {
        if let Ok(mut q) = self.queue.lock() {
            while let Some(msg) = q.pop_front() {
                self.voice.process(&msg);
            }
        }

        let channels = self.voice.channels();
        for c in 0..channels {
            self.outs[Self::PITCH].set_voltage_channel(self.voice.pitch_volts(c), c);
            self.outs[Self::GATE].set_voltage_channel(if self.voice.gate(c) { 10.0 } else { 0.0 }, c);
            self.outs[Self::VELOCITY].set_voltage_channel(self.voice.velocity_volts(c), c);
        }
        let ch = channels as u8;
        self.outs[Self::PITCH].set_channels(ch);
        self.outs[Self::GATE].set_channels(ch);
        self.outs[Self::VELOCITY].set_channels(ch);

        self.outs[Self::MOD].set_voltage(self.voice.mod_volts());
        self.outs[Self::MOD].set_channels(1);
    }

    fn input(&self, id: usize) -> &Port {
        &self.ins[id] // never called: MidiToCv is only ever a cable source
    }
    fn input_mut(&mut self, id: usize) -> &mut Port {
        &mut self.ins[id]
    }
    fn output(&self, id: usize) -> &Port {
        &self.outs[id]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args() -> ProcessArgs {
        ProcessArgs {
            sample_rate: 44100.0,
            sample_time: 1.0 / 44100.0,
            frame: 0,
        }
    }

    #[test]
    fn mono_note_drives_pitch_gate_velocity() {
        let q = new_queue();
        let mut m = MidiToCv::with_queue(q.clone());

        q.lock()
            .unwrap()
            .push_back(MidiMessage::NoteOn { note: 72, velocity: 100 }); // C5 = +1 V
        m.process(&args());
        assert!((m.output(MidiToCv::PITCH).get_voltage() - 1.0).abs() < 1e-4);
        assert_eq!(m.output(MidiToCv::GATE).get_voltage(), 10.0);
        assert!((m.output(MidiToCv::VELOCITY).get_voltage() - 100.0 / 127.0 * 10.0).abs() < 1e-3);

        q.lock()
            .unwrap()
            .push_back(MidiMessage::NoteOff { note: 72 });
        m.process(&args());
        assert_eq!(m.output(MidiToCv::GATE).get_voltage(), 0.0);
    }

    #[test]
    fn poly_spreads_notes_across_channels() {
        let q = new_queue();
        let mut m = MidiToCv::with_queue(q.clone());
        m.set_voices(4);

        for note in [60u8, 64, 67] {
            q.lock()
                .unwrap()
                .push_back(MidiMessage::NoteOn { note, velocity: 100 });
        }
        m.process(&args());

        assert_eq!(m.output(MidiToCv::PITCH).channels(), 4);
        // Exactly three voices gated (the chord).
        let gate = m.output(MidiToCv::GATE);
        let active = (0..4).filter(|&c| gate.get_voltage_channel(c) >= 1.0).count();
        assert_eq!(active, 3);
    }
}
