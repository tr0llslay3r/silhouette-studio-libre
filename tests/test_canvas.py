import pytest
from PySide6.QtCore import QPoint, QPointF, QRectF, Qt
from PySide6.QtTest import QTest

from silhouette_studio_libre.canvas.line_type import LineType
from silhouette_studio_libre.canvas.scene import CanvasScene
from silhouette_studio_libre.canvas.selection_handles import _lock_aspect_ratio
from silhouette_studio_libre.canvas.shapes import RectShapeItem, set_item_local_rect
from silhouette_studio_libre.canvas.svg_io import load_svg, save_svg
from silhouette_studio_libre.canvas.view import CanvasView, Tool


def _drag(view, start: QPoint, end: QPoint):
    QTest.mousePress(view.viewport(), Qt.MouseButton.LeftButton, pos=start)
    QTest.mouseMove(view.viewport(), pos=end)
    QTest.mouseRelease(view.viewport(), Qt.MouseButton.LeftButton, pos=end)


def test_mat_is_present_and_excluded_from_shapes(qapp):
    from silhouette_studio_libre.canvas.mat import DEFAULT_MAT_SIZE_MM

    scene = CanvasScene()
    assert scene.mat.size_mm() == DEFAULT_MAT_SIZE_MM
    assert scene.mat not in scene.shape_items()

    scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    assert len(scene.shape_items()) == 1


def test_clear_shapes_keeps_mat(qapp):
    scene = CanvasScene()
    scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    scene.add_ellipse(QRectF(0, 0, 10, 10), LineType.CUT)

    scene.clear_shapes()

    assert scene.shape_items() == []
    assert scene.mat.scene() is scene


def test_drag_creates_rect(qapp):
    scene = CanvasScene()
    view = CanvasView(scene)
    view.resize(400, 400)
    view.set_tool(Tool.RECT)

    _drag(view, QPoint(20, 20), QPoint(120, 80))

    items = scene.shape_items()
    assert len(items) == 1
    assert isinstance(items[0], RectShapeItem)
    assert items[0].line_type is LineType.CUT
    # tool should snap back to select after one shape, matching a typical
    # "draw one shape then edit it" workflow
    assert view.tool is Tool.SELECT


def test_line_type_assignment_on_selection(qapp):
    scene = CanvasScene()
    item = scene.add_rect(QRectF(0, 0, 50, 50), LineType.CUT)

    item.setSelected(True)
    scene.set_line_type_for_selection(LineType.SCORE)

    assert item.line_type is LineType.SCORE


def test_selection_handles_track_selected_item(qapp):
    scene = CanvasScene()
    view = CanvasView(scene)
    view.resize(400, 400)

    item = scene.add_rect(QRectF(10, 10, 50, 50), LineType.CUT)
    item.setSelected(True)

    controller = view.selection_controller
    assert controller.targets == [item]
    assert set(controller._handles) == {"tl", "tm", "tr", "ml", "mr", "bl", "bm", "br"}
    assert controller._handles["br"].scenePos() == QPointF(60, 60)

    item.setPos(5, 5)
    controller.refresh()
    assert controller._handles["br"].scenePos() == QPointF(65, 65)


def test_resize_helper_resizes_rect_and_path(qapp):
    scene = CanvasScene()
    rect_item = scene.add_rect(QRectF(10, 10, 50, 50), LineType.CUT)
    set_item_local_rect(rect_item, QRectF(10, 10, 90, 80))
    assert rect_item.rect().width() == 90
    assert rect_item.rect().height() == 80

    from PySide6.QtGui import QPainterPath

    path = QPainterPath()
    path.addRect(QRectF(0, 0, 10, 10))
    path_item = scene.add_path(path, LineType.DRAW)
    set_item_local_rect(path_item, QRectF(0, 0, 20, 5))
    bounds = path_item.path().boundingRect()
    assert round(bounds.width()) == 20
    assert round(bounds.height()) == 5


def test_svg_round_trip_preserves_line_type(qapp, tmp_path):
    scene = CanvasScene()
    scene.add_rect(QRectF(0, 0, 40, 40), LineType.CUT)
    scene.add_ellipse(QRectF(60, 0, 30, 30), LineType.SCORE)

    out_file = tmp_path / "project.svg"
    save_svg(str(out_file), scene)
    assert out_file.exists()

    reloaded = CanvasScene()
    load_svg(str(out_file), reloaded)
    loaded_items = reloaded.shape_items()

    assert len(loaded_items) == 2
    loaded_line_types = sorted(item.line_type.value for item in loaded_items)
    assert loaded_line_types == sorted([LineType.CUT.value, LineType.SCORE.value])


