import pytest
from PySide6.QtCore import QPoint, QPointF, QRectF, Qt
from PySide6.QtGui import QPainterPath
from PySide6.QtTest import QTest

from silhouette_studio_libre.canvas.scene import CanvasScene
from silhouette_studio_libre.canvas.shapes import (
    PathShapeItem,
    TextShapeItem,
    clone_shape_item,
    scene_geometry_rect,
)
from silhouette_studio_libre.canvas.svg_io import load_svg, save_svg
from silhouette_studio_libre.canvas.text_dialog import TextInputDialog
from silhouette_studio_libre.canvas.text_shape import TextStyle, build_text_path
from silhouette_studio_libre.canvas.transforms import set_item_scene_rect
from silhouette_studio_libre.canvas.view import CanvasView, Tool

STYLE = TextStyle("Sans", 20.0)


def _view():
    scene = CanvasScene()
    view = CanvasView(scene)
    view.resize(500, 500)
    view.show()
    view.fitInView(QRectF(0, 0, 200, 200))
    return scene, view


def _add(view, text="Hello", pos=QPointF(20, 60)):
    return view.add_text_item(pos, text, STYLE)


def test_new_text_is_an_editable_text_item(qapp):
    scene, view = _view()
    item = _add(view)

    assert isinstance(item, TextShapeItem)
    assert item.text == "Hello" and item.style == STYLE
    assert not item.path().isEmpty()
    assert item.isSelected()


def test_editing_replaces_the_outline_and_is_one_undo_step(qapp):
    scene, view = _view()
    item = _add(view, "Hi")
    narrow = scene_geometry_rect(item).width()
    steps = view.history.stack.count()

    assert view.set_text_of(item, "Hello world", STYLE)

    assert scene_geometry_rect(item).width() > narrow * 2
    assert view.history.stack.count() == steps + 1
    view.history.stack.undo()
    (restored,) = scene.shape_items()
    assert isinstance(restored, TextShapeItem) and restored.text == "Hi"
    view.history.stack.redo()
    (restored,) = scene.shape_items()
    assert restored.text == "Hello world"


def test_unchanged_edit_records_nothing(qapp):
    scene, view = _view()
    item = _add(view)
    steps = view.history.stack.count()

    assert not view.set_text_of(item, "Hello", STYLE)
    assert view.history.stack.count() == steps


def test_resized_text_keeps_its_size_change_when_edited(qapp):
    scene, view = _view()
    item = _add(view, "Hello")
    rect = scene_geometry_rect(item)
    set_item_scene_rect(item, QRectF(rect.left(), rect.top(), rect.width() * 2, rect.height()))  # stretched wide
    stretched_height = scene_geometry_rect(item).height()

    view.set_text_of(item, "Hello Hello", STYLE)

    # Twice the text, still stretched 2x horizontally; same height.
    plain = build_text_path("Hello Hello", STYLE.font(), QPointF(0, 0)).boundingRect()
    assert scene_geometry_rect(item).width() == pytest.approx(plain.width() * 2, rel=0.01)
    assert scene_geometry_rect(item).height() == pytest.approx(stretched_height, rel=0.01)
    assert scene_geometry_rect(item).left() == pytest.approx(rect.left(), abs=0.01)


def test_rotated_text_stays_rotated_when_edited(qapp):
    scene, view = _view()
    item = _add(view, "Hello")
    view.rotate_selection(90)
    (item,) = scene.shape_items()
    assert isinstance(item, TextShapeItem)  # rotating doesn't turn it into a plain path

    view.set_text_of(item, "Hello Hello Hello", STYLE)

    rect = scene_geometry_rect(item)
    assert rect.height() > rect.width() * 3  # runs downwards: still rotated


def test_flipped_text_stays_flipped_when_edited(qapp):
    scene, view = _view()
    item = _add(view, "L")
    view.flip_selection(horizontal=True)
    (item,) = scene.shape_items()
    view.set_text_of(item, "LL", STYLE)

    # Mirrored: the original first glyph's flat bottom-left corner of "L"
    # is now on the right, so the outline is right-heavy at the bottom.
    rect = scene_geometry_rect(item)
    path = item.mapToScene(item.path())
    probe_y = rect.bottom() - 1
    assert path.contains(QPointF(rect.right() - 1, probe_y))


def test_multiline_text_stacks_lines(qapp):
    scene, view = _view()
    single = _add(view, "Hello")
    double = _add(view, "Hello\nWorld", QPointF(20, 120))

    ratio = scene_geometry_rect(double).height() / scene_geometry_rect(single).height()
    assert ratio > 1.8


def test_clone_keeps_text_editable(qapp):
    scene, view = _view()
    item = _add(view)
    clone = clone_shape_item(item)

    assert isinstance(clone, TextShapeItem) and clone.text == "Hello"
    assert clone.text_transform == item.text_transform


def test_duplicate_keeps_text(qapp):
    scene, view = _view()
    _add(view)
    view.duplicate_selection()

    texts = [item for item in scene.shape_items() if isinstance(item, TextShapeItem)]
    assert len(texts) == 2


