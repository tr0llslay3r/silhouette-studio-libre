import gc
import os
import tempfile

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
# Keep the app's own files (material presets, recent files, autosaves)
# out of the real home directory: everything under a throwaway HOME, with
# XDG overrides from the environment dropped so they can't point back.
os.environ["HOME"] = tempfile.mkdtemp(prefix="ssl-test-home-")
for _variable in ("XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"):
    os.environ.pop(_variable, None)

import pytest
from PySide6.QtCore import QCoreApplication, QEvent
from PySide6.QtWidgets import QApplication


@pytest.fixture(scope="session", autouse=True)
def qapp():
    """One QApplication for the whole run -- created up front (autouse),
    since even text outlines need fonts, which need the application.

    Afterwards every window and dialog the tests left open is deleted
    while the application still exists. Left to Python's shutdown, they
    would be destroyed in arbitrary order after it, which crashes Qt
    (exit code 139) although every test passed.
    """
    app = QApplication.instance() or QApplication([])
    yield app
    # deleteLater, not close(): closing a window with unsaved changes
    # would ask whether to save, and nobody is there to answer.
    for widget in QApplication.topLevelWidgets():
        widget.deleteLater()
    QCoreApplication.sendPostedEvents(None, QEvent.Type.DeferredDelete)
    app.processEvents()
    gc.collect()
