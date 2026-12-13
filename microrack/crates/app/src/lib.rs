//! microrack host app library: build a patch, step the engine, and get audio out
//! — either rendered to a WAV file (always available, zero-dependency) or streamed
//! live through cpal (feature `live`).

use microrack_dsp::MidiMessage;
use microrack_engine::{Cable, Engine, Graph, ModuleId};
use microrack_modules::{
    new_queue, Clock, CvToMidi, Env, Lfo, MidiQueue, MidiToCv, Mix, Quantize, Random, Vca, Vcf, Vco,
};

/// The web control surface (`--features web`): a tiny dependency-free HTTP server
/// serving knobs/selectors that drive the live engine. See [`web`].
#[cfg(feature = "web")]
pub mod web;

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

    /// Apply a live [`Control`] change to the generative `targets`, via the
    /// engine's live-param path. Safe to call between samples on the audio thread
    /// (the engine locks the target module internally).
    pub fn apply_control(&self, targets: &GenTargets, c: Control) {
        match c {
            Control::Tempo(hz) => self.engine.set_param(targets.clk, Clock::P_RATE, hz),
            Control::Root(n) => self
                .engine
                .set_param(targets.quant, Quantize::P_ROOT, n as f32),
            Control::Scale(s) => self
                .engine
                .set_param(targets.quant, Quantize::P_SCALE, s as f32),
            Control::Cutoff(hz) => self.engine.set_param(targets.vcf, Vcf::P_CUTOFF, hz),
            Control::Resonance(r) => self.engine.set_param(targets.vcf, Vcf::P_RESONANCE, r),
        }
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

/// The module ids a caller needs to tap into the generative graph: the clock
/// (note timing), the quantizer (melodic pitch), the filter (timbre) and the
/// VCA (audio master out).
struct GenIds {
    clk: ModuleId,
    quant: ModuleId,
    vcf: ModuleId,
    vca: ModuleId,
}

/// Build the generative `clock → random → quantize → VCO → VCF → VCA` graph
/// shared by the audio and MIDI-out patches. Returns the unstarted [`Graph`] plus
/// the [`GenIds`] tap points.
fn build_generative_graph(seed: u64, controls: GenerativeControls) -> (Graph, GenIds) {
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

    (g, GenIds { clk, quant, vcf, vca })
}

/// Live-controllable module targets inside the generative graph — the handles a
/// control surface drives through [`Patch::apply_control`]. Returned alongside
/// the patch by [`generative_patch_live`].
#[derive(Clone, Copy, Debug)]
pub struct GenTargets {
    pub clk: ModuleId,
    pub quant: ModuleId,
    pub vcf: ModuleId,
}

/// One live control change for the generative black box — the vocabulary a
/// control surface (the web UI, and in time the Android MIDI surface) speaks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Control {
    /// Clock rate in Hz (tempo).
    Tempo(f32),
    /// Root note, 0 = C .. 11 = B.
    Root(u8),
    /// Scale index into `microrack_modules::quantize::SCALES`.
    Scale(usize),
    /// Filter base cutoff in Hz (the center the random CV modulates around).
    Cutoff(f32),
    /// Filter resonance, 0.0 .. 0.99.
    Resonance(f32),
}

/// A thread-safe queue of pending [`Control`] changes — pushed by a control
/// surface thread, drained and applied on the audio thread (the same pattern as
/// [`MidiQueue`]). Clone the handle to share it.
pub type ControlQueue = std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<Control>>>;

/// Create an empty shared control queue.
pub fn new_control_queue() -> ControlQueue {
    std::sync::Arc::new(std::sync::Mutex::new(std::collections::VecDeque::new()))
}

/// As [`generative_patch_seeded`], but with explicit live controls applied.
pub fn generative_patch_controlled(
    sample_rate: f32,
    seed: u64,
    controls: GenerativeControls,
) -> Patch {
    generative_patch_live(sample_rate, seed, controls).0
}

/// As [`generative_patch_controlled`], but also returns the [`GenTargets`] a
/// control surface drives live (tempo/root/scale/cutoff/resonance).
pub fn generative_patch_live(
    sample_rate: f32,
    seed: u64,
    controls: GenerativeControls,
) -> (Patch, GenTargets) {
    let (g, ids) = build_generative_graph(seed, controls);
    let mut engine = Engine::new(g, 1);
    engine.set_sample_rate(sample_rate);

    (
        Patch {
            engine,
            out_module: ids.vca,
            out_port: Vca::OUT,
        },
        GenTargets {
            clk: ids.clk,
            quant: ids.quant,
            vcf: ids.vcf,
        },
    )
}

