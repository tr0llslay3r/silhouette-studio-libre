from PySide6.QtGui import QFont
from PySide6.QtWidgets import QDialog, QDialogButtonBox, QDoubleSpinBox, QFontComboBox, QFormLayout, QLineEdit

DEFAULT_TEXT_HEIGHT_MM = 20.0


class TextInputDialog(QDialog):
    """One-shot text entry: content, font family, height in mm. Accepting
    it is the only way text enters the canvas -- there's no later editing,
    since the result is immediately converted to a path (see text_shape.py).
    """

    def __init__(self, parent=None):
        super().__init__(parent)
        self.setWindowTitle("Add text")

        self.text_edit = QLineEdit()
        self.font_combo = QFontComboBox()
        self.height_spin = QDoubleSpinBox()
        self.height_spin.setRange(1.0, 1000.0)
        self.height_spin.setSuffix(" mm")
        self.height_spin.setValue(DEFAULT_TEXT_HEIGHT_MM)

        layout = QFormLayout(self)
        layout.addRow("Text", self.text_edit)
        layout.addRow("Font", self.font_combo)
        layout.addRow("Height", self.height_spin)

        buttons = QDialogButtonBox(QDialogButtonBox.StandardButton.Ok | QDialogButtonBox.StandardButton.Cancel)
        buttons.accepted.connect(self.accept)
        buttons.rejected.connect(self.reject)
        layout.addRow(buttons)

        self.text_edit.setFocus()

    def text_value(self) -> str:
        return self.text_edit.text()

    def font_value(self) -> QFont:
        font = self.font_combo.currentFont()
        font.setPointSizeF(self.height_spin.value())
        return font

    @staticmethod
    def get_text_and_font(parent=None) -> tuple[str, QFont] | None:
        dialog = TextInputDialog(parent)
        if dialog.exec() == QDialog.DialogCode.Accepted and dialog.text_value():
            return dialog.text_value(), dialog.font_value()
        return None
