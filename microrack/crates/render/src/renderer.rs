//! The platform seam.
//!
//! Everything above this file is backend-agnostic and GPU-free. `Renderer` is
//! the boundary a real backend implements. The intended production backend is:
//!
//!   * **glfw-rs** — window + input, the cross-platform layer (VCV uses GLFW).
//!   * **glow** — the GL function loader (VCV uses GLEW), with the GL version
//!     chosen at build time just as VCV selects `NANOVG_GL2/GL3/GLES2`.
//!   * **femtovg** — a pure-Rust NanoVG-style vector renderer: beziers/paths
//!     tessellated to triangles, image patterns for blitting cached panels.
//!
//! The method set below maps directly onto the NanoVG calls in VCV's
//! `FramebufferWidget::render` / `drawFramebuffer` / `Window::step`.

use crate::math::{Rect, Vec2};

/// Opaque handle to a GPU framebuffer object (an `NVGLUframebuffer` in VCV).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FbHandle(pub u32);

/// Horizontal text alignment for [`Renderer::fill_text`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

/// The drawing operations the cached-panel pipeline needs. A real backend wires
/// these to femtovg + glow; everything else in this crate is independent of it.
pub trait Renderer {
    /// Allocate an off-screen framebuffer of `w`×`h` pixels (`nvgluCreateFramebuffer`).
    fn create_framebuffer(&mut self, w: u32, h: u32) -> FbHandle;
    /// Free a framebuffer (`nvgluDeleteFramebuffer`).
    fn delete_framebuffer(&mut self, fb: FbHandle);
    /// Direct subsequent drawing into `fb`, or to the screen when `None`
    /// (`nvgluBindFramebuffer`).
    fn bind_framebuffer(&mut self, fb: Option<FbHandle>);

    /// Begin a frame at the given pixel size and ratio (`nvgBeginFrame`).
    fn begin_frame(&mut self, width: f32, height: f32, pixel_ratio: f32);
    /// End a frame, flushing draw calls to GL (`nvgEndFrame`).
    fn end_frame(&mut self);

    /// Fill a rectangle (stands in for the general path/bezier fill —
    /// `nvgBeginPath`/`nvgRect`/`nvgFill`).
    fn fill_rect(&mut self, rect: Rect, color: [f32; 4]);
    /// Blit a cached framebuffer's texture into `dst` as an image pattern
    /// (`nvgImagePattern` + `nvgRect` + `nvgFill`) — the common fast path.
    fn blit_framebuffer(&mut self, fb: FbHandle, dst: Rect);

    /// Fill a rounded rectangle (`nvgRoundedRect` + `nvgFill`) — module panels.
    /// Default ignores the radius and falls back to a plain fill.
    fn fill_round_rect(&mut self, rect: Rect, _radius: f32, color: [f32; 4]) {
        self.fill_rect(rect, color);
    }
    /// Fill a circle (`nvgCircle` + `nvgFill`) — e.g. a port.
    fn fill_circle(&mut self, cx: f32, cy: f32, radius: f32, color: [f32; 4]);
    /// Stroke a polyline (`nvgMoveTo`/`nvgLineTo` + `nvgStroke`) — e.g. a scope trace.
    fn stroke_polyline(&mut self, points: &[Vec2], color: [f32; 4], width: f32);

    /// Draw one line of text at the `(x, y)` baseline, `size` px (`nvgText`).
    /// Default no-op so a backend without text still renders the rest of a scene.
    fn fill_text(
        &mut self,
        _x: f32,
        _y: f32,
        _size: f32,
        _text: &str,
        _color: [f32; 4],
        _align: TextAlign,
    ) {
    }
}

/// A no-op renderer that only hands out handles and records nothing, so the
/// control flow (create → bind → draw → blit) can be exercised in tests and
/// examples with no GPU present.
#[derive(Default)]
pub struct NoopRenderer {
    next: u32,
    pub create_count: u32,
    pub blit_count: u32,
    pub rect_count: u32,
    pub circle_count: u32,
    pub polyline_count: u32,
    pub text_count: u32,
}

impl NoopRenderer {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Renderer for NoopRenderer {
    fn create_framebuffer(&mut self, _w: u32, _h: u32) -> FbHandle {
        let h = FbHandle(self.next);
        self.next += 1;
        self.create_count += 1;
        h
    }
    fn delete_framebuffer(&mut self, _fb: FbHandle) {}
    fn bind_framebuffer(&mut self, _fb: Option<FbHandle>) {}
    fn begin_frame(&mut self, _width: f32, _height: f32, _pixel_ratio: f32) {}
    fn end_frame(&mut self) {}
    fn fill_rect(&mut self, _rect: Rect, _color: [f32; 4]) {
        self.rect_count += 1;
    }
    fn blit_framebuffer(&mut self, _fb: FbHandle, _dst: Rect) {
        self.blit_count += 1;
    }
    fn fill_circle(&mut self, _cx: f32, _cy: f32, _radius: f32, _color: [f32; 4]) {
        self.circle_count += 1;
    }
    fn stroke_polyline(&mut self, _points: &[Vec2], _color: [f32; 4], _width: f32) {
        self.polyline_count += 1;
    }
    fn fill_text(
        &mut self,
        _x: f32,
        _y: f32,
        _size: f32,
        _text: &str,
        _color: [f32; 4],
        _align: TextAlign,
    ) {
        self.text_count += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::framebuffer::FramebufferCache;
    use crate::math::{Rect, Vec2};

    /// End-to-end control flow with no GPU: a steady panel re-renders once, then
    /// only blits — exactly the behaviour the cache exists to produce.
    #[test]
    fn steady_panel_renders_once_then_blits() {
        let mut r = NoopRenderer::new();
        let mut cache = FramebufferCache::new();
        let scale = Vec2::new(1.0, 1.0);
        let offset = Vec2::zero();
        let clip = Rect::new(Vec2::zero(), Vec2::new(120.0, 380.0));
        let mut fb = None;

        for _ in 0..10 {
            if cache.should_render(scale, offset, clip) {
                let handle = *fb.get_or_insert_with(|| r.create_framebuffer(120, 380));
                r.bind_framebuffer(Some(handle));
                r.begin_frame(120.0, 380.0, 1.0);
                r.fill_rect(clip, [0.1, 0.1, 0.1, 1.0]);
                r.end_frame();
                r.bind_framebuffer(None);
                cache.record_render(scale, offset, clip);
            }
            // Every frame blits the cached texture to the scene.
            if let Some(handle) = fb {
                r.blit_framebuffer(handle, clip);
            }
        }

        assert_eq!(r.create_count, 1, "framebuffer created once");
        assert_eq!(r.blit_count, 10, "blitted every frame");
    }
}
