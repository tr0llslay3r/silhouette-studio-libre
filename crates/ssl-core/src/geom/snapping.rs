//! Snapping: pull points and moved/resized shapes onto the grid, the
//! media's edges and center, and other shapes' edges and centers. Pure
//! geometry; the canvas decides when to snap and shows the guides.

use std::collections::BTreeSet;

use kurbo::{Line, Point, Rect};

use crate::document::Document;
use crate::shape::ShapeId;

/// How close (in screen pixels) something has to come to snap.
pub const SNAP_DISTANCE_PX: f64 = 8.0;
pub const GRID_SPACINGS_MM: [f64; 4] = [1.0, 2.5, 5.0, 10.0];
pub const DEFAULT_GRID_MM: f64 = 5.0;
const GUIDE_PAD: f64 = 4.0;

/// Snap values along one axis, each with the rect it came from.
type Targets = Vec<(f64, Rect)>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapSettings {
    pub grid: bool,
    pub grid_mm: f64,
    /// Other shapes and the media's edges/center.
    pub objects: bool,
}

impl Default for SnapSettings {
    fn default() -> Self {
        SnapSettings {
            grid: false,
            grid_mm: DEFAULT_GRID_MM,
            objects: true,
        }
    }
}

impl SnapSettings {
    pub fn enabled(&self) -> bool {
        self.grid || self.objects
    }
}

/// A correction: add (dx, dy) to what was dragged. `guides` are the
/// page-coordinate lines to show for the axes that snapped.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SnapResult {
    pub dx: f64,
    pub dy: f64,
    pub guides: Vec<Line>,
}

impl SnapResult {
    pub fn snapped(&self) -> bool {
        !self.guides.is_empty()
    }
}

/// SNAP_DISTANCE_PX in mm at `pixels_per_mm`.
pub fn threshold_mm(pixels_per_mm: f64) -> f64 {
    SNAP_DISTANCE_PX / pixels_per_mm.max(1e-6)
}

struct Best {
    correction: f64,
    value: f64,
    rect: Option<Rect>,
}

pub struct Snapper<'a> {
    pub document: &'a Document,
    pub settings: SnapSettings,
    pub exclude: &'a BTreeSet<ShapeId>,
}

impl Snapper<'_> {
    /// Candidate x and y values, each with the rect it came from (to draw
    /// the guide across both the target and the dragged thing).
    fn targets(&self) -> (Targets, Targets) {
        let (mut xs, mut ys) = (Vec::new(), Vec::new());
        if !self.settings.objects {
            return (xs, ys);
        }
        let rects = std::iter::once(self.document.media.rect()).chain(
            self.document
                .shapes
                .iter()
                .filter(|s| !self.exclude.contains(&s.id))
                .map(|s| s.scene_bounds()),
        );
        for rect in rects {
            for x in [rect.x0, rect.center().x, rect.x1] {
                xs.push((x, rect));
            }
            for y in [rect.y0, rect.center().y, rect.y1] {
                ys.push((y, rect));
            }
        }
        (xs, ys)
    }

    /// The closest match within threshold; object targets win ties with
    /// the grid.
    fn best(&self, candidates: &[f64], targets: &[(f64, Rect)], threshold: f64) -> Option<Best> {
        let mut best: Option<Best> = None;
        let better = |distance: f64, best: &Option<Best>| {
            distance <= threshold
                && best
                    .as_ref()
                    .is_none_or(|b| distance < b.correction.abs() - 1e-9)
        };
        for &candidate in candidates {
            for &(value, rect) in targets {
                if better((value - candidate).abs(), &best) {
                    best = Some(Best {
                        correction: value - candidate,
                        value,
                        rect: Some(rect),
                    });
                }
            }
            if self.settings.grid {
                let value = (candidate / self.settings.grid_mm).round() * self.settings.grid_mm;
                if better((value - candidate).abs(), &best) {
                    best = Some(Best {
                        correction: value - candidate,
                        value,
                        rect: None,
                    });
                }
            }
        }
        best
    }

    /// Correction lining up the rect's left/center/right and
    /// top/center/bottom with the nearest target on each axis.
    pub fn snap_rect(&self, rect: Rect, threshold: f64) -> SnapResult {
        let mut result = SnapResult::default();
        if !self.settings.enabled() {
            return result;
        }
        let (xs, ys) = self.targets();
        let best_x = self.best(&[rect.x0, rect.center().x, rect.x1], &xs, threshold);
        let best_y = self.best(&[rect.y0, rect.center().y, rect.y1], &ys, threshold);
        result.dx = best_x.as_ref().map_or(0.0, |b| b.correction);
        result.dy = best_y.as_ref().map_or(0.0, |b| b.correction);
        let moved = rect + kurbo::Vec2::new(result.dx, result.dy);
        if let Some(b) = best_x {
            result.guides.push(vertical_guide(b.value, moved, b.rect));
        }
        if let Some(b) = best_y {
            result.guides.push(horizontal_guide(b.value, moved, b.rect));
        }
        result
    }

    pub fn snap_point(&self, point: Point, threshold: f64) -> (Point, SnapResult) {
        self.snap_point_axes(point, threshold, true, true)
    }

    /// Restricted to some axes (a resize handle on an edge moves along one
    /// axis only).
    pub fn snap_point_axes(
        &self,
        point: Point,
        threshold: f64,
        snap_x: bool,
        snap_y: bool,
    ) -> (Point, SnapResult) {
        let mut result = SnapResult::default();
        if !self.settings.enabled() {
            return (point, result);
        }
        let (xs, ys) = self.targets();
        let best_x = if snap_x {
            self.best(&[point.x], &xs, threshold)
        } else {
            None
        };
        let best_y = if snap_y {
            self.best(&[point.y], &ys, threshold)
        } else {
            None
        };
        result.dx = best_x.as_ref().map_or(0.0, |b| b.correction);
        result.dy = best_y.as_ref().map_or(0.0, |b| b.correction);
        let snapped = Point::new(point.x + result.dx, point.y + result.dy);
        let marker = Rect::from_points(snapped, snapped);
        if let Some(b) = best_x {
            result.guides.push(vertical_guide(b.value, marker, b.rect));
        }
        if let Some(b) = best_y {
            result
                .guides
                .push(horizontal_guide(b.value, marker, b.rect));
        }
        (snapped, result)
    }
}

