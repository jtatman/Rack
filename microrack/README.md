# microrack

A **micro-clone of VCV Rack**, built in Rust from subsystems traced out of the
upstream C++ source. It **makes sound, and makes it on its own**: a generative
"black box" patch — a clock plucking a VCO→VCF→VCA voice while clocked random
sources wander the (scale-quantized) pitch and morph the filter — renders to a WAV or streams live
through [cpal](https://crates.io/crates/cpal) (the shortest route to hearing it
on a Pi). The VCO **and VCF** are **SIMD-polyphonic** — 16 voices as 4 × `F32x4`,
the key CPU win for the Pi — and it **plays polyphonically from MIDI**: a
controller (or network rtpMIDI on the Pi) drives voices spread across the SIMD
lanes. And it has a **GUI**: a module panel with a live oscilloscope, drawn
through a backend seam with a headless CPU renderer (PNG) and a **femtovg GL
window** (the OpenGL/NanoVG path, feature `gl`). The GUI draws the whole
generative patch as a **rack**: labelled module panels with knobs and colour-coded
in/out jacks, wired by drooping patch cables (text via
[ab_glyph](https://crates.io/crates/ab_glyph), so it renders anywhere).

The **core crates are zero-dependency** and `cargo test` anywhere, offline, with
no GPU (**63 tests, all green**); the optional `live`/`midi`/`gl` features pull
cpal / midir / femtovg + the platform backends.

## Layout

| Crate | Role | Status |
|-------|------|--------|
| [`crates/engine`](crates/engine) | real-time graph engine (`rack-engine-worker-barrier-recipe`) | **Real + tested** |
| [`crates/dsp`](crates/dsp) | DSP primitives (`osc-cv-fundamentals-for-microclone`) | **Real + tested** |
| [`crates/modules`](crates/modules) | modules: VCO, VCF, LFO, Clock, Random, Env, VCA | **Real + tested** |
| [`crates/render`](crates/render) | the UI `Renderer` seam + `scene` (`rack-gui-cross-platform-render-recipe`) | **Real + tested** |
| [`crates/app`](crates/app) | host app: WAV/MIDI render + live cpal/midir | **Real + tested** |
| [`crates/gui`](crates/gui) | GUI: labelled rack (tiny-skia CPU PNG) + femtovg GL window | **CPU verified; GL builds/runs** |

(The names in parentheses are `bd` memories in the parent repo, e.g. `bd memories osc-cv`.)

### `crates/engine` — the real-time graph engine

A safe Rust port of VCV's audio engine (`src/engine/Engine.cpp`):

- **`barrier.rs`** — `SpinBarrier` (pure-atomic, multi-phase) and `HybridBarrier`
  (spins, but `yield_now()` drops all threads to a condvar when idle). These run
  ~`2 × sampleRate` times/second, so they spin instead of taking mutexes.
- **`module.rs`** — `Port` (16-channel), `ProcessArgs`, the `Module` trait, and
  `ParamInfo`: modules expose **live params** (`set_param`/`param_info`) a host,
  CLI, or context-menu can read and drive.
- **`engine.rs`** — `Graph` builder + `Engine`. Per sample: two barrier
  rendezvous (entry `engine_barrier`, exit `worker_barrier`) with **lock-free
  work-stealing** (a single atomic index hands modules to threads,
  first-come-first-served), then single-threaded cable propagation.

Tests prove: barriers synchronise every thread each round; every module is
processed exactly once per frame at 1/2/4/6 threads; cables carry a 1-sample
latency.

**Faithful simplifications** (documented in-code): modules are wrapped in
(uncontended) `Mutex`es instead of raw pointers; cable propagation has no
polyphonic/stackable summing; `thread_count` is fixed at engine start.

**Open subtlety carried over from upstream** (see the barrier recipe): workers
idle between blocks on the *entry* `SpinBarrier` while `yield()` targets the
*exit* `HybridBarrier`. The scaffold reproduces this faithfully; resolve it
before relying on the idle/power path.

### `crates/render` — framebuffer-cached vector UI

The backend-agnostic half of VCV's render recipe (`FramebufferWidget`):

- **`math.rs`** — just enough `Vec2`/`Rect`.
- **`framebuffer.rs`** — `FramebufferCache`: the re-render *decision* (dirty on
  subpixel move ≥ 0.1px, zoom change, or viewport leaving the cached clip box).
  Pure math, fully tested.
- **`renderer.rs`** — the `Renderer` trait: the GL/NanoVG seam (rounded rects,
  circles, polylines, **text** with `TextAlign`, framebuffer blit), each mapped
  to its NanoVG call. `NoopRenderer` exercises the control flow headlessly.
- **`scene.rs`** — `draw_module_panel` (one panel, title, ports, live
  oscilloscope) and `draw_rack` (a row of labelled `ModuleView`s — title, knobs,
  in/out jacks — wired by `CableView` patch cables), drawn with trait calls and
  tested via `NoopRenderer`.

### `crates/dsp` — the DSP primitive library

The "thin module over a shared dsp library" pattern from Bogaudio/Fundamental:

- **`phasor.rs`** — normalised phase accumulator (keeps its increment for BLEP).
- **`oscillator.rs`** — band-limited sine/saw/square via **PolyBLEP** (table-free,
  the pragmatic micro choice vs VCV's MinBLEP).
- **`filter.rs`** — `OnePole`, a TPT **state-variable filter** `Svf`, and its
  4-voice SIMD twin `SvfX4` (the VCF).
- **`envelope.rs`** — linear `Adsr`.
- **`noise.rs`** — xorshift `WhiteNoise` + `SampleHold` (the CV-randomizer core).
- **`midi.rs`** — `MidiMessage` (+ a raw-byte parser), the mono `MidiVoice`, and
  `PolyMidiVoice` — a rotate-allocation voice assigner for polyphony.
- **`quantizer.rs`** — `Quantizer`, snaps 1V/oct CV to a scale (major / minor /
  pentatonic) — the black box's pitch, in key.
- **`lib.rs`** — `FREQ_C4` and `v_oct_to_freq` (1V/oct → Hz).
- **`simd.rs`** — `F32x4`, a zero-dependency 4-wide float (like VCV's own
  `simd::float_4`), with **vectorized** `exp2` (1V/oct), a Padé `sin_2pi`, and a
  range-reduced `tan` (the filter coefficient). `oscillator.rs` and `filter.rs`
  add the 4-voice `OscillatorX4` and `SvfX4` built on it.

The scalar primitives (used by the LFO and simple modules) sit beside the SIMD
ones. Tests check the usual DSP properties and that the SIMD `OscillatorX4` and
`SvfX4` match their scalar twins lane-for-lane. The release build emits ~990
packed 4-wide SSE ops vs ~150 scalar — the SIMD is real, not just structural.

### `crates/modules` — concrete modules

Thin wrappers binding `dsp` to the engine `Module` trait:

- **`vco.rs`** — polyphonic **SIMD** `Vco` (1V/oct pitch → sine/saw/square at ±5 V).
- **`vcf.rs`** — polyphonic **SIMD** `Vcf` (audio + 1V/oct cutoff → LP/BP/HP).
- **`lfo.rs`** — bipolar `Lfo` modulation source.
- **`clock.rs`** — `Clock`, a gate-pulse generator (the "information stream").
- **`random.rs`** — `Random`, clocked noise→S&H with stepped + glided outputs:
  the CV-randomizer that makes the black box wander.
- **`env.rs`** — `Env`, a **polyphonic** gate-driven ADSR (one per voice).
- **`vca.rs`** — `Vca`, CV-controlled amplitude.
- **`mix.rs`** — `Mix`, sums a polyphonic input down to the mono master.
- **`quantize.rs`** — `Quantize`, a polyphonic pitch quantizer (scale snapping).

`Clock` (rate), `Vcf` (cutoff, resonance) and `Quantize` (root, scale) expose
**live params** — `Engine::set_param` drives them while the patch runs, and
`GenerativeControls` surfaces the black box's knobs (tempo/root/scale).
- **`midi_to_cv.rs`** — `MidiToCv`, drains a shared MIDI queue → **polyphonic**
  pitch/gate/velocity (+ mono mod), notes spread across the voice channels.

Integration tests drive them through the real `Engine`: the VCO free-runs at
middle C (frequency checked by zero-crossings), a VCO→VCF cable proves live
filtering, and (in `crates/app`) the full generative patch is verified to be
non-silent, bounded, and *dynamic* (it has quiet gaps between plucks).

### `crates/gui` — the GUI backends

Two renderers behind the one `Renderer` seam, drawing the same `scene`:

- **`skia.rs`** — `SkiaRenderer`, a headless **tiny-skia** CPU rasterizer that
  writes a PNG with no GL or display; text is rasterized with **ab_glyph** and
  alpha-blended into the pixmap. `microrack-gui rack out.png` renders the whole
  rack (and `screenshot out.png` the single panel) anywhere — the verifiable
  artifact. The demo rack (`demo_rack`) is the generative chain Clock → Random →
  Quantize → VCO → VCF → VCA.
- **`gl.rs`** (feature `gl`) — `FemtoRenderer`, the **femtovg** `Renderer` over a
  `Canvas<OpenGl>` (text via `canvas.fill_text`), plus a glutin/winit window
  (`microrack-gui run`) that draws the same rack. The on-device path; it fails
  gracefully where there's no GL driver (e.g. WSL).

## Run

```bash
cd microrack
cargo test                                            # all core crates, offline
cargo run -p microrack-app -- generate out.wav 20          # 20 s of the black box (new each run)
cargo run -p microrack-app -- generate out.wav 20 42       # ...pin a seed to reproduce one
cargo run -p microrack-app -- midi out.wav 6               # a mono MIDI melody demo
cargo run -p microrack-app -- poly out.wav 6               # a polyphonic chord demo
cargo run -p microrack-app -- render out.wav 5             # the simpler VCO→filter demo
cargo run -p microrack-app --features live -- play 10      # live: the black box
cargo run -p microrack-app --features live,midi -- play 60 # live: play it from a controller
cargo run -p microrack-app -- patches                     # list the ready-to-play presets
cargo run -p microrack-app -- modules                     # list the fixed module set
cargo run -p microrack-app --features live,midi -- run     # the black box, forever (boot/daemon)
cargo run -p microrack-app --features live,midi -- run bloom       # ...a brighter generative preset
cargo run -p microrack-app --features live,midi -- run poly nanoPAD # ...the playable poly synth
cargo run -p microrack-app --features live,midi -- run midi CRAVE  # ...driving an external synth
cargo run -p microrack-app --features live,web -- run --web        # ...+ the web control surface (:8080)
cargo run -p microrack-gui -- rack rack.png               # render the whole generative rack to a PNG
cargo run -p microrack-gui -- screenshot ui.png           # render a single module panel + scope
cargo run -p microrack-gui --features gl -- run            # the femtovg GL window (needs a GPU)
```

`render`/`generate`/`midi` have no external dependencies; `play` pulls cpal (and
`--features midi` adds midir for input). Both fail gracefully when no audio/MIDI
device is present, so they're safe to try anywhere. On the Pi, network rtpMIDI via
`raveloxmidi` shows up as an ALSA port, so the same `--features midi` path receives it.

## Presets (the ready patches)

microrack ships a small, **fixed** set of modules (`microrack modules`) wired
into a handful of named, ready-to-play **presets** (`microrack patches`):

| Preset | Character |
|---|---|
| `drift` | self-playing black box — minor-pentatonic drift (the default) |
| `bloom` | self-playing black box — bright major-pentatonic, slower |
| `haze` | self-playing black box — dark minor scale, slow wander |
| `poly` | playable 8-voice polyphonic synth (needs a MIDI controller) |
| `mono` | playable monophonic synth (needs a MIDI controller) |

Pick one with `microrack run <preset>` or, for the boot service, `MICRORACK_PATCH=<preset>`.
The generative presets set a scale/root/tempo character that `MICRORACK_SCALE`/`ROOT`/`RATE`
still override; the playable presets open a MIDI input and stay silent until you play.

## Run on boot (the Pi black box)

`run` is the long-running daemon form: it plays the chosen preset **forever**,
and shuts down cleanly on `SIGINT`/`SIGTERM` (so `systemctl stop` never leaves a
MIDI note hanging). It's configured from the environment, so the service can be
retuned without a rebuild:

| Variable | Meaning | Default |
|---|---|---|
| `MICRORACK_PATCH` | which preset to play (`drift`/`bloom`/`haze`/`poly`/`mono`) | `drift` |
| `MICRORACK_MODE` | for generative presets: `audio` (Pi output) or `midi` (drive an external synth) | `audio` |
| `MICRORACK_SCALE` | 0=chromatic 1=major 2=minor 3=min-pent 4=maj-pent | preset's |
| `MICRORACK_ROOT` | root note, 0=C .. 11=B | preset's |
| `MICRORACK_RATE` | clock rate in Hz | preset's |
| `MICRORACK_SEED` | fixed seed for a repeatable evolution | fresh each boot |
| `MICRORACK_MIDI_PORT` | MIDI port substring — out (`midi` mode) or in (playable preset) | first real port |
| `MICRORACK_WEB` | serve the web control surface — a port number, or `on` for `8080` (generative audio) | off |

Install it as a per-user service (no root needed to run it):

```bash
cd ~/microrack
cargo build --release --features "live midi web"
deploy/install-pi.sh
```

That enables `microrack.service`, which starts on login. For true **power-on**
start (before any login), run once: `sudo loginctl enable-linger $USER`. Edit
`~/.config/systemd/user/microrack.service` to change mode/scale/etc., then
`systemctl --user daemon-reload && systemctl --user restart microrack`. Follow
it with `journalctl --user -u microrack -f`.

## Control surface (web)

A **config surface** without any extra hardware: build with `--features web` and
pass `--web` (or set `MICRORACK_WEB`) and `run` serves a tiny self-contained web
page — knobs and selectors that drive the **live** generative engine:

| Control | Range |
|---|---|
| Tempo | clock rate, 0.1–30 Hz |
| Root | C … B |
| Scale | Chromatic / Major / Minor / Min Pent / Maj Pent |
| Filter cutoff | 20 Hz – 20 kHz |
| Resonance | 0 – 0.99 |

```bash
cargo run -p microrack-app --features "live web" -- run --web        # default port 8080
cargo run -p microrack-app --features "live web" -- run bloom --web=9000
```

Open `http://<the-pi>:<port>/` from a phone or laptop; every knob applies
immediately (changes flow through a control queue the audio thread drains, so no
audio glitching). It's **std-only** — no web framework — and speaks a minimal
`GET /set?p=<name>&v=<value>` vocabulary (plus `GET /state`), the same contract a
future sideloadable Android MIDI-surface app will use. It binds `0.0.0.0` with
**no authentication**, so keep it to a trusted home network. v1 drives the
generative audio box; MIDI-out and the playable presets are a later step.

## Next steps toward a running clone

1. **Richer polyphony**: reuse/reset/MPE voice modes, per-voice detune/pan.
2. **Wire params to the UI**: modules now expose live params + metadata; hook
   them to context menus / knobs in the GUI (mouse interaction) and MIDI learn.
3. **Flesh out the UI**: text + labels and a full labelled rack (knobs, jacks,
   patch cables) are **done**; remaining is FBO-cached panels (wire
   `FramebufferCache` in) and mouse→param + cable editing — an *interactive* rack,
   not just a view.
