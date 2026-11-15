from PySide6.QtCore import QPointF, QRectF
from PySide6.QtGui import QColor, QPainterPath

from silhouette_studio_libre.app.main_window import MainWindow
from silhouette_studio_libre.canvas.boolean_ops import BooleanOp, combine, fragment, has_open_subpath
from silhouette_studio_libre.canvas.line_type import LineType
from silhouette_studio_libre.canvas.scene import CanvasScene
from silhouette_studio_libre.canvas.shapes import PathShapeItem
from silhouette_studio_libre.canvas.view import CanvasView


def _rect_path(x, y, w, h) -> QPainterPath:
    path = QPainterPath()
    path.addRect(QRectF(x, y, w, h))
    return path


# Two 20x20 squares overlapping in the strip x=10..20.
LEFT = _rect_path(0, 0, 20, 20)
RIGHT = _rect_path(10, 0, 20, 20)
ONLY_LEFT, OVERLAP, ONLY_RIGHT = QPointF(5, 10), QPointF(15, 10), QPointF(25, 10)


def test_weld_covers_both_shapes():
    result = combine([LEFT, RIGHT], BooleanOp.WELD)
    assert all(result.contains(p) for p in (ONLY_LEFT, OVERLAP, ONLY_RIGHT))
    assert result.boundingRect() == QRectF(0, 0, 30, 20)


def test_subtract_cuts_upper_shape_out_of_bottom_one():
    result = combine([LEFT, RIGHT], BooleanOp.SUBTRACT)
    assert result.contains(ONLY_LEFT)
    assert not result.contains(OVERLAP)
    assert not result.contains(ONLY_RIGHT)


def test_subtract_order_matters():
    result = combine([RIGHT, LEFT], BooleanOp.SUBTRACT)
    assert result.contains(ONLY_RIGHT)
    assert not result.contains(ONLY_LEFT)


def test_subtract_with_several_cutters():
    base = _rect_path(0, 0, 60, 20)
    result = combine([base, _rect_path(5, 5, 10, 10), _rect_path(40, 5, 10, 10)], BooleanOp.SUBTRACT)
    assert not result.contains(QPointF(10, 10))
    assert not result.contains(QPointF(45, 10))
    assert result.contains(QPointF(25, 10))


def test_subtract_fully_inside_leaves_a_hole():
    ring = combine([_rect_path(0, 0, 40, 40), _rect_path(10, 10, 20, 20)], BooleanOp.SUBTRACT)
    assert ring.contains(QPointF(5, 5))
    assert not ring.contains(QPointF(20, 20))


def test_intersect_keeps_only_overlap():
    result = combine([LEFT, RIGHT], BooleanOp.INTERSECT)
    assert result.contains(OVERLAP)
    assert not result.contains(ONLY_LEFT)
    assert not result.contains(ONLY_RIGHT)


def test_intersect_without_overlap_is_empty():
    assert combine([_rect_path(0, 0, 10, 10), _rect_path(50, 0, 10, 10)], BooleanOp.INTERSECT).isEmpty()


def test_exclude_removes_only_the_overlap():
    result = combine([LEFT, RIGHT], BooleanOp.EXCLUDE)
    assert result.contains(ONLY_LEFT)
    assert result.contains(ONLY_RIGHT)
    assert not result.contains(OVERLAP)


def test_has_open_subpath():
    open_stroke = QPainterPath(QPointF(0, 0))
    open_stroke.lineTo(10, 0)
    open_stroke.lineTo(10, 10)
    assert has_open_subpath(open_stroke)
    assert not has_open_subpath(_rect_path(0, 0, 10, 10))


def _view_with():
    scene = CanvasScene()
    view = CanvasView(scene)
    view.resize(400, 400)
    return scene, view


def test_apply_boolean_replaces_selection_and_keeps_base_style(qapp):
    scene, view = _view_with()
    base = scene.add_rect(QRectF(0, 0, 20, 20), LineType.SCORE)
    base.fill_color = QColor("orange")
    cutter = scene.add_ellipse(QRectF(10, 0, 20, 20), LineType.CUT)
    untouched = scene.add_rect(QRectF(100, 100, 5, 5), LineType.CUT)
    base.setSelected(True)
    cutter.setSelected(True)

    outcome = view.apply_boolean(BooleanOp.SUBTRACT)

    assert outcome.applied
    items = scene.shape_items()
    assert len(items) == 2 and untouched in items
    (result,) = [item for item in items if item is not untouched]
    assert isinstance(result, PathShapeItem)
    assert result.isSelected()
    assert result.line_type is LineType.SCORE
    assert result.fill_color == QColor("orange")
    assert result.path().contains(QPointF(5, 10))


def test_apply_boolean_respects_moved_items(qapp):
    scene, view = _view_with()
    a = scene.add_rect(QRectF(0, 0, 20, 20), LineType.CUT)
    b = scene.add_rect(QRectF(0, 0, 20, 20), LineType.CUT)
    b.setPos(10, 0)  # moved by dragging: geometry lives partly in pos()
    a.setSelected(True)
    b.setSelected(True)

    view.apply_boolean(BooleanOp.WELD)

    (result,) = scene.shape_items()
    assert result.path().boundingRect() == QRectF(0, 0, 30, 20)


