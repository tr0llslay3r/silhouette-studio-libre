//! Shapes on the canvas.
//!
//! Each shape carries three independent things: the line type (the
//! cutting instruction, shown by dash pattern), the line color and the
//! fill color (both purely a preview of the finished piece).
//!
//! A shape's position lives in `pos`; everything else (size, rotation,
//! mirroring) is baked into its rect/path geometry, which keeps resize
//! math simple and saved coordinates exact.
//!
//! Grouping is logical: every shape stays top-level and carries
//! `group_path`, its group ids from outermost to innermost. Selecting any
//! member selects its whole outermost group.

use std::sync::atomic::{AtomicU64, Ordering};

use kurbo::{Affine, BezPath, Rect, Vec2};

use crate::color::Rgba;
use crate::geom::{FillRule, path};
use crate::line_type::LineType;

pub const DEFAULT_LINE_COLOR: Rgba = Rgba::BLACK;
/// Transparent = "no fill".
pub const DEFAULT_FILL_COLOR: Rgba = Rgba::TRANSPARENT;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ShapeId(pub u64);

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

impl ShapeId {
    pub fn fresh() -> Self {
        ShapeId(NEXT_ID.fetch_add(1, Ordering::Relaxed))
    }
}

pub fn new_group_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_string()
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    pub family: String,
    pub height_mm: f64,
    pub bold: bool,
    pub italic: bool,
}

