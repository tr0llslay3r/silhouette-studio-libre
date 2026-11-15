from PySide6.QtCore import QPointF, QRectF, Qt
from PySide6.QtGui import QColor, QImage, QPainter

from silhouette_studio_libre.canvas.tracing import (
    TraceOptions,
    has_transparency,
    image_size_mm,
    trace_image,
)


def _image(width=200, height=200, background=Qt.GlobalColor.transparent, fmt=QImage.Format.Format_ARGB32):
    image = QImage(width, height, fmt)
    image.fill(background)
    return image


def _paint(image: QImage, draw) -> QImage:
    painter = QPainter(image)
    painter.setRenderHint(QPainter.RenderHint.Antialiasing)
    painter.setPen(Qt.PenStyle.NoPen)
    draw(painter)
    painter.end()
    return image


def _circle_png():
    """An opaque red disc on a transparent background."""
    def draw(painter):
        painter.setBrush(QColor("red"))
        painter.drawEllipse(QRectF(50, 50, 100, 100))
    return _paint(_image(), draw)


def test_transparency_is_detected_only_when_actually_used():
    assert has_transparency(_circle_png())
    opaque_with_alpha_channel = _image(background=Qt.GlobalColor.white)
    assert not has_transparency(opaque_with_alpha_channel)
    assert not has_transparency(_image(background=Qt.GlobalColor.white, fmt=QImage.Format.Format_RGB32))


def test_png_transparency_traces_the_visible_shape():
    path = trace_image(_circle_png(), TraceOptions())

    assert path.contains(QPointF(100, 100))
    assert not path.contains(QPointF(10, 10))  # transparent corner
    bounds = path.boundingRect()
    assert abs(bounds.left() - 50) < 1.5 and abs(bounds.right() - 150) < 1.5


def test_trace_is_smooth_curves_not_pixel_steps():
    path = trace_image(_circle_png(), TraceOptions())
    curve_elements = sum(1 for i in range(path.elementCount()) if path.elementAt(i).type.name == "CurveToElement")
    assert curve_elements >= 4
    assert path.elementCount() < 100  # a staircase outline would have hundreds of points


def test_image_without_transparency_traces_dark_areas():
    def draw(painter):
        painter.setBrush(QColor("black"))
        painter.drawRect(QRectF(40, 60, 80, 50))
    image = _paint(_image(background=Qt.GlobalColor.white, fmt=QImage.Format.Format_RGB32), draw)

    path = trace_image(image, TraceOptions())

    assert path.contains(QPointF(80, 85))
    assert not path.contains(QPointF(10, 10))
    assert abs(path.boundingRect().width() - 80) < 1.5


def test_invert_traces_the_light_areas():
    def draw(painter):
        painter.setBrush(QColor("black"))
        painter.drawRect(QRectF(40, 60, 80, 50))
    image = _paint(_image(background=Qt.GlobalColor.white, fmt=QImage.Format.Format_RGB32), draw)

    path = trace_image(image, TraceOptions(invert=True))

    assert path.contains(QPointF(10, 10))
    assert not path.contains(QPointF(80, 85))


def test_holes_are_kept_unless_outer_edge_only():
    def draw(painter):
        painter.setBrush(QColor("blue"))
        painter.drawEllipse(QRectF(20, 20, 160, 160))
        painter.setCompositionMode(QPainter.CompositionMode.CompositionMode_Clear)
        painter.drawEllipse(QRectF(70, 70, 60, 60))  # punch a transparent hole
    ring = _paint(_image(), draw)

    full = trace_image(ring, TraceOptions())
    assert full.contains(QPointF(40, 100)) and not full.contains(QPointF(100, 100))

    outer = trace_image(ring, TraceOptions(outer_edge_only=True))
    assert outer.contains(QPointF(100, 100))  # the hole is gone


def test_specks_are_ignored():
    def draw(painter):
        painter.setBrush(QColor("black"))
        painter.drawRect(QRectF(20, 20, 100, 100))
        painter.drawRect(QRectF(170, 170, 2, 2))  # a 4-pixel speck
    image = _paint(_image(), draw)

    assert not trace_image(image, TraceOptions(speck_area_px=10)).boundingRect().contains(QPointF(171, 171))
    assert trace_image(image, TraceOptions(speck_area_px=0)).boundingRect().contains(QPointF(171, 171))


def test_large_images_are_traced_downscaled_but_returned_in_source_pixels():
    def draw(painter):
        painter.setBrush(QColor("red"))
        painter.drawEllipse(QRectF(1000, 1000, 2000, 2000))
    big = _paint(_image(4000, 4000), draw)

    path = trace_image(big, TraceOptions(), max_side=500)

    bounds = path.boundingRect()
    assert abs(bounds.left() - 1000) < 20 and abs(bounds.right() - 3000) < 20


def test_empty_image_gives_empty_path():
    assert trace_image(_image(), TraceOptions()).isEmpty()


def test_size_from_resolution_or_96_dpi_fallback():
    image = _image(300, 150)
    image.setDotsPerMeterX(round(300 / 0.0254))  # 300 dpi
    image.setDotsPerMeterY(round(300 / 0.0254))
    width, height = image_size_mm(image)
    assert abs(width - 25.4) < 0.01 and abs(height - 12.7) < 0.01

    # Qt ignores 0, but files can carry nonsense like 1 dpi -> fall back to 96
    image.setDotsPerMeterX(round(1 / 0.0254))
    width, _ = image_size_mm(image)
    assert abs(width - 300 / 96 * 25.4) < 0.01


