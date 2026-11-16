from PySide6.QtWidgets import QComboBox, QDialog, QDialogButtonBox, QDoubleSpinBox, QFormLayout

DEFAULT_OFFSET_MM = 3.0


class OffsetDialog(QDialog):
    def __init__(self, parent=None):
        super().__init__(parent)
        self.setWindowTitle(self.tr("Offset"))

        self.distance_spin = QDoubleSpinBox()
        self.distance_spin.setRange(0.1, 200.0)
        self.distance_spin.setDecimals(1)
        self.distance_spin.setSuffix(" mm")
        self.distance_spin.setValue(DEFAULT_OFFSET_MM)

        self.direction_combo = QComboBox()
        self.direction_combo.addItem(self.tr("Outward"), 1)
        self.direction_combo.addItem(self.tr("Inward"), -1)

        self.corners_combo = QComboBox()
        self.corners_combo.addItem(self.tr("Round"), True)
        self.corners_combo.addItem(self.tr("Sharp"), False)

        layout = QFormLayout(self)
        layout.addRow(self.tr("Distance"), self.distance_spin)
        layout.addRow(self.tr("Direction"), self.direction_combo)
        layout.addRow(self.tr("Corners"), self.corners_combo)

        buttons = QDialogButtonBox(QDialogButtonBox.StandardButton.Ok | QDialogButtonBox.StandardButton.Cancel)
        buttons.accepted.connect(self.accept)
        buttons.rejected.connect(self.reject)
        layout.addRow(buttons)

    def signed_distance(self) -> float:
        return self.distance_spin.value() * self.direction_combo.currentData()

    def round_corners(self) -> bool:
        return self.corners_combo.currentData()

    @staticmethod
    def get_offset(parent=None) -> tuple[float, bool] | None:
        dialog = OffsetDialog(parent)
        if dialog.exec() == QDialog.DialogCode.Accepted:
            return dialog.signed_distance(), dialog.round_corners()
        return None