/// The generative black box wired to **drive an external synth over MIDI**: the
/// same `clock → random → quantize → voice` chain, with a [`CvToMidi`] sink
/// tapping the quantized melody pitch and the clock gate. The engine still renders
/// its own audio (via the returned [`Patch`]), but the shared queue now carries the
/// NoteOn/NoteOff stream for a backend to send out a hardware MIDI port.
pub fn generative_midi_patch(
    sample_rate: f32,
    seed: u64,
    controls: GenerativeControls,
) -> (Patch, MidiQueue) {
    let (mut g, ids) = build_generative_graph(seed, controls);

    let sink = CvToMidi::new();
    let queue = sink.queue();
    let sink_id = g.add_module(Box::new(sink));

    // Tap the quantized (in-key) melody pitch and the clock gate into the sink.
    g.add_cable(Cable {
        out_module: ids.quant,
        out_port: Quantize::OUT,
        in_module: sink_id,
        in_port: CvToMidi::PITCH,
    });
    g.add_cable(Cable {
        out_module: ids.clk,
        out_port: Clock::GATE,
        in_module: sink_id,
        in_port: CvToMidi::GATE,
    });

    let mut engine = Engine::new(g, 1);
    engine.set_sample_rate(sample_rate);

    (
        Patch {
            engine,
            out_module: ids.vca,
            out_port: Vca::OUT,
        },
        queue,
    )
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

/// Choose a MIDI input port. With a `filter`, picks the first port whose name
/// contains it (case-insensitive) — e.g. `"nanoPAD2"` or `"CRAVE"` — and returns
/// `None` if nothing matches (so we never silently grab the wrong device). With
/// no filter, skips the ALSA "Midi Through" loopback and takes the first real
/// device, falling back to the very first port if that's all there is.
/// Choose a port index from a list of port names (shared by the MIDI in and out
/// paths). With a `filter`, picks the first name containing it (case-insensitive),
/// or `None` if nothing matches — so we never silently grab the wrong device. An
/// empty/whitespace filter means "no filter": skip the ALSA "Midi Through"
/// loopback and take the first real device, falling back to the first port.
fn pick_port_index(names: &[String], filter: Option<&str>) -> Option<usize> {
    if let Some(f) = filter.filter(|f| !f.trim().is_empty()) {
        let f = f.trim().to_lowercase();
        return names.iter().position(|n| n.to_lowercase().contains(&f));
    }
    names
        .iter()
        .position(|n| !n.to_lowercase().contains("through"))
        .or(if names.is_empty() { None } else { Some(0) })
}

#[cfg(feature = "midi")]
fn pick_midi_port(
    input: &midir::MidiInput,
    ports: &[midir::MidiInputPort],
    filter: Option<&str>,
) -> Option<midir::MidiInputPort> {
    let names: Vec<String> = ports
        .iter()
        .map(|p| input.port_name(p).unwrap_or_default())
        .collect();
    pick_port_index(&names, filter).map(|i| ports[i].clone())
}

/// List the available MIDI input ports to stderr (a runtime diagnostic).
#[cfg(feature = "midi")]
fn list_midi_ports(input: &midir::MidiInput, ports: &[midir::MidiInputPort]) {
    eprintln!("available MIDI inputs ({}):", ports.len());
    for p in ports {
        eprintln!("  - {}", input.port_name(p).unwrap_or_else(|_| "?".into()));
    }
}

/// Open a MIDI input port (see [`pick_midi_port`] for `filter`) and push parsed
/// messages into `queue`. Keep the returned connection alive to keep receiving.
/// Built with `--features midi` (pulls `midir`; on Linux that's ALSA — and
/// anything bridged to it, e.g. network rtpMIDI via raveloxmidi).
#[cfg(feature = "midi")]
pub fn open_midi_input(
    queue: MidiQueue,
    filter: Option<&str>,
) -> Option<midir::MidiInputConnection<()>> {
    use midir::{Ignore, MidiInput};

    let mut input = MidiInput::new("microrack").ok()?;
    input.ignore(Ignore::None);
    let ports = input.ports();
    if ports.is_empty() {
        eprintln!("no MIDI input ports found");
        return None;
    }
    list_midi_ports(&input, &ports);
    let port = match pick_midi_port(&input, &ports, filter) {
        Some(p) => p,
        None => {
            eprintln!("no MIDI input port matching {filter:?}");
            return None;
        }
    };
    let name = input.port_name(&port).unwrap_or_else(|_| "?".to_string());
    eprintln!("MIDI input port: {name}");
    input
        .connect(
            &port,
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

/// Open a MIDI **output** connection to the first port matching `filter` (same
/// selection rule as the input: an empty filter skips "Midi Through" and takes the
/// first real device). Send bytes with `conn.send(&msg.to_bytes())`.
#[cfg(feature = "midi")]
pub fn open_midi_output(filter: Option<&str>) -> Option<midir::MidiOutputConnection> {
    use midir::MidiOutput;

    let output = MidiOutput::new("microrack").ok()?;
    let ports = output.ports();
    if ports.is_empty() {
        eprintln!("no MIDI output ports found");
        return None;
    }
    let names: Vec<String> = ports
        .iter()
        .map(|p| output.port_name(p).unwrap_or_default())
        .collect();
    eprintln!("available MIDI outputs ({}):", names.len());
    for n in &names {
        eprintln!("  - {n}");
    }
    let idx = match pick_port_index(&names, filter) {
        Some(i) => i,
        None => {
            eprintln!("no MIDI output port matching {filter:?}");
            return None;
        }
    };
    eprintln!("MIDI output port: {}", names[idx]);
    output.connect(&ports[idx], "microrack-out").ok()
}

/// Run the generative engine in real time and **send its melody out a hardware
/// MIDI port** — microrack playing an external synth (e.g. a Crave). Picks the
/// output with `out_filter` (empty = first non-"through" device). Advances the
/// engine block-by-block, pacing to wall-clock, draining the note queue to the
/// port, and finally sends NoteOff for anything still sounding so nothing hangs.
#[cfg(feature = "midi")]
pub fn send_generative_midi(seconds: f32, out_filter: Option<&str>, seed: u64, scale: usize) {
    let sample_rate = 44_100.0_f32;
    let controls = GenerativeControls {
        scale,
        ..GenerativeControls::default()
    };
    let (mut patch, out_queue) = generative_midi_patch(sample_rate, seed, controls);

    let mut conn = match open_midi_output(out_filter) {
        Some(c) => c,
        None => {
            eprintln!("no MIDI output; nothing to drive");
            return;
        }
    };
    eprintln!("driving MIDI out for {seconds}s (seed {seed}, scale {scale})...");

    let block = 64usize;
    let block_dt = std::time::Duration::from_secs_f32(block as f32 / sample_rate);
    let total_blocks = ((seconds * sample_rate) / block as f32).ceil() as u64;
    let mut next = std::time::Instant::now();
    let mut active: Vec<u8> = Vec::new(); // notes currently sounding, for cleanup

    for _ in 0..total_blocks {
        for _ in 0..block {
            patch.next_sample();
        }
        // Drain under the lock, then send without holding it.
        let msgs: Vec<MidiMessage> = match out_queue.lock() {
            Ok(mut q) => q.drain(..).collect(),
            Err(_) => Vec::new(),
        };
        for msg in msgs {
            match msg {
                MidiMessage::NoteOn { note, .. } => {
                    if !active.contains(&note) {
                        active.push(note);
                    }
                }
                MidiMessage::NoteOff { note } => active.retain(|&n| n != note),
                _ => {}
            }
            let _ = conn.send(&msg.to_bytes());
        }

        next += block_dt;
        let now = std::time::Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        } else {
            next = now; // fell behind; don't try to catch up in a burst
        }
    }

    // All-notes-off so nothing is left hanging on the external synth.
    for note in active {
        let _ = conn.send(&MidiMessage::NoteOff { note }.to_bytes());
    }
    eprintln!("done.");
}

/// Open a MIDI input and print every incoming message to stderr for `seconds` —
/// a hardware diagnostic that proves the device → midir path independently of
/// audio. Decodes note-on/off where possible; always shows the raw bytes.
#[cfg(feature = "midi")]
pub fn monitor_midi(filter: Option<&str>, seconds: f32) {
    use midir::{Ignore, MidiInput};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;

    let mut input = match MidiInput::new("microrack-mon") {
        Ok(i) => i,
        Err(e) => {
            eprintln!("no MIDI available: {e}");
            return;
        }
    };
    input.ignore(Ignore::None);
    let ports = input.ports();
    if ports.is_empty() {
        eprintln!("no MIDI input ports found");
        return;
    }
    list_midi_ports(&input, &ports);
    let port = match pick_midi_port(&input, &ports, filter) {
        Some(p) => p,
        None => {
            eprintln!("no MIDI input port matching {filter:?}");
            return;
        }
    };
    let name = input.port_name(&port).unwrap_or_else(|_| "?".to_string());
    eprintln!("monitoring: {name}  — play the device for {seconds}s");

    let notes = Arc::new(AtomicU64::new(0));
    let clock = Arc::new(AtomicU64::new(0));
    let (n, k) = (notes.clone(), clock.clone());
    let _conn = match input.connect(
        &port,
        "microrack-mon",
        move |stamp, bytes, _| {
            // Suppress single-byte real-time messages (clock 0xF8 … reset 0xFF) in the
            // log — they'd bury note events — but still count them.
            if bytes.len() == 1 && bytes[0] >= 0xF8 {
                k.fetch_add(1, Ordering::Relaxed);
                return;
            }
            n.fetch_add(1, Ordering::Relaxed);
            let decoded = MidiMessage::from_bytes(bytes);
            eprintln!("  t={stamp:<10} bytes={bytes:02x?}  -> {decoded:?}");
        },
        (),
    ) {
        Ok(conn) => conn,
        Err(e) => {
            eprintln!("failed to connect MIDI input: {e}");
            return;
        }
    };
    std::thread::sleep(std::time::Duration::from_secs_f32(seconds));
    eprintln!(
        "received {} note/CC message(s), {} real-time (clock/etc.)",
        notes.load(Ordering::Relaxed),
        clock.load(Ordering::Relaxed)
    );
}

/// Select an output device and a stream config at (or near) `sample_rate`,
/// printing what it picked. Shared by [`play`] and [`run`]. Returns `None`
/// (after an explanatory message) when there is no usable audio hardware.
#[cfg(feature = "live")]
fn open_audio_output(sample_rate: f32) -> Option<(cpal::Device, cpal::SupportedStreamConfig)> {
    use cpal::traits::{DeviceTrait, HostTrait};

    let host = cpal::default_host();
    let device = match host.default_output_device() {
        Some(d) => d,
        None => {
            eprintln!("no audio output device available; render to a file instead: microrack render out.wav");
            return None;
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
            return None;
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
    Some((device, config))
}

/// Live audio output via cpal: run the patch in the device callback. Built only
/// with `--features live` (pulls cpal + the platform audio backend). With
/// `--features midi` too, it opens a MIDI input and plays the MIDI patch;
/// otherwise it plays the generative black box. `midi_filter` selects the input
/// port by name substring (see [`pick_midi_port`]); ignored without `midi`.
#[cfg(feature = "live")]
#[cfg_attr(not(feature = "midi"), allow(unused_variables))]
pub fn play(sample_rate: f32, seconds: f32, midi_filter: Option<&str>) {
    use cpal::traits::{DeviceTrait, StreamTrait};

    let (device, config) = match open_audio_output(sample_rate) {
        Some(x) => x,
        None => return,
    };
    let stream_sr = config.sample_rate().0 as f32;
    let channels = config.channels() as usize;
    eprintln!("stream: {stream_sr} Hz, {channels} ch");

    let err_fn = |e| eprintln!("stream error: {e}");

    #[cfg(feature = "midi")]
    let (mut patch, _midi_conn) = {
        let (patch, queue) = poly_midi_patch(stream_sr, 8);
        let conn = open_midi_input(queue, midi_filter);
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

/// microrack's curated, **fixed** module set — the complete palette the box
/// ships with (no dynamic loading, à la Cardinal MINI). Each entry is a module
/// name and its one-line role; `microrack modules` prints this. These are the
/// building blocks every [`Preset`] is wired from.
pub const MODULES: &[(&str, &str)] = &[
    ("VCO", "voltage-controlled oscillator (sine/saw/square, 1 V/oct, poly)"),
    ("VCF", "resonant state-variable filter with CV cutoff"),
    ("VCA", "voltage-controlled amplifier"),
    ("Env", "gate-driven ADSR envelope (poly)"),
    ("LFO", "low-frequency oscillator for slow modulation"),
    ("Clock", "pulse clock at a settable rate — the heartbeat"),
    ("Random", "clocked random CV, stepped + slewed outputs"),
    ("Quantize", "snap pitch CV to a root + scale (major/minor/pentatonic)"),
    ("Mix", "sum and attenuate signals to one output"),
    ("MidiToCv", "MIDI in → pitch/gate/velocity/mod CV (poly)"),
    ("CvToMidi", "pitch + gate CV → a MIDI note stream out"),
];

/// A curated, ready-to-play patch built from the fixed [`MODULES`] set — the
/// presets the box ships with. **Generative** presets self-play (the black box);
/// **playable** presets want a MIDI controller. Selectable by name from the CLI
/// (`microrack run <name>`) or the boot daemon (`MICRORACK_PATCH=<name>`), so a
/// character can be chosen without a rebuild. See `microrack patches`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    /// Generative black box: minor-pentatonic drift, medium tempo (the default).
    Drift,
    /// Generative black box: major-pentatonic, slower and airier — brighter mood.
    Bloom,
    /// Generative black box: full minor scale, slow — a darker, moodier wander.
    Haze,
    /// Playable 8-voice polyphonic synth (needs a MIDI input).
    Poly,
    /// Playable monophonic synth (needs a MIDI input).
    Mono,
}

impl Preset {
    /// Every preset, in listing order.
    pub const ALL: [Preset; 5] = [
        Preset::Drift,
        Preset::Bloom,
        Preset::Haze,
        Preset::Poly,
        Preset::Mono,
    ];

    /// The canonical lower-case name (what `parse` accepts and listings show).
    pub fn name(self) -> &'static str {
        match self {
            Preset::Drift => "drift",
            Preset::Bloom => "bloom",
            Preset::Haze => "haze",
            Preset::Poly => "poly",
            Preset::Mono => "mono",
        }
    }

    /// One-line description for `microrack patches`.
    pub fn description(self) -> &'static str {
        match self {
            Preset::Drift => "self-playing black box — minor-pentatonic drift (default)",
            Preset::Bloom => "self-playing black box — bright major-pentatonic, slower",
            Preset::Haze => "self-playing black box — dark minor scale, slow wander",
            Preset::Poly => "playable 8-voice poly synth (needs MIDI input)",
            Preset::Mono => "playable mono synth (needs MIDI input)",
        }
    }

    /// Parse a preset name, case/whitespace-insensitively. `generative`/`default`
    /// are aliases for [`Preset::Drift`]. Unknown names return `None`.
    pub fn parse(s: &str) -> Option<Preset> {
        match s.trim().to_ascii_lowercase().as_str() {
            "drift" | "generative" | "default" => Some(Preset::Drift),
            "bloom" => Some(Preset::Bloom),
            "haze" => Some(Preset::Haze),
            "poly" => Some(Preset::Poly),
            "mono" => Some(Preset::Mono),
            _ => None,
        }
    }

    /// Whether the preset self-plays (true) or needs a MIDI controller (false).
    pub fn is_generative(self) -> bool {
        matches!(self, Preset::Drift | Preset::Bloom | Preset::Haze)
    }

    /// Base generative controls — the preset's scale/root/tempo character.
    /// (Playable presets return the defaults; their controls are unused.)
    /// `MICRORACK_RATE`/`ROOT`/`SCALE` env vars override individual fields.
    fn base_controls(self) -> GenerativeControls {
        match self {
            // Drift matches the historical default exactly (scale 3 = Min Pent).
            Preset::Drift => GenerativeControls { clock_rate: 3.0, root: 0, scale: 3 },
            Preset::Bloom => GenerativeControls { clock_rate: 2.0, root: 0, scale: 4 },
            Preset::Haze => GenerativeControls { clock_rate: 1.2, root: 0, scale: 2 },
            Preset::Poly | Preset::Mono => GenerativeControls::default(),
        }
    }

    /// Polyphony for a playable preset (1 = mono).
    pub fn voices(self) -> usize {
        match self {
            Preset::Poly => 8,
            _ => 1,
        }
    }
}

/// What the long-running [`run`] daemon does when it starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunMode {
    /// Generative black box through the Pi's own audio output (the default).
    Audio,
    /// Generative black box driving an external synth over a hardware MIDI OUT port.
    MidiOut,
}

impl RunMode {
    /// Parse a mode name, case/whitespace-insensitively: `audio`, or
    /// `midi`/`midiout`/`midi-out`. Unknown names return `None`.
    pub fn parse(s: &str) -> Option<RunMode> {
        match s.trim().to_ascii_lowercase().as_str() {
            "audio" => Some(RunMode::Audio),
            "midi" | "midiout" | "midi-out" | "midi_out" => Some(RunMode::MidiOut),
            _ => None,
        }
    }
}

/// Configuration for the [`run`] daemon. Built from the environment with
/// [`RunConfig::from_env`] so the systemd unit can set it without a rebuild;
/// the CLI may then override the mode and MIDI port.
#[derive(Clone, Debug)]
pub struct RunConfig {
    /// Which ready patch to play (generative character or playable synth).
    pub preset: Preset,
    pub mode: RunMode,
    pub controls: GenerativeControls,
    pub seed: u64,
    /// MIDI port name substring. For [`RunMode::MidiOut`] it picks the output
    /// port; for a playable preset it picks the input port. `None` = first real.
    pub midi_port: Option<String>,
    /// If set, serve the web control surface on this port (generative audio only).
    /// `None` = no surface. See [`web`].
    pub web: Option<u16>,
}

impl RunConfig {
    /// Read configuration from `MICRORACK_*` environment variables, falling back
    /// to sensible defaults (audio mode, an entropy seed, the default scale/root/
    /// rate). Empty or unparseable values are treated as unset.
    pub fn from_env() -> RunConfig {
        let env = |k: &str| std::env::var(k).ok().filter(|s| !s.trim().is_empty());

        let preset = env("MICRORACK_PATCH")
            .and_then(|s| Preset::parse(&s))
            .unwrap_or(Preset::Drift);
        let mode = env("MICRORACK_MODE")
            .and_then(|s| RunMode::parse(&s))
            .unwrap_or(RunMode::Audio);
        let seed = env("MICRORACK_SEED")
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or_else(entropy_seed);

        // Start from the preset's character, then let explicit env vars win.
        let mut controls = preset.base_controls();
        if let Some(v) = env("MICRORACK_RATE").and_then(|s| s.trim().parse::<f32>().ok()) {
            if v > 0.0 {
                controls.clock_rate = v;
            }
        }
        if let Some(v) = env("MICRORACK_ROOT").and_then(|s| s.trim().parse::<u8>().ok()) {
            controls.root = v % 12;
        }
        if let Some(v) = env("MICRORACK_SCALE").and_then(|s| s.trim().parse::<usize>().ok()) {
            controls.scale = v;
        }

        // MICRORACK_WEB: a port number, or a truthy word for the default port.
        let web = env("MICRORACK_WEB").and_then(|s| parse_web_port(&s));

        RunConfig {
            preset,
            mode,
            controls,
            seed,
            midi_port: env("MICRORACK_MIDI_PORT"),
            web,
        }
    }
}

/// The web control surface's default port.
pub const DEFAULT_WEB_PORT: u16 = 8080;

/// Parse a `MICRORACK_WEB` / `--web` value: an explicit port number, or a truthy
/// word (`1`/`on`/`true`/`yes`) meaning [`DEFAULT_WEB_PORT`]. Anything else (incl.
/// `0`/`off`/`false`) means "off" → `None`.
pub fn parse_web_port(s: &str) -> Option<u16> {
    let s = s.trim().to_ascii_lowercase();
    if let Ok(p) = s.parse::<u16>() {
        return (p != 0).then_some(p);
    }
    matches!(s.as_str(), "on" | "true" | "yes").then_some(DEFAULT_WEB_PORT)
}

/// The boot/daemon entry point: build the generative black box and play it
/// **indefinitely**, until SIGINT/SIGTERM (so `systemctl stop` is clean). In
/// [`RunMode::MidiOut`] it drives an external synth instead of the Pi's audio and
/// sends all-notes-off on shutdown so nothing hangs. This is what the systemd
/// service launches.
#[cfg(feature = "live")]
pub fn run(config: RunConfig) {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    let running = Arc::new(AtomicBool::new(true));
    {
        let r = Arc::clone(&running);
        if let Err(e) = ctrlc::set_handler(move || r.store(false, Ordering::SeqCst)) {
            eprintln!("warning: could not install signal handler ({e}); stop may be abrupt");
        }
    }

    if config.preset.is_generative() {
        // Self-playing black box — out the Pi's audio, or driving a MIDI synth.
        match config.mode {
            RunMode::Audio => {
                // The web control surface drives the audio box live (if enabled).
                let control = start_web_surface(&config);
                run_audio(&running, &config, control);
            }
            #[cfg(feature = "midi")]
            RunMode::MidiOut => run_midi_out(&running, &config),
            #[cfg(not(feature = "midi"))]
            RunMode::MidiOut => {
                eprintln!(
                    "MidiOut mode needs the `midi` feature; built without it — playing audio instead."
                );
                run_audio(&running, &config, start_web_surface(&config));
            }
        }
    } else {
        // Playable preset (poly/mono) — audio out with a live MIDI input.
        #[cfg(feature = "midi")]
        run_playable(&running, &config);
        #[cfg(not(feature = "midi"))]
        {
            eprintln!(
                "the `{}` preset needs the `midi` feature (MIDI input); built without it \
                 — playing the generative black box instead.",
                config.preset.name()
            );
            run_audio(&running, &config, start_web_surface(&config));
        }
    }
}

/// Start the web control surface if [`RunConfig::web`] is set, returning the
/// [`ControlQueue`] the audio thread should drain (and `None` when disabled, or
/// when the build has no `web` feature). The server runs on a detached thread and
/// dies with the process on shutdown.
#[cfg(feature = "live")]
fn start_web_surface(config: &RunConfig) -> Option<ControlQueue> {
    let port = config.web?;
    #[cfg(feature = "web")]
    {
        use std::sync::{Arc, Mutex};
        let queue = new_control_queue();
        let state = Arc::new(Mutex::new(web::SurfaceState::from_controls(&config.controls)));
        let q = queue.clone();
        let _ = std::thread::Builder::new()
            .name("microrack-web".into())
            .spawn(move || {
                if let Err(e) = web::serve(port, q, state) {
                    eprintln!("control surface: could not start on port {port}: {e}");
                }
            });
        Some(queue)
    }
    #[cfg(not(feature = "web"))]
    {
        let _ = port;
        eprintln!(
            "MICRORACK_WEB is set, but this build has no `web` feature — rebuild with --features web"
        );
        None
    }
}

/// Generative black box out the Pi's audio, until `running` clears. When a
/// `control` queue is given (the web surface), it is drained each audio callback
/// and applied live to the engine.
#[cfg(feature = "live")]
fn run_audio(
    running: &std::sync::atomic::AtomicBool,
    config: &RunConfig,
    control: Option<ControlQueue>,
) {
    use cpal::traits::{DeviceTrait, StreamTrait};
    use std::sync::atomic::Ordering;

    let sample_rate = 44_100.0_f32;
    let (device, cfg) = match open_audio_output(sample_rate) {
        Some(x) => x,
        None => return,
    };
    let stream_sr = cfg.sample_rate().0 as f32;
    let channels = cfg.channels() as usize;
    eprintln!("stream: {stream_sr} Hz, {channels} ch");

    let (mut patch, targets) = generative_patch_live(stream_sr, config.seed, config.controls);
    eprintln!(
        "microrack: {} — generative black box (seed {}, scale {}) — playing (stop to quit).",
        config.preset.name(),
        config.seed,
        config.controls.scale
    );

    let err_fn = |e| eprintln!("stream error: {e}");
    let stream = match device.build_output_stream(
        &cfg.into(),
        move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
            // Apply any pending control-surface changes, then render the block.
            if let Some(q) = &control {
                if let Ok(mut q) = q.lock() {
                    while let Some(c) = q.pop_front() {
                        patch.apply_control(&targets, c);
                    }
                }
            }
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

    while running.load(Ordering::SeqCst) {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    eprintln!("microrack: stopping.");
}

/// Generative black box driving a hardware MIDI OUT port, until `running` clears;
/// sends all-notes-off on the way out so nothing hangs on the external synth.
#[cfg(all(feature = "live", feature = "midi"))]
fn run_midi_out(running: &std::sync::atomic::AtomicBool, config: &RunConfig) {
    use std::sync::atomic::Ordering;

    let sample_rate = 44_100.0_f32;
    let (mut patch, out_queue) = generative_midi_patch(sample_rate, config.seed, config.controls);

    let mut conn = match open_midi_output(config.midi_port.as_deref()) {
        Some(c) => c,
        None => {
            eprintln!("no MIDI output; nothing to drive");
            return;
        }
    };
    eprintln!(
        "microrack: driving MIDI out — seed {}, scale {} — (stop to quit).",
        config.seed, config.controls.scale
    );

    let block = 64usize;
    let block_dt = std::time::Duration::from_secs_f32(block as f32 / sample_rate);
    let mut next = std::time::Instant::now();
    let mut active: Vec<u8> = Vec::new(); // notes currently sounding, for cleanup

    while running.load(Ordering::SeqCst) {
        for _ in 0..block {
            patch.next_sample();
        }
        // Drain under the lock, then send without holding it.
        let msgs: Vec<MidiMessage> = match out_queue.lock() {
            Ok(mut q) => q.drain(..).collect(),
            Err(_) => Vec::new(),
        };
        for msg in msgs {
            match msg {
                MidiMessage::NoteOn { note, .. } => {
                    if !active.contains(&note) {
                        active.push(note);
                    }
                }
                MidiMessage::NoteOff { note } => active.retain(|&n| n != note),
                _ => {}
            }
            let _ = conn.send(&msg.to_bytes());
        }

        next += block_dt;
        let now = std::time::Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        } else {
            next = now; // fell behind; don't catch up in a burst
        }
    }

    for note in active {
        let _ = conn.send(&MidiMessage::NoteOff { note }.to_bytes());
    }
    eprintln!("microrack: stopping (all notes off).");
}

/// A playable preset (poly/mono) out the Pi's audio, with a live MIDI input, until
/// `running` clears. Opens the input port by [`RunConfig::midi_port`] substring;
/// stays silent until a note arrives if nothing is connected yet.
#[cfg(all(feature = "live", feature = "midi"))]
fn run_playable(running: &std::sync::atomic::AtomicBool, config: &RunConfig) {
    use cpal::traits::{DeviceTrait, StreamTrait};
    use std::sync::atomic::Ordering;

    let sample_rate = 44_100.0_f32;
    let (device, cfg) = match open_audio_output(sample_rate) {
        Some(x) => x,
        None => return,
    };
    let stream_sr = cfg.sample_rate().0 as f32;
    let channels = cfg.channels() as usize;
    eprintln!("stream: {stream_sr} Hz, {channels} ch");

    let (mut patch, queue) = match config.preset {
        Preset::Poly => poly_midi_patch(stream_sr, config.preset.voices()),
        _ => midi_patch(stream_sr),
    };
    // Keep the connection alive for the lifetime of the run.
    let _conn = open_midi_input(queue, config.midi_port.as_deref());
    if _conn.is_some() {
        eprintln!(
            "microrack: {} — MIDI connected, play your controller (stop to quit).",
            config.preset.name()
        );
    } else {
        eprintln!(
            "microrack: {} — no MIDI input yet; silent until a note arrives (stop to quit).",
            config.preset.name()
        );
    }

    let err_fn = |e| eprintln!("stream error: {e}");
    let stream = match device.build_output_stream(
        &cfg.into(),
        move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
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

    while running.load(Ordering::SeqCst) {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    eprintln!("microrack: stopping.");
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

    #[test]
    fn port_filter_matches_by_substring_case_insensitively() {
        let names = vec![
            "Midi Through:Midi Through Port-0".to_string(),
            "CRAVE:CRAVE MIDI 1".to_string(),
            "nanoPAD2:nanoPAD2 _ CTRL".to_string(),
        ];
        assert_eq!(pick_port_index(&names, Some("crave")), Some(1));
        assert_eq!(pick_port_index(&names, Some("nanoPAD2")), Some(2));
        assert_eq!(pick_port_index(&names, Some("nope")), None);
    }

    #[test]
    fn empty_filter_skips_midi_through() {
        let names = vec![
            "Midi Through:Midi Through Port-0".to_string(),
            "CRAVE:CRAVE MIDI 1".to_string(),
        ];
        // Empty/whitespace filter = "no filter": take the first real device.
        assert_eq!(pick_port_index(&names, None), Some(1));
        assert_eq!(pick_port_index(&names, Some("")), Some(1));
        assert_eq!(pick_port_index(&names, Some("   ")), Some(1));
        // If every port is a Through loopback, fall back to the first.
        let only_through = vec!["Midi Through:Port-0".to_string()];
        assert_eq!(pick_port_index(&only_through, None), Some(0));
        assert_eq!(pick_port_index(&[], None), None);
    }

    #[test]
    fn generative_midi_patch_emits_notes() {
        let sr = 44100.0;
        let (mut patch, queue) = generative_midi_patch(sr, 1, GenerativeControls::default());
        // Run two seconds of engine time; the clock should fire several notes.
        for _ in 0..(sr as usize * 2) {
            patch.next_sample();
        }
        let msgs: Vec<MidiMessage> = queue.lock().unwrap().drain(..).collect();
        let note_ons = msgs
            .iter()
            .filter(|m| matches!(m, MidiMessage::NoteOn { .. }))
            .count();
        let note_offs = msgs
            .iter()
            .filter(|m| matches!(m, MidiMessage::NoteOff { .. }))
            .count();
        assert!(note_ons >= 2, "expected several notes in 2s, got {note_ons}");
        // Every note that started should also have stopped (no hung notes).
        assert!(
            note_offs >= note_ons - 1,
            "note-ons {note_ons} should be matched by note-offs {note_offs}"
        );
        // Emitted notes must be valid MIDI pitches.
        for m in &msgs {
            if let MidiMessage::NoteOn { note, .. } = m {
                assert!(*note <= 127);
            }
        }
    }

    #[test]
    fn preset_parses_and_catalog_round_trips() {
        assert_eq!(Preset::parse("drift"), Some(Preset::Drift));
        assert_eq!(Preset::parse("DEFAULT"), Some(Preset::Drift));
        assert_eq!(Preset::parse("generative"), Some(Preset::Drift));
        assert_eq!(Preset::parse(" poly "), Some(Preset::Poly));
        assert_eq!(Preset::parse("mono"), Some(Preset::Mono));
        assert_eq!(Preset::parse("nope"), None);
        // Every preset parses back from its own name and has a description.
        for p in Preset::ALL {
            assert_eq!(Preset::parse(p.name()), Some(p), "{} must parse", p.name());
            assert!(!p.description().is_empty(), "{} needs a description", p.name());
        }
        // Drift must stay byte-identical to the historical default controls.
        let d = GenerativeControls::default();
        let b = Preset::Drift.base_controls();
        assert_eq!((d.scale, d.root, d.clock_rate), (b.scale, b.root, b.clock_rate));
    }

    #[test]
    fn generative_presets_render_nonsilent_bounded_audio() {
        let sr = 44100.0;
        for p in Preset::ALL.into_iter().filter(|p| p.is_generative()) {
            let mut patch = generative_patch_controlled(sr, 42, p.base_controls());
            let buf = render(&mut patch, 1.5, sr);
            assert!(buf.iter().all(|x| x.abs() <= 1.0), "{} must be bounded", p.name());
            let rms = (buf.iter().map(|x| x * x).sum::<f32>() / buf.len() as f32).sqrt();
            assert!(rms > 0.005, "{} should be non-silent, rms = {rms}", p.name());
        }
    }

    #[test]
    fn module_catalog_lists_the_fixed_set() {
        assert_eq!(MODULES.len(), 11, "the curated set is 11 modules");
        assert!(MODULES.iter().any(|(n, _)| *n == "VCO"));
        assert!(MODULES.iter().any(|(n, _)| *n == "MidiToCv"));
        assert!(MODULES.iter().all(|(n, d)| !n.is_empty() && !d.is_empty()));
    }

    #[test]
    fn run_mode_parses_names() {
        assert_eq!(RunMode::parse("audio"), Some(RunMode::Audio));
        assert_eq!(RunMode::parse("AUDIO"), Some(RunMode::Audio));
        assert_eq!(RunMode::parse(" midi "), Some(RunMode::MidiOut));
        assert_eq!(RunMode::parse("midiout"), Some(RunMode::MidiOut));
        assert_eq!(RunMode::parse("midi-out"), Some(RunMode::MidiOut));
        assert_eq!(RunMode::parse("nonsense"), None);
    }
}
