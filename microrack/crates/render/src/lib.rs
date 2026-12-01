//! microrack-render — the backend-agnostic half of VCV Rack's GUI render recipe.
//!
//! Recipe reference: `bd memories rack-gui-cross-platform-render-recipe`.
//!
//! VCV draws each module panel once into a GPU framebuffer texture, then on
//! every normal frame just *blits* that cached texture. A panel is only
//! re-rendered when it is "dirty": its subpixel offset moved, its scale (zoom)
//! changed, or the viewport left the clip box it was last rendered for. That
//! re-render *decision* — the expensive-to-get-right, easy-to-test part — is
//! pure math and lives here in [`FramebufferCache`], fully tested without a GPU.
//!
//! The actual drawing (create/bind an FBO, fill paths, blit an image) is the
//! platform-specific, dependency-heavy part. It is expressed as the
//! [`Renderer`] trait — the seam a real backend (glfw-rs + glow + femtovg)
//! fills in. A [`NoopRenderer`] is provided so the control flow can be
//! exercised headlessly.

pub mod framebuffer;
pub mod math;
pub mod renderer;
pub mod scene;

pub use framebuffer::FramebufferCache;
pub use math::{Rect, Vec2};
pub use renderer::{FbHandle, NoopRenderer, Renderer, TextAlign};
pub use scene::{draw_module_panel, draw_rack, CableView, Knob, ModuleView};
