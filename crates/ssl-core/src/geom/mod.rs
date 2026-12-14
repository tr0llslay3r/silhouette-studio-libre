//! Geometry helpers. Paths are `kurbo::BezPath`s in millimetres; closed
//! subpaths end with an explicit `ClosePath`, curves are always cubic.

pub mod bezier;
pub mod boolean;
pub mod node_editing;
pub mod path;
pub mod shapes;
pub mod smoothing;
pub mod snapping;
pub mod transforms;

pub use kurbo::{Affine, BezPath, PathEl, Point, Rect, Vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum FillRule {
    /// SVG's default ("nonzero"), Qt's WindingFill.
    #[default]
    NonZero,
    EvenOdd,
}

impl FillRule {
    pub fn svg_name(self) -> &'static str {
        match self {
            FillRule::NonZero => "nonzero",
            FillRule::EvenOdd => "evenodd",
        }
    }
}
