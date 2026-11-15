from PySide6.QtCore import QRectF
from PySide6.QtGui import QColor
from PySide6.QtWidgets import QMessageBox

from silhouette_studio_libre.app.main_window import MainWindow
from silhouette_studio_libre.canvas.line_type import LineType
from silhouette_studio_libre.canvas.scene import CanvasScene
from silhouette_studio_libre.canvas.svg_io import load_svg, save_svg
from silhouette_studio_libre.canvas.view import CanvasView


def _view():
    scene = CanvasScene()
    view = CanvasView(scene)
    view.resize(400, 400)
    return scene, view


def _stack(scene, view, count=4):
    """count shapes, distinguishable by their x position, bottom to top."""
    items = [scene.add_rect(QRectF(i * 10, 0, 5, 5), LineType.CUT) for i in range(count)]
    view.history.record("Add shapes")
    return items


def _order(view):
    return [round(item.rect().x()) for item in view.shapes_bottom_to_top()]


# -- delete ----------------------------------------------------------------


def test_delete_removes_only_selected_and_is_undoable(qapp):
    scene, view = _view()
    a, b, c, _ = _stack(scene, view)
    a.setSelected(True)
    c.setSelected(True)

    view.delete_selection()

    assert _order(view) == [10, 30]
    view.history.stack.undo()
    assert _order(view) == [0, 10, 20, 30]


def test_delete_with_nothing_selected_does_nothing(qapp):
    scene, view = _view()
    _stack(scene, view)
    view.delete_selection()
    assert view.history.stack.count() == 1


# -- stacking order ----------------------------------------------------------


def test_bring_to_front_and_send_to_back_keep_relative_order(qapp):
    scene, view = _view()
    a, b, c, d = _stack(scene, view)
    a.setSelected(True)
    c.setSelected(True)

    view.bring_to_front()
    assert _order(view) == [10, 30, 0, 20]

    view.send_to_back()
    assert _order(view) == [0, 20, 10, 30]


def test_bring_forward_and_send_backward_move_one_step(qapp):
    scene, view = _view()
    a, b, c, d = _stack(scene, view)
    b.setSelected(True)

    view.bring_forward()
    assert _order(view) == [0, 20, 10, 30]
    view.send_backward()
    view.send_backward()
    assert _order(view) == [10, 0, 20, 30]


def test_restack_keeps_selection_and_is_undoable(qapp):
    scene, view = _view()
    a, b, c, d = _stack(scene, view)
    a.setSelected(True)

    view.bring_to_front()

    assert a.isSelected() and not b.isSelected()
    view.history.stack.undo()
    assert _order(view) == [0, 10, 20, 30]


def test_noop_restack_records_nothing(qapp):
    scene, view = _view()
    a, b, c, d = _stack(scene, view)
    d.setSelected(True)
    view.bring_to_front()  # already on top
    assert view.history.stack.count() == 1


def test_newly_drawn_shape_lands_on_top_after_restacking(qapp):
    scene, view = _view()
    a, b, c, d = _stack(scene, view)
    a.setSelected(True)
    view.bring_to_front()

    new = scene.add_rect(QRectF(99, 0, 5, 5), LineType.CUT)

    assert view.shapes_bottom_to_top()[-1] is new


def test_svg_round_trip_preserves_stacking_order(qapp, tmp_path):
    """Regression: save_svg wrote shapes top-first, so every save/load
    flipped the stacking -- which decides what Subtract cuts out of what."""
    scene, view = _view()
    _stack(scene, view)

    out_file = tmp_path / "stack.svg"
    save_svg(str(out_file), scene)
    reloaded = CanvasScene()
    load_svg(str(out_file), reloaded)

    xs = [round(item.path().boundingRect().x()) for item in reversed(reloaded.shape_items())]
    assert xs == [0, 10, 20, 30]


def test_copy_paste_keeps_stacking_of_the_copies(qapp):
    scene, view = _view()
    a, b, c, d = _stack(scene, view)
    for item in (d, a):  # selected in a different order than stacked
        item.setSelected(True)

    view.copy_selection()
    view.paste_clipboard()

    pasted = view.shapes_bottom_to_top()[-2:]
    assert [round(item.rect().x()) for item in pasted] == [0, 30]


# -- save / unsaved changes ------------------------------------------------


