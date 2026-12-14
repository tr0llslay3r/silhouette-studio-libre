//! Geometry for the Bézier pen tool. A node is an anchor plus optional
//! handles: a plain click gives a corner node (straight segments meet at
//! it); click-and-drag gives a smooth node whose handles mirror each other
//! through the anchor.

use kurbo::{BezPath, Point};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BezierNode {
    pub anchor: Point,
    pub handle_in: Option<Point>,
    pub handle_out: Option<Point>,
}

impl BezierNode {
    pub fn corner(anchor: Point) -> Self {
        BezierNode {
            anchor,
            handle_in: None,
            handle_out: None,
        }
    }

    /// Set the outgoing handle (where the user dragged to) and mirror it
    /// through the anchor for the incoming one.
    pub fn make_smooth(&mut self, handle_out: Point) {
        self.handle_out = Some(handle_out);
        self.handle_in = Some(self.anchor + (self.anchor - handle_out));
    }
}

pub fn build_path(nodes: &[BezierNode], closed: bool) -> BezPath {
    let mut path = BezPath::new();
    let Some(first) = nodes.first() else {
        return path;
    };
    path.move_to(first.anchor);
    for pair in nodes.windows(2) {
        add_segment(&mut path, &pair[0], &pair[1]);
    }
    // Two smooth nodes can already close into a round shape, so 2 is enough.
    if closed && nodes.len() > 1 {
        add_segment(&mut path, nodes.last().unwrap(), first);
        path.close_path();
    }
    path
}

/// The path so far plus the segment a click at `cursor` would add.
pub fn preview_path(nodes: &[BezierNode], cursor: Point) -> BezPath {
    let mut path = build_path(nodes, false);
    if let Some(last) = nodes.last() {
        add_segment(&mut path, last, &BezierNode::corner(cursor));
    }
    path
}

pub(crate) fn add_segment(path: &mut BezPath, start: &BezierNode, end: &BezierNode) {
    if start.handle_out.is_none() && end.handle_in.is_none() {
        path.line_to(end.anchor);
        return;
    }
    path.curve_to(
        start.handle_out.unwrap_or(start.anchor),
        end.handle_in.unwrap_or(end.anchor),
        end.anchor,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::PathEl;

    #[test]
    fn corner_nodes_make_straight_lines() {
        let nodes = [
            BezierNode::corner((0.0, 0.0).into()),
            BezierNode::corner((10.0, 0.0).into()),
        ];
        let path = build_path(&nodes, false);
        assert_eq!(path.elements()[1], PathEl::LineTo((10.0, 0.0).into()));
    }

    #[test]
    fn smooth_node_mirrors_its_handle() {
        let mut node = BezierNode::corner((10.0, 10.0).into());
        node.make_smooth((15.0, 12.0).into());
        assert_eq!(node.handle_in, Some((5.0, 8.0).into()));
    }

    #[test]
    fn two_smooth_nodes_close_into_a_curve() {
        let mut a = BezierNode::corner((0.0, 0.0).into());
        a.make_smooth((0.0, -10.0).into());
        let mut b = BezierNode::corner((10.0, 0.0).into());
        b.make_smooth((10.0, 10.0).into());
        let path = build_path(&[a, b], true);
        let curves = path
            .elements()
            .iter()
            .filter(|e| matches!(e, PathEl::CurveTo(..)))
            .count();
        assert_eq!(curves, 2);
        assert_eq!(path.elements().last(), Some(&PathEl::ClosePath));
    }

    #[test]
    fn preview_adds_a_segment_to_the_cursor() {
        let nodes = [BezierNode::corner((0.0, 0.0).into())];
        let path = preview_path(&nodes, (5.0, 5.0).into());
        assert_eq!(path.elements().len(), 2);
    }
}
