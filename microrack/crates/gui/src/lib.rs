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
use microrack_render::{draw_module_panel, Vec2};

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

/// Render the panel scene to a PNG at `path`, `width`×`height` px.
pub fn screenshot(path: &str, width: u32, height: u32, samples: &[f32]) -> Result<(), String> {
    let mut r = SkiaRenderer::new(width, height).ok_or("could not allocate pixmap")?;
    draw_module_panel(&mut r, Vec2::new(width as f32, height as f32), 4, samples);
    r.pixmap.save_png(path).map_err(|e| e.to_string())
}

/// Open the GL window (feature `gl`). Runs until closed.
#[cfg(feature = "gl")]
pub fn run() {
    gl::run_window();
}
