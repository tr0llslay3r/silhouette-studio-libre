//! Which lines get cut, in what order, in which direction, and roughly how
//! long it takes. Free of any UI and of the USB layer, so the cut preview
//! shows exactly the job that will be sent to the cutter.
//!
//! Order:
//! - by line type: draw, then score, then cut -- the material has to stay
//!   in one piece while it's drawn on and scored;
//! - within a line type, inner contours before the contours around them
//!   (the hole of an "O" before its outline): once an outline is cut, what
//!   is inside can shift on the mat;
//! - otherwise nearest next, so the knife travels as little as possible.
//!   Closed contours start at their point nearest the knife; open paths are
//!   cut from whichever end is nearer.

use kurbo::{BezPath, PathEl, Point, Rect};

use crate::geom::path::polygon_contains;
use crate::line_type::LineType;
use crate::shape::Shape;

/// Line types in the order they are processed; NoCut never is.
pub const LINE_TYPE_ORDER: [LineType; 3] = [LineType::Draw, LineType::Score, LineType::Cut];
/// How closely curves are followed by the cutter's straight moves (mm).
pub const FLATTEN_TOLERANCE_MM: f64 = 0.05;
/// Lifting and lowering the tool between strokes (seconds), for the
/// estimate. A rough figure; the real one depends on the machine.
pub const TOOL_CHANGE_SECONDS: f64 = 0.25;

/// One continuous tool-down movement. Closed strokes end on their start.
#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    pub points: Vec<Point>,
    pub line_type: LineType,
    pub closed: bool,
    /// 1-based position in the job.
    pub order: usize,
}

impl Stroke {
    pub fn start(&self) -> Point {
        self.points[0]
    }

    pub fn end(&self) -> Point {
        *self.points.last().unwrap()
    }

