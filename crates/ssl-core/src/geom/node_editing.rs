//! Editable node model of a path, for the node-edit tool: subpaths of
//! [`BezierNode`]s, converted from and back to a `BezPath`, plus the edits.
//! A closed subpath whose last node lands back on its first is folded, so
//! the first node doesn't appear twice.

use kurbo::{BezPath, PathEl, Point, Vec2};

use super::FillRule;
use super::bezier::{BezierNode, add_segment};

const SAME_POINT: f64 = 1e-6;

/// (subpath index, node index)
pub type NodeRef = (usize, usize);
/// (subpath index, index of the segment's start node)
pub type SegmentRef = (usize, usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    In,
    Out,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Subpath {
    pub nodes: Vec<BezierNode>,
    pub closed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EditablePath {
    pub subpaths: Vec<Subpath>,
    pub fill_rule: FillRule,
}

impl EditablePath {
    pub fn from_path(path: &BezPath, fill_rule: FillRule) -> Self {
        let mut subpaths: Vec<Subpath> = Vec::new();
        let mut last = Point::ZERO;
        for el in path.elements() {
            match *el {
                PathEl::MoveTo(p) => {
                    subpaths.push(Subpath {
                        nodes: vec![BezierNode::corner(p)],
                        closed: false,
                    });
                }
                PathEl::LineTo(p) => current(&mut subpaths, last)
                    .nodes
                    .push(BezierNode::corner(p)),
                PathEl::QuadTo(c, p) => {
                    let nodes = &mut current(&mut subpaths, last).nodes;
                    nodes.last_mut().unwrap().handle_out = Some(last + (c - last) * (2.0 / 3.0));
                    nodes.push(BezierNode {
                        anchor: p,
                        handle_in: Some(p + (c - p) * (2.0 / 3.0)),
                        handle_out: None,
                    });
                }
                PathEl::CurveTo(c1, c2, p) => {
                    let nodes = &mut current(&mut subpaths, last).nodes;
                    nodes.last_mut().unwrap().handle_out = Some(c1);
                    nodes.push(BezierNode {
                        anchor: p,
                        handle_in: Some(c2),
                        handle_out: None,
                    });
                }
                PathEl::ClosePath => {
                    if let Some(sub) = subpaths.last_mut() {
                        sub.closed = sub.nodes.len() > 1;
                    }
                }
            }
            if let Some(p) = el.end_point() {
                last = p;
            }
        }
        for sub in &mut subpaths {
            let n = sub.nodes.len();
            if n > 2 && same(sub.nodes[0].anchor, sub.nodes[n - 1].anchor) {
                sub.nodes[0].handle_in = sub.nodes[n - 1].handle_in;
                sub.nodes.pop();
                sub.closed = true;
            }
        }
        EditablePath {
            subpaths,
            fill_rule,
        }
    }

    pub fn to_path(&self) -> BezPath {
        let mut path = BezPath::new();
        for sub in &self.subpaths {
            let Some(first) = sub.nodes.first() else {
                continue;
            };
            path.move_to(first.anchor);
            for pair in sub.nodes.windows(2) {
                add_segment(&mut path, &pair[0], &pair[1]);
            }
            if sub.closed && sub.nodes.len() > 1 {
                add_segment(&mut path, sub.nodes.last().unwrap(), first);
                path.close_path();
            }
        }
        path
    }

    // -- access ----------------------------------------------------------------

    pub fn node(&self, r: NodeRef) -> &BezierNode {
        &self.subpaths[r.0].nodes[r.1]
    }

    pub fn node_mut(&mut self, r: NodeRef) -> &mut BezierNode {
        &mut self.subpaths[r.0].nodes[r.1]
    }

    pub fn refs(&self) -> Vec<NodeRef> {
        self.subpaths
            .iter()
            .enumerate()
            .flat_map(|(s, sub)| (0..sub.nodes.len()).map(move |i| (s, i)))
            .collect()
    }

    /// Every segment, including a closed subpath's one back to its start.
    pub fn segments(&self) -> Vec<SegmentRef> {
        let mut result = Vec::new();
        for (s, sub) in self.subpaths.iter().enumerate() {
            let count = if sub.closed {
                sub.nodes.len()
            } else {
                sub.nodes.len().saturating_sub(1)
            };
            result.extend((0..count).map(|i| (s, i)));
        }
        result
    }

    pub fn segment_point(&self, segment: SegmentRef, t: f64) -> Point {
        let (start, end) = self.segment_nodes(segment);
        if start.handle_out.is_none() && end.handle_in.is_none() {
            return start.anchor.lerp(end.anchor, t);
        }
        let [p0, p1, p2, p3] = controls(start, end);
        let u = 1.0 - t;
        let v = p0.to_vec2() * (u * u * u)
            + p1.to_vec2() * (3.0 * u * u * t)
            + p2.to_vec2() * (3.0 * u * t * t)
            + p3.to_vec2() * (t * t * t);
        v.to_point()
    }

    pub fn is_smooth(&self, r: NodeRef) -> bool {
        let node = self.node(r);
        let (Some(handle_in), Some(handle_out)) = (node.handle_in, node.handle_out) else {
            return false;
        };
        let out_dir = handle_out - node.anchor;
        let in_dir = node.anchor - handle_in;
        out_dir.dot(in_dir) > 0.0
            && out_dir.cross(in_dir).abs() <= 1e-3 * out_dir.hypot() * in_dir.hypot()
    }

    // -- edits -------------------------------------------------------------------

    pub fn move_anchor(&mut self, r: NodeRef, delta: Vec2) {
        let node = self.node_mut(r);
        node.anchor += delta;
        if let Some(h) = &mut node.handle_in {
            *h += delta;
        }
        if let Some(h) = &mut node.handle_out {
            *h += delta;
        }
    }

    /// Move one handle. `keep_smooth` turns the opposite handle to stay in
    /// line (keeping its own length), so a smooth node doesn't get a kink.
    pub fn move_handle(&mut self, r: NodeRef, which: Handle, position: Point, keep_smooth: bool) {
        let node = self.node_mut(r);
        let anchor = node.anchor;
        let (this, other) = match which {
            Handle::In => (&mut node.handle_in, &mut node.handle_out),
            Handle::Out => (&mut node.handle_out, &mut node.handle_in),
        };
        *this = Some(position);
        let direction = position - anchor;
        if keep_smooth
            && direction.hypot() > SAME_POINT
            && let Some(o) = other
        {
            let other_length = (*o - anchor).hypot();
            *o = anchor - direction * (other_length / direction.hypot());
        }
    }

    /// Split a segment at `t` without changing the shape (de Casteljau);
    /// returns the new node.
    pub fn insert_node(&mut self, segment: SegmentRef, t: f64) -> NodeRef {
        let (s, i) = segment;
        let n = self.subpaths[s].nodes.len();
        let (start, end) = (
            self.subpaths[s].nodes[i],
            self.subpaths[s].nodes[(i + 1) % n],
        );
        let new = if start.handle_out.is_none() && end.handle_in.is_none() {
            BezierNode::corner(start.anchor.lerp(end.anchor, t))
        } else {
            let [p0, p1, p2, p3] = controls(&start, &end);
            let (p01, p12, p23) = (p0.lerp(p1, t), p1.lerp(p2, t), p2.lerp(p3, t));
            let (p012, p123) = (p01.lerp(p12, t), p12.lerp(p23, t));
            self.subpaths[s].nodes[i].handle_out = Some(p01);
            self.subpaths[s].nodes[(i + 1) % n].handle_in = Some(p23);
            BezierNode {
                anchor: p012.lerp(p123, t),
                handle_in: Some(p012),
                handle_out: Some(p123),
            }
        };
        self.subpaths[s].nodes.insert(i + 1, new);
        (s, i + 1)
    }

    /// Remove a node; refused (false) if the subpath would keep fewer than two.
    pub fn delete_node(&mut self, r: NodeRef) -> bool {
        let nodes = &mut self.subpaths[r.0].nodes;
        if nodes.len() <= 2 {
            return false;
        }
        nodes.remove(r.1);
        true
    }

    /// Corner -> smooth (handles along the line between its neighbours, a
    /// third of the way to each); anything with handles -> corner.
    pub fn toggle_smooth(&mut self, r: NodeRef) {
        let (previous, following) = self.neighbours(r);
        let node = self.node_mut(r);
        if node.handle_in.is_some() || node.handle_out.is_some() {
            node.handle_in = None;
            node.handle_out = None;
            return;
        }
        let anchor = node.anchor;
        let direction = following.unwrap_or(anchor) - previous.unwrap_or(anchor);
        if direction.hypot() <= SAME_POINT {
            return;
        }
        let unit = direction / direction.hypot();
        if let Some(p) = previous {
            node.handle_in = Some(anchor - unit * ((anchor - p).hypot() / 3.0));
        }
        if let Some(f) = following {
            node.handle_out = Some(anchor + unit * ((f - anchor).hypot() / 3.0));
        }
    }

    // -- helpers -----------------------------------------------------------------

    fn segment_nodes(&self, segment: SegmentRef) -> (&BezierNode, &BezierNode) {
        let nodes = &self.subpaths[segment.0].nodes;
        (&nodes[segment.1], &nodes[(segment.1 + 1) % nodes.len()])
    }

    /// Anchors of the nodes before and after `r` (wrapping when closed).
    fn neighbours(&self, r: NodeRef) -> (Option<Point>, Option<Point>) {
        let sub = &self.subpaths[r.0];
        let (nodes, i, n) = (&sub.nodes, r.1, sub.nodes.len());
        if sub.closed {
            return (
                Some(nodes[(i + n - 1) % n].anchor),
                Some(nodes[(i + 1) % n].anchor),
            );
        }
        (
            (i > 0).then(|| nodes[i - 1].anchor),
            (i + 1 < n).then(|| nodes[i + 1].anchor),
        )
    }
}

fn current(subpaths: &mut Vec<Subpath>, last: Point) -> &mut Subpath {
    if subpaths.is_empty() {
        subpaths.push(Subpath {
            nodes: vec![BezierNode::corner(last)],
            closed: false,
        });
    }
    subpaths.last_mut().unwrap()
}

fn controls(start: &BezierNode, end: &BezierNode) -> [Point; 4] {
    [
        start.anchor,
        start.handle_out.unwrap_or(start.anchor),
        end.handle_in.unwrap_or(end.anchor),
        end.anchor,
    ]
}

fn same(a: Point, b: Point) -> bool {
    (a - b).hypot() <= SAME_POINT
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::path::{bounds, ellipse_path, rect_path};
    use kurbo::{ParamCurve, Rect, Shape};

    fn rect() -> BezPath {
        rect_path(Rect::new(0.0, 0.0, 40.0, 20.0))
    }

    fn ellipse() -> BezPath {
        ellipse_path(Rect::new(0.0, 0.0, 40.0, 20.0))
    }

    fn polyline() -> BezPath {
        let mut p = BezPath::new();
        p.move_to((0.0, 0.0));
        p.line_to((10.0, 0.0));
        p.line_to((10.0, 10.0));
        p
    }

    fn model(path: BezPath) -> EditablePath {
        EditablePath::from_path(&path, FillRule::EvenOdd)
    }

    fn same_outline(a: &BezPath, b: &BezPath) -> bool {
        let sa: Vec<_> = a.segments().collect();
        let sb: Vec<_> = b.segments().collect();
        sa.len() == sb.len()
            && sa.iter().zip(&sb).all(|(x, y)| {
                (0..=10).all(|k| (x.eval(k as f64 / 10.0) - y.eval(k as f64 / 10.0)).hypot() < 1e-9)
            })
    }

    #[test]
    fn rect_becomes_four_corner_nodes_closed() {
        let m = model(rect());
        assert_eq!(m.subpaths.len(), 1);
        assert!(m.subpaths[0].closed);
        assert_eq!(m.subpaths[0].nodes.len(), 4);
        assert!(
            m.subpaths[0]
                .nodes
                .iter()
                .all(|n| n.handle_in.is_none() && n.handle_out.is_none())
        );
    }

    #[test]
    fn ellipse_becomes_four_smooth_nodes_closed() {
        let m = model(ellipse());
        assert!(m.subpaths[0].closed && m.subpaths[0].nodes.len() == 4);
        assert!((0..4).all(|i| m.is_smooth((0, i))));
    }

    #[test]
    fn open_polyline_stays_open() {
        let m = model(polyline());
        assert!(!m.subpaths[0].closed && m.subpaths[0].nodes.len() == 3);
    }

    #[test]
    fn round_trip_keeps_geometry() {
        for path in [rect(), ellipse(), polyline()] {
            let rebuilt = model(path.clone()).to_path();
            assert_eq!(bounds(&rebuilt), bounds(&path));
            assert!(same_outline(&path, &rebuilt), "{path:?} vs {rebuilt:?}");
        }
    }

    #[test]
    fn round_trip_keeps_holes() {
        let mut ring = rect_path(Rect::new(0.0, 0.0, 40.0, 40.0));
        ring.extend(rect_path(Rect::new(10.0, 10.0, 30.0, 30.0)));
        let m = model(ring);
        assert_eq!(m.subpaths.len(), 2);
        assert_eq!(m.fill_rule, FillRule::EvenOdd);
        assert_eq!(m.to_path().winding(Point::new(20.0, 20.0)).abs() % 2, 0);
    }

    #[test]
    fn insert_node_on_curve_keeps_shape() {
        let original = model(ellipse());
        let mut m = model(ellipse());
        let r = m.insert_node((0, 1), 0.3);
        assert_eq!(m.subpaths[0].nodes.len(), 5);
        assert_eq!(r, (0, 2));
        for k in 0..=10 {
            let s = k as f64 / 10.0;
            assert!(
                (original.segment_point((0, 1), 0.3 * s) - m.segment_point((0, 1), s)).hypot()
                    < 1e-9
            );
            assert!(
                (original.segment_point((0, 1), 0.3 + 0.7 * s) - m.segment_point((0, 2), s))
                    .hypot()
                    < 1e-9
            );
        }
    }

    #[test]
    fn insert_node_on_line_lands_on_the_line() {
        let mut m = model(rect());
        let r = m.insert_node((0, 0), 0.25);
        assert_eq!(m.node(r).anchor, Point::new(10.0, 0.0));
        assert!(m.node(r).handle_in.is_none());
    }

    #[test]
    fn closing_segment_can_be_split_too() {
        let mut m = model(rect());
        let last = *m.segments().last().unwrap();
        assert_eq!(last, (0, 3));
        let r = m.insert_node(last, 0.5);
        assert_eq!(m.node(r).anchor, Point::new(0.0, 10.0));
    }

    #[test]
    fn move_anchor_moves_its_handles_along() {
        let mut m = model(ellipse());
        let offset = m.node((0, 0)).handle_out.unwrap() - m.node((0, 0)).anchor;
        m.move_anchor((0, 0), Vec2::new(5.0, 3.0));
        let node = m.node((0, 0));
        assert!((node.handle_out.unwrap() - node.anchor - offset).hypot() < 1e-12);
    }

    #[test]
    fn move_handle_keeps_smooth_node_smooth() {
        let mut m = model(ellipse());
        let node = *m.node((0, 0));
        let in_length = (node.handle_in.unwrap() - node.anchor).hypot();
        m.move_handle((0, 0), Handle::Out, node.anchor + Vec2::new(3.0, 4.0), true);
        assert!(m.is_smooth((0, 0)));
        let node = m.node((0, 0));
        assert!(((node.handle_in.unwrap() - node.anchor).hypot() - in_length).abs() < 1e-9);
    }

    #[test]
    fn move_handle_without_keep_smooth_makes_a_cusp() {
        let mut m = model(ellipse());
        let anchor = m.node((0, 0)).anchor;
        m.move_handle((0, 0), Handle::Out, anchor + Vec2::new(3.0, 4.0), false);
        assert!(!m.is_smooth((0, 0)));
    }

    #[test]
    fn delete_node_refuses_to_go_below_two() {
        let mut m = model(polyline());
        assert!(m.delete_node((0, 1)));
        assert!(!m.delete_node((0, 0)));
        assert_eq!(m.subpaths[0].nodes.len(), 2);
    }

    #[test]
    fn toggle_smooth_round_trip() {
        let mut m = model(rect());
        m.toggle_smooth((0, 1));
        assert!(m.is_smooth((0, 1)));
        m.toggle_smooth((0, 1));
        let node = m.node((0, 1));
        assert!(node.handle_in.is_none() && node.handle_out.is_none());
    }

    #[test]
    fn toggle_smooth_at_open_end_only_gets_one_handle() {
        let mut m = model(polyline());
        m.toggle_smooth((0, 0));
        let node = m.node((0, 0));
        assert!(node.handle_in.is_none() && node.handle_out.is_some());
    }

    #[test]
    fn closing_line_without_returning_point_stays_closed() {
        // rect_path closes with an implicit line (no explicit return point).
        let m = model(rect());
        let rebuilt = m.to_path();
        assert!((rebuilt.area().abs() - 800.0).abs() < 1e-9);
    }
}
