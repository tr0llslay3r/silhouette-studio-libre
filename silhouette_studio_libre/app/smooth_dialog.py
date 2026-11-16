from PySide6.QtWidgets import QDialog, QDialogButtonBox, QDoubleSpinBox, QFormLayout, QLabel

DEFAULT_SMOOTH_TOLERANCE_MM = 0.3


class SmoothDialog(QDialog):
    def __init__(self, parent=None):
        super().__init__(parent)
        self.setWindowTitle(self.tr("Smooth"))

        self.tolerance_spin = QDoubleSpinBox()
        self.tolerance_spin.setRange(0.01, 10.0)
        self.tolerance_spin.setDecimals(2)
        self.tolerance_spin.setSingleStep(0.1)
        self.tolerance_spin.setSuffix(" mm")
        self.tolerance_spin.setValue(DEFAULT_SMOOTH_TOLERANCE_MM)

        layout = QFormLayout(self)
        hint = QLabel(self.tr("How far the smooth curve may stray from the current outline.\nLarger = smoother, fewer nodes."))
        hint.setWordWrap(True)
        layout.addRow(hint)
        layout.addRow(self.tr("Tolerance"), self.tolerance_spin)

        buttons = QDialogButtonBox(QDialogButtonBox.StandardButton.Ok | QDialogButtonBox.StandardButton.Cancel)
        buttons.accepted.connect(self.accept)
        buttons.rejected.connect(self.reject)
        layout.addRow(buttons)

    @staticmethod
    def get_tolerance(parent=None) -> float | None:
        dialog = SmoothDialog(parent)
        if dialog.exec() == QDialog.DialogCode.Accepted:
            return dialog.tolerance_spin.value()
        return None
