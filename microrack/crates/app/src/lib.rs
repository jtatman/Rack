//! microrack host app library: build a patch, step the engine, and get audio out
//! — either rendered to a WAV file (always available, zero-dependency) or streamed
//! live through cpal (feature `live`).

use microrack_dsp::MidiMessage;
use microrack_engine::{Cable, Engine, Graph, ModuleId};
use microrack_modules::{
    new_queue, Clock, Env, Lfo, MidiQueue, MidiToCv, Mix, Quantize, Random, Vca, Vcf, Vco,
};

/// A ready-to-run patch plus which output port is the master out.
pub struct Patch {
    pub engine: Engine,
    out_module: ModuleId,
    out_port: usize,
}

impl Patch {
    /// Advance the engine by one sample and return the master output in [-1, 1].
    pub fn next_sample(&mut self) -> f32 {
        self.engine.step_block(1);
        let v = self
            .engine
            .read_output(self.out_module, self.out_port)
            .get_voltage();
        (v / 5.0).clamp(-1.0, 1.0) // ±5 V audio -> ±1.0
    }
}

/// A small demo patch: a saw VCO through a state-variable filter whose cutoff is
/// swept by a slow LFO. Exercises oscillator + filter + CV modulation + cabling
/// end to end — the first genuinely *dynamic* sound from the micro-clone.
pub fn demo_patch(sample_rate: f32) -> Patch {
    let mut g = Graph::new();

    let vco = g.add_module(Box::new(Vco::new())); // saw at 0 V = middle C

    let mut lfo = Lfo::new();
    lfo.set_rate(0.5); // slow sweep
    lfo.set_amplitude(2.0); // ±2 octaves of cutoff movement
    let lfo_id = g.add_module(Box::new(lfo));

    let vcf = g.add_module(Box::new(Vcf::new()));

    g.add_cable(Cable {
        out_module: vco,
        out_port: Vco::SAW,
        in_module: vcf,
        in_port: Vcf::AUDIO,
    });
    g.add_cable(Cable {
        out_module: lfo_id,
        out_port: Lfo::SINE,
        in_module: vcf,
        in_port: Vcf::CUTOFF_CV,
    });

    let mut engine = Engine::new(g, 1);
    engine.set_sample_rate(sample_rate);

    Patch {
        engine,
        out_module: vcf,
        out_port: Vcf::LP,
    }
}

/// A seed mixed from the OS and the clock, so the generative patch evolves
/// differently on each run. Not cryptographic — just enough entropy for variety,
/// with no external dependency (`RandomState` is seeded from OS entropy).
pub fn entropy_seed() -> u64 {
    use std::hash::{BuildHasher, Hash, Hasher};
    use std::time::{SystemTime, UNIX_EPOCH};

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    nanos.hash(&mut hasher);
    hasher.finish() ^ nanos
}

/// The generative "black box": a clock plucks a VCO→VCF→VCA voice while two
/// clocked random sources wander the pitch and morph the cutoff. Nothing is
/// played in — the patch evolves on its own (see `bd memories
/// micro-host-pi-black-box-vision`). This fixed-seed form is deterministic so
/// tests and `render` reproduce; pair [`generative_patch_seeded`] with
/// [`entropy_seed`] for a different evolution each run.
pub fn generative_patch(sample_rate: f32) -> Patch {
    generative_patch_seeded(sample_rate, 0x1111_2222_3333_4444)
}

/// As [`generative_patch`], but with an explicit `seed` — a given seed always
/// produces the same evolution.
pub fn generative_patch_seeded(sample_rate: f32, seed: u64) -> Patch {
    generative_patch_controlled(sample_rate, seed, GenerativeControls::default())
}

/// Live controls for the generative black box — the knobs a UI/CLI would expose.
#[derive(Clone, Copy, Debug)]
pub struct GenerativeControls {
    pub clock_rate: f32,
    /// Root note, 0 = C .. 11 = B.
    pub root: u8,
    /// Scale index into `microrack_modules::quantize::SCALES`.
    pub scale: usize,
}

impl Default for GenerativeControls {
    fn default() -> Self {
        Self {
            clock_rate: 3.0,
            root: 0,
            scale: 3, // C minor pentatonic
        }
    }
}

