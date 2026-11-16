import re
import shutil
import subprocess
import xml.etree.ElementTree as ET
from pathlib import Path

import pytest
from PySide6.QtCore import QLocale

from silhouette_studio_libre.app import i18n
from silhouette_studio_libre.app.i18n import SYSTEM, effective_language, install_translators, translation_file

REPO = Path(__file__).resolve().parent.parent
TS_FILE = REPO / "translations" / "silhouette_studio_libre_de.ts"
LUPDATE = shutil.which("lupdate6") or None
LRELEASE = shutil.which("lrelease6") or None


@pytest.fixture
def settings_dir(tmp_path, monkeypatch):
    monkeypatch.setenv("XDG_CONFIG_HOME", str(tmp_path))
    return tmp_path


def _messages():
    root = ET.parse(TS_FILE).getroot()
    for context in root.iter("context"):
        for message in context.iter("message"):
            yield context.find("name").text, message


# -- choosing the language ----------------------------------------------------------


def test_system_language_is_used_when_we_have_it(settings_dir):
    assert effective_language(SYSTEM, QLocale("de_AT")) == "de"
    assert effective_language(SYSTEM, QLocale("fr_FR")) == "en"


def test_setting_overrides_the_system(settings_dir):
    assert effective_language("en", QLocale("de_DE")) == "en"
    assert effective_language("de", QLocale("en_US")) == "de"


def test_language_setting_is_remembered(settings_dir):
    assert i18n.language_setting() == SYSTEM
    i18n.set_language_setting("de")
    assert i18n.language_setting() == "de"
    (settings_dir / "silhouette-studio-libre" / "settings.json").write_text("{broken")
    assert i18n.language_setting() == SYSTEM


def test_german_interface(qapp, settings_dir):
    from silhouette_studio_libre.app.main_window import MainWindow
    from silhouette_studio_libre.canvas.line_type import LineType, line_type_label

    assert install_translators(qapp, "de") == "de"
    try:
        window = MainWindow()
        menus = [action.text() for action in window.menuBar().actions()]
        assert menus[:3] == ["Datei", "Bearbeiten", "Objekt"]
        assert window.tool_actions[next(iter(window.tool_actions))].text() == "Auswählen"
        assert line_type_label(LineType.SCORE) == "Rillen"
        # Undo entries in the Edit menu, and Qt's own texts, too.
        window.scene.add_rect(window.view.mapToScene(0, 0, 10, 10).boundingRect())
        window.view.history.record("Add shape")
        assert window.view.history.stack.undoText() == "Form hinzufügen"
        window._mark_saved()
        window.close()
    finally:
        for translator in getattr(qapp, "_translators", []):
            qapp.removeTranslator(translator)
        qapp._translators = []


def test_english_needs_no_translation_file(qapp):
    assert install_translators(qapp, "en") == "en"


# -- keeping the translation complete and in sync ------------------------------------------


def test_every_text_is_translated():
    unfinished = [message.find("source").text for _, message in _messages()
                  if message.find("translation").get("type") in ("unfinished", "vanished", "obsolete")]
    assert unfinished == []


def test_placeholders_survive_translation():
    placeholder = re.compile(r"\{[a-z_]+\}|%n")
    for context, message in _messages():
        source = message.find("source").text
        translation = message.find("translation")
        forms = [form.text for form in translation.iter("numerusform")] or [translation.text]
        for form in forms:
            assert sorted(placeholder.findall(form)) == sorted(placeholder.findall(source)), (context, source, form)


def test_menu_mnemonic_ampersands_stay_escaped():
    for context, message in _messages():
        source, text = message.find("source").text, message.find("translation").text or ""
        assert source.count("&&") == text.count("&&"), (context, source)


@pytest.mark.skipif(LUPDATE is None, reason="Qt 6 lupdate not installed")
def test_translation_file_matches_the_source(tmp_path):
    """New or changed texts in the code must have been run through
    tools/update-translations.sh."""
    fresh = tmp_path / "fresh.ts"
    shutil.copy(TS_FILE, fresh)
    subprocess.run(
        [LUPDATE, "-silent", "-no-obsolete", "-locations", "none", "-extensions", "py",
         str(REPO / "silhouette_studio_libre"), "-ts", str(fresh)],
        check=True,
    )
    assert fresh.read_text(encoding="utf-8") == TS_FILE.read_text(encoding="utf-8")


@pytest.mark.skipif(LRELEASE is None, reason="Qt 6 lrelease not installed")
def test_compiled_translation_is_up_to_date(tmp_path):
    compiled = tmp_path / "de.qm"
    subprocess.run([LRELEASE, "-silent", str(TS_FILE), "-qm", str(compiled)], check=True)
    assert compiled.read_bytes() == Path(str(translation_file("de"))).read_bytes()
