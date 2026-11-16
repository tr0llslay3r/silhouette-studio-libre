"""Where the app keeps its own small files, all local: the recent-files
list (config) and autosaved copies of unsaved work for crash recovery
(state). Follows the XDG base directory spec.
"""

from __future__ import annotations

import json
import os
import time
import uuid
from dataclasses import dataclass
from pathlib import Path

APP_DIR_NAME = "silhouette-studio-libre"
MAX_RECENT_FILES = 10


def _xdg_dir(variable: str, fallback: str) -> Path:
    value = os.environ.get(variable)
    base = Path(value) if value and os.path.isabs(value) else Path.home() / fallback
    return base / APP_DIR_NAME


def config_dir() -> Path:
    return _xdg_dir("XDG_CONFIG_HOME", ".config")


def state_dir() -> Path:
    return _xdg_dir("XDG_STATE_HOME", ".local/state")


def _write_atomically(path: Path, write) -> None:
    """write(temporary_path), then move it into place: a crash mid-write
    leaves the previous file intact rather than half of a new one."""
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_name(f".{path.name}.{uuid.uuid4().hex[:8]}.tmp")
    try:
        write(temporary)
        os.replace(temporary, path)
    finally:
        temporary.unlink(missing_ok=True)


# -- recent files ----------------------------------------------------------------


class RecentFiles:
    """Most recently opened/saved projects, newest first. Re-read from
    disk on every access, so several open windows share one list."""

    def __init__(self, path: Path | None = None):
        self.path = path or config_dir() / "recent-files.json"

    def entries(self) -> list[str]:
        try:
            data = json.loads(self.path.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return []
        if not isinstance(data, list):
            return []
        return [entry for entry in data if isinstance(entry, str)][:MAX_RECENT_FILES]

    def _store(self, entries: list[str]) -> None:
        text = json.dumps(entries[:MAX_RECENT_FILES], indent=2)
        try:
            _write_atomically(self.path, lambda tmp: tmp.write_text(text, encoding="utf-8"))
        except OSError:
            pass  # a recent-files list isn't worth bothering the user about

    def add(self, file_path: str) -> None:
        file_path = os.path.abspath(file_path)
        self._store([file_path] + [entry for entry in self.entries() if entry != file_path])

    def remove(self, file_path: str) -> None:
        self._store([entry for entry in self.entries() if entry != file_path])

    def clear(self) -> None:
        self._store([])


# -- crash recovery -----------------------------------------------------------------


@dataclass
class RecoveryEntry:
    """Autosaved work left behind by a session that didn't end cleanly."""

    project_path: Path  # the autosaved project (SVG)
    original_path: str | None  # the file it was being edited as, if any
    saved_at: float  # time.time() of the autosave

    def discard(self) -> None:
        self.project_path.unlink(missing_ok=True)
        _meta_path(self.project_path).unlink(missing_ok=True)


def _meta_path(project_path: Path) -> Path:
    return project_path.with_suffix(".json")


def _process_alive(pid: int) -> bool:
    if pid == os.getpid():
        return True
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True  # exists, just not ours to signal
    except OSError:
        return False
    return True


class RecoveryFile:
    """One window's autosave slot. Named after the process id, so a later
    start can tell a crashed session's leftovers (process gone) from those
    of another window that is still open."""

    def __init__(self, directory: Path | None = None):
        self.directory = directory or state_dir() / "recovery"
        self.project_path = self.directory / f"{os.getpid()}-{uuid.uuid4().hex[:8]}.svg"

    def write(self, save_project, original_path: str | None) -> None:
        """save_project(path) writes the project to path."""
        _write_atomically(self.project_path, save_project)
        meta = json.dumps({"original_path": original_path, "saved_at": time.time(), "pid": os.getpid()})
        _write_atomically(_meta_path(self.project_path), lambda tmp: tmp.write_text(meta, encoding="utf-8"))

    def discard(self) -> None:
        self.project_path.unlink(missing_ok=True)
        _meta_path(self.project_path).unlink(missing_ok=True)

    @property
    def exists(self) -> bool:
        return self.project_path.exists()


def find_orphaned_recoveries(directory: Path | None = None) -> list[RecoveryEntry]:
    """Autosaves whose session is gone (it crashed or was killed), newest
    first. Those of sessions still running are left alone."""
    directory = directory or state_dir() / "recovery"
    if not directory.is_dir():
        return []
    entries = []
    for project_path in directory.glob("*.svg"):
        try:
            pid = int(project_path.stem.split("-", 1)[0])
        except ValueError:
            continue
        if _process_alive(pid):
            continue
        original_path, saved_at = None, project_path.stat().st_mtime
        try:
            meta = json.loads(_meta_path(project_path).read_text(encoding="utf-8"))
            original_path = meta.get("original_path") or None
            saved_at = float(meta.get("saved_at", saved_at))
        except (OSError, ValueError, TypeError, AttributeError):
            pass
        entries.append(RecoveryEntry(project_path, original_path, saved_at))
    entries.sort(key=lambda entry: entry.saved_at, reverse=True)
    return entries