def test_pixel_data_survives_after_conversion():
    """Regression: the RGBA array was a view into a temporary converted
    QImage that was freed on return, so masks were built from garbage."""
    from silhouette_studio_libre.canvas.tracing import _rgba

    image = _image(64, 64, background=Qt.GlobalColor.white, fmt=QImage.Format.Format_RGB32)
    arrays = [_rgba(image) for _ in range(20)]  # churn the allocator
    assert all((array == 255).all() for array in arrays)


# -- importing into the app --------------------------------------------------------


def _png_at_dpi(width_px, height_px, dpi):
    def draw(painter):
        painter.setBrush(QColor("red"))
        painter.drawEllipse(QRectF(0, 0, width_px, height_px))
    image = _paint(_image(width_px, height_px), draw)
    image.setDotsPerMeterX(round(dpi / 0.0254))
    image.setDotsPerMeterY(round(dpi / 0.0254))
    return image


def test_import_sizes_from_dpi_and_centers_on_mat(qapp):
    from silhouette_studio_libre.app.main_window import MainWindow
    from silhouette_studio_libre.canvas.shapes import scene_geometry_rect

    window = MainWindow()
    image = _png_at_dpi(300, 150, 254)  # 254 dpi = 10 px/mm -> 30 x 15 mm

    assert window.import_traced_image(image, TraceOptions())

    (item,) = window.scene.shape_items()
    rect = scene_geometry_rect(item)
    assert abs(rect.width() - 30) < 0.3 and abs(rect.height() - 15) < 0.3
    mat_width, mat_height = window.scene.mat.size_mm()
    assert abs(rect.center().x() - mat_width / 2) < 0.01
    assert abs(rect.center().y() - mat_height / 2) < 0.01
    assert item.isSelected()


def test_oversized_import_is_scaled_to_fit_the_mat(qapp):
    from silhouette_studio_libre.app.main_window import MainWindow
    from silhouette_studio_libre.canvas.shapes import scene_geometry_rect

    window = MainWindow()
    image = _png_at_dpi(2000, 1000, 25.4)  # 1 px/mm -> 2000 mm wide, far bigger than the mat

    window.import_traced_image(image, TraceOptions())

    rect = scene_geometry_rect(window.scene.shape_items()[0])
    assert abs(rect.width() - 0.9 * window.scene.mat.size_mm()[0]) < 0.5
    assert "scaled down" in window.statusBar().currentMessage()


def test_import_is_undoable_and_empty_trace_adds_nothing(qapp):
    from silhouette_studio_libre.app.main_window import MainWindow

    window = MainWindow()
    assert not window.import_traced_image(_image(), TraceOptions())  # fully transparent
    assert window.scene.shape_items() == []

    window.import_traced_image(_circle_png(), TraceOptions())
    window.view.history.stack.undo()
    assert window.scene.shape_items() == []


def test_import_from_file_runs_the_dialog(qapp, tmp_path, monkeypatch):
    from silhouette_studio_libre.app import main_window as main_window_module
    from silhouette_studio_libre.app.main_window import MainWindow

    png = tmp_path / "logo.png"
    assert _circle_png().save(str(png))
    seen = []

    def fake_get_options(image, parent=None):
        seen.append(image.size())
        return TraceOptions(outer_edge_only=True)

    monkeypatch.setattr(main_window_module.ImportImageDialog, "get_options", staticmethod(fake_get_options))
    window = MainWindow()

    window._import_image_file(str(png))

    assert seen and len(window.scene.shape_items()) == 1


def test_unreadable_file_warns_instead_of_crashing(qapp, tmp_path, monkeypatch):
    from PySide6.QtWidgets import QMessageBox

    from silhouette_studio_libre.app.main_window import MainWindow

    warnings = []
    monkeypatch.setattr(QMessageBox, "warning", lambda *args: warnings.append(args))
    bogus = tmp_path / "not-an-image.png"
    bogus.write_text("hello")

    MainWindow()._import_image_file(str(bogus))

    assert warnings


def test_dialog_shows_mode_and_disables_ok_when_nothing_to_trace(qapp):
    from PySide6.QtWidgets import QDialogButtonBox

    from silhouette_studio_libre.app.import_image_dialog import ImportImageDialog

    dialog = ImportImageDialog(_circle_png())
    assert "Transparency detected" in dialog.mode_label.text()
    assert not dialog.preview.pixmap().isNull()
    assert dialog.buttons.button(QDialogButtonBox.StandardButton.Ok).isEnabled()

    empty = ImportImageDialog(_image())
    assert not empty.buttons.button(QDialogButtonBox.StandardButton.Ok).isEnabled()

    opaque = ImportImageDialog(_image(background=Qt.GlobalColor.white, fmt=QImage.Format.Format_RGB32))
    assert "No transparency" in opaque.mode_label.text()
    opaque.outer_edge_check.setChecked(True)
    opaque.threshold_slider.setValue(200)
    assert opaque.options() == TraceOptions(threshold=200, outer_edge_only=True)
