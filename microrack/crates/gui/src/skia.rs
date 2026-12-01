//! Headless CPU backend: implements [`Renderer`] over a tiny-skia `Pixmap`, so
//! the exact same scene the GL window draws can be rendered to a PNG with no GL
//! context and no display.

use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use microrack_render::{FbHandle, Rect, Renderer, TextAlign, Vec2};
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Rect as SkRect, Stroke, Transform};

/// The embedded UI font (Share Tech Mono, SIL OFL — see `assets/FONT-LICENSE.txt`).
static FONT_DATA: &[u8] = include_bytes!("../assets/font.ttf");

/// A `Renderer` that rasterizes onto an owned `Pixmap`.
pub struct SkiaRenderer {
    pub pixmap: Pixmap,
    font: FontRef<'static>,
}

impl SkiaRenderer {
    pub fn new(width: u32, height: u32) -> Option<Self> {
        let font = FontRef::try_from_slice(FONT_DATA).ok()?;
        Pixmap::new(width, height).map(|pixmap| Self { pixmap, font })
    }

    fn paint(color: [f32; 4]) -> Paint<'static> {
        let mut p = Paint::default();
        p.anti_alias = true;
        p.set_color(Color::from_rgba(color[0], color[1], color[2], color[3]).unwrap_or(Color::BLACK));
        p
    }
}

impl Renderer for SkiaRenderer {
    fn create_framebuffer(&mut self, _w: u32, _h: u32) -> FbHandle {
        FbHandle(0) // the scene draws directly; no cached FBOs on the CPU path
    }
    fn delete_framebuffer(&mut self, _fb: FbHandle) {}
    fn bind_framebuffer(&mut self, _fb: Option<FbHandle>) {}
    fn begin_frame(&mut self, _width: f32, _height: f32, _pixel_ratio: f32) {}
    fn end_frame(&mut self) {}
    fn blit_framebuffer(&mut self, _fb: FbHandle, _dst: Rect) {}

    fn fill_rect(&mut self, rect: Rect, color: [f32; 4]) {
        if let Some(r) = SkRect::from_xywh(rect.pos.x, rect.pos.y, rect.size.x.max(0.0), rect.size.y.max(0.0)) {
            self.pixmap
                .fill_rect(r, &Self::paint(color), Transform::identity(), None);
        }
    }

    fn fill_circle(&mut self, cx: f32, cy: f32, radius: f32, color: [f32; 4]) {
        if let Some(path) = PathBuilder::from_circle(cx, cy, radius) {
            self.pixmap.fill_path(
                &path,
                &Self::paint(color),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
    }

    fn stroke_polyline(&mut self, points: &[Vec2], color: [f32; 4], width: f32) {
        if points.len() < 2 {
            return;
        }
        let mut pb = PathBuilder::new();
        pb.move_to(points[0].x, points[0].y);
        for p in &points[1..] {
            pb.line_to(p.x, p.y);
        }
        if let Some(path) = pb.finish() {
            let stroke = Stroke {
                width,
                ..Stroke::default()
            };
            self.pixmap
                .stroke_path(&path, &Self::paint(color), &stroke, Transform::identity(), None);
        }
    }

    fn fill_text(&mut self, x: f32, y: f32, size: f32, text: &str, color: [f32; 4], align: TextAlign) {
        let font = self.font.clone(); // cheap (wraps parsed refs) — detaches the borrow from self.
        let scale = PxScale::from(size);
        let scaled = font.as_scaled(scale);

        let width: f32 = text.chars().map(|c| scaled.h_advance(font.glyph_id(c))).sum();
        let mut pen_x = match align {
            TextAlign::Left => x,
            TextAlign::Center => x - width * 0.5,
            TextAlign::Right => x - width,
        };

        let pw = self.pixmap.width() as i32;
        let ph = self.pixmap.height() as i32;
        let data = self.pixmap.data_mut(); // premultiplied RGBA8

        for ch in text.chars() {
            let gid = font.glyph_id(ch);
            let advance = scaled.h_advance(gid);
            let glyph = gid.with_scale_and_position(scale, ab_glyph::point(pen_x, y));
            if let Some(outline) = font.outline_glyph(glyph) {
                let bounds = outline.px_bounds();
                outline.draw(|gx, gy, cov| {
                    let px = bounds.min.x as i32 + gx as i32;
                    let py = bounds.min.y as i32 + gy as i32;
                    if px < 0 || py < 0 || px >= pw || py >= ph {
                        return;
                    }
                    blend_premul(data, ((py * pw + px) * 4) as usize, color, cov);
                });
            }
            pen_x += advance;
        }
    }
}

/// Source-over blend of a straight-alpha `color` at coverage `cov` into the
/// premultiplied-RGBA8 `data` at byte offset `i`.
fn blend_premul(data: &mut [u8], i: usize, color: [f32; 4], cov: f32) {
    let a = (color[3] * cov).clamp(0.0, 1.0);
    if a <= 0.0 {
        return;
    }
    let inv = 1.0 - a;
    for c in 0..3 {
        let s = color[c] * a; // premultiplied source channel
        let d = data[i + c] as f32 / 255.0;
        data[i + c] = ((s + d * inv) * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    let da = data[i + 3] as f32 / 255.0;
    data[i + 3] = ((a + da * inv) * 255.0).round().clamp(0.0, 255.0) as u8;
}

#[cfg(test)]
mod tests {
    use super::*;
    use microrack_render::draw_module_panel;

    #[test]
    fn renders_a_non_blank_panel() {
        let (w, h) = (120u32, 380u32);
        let mut r = SkiaRenderer::new(w, h).unwrap();
        let samples: Vec<f32> = (0..256).map(|i| (i as f32 * 0.1).sin()).collect();
        draw_module_panel(&mut r, Vec2::new(w as f32, h as f32), 4, &samples);

        // The image must not be uniform (something was drawn).
        let data = r.pixmap.data();
        let first = &data[0..4];
        assert!(
            data.chunks_exact(4).any(|px| px != first),
            "rendered panel should not be a single flat colour"
        );
    }
}
