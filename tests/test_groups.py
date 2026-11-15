from PySide6.QtCore import QPoint, QPointF, QRectF, Qt
from PySide6.QtTest import QTest

from silhouette_studio_libre.canvas.boolean_ops import BooleanOp
from silhouette_studio_libre.canvas.line_type import LineType
from silhouette_studio_libre.canvas.scene import CanvasScene
from silhouette_studio_libre.canvas.svg_io import load_svg, save_svg
from silhouette_studio_libre.canvas.view import CanvasView


def _grouped_pair():
    scene = CanvasScene()
    view = CanvasView(scene)
    view.resize(400, 400)
    a = scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    b = scene.add_rect(QRectF(30, 0, 10, 10), LineType.CUT)
    loner = scene.add_rect(QRectF(100, 0, 10, 10), LineType.CUT)
    view.history.record("Add shapes")
    a.setSelected(True)
    b.setSelected(True)
    view.group_selection()
    scene.clearSelection()
    return scene, view, a, b, loner


def test_selecting_one_member_selects_the_whole_group(qapp):
    scene, view, a, b, loner = _grouped_pair()

    a.setSelected(True)

    assert b.isSelected()
    assert not loner.isSelected()


def test_deselecting_one_member_deselects_the_whole_group(qapp):
    scene, view, a, b, loner = _grouped_pair()
    a.setSelected(True)
    loner.setSelected(True)

    b.setSelected(False)  # e.g. Ctrl+click on a member

    assert not a.isSelected()
    assert loner.isSelected()


def test_clicking_a_member_then_dragging_moves_the_group(qapp):
    scene, view, a, b, loner = _grouped_pair()
    view.fitInView(QRectF(-10, -10, 130, 130))
    press = view.mapFromScene(QPointF(5, 5))
    release = view.mapFromScene(QPointF(25, 15))

    QTest.mousePress(view.viewport(), Qt.MouseButton.LeftButton, pos=press)
    QTest.mouseMove(view.viewport(), pos=QPoint(press.x() + 2, press.y() + 2))
    QTest.mouseMove(view.viewport(), pos=release)
    QTest.mouseRelease(view.viewport(), Qt.MouseButton.LeftButton, pos=release)

    assert a.pos() == b.pos() != QPointF(0, 0)
    assert loner.pos() == QPointF(0, 0)


def test_nested_group_and_ungroup_one_level(qapp):
    scene, view, a, b, loner = _grouped_pair()
    a.setSelected(True)
    loner.setSelected(True)
    view.group_selection()  # (a, b) group nested inside a new outer group

    scene.clearSelection()
    loner.setSelected(True)
    assert a.isSelected() and b.isSelected()

    view.ungroup_selection()  # back to: (a, b) grouped, loner alone
    scene.clearSelection()
    loner.setSelected(True)
    assert not a.isSelected()
    a.setSelected(True)
    assert b.isSelected()


def test_group_and_ungroup_are_undoable(qapp):
    scene, view, a, b, loner = _grouped_pair()

    view.history.stack.undo()  # undo the grouping

    first, second, _ = view.shapes_bottom_to_top()
    first.setSelected(True)
    assert not second.isSelected()


def test_duplicate_of_a_group_is_its_own_group(qapp):
    scene, view, a, b, loner = _grouped_pair()
    a.setSelected(True)

    view.duplicate_selection()
    copies = [item for item in scene.selectedItems()]
    scene.clearSelection()

    a.setSelected(True)
    assert not any(copy.isSelected() for copy in copies)  # originals don't drag copies along
    scene.clearSelection()
    copies[0].setSelected(True)
    assert all(copy.isSelected() for copy in copies)  # but the copies stay grouped


def test_flip_treats_the_group_as_one_unit(qapp):
    scene, view, a, b, loner = _grouped_pair()
    a.setSelected(True)

    view.flip_selection(horizontal=True)

    assert a.rect().x() == 30 and b.rect().x() == 0


def test_rotation_replacement_stays_in_its_group(qapp):
    scene, view, a, b, loner = _grouped_pair()
    a.setSelected(True)

    view.rotate_selection(30)  # rects become paths

    scene.clearSelection()
    first, second, _ = view.shapes_bottom_to_top()
    first.setSelected(True)
    assert second.isSelected()


def test_boolean_result_is_ungrouped(qapp):
    scene, view, a, b, loner = _grouped_pair()
    a.setSelected(True)

    view.apply_boolean(BooleanOp.WELD)

    (result,) = [item for item in scene.shape_items() if item is not loner]
    assert result.group_path == ()


def test_groups_survive_svg_round_trip(qapp, tmp_path):
    scene, view, a, b, loner = _grouped_pair()
    out_file = tmp_path / "groups.svg"
    save_svg(str(out_file), scene)

    reloaded = CanvasScene()
    load_svg(str(out_file), reloaded)
    first, second, third = reversed(reloaded.shape_items())

    first.setSelected(True)
    assert second.isSelected()
    assert not third.isSelected()
