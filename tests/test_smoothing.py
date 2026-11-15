import math
import random

import pytest
from PySide6.QtCore import QPoint, QPointF, QRectF, Qt
from PySide6.QtGui import QPainterPath
from PySide6.QtTest import QTest

from silhouette_studio_libre.canvas.path_smoothing import (
    fit_curves,
    node_count,
    on_curve_points,
    smooth_path,
    smooth_polyline,
)
from silhouette_studio_libre.canvas.scene import CanvasScene
from silhouette_studio_libre.canvas.shapes import PathShapeItem
from silhouette_studio_libre.canvas.view import CanvasView, Tool


def _distance_to_polyline(point: QPointF, polygon) -> float:
    best = math.inf
    for a, b in zip(polygon, polygon[1:]):
        ax, ay, bx, by = a.x(), a.y(), b.x(), b.y()
        dx, dy = bx - ax, by - ay
        length2 = dx * dx + dy * dy
        t = 0.0 if length2 == 0 else max(0.0, min(1.0, ((point.x() - ax) * dx + (point.y() - ay) * dy) / length2))
        best = min(best, math.hypot(point.x() - (ax + t * dx), point.y() - (ay + t * dy)))
    return best


def _max_deviation(path: QPainterPath, points) -> float:
    """Largest distance from any original point to the smoothed path."""
    # Sampled densely: toSubpathPolygons() flattens curves with coarse
    # chords that cut well inside an arc.
    polygon = [path.pointAtPercent(i / 4000) for i in range(4001)]
    return max(_distance_to_polyline(QPointF(*p), polygon) for p in points)


def _jittery_arc(n=300, radius=40.0, jitter=0.1, seed=1):
    rng = random.Random(seed)
    return [
        (
            radius * math.cos(math.pi * i / n) + rng.uniform(-jitter, jitter),
            radius * math.sin(math.pi * i / n) + rng.uniform(-jitter, jitter),
        )
        for i in range(n + 1)
    ]


def test_jittery_arc_becomes_a_few_curves_within_tolerance():
    points = _jittery_arc()
    tolerance = 0.3
    path = smooth_polyline(points, tolerance)

    assert node_count(path) <= 6  # from 301 points
    assert _max_deviation(path, points) <= tolerance + 0.15  # jitter itself is ±0.1
    assert path.elementAt(0).x == pytest.approx(points[0][0])
    assert path.currentPosition().x() == pytest.approx(points[-1][0])
    assert path.currentPosition().y() == pytest.approx(points[-1][1])


def test_straight_jittery_line_becomes_one_segment():
    rng = random.Random(2)
    points = [(i * 0.5, rng.uniform(-0.05, 0.05)) for i in range(200)]
    assert len(fit_curves(points, 0.3)) == 1


def test_sharp_corners_stay_corners():
    # An L: right along the x axis, then straight up.
    points = [(i * 0.5, 0.0) for i in range(41)] + [(20.0, -i * 0.5) for i in range(1, 41)]
    path = smooth_polyline(points, 0.2)

    # The corner is an on-curve node, exactly where it was drawn.
    nodes = on_curve_points(path)
    assert any(math.hypot(n.x() - 20, n.y()) < 1e-6 for n in nodes)
    assert _max_deviation(path, points) <= 0.25


def test_closed_subpaths_stay_closed_and_holes_stay_holes():
    # A ring as many straight segments (like a DXF polyline circle), with a hole.
    ring = QPainterPath()
    ring.setFillRule(Qt.FillRule.OddEvenFill)
    for radius in (30, 15):
        steps = 120
        ring.moveTo(radius, 0)
        for i in range(1, steps):
            angle = 2 * math.pi * i / steps
            ring.lineTo(radius * math.cos(angle), radius * math.sin(angle))
        ring.closeSubpath()

    smoothed = smooth_path(ring, 0.1)

    assert smoothed.fillRule() == Qt.FillRule.OddEvenFill
    polygons = smoothed.toSubpathPolygons()
    assert len(polygons) == 2
    for polygon in polygons:
        assert polygon.first() == polygon.last()
    assert not smoothed.contains(QPointF(0, 0))  # hole is still a hole
    assert smoothed.contains(QPointF(22, 0))
    assert node_count(smoothed) < 40  # from 240 points


def test_freehand_tool_produces_smooth_stroke(qapp):
    scene = CanvasScene()
    scene.setSceneRect(-50, -50, 400, 400)
    view = CanvasView(scene)
    view.resize(400, 400)
    view.set_tool(Tool.PATH)

    viewport = view.viewport()
    rng = random.Random(3)
    QTest.mousePress(viewport, Qt.MouseButton.LeftButton, pos=QPoint(50, 200))
    for x in range(52, 350, 2):
        QTest.mouseMove(viewport, pos=QPoint(x, 200 + rng.choice((-1, 0, 1))))
    QTest.mouseRelease(viewport, Qt.MouseButton.LeftButton, pos=QPoint(350, 200))

    (item,) = scene.shape_items()
    assert node_count(item.path()) <= 4  # instead of ~150


def test_freehand_click_without_drag_adds_nothing(qapp):
    scene = CanvasScene()
    view = CanvasView(scene)
    view.resize(400, 400)
    view.set_tool(Tool.PATH)

    QTest.mousePress(view.viewport(), Qt.MouseButton.LeftButton, pos=QPoint(100, 100))
    QTest.mouseRelease(view.viewport(), Qt.MouseButton.LeftButton, pos=QPoint(100, 100))

    assert scene.shape_items() == []
    assert not view.history.stack.canUndo()


def test_smooth_selection_is_undoable_and_skips_rects(qapp):
    scene = CanvasScene()
    view = CanvasView(scene)
    jagged = QPainterPath()
    jagged.moveTo(*_jittery_arc()[0])
    for point in _jittery_arc()[1:]:
        jagged.lineTo(*point)
    path_item = scene.add_path(jagged)
    rect_item = scene.add_rect(QRectF(0, 0, 10, 10))
    view.history.reset()
    path_item.setSelected(True)
    rect_item.setSelected(True)

    assert view.smooth_selection(0.3) == 1
    path_item = next(i for i in scene.shape_items() if isinstance(i, PathShapeItem))
    assert node_count(path_item.path()) <= 6

    view.history.stack.undo()
    path_item = next(i for i in scene.shape_items() if isinstance(i, PathShapeItem))
    assert node_count(path_item.path()) == 301
