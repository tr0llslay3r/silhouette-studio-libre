"""Snapping: pull points and moved/resized shapes onto the grid, the
media's edges and centre, and other shapes' edges and centres.

Pure geometry plus a tiny guide-line overlay; the view decides when to
snap (dragging, drawing, node editing) and in what screen distance.
Holding Alt while dragging disables snapping for that gesture.
"""

from __future__ import annotations

import math
from dataclasses import dataclass, field

from PySide6.QtCore import QLineF, QPointF, QRectF, Qt
from PySide6.QtGui import QColor, QPen
from PySide6.QtWidgets import QGraphicsLineItem

from silhouette_studio_libre.canvas.shapes import scene_geometry_rect

# How close (in screen pixels) something has to come to snap.
SNAP_DISTANCE_PX = 8
GRID_SPACINGS_MM = (1.0, 2.5, 5.0, 10.0)
DEFAULT_GRID_MM = 5.0
_GUIDE_COLOR = QColor(230, 40, 160)
_GUIDE_Z = 997


@dataclass
class SnapSettings:
    grid: bool = False
    grid_mm: float = DEFAULT_GRID_MM
    objects: bool = True  # other shapes and the media's edges/centre

    @property
    def enabled(self) -> bool:
        return self.grid or self.objects


@dataclass
class SnapResult:
    """A snapping correction: add (dx, dy) to what was dragged. guides are
    the scene-coordinate lines to show for the axes that snapped."""

    dx: float = 0.0
    dy: float = 0.0
    guides: list[QLineF] = field(default_factory=list)

    @property
    def snapped(self) -> bool:
        return bool(self.guides)


class Snapper:
    def __init__(self, scene, settings: SnapSettings | None = None):
        self.scene = scene
        self.settings = settings or SnapSettings()

    # -- targets ---------------------------------------------------------------

    def _object_targets(self, exclude) -> tuple[list[tuple[float, QRectF]], list[tuple[float, QRectF]]]:
        """Candidate x and y values, each with the rect it came from (used
        to draw the guide across both the target and the dragged thing)."""
        xs: list[tuple[float, QRectF]] = []
        ys: list[tuple[float, QRectF]] = []
        if not self.settings.objects:
            return xs, ys
        rects = []
        width, height = self.scene.mat.size_mm()
        rects.append(QRectF(0, 0, width, height))
        excluded = set(exclude)
        for item in self.scene.shape_items():
            if item in excluded or not item.isVisible():
                continue
            rects.append(scene_geometry_rect(item))
        for rect in rects:
            for x in (rect.left(), rect.center().x(), rect.right()):
                xs.append((x, rect))
            for y in (rect.top(), rect.center().y(), rect.bottom()):
                ys.append((y, rect))
        return xs, ys

    def _grid_value(self, value: float) -> float:
        spacing = self.settings.grid_mm
        return round(value / spacing) * spacing

    # -- snapping ------------------------------------------------------------

    def _best(self, candidates: list[float], targets, threshold: float):
        """(correction, candidate, target value, target rect) of the
        closest match within threshold, or None. Object targets win ties
        with the grid."""
        best = None
        for candidate in candidates:
            for value, rect in targets:
                distance = abs(value - candidate)
                if distance <= threshold and (best is None or distance < abs(best[0]) - 1e-9):
                    best = (value - candidate, candidate, value, rect)
            if self.settings.grid:
                value = self._grid_value(candidate)
                distance = abs(value - candidate)
                if distance <= threshold and (best is None or distance < abs(best[0]) - 1e-9):
                    best = (value - candidate, candidate, value, None)
        return best

    def snap_rect(self, rect: QRectF, threshold: float, exclude=()) -> SnapResult:
        """Correction that lines up the rect's left/centre/right and
        top/centre/bottom with the nearest target on each axis."""
        result = SnapResult()
        if not self.settings.enabled:
            return result
        xs, ys = self._object_targets(exclude)
        best_x = self._best([rect.left(), rect.center().x(), rect.right()], xs, threshold)
        best_y = self._best([rect.top(), rect.center().y(), rect.bottom()], ys, threshold)
        moved = QRectF(rect)
        if best_x is not None:
            result.dx = best_x[0]
        if best_y is not None:
            result.dy = best_y[0]
        moved.translate(result.dx, result.dy)
        if best_x is not None:
            result.guides.append(_vertical_guide(best_x[2], moved, best_x[3]))
        if best_y is not None:
            result.guides.append(_horizontal_guide(best_y[2], moved, best_y[3]))
        return result

    def snap_point(self, point: QPointF, threshold: float, exclude=()) -> tuple[QPointF, SnapResult]:
        result = SnapResult()
        if not self.settings.enabled:
            return QPointF(point), result
        xs, ys = self._object_targets(exclude)
        best_x = self._best([point.x()], xs, threshold)
        best_y = self._best([point.y()], ys, threshold)
        if best_x is not None:
            result.dx = best_x[0]
        if best_y is not None:
            result.dy = best_y[0]
        snapped = QPointF(point.x() + result.dx, point.y() + result.dy)
        marker = QRectF(snapped, snapped)
        if best_x is not None:
            result.guides.append(_vertical_guide(best_x[2], marker, best_x[3]))
        if best_y is not None:
            result.guides.append(_horizontal_guide(best_y[2], marker, best_y[3]))
        return snapped, result

    def snap_point_axes(
        self, point: QPointF, threshold: float, snap_x: bool, snap_y: bool, exclude=()
    ) -> tuple[QPointF, SnapResult]:
        """snap_point restricted to some axes (a resize handle on an edge
        moves along one axis only)."""
        snapped, result = self.snap_point(point, threshold, exclude)
        keep = SnapResult()
        x, y = point.x(), point.y()
        for guide in result.guides:
            vertical = guide.x1() == guide.x2()
            if vertical and snap_x:
                x = snapped.x()
                keep.guides.append(guide)
            elif not vertical and snap_y:
                y = snapped.y()
                keep.guides.append(guide)
        keep.dx, keep.dy = x - point.x(), y - point.y()
        return QPointF(x, y), keep


