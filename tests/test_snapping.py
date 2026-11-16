import pytest
from PySide6.QtCore import QPoint, QPointF, QRectF, Qt
from PySide6.QtTest import QTest

from silhouette_studio_libre.app.rulers import format_cm, tick_steps
from silhouette_studio_libre.canvas.line_type import LineType
from silhouette_studio_libre.canvas.scene import CanvasScene
from silhouette_studio_libre.canvas.shapes import scene_geometry_rect
from silhouette_studio_libre.canvas.snapping import SnapSettings, Snapper, threshold_mm
from silhouette_studio_libre.canvas.view import CanvasView, Tool


def _view():
    scene = CanvasScene()
    view = CanvasView(scene)
    view.resize(500, 500)
    view.show()
    view.fitInView(QRectF(0, 0, 200, 200))
    return scene, view


def _at(view, x, y) -> QPoint:
    return view.mapFromScene(QPointF(x, y))


def _drag(view, x, y, to_x, to_y):
    viewport = view.viewport()
    QTest.mousePress(viewport, Qt.MouseButton.LeftButton, pos=_at(view, x, y))
    QTest.mouseMove(viewport, _at(view, (x + to_x) / 2, (y + to_y) / 2))
    QTest.mouseMove(viewport, _at(view, to_x, to_y))
    QTest.mouseRelease(viewport, Qt.MouseButton.LeftButton, pos=_at(view, to_x, to_y))


# -- the snapping engine --------------------------------------------------------


def test_rect_snaps_its_left_edge_to_another_shapes_right_edge(qapp):
    scene = CanvasScene()
    scene.add_rect(QRectF(20, 20, 30, 30))  # right edge at x=50
    snapper = Snapper(scene)

    result = snapper.snap_rect(QRectF(51.5, 80, 10, 10), threshold=2.0)

    assert result.dx == pytest.approx(-1.5)
    assert result.dy == 0  # nothing lines up vertically within 2 mm
    assert len(result.guides) == 1


def test_nothing_within_threshold_means_no_snap(qapp):
    scene = CanvasScene()
    scene.add_rect(QRectF(20, 20, 30, 30))
    snapper = Snapper(scene)

    result = snapper.snap_rect(QRectF(55, 80, 10, 10), threshold=2.0)

    assert (result.dx, result.dy) == (0, 0) and not result.snapped


def test_centres_line_up(qapp):
    scene = CanvasScene()
    scene.add_rect(QRectF(100, 100, 40, 40))  # centre (120, 120)
    snapper = Snapper(scene)

    result = snapper.snap_rect(QRectF(114, 30, 10, 10), threshold=2.0)  # centre x 119

    assert result.dx == pytest.approx(1.0)


def test_media_edges_and_centre_are_targets(qapp):
    scene = CanvasScene()
    width, height = scene.mat.size_mm()
    snapper = Snapper(scene)

    point, result = snapper.snap_point(QPointF(width / 2 + 0.7, height - 0.5), threshold=1.0)

    assert point == QPointF(width / 2, height)
    assert len(result.guides) == 2


def test_grid_snapping_uses_the_chosen_spacing(qapp):
    scene = CanvasScene()
    snapper = Snapper(scene, SnapSettings(grid=True, grid_mm=2.5, objects=False))

    point, _ = snapper.snap_point(QPointF(13.4, 21.1), threshold=1.25)

    assert point == QPointF(12.5, 20.0)


def test_snapping_off_changes_nothing(qapp):
    scene = CanvasScene()
    scene.add_rect(QRectF(20, 20, 30, 30))
    snapper = Snapper(scene, SnapSettings(grid=False, objects=False))

    point, result = snapper.snap_point(QPointF(50.3, 20.2), threshold=5.0)

    assert point == QPointF(50.3, 20.2) and not result.snapped


def test_excluded_shapes_are_no_targets(qapp):
    scene = CanvasScene()
    item = scene.add_rect(QRectF(20, 20, 30, 30))
    snapper = Snapper(scene)

    _, result = snapper.snap_point(QPointF(50.5, 70), threshold=1.0, exclude=[item])

    assert not result.snapped


def test_threshold_is_constant_on_screen(qapp):
    _, view = _view()
    near = threshold_mm(view)
    view.scale(2, 2)
    assert threshold_mm(view) == pytest.approx(near / 2)


# -- in the view ---------------------------------------------------------------


