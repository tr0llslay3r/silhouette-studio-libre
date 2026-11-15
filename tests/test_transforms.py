from PySide6.QtCore import QPointF, QRectF, Qt
from PySide6.QtGui import QColor, QPainterPath
from PySide6.QtTest import QTest

from silhouette_studio_libre.app.main_window import MainWindow
from silhouette_studio_libre.canvas.line_type import LineType
from silhouette_studio_libre.canvas.scene import CanvasScene
from silhouette_studio_libre.canvas.shapes import PathShapeItem, RectShapeItem, scene_geometry_rect
from silhouette_studio_libre.canvas.view import CanvasView


def _view():
    scene = CanvasScene()
    view = CanvasView(scene)
    view.resize(400, 400)
    return scene, view


def _select(*items):
    for item in items:
        item.setSelected(True)


def _close(a: QRectF, b: QRectF, tolerance: float = 1e-6) -> bool:
    return all(abs(x - y) < tolerance for x, y in zip(
        (a.x(), a.y(), a.width(), a.height()), (b.x(), b.y(), b.width(), b.height())
    ))


# -- flip ----------------------------------------------------------------------


def test_flip_horizontal_mirrors_group_about_its_center(qapp):
    scene, view = _view()
    a = scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    b = scene.add_ellipse(QRectF(30, 0, 10, 20), LineType.CUT)
    _select(a, b)

    view.flip_selection(horizontal=True)

    assert isinstance(a, RectShapeItem)  # still a rect, not converted
    assert scene_geometry_rect(a) == QRectF(30, 0, 10, 10)
    assert scene_geometry_rect(b) == QRectF(0, 0, 10, 20)


def test_flip_mirrors_asymmetric_path(qapp):
    scene, view = _view()
    triangle = QPainterPath(QPointF(0, 0))
    triangle.lineTo(40, 0)
    triangle.lineTo(0, 30)
    triangle.closeSubpath()
    item = scene.add_path(triangle, LineType.CUT)
    item.setPos(10, 0)  # make sure pos() is accounted for
    _select(item)

    view.flip_selection(horizontal=True)

    mirrored = item.mapToScene(item.path())
    assert mirrored.contains(QPointF(48, 5))  # the right angle is now on the right
    assert not mirrored.contains(QPointF(12, 25))
    assert mirrored.boundingRect() == QRectF(10, 0, 40, 30)


def test_flip_vertical(qapp):
    scene, view = _view()
    a = scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    b = scene.add_rect(QRectF(0, 40, 10, 10), LineType.CUT)
    _select(a, b)

    view.flip_selection(horizontal=False)

    assert scene_geometry_rect(a) == QRectF(0, 40, 10, 10)


# -- rotate --------------------------------------------------------------------


def test_rotate_90_keeps_rect_type_and_center(qapp):
    scene, view = _view()
    item = scene.add_rect(QRectF(0, 0, 40, 20), LineType.CUT)
    _select(item)

    view.rotate_selection(90)

    assert isinstance(item, RectShapeItem)
    assert scene.shape_items() == [item]
    assert _close(scene_geometry_rect(item), QRectF(10, -10, 20, 40))


def test_rotate_positive_is_clockwise_on_screen(qapp):
    scene, view = _view()
    left = scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    right = scene.add_rect(QRectF(30, 0, 10, 10), LineType.CUT)
    _select(left, right)

    view.rotate_selection(90)

    # clockwise: what was on the right ends up at the bottom
    assert scene_geometry_rect(right).center().y() > scene_geometry_rect(left).center().y()


def test_four_quarter_turns_return_to_start(qapp):
    scene, view = _view()
    item = scene.add_ellipse(QRectF(5, 7, 30, 12), LineType.CUT)
    _select(item)

    for _ in range(4):
        view.rotate_selection(90)

    assert _close(scene_geometry_rect(item), QRectF(5, 7, 30, 12))


