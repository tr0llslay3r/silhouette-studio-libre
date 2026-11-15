from PySide6.QtCore import QPoint, QPointF, QRectF, Qt
from PySide6.QtGui import QPainterPath
from PySide6.QtTest import QTest

from silhouette_studio_libre.app.main_window import MainWindow
from silhouette_studio_libre.canvas.bezier import BezierNode, build_path, preview_path
from silhouette_studio_libre.canvas.line_type import LineType
from silhouette_studio_libre.canvas.scene import CanvasScene
from silhouette_studio_libre.canvas.shapes import PathShapeItem
from silhouette_studio_libre.canvas.svg_io import save_svg
from silhouette_studio_libre.canvas.view import CanvasView, Tool


def _element_types(path: QPainterPath) -> list[str]:
    return [path.elementAt(i).type.name for i in range(path.elementCount())]


# -- geometry ----------------------------------------------------------------


def test_corner_nodes_give_straight_lines():
    path = build_path([BezierNode(QPointF(0, 0)), BezierNode(QPointF(10, 0)), BezierNode(QPointF(10, 10))])
    assert _element_types(path) == ["MoveToElement", "LineToElement", "LineToElement"]


def test_smooth_node_mirrors_its_handles():
    node = BezierNode(QPointF(10, 10))
    node.make_smooth(QPointF(15, 12))
    assert node.handle_out == QPointF(15, 12)
    assert node.handle_in == QPointF(5, 8)


def test_smooth_node_makes_curved_segments():
    middle = BezierNode(QPointF(10, 0))
    middle.make_smooth(QPointF(15, 0))
    path = build_path([BezierNode(QPointF(0, 0)), middle, BezierNode(QPointF(20, 10))])
    assert "CurveToElement" in _element_types(path)


def test_closed_path_returns_to_start():
    nodes = [BezierNode(QPointF(0, 0)), BezierNode(QPointF(10, 0)), BezierNode(QPointF(5, 8))]
    path = build_path(nodes, closed=True)
    last = path.elementAt(path.elementCount() - 1)
    assert (last.x, last.y) == (0, 0)
    assert path.contains(QPointF(5, 3))


def test_two_smooth_nodes_can_close_into_a_round_shape():
    top, bottom = BezierNode(QPointF(0, 0)), BezierNode(QPointF(0, 20))
    top.make_smooth(QPointF(10, 0))
    bottom.make_smooth(QPointF(-10, 20))
    path = build_path([top, bottom], closed=True)
    assert path.contains(QPointF(3, 10)) and path.contains(QPointF(-3, 10))


def test_preview_adds_segment_to_cursor():
    path = preview_path([BezierNode(QPointF(0, 0))], QPointF(7, 7))
    assert path.currentPosition() == QPointF(7, 7)


# -- drawing with the mouse ------------------------------------------------------


def _pen_view():
    scene = CanvasScene()
    view = CanvasView(scene)
    view.resize(500, 500)
    view.show()
    # 1 scene mm == 2 screen px at the origin-aligned framing below
    view.fitInView(QRectF(0, 0, 200, 200))
    view.set_tool(Tool.BEZIER)
    return scene, view


def _at(view, x, y) -> QPoint:
    return view.mapFromScene(QPointF(x, y))


def _click(view, x, y):
    QTest.mouseClick(view.viewport(), Qt.MouseButton.LeftButton, pos=_at(view, x, y))


def _drag(view, x, y, to_x, to_y):
    viewport = view.viewport()
    QTest.mousePress(viewport, Qt.MouseButton.LeftButton, pos=_at(view, x, y))
    QTest.mouseMove(viewport, pos=_at(view, to_x, to_y))
    QTest.mouseRelease(viewport, Qt.MouseButton.LeftButton, pos=_at(view, to_x, to_y))


def test_clicks_then_enter_draw_an_open_polyline(qapp):
    scene, view = _pen_view()
    _click(view, 10, 10)
    _click(view, 60, 10)
    _click(view, 60, 60)
    assert scene.shape_items() == []  # nothing committed while drawing

    QTest.keyClick(view, Qt.Key.Key_Return)

    (item,) = scene.shape_items()
    assert isinstance(item, PathShapeItem)
    assert item.isSelected()
    assert view.tool is Tool.SELECT
    assert "CurveToElement" not in _element_types(item.path())
    assert abs(item.path().boundingRect().width() - 50) < 1


