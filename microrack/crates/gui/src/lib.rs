//! microrack-gui — draws a module panel + live oscilloscope through the
//! [`microrack_render::Renderer`] seam.
//!
//! Two backends share one scene ([`microrack_render::draw_module_panel`]):
//!   * [`SkiaRenderer`] — a headless CPU rasterizer (tiny-skia) that writes a PNG.
//!     No GL, no display — so a screenshot is verifiable anywhere.
//!   * the GL backend (feature `gl`) — the femtovg `Renderer` + a glutin/winit
//!     window, the on-device path (desktop / Raspberry Pi).

pub mod skia;
pub use skia::SkiaRenderer;

#[cfg(feature = "gl")]
pub mod gl;

use microrack_dsp::Oscillator;
use microrack_render::{draw_module_panel, draw_rack, CableView, Knob, ModuleView, Vec2};

/// A few cycles of the synth's band-limited saw, for the scope trace.
pub fn scope_samples(n: usize) -> Vec<f32> {
    let sr = 44_100.0_f32;
    let cycles = 3.0;
    let mut osc = Oscillator::new();
    osc.set_freq(sr * cycles / n as f32); // `cycles` periods across the window
    (0..n)
        .map(|_| {
            osc.process(1.0 / sr);
            osc.saw()
        })
        .collect()
}

/// Render the single-panel scene to a PNG at `path`, `width`×`height` px.
pub fn screenshot(path: &str, width: u32, height: u32, samples: &[f32]) -> Result<(), String> {
    let mut r = SkiaRenderer::new(width, height).ok_or("could not allocate pixmap")?;
    draw_module_panel(&mut r, Vec2::new(width as f32, height as f32), 4, samples);
    r.pixmap.save_png(path).map_err(|e| e.to_string())
}

/// The generative "black box" as a rack: the module chain
/// Clock → Random → Quantize → VCO → VCF → VCA, wired by patch cables.
/// Knob values are illustrative (the modules' live params drive the real patch).
pub fn demo_rack() -> (Vec<ModuleView>, Vec<CableView>) {
    let modules = vec![
        ModuleView {
            title: "CLOCK",
            width: 68.0,
            knobs: vec![Knob { label: "RATE", value: 0.30 }],
            inputs: vec![],
            outputs: vec!["GATE"],
        },
        ModuleView {
            title: "RANDOM",
            width: 82.0,
            knobs: vec![
                Knob { label: "RANGE", value: 0.62 },
                Knob { label: "SLEW", value: 0.35 },
            ],
            inputs: vec!["CLK"],
            outputs: vec!["STEP", "SMTH"],
        },
        ModuleView {
            title: "QUANTIZE",
            width: 84.0,
            knobs: vec![
                Knob { label: "ROOT", value: 0.00 },
                Knob { label: "SCALE", value: 0.60 },
            ],
            inputs: vec!["IN"],
            outputs: vec!["OUT"],
        },
        ModuleView {
            title: "VCO",
            width: 78.0,
            knobs: vec![],
            inputs: vec!["PITCH"],
            outputs: vec!["SIN", "SAW", "SQR"],
        },
        ModuleView {
            title: "VCF",
            width: 90.0,
            knobs: vec![
                Knob { label: "CUTOFF", value: 0.50 },
                Knob { label: "RES", value: 0.25 },
            ],
            inputs: vec!["IN", "CUT"],
            outputs: vec!["LP", "BP", "HP"],
        },
        ModuleView {
            title: "VCA",
            width: 68.0,
            knobs: vec![],
            inputs: vec!["IN", "CV"],
            outputs: vec!["OUT"],
        },
    ];
    let cables = vec![
        CableView { from: (0, 0), to: (1, 0), color: [0.30, 0.78, 0.92, 1.0] }, // CLOCK→RANDOM
        CableView { from: (1, 0), to: (2, 0), color: [0.95, 0.80, 0.30, 1.0] }, // RANDOM STEP→QUANTIZE
        CableView { from: (2, 0), to: (3, 0), color: [0.55, 0.90, 0.45, 1.0] }, // QUANTIZE→VCO
        CableView { from: (3, 1), to: (4, 0), color: [0.90, 0.45, 0.45, 1.0] }, // VCO SAW→VCF
        CableView { from: (1, 1), to: (4, 1), color: [0.80, 0.55, 0.95, 1.0] }, // RANDOM SMTH→VCF CUT
        CableView { from: (4, 0), to: (5, 0), color: [0.95, 0.60, 0.35, 1.0] }, // VCF LP→VCA
    ];
    (modules, cables)
}

/// Render the whole generative rack ([`demo_rack`]) to a PNG at `path`.
pub fn screenshot_rack(path: &str, width: u32, height: u32) -> Result<(), String> {
    let mut r = SkiaRenderer::new(width, height).ok_or("could not allocate pixmap")?;
    let (modules, cables) = demo_rack();
    draw_rack(&mut r, Vec2::new(width as f32, height as f32), &modules, &cables);
    r.pixmap.save_png(path).map_err(|e| e.to_string())
}

/// Open the GL window (feature `gl`). Runs until closed.
#[cfg(feature = "gl")]
pub fn run() {
    gl::run_window();
}
