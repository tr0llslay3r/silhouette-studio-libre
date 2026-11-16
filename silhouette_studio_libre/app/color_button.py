from PySide6.QtCore import Signal
from PySide6.QtGui import QColor
from PySide6.QtWidgets import QColorDialog, QPushButton


class ColorButton(QPushButton):
    """A button whose face is a color swatch; clicking it opens a color
    picker with the alpha channel enabled, since "no fill" is just
    alpha=0 rather than a separate state (see canvas/shapes.py).
    """

    colorChanged = Signal(QColor)

    def __init__(self, color: QColor, parent=None):
        super().__init__(parent)
        self._color = QColor(color)
        self.setFixedWidth(40)
        self._update_swatch()
        self.clicked.connect(self._pick_color)

    def color(self) -> QColor:
        return QColor(self._color)

    def set_color(self, color: QColor) -> None:
        self._color = QColor(color)
        self._update_swatch()

    def _update_swatch(self) -> None:
        c = self._color
        self.setStyleSheet(
            f"background-color: rgba({c.red()}, {c.green()}, {c.blue()}, {c.alpha()}); border: 1px solid #888;"
        )

    def _pick_color(self) -> None:
        chosen = QColorDialog.getColor(
            self._color, self, self.tr("Choose color"), QColorDialog.ColorDialogOption.ShowAlphaChannel
        )
        if chosen.isValid():
            self.set_color(chosen)
            self.colorChanged.emit(self.color())
