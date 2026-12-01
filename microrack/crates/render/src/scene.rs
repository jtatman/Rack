//! A backend-agnostic module "scene": a panel with a title bar, a row of ports,
//! and a live oscilloscope trace — drawn using only [`Renderer`] trait calls, so
//! the CPU and GL backends produce the same picture.
//!
//! [`draw_rack`] builds the bigger picture: a row of labelled module panels
//! (title, knobs, labelled in/out ports) wired together by drooping patch
//! cables — the generative "black box" as an actual rack.

use crate::math::{Rect, Vec2};
use crate::renderer::{Renderer, TextAlign};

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

// ---------------------------------------------------------------------------
// The rack scene: several labelled modules wired by patch cables.
// ---------------------------------------------------------------------------

/// A labelled knob on a module panel. `value` is normalised `[0, 1]` and sets
/// the pointer angle (min at lower-left, max at lower-right).
pub struct Knob {
    pub label: &'static str,
    pub value: f32,
}

/// One module panel in a rack: a title, a column of knobs, and labelled input
/// (left edge) and output (right edge) ports.
pub struct ModuleView {
    pub title: &'static str,
    pub width: f32,
    pub knobs: Vec<Knob>,
    pub inputs: Vec<&'static str>,
    pub outputs: Vec<&'static str>,
}

/// A patch cable from one module's output jack to another's input jack.
/// `from`/`to` are `(module_index, port_index)` into the rack's module slice.
pub struct CableView {
    pub from: (usize, usize),
    pub to: (usize, usize),
    pub color: [f32; 4],
}

const RACK_TOP: f32 = 12.0;
const PORT_SPAN_TOP: f32 = 0.52; // ports start this fraction down the panel
const PORT_PITCH: f32 = 26.0; // vertical spacing between ports

fn port_y(panel_top: f32, panel_h: f32, idx: usize) -> f32 {
    panel_top + panel_h * PORT_SPAN_TOP + idx as f32 * PORT_PITCH
}

/// Draw a rack of `modules` laid out left-to-right filling `size`, then the
/// `cables` wired over the top. Uses only trait calls, so both backends match.
pub fn draw_rack<R: Renderer>(r: &mut R, size: Vec2, modules: &[ModuleView], cables: &[CableView]) {
    let bg = [0.09, 0.10, 0.12, 1.0];
    r.fill_rect(Rect::new(Vec2::zero(), size), bg);

    let margin = 12.0;
    let gap = 24.0;
    let panel_top = RACK_TOP;
    let panel_h = size.y - 2.0 * RACK_TOP;

    // Left x of each module panel.
    let mut xs = Vec::with_capacity(modules.len());
    let mut x = margin;
    for m in modules {
        xs.push(x);
        x += m.width + gap;
    }

    for (i, m) in modules.iter().enumerate() {
        draw_module(r, xs[i], panel_top, panel_h, m);
    }

    // Cables on top of the panels.
    for c in cables {
        let p0 = out_pos(modules, &xs, panel_top, panel_h, c.from);
        let p1 = in_pos(&xs, panel_top, panel_h, c.to);
        draw_cable(r, p0, p1, c.color);
    }
}

fn in_pos(xs: &[f32], panel_top: f32, panel_h: f32, (mi, pi): (usize, usize)) -> Vec2 {
    Vec2::new(xs[mi] + 10.0, port_y(panel_top, panel_h, pi))
}

fn out_pos(
    modules: &[ModuleView],
    xs: &[f32],
    panel_top: f32,
    panel_h: f32,
    (mi, pi): (usize, usize),
) -> Vec2 {
    Vec2::new(
        xs[mi] + modules[mi].width - 10.0,
        port_y(panel_top, panel_h, pi),
    )
}