/// As [`generative_patch_seeded`], but with explicit live controls applied.
pub fn generative_patch_controlled(
    sample_rate: f32,
    seed: u64,
    controls: GenerativeControls,
) -> Patch {
    // Mix the whole seed (splitmix-style) so any change perturbs both sources,
    // even tiny seeds whose halves would otherwise coincide.
    let s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let seed_pitch = (s as u32) | 1;
    let seed_cut = ((s >> 32) as u32) | 1;

    let mut g = Graph::new();

    // The clock that drives the whole thing.
    let mut clock = Clock::new();
    clock.set_rate(controls.clock_rate);
    let clk = g.add_module(Box::new(clock));

    // Two independent clocked random sources (different seeds).
    let mut rpitch = Random::new();
    rpitch.set_seed(seed_pitch);
    rpitch.set_range(1.0); // ±1 octave of wander, quantized to a scale below
    rpitch.set_slew(6.0);
    let rpitch_id = g.add_module(Box::new(rpitch));

    let mut rcut = Random::new();
    rcut.set_seed(seed_cut);
    rcut.set_range(3.0); // ±3 octaves of cutoff movement
    rcut.set_slew(3.0);
    let rcut_id = g.add_module(Box::new(rcut));

    // Quantize the random pitch to a scale so the wander becomes a melody.
    let mut quant = Quantize::new();
    quant.set_root(controls.root);
    quant.set_scale(controls.scale);
    let quant = g.add_module(Box::new(quant));

    // Voice: VCO -> VCF -> VCA, plucked by an envelope.
    let vco = g.add_module(Box::new(Vco::new()));
    let vcf = g.add_module(Box::new(Vcf::new()));
    let vca = g.add_module(Box::new(Vca::new()));
    let env = g.add_module(Box::new(Env::new()));

    // Clock fans out to the randoms and the envelope gate.
    for &(m, p) in &[
        (rpitch_id, Random::CLOCK),
        (rcut_id, Random::CLOCK),
        (env, Env::GATE),
    ] {
        g.add_cable(Cable {
            out_module: clk,
            out_port: Clock::GATE,
            in_module: m,
            in_port: p,
        });
    }

    // Modulation: random -> pitch and random -> cutoff.
    // Stepped random pitch -> quantizer -> VCO (an in-key, clocked melody).
    g.add_cable(Cable {
        out_module: rpitch_id,
        out_port: Random::STEPPED,
        in_module: quant,
        in_port: Quantize::IN,
    });
    g.add_cable(Cable {
        out_module: quant,
        out_port: Quantize::OUT,
        in_module: vco,
        in_port: Vco::PITCH,
    });
    g.add_cable(Cable {
        out_module: rcut_id,
        out_port: Random::SMOOTH,
        in_module: vcf,
        in_port: Vcf::CUTOFF_CV,
    });

    // Audio path: VCO saw -> VCF -> VCA; envelope -> VCA level.
    g.add_cable(Cable {
        out_module: vco,
        out_port: Vco::SAW,
        in_module: vcf,
        in_port: Vcf::AUDIO,
    });
    g.add_cable(Cable {
        out_module: vcf,
        out_port: Vcf::LP,
        in_module: vca,
        in_port: Vca::AUDIO,
    });
    g.add_cable(Cable {
        out_module: env,
        out_port: Env::ENV,
        in_module: vca,
        in_port: Vca::CV,
    });

    let mut engine = Engine::new(g, 1);
    engine.set_sample_rate(sample_rate);

    Patch {
        engine,
        out_module: vca,
        out_port: Vca::OUT,
    }
}

/// A MIDI-playable monosynth: `MidiToCv` → VCO → VCF → VCA, enveloped by the
/// MIDI gate, with the mod wheel opening the filter. Returns the patch and the
/// shared MIDI queue to push messages into (from a backend, a test, or the
/// offline melody player).
pub fn midi_patch(sample_rate: f32) -> (Patch, MidiQueue) {
    let queue = new_queue();
    let mut g = Graph::new();

    let midi = g.add_module(Box::new(MidiToCv::with_queue(queue.clone())));
    let vco = g.add_module(Box::new(Vco::new()));
    let vcf = g.add_module(Box::new(Vcf::new()));
    let vca = g.add_module(Box::new(Vca::new()));
    let mut env = Env::new();
    env.set_adsr(0.005, 0.15, 0.7, 0.3); // sustains while a key is held
    let env = g.add_module(Box::new(env));

    g.add_cable(Cable { out_module: midi, out_port: MidiToCv::PITCH, in_module: vco, in_port: Vco::PITCH });
    g.add_cable(Cable { out_module: midi, out_port: MidiToCv::GATE, in_module: env, in_port: Env::GATE });
    g.add_cable(Cable { out_module: midi, out_port: MidiToCv::MOD, in_module: vcf, in_port: Vcf::CUTOFF_CV });
    g.add_cable(Cable { out_module: vco, out_port: Vco::SAW, in_module: vcf, in_port: Vcf::AUDIO });
    g.add_cable(Cable { out_module: vcf, out_port: Vcf::LP, in_module: vca, in_port: Vca::AUDIO });
    g.add_cable(Cable { out_module: env, out_port: Env::ENV, in_module: vca, in_port: Vca::CV });

    let mut engine = Engine::new(g, 1);
    engine.set_sample_rate(sample_rate);
    (
        Patch {
            engine,
            out_module: vca,
            out_port: Vca::OUT,
        },
        queue,
    )
}