    pub fn length(&self) -> f64 {
        polyline_length(&self.points)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CutPlan {
    pub strokes: Vec<Stroke>,
    /// Where the tool starts and returns to.
    pub origin: Point,
    /// Strokes that leave the mat/roll.
    pub outside_media: usize,
}

impl CutPlan {
    pub fn cut_length(&self) -> f64 {
        self.strokes.iter().map(Stroke::length).sum()
    }

    pub fn length_by_type(&self) -> Vec<(LineType, f64)> {
        LINE_TYPE_ORDER
            .iter()
            .filter_map(|t| {
                let strokes: Vec<_> = self.strokes.iter().filter(|s| s.line_type == *t).collect();
                (!strokes.is_empty()).then(|| (*t, strokes.iter().map(|s| s.length()).sum()))
            })
            .collect()
    }

    /// Tool-up moves: origin to the first stroke, between strokes, and back.
    pub fn travel_moves(&self) -> Vec<(Point, Point)> {
        let mut moves = Vec::new();
        let mut position = self.origin;
        for stroke in &self.strokes {
            moves.push((position, stroke.start()));
            position = stroke.end();
        }
        if !self.strokes.is_empty() {
            moves.push((position, self.origin));
        }
        moves
    }

    pub fn travel_length(&self) -> f64 {
        self.travel_moves()
            .iter()
            .map(|(a, b)| (*b - *a).hypot())
            .sum()
    }

    /// Rough duration: every stroke `passes` times at the given speed (the
    /// material preset's speed is about cm/s), travel once, plus lifting
    /// the tool between strokes.
    pub fn estimated_seconds(&self, speed_cm_per_s: f64, passes: u32) -> f64 {
        let speed_mm = speed_cm_per_s.max(0.1) * 10.0;
        let passes = passes.max(1) as f64;
        let drawing = self.cut_length() * passes / speed_mm;
        let travel = self.travel_length() / speed_mm;
        drawing + travel + self.strokes.len() as f64 * passes * TOOL_CHANGE_SECONDS
    }
}

fn polyline_length(points: &[Point]) -> f64 {
    points.windows(2).map(|w| (w[1] - w[0]).hypot()).sum()
}

fn bounds(points: &[Point]) -> Rect {
    points
        .iter()
        .skip(1)
        .fold(Rect::from_points(points[0], points[0]), |r, p| {
            r.union_pt(*p)
        })
}

/// Append points approximating the cubic (excluding p0), subdividing until
/// it is flat within tolerance.
fn flatten_cubic(p: [Point; 4], tolerance: f64, out: &mut Vec<Point>, depth: u32) {
    let [p0, p1, p2, p3] = p;
    let d = p3 - p0;
    let chord = d.hypot();
    let flat = if chord > 1e-12 {
        ((p1 - p3).cross(d).abs() + (p2 - p3).cross(d).abs()) / chord
    } else {
        (p1 - p0).hypot() + (p2 - p0).hypot()
    };
    if flat <= tolerance * 4.0 / 3.0 || depth >= 16 {
        out.push(p3);
        return;
    }
    let (p01, p12, p23) = (p0.midpoint(p1), p1.midpoint(p2), p2.midpoint(p3));
    let (p012, p123) = (p01.midpoint(p12), p12.midpoint(p23));
    let centre = p012.midpoint(p123);
    flatten_cubic([p0, p01, p012, centre], tolerance, out, depth + 1);
    flatten_cubic([centre, p123, p23, p3], tolerance, out, depth + 1);
}

/// The path's subpaths as polylines (with whether each is closed), curves
/// followed within `tolerance`. A closed polyline ends on its start point.
pub fn flatten_path(path: &BezPath, tolerance: f64) -> Vec<(Vec<Point>, bool)> {
    let mut result = Vec::new();
    let mut current: Vec<Point> = Vec::new();
    let finish = |current: &mut Vec<Point>, result: &mut Vec<(Vec<Point>, bool)>| {
        if current.len() >= 2 {
            let closed = (current[0] - *current.last().unwrap()).hypot() < 1e-6;
            if closed {
                *current.last_mut().unwrap() = current[0];
            }
            let closed = closed && current.len() > 2;
            result.push((std::mem::take(current), closed));
        }
        current.clear();
    };
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => {
                finish(&mut current, &mut result);
                current.push(p);
            }
            PathEl::LineTo(p) => {
                if current.last() != Some(&p) {
                    current.push(p);
                }
            }
            PathEl::QuadTo(c, p) => {
                let last = *current.last().unwrap_or(&p);
                let cubic = [
                    last,
                    last + (c - last) * (2.0 / 3.0),
                    p + (c - p) * (2.0 / 3.0),
                    p,
                ];
                flatten_cubic(cubic, tolerance, &mut current, 0);
            }
            PathEl::CurveTo(c1, c2, p) => {
                let last = *current.last().unwrap_or(&p);
                flatten_cubic([last, c1, c2, p], tolerance, &mut current, 0);
            }
            PathEl::ClosePath => {
                if let (Some(first), Some(last)) =
                    (current.first().copied(), current.last().copied())
                    && first != last
                {
                    current.push(first);
                }
            }
        }
    }
    finish(&mut current, &mut result);
    result
}

struct Contour {
    points: Vec<Point>,
    closed: bool,
    line_type: LineType,
    bounds: Rect,
    /// Contours inside this one not yet cut.
    children: usize,
    parents: Vec<usize>,
}

impl Contour {
    fn new(points: Vec<Point>, closed: bool, line_type: LineType) -> Self {
        let bounds = bounds(&points);
        Contour {
            points,
            closed,
            line_type,
            bounds,
            children: 0,
            parents: Vec::new(),
        }
    }

    /// Lower bound for the distance from `point` to any of its points.
    fn bounds_distance(&self, point: Point) -> f64 {
        let dx = (self.bounds.x0 - point.x)
            .max(0.0)
            .max(point.x - self.bounds.x1);
        let dy = (self.bounds.y0 - point.y)
            .max(0.0)
            .max(point.y - self.bounds.y1);
        dx.hypot(dy)
    }

