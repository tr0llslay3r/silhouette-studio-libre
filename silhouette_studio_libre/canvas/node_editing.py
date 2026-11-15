"""Editable node model of a path, for the node-edit tool. Pure geometry,
no UI: it converts a QPainterPath into subpaths of BezierNodes (see
bezier.py) and back, and implements the edits.

QPainterPath stores a cubic segment as three elements (control 1,
control 2, end point) and a closed subpath as one that ends back on its
start. Parsing turns that into anchors with in/out handles; a subpath
that returns to its start is folded into a closed loop so its first
node doesn't appear twice.
"""

import math
from dataclasses import dataclass

from PySide6.QtCore import QPointF, Qt
from PySide6.QtGui import QPainterPath

from silhouette_studio_libre.canvas.bezier import BezierNode, build_path

_SAME_POINT = 1e-6

NodeRef = tuple[int, int]  # (subpath index, node index)


@dataclass
class Subpath:
    nodes: list[BezierNode]
    closed: bool


class EditablePath:
    def __init__(self, subpaths: list[Subpath], fill_rule: Qt.FillRule):
        self.subpaths = subpaths
        self.fill_rule = fill_rule

    # -- conversion -------------------------------------------------------

    @classmethod
    def from_path(cls, path: QPainterPath) -> "EditablePath":
        subpaths: list[Subpath] = []
        i, count = 0, path.elementCount()
        while i < count:
            el = path.elementAt(i)
            if el.type == QPainterPath.ElementType.MoveToElement:
                subpaths.append(Subpath([BezierNode(QPointF(el.x, el.y))], closed=False))
                i += 1
            elif el.type == QPainterPath.ElementType.CurveToElement:
                control_2, end = path.elementAt(i + 1), path.elementAt(i + 2)
                nodes = subpaths[-1].nodes
                nodes[-1].handle_out = QPointF(el.x, el.y)
                nodes.append(BezierNode(QPointF(end.x, end.y), handle_in=QPointF(control_2.x, control_2.y)))
                i += 3
            else:
                subpaths[-1].nodes.append(BezierNode(QPointF(el.x, el.y)))
                i += 1

        for subpath in subpaths:
            nodes = subpath.nodes
            if len(nodes) > 2 and _same(nodes[0].anchor, nodes[-1].anchor):
                nodes[0].handle_in = nodes[-1].handle_in
                nodes.pop()
                subpath.closed = True
        return cls(subpaths, path.fillRule())

    def to_path(self) -> QPainterPath:
        path = QPainterPath()
        path.setFillRule(self.fill_rule)
        for subpath in self.subpaths:
            path.addPath(build_path(subpath.nodes, subpath.closed))
        return path

    # -- access -------------------------------------------------------------

    def node(self, ref: NodeRef) -> BezierNode:
        return self.subpaths[ref[0]].nodes[ref[1]]

    def refs(self) -> list[NodeRef]:
        return [(s, i) for s, subpath in enumerate(self.subpaths) for i in range(len(subpath.nodes))]

    def segments(self) -> list[tuple[int, int]]:
        """(subpath, index of the segment's start node) for every segment,
        including a closed subpath's segment back to its first node."""
        result = []
        for s, subpath in enumerate(self.subpaths):
            count = len(subpath.nodes) if subpath.closed else len(subpath.nodes) - 1
            result.extend((s, i) for i in range(count))
        return result

    def segment_point(self, segment: tuple[int, int], t: float) -> QPointF:
        start, end = self._segment_nodes(segment)
        if start.handle_out is None and end.handle_in is None:
            return start.anchor + (end.anchor - start.anchor) * t
        p0, p1, p2, p3 = _controls(start, end)
        u = 1 - t
        return p0 * (u * u * u) + p1 * (3 * u * u * t) + p2 * (3 * u * t * t) + p3 * (t * t * t)

    def is_smooth(self, ref: NodeRef) -> bool:
        node = self.node(ref)
        if node.handle_in is None or node.handle_out is None:
            return False
        out_dir, in_dir = node.handle_out - node.anchor, node.anchor - node.handle_in
        cross = out_dir.x() * in_dir.y() - out_dir.y() * in_dir.x()
        dot = QPointF.dotProduct(out_dir, in_dir)
        return dot > 0 and abs(cross) <= 1e-3 * _length(out_dir) * _length(in_dir)

    # -- edits --------------------------------------------------------------

    def move_anchor(self, ref: NodeRef, delta: QPointF) -> None:
        node = self.node(ref)
        node.anchor += delta
        if node.handle_in is not None:
            node.handle_in += delta
        if node.handle_out is not None:
            node.handle_out += delta

    def move_handle(self, ref: NodeRef, which: str, position: QPointF, keep_smooth: bool) -> None:
        """Move the "in" or "out" handle. keep_smooth turns the opposite
        handle to stay in line (keeping its own length), so a smooth node
        doesn't develop a kink."""
        node = self.node(ref)
        setattr(node, f"handle_{which}", QPointF(position))
        opposite = "in" if which == "out" else "out"
        other = getattr(node, f"handle_{opposite}")
        direction = position - node.anchor
        if keep_smooth and other is not None and _length(direction) > _SAME_POINT:
            other_length = _length(other - node.anchor)
            setattr(node, f"handle_{opposite}", node.anchor - direction * (other_length / _length(direction)))

    def insert_node(self, segment: tuple[int, int], t: float) -> NodeRef:
        """Split a segment at t without changing the shape (de Casteljau),
        returning the new node."""
        s, i = segment
        nodes = self.subpaths[s].nodes
        start, end = self._segment_nodes(segment)
        if start.handle_out is None and end.handle_in is None:
            new = BezierNode(start.anchor + (end.anchor - start.anchor) * t)
        else:
            p0, p1, p2, p3 = _controls(start, end)
            p01, p12, p23 = _lerp(p0, p1, t), _lerp(p1, p2, t), _lerp(p2, p3, t)
            p012, p123 = _lerp(p01, p12, t), _lerp(p12, p23, t)
            start.handle_out, end.handle_in = p01, p23
            new = BezierNode(_lerp(p012, p123, t), handle_in=p012, handle_out=p123)
        nodes.insert(i + 1, new)
        return (s, i + 1)

    def delete_node(self, ref: NodeRef) -> bool:
        """Remove a node; refused (False) if it would leave the subpath
        with fewer than two nodes."""
        nodes = self.subpaths[ref[0]].nodes
        if len(nodes) <= 2:
            return False
        nodes.pop(ref[1])
        return True

    def toggle_smooth(self, ref: NodeRef) -> None:
        """Corner -> smooth (handles along the line between its
        neighbours, a third of the way to each); anything with handles ->
        corner."""
        node = self.node(ref)
        if node.handle_in is not None or node.handle_out is not None:
            node.handle_in = node.handle_out = None
            return
        previous, following = self._neighbours(ref)
        direction = (following.anchor if following else node.anchor) - (previous.anchor if previous else node.anchor)
        if _length(direction) <= _SAME_POINT:
            return
        unit = direction / _length(direction)
        if previous is not None:
            node.handle_in = node.anchor - unit * (_length(node.anchor - previous.anchor) / 3)
        if following is not None:
            node.handle_out = node.anchor + unit * (_length(following.anchor - node.anchor) / 3)

    # -- helpers ------------------------------------------------------------

    def _segment_nodes(self, segment: tuple[int, int]) -> tuple[BezierNode, BezierNode]:
        nodes = self.subpaths[segment[0]].nodes
        return nodes[segment[1]], nodes[(segment[1] + 1) % len(nodes)]

    def _neighbours(self, ref: NodeRef):
        subpath = self.subpaths[ref[0]]
        nodes, i = subpath.nodes, ref[1]
        if subpath.closed:
            return nodes[i - 1], nodes[(i + 1) % len(nodes)]
        return (nodes[i - 1] if i > 0 else None), (nodes[i + 1] if i + 1 < len(nodes) else None)


def _controls(start: BezierNode, end: BezierNode):
    p1 = start.handle_out if start.handle_out is not None else start.anchor
    p2 = end.handle_in if end.handle_in is not None else end.anchor
    return start.anchor, p1, p2, end.anchor


def _lerp(a: QPointF, b: QPointF, t: float) -> QPointF:
    return a + (b - a) * t


def _length(vector: QPointF) -> float:
    return math.hypot(vector.x(), vector.y())


def _same(a: QPointF, b: QPointF) -> bool:
    return _length(a - b) <= _SAME_POINT
