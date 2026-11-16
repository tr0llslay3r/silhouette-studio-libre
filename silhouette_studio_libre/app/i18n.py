"""Interface language: English (the source language) or German.

Uses Qt's own translation system: texts in the code are English and
wrapped in tr()/QCoreApplication.translate(); translations/*.ts holds the
German for each, compiled to resources/translations/*.qm (see
tools/update-translations.sh). Qt's own translations (standard buttons,
file and colour dialogs) are loaded alongside.

The choice is kept in the user's config; "system" follows the desktop's
language. It applies at the next start.
"""

from __future__ import annotations

import json
from importlib.resources import files

from PySide6.QtCore import QLibraryInfo, QLocale, QTranslator

from silhouette_studio_libre.app.user_data import config_dir

SYSTEM = "system"
# Language code -> its own name (shown untranslated, so it's findable
# whatever language the interface is in right now).
LANGUAGES = {"en": "English", "de": "Deutsch"}


def _settings_path():
    return config_dir() / "settings.json"


def _read_settings() -> dict:
    try:
        data = json.loads(_settings_path().read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}
    return data if isinstance(data, dict) else {}


def language_setting() -> str:
    value = _read_settings().get("language", SYSTEM)
    return value if value == SYSTEM or value in LANGUAGES else SYSTEM


def set_language_setting(value: str) -> None:
    settings = _read_settings()
    settings["language"] = value
    path = _settings_path()
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(settings, indent=2), encoding="utf-8")


def effective_language(setting: str | None = None, system_locale: QLocale | None = None) -> str:
    """The language code to use: the setting, or for "system" the
    desktop's language if we have it (English otherwise)."""
    setting = setting or language_setting()
    if setting != SYSTEM:
        return setting
    for name in (system_locale or QLocale.system()).uiLanguages():
        code = name.replace("_", "-").split("-")[0].lower()
        if code in LANGUAGES:
            return code
    return "en"


def translation_file(language: str):
    return files("silhouette_studio_libre") / "resources" / "translations" / f"silhouette_studio_libre_{language}.qm"


def install_translators(app, language: str | None = None) -> str:
    """Load the translations for `language` (default: per the settings)
    into app. Returns the language in effect."""
    language = language or effective_language()
    if language == "en":
        return language
    # Kept alive on the app: a translator that's garbage collected stops working.
    app._translators = []
    qt_translator = QTranslator(app)
    if qt_translator.load(f"qtbase_{language}", QLibraryInfo.path(QLibraryInfo.LibraryPath.TranslationsPath)):
        app.installTranslator(qt_translator)
        app._translators.append(qt_translator)
    ours = QTranslator(app)
    if ours.load(str(translation_file(language))):
        app.installTranslator(ours)
        app._translators.append(ours)
    else:
        return "en"
    return language