fn vertical_guide(x: f64, moved: Rect, target: Option<Rect>) -> Line {
    let (top, bottom) = match target {
        Some(t) => (moved.y0.min(t.y0), moved.y1.max(t.y1)),
        None => (moved.y0, moved.y1),
    };
    Line::new((x, top - GUIDE_PAD), (x, bottom + GUIDE_PAD))
}

fn horizontal_guide(y: f64, moved: Rect, target: Option<Rect>) -> Line {
    let (left, right) = match target {
        Some(t) => (moved.x0.min(t.x0), moved.x1.max(t.x1)),
        None => (moved.x0, moved.x1),
    };
    Line::new((left - GUIDE_PAD, y), (right + GUIDE_PAD, y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LineType, Shape};

    fn doc_with_target() -> (Document, ShapeId) {
        let mut doc = Document::new();
        let id = doc.add(Shape::rect(
            Rect::new(100.0, 100.0, 120.0, 120.0),
            LineType::Cut,
        ));
        (doc, id)
    }

    #[test]
    fn rect_snaps_its_left_edge_to_another_shapes_right_edge() {
        let (doc, _) = doc_with_target();
        let none = BTreeSet::new();
        let snapper = Snapper {
            document: &doc,
            settings: SnapSettings::default(),
            exclude: &none,
        };
        let result = snapper.snap_rect(Rect::new(121.5, 50.0, 131.5, 60.0), 2.0);
        assert!((result.dx + 1.5).abs() < 1e-9);
        assert_eq!(result.guides.len(), 1);
    }

    #[test]
    fn nothing_within_threshold_means_no_snap() {
        let (doc, _) = doc_with_target();
        let none = BTreeSet::new();
        let snapper = Snapper {
            document: &doc,
            settings: SnapSettings::default(),
            exclude: &none,
        };
        let result = snapper.snap_rect(Rect::new(131.0, 51.0, 141.0, 61.0), 2.0);
        assert!(!result.snapped() && result.dx == 0.0 && result.dy == 0.0);
    }

    #[test]
    fn media_edges_and_center_are_targets() {
        let doc = Document::new();
        let none = BTreeSet::new();
        let snapper = Snapper {
            document: &doc,
            settings: SnapSettings::default(),
            exclude: &none,
        };
        let (p, _) = snapper.snap_point(Point::new(1.0, 151.9), 2.0);
        assert_eq!(p, Point::new(0.0, 152.4));
    }

    #[test]
    fn grid_snapping_uses_the_spacing_and_off_changes_nothing() {
        let doc = Document::new();
        let none = BTreeSet::new();
        let settings = SnapSettings {
            grid: true,
            grid_mm: 2.5,
            objects: false,
        };
        let snapper = Snapper {
            document: &doc,
            settings,
            exclude: &none,
        };
        assert_eq!(
            snapper.snap_point(Point::new(6.1, 8.6), 1.5).0,
            Point::new(5.0, 7.5)
        );
        let off = Snapper {
            document: &doc,
            settings: SnapSettings {
                grid: false,
                grid_mm: 2.5,
                objects: false,
            },
            exclude: &none,
        };
        assert_eq!(
            off.snap_point(Point::new(6.1, 8.6), 1.5).0,
            Point::new(6.1, 8.6)
        );
    }

    #[test]
    fn excluded_shapes_are_no_targets() {
        let (doc, id) = doc_with_target();
        let exclude = BTreeSet::from([id]);
        let snapper = Snapper {
            document: &doc,
            settings: SnapSettings::default(),
            exclude: &exclude,
        };
        assert!(!snapper.snap_point(Point::new(121.0, 50.0), 2.0).1.snapped());
    }

    #[test]
    fn axis_restricted_snapping() {
        let (doc, _) = doc_with_target();
        let none = BTreeSet::new();
        let snapper = Snapper {
            document: &doc,
            settings: SnapSettings::default(),
            exclude: &none,
        };
        let (p, result) = snapper.snap_point_axes(Point::new(121.0, 101.0), 2.0, true, false);
        assert_eq!(p, Point::new(120.0, 101.0));
        assert_eq!(result.guides.len(), 1);
    }

    #[test]
    fn threshold_is_constant_on_screen() {
        assert_eq!(threshold_mm(4.0), 2.0);
        assert_eq!(threshold_mm(8.0), 1.0);
    }
}