def test_svg_save_writes_true_geometry_not_pen_outline(qapp, tmp_path):
    """Regression: save_svg used item.shape(), which is the stroked pen
    outline (a 10x10 rect came out as a 27-element path padded by the half
    pen width) -- i.e. doubled, offset cut contours on every save."""
    scene = CanvasScene()
    item = scene.add_rect(QRectF(10, 10, 30, 20), LineType.CUT)
    item.setPos(5, 0)

    out_file = tmp_path / "geometry.svg"
    save_svg(str(out_file), scene)
    reloaded = CanvasScene()
    load_svg(str(out_file), reloaded)

    path = reloaded.shape_items()[0].path()
    assert path.boundingRect() == QRectF(15, 10, 30, 20)
    assert path.elementCount() == 5  # moveTo + 4 lineTo, no stroke outline


def test_svg_round_trip_keeps_holes_via_fill_rule(qapp, tmp_path):
    from PySide6.QtGui import QPainterPath

    ring = QPainterPath()
    ring.setFillRule(Qt.FillRule.OddEvenFill)
    ring.addRect(QRectF(0, 0, 40, 40))
    ring.addRect(QRectF(10, 10, 20, 20))
    scene = CanvasScene()
    scene.add_path(ring, LineType.CUT)

    out_file = tmp_path / "ring.svg"
    save_svg(str(out_file), scene)
    reloaded = CanvasScene()
    load_svg(str(out_file), reloaded)

    path = reloaded.shape_items()[0].path()
    assert path.contains(QPointF(5, 5))
    assert not path.contains(QPointF(20, 20))  # the hole is still a hole


def test_lock_aspect_ratio_keeps_opposite_corner_fixed_br():
    start_rect = QRectF(0, 0, 100, 50)  # aspect 2:1
    dragged_rect = QRectF(0, 0, 150, 120)  # free resize: width x1.5, height x2.4

    locked = _lock_aspect_ratio(dragged_rect, start_rect, fx=1.0, fy=1.0)

    assert round(locked.width() / locked.height(), 6) == 2.0
    # the corner opposite "br" (top-left) must not move
    assert locked.topLeft() == start_rect.topLeft()
    # the larger of the two requested deltas wins (height wanted x2.4)
    assert locked.height() == 120
    assert locked.width() == 240


def test_lock_aspect_ratio_keeps_opposite_corner_fixed_tl():
    start_rect = QRectF(0, 0, 100, 50)  # aspect 2:1
    dragged_rect = QRectF(-50, -20, 150, 70)  # left/top moved; right/bottom fixed at 100/50

    locked = _lock_aspect_ratio(dragged_rect, start_rect, fx=0.0, fy=0.0)

    assert round(locked.width() / locked.height(), 6) == 2.0
    # the corner opposite "tl" (bottom-right) must not move
    assert locked.bottomRight() == start_rect.bottomRight()


class _FakeMouseEvent:
    """Stand-in for QGraphicsSceneMouseEvent: _ResizeHandle.mouseMoveEvent
    only calls .scenePos(), .modifiers() and .accept(), and QTest.mouseMove
    has no modifier parameter to simulate a real Shift-held drag with."""

    def __init__(self, scene_pos: QPointF, modifiers=Qt.KeyboardModifier.NoModifier):
        self._scene_pos = scene_pos
        self._modifiers = modifiers

    def scenePos(self) -> QPointF:
        return self._scene_pos

    def modifiers(self):
        return self._modifiers

    def accept(self) -> None:
        pass


def test_shift_drag_on_corner_handle_locks_aspect_ratio(qapp):
    scene = CanvasScene()
    view = CanvasView(scene)
    view.resize(400, 400)

    item = scene.add_rect(QRectF(10, 10, 100, 50), LineType.CUT)  # aspect 2:1
    item.setSelected(True)
    view.selection_controller.refresh()

    handle = view.selection_controller._handles["br"]
    handle.mousePressEvent(_FakeMouseEvent(handle.scenePos()))
    # free drag would give width x1.5, height x2.4 -- shift should pick the
    # larger ratio (height) and scale width to match, same as the pure
    # _lock_aspect_ratio test above
    handle.mouseMoveEvent(
        _FakeMouseEvent(QPointF(10 + 150, 10 + 120), modifiers=Qt.KeyboardModifier.ShiftModifier)
    )

    assert round(item.rect().width() / item.rect().height(), 6) == 2.0
    assert item.rect().height() == 120
    assert item.rect().width() == 240
    # top-left (opposite the dragged "br" corner) must not have moved
    assert item.rect().topLeft() == QPointF(10, 10)


