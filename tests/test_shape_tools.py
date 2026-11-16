import math

import pytest
from PySide6.QtCore import QEvent, QPoint, QPointF, QRectF, Qt
from PySide6.QtGui import QMouseEvent, QPainterPath
from PySide6.QtTest import QTest

from silhouette_studio_libre.canvas.path_smoothing import on_curve_points
from silhouette_studio_libre.canvas.scene import CanvasScene
from silhouette_studio_libre.canvas.shape_geometry import (
    constrain_angle,
    polygon_path,
    square_rect,
    star_path,
)
from silhouette_studio_libre.canvas.shapes import (
    PathShapeItem,
    RectShapeItem,
    clone_shape_item,
    item_local_path,
    scene_geometry_rect,
)
from silhouette_studio_libre.canvas.svg_io import load_svg, save_svg
from silhouette_studio_libre.canvas.transforms import set_item_scene_rect
from silhouette_studio_libre.canvas.view import CanvasView, Tool


def _view():
    scene = CanvasScene()
    view = CanvasView(scene)
    view.resize(500, 500)
    view.show()
    view.fitInView(QRectF(0, 0, 200, 200))
    view.snapper.settings.objects = False  # exact positions in these tests
    return scene, view


def _at(view, x, y) -> QPoint:
    return view.mapFromScene(QPointF(x, y))


def _drag(view, x, y, to_x, to_y):
    viewport = view.viewport()
    QTest.mousePress(viewport, Qt.MouseButton.LeftButton, pos=_at(view, x, y))
    QTest.mouseMove(viewport, _at(view, to_x, to_y))
    QTest.mouseRelease(viewport, Qt.MouseButton.LeftButton, pos=_at(view, to_x, to_y))


def _shift_drag(view, x, y, to_x, to_y):
    """QTest.mouseMove can't carry modifiers; send the move directly."""
    viewport = view.viewport()
    QTest.mousePress(viewport, Qt.MouseButton.LeftButton, pos=_at(view, x, y))
    end = QPointF(_at(view, to_x, to_y))
    move = QMouseEvent(
        QEvent.Type.MouseMove,
        end,
        QPointF(viewport.mapToGlobal(end.toPoint())),
        Qt.MouseButton.NoButton,
        Qt.MouseButton.LeftButton,
        Qt.KeyboardModifier.ShiftModifier,
    )
    view.mouseMoveEvent(move)
    QTest.mouseRelease(viewport, Qt.MouseButton.LeftButton, pos=end.toPoint())


def _corners(path: QPainterPath) -> list[QPointF]:
    return on_curve_points(path)


# -- geometry ---------------------------------------------------------------------


@pytest.mark.parametrize("sides", [3, 5, 6, 8])
def test_polygon_fills_the_box_with_a_corner_on_top(sides):
    rect = QRectF(10, 20, 80, 60)
    path = polygon_path(rect, sides)

    assert path.boundingRect().left() == pytest.approx(10)
    assert path.boundingRect().right() == pytest.approx(90)
    assert path.boundingRect().top() == pytest.approx(20)
    assert path.boundingRect().bottom() == pytest.approx(80)
    corners = _corners(path)
    assert len(corners) == sides + 1  # closed: back to the start
    assert corners[0].x() == pytest.approx(50) and corners[0].y() == pytest.approx(20)


def test_star_alternates_outer_and_inner_points():
    rect = QRectF(0, 0, 100, 100)
    path = star_path(rect, 5, 0.4)
    corners = _corners(path)[:-1]

    assert len(corners) == 10
    centre = path.boundingRect().center()
    distances = [math.hypot(c.x() - centre.x(), c.y() - centre.y()) for c in corners]
    outer, inner = distances[0::2], distances[1::2]
    assert min(outer) > max(inner)
    assert corners[0].x() == pytest.approx(50) and corners[0].y() == pytest.approx(0)


def test_constrain_angle_snaps_to_15_degree_steps_keeping_length():
    end = constrain_angle(QPointF(0, 0), QPointF(100, 9))  # ~5 degrees
    assert end.y() == pytest.approx(0, abs=1e-9)
    assert end.x() == pytest.approx(math.hypot(100, 9))

    diagonal = constrain_angle(QPointF(0, 0), QPointF(50, 47))
    assert diagonal.x() == pytest.approx(diagonal.y())


def test_square_rect_keeps_the_drag_direction():
    assert square_rect(QPointF(10, 10), QPointF(40, 20)) == QRectF(10, 10, 30, 30)
    assert square_rect(QPointF(10, 10), QPointF(-20, 0)) == QRectF(-20, -20, 30, 30)


# -- drawing --------------------------------------------------------------------------


def test_line_tool_draws_a_two_point_line(qapp):
    scene, view = _view()
    view.set_tool(Tool.LINE)

    _drag(view, 20, 30, 120, 80)

    (item,) = scene.shape_items()
    assert isinstance(item, PathShapeItem)
    path = item.mapToScene(item.path())
    assert path.elementCount() == 2
    pixel = 1 / view.transform().m11()
    assert path.elementAt(0).x == pytest.approx(20, abs=pixel)
    assert path.elementAt(1).y == pytest.approx(80, abs=pixel)
    assert view.tool is Tool.SELECT