fn draw_module<R: Renderer>(r: &mut R, x: f32, top: f32, h: f32, m: &ModuleView) {
    let panel = [0.17, 0.18, 0.21, 1.0];
    let title_bg = [0.26, 0.62, 0.90, 1.0];
    let title_fg = [0.03, 0.05, 0.08, 1.0];
    let label = [0.78, 0.80, 0.85, 1.0];
    let in_col = [0.42, 0.85, 0.55, 1.0];
    let out_col = [0.95, 0.72, 0.30, 1.0];

    let w = m.width;
    r.fill_round_rect(Rect::new(Vec2::new(x, top), Vec2::new(w, h)), 5.0, panel);
    r.fill_round_rect(
        Rect::new(Vec2::new(x, top), Vec2::new(w, 20.0)),
        5.0,
        title_bg,
    );
    r.fill_text(x + w * 0.5, top + 14.0, 11.0, m.title, title_fg, TextAlign::Center);

    // Knob column, centred.
    for (k, knob) in m.knobs.iter().enumerate() {
        let kx = x + w * 0.5;
        let ky = top + 44.0 + k as f32 * 42.0;
        draw_knob(r, kx, ky, 11.0, knob.value);
        r.fill_text(kx, ky + 23.0, 8.0, knob.label, label, TextAlign::Center);
    }

    // Input ports on the left, label to their right.
    for (pi, lab) in m.inputs.iter().enumerate() {
        let p = in_pos(&[x], top, h, (0, pi));
        draw_port(r, p, in_col);
        r.fill_text(p.x + 10.0, p.y + 3.0, 7.5, lab, label, TextAlign::Left);
    }
    // Output ports on the right, label to their left (right-aligned).
    for (pi, lab) in m.outputs.iter().enumerate() {
        let p = Vec2::new(x + w - 10.0, port_y(top, h, pi));
        draw_port(r, p, out_col);
        r.fill_text(p.x - 10.0, p.y + 3.0, 7.5, lab, label, TextAlign::Right);
    }
}

fn draw_knob<R: Renderer>(r: &mut R, cx: f32, cy: f32, radius: f32, value: f32) {
    r.fill_circle(cx, cy, radius, [0.08, 0.08, 0.10, 1.0]);
    r.fill_circle(cx, cy, radius * 0.82, [0.30, 0.31, 0.35, 1.0]);
    // Pointer: value 0 → lower-left, 0.5 → straight up, 1 → lower-right.
    // Screen y is down, so sweep 135°→405° passes through 270° (up).
    let ang = (135.0 + value.clamp(0.0, 1.0) * 270.0).to_radians();
    let ex = cx + ang.cos() * radius * 0.92;
    let ey = cy + ang.sin() * radius * 0.92;
    r.stroke_polyline(&[Vec2::new(cx, cy), Vec2::new(ex, ey)], [0.95, 0.96, 0.98, 1.0], 2.0);
}

fn draw_port<R: Renderer>(r: &mut R, p: Vec2, color: [f32; 4]) {
    r.fill_circle(p.x, p.y, 7.0, [0.06, 0.06, 0.08, 1.0]);
    r.fill_circle(p.x, p.y, 4.0, color);
}

fn draw_cable<R: Renderer>(r: &mut R, p0: Vec2, p1: Vec2, color: [f32; 4]) {
    let dx = p1.x - p0.x;
    let dy = p1.y - p0.y;
    let dist = (dx * dx + dy * dy).sqrt();
    let sag = 10.0 + dist * 0.14; // droop grows with span
    const N: usize = 24;
    let pts: Vec<Vec2> = (0..=N)
        .map(|i| {
            let t = i as f32 / N as f32;
            // parabolic sag, max at the midpoint
            Vec2::new(p0.x + dx * t, p0.y + dy * t + sag * (4.0 * t * (1.0 - t)))
        })
        .collect();
    r.stroke_polyline(&pts, [0.0, 0.0, 0.0, 0.45], 4.5); // shadow
    r.stroke_polyline(&pts, color, 2.5);
    r.fill_circle(p0.x, p0.y, 3.0, color); // plugs
    r.fill_circle(p1.x, p1.y, 3.0, color);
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

    #[test]
    fn rack_draws_modules_knobs_ports_cables_and_text() {
        let mut r = NoopRenderer::new();
        let modules = vec![
            ModuleView {
                title: "CLOCK",
                width: 70.0,
                knobs: vec![Knob { label: "RATE", value: 0.3 }],
                inputs: vec![],
                outputs: vec!["GATE"],
            },
            ModuleView {
                title: "VCA",
                width: 70.0,
                knobs: vec![],
                inputs: vec!["IN", "CV"],
                outputs: vec!["OUT"],
            },
        ];
        let cables = vec![CableView {
            from: (0, 0),
            to: (1, 0),
            color: [0.3, 0.8, 0.9, 1.0],
        }];
        draw_rack(&mut r, Vec2::new(300.0, 260.0), &modules, &cables);

        // 4 ports (CLOCK 1 + VCA 3) × 2 circles + 1 knob × 2 + 1 cable's 2 plugs.
        assert_eq!(r.circle_count, 4 * 2 + 1 * 2 + 2);
        // 1 knob pointer + 1 cable (shadow + core = 2 polylines).
        assert_eq!(r.polyline_count, 1 + 2);
        // 2 titles + 1 knob label + 4 port labels.
        assert_eq!(r.text_count, 2 + 1 + 4);
        // Background + 2 panels + 2 title bars = 5 rects.
        assert_eq!(r.rect_count, 5);
    }
}