def test_unmodified_drag_on_corner_handle_ignores_aspect_ratio(qapp):
    scene = CanvasScene()
    view = CanvasView(scene)
    view.resize(400, 400)
    view.snapper.settings.objects = False  # exact sizes; snapping has its own tests

    item = scene.add_rect(QRectF(10, 10, 100, 50), LineType.CUT)
    item.setSelected(True)
    view.selection_controller.refresh()

    handle = view.selection_controller._handles["br"]
    handle.mousePressEvent(_FakeMouseEvent(handle.scenePos()))
    handle.mouseMoveEvent(_FakeMouseEvent(QPointF(10 + 150, 10 + 120)))

    assert item.rect().width() == 150
    assert item.rect().height() == 120


def test_multi_selection_resizes_as_a_group(qapp):
    scene = CanvasScene()
    view = CanvasView(scene)
    view.resize(400, 400)
    view.snapper.settings.objects = False  # exact sizes; snapping has its own tests

    item_a = scene.add_rect(QRectF(0, 0, 50, 50), LineType.CUT)
    item_b = scene.add_rect(QRectF(100, 0, 50, 50), LineType.CUT)
    item_a.setSelected(True)
    item_b.setSelected(True)

    controller = view.selection_controller
    assert set(controller.targets) == {item_a, item_b}
    # group bbox spans both: (0,0) to (150,50)
    assert controller._handles["br"].scenePos() == QPointF(150, 50)

    handle = controller._handles["br"]
    handle.mousePressEvent(_FakeMouseEvent(handle.scenePos()))
    # double the group's size from the top-left anchor
    handle.mouseMoveEvent(_FakeMouseEvent(QPointF(300, 100)))

    # item_a sits at the group's origin -> just scales in place
    assert item_a.rect() == QRectF(0, 0, 100, 100)
    # item_b's offset from the group origin (100) scales too, so it moves
    # apart from item_a as well as growing
    assert item_b.rect() == QRectF(200, 0, 100, 100)


def test_freehand_stroke_starts_at_the_press_point(qapp):
    """Regression: Qt drops a path that is only a moveTo, so a stroke read
    back from the item after the first move started at (0, 0)."""
    scene = CanvasScene()
    scene.setSceneRect(-50, -50, 400, 400)
    view = CanvasView(scene)
    view.resize(400, 400)
    view.set_tool(Tool.PATH)

    viewport = view.viewport()
    QTest.mousePress(viewport, Qt.MouseButton.LeftButton, pos=QPoint(100, 100))
    QTest.mouseMove(viewport, pos=QPoint(140, 120))
    QTest.mouseMove(viewport, pos=QPoint(180, 160))
    QTest.mouseRelease(viewport, Qt.MouseButton.LeftButton, pos=QPoint(180, 160))

    (item,) = scene.shape_items()
    path = item.path()
    start = view.mapToScene(QPoint(100, 100))
    first = path.elementAt(0)
    assert first.isMoveTo()
    assert abs(first.x - start.x()) < 1e-6 and abs(first.y - start.y()) < 1e-6
    end = view.mapToScene(QPoint(180, 160))
    assert path.currentPosition() == end  # smoothed, but still ending where it was released
    # Nothing anywhere near the scene origin.
    assert not item.sceneBoundingRect().contains(QPointF(0, 0))


def test_middle_mouse_drag_pans_the_view(qapp):
    scene = CanvasScene()
    scene.setSceneRect(-1000, -1000, 2000, 2000)
    view = CanvasView(scene)
    view.resize(400, 400)
    view.show()
    for tool in (Tool.SELECT, Tool.RECT):
        view.set_tool(tool)
        before = view.mapToScene(view.viewport().rect().center())

        viewport = view.viewport()
        QTest.mousePress(viewport, Qt.MouseButton.MiddleButton, pos=QPoint(200, 200))
        # QTest.mouseMove doesn't carry the held button; the view doesn't need it.
        QTest.mouseMove(viewport, pos=QPoint(150, 170))
        QTest.mouseRelease(viewport, Qt.MouseButton.MiddleButton, pos=QPoint(150, 170))

        after = view.mapToScene(view.viewport().rect().center())
        # Content follows the mouse: dragging left/up moves the view right/down.
        assert after.x() - before.x() == pytest.approx(50, abs=2)
        assert after.y() - before.y() == pytest.approx(30, abs=2)
        assert scene.shape_items() == []  # panning never draws
        assert view.tool is tool
