//! Text outlines. A cutter cuts the outline, not the glyph, so text is
//! always shown and cut as its outline; text shapes also keep the text and
//! font, so they stay editable until converted to a plain path.

use std::sync::OnceLock;

use fontdb::{Database, Family, Query, Stretch, Style, Weight};
use kurbo::{Affine, BezPath};
use rustybuzz::ttf_parser::OutlineBuilder;

use crate::shape::{TextData, TextStyle};

/// Distance between baselines, as a multiple of the text height.
pub const LINE_SPACING: f64 = 1.25;
/// The text height is a point size at 96 dpi, as in the Python version
/// (Qt's), so the em square is 4/3 of it -- existing projects keep their
/// text size when it's edited.
const EM_PER_HEIGHT: f64 = 96.0 / 72.0;
/// Synthetic italic slant when a family has no italic face.
const OBLIQUE_SKEW: f64 = 0.2;
/// Tried in order for generic or unknown family names.
const FALLBACK_FAMILIES: [&str; 5] = [
    "DejaVu Sans",
    "Noto Sans",
    "Liberation Sans",
    "Cantarell",
    "FreeSans",
];
pub const DEFAULT_FAMILY: &str = "DejaVu Sans";

fn database() -> &'static Database {
    static DB: OnceLock<Database> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = Database::new();
        db.load_system_fonts();
        if let Some(family) = FALLBACK_FAMILIES.iter().find(|f| has_family(&db, f)) {
            db.set_sans_serif_family(*family);
        }
        db
    })
}

fn has_family(db: &Database, family: &str) -> bool {
    db.faces().any(|face| {
        face.families
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case(family))
    })
}

/// Installed font families, sorted, for the font picker.
pub fn families() -> Vec<String> {
    let mut names: Vec<String> = database()
        .faces()
        .filter_map(|face| face.families.first().map(|(name, _)| name.clone()))
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup();
    names
}

/// The family a style will actually be drawn with.
pub fn resolved_family(family: &str) -> String {
    let db = database();
    if has_family(db, family) {
        return family.to_string();
    }
    FALLBACK_FAMILIES
        .iter()
        .find(|f| has_family(db, f))
        .map_or_else(|| family.to_string(), |f| f.to_string())
}

struct PathSink<'a> {
    path: &'a mut BezPath,
    transform: Affine,
}

impl OutlineBuilder for PathSink<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.path
            .move_to(self.transform * kurbo::Point::new(x as f64, y as f64));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.path
            .line_to(self.transform * kurbo::Point::new(x as f64, y as f64));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let t = self.transform;
        self.path.quad_to(
            t * kurbo::Point::new(x1 as f64, y1 as f64),
            t * kurbo::Point::new(x as f64, y as f64),
        );
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let t = self.transform;
        self.path.curve_to(
            t * kurbo::Point::new(x1 as f64, y1 as f64),
            t * kurbo::Point::new(x2 as f64, y2 as f64),
            t * kurbo::Point::new(x as f64, y as f64),
        );
    }
    fn close(&mut self) {
        self.path.close_path();
    }
}

/// The outline of `text` in `style`, the first line's baseline starting at
/// the origin; further lines (separated by newlines) go below,
/// left-aligned. Millimetres, y down. Empty if no font can be found.
pub fn build_text_path(text: &str, style: &TextStyle) -> BezPath {
    let mut path = BezPath::new();
    let db = database();
    let family = resolved_family(&style.family);
    let query = Query {
        families: &[Family::Name(&family), Family::SansSerif],
        weight: if style.bold {
            Weight::BOLD
        } else {
            Weight::NORMAL
        },
        stretch: Stretch::Normal,
        style: if style.italic {
            Style::Italic
        } else {
            Style::Normal
        },
    };
    let Some(id) = db.query(&query) else {
        return path;
    };
    let is_italic = db.face(id).is_some_and(|f| f.style != Style::Normal);
    let em = style.height_mm * EM_PER_HEIGHT;
    let advance = style.height_mm * LINE_SPACING;
    db.with_face_data(id, |data, index| {
        let Some(face) = rustybuzz::Face::from_slice(data, index) else {
            return;
        };
        let scale = em / face.units_per_em() as f64;
        let slant = if style.italic && !is_italic {
            OBLIQUE_SKEW
        } else {
            0.0
        };
        for (line_index, line) in text.split('\n').enumerate() {
            if line.is_empty() {
                continue;
            }
            let mut buffer = rustybuzz::UnicodeBuffer::new();
            buffer.push_str(line);
            let glyphs = rustybuzz::shape(&face, &[], buffer);
            let baseline = line_index as f64 * advance;
            let mut pen = 0.0;
            for (info, position) in glyphs.glyph_infos().iter().zip(glyphs.glyph_positions()) {
                let x = pen + position.x_offset as f64 * scale;
                let y = baseline - position.y_offset as f64 * scale;
                // Font units, y up -> mm, y down (and slanted if needed).
                let transform = Affine::translate((x, y))
                    * Affine::new([1.0, 0.0, -slant, 1.0, 0.0, 0.0])
                    * Affine::scale_non_uniform(scale, -scale);
                let mut sink = PathSink {
                    path: &mut path,
                    transform,
                };
                face.outline_glyph(
                    rustybuzz::ttf_parser::GlyphId(info.glyph_id as u16),
                    &mut sink,
                );
                pen += position.x_advance as f64 * scale;
            }
        }
    });
    crate::geom::path::normalized(&path)
}

