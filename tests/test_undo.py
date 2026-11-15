from PySide6.QtCore import QPoint, QPointF, QRectF, Qt
from PySide6.QtGui import QColor
from PySide6.QtTest import QTest
from PySide6.QtWidgets import QMessageBox

from silhouette_studio_libre.app.main_window import MainWindow
from silhouette_studio_libre.canvas.line_type import LineType
from silhouette_studio_libre.canvas.scene import CanvasScene
from silhouette_studio_libre.canvas.view import CanvasView, Tool


def _view():
    scene = CanvasScene()
    view = CanvasView(scene)
    view.resize(400, 400)
    return scene, view


def test_record_without_changes_pushes_nothing(qapp):
    scene, view = _view()
    view.history.record("noop")
    assert view.history.stack.count() == 0


def test_undo_and_redo_drawing_a_shape(qapp):
    scene, view = _view()
    view.set_tool(Tool.RECT)
    QTest.mousePress(view.viewport(), Qt.MouseButton.LeftButton, pos=QPoint(20, 20))
    QTest.mouseMove(view.viewport(), pos=QPoint(120, 80))
    QTest.mouseRelease(view.viewport(), Qt.MouseButton.LeftButton, pos=QPoint(120, 80))
    assert len(scene.shape_items()) == 1

    view.history.stack.undo()
    assert scene.shape_items() == []

    view.history.stack.redo()
    assert len(scene.shape_items()) == 1


def test_undo_restores_position_colors_and_line_type(qapp):
    scene, view = _view()
    item = scene.add_rect(QRectF(0, 0, 20, 10), LineType.CUT)
    item.fill_color = QColor("orange")
    view.history.record("Add shape")

    item.setPos(30, 40)
    item.line_type = LineType.SCORE
    item.fill_color = QColor("blue")
    view.history.record("Edit")

    view.history.stack.undo()

    (restored,) = scene.shape_items()
    assert restored.pos() == QPointF(0, 0)
    assert restored.line_type is LineType.CUT
    assert restored.fill_color == QColor("orange")
    assert restored.rect() == QRectF(0, 0, 20, 10)


def test_undo_preserves_stacking_order(qapp):
    scene, view = _view()
    bottom = scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    top = scene.add_ellipse(QRectF(0, 0, 10, 10), LineType.SCORE)
    view.history.record("Add shapes")
    top.setPos(5, 5)
    view.history.record("Move")

    view.history.stack.undo()

    bottom_to_top = list(reversed(scene.shape_items()))
    assert [item.line_type for item in bottom_to_top] == [LineType.CUT, LineType.SCORE]


def test_duplicate_and_paste_are_undoable(qapp):
    scene, view = _view()
    item = scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    view.history.record("Add shape")
    item.setSelected(True)

    view.duplicate_selection()
    assert len(scene.shape_items()) == 2
    view.history.stack.undo()
    assert len(scene.shape_items()) == 1


def test_new_edit_after_undo_discards_redo(qapp):
    scene, view = _view()
    scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    view.history.record("Add A")
    scene.add_rect(QRectF(20, 0, 10, 10), LineType.CUT)
    view.history.record("Add B")

    view.history.stack.undo()
    scene.add_ellipse(QRectF(40, 0, 10, 10), LineType.CUT)
    view.history.record("Add C")

    assert not view.history.stack.canRedo()


def test_toolbar_color_change_is_undoable(qapp):
    window = MainWindow()
    item = window.scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    window.view.history.record("Add shape")
    item.setSelected(True)

    window.fill_color_button.colorChanged.emit(QColor("red"))
    assert window.scene.shape_items()[0].fill_color == QColor("red")

    window.view.history.stack.undo()
    assert window.scene.shape_items()[0].fill_color.alpha() == 0


def test_new_project_clears_history(qapp):
    window = MainWindow()
    window.scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    window.view.history.record("Add shape")
    window._ask_save_changes = lambda: QMessageBox.StandardButton.Discard

    window._on_new()

    assert window.view.history.stack.count() == 0
    assert window.scene.shape_items() == []
