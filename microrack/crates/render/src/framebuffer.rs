//! The framebuffer re-render decision, ported from `FramebufferWidget::draw`
//! (`src/widget/FramebufferWidget.cpp`).
//!
//! This is the heart of why VCV stays smooth with hundreds of panels: almost
//! every frame, a panel is *not* re-rendered — its cached texture is blitted.
//! The logic below decides when a re-render is actually needed. It is pure math
//! so it is tested without a GPU; the actual pixels are drawn by a
//! [`crate::Renderer`].

use crate::math::{Rect, Vec2};

/// Below this subpixel movement (in pixels), a shift isn't worth re-rendering.
const SUBPIXEL_EPSILON: f32 = 0.1;

/// Tracks what a panel's framebuffer was last rendered for, and decides whether
/// it must be re-rendered this frame.
#[derive(Debug)]
pub struct FramebufferCache {
    /// Set when a re-render is required; cleared by [`record_render`](Self::record_render).
    pub dirty: bool,
    /// Oversample factor for anti-aliasing (1 = none). Mirrors VCV's `oversample`.
    pub oversample: f32,
    /// Re-render when the fractional world offset changes (crisp subpixel text).
    pub dirty_on_subpixel_change: bool,

    has_framebuffer: bool,
    fb_scale: Vec2,
    fb_offset_frac: Vec2,
    fb_clip_box: Rect,
}

impl FramebufferCache {
    pub fn new() -> Self {
        Self {
            dirty: true, // nothing cached yet
            oversample: 1.0,
            dirty_on_subpixel_change: true,
            has_framebuffer: false,
            fb_scale: Vec2::new(1.0, 1.0),
            fb_offset_frac: Vec2::zero(),
            fb_clip_box: Rect::inf(),
        }
    }

    /// Force a re-render on the next frame (VCV's `setDirty`). Panels call this
    /// when their contents change (a knob turned, a light toggled).
    pub fn set_dirty(&mut self) {
        self.dirty = true;
    }

    pub fn has_framebuffer(&self) -> bool {
        self.has_framebuffer
    }

    /// Decide whether the panel must be re-rendered for this frame's transform.
    ///
    /// `scale` is the world scale (zoom), `offset` the world translation. Mirrors
    /// the dirty checks at the top of `FramebufferWidget::draw`.
    pub fn should_render(&mut self, scale: Vec2, offset: Vec2, clip_box: Rect) -> bool {
        let offset_frac = offset.minus(offset.floor());
        let frac_delta = offset_frac.minus(self.fb_offset_frac);

        if self.dirty_on_subpixel_change
            && frac_delta.square() >= SUBPIXEL_EPSILON * SUBPIXEL_EPSILON
        {
            self.dirty = true;
        } else if !scale.approx_eq(self.fb_scale, f32::EPSILON) {
            // Re-render if rescaled (zoom changed).
            self.dirty = true;
        } else if !self.fb_clip_box.contains(&clip_box) {
            // Re-render if the viewport left the cached clip box.
            self.dirty = true;
        }

        self.dirty
    }

    /// Record that a render just happened for this transform, clearing `dirty`.
    /// `clip_box` is the (margin-expanded) box the framebuffer is valid for.
    pub fn record_render(&mut self, scale: Vec2, offset: Vec2, clip_box: Rect) {
        self.fb_scale = scale;
        self.fb_offset_frac = offset.minus(offset.floor());
        self.fb_clip_box = clip_box;
        self.has_framebuffer = true;
        self.dirty = false;
    }
}

impl Default for FramebufferCache {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scale() -> Vec2 {
        Vec2::new(1.0, 1.0)
    }

    #[test]
    fn first_frame_is_dirty_then_stable() {
        let mut fb = FramebufferCache::new();
        let clip = Rect::new(Vec2::zero(), Vec2::new(100.0, 100.0));
        // Nothing cached yet -> must render.
        assert!(fb.should_render(scale(), Vec2::zero(), clip));
        fb.record_render(scale(), Vec2::zero(), clip);
        // Same transform next frame -> just blit, no re-render.
        assert!(!fb.should_render(scale(), Vec2::zero(), clip));
    }

    #[test]
    fn zoom_change_forces_rerender() {
        let mut fb = FramebufferCache::new();
        let clip = Rect::inf();
        fb.should_render(scale(), Vec2::zero(), clip);
        fb.record_render(scale(), Vec2::zero(), clip);
        assert!(!fb.should_render(scale(), Vec2::zero(), clip));
        // Zoom in.
        assert!(fb.should_render(Vec2::new(2.0, 2.0), Vec2::zero(), clip));
    }

    #[test]
    fn large_subpixel_move_forces_rerender_small_does_not() {
        let mut fb = FramebufferCache::new();
        let clip = Rect::inf();
        fb.record_render(scale(), Vec2::new(10.0, 10.0), clip);

        // Integer move keeps the same fractional offset -> no re-render.
        assert!(!fb.should_render(scale(), Vec2::new(11.0, 11.0), clip));
        // Tiny fractional nudge (< 0.1px) -> no re-render.
        assert!(!fb.should_render(scale(), Vec2::new(10.05, 10.0), clip));
        // Fractional move past the threshold -> re-render for crisp text.
        assert!(fb.should_render(scale(), Vec2::new(10.5, 10.0), clip));
    }

    #[test]
    fn viewport_leaving_clip_box_forces_rerender() {
        let mut fb = FramebufferCache::new();
        let rendered_clip = Rect::new(Vec2::zero(), Vec2::new(100.0, 100.0));
        fb.record_render(scale(), Vec2::zero(), rendered_clip);

        // Viewport still inside -> blit.
        let inside = Rect::new(Vec2::new(10.0, 10.0), Vec2::new(50.0, 50.0));
        assert!(!fb.should_render(scale(), Vec2::zero(), inside));

        // Viewport scrolled outside the cached box -> re-render.
        let outside = Rect::new(Vec2::new(90.0, 0.0), Vec2::new(50.0, 50.0));
        assert!(fb.should_render(scale(), Vec2::zero(), outside));
    }

    #[test]
    fn set_dirty_forces_rerender() {
        let mut fb = FramebufferCache::new();
        let clip = Rect::inf();
        fb.record_render(scale(), Vec2::zero(), clip);
        assert!(!fb.should_render(scale(), Vec2::zero(), clip));
        fb.set_dirty(); // e.g. a knob moved
        assert!(fb.should_render(scale(), Vec2::zero(), clip));
    }
}
