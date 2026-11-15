import random

import ezdxf
import pytest
from PySide6.QtCore import QPointF, QRectF

from silhouette_studio_libre.canvas.dxf_io import DxfReadError, read_dxf


def _save(tmp_path, build, units=4, name="drawing.dxf"):
    doc = ezdxf.new()
    doc.header["$INSUNITS"] = units
    build(doc, doc.modelspace())
    path = tmp_path / name
    doc.saveas(path)
    return str(path)


def _close(a: QRectF, b: QRectF, tolerance=0.01) -> bool:
    return all(abs(p - q) < tolerance for p, q in zip(
        (a.x(), a.y(), a.width(), a.height()), (b.x(), b.y(), b.width(), b.height())
    ))


def _rect_lines(msp, x, y, w, h, shuffle=False):
    corners = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
    segments = [(corners[i], corners[(i + 1) % 4]) for i in range(4)]
    if shuffle:  # random order and random direction, as CAD exports often are
        random.Random(1).shuffle(segments)
        segments = [s if i % 2 else (s[1], s[0]) for i, s in enumerate(segments)]
    for a, b in segments:
        msp.add_line(a, b)


def test_four_loose_lines_become_one_closed_rectangle(tmp_path):
    drawing = read_dxf(_save(tmp_path, lambda doc, msp: _rect_lines(msp, 0, 0, 40, 30, shuffle=True)))

    (path,) = drawing.paths
    assert _close(path.boundingRect(), QRectF(0, -30, 40, 30))  # y flipped
    assert path.contains(QPointF(20, -15))  # closed, so it has an inside


def test_units_are_converted_to_mm(tmp_path):
    def build(doc, msp):
        msp.add_lwpolyline([(0, 0), (2, 0), (2, 1), (0, 1)], close=True)

    assert _close(read_dxf(_save(tmp_path, build, units=5)).paths[0].boundingRect(), QRectF(0, -10, 20, 10))  # cm
    inches = read_dxf(_save(tmp_path, build, units=1, name="in.dxf"))
    assert abs(inches.paths[0].boundingRect().width() - 50.8) < 0.01
    assert inches.unit_name == "inches"


def test_missing_units_are_assumed_mm(tmp_path):
    def build(doc, msp):
        msp.add_circle((0, 0), 5)

    drawing = read_dxf(_save(tmp_path, build, units=0))
    assert "assumed mm" in drawing.unit_name
    assert abs(drawing.paths[0].boundingRect().width() - 10) < 0.01


def test_y_axis_is_flipped_so_layout_isnt_mirrored(tmp_path):
    def build(doc, msp):
        msp.add_circle((0, 0), 2)  # bottom in CAD
        msp.add_circle((0, 50), 2)  # top in CAD

    centers = sorted(path.boundingRect().center().y() for path in read_dxf(_save(tmp_path, build)).paths)
    assert centers == pytest.approx([-50, 0], abs=0.01)  # the "top" one is now the smaller y


def test_curves_stay_curves(tmp_path):
    def build(doc, msp):
        msp.add_lwpolyline([(0, 0, 0, 0, 1), (10, 0)], format="xyseb")  # bulge: half circle
        msp.add_circle((30, 0), 5)
        msp.add_spline([(50, 0), (52, 4), (54, 0), (56, 4)])

    for path in read_dxf(_save(tmp_path, build)).paths:
        kinds = {path.elementAt(i).type.name for i in range(path.elementCount())}
        assert "CurveToElement" in kinds


def test_nested_outlines_become_one_shape_with_a_hole(tmp_path):
    def build(doc, msp):
        msp.add_lwpolyline([(0, 0), (40, 0), (40, 40), (0, 40)], close=True)
        msp.add_circle((20, 20), 5)
        msp.add_circle((80, 20), 5)  # separate, not nested

    drawing = read_dxf(_save(tmp_path, build))

    assert len(drawing.paths) == 2
    (plate,) = [path for path in drawing.paths if path.boundingRect().width() > 30]
    assert plate.contains(QPointF(5, -5))
    assert not plate.contains(QPointF(20, -20))  # drill hole


def test_open_chains_stay_open_and_separate(tmp_path):
    def build(doc, msp):
        msp.add_line((0, 0), (10, 0))
        msp.add_line((10, 0), (10, 10))  # joined with the first: an L
        msp.add_line((50, 50), (60, 50))  # unrelated

    paths = read_dxf(_save(tmp_path, build)).paths
    assert len(paths) == 2
    widths = sorted(round(path.boundingRect().width()) for path in paths)
    assert widths == [10, 10]
    l_shape = max(paths, key=lambda path: path.elementCount())
    assert l_shape.elementCount() == 3  # moveTo + two lines, no closing segment


def test_block_references_are_exploded_at_their_insertion_point(tmp_path):
    def build(doc, msp):
        block = doc.blocks.new("SQUARE")
        block.add_lwpolyline([(0, 0), (5, 0), (5, 5), (0, 5)], close=True)
        msp.add_blockref("SQUARE", (100, 0))
        msp.add_blockref("SQUARE", (200, 0))

    lefts = sorted(round(path.boundingRect().left()) for path in read_dxf(_save(tmp_path, build)).paths)
    assert lefts == [100, 200]


