import math

from PySide6.QtCore import QPoint, QPointF, QRectF, Qt
from PySide6.QtGui import QColor, QPainterPath
from PySide6.QtTest import QTest

from silhouette_studio_libre.app.main_window import MainWindow
from silhouette_studio_libre.canvas.boolean_ops import BooleanOp, combine
from silhouette_studio_libre.canvas.line_type import LineType
from silhouette_studio_libre.canvas.node_editing import EditablePath
from silhouette_studio_libre.canvas.scene import CanvasScene
from silhouette_studio_libre.canvas.shapes import PathShapeItem, RectShapeItem
from silhouette_studio_libre.canvas.view import CanvasView, Tool


def _rect() -> QPainterPath:
    path = QPainterPath()
    path.addRect(QRectF(0, 0, 40, 20))
    return path


def _ellipse() -> QPainterPath:
    path = QPainterPath()
    path.addEllipse(QRectF(0, 0, 40, 20))
    return path


def _polyline() -> QPainterPath:
    path = QPainterPath(QPointF(0, 0))
    path.lineTo(10, 0)
    path.lineTo(10, 10)
    return path


def _same_outline(a: QPainterPath, b: QPainterPath, samples=40, tolerance=1e-6) -> bool:
    return all(
        (a.pointAtPercent(k / samples) - b.pointAtPercent(k / samples)).manhattanLength() < tolerance
        for k in range(samples + 1)
    )


# -- parsing / rebuilding ------------------------------------------------------


def test_rect_becomes_four_corner_nodes_closed():
    model = EditablePath.from_path(_rect())
    (subpath,) = model.subpaths
    assert subpath.closed
    assert len(subpath.nodes) == 4
    assert all(node.handle_in is None and node.handle_out is None for node in subpath.nodes)


def test_ellipse_becomes_four_smooth_nodes_closed():
    model = EditablePath.from_path(_ellipse())
    (subpath,) = model.subpaths
    assert subpath.closed and len(subpath.nodes) == 4
    assert all(model.is_smooth((0, i)) for i in range(4))


def test_open_polyline_stays_open():
    (subpath,) = EditablePath.from_path(_polyline()).subpaths
    assert not subpath.closed and len(subpath.nodes) == 3


def test_round_trip_keeps_geometry():
    for path in (_rect(), _ellipse(), _polyline()):
        rebuilt = EditablePath.from_path(path).to_path()
        assert _same_outline(path, rebuilt)
        assert rebuilt.boundingRect() == path.boundingRect()


def test_round_trip_keeps_holes_and_fill_rule():
    outer = QPainterPath()
    outer.addRect(QRectF(0, 0, 40, 40))
    hole = QPainterPath()
    hole.addRect(QRectF(10, 10, 20, 20))
    ring = combine([outer, hole], BooleanOp.SUBTRACT)

    rebuilt = EditablePath.from_path(ring).to_path()

    assert rebuilt.fillRule() == ring.fillRule()
    assert len(EditablePath.from_path(ring).subpaths) == 2
    assert rebuilt.contains(QPointF(5, 5)) and not rebuilt.contains(QPointF(20, 20))


# -- edits --------------------------------------------------------------------------


def test_insert_node_on_curve_keeps_shape():
    original = EditablePath.from_path(_ellipse())
    model = EditablePath.from_path(_ellipse())

    new_ref = model.insert_node((0, 1), 0.3)

    assert len(model.subpaths[0].nodes) == 5
    assert new_ref == (0, 2)
    # De Casteljau: the two halves trace exactly the original curve.
    # (pointAtPercent would be the wrong check: it goes by Qt's
    # approximated arc length, which shifts slightly when a curve is split.)
    for k in range(11):
        s = k / 10
        assert _close(original.segment_point((0, 1), 0.3 * s), model.segment_point((0, 1), s))
        assert _close(original.segment_point((0, 1), 0.3 + 0.7 * s), model.segment_point((0, 2), s))
    assert model.to_path().boundingRect() == original.to_path().boundingRect()


def _close(a: QPointF, b: QPointF, tolerance=1e-9) -> bool:
    return math.hypot(a.x() - b.x(), a.y() - b.y()) < tolerance


def test_insert_node_on_line_lands_on_the_line():
    model = EditablePath.from_path(_rect())
    ref = model.insert_node((0, 0), 0.25)
    assert model.node(ref).anchor == QPointF(10, 0)
    assert model.node(ref).handle_in is None


def test_closing_segment_can_be_split_too():
    model = EditablePath.from_path(_rect())
    last_segment = model.segments()[-1]  # from the 4th corner back to the 1st
    assert last_segment == (0, 3)
    ref = model.insert_node(last_segment, 0.5)
    assert model.node(ref).anchor == QPointF(0, 10)


