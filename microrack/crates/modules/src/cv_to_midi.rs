//! CV → MIDI sink — the mirror image of [`MidiToCv`](crate::MidiToCv). It reads a
//! 1V/oct pitch CV plus a gate (and optional velocity) and pushes NoteOn/NoteOff
//! [`MidiMessage`]s onto a shared queue. A backend drains that queue and sends the
//! bytes out a hardware MIDI OUT port, so the generative engine can *play* an
//! external synth (e.g. a Behringer Crave) instead of only its own internal voice.
//!
//! Monophonic by design: it follows one clocked melodic line (the generative
//! `clock → random → quantize` chain), emitting a note per gate pulse.

use std::sync::Arc;

use microrack_dsp::MidiMessage;
use microrack_engine::{Module, Port, ProcessArgs};

use crate::midi_to_cv::{new_queue, MidiQueue};

/// Reads pitch + gate CV and writes MIDI note messages to a shared queue. A
/// *sink*: it has inputs but no outputs, so nothing cables out of it.
pub struct CvToMidi {
    ins: Vec<Port>,
    outs: Vec<Port>, // none — this is a sink
    queue: MidiQueue,
    gate_open: bool,
    current_note: u8,
    default_velocity: u8,
}

impl CvToMidi {
    /// Input port ids. `VELOCITY` is optional — if unpatched, [`default_velocity`]
    /// is used (the generative chain has no velocity signal of its own).
    pub const PITCH: usize = 0;
    pub const GATE: usize = 1;
    pub const VELOCITY: usize = 2;

    /// Schmitt-trigger thresholds on the 0/10 V gate: a note starts when the gate
    /// rises past `GATE_HI` and ends when it falls below `GATE_LO`.
    const GATE_HI: f32 = 1.0;
    const GATE_LO: f32 = 0.1;

    /// Create with its own fresh queue.
    pub fn new() -> Self {
        Self::with_queue(new_queue())
    }

    /// Create writing into an existing shared queue (so a backend can drain it).
    pub fn with_queue(queue: MidiQueue) -> Self {
        Self {
            ins: vec![Port::new(); 3],
            outs: Vec::new(),
            queue,
            gate_open: false,
            current_note: 60,
            default_velocity: 100,
        }
    }

    /// A clone of the shared queue handle, for draining emitted messages.
    pub fn queue(&self) -> MidiQueue {
        Arc::clone(&self.queue)
    }

    /// 1V/oct → MIDI note number. Note 60 (middle C) = 0 V, matching
    /// `MidiVoice::pitch_volts` so CV→MIDI→CV round-trips.
    fn volts_to_note(volts: f32) -> u8 {
        ((volts * 12.0).round() as i32 + 60).clamp(0, 127) as u8
    }

    fn push(&self, msg: MidiMessage) {
        if let Ok(mut q) = self.queue.lock() {
            q.push_back(msg);
        }
    }
}

impl Default for CvToMidi {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for CvToMidi {
    fn process(&mut self, _args: &ProcessArgs) {
        let gate = self.ins[Self::GATE].get_voltage();
        let note = Self::volts_to_note(self.ins[Self::PITCH].get_voltage());
        let velocity = if self.ins[Self::VELOCITY].is_connected() {
            ((self.ins[Self::VELOCITY].get_voltage() / 10.0 * 127.0).round() as i32)
                .clamp(1, 127) as u8
        } else {
            self.default_velocity
        };

        if !self.gate_open {
            if gate >= Self::GATE_HI {
                // Rising edge: start a note at the current pitch.
                self.current_note = note;
                self.gate_open = true;
                self.push(MidiMessage::NoteOn { note, velocity });
            }
        } else if gate < Self::GATE_LO {
            // Falling edge: end the sounding note.
            self.gate_open = false;
            self.push(MidiMessage::NoteOff { note: self.current_note });
        } else if note != self.current_note {
            // Pitch moved while the gate stayed up: retrigger (off old, on new).
            self.push(MidiMessage::NoteOff { note: self.current_note });
            self.current_note = note;
            self.push(MidiMessage::NoteOn { note, velocity });
        }
    }

    fn input(&self, id: usize) -> &Port {
        &self.ins[id]
    }
    fn input_mut(&mut self, id: usize) -> &mut Port {
        &mut self.ins[id]
    }
    fn output(&self, id: usize) -> &Port {
        &self.outs[id] // never called: CvToMidi is a sink (no outgoing cables)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::midi_to_cv::new_queue;

    fn args() -> ProcessArgs {
        ProcessArgs {
            sample_rate: 44100.0,
            sample_time: 1.0 / 44100.0,
            frame: 0,
        }
    }

    #[test]
    fn gate_pulse_emits_note_on_then_off() {
        let q = new_queue();
        let mut m = CvToMidi::with_queue(q.clone());

        // +1 V = note 72 (C5); gate high -> NoteOn.
        m.input_mut(CvToMidi::PITCH).set_voltage(1.0);
        m.input_mut(CvToMidi::GATE).set_voltage(10.0);
        m.process(&args());
        assert_eq!(
            q.lock().unwrap().pop_front(),
            Some(MidiMessage::NoteOn { note: 72, velocity: 100 })
        );

        // Gate stays high, same pitch -> nothing new.
        m.process(&args());
        assert!(q.lock().unwrap().is_empty());

        // Gate low -> NoteOff for the note that was sounding.
        m.input_mut(CvToMidi::GATE).set_voltage(0.0);
        m.process(&args());
        assert_eq!(
            q.lock().unwrap().pop_front(),
            Some(MidiMessage::NoteOff { note: 72 })
        );
    }

    #[test]
    fn middle_c_is_note_60() {
        let q = new_queue();
        let mut m = CvToMidi::with_queue(q.clone());
        m.input_mut(CvToMidi::PITCH).set_voltage(0.0);
        m.input_mut(CvToMidi::GATE).set_voltage(10.0);
        m.process(&args());
        assert_eq!(
            q.lock().unwrap().pop_front(),
            Some(MidiMessage::NoteOn { note: 60, velocity: 100 })
        );
    }

    #[test]
    fn pitch_change_while_gated_retriggers() {
        let q = new_queue();
        let mut m = CvToMidi::with_queue(q.clone());
        m.input_mut(CvToMidi::GATE).set_voltage(10.0);
        m.input_mut(CvToMidi::PITCH).set_voltage(0.0); // note 60
        m.process(&args());
        assert_eq!(
            q.lock().unwrap().pop_front(),
            Some(MidiMessage::NoteOn { note: 60, velocity: 100 })
        );

        m.input_mut(CvToMidi::PITCH).set_voltage(1.0); // note 72, gate still up
        m.process(&args());
        let mut q = q.lock().unwrap();
        assert_eq!(q.pop_front(), Some(MidiMessage::NoteOff { note: 60 }));
        assert_eq!(q.pop_front(), Some(MidiMessage::NoteOn { note: 72, velocity: 100 }));
    }

    #[test]
    fn velocity_input_overrides_default() {
        let q = new_queue();
        let mut m = CvToMidi::with_queue(q.clone());
        m.input_mut(CvToMidi::PITCH).set_voltage(0.0);
        m.input_mut(CvToMidi::GATE).set_voltage(10.0);
        m.input_mut(CvToMidi::VELOCITY).set_voltage(10.0); // full scale -> 127
        m.process(&args());
        assert_eq!(
            q.lock().unwrap().pop_front(),
            Some(MidiMessage::NoteOn { note: 60, velocity: 127 })
        );
    }
}