def test_dragging_makes_a_smooth_curve(qapp):
    scene, view = _pen_view()
    _click(view, 10, 50)
    _drag(view, 60, 50, 80, 50)
    _click(view, 110, 50)
    view.finish_bezier()

    (item,) = scene.shape_items()
    assert "CurveToElement" in _element_types(item.path())


def test_clicking_the_first_node_closes_the_shape(qapp):
    scene, view = _pen_view()
    _click(view, 10, 10)
    _click(view, 80, 10)
    _click(view, 45, 70)
    _click(view, 10.5, 10.5)  # within the snap radius of the start

    (item,) = scene.shape_items()
    assert item.path().contains(QPointF(45, 30))
    assert view.tool is Tool.SELECT


def test_double_click_finishes(qapp):
    scene, view = _pen_view()
    _click(view, 10, 10)
    # A real double-click arrives as press, release, double-click, release.
    # QTest.mouseDClick only sends the double-click event, so the first
    # click is sent explicitly.
    _click(view, 60, 40)
    QTest.mouseDClick(view.viewport(), Qt.MouseButton.LeftButton, pos=_at(view, 60, 40))

    (item,) = scene.shape_items()
    assert abs(item.path().boundingRect().width() - 50) < 1


def test_backspace_removes_last_node_and_escape_discards(qapp):
    scene, view = _pen_view()
    _click(view, 10, 10)
    _click(view, 60, 10)
    _click(view, 60, 60)

    QTest.keyClick(view, Qt.Key.Key_Backspace)
    view.finish_bezier()
    (item,) = scene.shape_items()
    assert abs(item.path().boundingRect().height()) < 1  # the 60,60 node is gone

    view.set_tool(Tool.BEZIER)
    _click(view, 100, 100)
    _click(view, 150, 100)
    QTest.keyClick(view, Qt.Key.Key_Escape)
    assert len(scene.shape_items()) == 1
    assert view.tool is Tool.BEZIER  # Esc drops the path, not the tool


def test_switching_tools_keeps_the_path_drawn_so_far(qapp):
    scene, view = _pen_view()
    _click(view, 10, 10)
    _click(view, 60, 10)

    view.set_tool(Tool.RECT)

    assert len(scene.shape_items()) == 1
    assert view.tool is Tool.RECT


def test_single_node_is_not_committed(qapp):
    scene, view = _pen_view()
    _click(view, 10, 10)
    view.finish_bezier()
    assert scene.shape_items() == []


def test_preview_items_are_never_shapes(qapp, tmp_path):
    scene, view = _pen_view()
    _click(view, 10, 10)
    _click(view, 60, 10)

    assert scene.shape_items() == []
    save_svg(str(tmp_path / "while-drawing.svg"), scene)
    assert "<path" not in (tmp_path / "while-drawing.svg").read_text()

    view.finish_bezier()
    assert [item for item in scene.items() if item.zValue() == 999] == []  # previews removed


def test_drawn_path_is_undoable_and_uses_current_style(qapp):
    scene, view = _pen_view()
    view.default_line_type = LineType.SCORE
    _click(view, 10, 10)
    _click(view, 60, 10)
    view.finish_bezier()

    assert scene.shape_items()[0].line_type is LineType.SCORE
    view.history.stack.undo()
    assert scene.shape_items() == []


def test_backspace_while_drawing_does_not_delete_selected_shapes(qapp):
    window = MainWindow()
    window.show()
    window.activateWindow()
    existing = window.scene.add_rect(QRectF(150, 150, 10, 10), LineType.CUT)
    existing.setSelected(True)
    view = window.view
    view.fitInView(QRectF(0, 0, 200, 200))
    window.tool_actions[Tool.BEZIER].trigger()
    _click(view, 10, 10)
    _click(view, 60, 10)

    QTest.keyClick(view, Qt.Key.Key_Backspace)

    assert existing in window.scene.shape_items()
    assert len(view._bezier_nodes) == 1
