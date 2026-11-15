"""Geometry for the Bézier pen tool, kept free of any UI so it can be
tested directly. The view only translates clicks and drags into nodes.

A node is an anchor point plus optional handles. A plain click gives a
corner node (no handles: straight segments meet at it); click-and-drag
gives a smooth node whose two handles mirror each other through the
anchor, so the curve passes through without a kink.
"""

from dataclasses import dataclass

from PySide6.QtCore import QPointF
from PySide6.QtGui import QPainterPath


@dataclass
class BezierNode:
    anchor: QPointF
    handle_in: QPointF | None = None
    handle_out: QPointF | None = None

    def make_smooth(self, handle_out: QPointF) -> None:
        """Set the outgoing handle (where the user dragged to) and mirror
        it through the anchor for the incoming one."""
        self.handle_out = QPointF(handle_out)
        self.handle_in = 2 * self.anchor - handle_out


def build_path(nodes: list[BezierNode], closed: bool = False) -> QPainterPath:
    path = QPainterPath()
    if not nodes:
        return path
    path.moveTo(nodes[0].anchor)
    for start, end in zip(nodes, nodes[1:]):
        _add_segment(path, start, end)
    # Two smooth nodes can already close into a round shape, so 2 is enough.
    if closed and len(nodes) > 1:
        _add_segment(path, nodes[-1], nodes[0])
        path.closeSubpath()
    return path


def preview_path(nodes: list[BezierNode], cursor: QPointF) -> QPainterPath:
    """The path so far plus the segment that would be added by clicking at
    cursor -- what the user sees following the mouse while drawing."""
    path = build_path(nodes)
    if nodes:
        _add_segment(path, nodes[-1], BezierNode(cursor))
    return path


def _add_segment(path: QPainterPath, start: BezierNode, end: BezierNode) -> None:
    if start.handle_out is None and end.handle_in is None:
        path.lineTo(end.anchor)
        return
    control_1 = start.handle_out if start.handle_out is not None else start.anchor
    control_2 = end.handle_in if end.handle_in is not None else end.anchor
    path.cubicTo(control_1, control_2, end.anchor)
