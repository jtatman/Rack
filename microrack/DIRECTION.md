# microrack — direction & objectives

Strategic context for the project, so development has an agreed end-goal rather
than open-ended iteration. (Companion to `README.md`, which covers *what's built*.)

## What microrack is

A **Rust micro-clone of VCV Rack**, built up from the upstream C++ source: a
real-time module-graph engine, a SIMD DSP library, a generative "black box"
patch, mono + polyphonic MIDI in, audio out, a GUI, and live module params.
See `README.md` for the per-crate breakdown and the current test count.

## The ecosystem, and where we fit (the Cardinal reckoning)

The defining reference is **DISTRHO/Cardinal** (C++): a single self-contained
binary wrapping VCV Rack, bundling ~90 open-source modules, shipping as
CLAP/LV2/VST2/VST3/AU + standalone on Linux/mac/Win/BSD/Web **and ARM**, with no
external loading and no phone-home. It even has a **"Mini"** variant — a tiny
curated all-polyphonic module set with DSP/UI separation for embedded,
remotely-controlled devices.

That means the "obvious" goals are already solved in C++:

- **Domain 1 — freestanding single-binary synth clone with a fixed plugin set.**
  Cardinal standalone / Mini. *Solved.*
- **Domain 2 — that binary as a VST/LV2/CLAP/AU plugin** (for Element, Carla…).
  Cardinal. *Solved.*
- **Domain 3 — the microsynth-in-a-box**: a lean, *semi-modular*, generative
  black box for Pi/underpowered hardware. Cardinal's Mini only gestures at this;
  sonaremin/-ng is an abandoned sketch. **This is open, and it is ours.**

**So the MVP is Domain 3, in Rust.** We do **not** reimplement Cardinal. A Rust
port's value is (a) optimizing specific things about that architecture
(efficiency, safety, no GC, tiny footprint) and (b) a reuse base for **new
modules that *combine* functionality** — collapsing several classic modules into
one configurable, randomizable chain sized for tiny hardware — which can feed
back into either community (ours or VCV/Cardinal). It is not a wash.

## The microsynth concept (Domain 3)

A semi-modular black box where each "module" is a configurable chain with virtual
CV junctions at every point, modeling **(a) harmonic, (b) rhythmic, or (c)
combinations**, driven by **randomization/automation within normalized limits** —
so an infinite module selection collapses to a variable pathway that runs on
limited equipment. Constraints that *focus* the scope:

1. **Limited resources** → a limited, curated signal path. Model the common
   circuits (and their novelty/bent/randomized variants) into a few modules.
2. **MIDI one-in/one-out** → 16 channels × multiple modules each is CPU-crippling
   even on an M4; keep the voice/module budget deliberately small.
3. **Variable output** → audio to a mixer, MIDI over USB/Bluetooth/network, and
   CV for patching other gear (Pi GPIO can do ±5 V on some boards, not all — that
   platform variance is itself a scoping force).

## MVP: microrack v0.0.1 (bead `Rack-aoi`)

A lean Rust generative semi-modular black box, **running standalone on a Pi 4**:

1. Real audio out (`cpal`) + MIDI in (`midir`: USB, and `raveloxmidi` network
   rtpMIDI) verified on actual hardware.
2. A curated fixed module set + a couple of ready patches (generative black box +
   playable poly synth).
3. A config surface (scale/root/tempo/voices — live params exist; add a file or
   control mapping).
4. A clean run/boot story.

Stretch: CV out (GPIO/PWM or audio-rate), a small control UI (GUI exists).

The honest gap is **real Pi hardware** (audio + MIDI) — only testable on the
device. Making microrack Pi-deployable is the next concrete step toward v0.0.1.

## Guiding principle

Make what we want to use, but build it so someone else might use it too — that's
the bar for an aggressive undertaking like this.

---
Related `bd` memories: `project-direction-and-mvp`, `cardinal-ecosystem-reference`,
`micro-host-pi-black-box-vision`, `microrack-status-and-resume`.
