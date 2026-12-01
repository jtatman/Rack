//! GL backend (feature `gl`): the femtovg `Renderer` + a glutin/winit window.
//!
//! This is the on-device path — it opens a real GL window and draws the same
//! [`microrack_render::draw_module_panel`] scene as the headless CPU backend.
//! It needs a display/GPU to run (a desktop or the Raspberry Pi); the CPU
//! `screenshot` path renders the identical picture anywhere.

use femtovg::{renderer::OpenGl, Align, Baseline, Canvas, Color, FontId, Paint, Path};
use microrack_render::{draw_rack, FbHandle, Rect, Renderer, TextAlign, Vec2};

/// The embedded UI font (Share Tech Mono, SIL OFL — see `assets/FONT-LICENSE.txt`).
static FONT_DATA: &[u8] = include_bytes!("../assets/font.ttf");

fn col(c: [f32; 4]) -> Color {
    Color::rgbaf(c[0], c[1], c[2], c[3])
}

/// Implements the render-crate [`Renderer`] seam over a femtovg `Canvas`, mapping
/// each call to its NanoVG-equivalent femtovg path op.
pub struct FemtoRenderer<'a> {
    pub canvas: &'a mut Canvas<OpenGl>,
    pub font: FontId,
}

impl Renderer for FemtoRenderer<'_> {
    fn create_framebuffer(&mut self, _w: u32, _h: u32) -> FbHandle {
        FbHandle(0) // the scene draws directly; panel FBO caching is future work
    }
    fn delete_framebuffer(&mut self, _fb: FbHandle) {}
    fn bind_framebuffer(&mut self, _fb: Option<FbHandle>) {}
    fn begin_frame(&mut self, _width: f32, _height: f32, _pixel_ratio: f32) {}
    fn end_frame(&mut self) {
        self.canvas.flush();
    }
    fn blit_framebuffer(&mut self, _fb: FbHandle, _dst: Rect) {}

    fn fill_rect(&mut self, rect: Rect, color: [f32; 4]) {
        let mut p = Path::new();
        p.rect(rect.pos.x, rect.pos.y, rect.size.x, rect.size.y);
        self.canvas.fill_path(&p, &Paint::color(col(color)));
    }

    fn fill_round_rect(&mut self, rect: Rect, radius: f32, color: [f32; 4]) {
        let mut p = Path::new();
        p.rounded_rect(rect.pos.x, rect.pos.y, rect.size.x, rect.size.y, radius);
        self.canvas.fill_path(&p, &Paint::color(col(color)));
    }

    fn fill_circle(&mut self, cx: f32, cy: f32, radius: f32, color: [f32; 4]) {
        let mut p = Path::new();
        p.circle(cx, cy, radius);
        self.canvas.fill_path(&p, &Paint::color(col(color)));
    }

    fn stroke_polyline(&mut self, points: &[Vec2], color: [f32; 4], width: f32) {
        if points.len() < 2 {
            return;
        }
        let mut p = Path::new();
        p.move_to(points[0].x, points[0].y);
        for pt in &points[1..] {
            p.line_to(pt.x, pt.y);
        }
        let paint = Paint::color(col(color)).with_line_width(width);
        self.canvas.stroke_path(&p, &paint);
    }

    fn fill_text(&mut self, x: f32, y: f32, size: f32, text: &str, color: [f32; 4], align: TextAlign) {
        let mut paint = Paint::color(col(color));
        paint.set_font(&[self.font]);
        paint.set_font_size(size);
        paint.set_text_baseline(Baseline::Alphabetic);
        paint.set_text_align(match align {
            TextAlign::Left => Align::Left,
            TextAlign::Center => Align::Center,
            TextAlign::Right => Align::Right,
        });
        let _ = self.canvas.fill_text(x, y, text, &paint);
    }
}

/// Open a GL window and render the module panel + live scope until closed.
/// Fails gracefully (a message, not a panic) when there's no usable GL driver —
/// e.g. under WSL without GPU passthrough. It runs on a desktop or the Pi.
pub fn run_window() {
    if let Err(e) = try_run_window() {
        eprintln!("GL window unavailable: {e}");
        eprintln!(
            "The femtovg backend is built and wired; this environment just has no working GL \
             driver (common under WSL). Run it on a desktop or the Pi — or render headless with: \
             microrack-gui screenshot out.png"
        );
    }
}

fn try_run_window() -> Result<(), String> {
    use glutin::config::ConfigTemplateBuilder;
    use glutin::context::ContextAttributesBuilder;
    use glutin::display::GetGlDisplay;
    use glutin::prelude::*;
    use glutin::surface::{SurfaceAttributesBuilder, WindowSurface};
    use glutin_winit::DisplayBuilder;
    use raw_window_handle::HasRawWindowHandle;
    use std::num::NonZeroU32;
    use winit::event::{Event, WindowEvent};
    use winit::event_loop::EventLoop;
    use winit::window::WindowBuilder;

    let event_loop = EventLoop::new().map_err(|e| e.to_string())?;
    let window_builder = WindowBuilder::new()
        .with_title("microrack")
        .with_inner_size(winit::dpi::LogicalSize::new(640.0, 300.0));

    let template = ConfigTemplateBuilder::new().with_alpha_size(8);
    let (window, gl_config) = DisplayBuilder::new()
        .with_window_builder(Some(window_builder))
        .build(&event_loop, template, |configs| {
            configs
                .reduce(|a, b| if b.num_samples() > a.num_samples() { b } else { a })
                .unwrap()
        })
        .map_err(|e| e.to_string())?;
    let window = window.ok_or("no window created")?;
    let raw = window.raw_window_handle();
    let gl_display = gl_config.display();

    let context_attributes = ContextAttributesBuilder::new().build(Some(raw));
    let not_current = unsafe {
        gl_display
            .create_context(&gl_config, &context_attributes)
            .map_err(|e| e.to_string())?
    };

    let size = window.inner_size();
    let surface_attrs = SurfaceAttributesBuilder::<WindowSurface>::new().build(
        raw,
        NonZeroU32::new(size.width.max(1)).unwrap(),
        NonZeroU32::new(size.height.max(1)).unwrap(),
    );
    let surface = unsafe {
        gl_display
            .create_window_surface(&gl_config, &surface_attrs)
            .map_err(|e| e.to_string())?
    };
    let gl_context = not_current.make_current(&surface).map_err(|e| e.to_string())?;

    let renderer = unsafe {
        OpenGl::new_from_function_cstr(|s| gl_display.get_proc_address(s) as *const _)
    }
    .map_err(|e| e.to_string())?;
    let mut canvas = Canvas::new(renderer).map_err(|e| e.to_string())?;
    let font = canvas.add_font_mem(FONT_DATA).map_err(|e| e.to_string())?;

    event_loop
        .run(move |event, elwt| match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => elwt.exit(),
            Event::AboutToWait => {
                let size = window.inner_size();
                canvas.set_size(size.width, size.height, window.scale_factor() as f32);
                canvas.clear_rect(0, 0, size.width, size.height, Color::rgbf(0.1, 0.1, 0.12));
                {
                    let (modules, cables) = crate::demo_rack();
                    let mut r = FemtoRenderer {
                        canvas: &mut canvas,
                        font,
                    };
                    draw_rack(
                        &mut r,
                        Vec2::new(size.width as f32, size.height as f32),
                        &modules,
                        &cables,
                    );
                }
                canvas.flush();
                let _ = surface.swap_buffers(&gl_context);
            }
            _ => {}
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}
