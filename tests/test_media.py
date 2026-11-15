from PySide6.QtCore import QRectF

from silhouette_studio_libre.app.main_window import MainWindow
from silhouette_studio_libre.canvas.line_type import LineType
from silhouette_studio_libre.canvas.mat import (
    DEFAULT_MAT_TITLE,
    MAT_SIZES_MM,
    ROLL_MAX_WIDTH_MM,
    MediaType,
    describe_media,
)
from silhouette_studio_libre.canvas.scene import CanvasScene
from silhouette_studio_libre.canvas.svg_io import load_svg, save_svg


def test_describe_media_matches_known_mat_presets():
    for name, (width, height) in MAT_SIZES_MM.items():
        assert describe_media(width, height) == name


def test_describe_media_labels_roll_vs_custom():
    assert describe_media(305.0, 1000.0).startswith("Roll")
    assert describe_media(305.0, 1000.0) == "Roll · 305 × 1000 mm"
    assert describe_media(500.0, 500.0).startswith("Custom")


def test_media_dock_defaults_to_mat(qapp):
    window = MainWindow()
    assert window.media_type_combo.currentData() == MediaType.MAT
    assert window.scene.mat.size_mm() == MAT_SIZES_MM[DEFAULT_MAT_TITLE]


def test_switching_to_roll_resizes_mat_and_caps_width(qapp):
    window = MainWindow()

    assert window.roll_width_spin.maximum() == ROLL_MAX_WIDTH_MM

    window.media_type_combo.setCurrentIndex(1)  # Roll
    window.roll_width_spin.setValue(ROLL_MAX_WIDTH_MM)
    window.roll_length_spin.setValue(500.0)

    assert window.scene.mat.size_mm() == (ROLL_MAX_WIDTH_MM, 500.0)

    # a value above the hardware limit must be clamped, not accepted
    window.roll_width_spin.setValue(ROLL_MAX_WIDTH_MM + 50.0)
    assert window.roll_width_spin.value() == ROLL_MAX_WIDTH_MM


def test_svg_round_trip_preserves_roll_size(qapp, tmp_path):
    scene = CanvasScene()
    scene.mat.set_size_mm(305.0, 1000.0)
    scene.mat.set_title(describe_media(305.0, 1000.0))
    scene.add_rect(QRectF(0, 0, 20, 20), LineType.CUT)

    out_file = tmp_path / "roll_project.svg"
    save_svg(str(out_file), scene)

    reloaded = CanvasScene()
    load_svg(str(out_file), reloaded)

    assert reloaded.mat.size_mm() == (305.0, 1000.0)


def test_opening_roll_project_syncs_media_dock(qapp, tmp_path):
    source = CanvasScene()
    source.mat.set_size_mm(305.0, 750.0)
    out_file = tmp_path / "roll_project.svg"
    save_svg(str(out_file), source)

    window = MainWindow()
    from silhouette_studio_libre.project.io import open_project

    open_project(str(out_file), window.scene)
    window._sync_media_controls_from_scene()

    assert window.media_type_combo.currentData() == MediaType.ROLL
    assert window.roll_width_spin.value() == 305.0
    assert window.roll_length_spin.value() == 750.0