def test_shift_line_is_horizontal(qapp):
    scene, view = _view()
    view.set_tool(Tool.LINE)

    _shift_drag(view, 20, 30, 120, 34)

    (item,) = scene.shape_items()
    rect = scene_geometry_rect(item)
    assert rect.height() == pytest.approx(0, abs=1e-9)


def test_polygon_and_star_tools_use_the_options(qapp):
    scene, view = _view()
    view.polygon_sides = 8
    view.set_tool(Tool.POLYGON)
    _drag(view, 10, 10, 90, 70)
    view.star_points = 6
    view.set_tool(Tool.STAR)
    _drag(view, 100, 10, 180, 90)

    polygon, star = sorted(scene.shape_items(), key=lambda item: scene_geometry_rect(item).left())
    assert len(_corners(polygon.path())) == 9
    assert len(_corners(star.path())) == 13
    pixel = 1 / view.transform().m11()
    assert scene_geometry_rect(polygon).width() == pytest.approx(80, abs=pixel)


def test_shift_makes_a_regular_star(qapp):
    scene, view = _view()
    view.set_tool(Tool.STAR)

    _shift_drag(view, 10, 10, 90, 40)

    (star,) = scene.shape_items()
    rect = scene_geometry_rect(star)
    assert rect.width() == pytest.approx(rect.height())


def test_click_without_drag_adds_no_shape(qapp):
    scene, view = _view()
    for tool in (Tool.RECT, Tool.LINE, Tool.POLYGON, Tool.STAR):
        view.set_tool(tool)
        QTest.mouseClick(view.viewport(), Qt.MouseButton.LeftButton, pos=_at(view, 50, 50))
    assert scene.shape_items() == []


def test_horizontal_line_can_be_resized(qapp):
    scene = CanvasScene()
    item = scene.add_path(QPainterPath(QPointF(10, 10)))
    path = QPainterPath(QPointF(10, 10))
    path.lineTo(50, 10)
    item.setPath(path)

    set_item_scene_rect(item, QRectF(10, 10, 80, 0))

    assert scene_geometry_rect(item) == QRectF(10, 10, 80, 0)


# -- rounded rectangles ---------------------------------------------------------------


def test_rect_tool_uses_the_corner_radius(qapp):
    scene, view = _view()
    view.corner_radius = 5
    view.set_tool(Tool.RECT)

    _drag(view, 20, 20, 120, 80)

    (item,) = scene.shape_items()
    assert isinstance(item, RectShapeItem) and item.corner_radius == 5
    outline = item_local_path(item)
    assert not outline.contains(item.rect().topLeft() + QPointF(0.5, 0.5))  # corner cut off
    assert outline.contains(item.rect().center())


def test_corner_radius_stays_exact_when_resized(qapp):
    scene = CanvasScene()
    item = scene.add_rect(QRectF(0, 0, 100, 50))
    item.corner_radius = 8

    set_item_scene_rect(item, QRectF(0, 0, 200, 50))

    assert item.corner_radius == 8
    assert item.effective_corner_radius() == 8


def test_corner_radius_is_limited_to_half_the_short_side(qapp):
    scene = CanvasScene()
    item = scene.add_rect(QRectF(0, 0, 100, 20))
    item.corner_radius = 50
    assert item.effective_corner_radius() == 10


def test_clone_and_undo_keep_the_corner_radius(qapp):
    scene, view = _view()
    item = scene.add_rect(QRectF(0, 0, 100, 50))
    item.corner_radius = 6
    view.history.reset()

    assert clone_shape_item(item).corner_radius == 6

    item.corner_radius = 12
    view.history.record("Corner radius")
    view.history.stack.undo()
    (restored,) = scene.shape_items()
    assert restored.corner_radius == 6
    view.history.stack.redo()
    (restored,) = scene.shape_items()
    assert restored.corner_radius == 12


def test_rounded_rect_is_saved_with_rounded_geometry(qapp, tmp_path):
    scene = CanvasScene()
    item = scene.add_rect(QRectF(10, 10, 100, 50))
    item.corner_radius = 10
    file_path = str(tmp_path / "rounded.svg")

    save_svg(file_path, scene)
    loaded = CanvasScene()
    load_svg(file_path, loaded)

    (shape,) = loaded.shape_items()
    outline = shape.mapToScene(item_local_path(shape))
    assert not outline.contains(QPointF(11, 11))  # corner is round
    assert outline.contains(QPointF(60, 35))
    assert outline.boundingRect().adjusted(0.01, 0.01, -0.01, -0.01).width() == pytest.approx(100, abs=0.1)


def test_corner_radius_control_edits_selected_rects(qapp):
    from silhouette_studio_libre.app.main_window import MainWindow

    window = MainWindow()
    window.show()
    item = window.scene.add_rect(QRectF(10, 10, 100, 50))
    window.view.history.reset()
    item.setSelected(True)

    assert window._shape_option_actions["corner_radius"][1].isVisible()
    assert not window._shape_option_actions["sides"][1].isVisible()
    window.corner_radius_spin.setValue(7)

    assert item.corner_radius == 7
    assert window.view.corner_radius == 0  # new rectangles unaffected
    window.view.history.stack.undo()
    assert window.scene.shape_items()[0].corner_radius == 0

    window.view.set_tool(Tool.STAR)
    assert window._shape_option_actions["points"][1].isVisible()
    assert not window._shape_option_actions["corner_radius"][1].isVisible()
    window.close()
