from PySide6.QtCore import QPointF, QRectF

from silhouette_studio_libre.canvas.line_type import LineType
from silhouette_studio_libre.canvas.scene import CanvasScene
from silhouette_studio_libre.canvas.shapes import RectShapeItem, clone_shape_item
from silhouette_studio_libre.canvas.view import CanvasView


def test_clone_shape_item_copies_geometry_pos_and_line_type():
    scene = CanvasScene()
    item = scene.add_rect(QRectF(0, 0, 40, 20), LineType.SCORE)
    item.setPos(5, 7)

    clone = clone_shape_item(item)

    assert isinstance(clone, RectShapeItem)
    assert clone is not item
    assert clone.rect() == item.rect()
    assert clone.pos() == item.pos()
    assert clone.line_type is LineType.SCORE
    assert clone.scene() is None  # detached until explicitly added


def test_copy_paste_adds_offset_copy_and_selects_it(qapp):
    scene = CanvasScene()
    view = CanvasView(scene)
    view.resize(400, 400)

    original = scene.add_rect(QRectF(10, 10, 30, 30), LineType.CUT)
    original.setSelected(True)

    view.copy_selection()
    view.paste_clipboard()

    items = scene.shape_items()
    assert len(items) == 2
    pasted = next(item for item in items if item is not original)
    assert pasted.isSelected()
    assert not original.isSelected()
    assert pasted.rect() == original.rect()  # same local geometry
    assert pasted.pos() == original.pos() + QPointF(10, 10)


def test_repeated_paste_cascades_further_each_time(qapp):
    scene = CanvasScene()
    view = CanvasView(scene)
    view.resize(400, 400)

    original = scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    original.setSelected(True)
    view.copy_selection()

    view.paste_clipboard()
    view.paste_clipboard()

    assert len(scene.shape_items()) == 3
    positions = sorted(item.pos().x() for item in scene.shape_items())
    assert positions == [0, 10, 20]


def test_paste_with_empty_clipboard_does_nothing(qapp):
    scene = CanvasScene()
    view = CanvasView(scene)
    view.paste_clipboard()
    assert scene.shape_items() == []


def test_duplicate_selection_clones_only_the_selected_item(qapp):
    scene = CanvasScene()
    view = CanvasView(scene)
    view.resize(400, 400)

    untouched = scene.add_ellipse(QRectF(100, 100, 20, 20), LineType.DRAW)
    original = scene.add_rect(QRectF(0, 0, 20, 20), LineType.CUT)
    original.setSelected(True)

    view.duplicate_selection()

    items = scene.shape_items()
    assert len(items) == 3
    duplicate = next(item for item in items if item not in (original, untouched))
    assert duplicate.isSelected()
    assert not original.isSelected()
    assert not untouched.isSelected()
    assert duplicate.rect() == original.rect()
    assert duplicate.pos() == QPointF(10, 10)


def test_duplicate_multi_selection_duplicates_all_and_selects_only_copies(qapp):
    scene = CanvasScene()
    view = CanvasView(scene)
    view.resize(400, 400)

    item_a = scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    item_b = scene.add_ellipse(QRectF(50, 0, 10, 10), LineType.SCORE)
    item_a.setSelected(True)
    item_b.setSelected(True)

    view.duplicate_selection()

    assert len(scene.shape_items()) == 4
    selected = set(scene.selectedItems())
    assert item_a not in selected
    assert item_b not in selected
    assert len(selected) == 2


def test_duplicate_with_no_selection_does_nothing(qapp):
    scene = CanvasScene()
    view = CanvasView(scene)
    scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)

    view.duplicate_selection()

    assert len(scene.shape_items()) == 1