def _window(answer=None):
    window = MainWindow()
    if answer is not None:
        window._ask_save_changes = lambda: answer
    return window


def test_fresh_window_is_not_modified(qapp):
    window = _window()
    assert not window.is_modified()
    assert not window.isWindowModified()


def test_shape_edit_marks_modified_and_undo_back_clears_it(qapp):
    window = _window()
    window.scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    window.view.history.record("Add shape")
    assert window.is_modified()
    assert window.isWindowModified()

    window.view.history.stack.undo()
    assert not window.is_modified()


def test_page_change_marks_modified(qapp):
    window = _window()
    window.material_color_button.colorChanged.emit(QColor("black"))
    assert window.is_modified()


def test_save_writes_to_current_file_and_clears_modified(qapp, tmp_path):
    window = _window()
    window.current_file_path = str(tmp_path / "project.svg")
    window.scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    window.view.history.record("Add shape")

    assert window._save()

    assert (tmp_path / "project.svg").exists()
    assert not window.is_modified()
    assert window.windowTitle().startswith("project.svg")


def test_new_with_unsaved_changes_cancel_keeps_everything(qapp):
    window = _window(QMessageBox.StandardButton.Cancel)
    window.scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    window.view.history.record("Add shape")

    window._on_new()

    assert len(window.scene.shape_items()) == 1
    assert window.is_modified()


def test_new_with_unsaved_changes_save_saves_first(qapp, tmp_path):
    window = _window(QMessageBox.StandardButton.Save)
    window.current_file_path = str(tmp_path / "keep.svg")
    window.scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    window.view.history.record("Add shape")

    window._on_new()

    assert (tmp_path / "keep.svg").exists()
    assert window.scene.shape_items() == []


def test_close_with_unsaved_changes_can_be_cancelled(qapp):
    window = _window(QMessageBox.StandardButton.Cancel)
    window.show()
    window.scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    window.view.history.record("Add shape")

    assert not window.close()
    assert window.isVisible()

    window._ask_save_changes = lambda: QMessageBox.StandardButton.Discard
    assert window.close()


def test_save_failure_reports_and_keeps_modified(qapp, tmp_path, monkeypatch):
    shown = []
    monkeypatch.setattr(QMessageBox, "critical", lambda *args: shown.append(args))
    window = _window()
    window.current_file_path = str(tmp_path / "missing-dir" / "project.svg")
    window.scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    window.view.history.record("Add shape")

    assert not window._save()
    assert shown
    assert window.is_modified()


def test_toolbar_follows_automatic_switch_back_to_select(qapp):
    from PySide6.QtCore import QPoint, Qt
    from PySide6.QtTest import QTest

    from silhouette_studio_libre.canvas.view import Tool

    window = MainWindow()
    window.tool_actions[Tool.RECT].trigger()
    assert window.tool_actions[Tool.RECT].isChecked()

    viewport = window.view.viewport()
    QTest.mousePress(viewport, Qt.MouseButton.LeftButton, pos=QPoint(20, 20))
    QTest.mouseMove(viewport, pos=QPoint(80, 60))
    QTest.mouseRelease(viewport, Qt.MouseButton.LeftButton, pos=QPoint(80, 60))

    assert window.view.tool is Tool.SELECT
    assert window.tool_actions[Tool.SELECT].isChecked()
    assert not window.tool_actions[Tool.RECT].isChecked()


# -- select all / shift multi-select -----------------------------------------------


def _select_view():
    from silhouette_studio_libre.canvas.view import Tool  # noqa: F401  (tool defaults to SELECT)

    scene = CanvasScene()
    view = CanvasView(scene)
    view.resize(500, 500)
    view.show()
    view.fitInView(QRectF(0, 0, 200, 200))
    a = scene.add_rect(QRectF(10, 10, 30, 30), LineType.CUT, fill_color=QColor("orange"))
    b = scene.add_rect(QRectF(100, 10, 30, 30), LineType.CUT, fill_color=QColor("orange"))
    c = scene.add_rect(QRectF(10, 100, 30, 30), LineType.CUT, fill_color=QColor("orange"))
    return scene, view, a, b, c


def _click_at(view, x, y, modifier=None):
    from PySide6.QtCore import QPointF, Qt
    from PySide6.QtTest import QTest

    modifier = modifier if modifier is not None else Qt.KeyboardModifier.NoModifier
    QTest.mouseClick(view.viewport(), Qt.MouseButton.LeftButton, modifier, view.mapFromScene(QPointF(x, y)))