def _vertical_guide(x: float, moved: QRectF, target: QRectF | None) -> QLineF:
    top, bottom = moved.top(), moved.bottom()
    if target is not None:
        top, bottom = min(top, target.top()), max(bottom, target.bottom())
    pad = 4.0
    return QLineF(x, top - pad, x, bottom + pad)


def _horizontal_guide(y: float, moved: QRectF, target: QRectF | None) -> QLineF:
    left, right = moved.left(), moved.right()
    if target is not None:
        left, right = min(left, target.left()), max(right, target.right())
    pad = 4.0
    return QLineF(left - pad, y, right + pad, y)


class SnapGuides:
    """The magenta lines showing what something snapped to, while a drag
    is in progress."""

    def __init__(self, scene):
        self.scene = scene
        self._items: list[QGraphicsLineItem] = []

    def show(self, lines: list[QLineF]) -> None:
        self.clear()
        pen = QPen(_GUIDE_COLOR, 0, Qt.PenStyle.DashLine)  # cosmetic 1px
        for line in lines:
            item = QGraphicsLineItem(line)
            item.setPen(pen)
            item.setZValue(_GUIDE_Z)
            item.setAcceptedMouseButtons(Qt.MouseButton.NoButton)
            self.scene.addItem(item)
            self._items.append(item)

    def clear(self) -> None:
        for item in self._items:
            if item.scene() is not None:
                self.scene.removeItem(item)
        self._items.clear()

    @property
    def visible_lines(self) -> list[QLineF]:
        return [item.line() for item in self._items]


def threshold_mm(view) -> float:
    """SNAP_DISTANCE_PX in scene millimetres at the view's current zoom."""
    scale = math.hypot(view.transform().m11(), view.transform().m12())
    return SNAP_DISTANCE_PX / max(scale, 1e-6)
