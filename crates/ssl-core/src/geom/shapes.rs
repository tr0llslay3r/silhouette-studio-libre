//! Outlines for the polygon, star and line tools. Polygons and stars are
//! built as unit shapes pointing up, then stretched to fill the dragged box
//! exactly, so what you drag is what you get.

use std::f64::consts::PI;

use kurbo::{Affine, BezPath, Point, Rect, Vec2};

use super::path;

pub const MIN_SIDES: u32 = 3;
pub const MAX_SIDES: u32 = 64;
pub const MIN_POINTS: u32 = 3;
pub const MAX_POINTS: u32 = 64;
pub const DEFAULT_SIDES: u32 = 6;
pub const DEFAULT_POINTS: u32 = 5;
/// Inner radius as a fraction of the outer one: the classic five-pointed
/// star with straight "shoulders".
pub const DEFAULT_INNER_RATIO: f64 = 0.382;

fn fit_to_rect(points: &[Point], rect: Rect) -> BezPath {
    let mut bez = BezPath::new();
    bez.move_to(points[0]);
    points[1..].iter().for_each(|p| bez.line_to(*p));
    bez.close_path();
    let Some(bounds) = path::bounds(&bez) else {
        return BezPath::new();
    };
    if bounds.width() <= 0.0
        || bounds.height() <= 0.0
        || rect.width() <= 0.0
        || rect.height() <= 0.0
    {
        return BezPath::new();
    }
    let transform = Affine::translate(rect.origin().to_vec2())
        * Affine::scale_non_uniform(
            rect.width() / bounds.width(),
            rect.height() / bounds.height(),
        )
        * Affine::translate(-bounds.origin().to_vec2());
    path::transformed(&bez, transform)
}

/// `count` points on a circle, starting straight up (-90° with y down).
fn ring(count: u32, radius: f64, offset: f64) -> Vec<Point> {
    (0..count)
        .map(|i| {
            let angle = -PI / 2.0 + offset + 2.0 * PI * i as f64 / count as f64;
            Point::new(radius * angle.cos(), radius * angle.sin())
        })
        .collect()
}

/// A regular polygon with a corner at the top, stretched to fill rect.
pub fn polygon_path(rect: Rect, sides: u32) -> BezPath {
    fit_to_rect(&ring(sides.clamp(MIN_SIDES, MAX_SIDES), 1.0, 0.0), rect)
}

/// A star with a point at the top, stretched to fill rect. `inner_ratio`
/// is the inner radius as a fraction of the outer one.
pub fn star_path(rect: Rect, points: u32, inner_ratio: f64) -> BezPath {
    let points = points.clamp(MIN_POINTS, MAX_POINTS);
    let inner_ratio = inner_ratio.clamp(0.05, 0.95);
    let outer = ring(points, 1.0, 0.0);
    let inner = ring(points, inner_ratio, PI / points as f64);
    let vertices: Vec<Point> = outer
        .into_iter()
        .zip(inner)
        .flat_map(|(o, i)| [o, i])
        .collect();
    fit_to_rect(&vertices, rect)
}

pub fn line_path(start: Point, end: Point) -> BezPath {
    let mut bez = BezPath::new();
    bez.move_to(start);
    bez.line_to(end);
    bez
}

/// `end` moved onto the nearest direction from `start` that is a multiple
/// of `step_degrees`, keeping the distance (Shift while drawing a line).
pub fn constrain_angle(start: Point, end: Point, step_degrees: f64) -> Point {
    let delta = end - start;
    let length = delta.hypot();
    if length == 0.0 {
        return end;
    }
    let step = step_degrees.to_radians();
    let angle = (delta.atan2() / step).round() * step;
    start + Vec2::from_angle(angle) * length
}

/// The drag rectangle from `start` towards `end`, made square (Shift while
/// drawing a box-shaped tool): the larger side wins, keeping direction.
pub fn square_rect(start: Point, end: Point) -> Rect {
    let delta = end - start;
    let side = delta.x.abs().max(delta.y.abs());
    let sign = |v: f64| if v < 0.0 { -1.0 } else { 1.0 };
    Rect::from_points(
        start,
        start + Vec2::new(side * sign(delta.x), side * sign(delta.y)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect() -> Rect {
        Rect::new(10.0, 20.0, 70.0, 60.0)
    }

    #[test]
    fn polygon_fills_the_dragged_box() {
        for sides in [3, 5, 6, 8] {
            let path = polygon_path(rect(), sides);
            let b = path::bounds(&path).unwrap();
            assert!(
                (b.x0 - 10.0).abs() < 1e-9
                    && (b.y1 - 60.0).abs() < 1e-9
                    && (b.x1 - 70.0).abs() < 1e-9
            );
            assert_eq!(path.elements().len(), sides as usize + 1);
        }
    }

    #[test]
    fn polygon_sides_are_clamped() {
        assert_eq!(polygon_path(rect(), 1).elements().len(), 4);
        assert_eq!(polygon_path(rect(), 1000).elements().len(), 65);
    }

    #[test]
    fn star_has_twice_the_points_and_its_tip_at_the_top() {
        let path = star_path(rect(), 5, DEFAULT_INNER_RATIO);
        assert_eq!(path.elements().len(), 11);
        let first = path.elements()[0].end_point().unwrap();
        assert!((first.x - 40.0).abs() < 1e-9 && (first.y - 20.0).abs() < 1e-9);
    }

    #[test]
    fn empty_box_gives_no_shape() {
        assert!(
            polygon_path(Rect::new(0.0, 0.0, 0.0, 10.0), 5)
                .elements()
                .is_empty()
        );
    }

    #[test]
    fn constrain_angle_snaps_to_15_degrees() {
        let end = constrain_angle(Point::ZERO, Point::new(10.0, 1.0), 15.0);
        assert!((end.y).abs() < 1e-9 && (end.x - 101f64.sqrt()).abs() < 1e-9);
        let diagonal = constrain_angle(Point::ZERO, Point::new(10.0, 9.0), 15.0);
        assert!((diagonal.x - diagonal.y).abs() < 1e-9);
    }

    #[test]
    fn square_rect_keeps_the_drag_direction() {
        assert_eq!(
            square_rect(Point::new(10.0, 10.0), Point::new(0.0, 15.0)),
            Rect::new(0.0, 10.0, 10.0, 20.0)
        );
    }
}