def test_move_anchor_moves_its_handles_along():
    model = EditablePath.from_path(_ellipse())
    node = model.node((0, 0))
    handle_offset = node.handle_out - node.anchor

    model.move_anchor((0, 0), QPointF(5, 3))

    assert node.handle_out - node.anchor == handle_offset


def test_move_handle_keeps_smooth_node_smooth():
    model = EditablePath.from_path(_ellipse())
    node = model.node((0, 0))
    in_length = _length(node.handle_in - node.anchor)

    model.move_handle((0, 0), "out", node.anchor + QPointF(3, 4), keep_smooth=True)

    assert model.is_smooth((0, 0))
    assert abs(_length(node.handle_in - node.anchor) - in_length) < 1e-9  # euclidean, not manhattan


def _length(vector: QPointF) -> float:
    return math.hypot(vector.x(), vector.y())


def test_move_handle_without_keep_smooth_makes_a_cusp():
    model = EditablePath.from_path(_ellipse())
    node = model.node((0, 0))
    model.move_handle((0, 0), "out", node.anchor + QPointF(3, 4), keep_smooth=False)
    assert not model.is_smooth((0, 0))


def test_delete_node_refuses_to_go_below_two():
    model = EditablePath.from_path(_polyline())
    assert model.delete_node((0, 1))
    assert not model.delete_node((0, 0))
    assert len(model.subpaths[0].nodes) == 2


def test_toggle_smooth_round_trip():
    model = EditablePath.from_path(_rect())
    model.toggle_smooth((0, 1))
    assert model.is_smooth((0, 1))
    model.toggle_smooth((0, 1))
    node = model.node((0, 1))
    assert node.handle_in is None and node.handle_out is None


def test_toggle_smooth_at_open_end_only_gets_one_handle():
    model = EditablePath.from_path(_polyline())
    model.toggle_smooth((0, 0))
    node = model.node((0, 0))
    assert node.handle_in is None and node.handle_out is not None


# -- the interactive tool ---------------------------------------------------------


def _node_view():
    scene = CanvasScene()
    view = CanvasView(scene)
    view.resize(500, 500)
    view.show()
    view.fitInView(QRectF(0, 0, 200, 200))
    return scene, view


def _at(view, x, y) -> QPoint:
    return view.mapFromScene(QPointF(x, y))


def _click(view, x, y):
    QTest.mouseClick(view.viewport(), Qt.MouseButton.LeftButton, pos=_at(view, x, y))


def _double_click(view, x, y):
    _click(view, x, y)  # a real double-click starts with a normal click
    QTest.mouseDClick(view.viewport(), Qt.MouseButton.LeftButton, pos=_at(view, x, y))


def _drag(view, x, y, to_x, to_y, modifier=Qt.KeyboardModifier.NoModifier):
    viewport = view.viewport()
    QTest.mousePress(viewport, Qt.MouseButton.LeftButton, modifier, _at(view, x, y))
    QTest.mouseMove(viewport, _at(view, (x + to_x) / 2, (y + to_y) / 2))
    QTest.mouseMove(viewport, _at(view, to_x, to_y))
    QTest.mouseRelease(viewport, Qt.MouseButton.LeftButton, modifier, _at(view, to_x, to_y))


def test_clicking_a_rect_shows_nodes_without_changing_anything(qapp):
    scene, view = _node_view()
    rect = scene.add_rect(QRectF(20, 20, 80, 40), LineType.CUT)
    view.history.record("Add shape")
    view.set_tool(Tool.NODE)

    _click(view, 60, 40)

    assert view.node_tool.target is rect
    assert len(view.node_tool.model.refs()) == 4
    assert isinstance(scene.shape_items()[0], RectShapeItem)  # not converted by just looking
    assert view.history.stack.count() == 1


def test_dragging_a_corner_converts_rect_and_is_one_undo_step(qapp):
    scene, view = _node_view()
    scene.add_rect(QRectF(20, 20, 80, 40), LineType.SCORE, fill_color=QColor("orange"))
    view.history.record("Add shape")
    view.set_tool(Tool.NODE)
    _click(view, 60, 40)

    _drag(view, 100, 60, 130, 90)  # bottom-right corner

    (item,) = scene.shape_items()
    assert isinstance(item, PathShapeItem)
    assert item.line_type is LineType.SCORE and item.fill_color == QColor("orange")
    # The drag moves the point by the mouse delta, so it lands within a
    # screen pixel (0.4 mm at this zoom) of the release position.
    corner = item.path().boundingRect().bottomRight()
    assert abs(corner.x() - 130) < 0.4 and abs(corner.y() - 90) < 0.4
    assert view.history.stack.count() == 2

    view.history.stack.undo()
    assert isinstance(scene.shape_items()[0], RectShapeItem)
    assert view.node_tool.target is None  # the edited shape was rebuilt by undo


