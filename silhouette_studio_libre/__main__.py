import sys
from importlib.resources import files

from PySide6.QtGui import QIcon
from PySide6.QtWidgets import QApplication

from silhouette_studio_libre.app.main_window import MainWindow

APP_ID = "silhouette-studio-libre"


def main() -> int:
    app = QApplication(sys.argv)
    app.setApplicationName("Silhouette Studio Libre")
    # Lets Wayland compositors match the window to the installed .desktop
    # file, and with it the right icon in the task bar.
    app.setDesktopFileName(APP_ID)
    app.setWindowIcon(QIcon(str(files("silhouette_studio_libre") / "resources" / "icon.svg")))

    window = MainWindow()
    window.show()
    if len(sys.argv) > 1:
        window.open_from_command_line(sys.argv[1])
    return app.exec()


if __name__ == "__main__":
    sys.exit(main())