def test_empty_result_leaves_shapes_alone(qapp):
    scene, view = _view_with()
    a = scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    b = scene.add_rect(QRectF(50, 0, 10, 10), LineType.CUT)
    a.setSelected(True)
    b.setSelected(True)

    outcome = view.apply_boolean(BooleanOp.INTERSECT)

    assert not outcome.applied
    assert set(scene.shape_items()) == {a, b}


def test_boolean_is_undoable(qapp):
    scene, view = _view_with()
    a = scene.add_rect(QRectF(0, 0, 20, 20), LineType.CUT)
    b = scene.add_rect(QRectF(10, 0, 20, 20), LineType.CUT)
    view.history.record("Add shapes")
    a.setSelected(True)
    b.setSelected(True)

    view.apply_boolean(BooleanOp.WELD)
    assert len(scene.shape_items()) == 1

    view.history.stack.undo()
    rects = sorted(item.rect().x() for item in scene.shape_items())
    assert rects == [0, 10]


def test_shapes_actions_need_two_selected(qapp):
    window = MainWindow()
    a = window.scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    b = window.scene.add_rect(QRectF(5, 0, 10, 10), LineType.CUT)
    weld = window.boolean_actions[BooleanOp.WELD]

    assert not weld.isEnabled()
    a.setSelected(True)
    assert not weld.isEnabled()
    b.setSelected(True)
    assert weld.isEnabled()

    weld.trigger()
    assert len(window.scene.shape_items()) == 1


# -- fragment --------------------------------------------------------------

def _pieces_containing(pieces, point):
    return [(path, owner) for path, owner in pieces if path.contains(point)]


def test_fragment_two_overlapping_squares_gives_three_pieces():
    pieces = fragment([LEFT, RIGHT])

    assert len(pieces) == 3
    for point, expected_owner in ((ONLY_LEFT, 0), (OVERLAP, 1), (ONLY_RIGHT, 1)):
        containing = _pieces_containing(pieces, point)
        assert len(containing) == 1  # every region is covered by exactly one piece
        # the overlap belongs to the top shape -- what was visible there
        assert containing[0][1] == expected_owner


def test_fragment_without_overlap_keeps_both_shapes():
    assert len(fragment([_rect_path(0, 0, 10, 10), _rect_path(50, 0, 10, 10)])) == 2


def test_fragment_keeps_holes_attached_to_their_outline():
    pieces = fragment([_rect_path(0, 0, 40, 40), _rect_path(10, 10, 20, 20)])

    assert len(pieces) == 2
    (frame,) = [path for path, _ in pieces if path.contains(QPointF(5, 5))]
    assert not frame.contains(QPointF(20, 20))


def test_fragment_splits_disconnected_parts_into_separate_pieces():
    ring = combine([_rect_path(0, 0, 40, 40), _rect_path(10, 10, 20, 20)], BooleanOp.SUBTRACT)
    bar = _rect_path(15, -5, 10, 50)

    pieces = fragment([ring, bar])

    # ring minus bar: left + right halves (2); bar inside ring: top + bottom (2);
    # bar outside ring: above, inside the hole, below (3)
    assert len(pieces) == 7
    for point in (QPointF(5, 20), QPointF(35, 20), QPointF(20, 5), QPointF(20, 35),
                  QPointF(20, -2), QPointF(20, 20), QPointF(20, 42)):
        assert len(_pieces_containing(pieces, point)) == 1


def test_apply_fragment_replaces_selection_with_styled_undoable_pieces(qapp):
    scene, view = _view_with()
    bottom = scene.add_rect(QRectF(0, 0, 20, 20), LineType.CUT, fill_color=QColor("orange"))
    top = scene.add_rect(QRectF(10, 0, 20, 20), LineType.SCORE, fill_color=QColor("blue"))
    view.history.record("Add shapes")
    bottom.setSelected(True)
    top.setSelected(True)

    outcome = view.apply_fragment()

    assert outcome.applied
    pieces = scene.shape_items()
    assert len(pieces) == 3
    assert all(piece.isSelected() for piece in pieces)
    (overlap,) = [piece for piece in pieces if piece.path().contains(OVERLAP)]
    assert overlap.fill_color == QColor("blue")
    assert overlap.line_type is LineType.SCORE

    view.history.stack.undo()
    assert len(scene.shape_items()) == 2


def test_fragment_action_needs_two_selected(qapp):
    window = MainWindow()
    a = window.scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    b = window.scene.add_rect(QRectF(5, 0, 10, 10), LineType.CUT)

    a.setSelected(True)
    assert not window.fragment_action.isEnabled()
    b.setSelected(True)
    assert window.fragment_action.isEnabled()

    window.fragment_action.trigger()
    assert len(window.scene.shape_items()) == 3
