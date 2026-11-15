from PySide6.QtCore import QPointF, QRectF
from PySide6.QtGui import QPainterPath

from silhouette_studio_libre.app.main_window import MainWindow
from silhouette_studio_libre.app.offset_dialog import OffsetDialog
from silhouette_studio_libre.canvas.boolean_ops import BooleanOp, combine, offset_paths
from silhouette_studio_libre.canvas.line_type import LineType
from silhouette_studio_libre.canvas.scene import CanvasScene
from silhouette_studio_libre.canvas.view import CanvasView


def _square(x=0, y=0, size=10) -> QPainterPath:
    path = QPainterPath()
    path.addRect(QRectF(x, y, size, size))
    return path


def _close(a: QRectF, b: QRectF, tolerance=0.05) -> bool:
    return all(abs(p - q) < tolerance for p, q in zip(
        (a.x(), a.y(), a.width(), a.height()), (b.x(), b.y(), b.width(), b.height())
    ))


def test_outward_offset_grows_by_distance(qapp):
    result = offset_paths([_square()], 2.0)
    assert _close(result.boundingRect(), QRectF(-2, -2, 14, 14))


def test_round_vs_sharp_corners(qapp):
    corner = QPointF(-1.8, -1.8)  # just inside where a sharp corner would be
    assert not offset_paths([_square()], 2.0, round_corners=True).contains(corner)
    assert offset_paths([_square()], 2.0, round_corners=False).contains(corner)


def test_inward_offset_shrinks_and_can_vanish(qapp):
    assert _close(offset_paths([_square()], -2.0).boundingRect(), QRectF(2, 2, 6, 6))
    assert offset_paths([_square()], -6.0).isEmpty()


def test_outward_offset_shrinks_holes(qapp):
    ring = combine([_square(0, 0, 40), _square(10, 10, 20)], BooleanOp.SUBTRACT)
    result = offset_paths([ring], 2.0)
    assert result.contains(QPointF(11, 11))  # former hole edge is now filled
    assert not result.contains(QPointF(20, 20))  # the hole is still there, smaller


def test_several_shapes_become_one_welded_outline(qapp):
    result = offset_paths([_square(0, 0, 10), _square(13, 0, 10)], 2.0)
    assert result.contains(QPointF(11.5, 5))  # the gap between them is bridged
    assert _close(result.boundingRect(), QRectF(-2, -2, 27, 14))


def test_open_line_gets_a_band_not_an_implicit_fill(qapp):
    stroke = QPainterPath(QPointF(0, 0))
    stroke.lineTo(20, 0)
    stroke.lineTo(20, 20)  # an L: closing it would fill a triangle

    outward = offset_paths([stroke], 2.0)

    assert outward.contains(QPointF(10, 1))
    assert not outward.contains(QPointF(14, 8))  # inside the would-be triangle
    assert offset_paths([stroke], -2.0).isEmpty()


def _view():
    scene = CanvasScene()
    view = CanvasView(scene)
    view.resize(400, 400)
    return scene, view


def test_add_offset_places_outward_below_and_inward_above(qapp):
    scene, view = _view()
    below = scene.add_rect(QRectF(100, 100, 5, 5), LineType.CUT)
    item = scene.add_rect(QRectF(0, 0, 20, 20), LineType.CUT)
    above = scene.add_rect(QRectF(200, 200, 5, 5), LineType.CUT)
    item.setSelected(True)

    outward = view.add_offset(3.0)
    assert view.shapes_bottom_to_top() == [below, outward, item, above]
    assert outward.isSelected() and not item.isSelected()

    scene.clearSelection()
    item.setSelected(True)
    inward = view.add_offset(-3.0)
    assert view.shapes_bottom_to_top() == [below, outward, item, inward, above]


def test_add_offset_is_undoable_and_keeps_originals(qapp):
    scene, view = _view()
    item = scene.add_rect(QRectF(0, 0, 20, 20), LineType.CUT)
    view.history.record("Add shape")
    item.setSelected(True)

    view.add_offset(3.0)
    assert len(scene.shape_items()) == 2

    view.history.stack.undo()
    assert len(scene.shape_items()) == 1


def test_add_offset_with_nothing_left_changes_nothing(qapp):
    scene, view = _view()
    item = scene.add_rect(QRectF(0, 0, 4, 4), LineType.CUT)
    item.setSelected(True)
    assert view.add_offset(-5.0) is None
    assert scene.shape_items() == [item]


def test_offset_dialog_signed_distance(qapp):
    dialog = OffsetDialog()
    dialog.distance_spin.setValue(4.5)
    assert dialog.signed_distance() == 4.5
    dialog.direction_combo.setCurrentIndex(1)
    assert dialog.signed_distance() == -4.5


def test_offset_action_needs_one_selected(qapp):
    window = MainWindow()
    item = window.scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    assert not window.offset_action.isEnabled()
    item.setSelected(True)
    assert window.offset_action.isEnabled()
