//! MIDI input: a parsed message type and a monophonic note-stack voice that
//! turns a stream of messages into pitch / gate / velocity / mod / bend state.
//! A module then maps that state to CV (see `microrack_modules::MidiToCv`).

/// A parsed MIDI channel message. The channel is ignored — all channels play the
/// one voice (MPE/poly can come later).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MidiMessage {
    NoteOn { note: u8, velocity: u8 },
    NoteOff { note: u8 },
    ControlChange { controller: u8, value: u8 },
    /// 14-bit value re-centred to -8192..=8191 (0 = centre).
    PitchBend { value: i16 },
}

impl MidiMessage {
    /// Parse a raw MIDI message (status byte + data). Returns `None` for messages
    /// we don't handle. A Note On with velocity 0 is treated as a Note Off, per
    /// the MIDI spec (running-status keyboards rely on it).
    pub fn from_bytes(bytes: &[u8]) -> Option<MidiMessage> {
        let status = *bytes.first()? & 0xF0;
        match status {
            0x90 => {
                let note = *bytes.get(1)?;
                let velocity = *bytes.get(2)?;
                if velocity > 0 {
                    Some(MidiMessage::NoteOn { note, velocity })
                } else {
                    Some(MidiMessage::NoteOff { note })
                }
            }
            0x80 => Some(MidiMessage::NoteOff { note: *bytes.get(1)? }),
            0xB0 => Some(MidiMessage::ControlChange {
                controller: *bytes.get(1)?,
                value: *bytes.get(2)?,
            }),
            0xE0 => {
                let lsb = *bytes.get(1)? as i16;
                let msb = *bytes.get(2)? as i16;
                Some(MidiMessage::PitchBend {
                    value: ((msb << 7) | lsb) - 8192,
                })
            }
            _ => None,
        }
    }

    /// Serialise to raw MIDI bytes on channel 0 — the inverse of
    /// [`from_bytes`](MidiMessage::from_bytes) for the messages we emit. This is
    /// what lets microrack *drive* an external synth (MIDI OUT). A `NoteOff`
    /// sends the conventional release velocity 64 (0x40), which `from_bytes`
    /// discards on the way back in.
    pub fn to_bytes(&self) -> Vec<u8> {
        match *self {
            MidiMessage::NoteOn { note, velocity } => {
                vec![0x90, note & 0x7F, velocity & 0x7F]
            }
            MidiMessage::NoteOff { note } => vec![0x80, note & 0x7F, 0x40],
            MidiMessage::ControlChange { controller, value } => {
                vec![0xB0, controller & 0x7F, value & 0x7F]
            }
            MidiMessage::PitchBend { value } => {
                let v = (value as i32 + 8192).clamp(0, 16383) as u16;
                vec![0xE0, (v & 0x7F) as u8, ((v >> 7) & 0x7F) as u8]
            }
        }
    }
}

/// Monophonic, last-note-priority voice. Feed it messages; read its CV state.
#[derive(Clone, Debug)]
pub struct MidiVoice {
    held: Vec<u8>,
    note: u8,
    gate: bool,
    velocity: u8,
    modulation: u8,
    bend: i16,
    /// Pitch-bend range in semitones (each direction).
    pub bend_range: f32,
}

impl MidiVoice {
    pub fn new() -> Self {
        Self {
            held: Vec::new(),
            note: 60,
            gate: false,
            velocity: 0,
            modulation: 0,
            bend: 0,
            bend_range: 2.0,
        }
    }

    pub fn process(&mut self, msg: &MidiMessage) {
        match *msg {
            MidiMessage::NoteOn { note, velocity } => {
                self.held.retain(|&n| n != note);
                self.held.push(note);
                self.note = note;
                self.velocity = velocity;
                self.gate = true;
            }
            MidiMessage::NoteOff { note } => {
                self.held.retain(|&n| n != note);
                match self.held.last() {
                    Some(&last) => self.note = last, // last-note priority
                    None => self.gate = false,
                }
            }
            MidiMessage::ControlChange { controller, value } => {
                if controller == 1 {
                    self.modulation = value; // mod wheel
                }
            }
            MidiMessage::PitchBend { value } => self.bend = value,
        }
    }