def test_shift_click_adds_to_and_removes_from_selection(qapp):
    from PySide6.QtCore import Qt

    scene, view, a, b, c = _select_view()
    shift = Qt.KeyboardModifier.ShiftModifier

    _click_at(view, 25, 25)
    _click_at(view, 115, 25, shift)
    assert a.isSelected() and b.isSelected() and not c.isSelected()

    _click_at(view, 25, 115, shift)
    assert a.isSelected() and b.isSelected() and c.isSelected()

    _click_at(view, 25, 25, shift)  # shift-click a selected shape deselects it
    assert not a.isSelected() and b.isSelected() and c.isSelected()

    _click_at(view, 115, 25)  # a plain click still replaces the selection
    assert b.isSelected() and not c.isSelected()


def test_shift_rubber_band_adds_to_selection(qapp):
    from PySide6.QtCore import QPointF, Qt
    from PySide6.QtTest import QTest

    scene, view, a, b, c = _select_view()
    _click_at(view, 25, 25)
    viewport = view.viewport()
    start, end = view.mapFromScene(QPointF(90, 5)), view.mapFromScene(QPointF(150, 50))

    QTest.mousePress(viewport, Qt.MouseButton.LeftButton, Qt.KeyboardModifier.ShiftModifier, start)
    QTest.mouseMove(viewport, view.mapFromScene(QPointF(120, 30)))
    QTest.mouseMove(viewport, end)
    QTest.mouseRelease(viewport, Qt.MouseButton.LeftButton, Qt.KeyboardModifier.ShiftModifier, end)

    assert a.isSelected() and b.isSelected() and not c.isSelected()


def test_shift_click_on_a_group_member_adds_the_whole_group(qapp):
    from PySide6.QtCore import Qt

    scene, view, a, b, c = _select_view()
    b.setSelected(True)
    c.setSelected(True)
    view.group_selection()
    scene.clearSelection()

    _click_at(view, 25, 25)
    _click_at(view, 115, 25, Qt.KeyboardModifier.ShiftModifier)

    assert a.isSelected() and b.isSelected() and c.isSelected()


def test_shift_on_a_resize_handle_is_not_treated_as_multi_select(qapp):
    from PySide6.QtCore import QPointF, Qt
    from PySide6.QtTest import QTest

    scene, view, a, b, c = _select_view()
    _click_at(view, 25, 25)
    handle = view.selection_controller._handles["br"]

    QTest.mousePress(view.viewport(), Qt.MouseButton.LeftButton, Qt.KeyboardModifier.ShiftModifier,
                     view.mapFromScene(handle.scenePos()))

    assert not view._shift_extends_selection  # Shift stays "keep proportions" for the handle
    QTest.mouseRelease(view.viewport(), Qt.MouseButton.LeftButton, Qt.KeyboardModifier.ShiftModifier,
                       view.mapFromScene(handle.scenePos()))
    assert a.isSelected()


def test_select_all_selects_every_shape_and_leaves_select_tool_active(qapp):
    from silhouette_studio_libre.canvas.view import Tool

    scene, view, a, b, c = _select_view()
    view.set_tool(Tool.RECT)
    changes = []
    scene.selectionChanged.connect(lambda: changes.append(1))

    view.select_all()

    assert all(item.isSelected() for item in (a, b, c))
    assert view.tool is Tool.SELECT
    assert len(changes) == 1  # one notification, not one per shape


def test_select_all_on_empty_canvas_does_nothing(qapp):
    scene = CanvasScene()
    view = CanvasView(scene)
    view.select_all()
    assert scene.selectedItems() == []


def test_ctrl_a_shortcut_selects_all(qapp):
    from PySide6.QtCore import Qt
    from PySide6.QtTest import QTest

    window = MainWindow()
    window.show()
    window.activateWindow()
    # Windows from earlier tests are still around; until this one is really
    # active, a window-wide shortcut would go to one of them instead.
    assert QTest.qWaitForWindowActive(window)
    items = [window.scene.add_rect(QRectF(i * 20, 0, 10, 10), LineType.CUT) for i in range(3)]

    QTest.keyClick(window.view, Qt.Key.Key_A, Qt.KeyboardModifier.ControlModifier)

    assert all(item.isSelected() for item in items)