/// Render a short scripted melody through [`midi_patch`] — proof the
/// MIDI → CV → audio path works end to end, with no MIDI hardware.
pub fn render_midi_demo(seconds: f32, sample_rate: f32) -> Vec<f32> {
    let (mut patch, queue) = midi_patch(sample_rate);

    let melody = [60u8, 62, 64, 67, 64, 60, 62, 59, 60, 64, 67, 72];
    let step = 0.35_f32; // seconds per note
    let gate = 0.8_f32; // fraction of the step the key is held

    let mut events: Vec<(usize, MidiMessage)> = Vec::new();
    for (i, &note) in melody.iter().enumerate() {
        let on = (i as f32 * step * sample_rate) as usize;
        let off = ((i as f32 + gate) * step * sample_rate) as usize;
        events.push((on, MidiMessage::NoteOn { note, velocity: 100 }));
        events.push((off, MidiMessage::NoteOff { note }));
    }
    events.sort_by_key(|e| e.0);

    let n = (seconds * sample_rate) as usize;
    let mut out = Vec::with_capacity(n);
    let mut ei = 0;
    for i in 0..n {
        while ei < events.len() && events[ei].0 <= i {
            if let Ok(mut q) = queue.lock() {
                q.push_back(events[ei].1);
            }
            ei += 1;
        }
        out.push(patch.next_sample());
    }
    out
}

/// A **polyphonic** MIDI synth: `MidiToCv` (N voices) → SIMD VCO → SIMD VCF →
/// VCA, per-voice enveloped, summed to mono by a `Mix`. Held notes spread across
/// the voices, which the SIMD modules process 4 per lane.
pub fn poly_midi_patch(sample_rate: f32, voices: usize) -> (Patch, MidiQueue) {
    let queue = new_queue();
    let mut g = Graph::new();

    let mut midi = MidiToCv::with_queue(queue.clone());
    midi.set_voices(voices);
    let midi = g.add_module(Box::new(midi));

    let vco = g.add_module(Box::new(Vco::new()));
    let vcf = g.add_module(Box::new(Vcf::new()));
    let vca = g.add_module(Box::new(Vca::new()));
    let mut env = Env::new();
    env.set_adsr(0.005, 0.2, 0.7, 0.3); // sustains while keys are held
    let env = g.add_module(Box::new(env));
    let mut mix = Mix::new();
    mix.set_gain(0.3); // headroom for several simultaneous voices
    let mix = g.add_module(Box::new(mix));

    g.add_cable(Cable { out_module: midi, out_port: MidiToCv::PITCH, in_module: vco, in_port: Vco::PITCH });
    g.add_cable(Cable { out_module: midi, out_port: MidiToCv::GATE, in_module: env, in_port: Env::GATE });
    g.add_cable(Cable { out_module: midi, out_port: MidiToCv::MOD, in_module: vcf, in_port: Vcf::CUTOFF_CV });
    g.add_cable(Cable { out_module: vco, out_port: Vco::SAW, in_module: vcf, in_port: Vcf::AUDIO });
    g.add_cable(Cable { out_module: vcf, out_port: Vcf::LP, in_module: vca, in_port: Vca::AUDIO });
    g.add_cable(Cable { out_module: env, out_port: Env::ENV, in_module: vca, in_port: Vca::CV });
    g.add_cable(Cable { out_module: vca, out_port: Vca::OUT, in_module: mix, in_port: Mix::IN });

    let mut engine = Engine::new(g, 1);
    engine.set_sample_rate(sample_rate);
    (
        Patch {
            engine,
            out_module: mix,
            out_port: Mix::OUT,
        },
        queue,
    )
}