    /// 1V/oct pitch; MIDI note 60 (middle C) = 0 V, plus pitch bend.
    pub fn pitch_volts(&self) -> f32 {
        (self.note as f32 - 60.0) / 12.0 + (self.bend as f32 / 8192.0) * self.bend_range / 12.0
    }
    pub fn gate(&self) -> bool {
        self.gate
    }
    pub fn velocity_volts(&self) -> f32 {
        self.velocity as f32 / 127.0 * 10.0
    }
    pub fn mod_volts(&self) -> f32 {
        self.modulation as f32 / 127.0 * 10.0
    }
}

impl Default for MidiVoice {
    fn default() -> Self {
        Self::new()
    }
}

/// Polyphonic voice allocator (rotate mode, like VCV's `MidiParser`). Each held
/// note is assigned to a free voice channel; held notes spread across the
/// engine's polyphony channels so a VCO/VCF/VCA process them 4-per-SIMD-lane.
#[derive(Clone, Debug)]
pub struct PolyMidiVoice {
    channels: usize,
    notes: [u8; 16],
    gates: [bool; 16],
    velocities: [u8; 16],
    rotate: usize,
    modulation: u8,
    bend: i16,
    /// Pitch-bend range in semitones (applies to all voices).
    pub bend_range: f32,
}

impl PolyMidiVoice {
    pub fn new(channels: usize) -> Self {
        let channels = channels.clamp(1, 16);
        Self {
            channels,
            notes: [60; 16],
            gates: [false; 16],
            velocities: [0; 16],
            rotate: channels - 1, // so the first note lands on channel 0
            modulation: 0,
            bend: 0,
            bend_range: 2.0,
        }
    }

    pub fn channels(&self) -> usize {
        self.channels
    }
    pub fn set_channels(&mut self, n: usize) {
        self.channels = n.clamp(1, 16);
        self.rotate = self.channels - 1;
    }

    /// Next free channel in rotation; if all are busy, steal the next one.
    fn assign(&mut self) -> usize {
        for _ in 0..self.channels {
            self.rotate = (self.rotate + 1) % self.channels;
            if !self.gates[self.rotate] {
                return self.rotate;
            }
        }
        self.rotate = (self.rotate + 1) % self.channels;
        self.rotate
    }

    pub fn process(&mut self, msg: &MidiMessage) {
        match *msg {
            MidiMessage::NoteOn { note, velocity } => {
                let c = self.assign();
                self.notes[c] = note;
                self.gates[c] = true;
                self.velocities[c] = velocity;
            }
            MidiMessage::NoteOff { note } => {
                for c in 0..self.channels {
                    if self.gates[c] && self.notes[c] == note {
                        self.gates[c] = false;
                        break;
                    }
                }
            }
            MidiMessage::ControlChange { controller, value } => {
                if controller == 1 {
                    self.modulation = value;
                }
            }
            MidiMessage::PitchBend { value } => self.bend = value,
        }
    }

