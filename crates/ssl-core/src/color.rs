//! Colors as stored on shapes and the material. "No fill" is just a fully
//! transparent color, not a separate state, so color pickers (with alpha)
//! are the only UI needed.

use std::str::FromStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const BLACK: Rgba = Rgba::rgb(0, 0, 0);
    pub const WHITE: Rgba = Rgba::rgb(255, 255, 255);
    pub const TRANSPARENT: Rgba = Rgba::new(0, 0, 0, 0);

    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Rgba { r, g, b, a }
    }

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Rgba::new(r, g, b, 255)
    }

    /// `#rrggbb`, lower case, without alpha (like QColor::name()).
    pub fn name(&self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }

    pub fn alpha_f(&self) -> f64 {
        self.a as f64 / 255.0
    }

    pub fn with_alpha_f(self, alpha: f64) -> Self {
        Rgba {
            a: (alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
            ..self
        }
    }

    /// Any CSS color (`#abc`, `#aabbcc`, `red`, `rgb(...)`); None if invalid.
    pub fn parse(text: &str) -> Option<Self> {
        let color = svgtypes::Color::from_str(text.trim()).ok()?;
        Some(Rgba::new(color.red, color.green, color.blue, color.alpha))
    }

    pub fn is_dark(&self) -> bool {
        (0.299 * self.r as f64 + 0.587 * self.g as f64 + 0.114 * self.b as f64) < 128.0
    }
}