def test_odd_angle_converts_rect_to_path_in_place(qapp):
    scene, view = _view()
    below = scene.add_rect(QRectF(0, 0, 5, 5), LineType.CUT)
    item = scene.add_rect(QRectF(20, 20, 40, 20), LineType.SCORE, fill_color=QColor("orange"))
    above = scene.add_rect(QRectF(100, 0, 5, 5), LineType.CUT)
    view.history.record("Add shapes")
    _select(item)

    view.rotate_selection(45)

    order = view.shapes_bottom_to_top()
    assert order[0] is below and order[2] is above  # stacking position kept
    rotated = order[1]
    assert isinstance(rotated, PathShapeItem)
    assert rotated.isSelected()
    assert rotated.line_type is LineType.SCORE
    assert rotated.fill_color == QColor("orange")
    assert rotated.path().contains(QPointF(40, 30))  # center didn't move

    view.history.stack.undo()
    assert isinstance(view.shapes_bottom_to_top()[1], RectShapeItem)


# -- nudge -----------------------------------------------------------------------


def test_arrow_keys_nudge_and_shift_nudges_further(qapp):
    scene, view = _view()
    item = scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    _select(item)

    QTest.keyClick(view, Qt.Key.Key_Right)
    QTest.keyClick(view, Qt.Key.Key_Down, Qt.KeyboardModifier.ShiftModifier)

    assert item.pos() == QPointF(1, 10)


def test_consecutive_nudges_are_one_undo_step(qapp):
    scene, view = _view()
    item = scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    view.history.record("Add shape")
    _select(item)

    for _ in range(5):
        QTest.keyClick(view, Qt.Key.Key_Right)

    assert view.history.stack.count() == 2
    view.history.stack.undo()
    assert scene.shape_items()[0].pos() == QPointF(0, 0)


def test_nudge_never_merges_into_the_saved_state(qapp):
    """Merging into the clean command would make a post-save nudge look
    like 'no unsaved changes'."""
    scene, view = _view()
    item = scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    _select(item)
    QTest.keyClick(view, Qt.Key.Key_Right)
    view.history.stack.setClean()

    QTest.keyClick(view, Qt.Key.Key_Right)

    assert not view.history.stack.isClean()


def test_arrow_keys_without_selection_do_nothing(qapp):
    scene, view = _view()
    scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    QTest.keyClick(view, Qt.Key.Key_Right)
    assert view.history.stack.count() == 0


# -- exact size panel ---------------------------------------------------------


def _window_with_rect():
    window = MainWindow()
    item = window.scene.add_rect(QRectF(10, 20, 40, 20), LineType.CUT)
    item.setSelected(True)
    return window, item


def test_panel_shows_selection_rect_and_is_disabled_without_selection(qapp):
    window, item = _window_with_rect()
    spins = window.transform_spins
    assert window.transform_panel.isEnabled()
    assert (spins["x"].value(), spins["y"].value(), spins["w"].value(), spins["h"].value()) == (10, 20, 40, 20)

    window.scene.clearSelection()
    assert not window.transform_panel.isEnabled()


def test_panel_width_keeps_proportions_by_default(qapp):
    window, item = _window_with_rect()

    window.transform_spins["w"].setValue(80)

    assert scene_geometry_rect(item) == QRectF(10, 20, 80, 40)
    assert window.transform_spins["h"].value() == 40


def test_panel_height_without_keeping_proportions(qapp):
    window, item = _window_with_rect()
    window.keep_proportions_check.setChecked(False)

    window.transform_spins["h"].setValue(5)

    assert scene_geometry_rect(item) == QRectF(10, 20, 40, 5)


def test_panel_move_does_not_resize_by_rounding(qapp):
    window = MainWindow()
    item = window.scene.add_rect(QRectF(0, 0, 100 / 3, 10), LineType.CUT)  # 33.333...
    item.setSelected(True)

    window.transform_spins["x"].setValue(50)

    assert scene_geometry_rect(item).width() == 100 / 3
    assert scene_geometry_rect(item).x() == 50


def test_panel_follows_nudges_and_undo(qapp):
    window, item = _window_with_rect()
    QTest.keyClick(window.view, Qt.Key.Key_Right)
    QTest.keyClick(window.view, Qt.Key.Key_Right)
    assert window.transform_spins["x"].value() == 12

    window.view.history.stack.undo()
    # undo rebuilds the shapes, so there's no selection left to show
    assert not window.transform_panel.isEnabled()


def test_panel_edit_is_undoable(qapp):
    window, item = _window_with_rect()
    window.view.history.record("Add shape")

    window.transform_spins["w"].setValue(80)
    window.view.history.stack.undo()

    assert scene_geometry_rect(window.scene.shape_items()[0]) == QRectF(10, 20, 40, 20)