    /// (distance, start index, reversed) of the cheapest way in from `point`.
    fn best_entry(&self, point: Point) -> (f64, usize, bool) {
        if self.closed {
            let ring = &self.points[..self.points.len() - 1];
            let (index, distance) = ring
                .iter()
                .enumerate()
                .map(|(k, p)| (k, (*p - point).hypot()))
                .fold(
                    (0, f64::INFINITY),
                    |best, c| if c.1 < best.1 { c } else { best },
                );
            return (distance, index, false);
        }
        let to_start = (self.points[0] - point).hypot();
        let to_end = (*self.points.last().unwrap() - point).hypot();
        if to_end < to_start {
            (to_end, 0, true)
        } else {
            (to_start, 0, false)
        }
    }

    fn as_stroke(&self, start_index: usize, reverse: bool) -> Stroke {
        let points = if self.closed {
            let ring = &self.points[..self.points.len() - 1];
            let mut points: Vec<Point> = ring[start_index..]
                .iter()
                .chain(&ring[..start_index])
                .copied()
                .collect();
            points.push(points[0]);
            points
        } else if reverse {
            self.points.iter().rev().copied().collect()
        } else {
            self.points.clone()
        };
        Stroke {
            points,
            line_type: self.line_type,
            closed: self.closed,
            order: 0,
        }
    }
}

/// parents/children: which contours lie inside which closed ones.
fn link_containment(contours: &mut [Contour]) {
    for inner in 0..contours.len() {
        for outer in 0..contours.len() {
            if outer == inner || !contours[outer].closed {
                continue;
            }
            let (i, o) = (contours[inner].bounds, contours[outer].bounds);
            if !(o.x0 <= i.x0 && o.y0 <= i.y0 && i.x1 <= o.x1 && i.y1 <= o.y1) {
                continue;
            }
            // Same bounds both ways (two copies on top of each other):
            // neither is inside, or each would wait for the other.
            if o == i {
                continue;
            }
            if polygon_contains(&contours[outer].points, contours[inner].points[0]) {
                contours[inner].parents.push(outer);
                contours[outer].children += 1;
            }
        }
    }
}

fn order(mut contours: Vec<Contour>, mut position: Point) -> (Vec<Stroke>, Point) {
    link_containment(&mut contours);
    let mut remaining: Vec<usize> = (0..contours.len()).collect();
    let mut strokes = Vec::new();
    while !remaining.is_empty() {
        let mut available: Vec<usize> = remaining
            .iter()
            .copied()
            .filter(|&c| contours[c].children == 0)
            .collect();
        if available.is_empty() {
            // Can't happen with a proper nesting; never hang.
            available = remaining.clone();
        }
        available.sort_by(|&a, &b| {
            contours[a]
                .bounds_distance(position)
                .total_cmp(&contours[b].bounds_distance(position))
        });
        let mut best: Option<(f64, usize, usize, bool)> = None;
        for c in available {
            if best.is_some_and(|b| contours[c].bounds_distance(position) >= b.0) {
                break;
            }
            let (distance, start, reverse) = contours[c].best_entry(position);
            if best.is_none_or(|b| distance < b.0) {
                best = Some((distance, c, start, reverse));
            }
        }
        let (_, c, start, reverse) = best.unwrap();
        let stroke = contours[c].as_stroke(start, reverse);
        position = stroke.end();
        strokes.push(stroke);
        remaining.retain(|&r| r != c);
        for parent in contours[c].parents.clone() {
            contours[parent].children -= 1;
        }
    }
    (strokes, position)
}

/// The cut job for the given shapes (any order).
pub fn plan_cut<'a>(
    shapes: impl IntoIterator<Item = &'a Shape>,
    media_rect: Option<Rect>,
    origin: Point,
) -> CutPlan {
    let mut by_type: Vec<Vec<Contour>> = LINE_TYPE_ORDER.iter().map(|_| Vec::new()).collect();
    for shape in shapes {
        // No-cut lines are for show only.
        let Some(slot) = LINE_TYPE_ORDER.iter().position(|t| *t == shape.line_type) else {
            continue;
        };
        for (points, closed) in flatten_path(&shape.scene_path(), FLATTEN_TOLERANCE_MM) {
            by_type[slot].push(Contour::new(points, closed, shape.line_type));
        }
    }
    let mut strokes = Vec::new();
    let mut position = origin;
    for contours in by_type {
        let (ordered, end) = order(contours, position);
        strokes.extend(ordered);
        position = end;
    }
    for (number, stroke) in strokes.iter_mut().enumerate() {
        stroke.order = number + 1;
    }
    let outside_media = match media_rect {
        Some(rect) => {
            let allowed = rect.inflate(1e-6, 1e-6);
            strokes
                .iter()
                .filter(|s| {
                    s.points
                        .iter()
                        .any(|p| !allowed.contains(*p) && !on_edge(allowed, *p))
                })
                .count()
        }
        None => 0,
    };
    CutPlan {
        strokes,
        origin,
        outside_media,
    }
}

