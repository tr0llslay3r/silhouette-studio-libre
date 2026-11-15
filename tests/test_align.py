from PySide6.QtCore import QRectF

from silhouette_studio_libre.app.main_window import MainWindow
from silhouette_studio_libre.canvas.line_type import LineType
from silhouette_studio_libre.canvas.scene import CanvasScene
from silhouette_studio_libre.canvas.shapes import scene_geometry_rect
from silhouette_studio_libre.canvas.transforms import Alignment
from silhouette_studio_libre.canvas.view import CanvasView


def _view():
    scene = CanvasScene()
    view = CanvasView(scene)
    view.resize(400, 400)
    return scene, view


def _select(*items):
    for item in items:
        item.setSelected(True)


def test_align_left_and_bottom(qapp):
    scene, view = _view()
    a = scene.add_rect(QRectF(10, 0, 20, 10), LineType.CUT)
    b = scene.add_rect(QRectF(40, 30, 10, 30), LineType.CUT)
    _select(a, b)

    view.align_selection(Alignment.LEFT)
    view.align_selection(Alignment.BOTTOM)

    assert scene_geometry_rect(a) == QRectF(10, 50, 20, 10)
    assert scene_geometry_rect(b) == QRectF(10, 30, 10, 30)


def test_align_center_uses_selection_bounds(qapp):
    scene, view = _view()
    a = scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    b = scene.add_rect(QRectF(90, 0, 10, 10), LineType.CUT)
    _select(a, b)

    view.align_selection(Alignment.H_CENTER)

    assert scene_geometry_rect(a).center().x() == scene_geometry_rect(b).center().x() == 50


def test_single_shape_aligns_to_the_mat(qapp):
    scene, view = _view()
    item = scene.add_rect(QRectF(0, 0, 20, 10), LineType.CUT)
    _select(item)

    view.align_selection(Alignment.H_CENTER)
    view.align_selection(Alignment.V_CENTER)

    mat_w, mat_h = scene.mat.size_mm()
    assert scene_geometry_rect(item).center().x() == mat_w / 2
    assert scene_geometry_rect(item).center().y() == mat_h / 2


def test_groups_align_as_one_unit(qapp):
    scene, view = _view()
    g1 = scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    g2 = scene.add_rect(QRectF(20, 20, 10, 10), LineType.CUT)
    _select(g1, g2)
    view.group_selection()
    scene.clearSelection()
    loner = scene.add_rect(QRectF(100, 0, 10, 10), LineType.CUT)
    _select(g1, loner)

    view.align_selection(Alignment.RIGHT)

    # the group's internal layout is untouched; its right edge moved to 110
    assert scene_geometry_rect(g2).x() - scene_geometry_rect(g1).x() == 20
    assert scene_geometry_rect(g2).right() == 110
    assert scene_geometry_rect(loner).right() == 110


def test_one_group_alone_aligns_to_the_mat(qapp):
    scene, view = _view()
    a = scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    b = scene.add_rect(QRectF(20, 0, 10, 10), LineType.CUT)
    _select(a, b)
    view.group_selection()

    view.align_selection(Alignment.RIGHT)

    assert scene_geometry_rect(b).right() == scene.mat.size_mm()[0]
    assert scene_geometry_rect(b).x() - scene_geometry_rect(a).x() == 20


def test_distribute_horizontally_equalizes_gaps(qapp):
    scene, view = _view()
    a = scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    b = scene.add_rect(QRectF(15, 0, 30, 10), LineType.CUT)
    c = scene.add_rect(QRectF(90, 0, 10, 10), LineType.CUT)
    _select(c, a, b)

    view.distribute_selection(horizontal=True)

    # span 0..100, widths 10+30+10 = 50 -> two gaps of 25
    assert scene_geometry_rect(a).x() == 0
    assert scene_geometry_rect(b).x() == 35
    assert scene_geometry_rect(c).x() == 90


def test_distribute_vertically_and_needs_three_units(qapp):
    scene, view = _view()
    a = scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    b = scene.add_rect(QRectF(0, 50, 10, 10), LineType.CUT)
    view.history.record("Add shapes")
    _select(a, b)

    view.distribute_selection(horizontal=False)
    assert view.history.stack.count() == 1  # nothing to do with two

    c = scene.add_rect(QRectF(0, 12, 10, 10), LineType.CUT)
    c.setSelected(True)
    view.distribute_selection(horizontal=False)
    assert scene_geometry_rect(c).y() == 25


def test_align_is_undoable(qapp):
    scene, view = _view()
    a = scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    b = scene.add_rect(QRectF(40, 40, 10, 10), LineType.CUT)
    view.history.record("Add shapes")
    _select(a, b)

    view.align_selection(Alignment.TOP)
    view.history.stack.undo()

    assert sorted(scene_geometry_rect(item).y() for item in scene.shape_items()) == [0, 40]


def test_align_menu_exists(qapp):
    from PySide6.QtWidgets import QMenu

    window = MainWindow()
    labels = [action.text() for menu in window.menuBar().findChildren(QMenu) for action in menu.actions()]
    assert "Align Left" in labels and "Distribute Horizontally" in labels
