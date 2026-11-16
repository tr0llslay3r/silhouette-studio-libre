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
from PySide6.QtWidgets import QApplication


@pytest.fixture(scope="session")
def qapp():
    app = QApplication.instance() or QApplication([])
    yield app