def test_dragging_a_shape_snaps_it_against_another_and_shows_a_guide(qapp):
    scene, view = _view()
    scene.add_rect(QRectF(20, 20, 30, 30))  # right edge x=50
    moving = scene.add_rect(QRectF(100, 120, 20, 20))
    moving.setSelected(True)
    pixel = 1 / view.transform().m11()

    viewport = view.viewport()
    QTest.mousePress(viewport, Qt.MouseButton.LeftButton, pos=_at(view, 110, 130))
    QTest.mouseMove(viewport, _at(view, 85, 130))
    # Left edge would be at ~51.2 mm: within snapping distance of x=50.
    QTest.mouseMove(viewport, _at(view, 61.2, 130))
    assert view.snap_guides.visible_lines  # guide shown while dragging
    QTest.mouseRelease(viewport, Qt.MouseButton.LeftButton, pos=_at(view, 61.2, 130))

    assert scene_geometry_rect(moving).left() == pytest.approx(50, abs=1e-6)
    assert not view.snap_guides.visible_lines  # and gone afterwards
    assert scene_geometry_rect(moving).top() == pytest.approx(120, abs=pixel)


def test_alt_disables_snapping(qapp):
    scene, view = _view()
    scene.add_rect(QRectF(20, 20, 30, 30))

    snapped = view.snap_scene_point(QPointF(50.5, 90))
    free = view.snap_scene_point(QPointF(50.5, 90), Qt.KeyboardModifier.AltModifier)

    assert snapped.x() == 50
    assert free.x() == 50.5


def test_drawing_a_rect_snaps_its_corners(qapp):
    scene, view = _view()
    scene.add_rect(QRectF(20, 20, 30, 30))
    view.set_tool(Tool.RECT)

    _drag(view, 50.6, 50.6, 80, 90)

    drawn = [item for item in scene.shape_items() if scene_geometry_rect(item).left() > 40]
    (rect,) = drawn
    assert scene_geometry_rect(rect).topLeft() == QPointF(50, 50)


def test_resize_handle_snaps_along_its_axis_only(qapp):
    from tests.test_canvas import _FakeMouseEvent

    scene, view = _view()
    scene.add_rect(QRectF(20, 100, 30, 30))  # right edge x=50, top y=100
    item = scene.add_rect(QRectF(10, 10, 20, 20))
    item.setSelected(True)
    view.selection_controller.refresh()

    handle = view.selection_controller._handles["mr"]  # right edge: x only
    handle.mousePressEvent(_FakeMouseEvent(handle.scenePos()))
    handle.mouseMoveEvent(_FakeMouseEvent(QPointF(50.6, 100.3)))
    handle.mouseReleaseEvent(_FakeMouseEvent(QPointF(50.6, 100.3)))

    assert scene_geometry_rect(item) == QRectF(10, 10, 40, 20)
    assert not view.snap_guides.visible_lines


def test_dragging_a_node_snaps_it(qapp):
    scene, view = _view()
    scene.add_rect(QRectF(120, 20, 30, 30))  # left edge x=120, top y=20
    scene.add_rect(QRectF(20, 60, 40, 40), LineType.CUT)
    view.set_tool(Tool.NODE)
    QTest.mouseClick(view.viewport(), Qt.MouseButton.LeftButton, pos=_at(view, 40, 80))

    _drag(view, 60, 60, 119.4, 20.5)  # top-right corner -> near (120, 20)

    edited = next(i for i in scene.shape_items() if scene_geometry_rect(i).left() < 100)
    corner = edited.mapToScene(edited.path().boundingRect().topRight())
    assert corner == QPointF(120, 20)


# -- rulers ----------------------------------------------------------------------


@pytest.mark.parametrize(
    "pixels_per_mm, major",
    [(0.5, 200), (1.0, 100), (2.0, 50), (4.0, 20), (8.0, 10), (40.0, 2), (100.0, 1)],
)
def test_ruler_labels_stay_readable_at_any_zoom(pixels_per_mm, major):
    labelled, minor = tick_steps(pixels_per_mm)
    assert labelled == major
    assert labelled * pixels_per_mm >= 60
    assert minor * pixels_per_mm >= 5
    assert labelled / minor == round(labelled / minor)


def test_ruler_labels_are_centimetres():
    assert format_cm(50) == "5"
    assert format_cm(5) == "0.5"
    assert format_cm(1000) == "100"


def test_main_window_has_rulers_and_snap_toggles(qapp):
    from silhouette_studio_libre.app.main_window import MainWindow

    window = MainWindow()
    window.resize(900, 700)
    window.show()
    QTest.qWaitForWindowExposed(window)

    assert window.ruler_frame.top_ruler.isVisible()
    window.show_rulers_action.setChecked(False)
    assert not window.ruler_frame.top_ruler.isVisible()

    settings = window.view.snapper.settings
    window.snap_grid_action.setChecked(True)
    window.grid_spacing_actions[1.0].trigger()
    assert settings.grid and settings.grid_mm == 1.0
    window.snap_objects_action.setChecked(False)
    assert not settings.objects

    # The ruler range follows the view.
    window.show_rulers_action.setChecked(True)
    first, last = window.ruler_frame.top_ruler.visible_range_mm()
    window.view.scale(2, 2)
    zoomed_first, zoomed_last = window.ruler_frame.top_ruler.visible_range_mm()
    assert zoomed_last - zoomed_first == pytest.approx((last - first) / 2, rel=0.05)
    window.close()
