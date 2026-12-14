//! The page being cut: a Cameo mat or roll-fed media, and the color of the
//! material on it (purely a preview).

use crate::color::Rgba;
use crate::i18n::tr_args;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaType {
    Mat,
    Roll,
}

/// Standard Cameo mat sizes in millimetres (inkscape-silhouette's CAMEO_MATS).
pub const MAT_SIZES_MM: [(&str, f64, f64); 3] = [
    ("Cameo 12x12 in", 304.8, 304.8),
    ("Cameo 12x24 in", 304.8, 609.6),
    ("Portrait 8x12 in", 203.2, 304.8),
];
pub const DEFAULT_MAT_TITLE: &str = "Cameo 12x12 in";
pub const DEFAULT_MAT_SIZE_MM: (f64, f64) = (304.8, 304.8);

/// The Cameo 4 grips at most ~12in of width without a mat. The length is
/// whatever this job needs, not a hardware limit.
pub const ROLL_MAX_WIDTH_MM: f64 = 305.0;
pub const DEFAULT_ROLL_WIDTH_MM: f64 = 305.0;
pub const DEFAULT_ROLL_LENGTH_MM: f64 = 1000.0;

pub const DEFAULT_MATERIAL_COLOR: Rgba = Rgba::WHITE;

const SIZE_MATCH_TOLERANCE_MM: f64 = 0.1;

#[derive(Clone, Debug, PartialEq)]
pub struct Media {
    pub width_mm: f64,
    pub height_mm: f64,
    pub material_color: Rgba,
}

impl Default for Media {
    fn default() -> Self {
        Media {
            width_mm: DEFAULT_MAT_SIZE_MM.0,
            height_mm: DEFAULT_MAT_SIZE_MM.1,
            material_color: DEFAULT_MATERIAL_COLOR,
        }
    }
}

impl Media {
    pub fn title(&self) -> String {
        describe_media(self.width_mm, self.height_mm)
    }

    pub fn rect(&self) -> kurbo::Rect {
        kurbo::Rect::new(0.0, 0.0, self.width_mm, self.height_mm)
    }

    /// The mat preset this size is, if any.
    pub fn mat_preset(&self) -> Option<&'static str> {
        mat_preset(self.width_mm, self.height_mm)
    }
}

pub fn mat_preset(width_mm: f64, height_mm: f64) -> Option<&'static str> {
    MAT_SIZES_MM.iter().find_map(|(name, w, h)| {
        ((w - width_mm).abs() < SIZE_MATCH_TOLERANCE_MM
            && (h - height_mm).abs() < SIZE_MATCH_TOLERANCE_MM)
            .then_some(*name)
    })
}

/// A human title for a page size: the matching mat preset's name, or a
/// Roll/Custom label.
pub fn describe_media(width_mm: f64, height_mm: f64) -> String {
    if let Some(name) = mat_preset(width_mm, height_mm) {
        return name.to_string();
    }
    let template = if width_mm <= ROLL_MAX_WIDTH_MM + SIZE_MATCH_TOLERANCE_MM {
        crate::i18n::tr_noop("Roll · {width} × {height} mm")
    } else {
        crate::i18n::tr_noop("Custom · {width} × {height} mm")
    };
    tr_args(
        template,
        &[
            ("width", &format!("{width_mm:.0}")),
            ("height", &format!("{height_mm:.0}")),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describe_media_matches_known_mat_presets() {
        assert_eq!(describe_media(304.8, 304.8), "Cameo 12x12 in");
        assert_eq!(describe_media(304.8, 609.6), "Cameo 12x24 in");
        assert_eq!(describe_media(203.2, 304.8), "Portrait 8x12 in");
    }

    #[test]
    fn describe_media_labels_roll_vs_custom() {
        assert_eq!(describe_media(305.0, 1000.0), "Roll · 305 × 1000 mm");
        assert_eq!(describe_media(400.0, 500.0), "Custom · 400 × 500 mm");
    }
}