/// What an editable text keeps besides its outline. `transform` maps the
/// plain outline (first baseline starting at the origin) onto the shape's
/// local coordinates; resizing, mirroring and rotating update it, so
/// edited text keeps the size, slant and orientation the old text had.
#[derive(Clone, Debug, PartialEq)]
pub struct TextData {
    pub text: String,
    pub style: TextStyle,
    pub transform: Affine,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Geometry {
    /// Rectangle; `corner_radius` (mm) stays exact when resized and is
    /// limited to half the shorter side.
    Rect {
        rect: Rect,
        corner_radius: f64,
    },
    Ellipse {
        rect: Rect,
    },
    Path {
        path: BezPath,
        fill_rule: FillRule,
    },
    /// Text that is still editable: shown and cut as `path` (its outline).
    Text {
        path: BezPath,
        fill_rule: FillRule,
        text: TextData,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub id: ShapeId,
    pub geometry: Geometry,
    pub pos: Vec2,
    pub line_type: LineType,
    pub line_color: Rgba,
    pub fill_color: Rgba,
    pub group_path: Vec<String>,
}

impl Shape {
    pub fn new(geometry: Geometry, line_type: LineType) -> Self {
        Shape {
            id: ShapeId::fresh(),
            geometry,
            pos: Vec2::ZERO,
            line_type,
            line_color: DEFAULT_LINE_COLOR,
            fill_color: DEFAULT_FILL_COLOR,
            group_path: Vec::new(),
        }
    }

    pub fn rect(rect: Rect, line_type: LineType) -> Self {
        Shape::new(
            Geometry::Rect {
                rect: rect.abs(),
                corner_radius: 0.0,
            },
            line_type,
        )
    }

    pub fn rounded_rect(rect: Rect, corner_radius: f64, line_type: LineType) -> Self {
        Shape::new(
            Geometry::Rect {
                rect: rect.abs(),
                corner_radius: corner_radius.max(0.0),
            },
            line_type,
        )
    }

    pub fn ellipse(rect: Rect, line_type: LineType) -> Self {
        Shape::new(Geometry::Ellipse { rect: rect.abs() }, line_type)
    }

    /// A path shape; even-odd, like every path the Python version made
    /// (Qt's default), so overlapping subpaths leave holes.
    pub fn path(bez: BezPath, line_type: LineType) -> Self {
        Shape::path_with_rule(bez, FillRule::EvenOdd, line_type)
    }

    pub fn path_with_rule(bez: BezPath, fill_rule: FillRule, line_type: LineType) -> Self {
        Shape::new(
            Geometry::Path {
                path: path::normalized(&bez),
                fill_rule,
            },
            line_type,
        )
    }

    pub fn with_colors(mut self, line_color: Rgba, fill_color: Rgba) -> Self {
        self.line_color = line_color;
        self.fill_color = fill_color;
        self
    }

    pub fn with_groups(mut self, group_path: Vec<String>) -> Self {
        self.group_path = group_path;
        self
    }

    /// The same shape with a fresh id (for duplicates).
    pub fn duplicate(&self) -> Self {
        Shape {
            id: ShapeId::fresh(),
            ..self.clone()
        }
    }

    pub fn is_text(&self) -> bool {
        matches!(self.geometry, Geometry::Text { .. })
    }

    pub fn text(&self) -> Option<&TextData> {
        match &self.geometry {
            Geometry::Text { text, .. } => Some(text),
            _ => None,
        }
    }

    pub fn corner_radius(&self) -> f64 {
        match self.geometry {
            Geometry::Rect { corner_radius, .. } => corner_radius,
            _ => 0.0,
        }
    }

    pub fn effective_corner_radius(&self) -> f64 {
        match self.geometry {
            Geometry::Rect {
                rect,
                corner_radius,
            } => corner_radius
                .min(rect.width().abs() / 2.0)
                .min(rect.height().abs() / 2.0),
            _ => 0.0,
        }
    }

    pub fn fill_rule(&self) -> FillRule {
        match self.geometry {
            Geometry::Path { fill_rule, .. } | Geometry::Text { fill_rule, .. } => fill_rule,
            _ => FillRule::EvenOdd,
        }
    }

    /// The true outline (not a stroked pen outline) in local coordinates.
    pub fn local_path(&self) -> BezPath {
        match &self.geometry {
            Geometry::Rect { rect, .. } => {
                path::rounded_rect_path(*rect, self.effective_corner_radius())
            }
            Geometry::Ellipse { rect } => path::ellipse_path(*rect),
            Geometry::Path { path, .. } | Geometry::Text { path, .. } => path.clone(),
        }
    }

    /// The true outline in scene coordinates -- what gets cut and saved.
    pub fn scene_path(&self) -> BezPath {
        path::translated(&self.local_path(), self.pos)
    }

    /// True geometric bounds in local coordinates (no pen-width padding).
    pub fn local_bounds(&self) -> Rect {
        match &self.geometry {
            Geometry::Rect { rect, .. } | Geometry::Ellipse { rect } => *rect,
            Geometry::Path { path, .. } | Geometry::Text { path, .. } => {
                path::bounds(path).unwrap_or(Rect::ZERO)
            }
        }
    }

    pub fn scene_bounds(&self) -> Rect {
        self.local_bounds() + self.pos
    }

    /// Replace a path/text shape's outline (local coordinates). Text keeps
    /// its text data -- callers converting it go through `into_plain_path`.
    pub fn set_local_path(&mut self, new_path: BezPath) {
        match &mut self.geometry {
            Geometry::Path { path, .. } | Geometry::Text { path, .. } => {
                *path = path::normalized(&new_path)
            }
            _ => panic!("set_local_path on a rect/ellipse"),
        }
    }

    /// Transform the outline in local coordinates; text remembers it.
    pub fn apply_local_transform(&mut self, transform: Affine) {
        match &mut self.geometry {
            Geometry::Path { path, .. } => path.apply_affine(transform),
            Geometry::Text { path, text, .. } => {
                path.apply_affine(transform);
                text.transform = transform * text.transform;
            }
            Geometry::Rect { rect, .. } | Geometry::Ellipse { rect } => {
                *rect = transform.transform_rect_bbox(*rect)
            }
        }
    }

    /// Resize so the local bounding box becomes `new_rect`. Rects/ellipses
    /// get a new rect; paths are rescaled by the transform mapping the old
    /// box onto the new one (a straight horizontal/vertical line keeps its
    /// zero dimension).
    pub fn set_local_rect(&mut self, new_rect: Rect) {
        let new_rect = new_rect.abs();
        match &mut self.geometry {
            Geometry::Rect { rect, .. } | Geometry::Ellipse { rect } => *rect = new_rect,
            Geometry::Path { .. } | Geometry::Text { .. } => {
                let old = self.local_bounds();
                if old.width() == 0.0 && old.height() == 0.0 {
                    return;
                }
                let sx = if old.width() != 0.0 {
                    new_rect.width() / old.width()
                } else {
                    1.0
                };
                let sy = if old.height() != 0.0 {
                    new_rect.height() / old.height()
                } else {
                    1.0
                };
                let transform = Affine::translate(new_rect.origin().to_vec2())
                    * Affine::scale_non_uniform(sx, sy)
                    * Affine::translate(-old.origin().to_vec2());
                self.apply_local_transform(transform);
            }
        }
    }

    pub fn set_scene_rect(&mut self, scene_rect: Rect) {
        self.set_local_rect(scene_rect - self.pos);
    }

    /// The same shape as a plain path (text converted to outlines, rects
    /// and ellipses to their outline), keeping id, position and colors.
    pub fn into_plain_path(self) -> Shape {
        let geometry = Geometry::Path {
            path: self.local_path(),
            fill_rule: self.fill_rule(),
        };
        Shape { geometry, ..self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_black_line_and_no_fill() {
        let shape = Shape::rect(Rect::new(0.0, 0.0, 10.0, 10.0), LineType::Cut);
        assert_eq!(shape.line_color, Rgba::BLACK);
        assert_eq!(shape.fill_color.a, 0);
    }

    #[test]
    fn resize_helper_resizes_rect_and_path() {
        let mut rect = Shape::rect(Rect::new(10.0, 10.0, 60.0, 60.0), LineType::Cut);
        rect.set_local_rect(Rect::new(10.0, 10.0, 100.0, 90.0));
        assert_eq!(rect.local_bounds().size(), (90.0, 80.0).into());

        let mut p = Shape::path(
            path::rect_path(Rect::new(0.0, 0.0, 10.0, 10.0)),
            LineType::Draw,
        );
        p.set_local_rect(Rect::new(0.0, 0.0, 20.0, 5.0));
        let b = p.local_bounds();
        assert_eq!((b.width().round(), b.height().round()), (20.0, 5.0));
    }

    #[test]
    fn scene_path_includes_position() {
        let mut shape = Shape::rect(Rect::new(10.0, 10.0, 40.0, 30.0), LineType::Cut);
        shape.pos = Vec2::new(5.0, 0.0);
        assert_eq!(
            path::bounds(&shape.scene_path()),
            Some(Rect::new(15.0, 10.0, 45.0, 30.0))
        );
    }

    #[test]
    fn corner_radius_is_limited_to_half_the_shorter_side() {
        let shape = Shape::rounded_rect(Rect::new(0.0, 0.0, 40.0, 10.0), 8.0, LineType::Cut);
        assert_eq!(shape.effective_corner_radius(), 5.0);
        assert_eq!(
            path::bounds(&shape.local_path()),
            Some(Rect::new(0.0, 0.0, 40.0, 10.0))
        );
    }
}