/// A text shape's outline in its local coordinates.
pub fn text_outline(data: &TextData) -> BezPath {
    crate::geom::path::transformed(&build_text_path(&data.text, &data.style), data.transform)
}

/// A new, editable text shape: the outline of `text`, its first baseline
/// starting at `origin` (scene mm).
pub fn text_shape(
    text: &str,
    style: TextStyle,
    origin: kurbo::Point,
    line_type: crate::LineType,
) -> crate::Shape {
    let data = TextData {
        text: text.to_string(),
        style,
        transform: Affine::translate(origin.to_vec2()),
    };
    let path = text_outline(&data);
    crate::Shape::new(
        crate::shape::Geometry::Text {
            path,
            fill_rule: crate::geom::FillRule::EvenOdd,
            text: data,
        },
        line_type,
    )
}

/// New text and style for a text shape, keeping the size changes,
/// mirroring and rotation it was given. Returns whether anything changed.
pub fn set_text(shape: &mut crate::Shape, new_text: &str, new_style: &TextStyle) -> bool {
    let crate::shape::Geometry::Text { path, text, .. } = &mut shape.geometry else {
        return false;
    };
    if text.text == new_text && text.style == *new_style {
        return false;
    }
    text.text = new_text.to_string();
    text.style = new_style.clone();
    *path = text_outline(text);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::path::bounds;

    fn style(height: f64) -> TextStyle {
        TextStyle {
            family: "Sans".into(),
            height_mm: height,
            bold: false,
            italic: false,
        }
    }

    #[test]
    fn text_is_nonempty_and_sits_on_the_baseline() {
        let path = build_text_path("Hi", &style(20.0));
        let b = bounds(&path).expect("a font is installed");
        assert!(b.x0 >= -1.0);
        assert!(b.y1 <= 1.0);
        // Same size as Qt drew it: a capital H about 0.73 em tall.
        let h = bounds(&build_text_path(
            "H",
            &TextStyle {
                family: "DejaVu Sans".into(),
                ..style(20.0)
            },
        ))
        .unwrap();
        assert!((h.y0 + 19.44).abs() < 0.3, "{h:?}");
    }

    #[test]
    fn empty_text_produces_empty_path() {
        assert!(build_text_path("", &style(20.0)).elements().is_empty());
    }

    #[test]
    fn multiline_text_stacks_lines() {
        let one = bounds(&build_text_path("A", &style(10.0))).unwrap();
        let two = bounds(&build_text_path("A\nA", &style(10.0))).unwrap();
        assert!((two.height() - one.height() - 12.5).abs() < 0.01);
    }

    #[test]
    fn italic_without_an_italic_face_is_slanted_and_bold_is_wider() {
        let plain = bounds(&build_text_path("l", &style(20.0))).unwrap();
        let italic = bounds(&build_text_path(
            "l",
            &TextStyle {
                italic: true,
                ..style(20.0)
            },
        ))
        .unwrap();
        assert!(italic.width() > plain.width());
        let bold = bounds(&build_text_path(
            "WWW",
            &TextStyle {
                bold: true,
                ..style(20.0)
            },
        ))
        .unwrap();
        assert!(
            bold.width()
                > bounds(&build_text_path("WWW", &style(20.0)))
                    .unwrap()
                    .width()
        );
    }
}
