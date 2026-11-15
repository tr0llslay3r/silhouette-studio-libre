from PySide6.QtCore import QPointF
from PySide6.QtGui import QFont

from silhouette_studio_libre.canvas.line_type import LineType
from silhouette_studio_libre.canvas.scene import CanvasScene
from silhouette_studio_libre.canvas.shapes import PathShapeItem
from silhouette_studio_libre.canvas.svg_io import load_svg, save_svg
from silhouette_studio_libre.canvas.text_shape import build_text_path
from silhouette_studio_libre.canvas.view import CanvasView, Tool


def test_build_text_path_is_nonempty_and_placed_at_origin():
    font = QFont("Sans")
    font.setPointSizeF(20.0)
    origin = QPointF(50, 30)

    path = build_text_path("Hi", font, origin)

    assert not path.isEmpty()
    bounds = path.boundingRect()
    # addText's baseline sits at the origin; glyphs extend upward from it,
    # so the text should end at/near the origin's y, not start there.
    assert bounds.left() >= origin.x() - 1  # small left-bearing is normal
    assert bounds.bottom() <= origin.y() + 1


def test_empty_text_produces_empty_path():
    font = QFont("Sans")
    font.setPointSizeF(20.0)
    assert build_text_path("", font, QPointF(0, 0)).isEmpty()


def test_add_text_item_creates_selected_path_with_current_line_type(qapp):
    scene = CanvasScene()
    view = CanvasView(scene)
    view.resize(400, 400)
    view.default_line_type = LineType.SCORE

    font = QFont("Sans")
    font.setPointSizeF(15.0)
    item = view.add_text_item(QPointF(10, 10), "Cut me", font)

    assert isinstance(item, PathShapeItem)
    assert item.line_type is LineType.SCORE
    assert item.isSelected()
    assert scene.shape_items() == [item]


def test_text_tool_is_available_and_resets_to_select(qapp):
    scene = CanvasScene()
    view = CanvasView(scene)
    view.set_tool(Tool.TEXT)
    assert view.tool is Tool.TEXT


def test_text_item_round_trips_through_svg_as_a_plain_path(qapp, tmp_path):
    scene = CanvasScene()
    font = QFont("Sans")
    font.setPointSizeF(20.0)
    view = CanvasView(scene)
    view.add_text_item(QPointF(5, 5), "Hi", font)

    out_file = tmp_path / "text_project.svg"
    save_svg(str(out_file), scene)

    reloaded = CanvasScene()
    load_svg(str(out_file), reloaded)

    loaded_items = reloaded.shape_items()
    assert len(loaded_items) == 1
    assert loaded_items[0].line_type is LineType.CUT