def test_convert_to_outlines(qapp):
    scene, view = _view()
    item = _add(view)
    outline = item.mapToScene(item.path())

    assert view.convert_text_to_outlines() == 1

    (converted,) = scene.shape_items()
    assert type(converted) is PathShapeItem
    assert converted.isSelected()
    assert converted.mapToScene(converted.path()).boundingRect() == outline.boundingRect()
    view.history.stack.undo()
    assert isinstance(scene.shape_items()[0], TextShapeItem)


def test_node_editing_converts_text_to_a_plain_path(qapp):
    scene, view = _view()
    item = _add(view, "I", QPointF(50, 80))
    rect = scene_geometry_rect(item)
    view.set_tool(Tool.NODE)
    QTest.mouseClick(view.viewport(), Qt.MouseButton.LeftButton, pos=view.mapFromScene(rect.center()))
    assert view.node_tool.target is item
    corner = view.node_tool.model.node(view.node_tool.model.refs()[0]).anchor
    start = view.mapFromScene(item.mapToScene(corner))
    viewport = view.viewport()
    QTest.mousePress(viewport, Qt.MouseButton.LeftButton, pos=start)
    QTest.mouseMove(viewport, start + QPoint(15, 15))
    QTest.mouseRelease(viewport, Qt.MouseButton.LeftButton, pos=start + QPoint(15, 15))

    (edited,) = scene.shape_items()
    assert type(edited) is PathShapeItem


def test_svg_round_trip_keeps_text_editable(qapp, tmp_path):
    scene, view = _view()
    item = view.add_text_item(QPointF(30, 70), 'Say "hi" & <bye>\nline two', TextStyle("Sans", 12.0, bold=True))
    view.rotate_selection(90)
    (item,) = scene.shape_items()
    view.move_selection(5, 7)
    saved_outline = item.mapToScene(item.path()).boundingRect()
    file_path = str(tmp_path / "text.svg")

    save_svg(file_path, scene)
    loaded_scene = CanvasScene()
    load_svg(file_path, loaded_scene)

    (loaded,) = loaded_scene.shape_items()
    assert isinstance(loaded, TextShapeItem)
    assert loaded.text == 'Say "hi" & <bye>\nline two'
    assert loaded.style == TextStyle("Sans", 12.0, bold=True)
    bounds = loaded.mapToScene(loaded.path()).boundingRect()
    for a, b in ((bounds.left(), saved_outline.left()), (bounds.bottom(), saved_outline.bottom())):
        assert a == pytest.approx(b, abs=1e-3)

    # And editing the loaded text keeps the rotation and position.
    loaded.set_text('Say "hi" & <bye>\nline two', loaded.style)
    rebuilt = loaded.mapToScene(loaded.path()).boundingRect()
    assert rebuilt.left() == pytest.approx(saved_outline.left(), abs=1e-3)
    assert rebuilt.height() == pytest.approx(saved_outline.height(), abs=1e-3)


def test_double_click_with_select_tool_opens_the_editor(qapp, monkeypatch):
    scene, view = _view()
    item = _add(view, "Edit me")
    calls = []

    def fake_dialog(parent=None, text="", style=None):
        calls.append((text, style))
        return "Edited", style

    monkeypatch.setattr(TextInputDialog, "get_text_and_style", staticmethod(fake_dialog))
    centre = view.mapFromScene(scene_geometry_rect(item).center())
    QTest.mouseClick(view.viewport(), Qt.MouseButton.LeftButton, pos=centre)
    QTest.mouseDClick(view.viewport(), Qt.MouseButton.LeftButton, pos=centre)

    assert calls == [("Edit me", STYLE)]
    assert scene.shape_items()[0].text == "Edited"


def test_text_tool_click_on_text_edits_it(qapp, monkeypatch):
    scene, view = _view()
    item = _add(view, "Old")
    monkeypatch.setattr(
        TextInputDialog, "get_text_and_style", staticmethod(lambda parent=None, text="", style=None: ("New", style))
    )
    view.set_tool(Tool.TEXT)
    QTest.mouseClick(
        view.viewport(), Qt.MouseButton.LeftButton, pos=view.mapFromScene(scene_geometry_rect(item).center())
    )

    assert [i.text for i in scene.shape_items()] == ["New"]


def test_new_text_starts_in_the_last_used_style(qapp, monkeypatch):
    scene, view = _view()
    _add(view)
    seen = []
    monkeypatch.setattr(
        TextInputDialog,
        "get_text_and_style",
        staticmethod(lambda parent=None, text="", style=None: seen.append(style)),
    )
    view.set_tool(Tool.TEXT)
    QTest.mouseClick(view.viewport(), Qt.MouseButton.LeftButton, pos=view.mapFromScene(QPointF(150, 180)))

    assert seen == [STYLE]


def test_dialog_round_trips_its_values(qapp):
    style = TextStyle("Sans", 33.0, bold=True, italic=True)
    dialog = TextInputDialog(None, "two\nlines", style)

    assert dialog.text_value() == "two\nlines"
    value = dialog.style_value()
    assert value.height_mm == 33.0 and value.bold and value.italic