/// kurbo's Rect::contains excludes the right/bottom edges.
fn on_edge(rect: Rect, p: Point) -> bool {
    p.x >= rect.x0 && p.x <= rect.x1 && p.y >= rect.y0 && p.y <= rect.y1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Document;
    use crate::geom::path::ellipse_path;
    use kurbo::Vec2;

    fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect::from_origin_size((x, y), (w, h))
    }

    fn plan(doc: &Document) -> CutPlan {
        plan_cut(&doc.shapes, None, Point::ZERO)
    }

    fn centre(stroke: &Stroke) -> Point {
        bounds(&stroke.points).center()
    }

    #[test]
    fn flatten_follows_curves_closely() {
        let path = ellipse_path(Rect::new(-50.0, -50.0, 50.0, 50.0));
        let polylines = flatten_path(&path, 0.05);
        assert_eq!(polylines.len(), 1);
        let (points, closed) = &polylines[0];
        assert!(closed);
        assert!(
            points
                .iter()
                .all(|p| (p.to_vec2().hypot() - 50.0).abs() < 0.06)
        );
        assert!(
            points
                .windows(2)
                .all(|w| 50.0 - w[0].midpoint(w[1]).to_vec2().hypot() < 0.06)
        );
    }

    #[test]
    fn no_cut_lines_are_left_out() {
        let mut doc = Document::new();
        doc.add(Shape::rect(r(10.0, 10.0, 20.0, 20.0), LineType::NoCut));
        doc.add(Shape::rect(r(50.0, 10.0, 20.0, 20.0), LineType::Cut));
        assert_eq!(plan(&doc).strokes.len(), 1);
    }

    #[test]
    fn draw_then_score_then_cut() {
        let mut doc = Document::new();
        doc.add(Shape::rect(r(10.0, 10.0, 20.0, 20.0), LineType::Cut));
        doc.add(Shape::rect(r(50.0, 10.0, 20.0, 20.0), LineType::Score));
        doc.add(Shape::rect(r(90.0, 10.0, 20.0, 20.0), LineType::Draw));
        let p = plan(&doc);
        assert_eq!(
            p.strokes.iter().map(|s| s.line_type).collect::<Vec<_>>(),
            LINE_TYPE_ORDER
        );
        assert_eq!(
            p.strokes.iter().map(|s| s.order).collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
    }

    #[test]
    fn inner_contours_are_cut_before_the_outline_around_them() {
        let mut doc = Document::new();
        doc.add(Shape::rect(r(0.0, 0.0, 100.0, 100.0), LineType::Cut));
        doc.add(Shape::rect(r(20.0, 20.0, 60.0, 60.0), LineType::Cut));
        doc.add(Shape::rect(r(40.0, 40.0, 20.0, 20.0), LineType::Cut));
        doc.add(Shape::rect(r(150.0, 0.0, 20.0, 20.0), LineType::Cut));
        let p = plan(&doc);
        let order_of = |length: f64| {
            p.strokes
                .iter()
                .find(|s| (s.length() - length).abs() < 1e-6 && (centre(s).x - 50.0).abs() < 1e-6)
                .unwrap()
                .order
        };
        assert!(order_of(80.0) < order_of(240.0) && order_of(240.0) < order_of(400.0));
    }

    #[test]
    fn the_hole_of_a_letter_comes_before_its_outline() {
        let mut ring = ellipse_path(Rect::new(20.0, 20.0, 80.0, 80.0));
        ring.extend(ellipse_path(Rect::new(35.0, 35.0, 65.0, 65.0)).iter());
        let mut doc = Document::new();
        doc.add(Shape::path(ring, LineType::Cut));
        let p = plan(&doc);
        assert_eq!(p.strokes.len(), 2);
        assert!(p.strokes[0].length() < p.strokes[1].length());
    }

    #[test]
    fn nearest_next_keeps_travel_short() {
        let mut doc = Document::new();
        for x in [200.0, 20.0, 120.0, 60.0, 160.0] {
            doc.add(Shape::rect(r(x, 10.0, 10.0, 10.0), LineType::Cut));
        }
        let xs: Vec<f64> = plan(&doc).strokes.iter().map(|s| centre(s).x).collect();
        let mut sorted = xs.clone();
        sorted.sort_by(f64::total_cmp);
        assert_eq!(xs, sorted);
    }

    #[test]
    fn closed_contours_start_nearest_the_knife_and_end_there() {
        let mut doc = Document::new();
        doc.add(Shape::rect(r(50.0, 50.0, 30.0, 30.0), LineType::Cut));
        let p = plan(&doc);
        let stroke = &p.strokes[0];
        assert_eq!(stroke.start(), Point::new(50.0, 50.0));
        assert_eq!(stroke.end(), stroke.start());
        assert!((stroke.length() - 120.0).abs() < 1e-9);
    }

    #[test]
    fn open_paths_are_cut_from_the_nearer_end() {
        let mut line = BezPath::new();
        line.move_to((100.0, 10.0));
        line.line_to((10.0, 10.0));
        let mut doc = Document::new();
        doc.add(Shape::path(line, LineType::Cut));
        let p = plan(&doc);
        let stroke = &p.strokes[0];
        assert_eq!(
            (stroke.start(), stroke.end()),
            (Point::new(10.0, 10.0), Point::new(100.0, 10.0))
        );
        assert!(!stroke.closed);
    }

    #[test]
    fn travel_goes_out_and_back_home_and_time_estimate() {
        let mut doc = Document::new();
        doc.add(Shape::rect(r(30.0, 40.0, 10.0, 10.0), LineType::Cut));
        let p = plan(&doc);
        assert_eq!(
            p.travel_moves(),
            vec![
                (Point::ZERO, Point::new(30.0, 40.0)),
                (Point::new(30.0, 40.0), Point::ZERO)
            ]
        );
        assert!((p.travel_length() - 100.0).abs() < 1e-9);
        assert!((p.estimated_seconds(10.0, 1) - (0.4 + 1.0 + TOOL_CHANGE_SECONDS)).abs() < 1e-9);
        assert!(
            (p.estimated_seconds(10.0, 2) - (0.8 + 1.0 + 2.0 * TOOL_CHANGE_SECONDS)).abs() < 1e-9
        );
    }

    #[test]
    fn strokes_outside_the_media_are_counted() {
        let mut doc = Document::new();
        doc.add(Shape::rect(r(10.0, 10.0, 20.0, 20.0), LineType::Cut));
        doc.add(Shape::rect(r(290.0, 10.0, 40.0, 20.0), LineType::Cut));
        doc.add(Shape::rect(r(0.0, 0.0, 304.8, 304.8), LineType::Cut)); // exactly the mat
        let p = plan_cut(
            &doc.shapes,
            Some(Rect::new(0.0, 0.0, 304.8, 304.8)),
            Point::ZERO,
        );
        assert_eq!(p.outside_media, 1);
    }

    #[test]
    fn identical_copies_dont_block_each_other() {
        let mut doc = Document::new();
        doc.add(Shape::rect(r(10.0, 10.0, 20.0, 20.0), LineType::Cut));
        doc.add(Shape::rect(r(10.0, 10.0, 20.0, 20.0), LineType::Cut));
        assert_eq!(plan(&doc).strokes.len(), 2);
    }

    #[test]
    fn moved_shapes_are_cut_where_they_are() {
        let mut doc = Document::new();
        let mut shape = Shape::rect(r(0.0, 0.0, 10.0, 10.0), LineType::Cut);
        shape.pos = Vec2::new(100.0, 50.0);
        doc.add(shape);
        assert_eq!(plan(&doc).strokes[0].start(), Point::new(100.0, 50.0));
    }
}