/// Render a short chord progression through [`poly_midi_patch`] — audible proof
/// of polyphony (several notes sounding at once across the SIMD voices).
pub fn render_poly_midi_demo(seconds: f32, sample_rate: f32) -> Vec<f32> {
    let (mut patch, queue) = poly_midi_patch(sample_rate, 8);

    let chords: [&[u8]; 4] = [&[60, 64, 67], &[65, 69, 72], &[67, 71, 74], &[60, 64, 67]];
    let chord_dur = 1.2_f32;
    let hold = 0.9_f32;

    let mut events: Vec<(usize, MidiMessage)> = Vec::new();
    for (i, chord) in chords.iter().enumerate() {
        let on = (i as f32 * chord_dur * sample_rate) as usize;
        let off = ((i as f32 + hold) * chord_dur * sample_rate) as usize;
        for &note in chord.iter() {
            events.push((on, MidiMessage::NoteOn { note, velocity: 90 }));
            events.push((off, MidiMessage::NoteOff { note }));
        }
    }
    events.sort_by_key(|e| e.0);

    let n = (seconds * sample_rate) as usize;
    let mut out = Vec::with_capacity(n);
    let mut ei = 0;
    for i in 0..n {
        while ei < events.len() && events[ei].0 <= i {
            if let Ok(mut q) = queue.lock() {
                q.push_back(events[ei].1);
            }
            ei += 1;
        }
        out.push(patch.next_sample());
    }
    out
}

/// Render `seconds` of audio to an owned buffer (mono, [-1, 1]).
pub fn render(patch: &mut Patch, seconds: f32, sample_rate: f32) -> Vec<f32> {
    let n = (seconds * sample_rate) as usize;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        out.push(patch.next_sample());
    }
    out
}

/// Write mono f32 samples as a 16-bit PCM WAV file. No external dependency.
pub fn write_wav(path: &str, samples: &[f32], sample_rate: u32) -> std::io::Result<()> {
    use std::io::Write;

    let bytes_per_sample: u32 = 2;
    let channels: u16 = 1;
    let data_len = samples.len() as u32 * bytes_per_sample;

    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    // RIFF chunk
    f.write_all(b"RIFF")?;
    f.write_all(&(36 + data_len).to_le_bytes())?;
    f.write_all(b"WAVE")?;
    // fmt subchunk
    f.write_all(b"fmt ")?;
    f.write_all(&16u32.to_le_bytes())?; // PCM fmt chunk size
    f.write_all(&1u16.to_le_bytes())?; // audio format = PCM
    f.write_all(&channels.to_le_bytes())?;
    f.write_all(&sample_rate.to_le_bytes())?;
    f.write_all(&(sample_rate * bytes_per_sample).to_le_bytes())?; // byte rate
    f.write_all(&(bytes_per_sample as u16).to_le_bytes())?; // block align
    f.write_all(&16u16.to_le_bytes())?; // bits per sample
    // data subchunk
    f.write_all(b"data")?;
    f.write_all(&data_len.to_le_bytes())?;
    for &s in samples {
        let v = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
        f.write_all(&v.to_le_bytes())?;
    }
    f.flush()?;
    Ok(())
}

/// Open the first available MIDI input port and push parsed messages into `queue`.
/// Keep the returned connection alive to keep receiving. Built with
/// `--features midi` (pulls `midir`; on Linux that's ALSA — and anything bridged
/// to it, e.g. network rtpMIDI via raveloxmidi).
#[cfg(feature = "midi")]
pub fn open_midi_input(queue: MidiQueue) -> Option<midir::MidiInputConnection<()>> {
    use midir::{Ignore, MidiInput};

    let mut input = MidiInput::new("microrack").ok()?;
    input.ignore(Ignore::None);
    let ports = input.ports();
    let port = ports.first()?;
    let name = input.port_name(port).unwrap_or_else(|_| "?".to_string());
    eprintln!("MIDI input port: {name}");
    input
        .connect(
            port,
            "microrack-in",
            move |_stamp, bytes, _| {
                if let Some(msg) = MidiMessage::from_bytes(bytes) {
                    if let Ok(mut q) = queue.lock() {
                        q.push_back(msg);
                    }
                }
            },
            (),
        )
        .ok()
}

