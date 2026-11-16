import sys
from importlib.resources import files

from PySide6.QtGui import QIcon
from PySide6.QtWidgets import QApplication

from silhouette_studio_libre.app.i18n import install_translators
from silhouette_studio_libre.app.main_window import MainWindow

APP_ID = "silhouette-studio-libre"


def main() -> int:
    app = QApplication(sys.argv)
    app.setApplicationName("Silhouette Studio Libre")
    # Lets Wayland compositors match the window to the installed .desktop
    # file, and with it the right icon in the task bar.
    app.setDesktopFileName(APP_ID)
    app.setWindowIcon(QIcon(str(files("silhouette_studio_libre") / "resources" / "icon.svg")))
    install_translators(app)

    window = MainWindow()
    window.show()
    restored = window.offer_recovery()
    if len(sys.argv) > 1:
        if restored:
            # Restored work is unsaved; a second window keeps both safe.
            other = MainWindow()
            other.show()
            other.open_from_command_line(sys.argv[1])
        else:
            window.open_from_command_line(sys.argv[1])
    return app.exec()


if __name__ == "__main__":
    sys.exit(main())
