from PySide6.QtCore import QRectF
from PySide6.QtGui import QColor

from silhouette_studio_libre.app.color_button import ColorButton
from silhouette_studio_libre.app.main_window import MainWindow
from silhouette_studio_libre.canvas.line_type import LINE_TYPE_DASH_STYLES, LineType
from silhouette_studio_libre.canvas.mat import DEFAULT_MATERIAL_COLOR
from silhouette_studio_libre.canvas.scene import CanvasScene
from silhouette_studio_libre.canvas.shapes import DEFAULT_FILL_COLOR, DEFAULT_LINE_COLOR, clone_shape_item
from silhouette_studio_libre.canvas.svg_io import load_svg, save_svg


def test_shape_defaults_to_black_line_and_no_fill():
    scene = CanvasScene()
    item = scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    assert item.line_color == DEFAULT_LINE_COLOR
    assert item.fill_color.alpha() == 0


def test_line_type_no_longer_drives_pen_color_but_drives_dash_style(qapp):
    scene = CanvasScene()
    item = scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    item.line_color = QColor("blue")

    item.line_type = LineType.SCORE

    # color is untouched by a line-type change...
    assert item.pen().color() == QColor("blue")
    # ...but the dash pattern reflects the type
    assert item.pen().style() == LINE_TYPE_DASH_STYLES[LineType.SCORE]


def test_fill_color_renders_as_brush(qapp):
    scene = CanvasScene()
    item = scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    red = QColor(255, 0, 0, 255)

    item.fill_color = red

    assert item.brush().color() == red


def test_set_fill_and_line_color_for_selection(qapp):
    scene = CanvasScene()
    a = scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    b = scene.add_ellipse(QRectF(20, 0, 10, 10), LineType.CUT)
    a.setSelected(True)
    b.setSelected(True)

    scene.set_fill_color_for_selection(QColor("green"))
    scene.set_line_color_for_selection(QColor("yellow"))

    assert a.fill_color == QColor("green")
    assert b.fill_color == QColor("green")
    assert a.line_color == QColor("yellow")
    assert b.line_color == QColor("yellow")


def test_clone_shape_item_preserves_colors():
    scene = CanvasScene()
    item = scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    item.fill_color = QColor("pink")
    item.line_color = QColor("purple")

    clone = clone_shape_item(item)

    assert clone.fill_color == QColor("pink")
    assert clone.line_color == QColor("purple")


def test_svg_round_trip_preserves_fill_and_line_color(qapp, tmp_path):
    scene = CanvasScene()
    item = scene.add_rect(QRectF(0, 0, 10, 10), LineType.SCORE)
    item.fill_color = QColor(0, 128, 255, 255)
    item.line_color = QColor(10, 20, 30, 255)

    out_file = tmp_path / "colored.svg"
    save_svg(str(out_file), scene)

    reloaded = CanvasScene()
    load_svg(str(out_file), reloaded)

    loaded_item = reloaded.shape_items()[0]
    assert loaded_item.fill_color == QColor(0, 128, 255, 255)
    assert loaded_item.line_color == QColor(10, 20, 30, 255)
    assert loaded_item.line_type is LineType.SCORE


def test_svg_round_trip_preserves_semi_transparent_fill(qapp, tmp_path):
    scene = CanvasScene()
    item = scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    item.fill_color = QColor(255, 0, 0, 128)

    out_file = tmp_path / "translucent.svg"
    save_svg(str(out_file), scene)

    reloaded = CanvasScene()
    load_svg(str(out_file), reloaded)

    loaded_color = reloaded.shape_items()[0].fill_color
    assert loaded_color.red() == 255
    assert abs(loaded_color.alpha() - 128) <= 1  # float round-trip via alphaF()


def test_old_project_without_color_attrs_falls_back_to_defaults(qapp, tmp_path):
    """A file saved before this feature existed (fill="none" stroke="black",
    no opacity attrs) must still open with sane colors."""
    legacy_svg = tmp_path / "legacy.svg"
    legacy_svg.write_text(
        '<?xml version="1.0" encoding="UTF-8"?>\n'
        '<svg xmlns="http://www.w3.org/2000/svg" width="50.000" height="50.000" '
        'viewBox="0 0 50.000 50.000">\n'
        '  <path d="M 0 0 L 10 10" fill="none" stroke="black" data-ssl-line-type="cut" />\n'
        "</svg>",
        encoding="utf-8",
    )
    scene = CanvasScene()
    load_svg(str(legacy_svg), scene)

    item = scene.shape_items()[0]
    assert item.line_color == DEFAULT_LINE_COLOR
    assert item.fill_color.alpha() == 0


def test_mat_material_color_defaults_white_and_is_settable(qapp):
    scene = CanvasScene()
    assert scene.mat.material_color() == DEFAULT_MATERIAL_COLOR

    scene.mat.set_material_color(QColor("black"))
    assert scene.mat.material_color() == QColor("black")


def test_svg_round_trip_preserves_material_color(qapp, tmp_path):
    scene = CanvasScene()
    scene.mat.set_material_color(QColor("#112233"))

    out_file = tmp_path / "material.svg"
    save_svg(str(out_file), scene)

    reloaded = CanvasScene()
    load_svg(str(out_file), reloaded)

    assert reloaded.mat.material_color() == QColor("#112233")


def test_color_button_tracks_set_color_without_emitting_signal(qapp):
    button = ColorButton(QColor("red"))
    received = []
    button.colorChanged.connect(received.append)

    button.set_color(QColor("blue"))

    assert button.color() == QColor("blue")
    assert received == []  # programmatic set_color must not re-trigger the signal


def test_toolbar_fill_line_color_pickers_apply_to_selection(qapp):
    window = MainWindow()
    item = window.scene.add_rect(QRectF(0, 0, 10, 10), LineType.CUT)
    item.setSelected(True)

    window.fill_color_button.colorChanged.emit(QColor("orange"))
    window.line_color_button.colorChanged.emit(QColor("teal"))

    assert item.fill_color == QColor("orange")
    assert item.line_color == QColor("teal")


def test_selecting_a_shape_syncs_toolbar_controls(qapp):
    window = MainWindow()
    item = window.scene.add_rect(QRectF(0, 0, 10, 10), LineType.SCORE)
    item.fill_color = QColor("orange")
    item.line_color = QColor("teal")

    item.setSelected(True)

    assert window.fill_color_button.color() == QColor("orange")
    assert window.line_color_button.color() == QColor("teal")
    # LineType is a (str, Enum): PySide6's QVariant marshaling of combo
    # itemData can hand back a plain str rather than the enum singleton,
    # so compare by value (which is the whole point of the str mixin),
    # not by identity.
    assert window.line_type_combo.currentData() == LineType.SCORE


def test_deselecting_shows_defaults_for_new_shapes_again(qapp):
    window = MainWindow()
    item = window.scene.add_rect(QRectF(0, 0, 10, 10), LineType.SCORE)
    item.fill_color = QColor("magenta")
    item.setSelected(True)
    assert window.fill_color_button.color() == QColor("magenta")

    window.scene.clearSelection()

    assert window.fill_color_button.color() == window.view.default_fill_color
    assert window.line_type_combo.currentData() == window.view.default_line_type


def test_material_color_picker_applies_to_mat(qapp):
    window = MainWindow()
    window.material_color_button.colorChanged.emit(QColor("black"))
    assert window.scene.mat.material_color() == QColor("black")
