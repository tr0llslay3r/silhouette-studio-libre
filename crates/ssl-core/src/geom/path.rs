//! Building and inspecting paths.

use kurbo::{Affine, Arc, BezPath, PathEl, Point, Rect, Shape, Vec2};

/// Same tolerance Qt uses to decide two points are the same.
pub const SAME_POINT_EPSILON: f64 = 1e-9;

/// Kappa for approximating a quarter circle with one cubic.
const KAPPA: f64 = 0.552_284_749_830_793_4;

/// Rectangle, starting top-left and running clockwise on screen (y down).
pub fn rect_path(rect: Rect) -> BezPath {
    let mut path = BezPath::new();
    path.move_to((rect.x0, rect.y0));
    path.line_to((rect.x1, rect.y0));
    path.line_to((rect.x1, rect.y1));
    path.line_to((rect.x0, rect.y1));
    path.close_path();
    path
}

/// Ellipse inscribed in rect, as four cubics starting at the right-hand
/// middle point and running clockwise on screen (like Qt's addEllipse, so
/// cut direction matches what the Python version produced).
pub fn ellipse_path(rect: Rect) -> BezPath {
    let c = rect.center();
    let (rx, ry) = (rect.width() / 2.0, rect.height() / 2.0);
    let (kx, ky) = (rx * KAPPA, ry * KAPPA);
    let mut path = BezPath::new();
    path.move_to((c.x + rx, c.y));
    path.curve_to((c.x + rx, c.y + ky), (c.x + kx, c.y + ry), (c.x, c.y + ry));
    path.curve_to((c.x - kx, c.y + ry), (c.x - rx, c.y + ky), (c.x - rx, c.y));
    path.curve_to((c.x - rx, c.y - ky), (c.x - kx, c.y - ry), (c.x, c.y - ry));
    path.curve_to((c.x + kx, c.y - ry), (c.x + rx, c.y - ky), (c.x + rx, c.y));
    path.close_path();
    path
}

/// Rectangle with circular corners of `radius` (already limited by the
/// caller to half the shorter side).
pub fn rounded_rect_path(rect: Rect, radius: f64) -> BezPath {
    if radius <= 0.0 {
        return rect_path(rect);
    }
    let rect = rect.abs();
    let r = radius;
    let k = r * KAPPA;
    let (x0, y0, x1, y1) = (rect.x0, rect.y0, rect.x1, rect.y1);
    // Clockwise from the top of the left side, like Qt's addRoundedRect.
    let mut path = BezPath::new();
    path.move_to((x0, y0 + r));
    path.curve_to((x0, y0 + r - k), (x0 + r - k, y0), (x0 + r, y0));
    path.line_to((x1 - r, y0));
    path.curve_to((x1 - r + k, y0), (x1, y0 + r - k), (x1, y0 + r));
    path.line_to((x1, y1 - r));
    path.curve_to((x1, y1 - r + k), (x1 - r + k, y1), (x1 - r, y1));
    path.line_to((x0 + r, y1));
    path.curve_to((x0 + r - k, y1), (x0, y1 - r + k), (x0, y1 - r));
    path.line_to((x0, y0 + r));
    path.close_path();
    remove_degenerate_lines(path)
}

/// Drop zero-length line segments (a fully rounded side has none).
fn remove_degenerate_lines(path: BezPath) -> BezPath {
    let mut out = BezPath::new();
    let mut last = Point::ZERO;
    for el in path.elements() {
        match *el {
            PathEl::LineTo(p) if same_point(p, last) => continue,
            PathEl::MoveTo(p)
            | PathEl::LineTo(p)
            | PathEl::QuadTo(_, p)
            | PathEl::CurveTo(_, _, p) => {
                last = p;
                out.push(*el);
            }
            PathEl::ClosePath => out.push(*el),
        }
    }
    out
}

pub fn same_point(a: Point, b: Point) -> bool {
    (a - b).hypot() <= SAME_POINT_EPSILON * a.to_vec2().hypot().max(1.0)
}

/// Exact bounds of the curve (not of its control points); None if empty.
pub fn bounds(path: &BezPath) -> Option<Rect> {
    if path.elements().is_empty() {
        return None;
    }
    // A lone MoveTo has no segments, so kurbo's bounding box would ignore it.
    let mut rect: Option<Rect> = None;
    for el in path.elements() {
        if let PathEl::MoveTo(p) = el {
            rect = Some(rect.map_or(Rect::from_points(*p, *p), |r| r.union_pt(*p)));
        }
    }
    let curve_bounds = path.bounding_box();
    match rect {
        Some(r) if path.segments().next().is_some() => Some(r.union(curve_bounds)),
        other => other,
    }
}

/// True if the path has no segments at all.
pub fn is_empty(path: &BezPath) -> bool {
    path.segments().next().is_none()
}

/// Map a path through an affine transform.
pub fn transformed(path: &BezPath, transform: Affine) -> BezPath {
    let mut out = path.clone();
    out.apply_affine(transform);
    out
}

pub fn translated(path: &BezPath, offset: Vec2) -> BezPath {
    transformed(path, Affine::translate(offset))
}