/// Live audio output via cpal: run the patch in the device callback. Built only
/// with `--features live` (pulls cpal + the platform audio backend). With
/// `--features midi` too, it opens a MIDI input and plays the MIDI patch;
/// otherwise it plays the generative black box.
#[cfg(feature = "live")]
pub fn play(sample_rate: f32, seconds: f32) {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

    let host = cpal::default_host();
    let device = match host.default_output_device() {
        Some(d) => d,
        None => {
            eprintln!("no audio output device available; render to a file instead: microrack render out.wav");
            return;
        }
    };
    eprintln!("output device: {}", device.name().unwrap_or_default());

    // Match the engine's sample rate where possible; else take the device default.
    let mut config = match device.default_output_config() {
        Ok(c) => c,
        Err(e) => {
            eprintln!(
                "no usable audio output here ({e}). This needs real audio hardware \
                 (e.g. the Pi); on this machine use:  microrack render out.wav"
            );
            return;
        }
    };
    if let Ok(supported) = device.supported_output_configs() {
        for r in supported {
            if r.min_sample_rate().0 <= sample_rate as u32
                && sample_rate as u32 <= r.max_sample_rate().0
            {
                config = r.with_sample_rate(cpal::SampleRate(sample_rate as u32));
                break;
            }
        }
    }
    let stream_sr = config.sample_rate().0 as f32;
    let channels = config.channels() as usize;
    eprintln!("stream: {stream_sr} Hz, {channels} ch");

    let err_fn = |e| eprintln!("stream error: {e}");

    #[cfg(feature = "midi")]
    let (mut patch, _midi_conn) = {
        let (patch, queue) = poly_midi_patch(stream_sr, 8);
        let conn = open_midi_input(queue);
        if conn.is_some() {
            eprintln!("MIDI connected — play your controller");
        } else {
            eprintln!("no MIDI input found; patch stays silent until a note arrives");
        }
        (patch, conn)
    };
    #[cfg(not(feature = "midi"))]
    let mut patch = generative_patch_seeded(stream_sr, entropy_seed()); // evolving black box

    let stream = match device.build_output_stream(
        &config.into(),
        move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
            // Interleaved output: one engine sample fanned to all channels.
            for frame in data.chunks_mut(channels) {
                let s = patch.next_sample();
                for out in frame.iter_mut() {
                    *out = s;
                }
            }
        },
        err_fn,
        None,
    ) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("failed to build audio stream: {e}");
            return;
        }
    };

    if let Err(e) = stream.play() {
        eprintln!("failed to start audio stream: {e}");
        return;
    }
    eprintln!("playing for {seconds}s...");
    std::thread::sleep(std::time::Duration::from_secs_f32(seconds));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_renders_nonsilent_bounded_audio() {
        let sr = 44100.0;
        let mut p = demo_patch(sr);
        let buf = render(&mut p, 0.5, sr);
        assert_eq!(buf.len(), 22050);

        let rms = (buf.iter().map(|x| x * x).sum::<f32>() / buf.len() as f32).sqrt();
        assert!(rms > 0.01, "audio should be non-silent, rms = {rms}");
        assert!(buf.iter().all(|x| x.abs() <= 1.0), "samples must be bounded");
    }

    #[test]
    fn generative_patch_is_dynamic_and_bounded() {
        let sr = 44100.0;
        let mut p = generative_patch(sr);
        let buf = render(&mut p, 2.0, sr);

        assert!(buf.iter().all(|x| x.abs() <= 1.0), "samples must be bounded");
        let rms = (buf.iter().map(|x| x * x).sum::<f32>() / buf.len() as f32).sqrt();
        assert!(rms > 0.005, "generative audio should be non-silent, rms = {rms}");

        // It must have dynamics: at least one quiet 10 ms window (a gap between
        // plucks) relative to the overall level — proof the envelope/VCA work.
        let win = sr as usize / 100;
        let has_quiet = buf.chunks(win).any(|chunk| {
            let e = (chunk.iter().map(|x| x * x).sum::<f32>() / chunk.len() as f32).sqrt();
            e < rms * 0.3
        });
        assert!(has_quiet, "expected quiet gaps between plucks (dynamics)");
    }

    #[test]
    fn seed_changes_the_evolution_but_is_reproducible() {
        let sr = 44100.0;
        let a = render(&mut generative_patch_seeded(sr, 1), 0.3, sr);
        let a_again = render(&mut generative_patch_seeded(sr, 1), 0.3, sr);
        let b = render(&mut generative_patch_seeded(sr, 2), 0.3, sr);
        assert_eq!(a, a_again, "same seed must reproduce exactly");
        assert_ne!(a, b, "different seeds must diverge");
    }

    #[test]
    fn wav_roundtrips_to_disk() {
        let dir = std::env::temp_dir();
        let path = dir.join("microrack-test.wav");
        let samples = vec![0.0f32, 0.5, -0.5, 1.0, -1.0];
        write_wav(path.to_str().unwrap(), &samples, 44100).unwrap();
        let meta = std::fs::metadata(&path).unwrap();
        // 44-byte header + 5 samples * 2 bytes = 54 bytes.
        assert_eq!(meta.len(), 44 + samples.len() as u64 * 2);
        let _ = std::fs::remove_file(&path);
    }
}
