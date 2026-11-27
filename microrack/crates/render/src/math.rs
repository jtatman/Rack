//! Minimal 2D vector/rect math, matching the pieces of VCV's `math::Vec` /
//! `math::Rect` that the framebuffer re-render decision needs.

/// A 2D vector / point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

impl Vec2 {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub const fn zero() -> Self {
        Self { x: 0.0, y: 0.0 }
    }

    pub fn floor(self) -> Vec2 {
        Vec2::new(self.x.floor(), self.y.floor())
    }

    pub fn minus(self, other: Vec2) -> Vec2 {
        Vec2::new(self.x - other.x, self.y - other.y)
    }

    pub fn plus(self, other: Vec2) -> Vec2 {
        Vec2::new(self.x + other.x, self.y + other.y)
    }

    /// Squared magnitude (VCV's `Vec::square`).
    pub fn square(self) -> f32 {
        self.x * self.x + self.y * self.y
    }

    pub fn approx_eq(self, other: Vec2, epsilon: f32) -> bool {
        (self.x - other.x).abs() <= epsilon && (self.y - other.y).abs() <= epsilon
    }
}

/// An axis-aligned rectangle: top-left `pos`, `size`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub pos: Vec2,
    pub size: Vec2,
}

impl Rect {
    pub const fn new(pos: Vec2, size: Vec2) -> Self {
        Self { pos, size }
    }

    /// A rectangle covering everything (VCV's `Rect::inf`).
    pub fn inf() -> Rect {
        Rect::new(
            Vec2::new(f32::NEG_INFINITY, f32::NEG_INFINITY),
            Vec2::new(f32::INFINITY, f32::INFINITY),
        )
    }

    pub fn bottom_right(&self) -> Vec2 {
        // Infinity-safe: an infinite extent stays +inf rather than becoming NaN
        // from (-inf) + (inf), so an infinite Rect contains everything.
        let extent = |p: f32, s: f32| if s.is_infinite() { s } else { p + s };
        Vec2::new(extent(self.pos.x, self.size.x), extent(self.pos.y, self.size.y))
    }

    /// Whether `other` is fully contained within `self`.
    pub fn contains(&self, other: &Rect) -> bool {
        let a0 = self.pos;
        let a1 = self.bottom_right();
        let b0 = other.pos;
        let b1 = other.bottom_right();
        a0.x <= b0.x && a0.y <= b0.y && b1.x <= a1.x && b1.y <= a1.y
    }
}
