import json
import os
import subprocess

import pytest
from PySide6.QtCore import QRectF
from PySide6.QtWidgets import QMessageBox

from silhouette_studio_libre.app.main_window import MainWindow
from silhouette_studio_libre.app.user_data import (
    MAX_RECENT_FILES,
    RecentFiles,
    RecoveryFile,
    config_dir,
    find_orphaned_recoveries,
    state_dir,
)
from silhouette_studio_libre.project.io import save_project


def _dead_pid() -> int:
    process = subprocess.Popen(["true"])
    process.wait()
    return process.pid


def _plant_crash_leftover(directory, original_path, scene_builder) -> str:
    """What a crashed session leaves behind: an autosave named after a
    process that no longer exists."""
    directory.mkdir(parents=True, exist_ok=True)
    project = directory / f"{_dead_pid()}-deadbeef.svg"
    from silhouette_studio_libre.canvas.scene import CanvasScene

    scene = CanvasScene()
    scene_builder(scene)
    save_project(str(project), scene)
    project.with_suffix(".json").write_text(json.dumps({"original_path": original_path, "saved_at": 1_700_000_000}))
    return str(project)


@pytest.fixture
def window(qapp, tmp_path, monkeypatch):
    monkeypatch.setenv("XDG_CONFIG_HOME", str(tmp_path / "config"))
    monkeypatch.setenv("XDG_STATE_HOME", str(tmp_path / "state"))
    win = MainWindow()
    yield win
    win._mark_saved()  # nothing to ask about on close
    win.close()


# -- locations --------------------------------------------------------------------


def test_files_live_under_the_xdg_directories(monkeypatch, tmp_path):
    monkeypatch.setenv("XDG_CONFIG_HOME", str(tmp_path / "c"))
    monkeypatch.setenv("XDG_STATE_HOME", str(tmp_path / "s"))
    assert config_dir() == tmp_path / "c" / "silhouette-studio-libre"
    assert state_dir() == tmp_path / "s" / "silhouette-studio-libre"


def test_tests_never_touch_the_real_home():
    assert "ssl-test-home-" in os.environ["HOME"]


# -- recent files ----------------------------------------------------------------------


def test_recent_files_newest_first_without_duplicates(tmp_path):
    recent = RecentFiles(tmp_path / "recent.json")
    for name in ("a.svg", "b.svg", "a.svg"):
        recent.add(str(tmp_path / name))

    assert recent.entries() == [str(tmp_path / "a.svg"), str(tmp_path / "b.svg")]


def test_recent_files_are_capped(tmp_path):
    recent = RecentFiles(tmp_path / "recent.json")
    for i in range(MAX_RECENT_FILES + 5):
        recent.add(str(tmp_path / f"{i}.svg"))

    entries = recent.entries()
    assert len(entries) == MAX_RECENT_FILES
    assert entries[0].endswith(f"{MAX_RECENT_FILES + 4}.svg")


def test_corrupt_recent_list_is_just_empty(tmp_path):
    path = tmp_path / "recent.json"
    path.write_text("{not json")
    assert RecentFiles(path).entries() == []


def test_saving_and_opening_add_to_recent_files(window, tmp_path):
    first = str(tmp_path / "first.svg")
    second = str(tmp_path / "second.svg")
    window.scene.add_rect(QRectF(0, 0, 10, 10))
    window._write_project(first)
    window._write_project(second)
    window.open_project_file(first)

    assert window.recent_files.entries()[:2] == [first, second]
    window._fill_recent_menu()
    labels = [action.text() for action in window.recent_menu.actions() if action.text()]
    assert "first.svg" in labels[0] and "second.svg" in labels[1]
    assert labels[-1] == "Clear List"


def test_open_recent_of_a_missing_file_drops_it(window, tmp_path, monkeypatch):
    gone = str(tmp_path / "gone.svg")
    window.recent_files.add(gone)
    monkeypatch.setattr(QMessageBox, "warning", lambda *args, **kwargs: None)

    assert not window.open_recent(gone)
    assert gone not in window.recent_files.entries()


