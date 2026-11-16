from PySide6.QtGui import QFont
from PySide6.QtWidgets import (
    QCheckBox,
    QDialog,
    QDialogButtonBox,
    QDoubleSpinBox,
    QFontComboBox,
    QFormLayout,
    QHBoxLayout,
    QPlainTextEdit,
)

from silhouette_studio_libre.canvas.text_shape import TextStyle

DEFAULT_TEXT_HEIGHT_MM = 20.0


class TextInputDialog(QDialog):
    """Text entry and editing: content (several lines allowed), font,
    height in mm, bold/italic."""

    def __init__(self, parent=None, text: str = "", style: TextStyle | None = None):
        super().__init__(parent)
        self.setWindowTitle(self.tr("Edit text") if text else self.tr("Add text"))

        self.text_edit = QPlainTextEdit()
        self.text_edit.setPlainText(text)
        self.text_edit.setTabChangesFocus(True)
        self.text_edit.setFixedHeight(90)
        self.font_combo = QFontComboBox()
        self.height_spin = QDoubleSpinBox()
        self.height_spin.setRange(1.0, 1000.0)
        self.height_spin.setSuffix(" mm")
        self.height_spin.setValue(DEFAULT_TEXT_HEIGHT_MM)
        self.bold_check = QCheckBox(self.tr("Bold"))
        self.italic_check = QCheckBox(self.tr("Italic"))
        if style is not None:
            self.font_combo.setCurrentFont(QFont(style.family))
            self.height_spin.setValue(style.height_mm)
            self.bold_check.setChecked(style.bold)
            self.italic_check.setChecked(style.italic)

        style_row = QHBoxLayout()
        style_row.addWidget(self.bold_check)
        style_row.addWidget(self.italic_check)
        style_row.addStretch()

        layout = QFormLayout(self)
        layout.addRow(self.tr("Text"), self.text_edit)
        layout.addRow(self.tr("Font"), self.font_combo)
        layout.addRow(self.tr("Height"), self.height_spin)
        layout.addRow("", style_row)

        buttons = QDialogButtonBox(QDialogButtonBox.StandardButton.Ok | QDialogButtonBox.StandardButton.Cancel)
        buttons.accepted.connect(self.accept)
        buttons.rejected.connect(self.reject)
        layout.addRow(buttons)

        self.text_edit.setFocus()
        self.text_edit.selectAll()

    def text_value(self) -> str:
        return self.text_edit.toPlainText()

    def style_value(self) -> TextStyle:
        return TextStyle(
            self.font_combo.currentFont().family(),
            self.height_spin.value(),
            self.bold_check.isChecked(),
            self.italic_check.isChecked(),
        )

    def font_value(self) -> QFont:
        return self.style_value().font()

    @staticmethod
    def get_text_and_style(parent=None, text: str = "", style: TextStyle | None = None):
        """(text, TextStyle), or None if cancelled or left empty."""
        dialog = TextInputDialog(parent, text, style)
        if dialog.exec() == QDialog.DialogCode.Accepted and dialog.text_value().strip():
            return dialog.text_value(), dialog.style_value()
        return None