    pub fn pitch_volts(&self, channel: usize) -> f32 {
        (self.notes[channel] as f32 - 60.0) / 12.0
            + (self.bend as f32 / 8192.0) * self.bend_range / 12.0
    }
    pub fn gate(&self, channel: usize) -> bool {
        self.gates[channel]
    }
    pub fn velocity_volts(&self, channel: usize) -> f32 {
        self.velocities[channel] as f32 / 127.0 * 10.0
    }
    pub fn mod_volts(&self) -> f32 {
        self.modulation as f32 / 127.0 * 10.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_raw_bytes() {
        assert_eq!(
            MidiMessage::from_bytes(&[0x90, 60, 100]),
            Some(MidiMessage::NoteOn { note: 60, velocity: 100 })
        );
        // Note On velocity 0 == Note Off.
        assert_eq!(
            MidiMessage::from_bytes(&[0x95, 60, 0]),
            Some(MidiMessage::NoteOff { note: 60 })
        );
        assert_eq!(
            MidiMessage::from_bytes(&[0x80, 64, 0]),
            Some(MidiMessage::NoteOff { note: 64 })
        );
        assert_eq!(
            MidiMessage::from_bytes(&[0xB0, 1, 64]),
            Some(MidiMessage::ControlChange { controller: 1, value: 64 })
        );
        // Pitch bend centre = 0x2000 -> value 0.
        assert_eq!(
            MidiMessage::from_bytes(&[0xE0, 0x00, 0x40]),
            Some(MidiMessage::PitchBend { value: 0 })
        );
        assert_eq!(MidiMessage::from_bytes(&[0xF8]), None); // clock, ignored
    }

    #[test]
    fn mono_last_note_priority() {
        let mut v = MidiVoice::new();
        v.process(&MidiMessage::NoteOn { note: 60, velocity: 100 });
        assert!(v.gate());
        assert!((v.pitch_volts() - 0.0).abs() < 1e-6); // C4 = 0 V
        assert!((v.velocity_volts() - 100.0 / 127.0 * 10.0).abs() < 1e-3);

        // Legato to 64 (E4) while 60 still held.
        v.process(&MidiMessage::NoteOn { note: 64, velocity: 80 });
        assert!((v.pitch_volts() - 4.0 / 12.0).abs() < 1e-6);

        // Release 64 -> falls back to the still-held 60.
        v.process(&MidiMessage::NoteOff { note: 64 });
        assert!(v.gate());
        assert!((v.pitch_volts() - 0.0).abs() < 1e-6);

        // Release 60 -> gate off.
        v.process(&MidiMessage::NoteOff { note: 60 });
        assert!(!v.gate());
    }

    #[test]
    fn mod_and_bend() {
        let mut v = MidiVoice::new();
        v.process(&MidiMessage::ControlChange { controller: 1, value: 127 });
        assert!((v.mod_volts() - 10.0).abs() < 1e-3);
        // Full up-bend (+8191) ≈ +bend_range semitones.
        v.process(&MidiMessage::NoteOn { note: 60, velocity: 100 });
        v.process(&MidiMessage::PitchBend { value: 8191 });
        assert!((v.pitch_volts() - 2.0 / 12.0).abs() < 1e-3);
    }

    #[test]
    fn poly_allocates_distinct_channels() {
        let mut v = PolyMidiVoice::new(4);
        v.process(&MidiMessage::NoteOn { note: 60, velocity: 100 });
        v.process(&MidiMessage::NoteOn { note: 64, velocity: 100 });
        v.process(&MidiMessage::NoteOn { note: 67, velocity: 100 });

        // Three voices sounding, each on its own channel with the right pitch.
        let mut pitches: Vec<f32> = (0..4)
            .filter(|&c| v.gate(c))
            .map(|c| v.pitch_volts(c))
            .collect();
        assert_eq!(pitches.len(), 3);
        pitches.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert!((pitches[0] - 0.0).abs() < 1e-6); // C4
        assert!((pitches[1] - 4.0 / 12.0).abs() < 1e-6); // E4
        assert!((pitches[2] - 7.0 / 12.0).abs() < 1e-6); // G4

        // Releasing the middle note frees exactly its voice.
        v.process(&MidiMessage::NoteOff { note: 64 });
        assert_eq!((0..4).filter(|&c| v.gate(c)).count(), 2);
    }
}

#[cfg(test)]
mod byte_tests {
    use super::*;

    #[test]
    fn messages_round_trip_through_bytes() {
        for msg in [
            MidiMessage::NoteOn { note: 60, velocity: 100 },
            MidiMessage::NoteOn { note: 0, velocity: 1 },
            MidiMessage::NoteOn { note: 127, velocity: 127 },
            MidiMessage::ControlChange { controller: 1, value: 64 },
            MidiMessage::PitchBend { value: 0 },
            MidiMessage::PitchBend { value: 8191 },
            MidiMessage::PitchBend { value: -8192 },
        ] {
            assert_eq!(MidiMessage::from_bytes(&msg.to_bytes()), Some(msg), "{msg:?}");
        }
    }

    #[test]
    fn note_off_round_trips_dropping_release_velocity() {
        let bytes = MidiMessage::NoteOff { note: 48 }.to_bytes();
        assert_eq!(bytes, vec![0x80, 48, 0x40]);
        assert_eq!(
            MidiMessage::from_bytes(&bytes),
            Some(MidiMessage::NoteOff { note: 48 })
        );
    }

    #[test]
    fn note_on_bytes_are_status_note_velocity() {
        assert_eq!(
            MidiMessage::NoteOn { note: 69, velocity: 100 }.to_bytes(),
            vec![0x90, 69, 100]
        );
    }
}