/// Canonical form: quadratic curves become cubics, and a subpath that ends
/// where it started without a ClosePath gets one (Python-era project files
/// never wrote "Z"; the cut planner and node editor rely on ClosePath).
pub fn normalized(path: &BezPath) -> BezPath {
    let mut out = BezPath::new();
    let mut start = Point::ZERO;
    let mut last = Point::ZERO;
    let mut open = false;
    let mut segments = 0usize;
    let close_if_returned =
        |out: &mut BezPath, open: bool, segments: usize, start: Point, last: Point| {
            if open && segments > 1 && same_point(start, last) {
                out.close_path();
            }
        };
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => {
                close_if_returned(&mut out, open, segments, start, last);
                out.move_to(p);
                start = p;
                last = p;
                open = true;
                segments = 0;
            }
            PathEl::LineTo(p) => {
                out.line_to(p);
                last = p;
                segments += 1;
            }
            PathEl::QuadTo(c, p) => {
                let c1 = last + (c - last) * (2.0 / 3.0);
                let c2 = p + (c - p) * (2.0 / 3.0);
                out.curve_to(c1, c2, p);
                last = p;
                segments += 1;
            }
            PathEl::CurveTo(c1, c2, p) => {
                out.curve_to(c1, c2, p);
                last = p;
                segments += 1;
            }
            PathEl::ClosePath => {
                if open {
                    out.close_path();
                }
                open = false;
                last = start;
            }
        }
    }
    close_if_returned(&mut out, open, segments, start, last);
    out
}

/// One subpath: its elements, starting with MoveTo.
pub fn subpaths(path: &BezPath) -> Vec<BezPath> {
    let mut result: Vec<BezPath> = Vec::new();
    for el in path.elements() {
        if matches!(el, PathEl::MoveTo(_)) || result.is_empty() {
            result.push(BezPath::new());
        }
        result.last_mut().unwrap().push(*el);
    }
    result.retain(|p| !is_empty(p));
    result
}

pub fn is_closed(subpath: &BezPath) -> bool {
    matches!(subpath.elements().last(), Some(PathEl::ClosePath))
}

/// Points along the subpaths, curves flattened to within `tolerance`, each
/// with whether it is closed. Closed ones don't repeat the start point.
pub fn flatten(path: &BezPath, tolerance: f64) -> Vec<(Vec<Point>, bool)> {
    let mut result = Vec::new();
    for sub in subpaths(path) {
        let mut points = Vec::new();
        let closed = is_closed(&sub);
        kurbo::flatten(sub.elements().iter().copied(), tolerance, |el| match el {
            PathEl::MoveTo(p) | PathEl::LineTo(p) => {
                if points.last().is_none_or(|q: &Point| !same_point(*q, p)) {
                    points.push(p);
                }
            }
            _ => {}
        });
        if closed && points.len() > 1 && same_point(points[0], *points.last().unwrap()) {
            points.pop();
        }
        result.push((points, closed));
    }
    result
}

/// Signed area via the shoelace formula (positive = clockwise on screen).
pub fn polygon_area(points: &[Point]) -> f64 {
    let n = points.len();
    if n < 3 {
        return 0.0;
    }
    (0..n)
        .map(|i| {
            let (a, b) = (points[i], points[(i + 1) % n]);
            a.x * b.y - b.x * a.y
        })
        .sum::<f64>()
        / 2.0
}

/// Even-odd point-in-polygon test.
pub fn polygon_contains(polygon: &[Point], point: Point) -> bool {
    let mut inside = false;
    let n = polygon.len();
    let mut j = n.wrapping_sub(1);
    for i in 0..n {
        let (a, b) = (polygon[i], polygon[j]);
        if (a.y > point.y) != (b.y > point.y)
            && point.x < (b.x - a.x) * (point.y - a.y) / (b.y - a.y) + a.x
        {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// A circular arc as cubics, for callers that need one (e.g. DXF).
pub fn arc_path(center: Point, radius: f64, start_angle: f64, sweep: f64) -> BezPath {
    let arc = Arc::new(center, (radius, radius), start_angle, sweep, 0.0);
    let mut path = BezPath::new();
    path.move_to(arc.center + Vec2::from_angle(start_angle) * radius);
    arc.to_cubic_beziers(0.1, |c1, c2, p| path.curve_to(c1, c2, p));
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalized_closes_returning_subpaths_and_converts_quads() {
        let path = BezPath::from_svg("M 0 0 L 10 0 Q 10 10 0 10 L 0 0").unwrap();
        let n = normalized(&path);
        assert!(matches!(n.elements().last(), Some(PathEl::ClosePath)));
        assert!(
            n.elements()
                .iter()
                .all(|e| !matches!(e, PathEl::QuadTo(..)))
        );
    }

    #[test]
    fn rect_bounds() {
        let r = Rect::new(1.0, 2.0, 11.0, 7.0);
        assert_eq!(bounds(&rect_path(r)), Some(r));
        let e = bounds(&ellipse_path(r)).unwrap();
        assert!((e.x0 - 1.0).abs() < 1e-9 && (e.y1 - 7.0).abs() < 1e-9);
    }
}