def test_text_and_other_non_geometry_is_skipped_and_counted(tmp_path):
    def build(doc, msp):
        msp.add_circle((0, 0), 5)
        msp.add_text("label")
        msp.add_text("another")
        msp.add_point((3, 3))

    drawing = read_dxf(_save(tmp_path, build))
    assert len(drawing.paths) == 1
    assert drawing.skipped["TEXT"] == 2
    assert drawing.skipped["POINT"] == 1


def test_hatch_boundaries_are_imported(tmp_path):
    def build(doc, msp):
        hatch = msp.add_hatch()
        hatch.paths.add_polyline_path([(0, 0), (10, 0), (10, 10), (0, 10)], is_closed=True)

    (path,) = read_dxf(_save(tmp_path, build)).paths
    assert _close(path.boundingRect(), QRectF(0, -10, 10, 10))


def test_many_loose_lines_join_quickly(tmp_path):
    import time

    def build(doc, msp):
        for i in range(400):
            _rect_lines(msp, (i % 20) * 10, (i // 20) * 10, 5, 5, shuffle=True)

    file_path = _save(tmp_path, build)
    started = time.perf_counter()
    drawing = read_dxf(file_path)
    assert len(drawing.paths) == 400  # 1600 lines -> 400 closed squares
    assert time.perf_counter() - started < 5


def test_garbage_file_raises_a_clear_error(tmp_path):
    bogus = tmp_path / "bogus.dxf"
    bogus.write_text("this is not a dxf")
    with pytest.raises(DxfReadError):
        read_dxf(str(bogus))


# -- importing into the app --------------------------------------------------------


def test_import_keeps_exact_size_centers_and_groups(qapp, tmp_path):
    from silhouette_studio_libre.app.main_window import MainWindow
    from silhouette_studio_libre.canvas.shapes import scene_geometry_rect
    from silhouette_studio_libre.canvas.transforms import group_scene_rect

    def build(doc, msp):
        _rect_lines(msp, 0, 0, 40, 30)
        msp.add_circle((60, 15), 10)

    window = MainWindow()
    assert window.import_dxf_file(_save(tmp_path, build))

    items = window.scene.shape_items()
    assert len(items) == 2
    bounds = group_scene_rect(items)
    assert abs(bounds.width() - 70) < 0.01 and abs(bounds.height() - 30) < 0.01  # 1:1, not scaled
    mat_width, mat_height = window.scene.mat.size_mm()
    assert abs(bounds.center().x() - mat_width / 2) < 0.01

    window.scene.clearSelection()
    items[0].setSelected(True)
    assert all(item.isSelected() for item in items)  # grouped
    rect = min(items, key=lambda item: scene_geometry_rect(item).x())
    assert abs(scene_geometry_rect(rect).width() - 40) < 0.01


def test_import_reports_units_and_skipped_entities(qapp, tmp_path):
    from silhouette_studio_libre.app.main_window import MainWindow

    def build(doc, msp):
        msp.add_circle((0, 0), 5)
        msp.add_text("label")

    window = MainWindow()
    window.import_dxf_file(_save(tmp_path, build, units=5))

    message = window.statusBar().currentMessage()
    assert "units: cm" in message and "1× TEXT" in message


def test_oversized_drawing_is_not_scaled_but_warned_about(qapp, tmp_path):
    from silhouette_studio_libre.app.main_window import MainWindow
    from silhouette_studio_libre.canvas.transforms import group_scene_rect

    def build(doc, msp):
        msp.add_lwpolyline([(0, 0), (500, 0), (500, 100), (0, 100)], close=True)

    window = MainWindow()
    window.import_dxf_file(_save(tmp_path, build))

    assert abs(group_scene_rect(window.scene.shape_items()).width() - 500) < 0.01
    assert "larger than the mat" in window.statusBar().currentMessage()


def test_import_is_undoable(qapp, tmp_path):
    from silhouette_studio_libre.app.main_window import MainWindow

    window = MainWindow()
    window.import_dxf_file(_save(tmp_path, lambda doc, msp: msp.add_circle((0, 0), 5)))
    window.view.history.stack.undo()
    assert window.scene.shape_items() == []


def test_unreadable_or_empty_dxf_is_reported(qapp, tmp_path, monkeypatch):
    from PySide6.QtWidgets import QMessageBox

    from silhouette_studio_libre.app.main_window import MainWindow

    warnings = []
    monkeypatch.setattr(QMessageBox, "warning", lambda *args: warnings.append(args))
    bogus = tmp_path / "bogus.dxf"
    bogus.write_text("nope")
    window = MainWindow()

    assert not window.import_dxf_file(str(bogus))
    assert warnings

    only_text = _save(tmp_path, lambda doc, msp: msp.add_text("just text"), name="text.dxf")
    assert not window.import_dxf_file(only_text)
    assert "no cuttable geometry" in window.statusBar().currentMessage()
