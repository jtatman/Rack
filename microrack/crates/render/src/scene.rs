//! A backend-agnostic module "scene": a panel with a title bar, a row of ports,
//! and a live oscilloscope trace — drawn using only [`Renderer`] trait calls, so
//! the CPU and GL backends produce the same picture.

use crate::math::{Rect, Vec2};
use crate::renderer::Renderer;

/// Draw a module panel filling `size`, with `port_count` ports along the bottom
/// and an oscilloscope plotting `samples` (each in `[-1, 1]`).
pub fn draw_module_panel<R: Renderer>(r: &mut R, size: Vec2, port_count: usize, samples: &[f32]) {
    let bg = [0.10, 0.11, 0.13, 1.0];
    let panel = [0.17, 0.18, 0.21, 1.0];
    let accent = [0.26, 0.62, 0.90, 1.0];
    let scope_bg = [0.05, 0.06, 0.08, 1.0];
    let trace = [0.40, 0.92, 0.55, 1.0];

    let margin = 6.0;
    let w = size.x;
    let h = size.y;

    // Background + panel body + title bar.
    r.fill_rect(Rect::new(Vec2::zero(), size), bg);
    let body = Rect::new(Vec2::new(margin, margin), Vec2::new(w - 2.0 * margin, h - 2.0 * margin));
    r.fill_round_rect(body, 6.0, panel);
    let title = Rect::new(Vec2::new(margin, margin), Vec2::new(w - 2.0 * margin, 22.0));
    r.fill_round_rect(title, 6.0, accent);

    // Oscilloscope area.
    let scope = Rect::new(
        Vec2::new(margin + 8.0, 40.0),
        Vec2::new(w - 2.0 * margin - 16.0, h - 40.0 - 44.0),
    );
    r.fill_round_rect(scope, 4.0, scope_bg);
    // Zero line.
    let mid_y = scope.pos.y + scope.size.y * 0.5;
    r.stroke_polyline(
        &[
            Vec2::new(scope.pos.x, mid_y),
            Vec2::new(scope.pos.x + scope.size.x, mid_y),
        ],
        [1.0, 1.0, 1.0, 0.12],
        1.0,
    );
    // Waveform trace.
    if samples.len() >= 2 {
        let last = (samples.len() - 1) as f32;
        let pts: Vec<Vec2> = samples
            .iter()
            .enumerate()
            .map(|(i, &s)| {
                let x = scope.pos.x + scope.size.x * (i as f32 / last);
                let y = scope.pos.y + scope.size.y * (0.5 - 0.46 * s.clamp(-1.0, 1.0));
                Vec2::new(x, y)
            })
            .collect();
        r.stroke_polyline(&pts, trace, 1.5);
    }

    // A row of ports along the bottom.
    let py = h - 28.0;
    let span = w - 2.0 * margin - 36.0;
    for i in 0..port_count {
        let t = if port_count > 1 {
            i as f32 / (port_count as f32 - 1.0)
        } else {
            0.5
        };
        let cx = margin + 18.0 + t * span;
        r.fill_circle(cx, py, 9.0, [0.08, 0.08, 0.10, 1.0]);
        r.fill_circle(cx, py, 5.0, accent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer::NoopRenderer;

    #[test]
    fn panel_issues_expected_draw_calls() {
        let mut r = NoopRenderer::new();
        let samples: Vec<f32> = (0..256).map(|i| (i as f32 * 0.1).sin()).collect();
        draw_module_panel(&mut r, Vec2::new(120.0, 380.0), 4, &samples);

        // 4 ports × 2 circles each.
        assert_eq!(r.circle_count, 8);
        // Zero line + waveform.
        assert_eq!(r.polyline_count, 2);
        // Background fill at least.
        assert!(r.rect_count >= 1);
    }
}