def test_recent_menu_shows_ampersands_literally(window, tmp_path):
    path = str(tmp_path / "salt & pepper.svg")
    window.recent_files.add(path)
    window._fill_recent_menu()
    assert "salt && pepper.svg" in window.recent_menu.actions()[0].text()


# -- autosave ------------------------------------------------------------------------------


def test_autosave_writes_only_while_there_are_unsaved_changes(window):
    assert not window.autosave()
    assert not window.recovery_file.exists

    window.scene.add_rect(QRectF(0, 0, 10, 10))
    window.view.history.record("Add shape")
    assert window.autosave()
    assert window.recovery_file.exists

    window.view.history.stack.undo()  # back to the saved state
    assert not window.autosave()
    assert not window.recovery_file.exists


def test_saving_removes_the_autosave(window, tmp_path):
    window.scene.add_rect(QRectF(0, 0, 10, 10))
    window.view.history.record("Add shape")
    window.autosave()

    window._write_project(str(tmp_path / "saved.svg"))

    assert not window.recovery_file.exists


def test_closing_removes_the_autosave(qapp, tmp_path, monkeypatch):
    monkeypatch.setenv("XDG_STATE_HOME", str(tmp_path / "state"))
    win = MainWindow()
    win.scene.add_rect(QRectF(0, 0, 10, 10))
    win.view.history.record("Add shape")
    win.autosave()
    monkeypatch.setattr(win, "_ask_save_changes", lambda: QMessageBox.StandardButton.Discard)

    assert win.close()
    assert not win.recovery_file.exists


def test_a_running_sessions_autosave_is_not_an_orphan(tmp_path):
    mine = RecoveryFile(tmp_path)
    mine.write(lambda path: path.write_text("<svg/>"), None)

    assert find_orphaned_recoveries(tmp_path) == []


# -- recovery -------------------------------------------------------------------------------


def test_crashed_work_is_offered_and_restored(window, tmp_path, monkeypatch):
    recovery_dir = window.recovery_file.directory
    original = str(tmp_path / "project.svg")
    _plant_crash_leftover(recovery_dir, original, lambda scene: scene.add_rect(QRectF(10, 10, 40, 30)))
    asked = []
    monkeypatch.setattr(window, "_ask_restore", lambda entry: asked.append(entry) or QMessageBox.StandardButton.Yes)

    assert window.offer_recovery()

    assert len(asked) == 1 and asked[0].original_path == original
    (shape,) = window.scene.shape_items()
    assert window.current_file_path == original  # Ctrl+S goes back to the original file
    assert window.is_modified()  # restored work is unsaved work
    assert find_orphaned_recoveries(recovery_dir) == []  # taken over by this session
    assert window.recovery_file.exists


def test_discarded_crash_leftovers_are_deleted(window, monkeypatch):
    recovery_dir = window.recovery_file.directory
    _plant_crash_leftover(recovery_dir, None, lambda scene: scene.add_rect(QRectF(0, 0, 5, 5)))
    monkeypatch.setattr(window, "_ask_restore", lambda entry: QMessageBox.StandardButton.No)

    assert not window.offer_recovery()

    assert find_orphaned_recoveries(recovery_dir) == []
    assert window.scene.shape_items() == []
    assert not window.is_modified()


def test_later_keeps_the_leftovers_for_next_time(window, monkeypatch):
    recovery_dir = window.recovery_file.directory
    _plant_crash_leftover(recovery_dir, None, lambda scene: scene.add_rect(QRectF(0, 0, 5, 5)))
    monkeypatch.setattr(window, "_ask_restore", lambda entry: QMessageBox.StandardButton.Cancel)

    assert not window.offer_recovery()

    assert len(find_orphaned_recoveries(recovery_dir)) == 1


def test_saving_restored_work_writes_the_original_file(window, tmp_path, monkeypatch):
    original = tmp_path / "project.svg"
    _plant_crash_leftover(
        window.recovery_file.directory, str(original), lambda scene: scene.add_rect(QRectF(10, 10, 40, 30))
    )
    monkeypatch.setattr(window, "_ask_restore", lambda entry: QMessageBox.StandardButton.Yes)
    window.offer_recovery()

    assert window._save()

    assert original.exists()
    assert not window.is_modified()
    assert not window.recovery_file.exists