def test_dragging_a_handle_keeps_a_smooth_point_smooth(qapp):
    scene, view = _node_view()
    scene.add_ellipse(QRectF(20, 20, 80, 80), LineType.CUT)
    view.set_tool(Tool.NODE)
    _click(view, 60, 60)
    _click(view, 100, 60)  # select the right-hand point -> its handles appear
    handle = view.node_tool.model.node(view.node_tool.selected).handle_out

    _drag(view, handle.x(), handle.y(), handle.x() + 10, handle.y() + 5)

    assert view.node_tool.model.is_smooth(view.node_tool.selected)


def test_alt_drag_breaks_a_smooth_point(qapp):
    scene, view = _node_view()
    scene.add_ellipse(QRectF(20, 20, 80, 80), LineType.CUT)
    view.set_tool(Tool.NODE)
    _click(view, 60, 60)
    _click(view, 100, 60)
    handle = view.node_tool.model.node(view.node_tool.selected).handle_out

    _drag(view, handle.x(), handle.y(), handle.x() + 10, handle.y() + 5, Qt.KeyboardModifier.AltModifier)

    assert not view.node_tool.model.is_smooth(view.node_tool.selected)


def test_double_click_outline_adds_a_point_without_changing_the_shape(qapp):
    scene, view = _node_view()
    scene.add_rect(QRectF(20, 20, 80, 40), LineType.CUT)
    view.set_tool(Tool.NODE)
    _click(view, 60, 40)

    _double_click(view, 60, 20)  # middle of the top edge

    (item,) = scene.shape_items()
    assert len(view.node_tool.model.refs()) == 5
    assert item.path().boundingRect() == QRectF(20, 20, 80, 40)
    assert view.node_tool.model.node(view.node_tool.selected).anchor == QPointF(60, 20)


def test_double_click_point_toggles_corner_and_smooth(qapp):
    scene, view = _node_view()
    scene.add_rect(QRectF(20, 20, 80, 40), LineType.CUT)
    view.set_tool(Tool.NODE)
    _click(view, 60, 40)

    _double_click(view, 100, 20)

    assert view.node_tool.model.is_smooth(view.node_tool.selected)


def test_delete_removes_the_selected_point_not_the_shape(qapp):
    window = MainWindow()
    window.show()
    window.activateWindow()
    view = window.view
    view.fitInView(QRectF(0, 0, 200, 200))
    window.scene.add_rect(QRectF(20, 20, 80, 40), LineType.CUT)
    window.tool_actions[Tool.NODE].trigger()
    _click(view, 60, 40)
    _click(view, 100, 60)

    QTest.keyClick(view, Qt.Key.Key_Delete)

    (item,) = window.scene.shape_items()
    assert len(view.node_tool.model.refs()) == 3  # a triangle is left
    assert item.path().boundingRect() == QRectF(20, 20, 80, 40)


def test_escape_and_empty_click_stop_editing(qapp):
    scene, view = _node_view()
    scene.add_rect(QRectF(20, 20, 80, 40), LineType.CUT)
    view.set_tool(Tool.NODE)
    _click(view, 60, 40)

    QTest.keyClick(view, Qt.Key.Key_Escape)
    assert view.node_tool.target is None

    _click(view, 60, 40)
    _click(view, 180, 180)  # empty canvas
    assert view.node_tool.target is None


def test_leaving_the_tool_removes_overlay(qapp):
    scene, view = _node_view()
    scene.add_rect(QRectF(20, 20, 80, 40), LineType.CUT)
    view.set_tool(Tool.NODE)
    _click(view, 60, 40)
    assert any(item.zValue() == 998 for item in scene.items())

    view.set_tool(Tool.SELECT)

    assert not any(item.zValue() == 998 for item in scene.items())


def test_edited_path_keeps_its_group_and_stacking(qapp):
    scene, view = _node_view()
    below = scene.add_rect(QRectF(150, 150, 5, 5), LineType.CUT)
    rect = scene.add_rect(QRectF(20, 20, 80, 40), LineType.CUT)
    partner = scene.add_rect(QRectF(150, 20, 5, 5), LineType.CUT)
    rect.setSelected(True)
    partner.setSelected(True)
    view.group_selection()
    view.set_tool(Tool.NODE)
    _click(view, 60, 40)

    _drag(view, 100, 60, 110, 70)

    order = view.shapes_bottom_to_top()
    assert order[0] is below and isinstance(order[1], PathShapeItem) and order[2] is partner
    assert order[1].group_path == partner.group_path
