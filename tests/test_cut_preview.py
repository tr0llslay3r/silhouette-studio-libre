import pytest
from PySide6.QtCore import QPointF, QRectF

from silhouette_studio_libre.app.cut_preview_dialog import CutPreviewDialog, _Timeline, format_duration
from silhouette_studio_libre.canvas.line_type import LineType
from silhouette_studio_libre.canvas.scene import CanvasScene
from silhouette_studio_libre.cutting.plan import plan_cut
from silhouette_studio_libre.materials.presets import MaterialPreset

PRESETS = [MaterialPreset("Fast", speed=10, passes=1), MaterialPreset("Slow felt", speed=2, passes=2)]


def _scene():
    scene = CanvasScene()
    scene.add_rect(QRectF(10, 10, 40, 40))
    scene.add_rect(QRectF(20, 20, 10, 10))
    scene.add_rect(QRectF(100, 10, 30, 10), LineType.SCORE)
    return scene


def test_format_duration():
    assert format_duration(42.4) == "42 s"
    assert format_duration(125) == "2:05 min"
    assert format_duration(3725) == "1:02:05 h"


def test_timeline_covers_the_whole_job(qapp):
    scene = _scene()  # kept alive: the scene owns the shapes
    plan = plan_cut(scene.shape_items())
    timeline = _Timeline(plan)

    assert timeline.total == pytest.approx(plan.cut_length + plan.travel_length)
    index, partial, position = timeline.locate(0)
    assert position == QPointF(0, 0)
    *_, end = timeline.locate(timeline.total)
    assert end == QPointF(0, 0)  # back home


def test_timeline_position_mid_stroke(qapp):
    scene = CanvasScene()
    scene.add_rect(QRectF(30, 40, 10, 10))  # travel 50 mm to (30, 40) first
    timeline = _Timeline(plan_cut(scene.shape_items()))

    index, partial, position = timeline.locate(55)  # 5 mm into the square

    assert timeline.moves[index][0] == "stroke"
    assert position == QPointF(35, 40)
    assert partial[-1] == (35, 40)


def test_dialog_summary_and_material(qapp):
    dialog = CutPreviewDialog(_scene(), PRESETS, 0)

    text = dialog.summary_label.text()
    assert "<b>3</b> paths" in text
    fast = dialog.estimated_seconds()
    dialog.material_combo.setCurrentIndex(1)
    assert dialog.estimated_seconds() > fast * 5  # 5x slower and twice the passes
    assert "2 passes" in dialog.summary_label.text()


def test_playback_runs_to_the_end_and_draws_everything(qapp):
    dialog = CutPreviewDialog(_scene(), PRESETS, 0)
    dialog.seek(dialog.timeline.total)

    cut = dialog.done_items[LineType.CUT].path()
    score = dialog.done_items[LineType.SCORE].path()
    assert cut.boundingRect() == QRectF(10, 10, 40, 40)
    assert score.boundingRect() == QRectF(100, 10, 30, 10)
    assert dialog.knife.pos() == QPointF(0, 0)
    assert dialog.position_label.text().startswith("Path 3 of 3")


def test_scrubbing_back_undraws(qapp):
    dialog = CutPreviewDialog(_scene(), PRESETS, 0)
    dialog.seek(dialog.timeline.total)
    dialog.seek(0)

    assert all(item.path().isEmpty() for item in dialog.done_items.values())
    assert dialog.slider.value() == 0


def test_play_advances(qapp):
    dialog = CutPreviewDialog(_scene(), PRESETS, 0)
    dialog.toggle_play()
    dialog._tick()
    dialog._tick()
    assert dialog.distance > 0
    dialog.pause()
    assert not dialog.timer.isActive()


def test_order_markers_for_each_path(qapp):
    dialog = CutPreviewDialog(_scene(), PRESETS, 0)
    labels = sorted(marker.text() for marker in dialog.order_markers if hasattr(marker, "text"))
    assert labels == ["1", "2", "3"]
    dialog.numbers_check.setChecked(False)
    assert not any(marker.isVisible() for marker in dialog.order_markers)


def test_warns_about_paths_off_the_media(qapp):
    scene = _scene()
    scene.add_rect(QRectF(290, 10, 40, 10))
    dialog = CutPreviewDialog(scene, PRESETS, 0)

    assert "1 path extends beyond" in dialog.summary_label.text()
    assert dialog.view.frame_rect.right() >= 330  # shown, not cropped away


def test_nothing_to_cut(qapp):
    scene = CanvasScene()
    scene.add_rect(QRectF(10, 10, 10, 10), LineType.NO_CUT)
    dialog = CutPreviewDialog(scene, PRESETS, 0)

    assert "Nothing to cut" in dialog.summary_label.text()
    assert not dialog.play_button.isEnabled()


def test_main_window_opens_the_preview(qapp, monkeypatch):
    from silhouette_studio_libre.app.main_window import MainWindow

    shown = []
    monkeypatch.setattr(CutPreviewDialog, "exec", lambda self: shown.append(self) or 0)
    window = MainWindow()
    window.scene.add_rect(QRectF(10, 10, 20, 20))
    window.cut_preview_action.trigger()

    assert len(shown) == 1 and len(shown[0].plan.strokes) == 1
    window._mark_saved()
    window.close()
