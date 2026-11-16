import math

import pytest
from PySide6.QtCore import QPointF, QRectF
from PySide6.QtGui import QPainterPath

from silhouette_studio_libre.canvas.line_type import LineType
from silhouette_studio_libre.canvas.scene import CanvasScene
from silhouette_studio_libre.cutting.plan import TOOL_CHANGE_SECONDS, flatten_path, plan_cut


def _ring(cx, cy, size):
    path = QPainterPath()
    path.addRect(QRectF(cx - size / 2, cy - size / 2, size, size))
    return path


def _plan(scene, **kwargs):
    return plan_cut(scene.shape_items(), **kwargs)


def _centre(stroke):
    xs = [p[0] for p in stroke.points]
    ys = [p[1] for p in stroke.points]
    return (min(xs) + max(xs)) / 2, (min(ys) + max(ys)) / 2


def test_flatten_follows_curves_closely():
    path = QPainterPath()
    path.addEllipse(QPointF(0, 0), 50, 50)

    ((points, closed),) = flatten_path(path, tolerance=0.05)

    assert closed
    assert max(abs(math.hypot(x, y) - 50) for x, y in points) < 0.06
    # and between the points, too: chords stay within tolerance
    for a, b in zip(points, points[1:]):
        mid = ((a[0] + b[0]) / 2, (a[1] + b[1]) / 2)
        assert 50 - math.hypot(*mid) < 0.06


def test_no_cut_lines_are_left_out(qapp):
    scene = CanvasScene()
    scene.add_rect(QRectF(10, 10, 20, 20), LineType.NO_CUT)
    scene.add_rect(QRectF(50, 10, 20, 20), LineType.CUT)

    plan = _plan(scene)

    assert len(plan.strokes) == 1


def test_draw_then_score_then_cut(qapp):
    scene = CanvasScene()
    scene.add_rect(QRectF(10, 10, 20, 20), LineType.CUT)
    scene.add_rect(QRectF(50, 10, 20, 20), LineType.SCORE)
    scene.add_rect(QRectF(90, 10, 20, 20), LineType.DRAW)

    plan = _plan(scene)

    assert [stroke.line_type for stroke in plan.strokes] == [LineType.DRAW, LineType.SCORE, LineType.CUT]
    assert [stroke.order for stroke in plan.strokes] == [1, 2, 3]


def test_inner_contours_are_cut_before_the_outline_around_them(qapp):
    scene = CanvasScene()
    # Outline first in the drawing order, and nearest to the start, still last.
    scene.add_rect(QRectF(0, 0, 100, 100))
    scene.add_rect(QRectF(20, 20, 60, 60))  # inside the outline
    scene.add_rect(QRectF(40, 40, 20, 20))  # inside that one
    scene.add_rect(QRectF(150, 0, 20, 20))  # unrelated

    plan = _plan(scene)

    order = {(round(_centre(s)[0]), round(s.length)): s.order for s in plan.strokes}
    outline, middle, inner = order[(50, 400)], order[(50, 240)], order[(50, 80)]
    assert inner < middle < outline


def test_the_hole_of_a_letter_comes_before_its_outline(qapp):
    scene = CanvasScene()
    ring = QPainterPath()
    ring.addEllipse(QPointF(50, 50), 30, 30)
    ring.addEllipse(QPointF(50, 50), 15, 15)
    scene.add_path(ring)

    first, second = _plan(scene).strokes

    assert first.length < second.length


def test_nearest_next_keeps_travel_short(qapp):
    scene = CanvasScene()
    for x in (200, 20, 120, 60, 160):
        scene.add_rect(QRectF(x, 10, 10, 10))

    plan = _plan(scene)

    xs = [_centre(stroke)[0] for stroke in plan.strokes]
    assert xs == sorted(xs)  # left to right from the origin


def test_closed_contours_start_nearest_the_knife_and_end_there(qapp):
    scene = CanvasScene()
    scene.add_rect(QRectF(50, 50, 30, 30))

    (stroke,) = _plan(scene).strokes

    assert stroke.start == (50, 50)  # the corner nearest (0, 0)
    assert stroke.end == stroke.start
    assert stroke.length == pytest.approx(120)


def test_open_paths_are_cut_from_the_nearer_end(qapp):
    scene = CanvasScene()
    line = QPainterPath(QPointF(100, 10))
    line.lineTo(10, 10)
    scene.add_path(line)

    (stroke,) = _plan(scene).strokes

    assert stroke.start == (10, 10) and stroke.end == (100, 10)
    assert not stroke.closed


def test_travel_goes_out_and_back_home(qapp):
    scene = CanvasScene()
    scene.add_rect(QRectF(30, 40, 10, 10))

    plan = _plan(scene)

    assert plan.travel_moves() == [((0.0, 0.0), (30, 40)), ((30, 40), (0.0, 0.0))]
    assert plan.travel_length == pytest.approx(100)


def test_time_estimate(qapp):
    scene = CanvasScene()
    scene.add_rect(QRectF(30, 40, 10, 10))  # 40 mm cut, 100 mm travel
    plan = _plan(scene)

    # 10 cm/s = 100 mm/s
    assert plan.estimated_seconds(10, passes=1) == pytest.approx(0.4 + 1.0 + TOOL_CHANGE_SECONDS)
    assert plan.estimated_seconds(10, passes=2) == pytest.approx(0.8 + 1.0 + 2 * TOOL_CHANGE_SECONDS)


def test_strokes_outside_the_media_are_counted(qapp):
    scene = CanvasScene()
    scene.add_rect(QRectF(10, 10, 20, 20))
    scene.add_rect(QRectF(290, 10, 40, 20))  # past the right edge of a 12in mat

    plan = _plan(scene, media_rect=QRectF(0, 0, 304.8, 304.8))

    assert plan.outside_media == 1


def test_identical_copies_dont_block_each_other(qapp):
    scene = CanvasScene()
    scene.add_rect(QRectF(10, 10, 20, 20))
    scene.add_rect(QRectF(10, 10, 20, 20))

    assert len(_plan(scene).strokes) == 2


def test_moved_shapes_are_cut_where_they_are(qapp):
    scene = CanvasScene()
    item = scene.add_rect(QRectF(0, 0, 10, 10))
    item.setPos(100, 50)

    (stroke,) = _plan(scene).strokes

    assert stroke.start == (100, 50)
