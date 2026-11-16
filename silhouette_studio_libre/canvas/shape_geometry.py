"""Outlines for the polygon and star tools, kept free of any UI so they
can be tested directly.

Both are built as unit shapes (pointing up) and then stretched to fill
the dragged box exactly, so what you drag is what you get -- a pentagon
inscribed in a circle doesn't reach the circle's bottom, which would
otherwise leave it short of the box.
"""

from __future__ import annotations

import math

from PySide6.QtCore import QPointF, QRectF
from PySide6.QtGui import QPainterPath, QTransform

MIN_SIDES, MAX_SIDES = 3, 64
MIN_POINTS, MAX_POINTS = 3, 64
DEFAULT_SIDES = 6
DEFAULT_POINTS = 5
# Inner radius as a fraction of the outer one; this gives the classic
# five-pointed star with straight "shoulders".
DEFAULT_INNER_RATIO = 0.382


def _fit_to_rect(points: list[QPointF], rect: QRectF) -> QPainterPath:
    path = QPainterPath()
    path.moveTo(points[0])
    for point in points[1:]:
        path.lineTo(point)
    path.closeSubpath()
    bounds = path.boundingRect()
    if bounds.width() <= 0 or bounds.height() <= 0 or rect.width() <= 0 or rect.height() <= 0:
        return QPainterPath()
    transform = QTransform()
    transform.translate(rect.left(), rect.top())
    transform.scale(rect.width() / bounds.width(), rect.height() / bounds.height())
    transform.translate(-bounds.left(), -bounds.top())
    return transform.map(path)


def _ring(count: int, radius: float, offset: float = 0.0) -> list[QPointF]:
    # Starting straight up (-90 degrees in y-down scene coordinates).
    return [
        QPointF(
            radius * math.cos(-math.pi / 2 + offset + 2 * math.pi * i / count),
            radius * math.sin(-math.pi / 2 + offset + 2 * math.pi * i / count),
        )
        for i in range(count)
    ]


def polygon_path(rect: QRectF, sides: int) -> QPainterPath:
    """A regular polygon with a corner at the top, stretched to fill rect."""
    sides = max(MIN_SIDES, min(MAX_SIDES, int(sides)))
    return _fit_to_rect(_ring(sides, 1.0), rect)


def star_path(rect: QRectF, points: int, inner_ratio: float = DEFAULT_INNER_RATIO) -> QPainterPath:
    """A star with a point at the top, stretched to fill rect. inner_ratio
    is the inner radius as a fraction of the outer one (0 < r < 1)."""
    points = max(MIN_POINTS, min(MAX_POINTS, int(points)))
    inner_ratio = max(0.05, min(0.95, inner_ratio))
    outer = _ring(points, 1.0)
    inner = _ring(points, inner_ratio, offset=math.pi / points)
    vertices = [vertex for pair in zip(outer, inner) for vertex in pair]
    return _fit_to_rect(vertices, rect)


def line_path(start: QPointF, end: QPointF) -> QPainterPath:
    path = QPainterPath(start)
    path.lineTo(end)
    return path


def constrain_angle(start: QPointF, end: QPointF, step_degrees: float = 15.0) -> QPointF:
    """end moved onto the nearest direction from start that is a multiple
    of step_degrees, keeping the distance (Shift while drawing a line)."""
    dx, dy = end.x() - start.x(), end.y() - start.y()
    length = math.hypot(dx, dy)
    if length == 0:
        return QPointF(end)
    step = math.radians(step_degrees)
    angle = round(math.atan2(dy, dx) / step) * step
    return QPointF(start.x() + length * math.cos(angle), start.y() + length * math.sin(angle))


def square_rect(start: QPointF, end: QPointF) -> QRectF:
    """The drag rectangle from start towards end, made square (Shift while
    drawing a box-shaped tool): the larger side wins, keeping the drag's
    direction."""
    dx, dy = end.x() - start.x(), end.y() - start.y()
    side = max(abs(dx), abs(dy))
    return QRectF(start, QPointF(start.x() + math.copysign(side, dx or 1), start.y() + math.copysign(side, dy or 1))).normalized()
