from dataclasses import replace

from PySide6.QtCore import QRectF, Qt
from PySide6.QtGui import QColor, QImage, QPainter, QPen, QPixmap
from PySide6.QtWidgets import (
    QCheckBox,
    QDialog,
    QDialogButtonBox,
    QFormLayout,
    QHBoxLayout,
    QLabel,
    QSlider,
    QSpinBox,
    QVBoxLayout,
    QWidget,
)

from silhouette_studio_libre.canvas.tracing import TraceOptions, has_transparency, trace_image

_PREVIEW_SIDE_PX = 420
_CHECKER_PX = 10


class ImportImageDialog(QDialog):
    """Trace options with a live preview of the resulting cut contour.

    The preview traces a scaled-down copy so the controls stay responsive;
    the real trace runs on the full image once the dialog is accepted.
    """

    def __init__(self, image: QImage, parent=None):
        super().__init__(parent)
        self.setWindowTitle(self.tr("Import image"))
        self.image = image
        self.transparent = has_transparency(image)
        self._preview_source = image.scaled(
            _PREVIEW_SIDE_PX,
            _PREVIEW_SIDE_PX,
            Qt.AspectRatioMode.KeepAspectRatio,
            Qt.TransformationMode.SmoothTransformation,
        ) if max(image.width(), image.height()) > _PREVIEW_SIDE_PX else image

        self.mode_label = QLabel(
            self.tr("Transparency detected: tracing the outline of the visible part.")
            if self.transparent
            else self.tr("No transparency: tracing the dark areas. Adjust the threshold if needed.")
        )
        self.mode_label.setWordWrap(True)

        self.preview = QLabel()
        self.preview.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self.preview.setMinimumSize(self._preview_source.size())

        self.threshold_slider = QSlider(Qt.Orientation.Horizontal)
        self.threshold_slider.setRange(1, 254)
        self.threshold_slider.setValue(TraceOptions.threshold)
        threshold_value = QLabel(str(self.threshold_slider.value()))
        self.threshold_slider.valueChanged.connect(lambda value: threshold_value.setText(str(value)))
        threshold_row = QWidget()
        threshold_layout = QHBoxLayout(threshold_row)
        threshold_layout.setContentsMargins(0, 0, 0, 0)
        threshold_layout.addWidget(self.threshold_slider)
        threshold_layout.addWidget(threshold_value)

        self.invert_check = QCheckBox(self.tr("Trace light areas instead"))
        self.outer_edge_check = QCheckBox(self.tr("Outer edge only (no inner holes or details)"))
        self.speck_spin = QSpinBox()
        self.speck_spin.setRange(0, 10000)
        self.speck_spin.setValue(TraceOptions.speck_area_px)
        self.speck_spin.setSuffix(" px")

        form = QFormLayout()
        form.addRow(self.tr("Opacity threshold") if self.transparent else self.tr("Brightness threshold"), threshold_row)
        if not self.transparent:
            form.addRow("", self.invert_check)
        form.addRow("", self.outer_edge_check)
        form.addRow(self.tr("Ignore specks below"), self.speck_spin)

        self.buttons = QDialogButtonBox(QDialogButtonBox.StandardButton.Ok | QDialogButtonBox.StandardButton.Cancel)
        self.buttons.accepted.connect(self.accept)
        self.buttons.rejected.connect(self.reject)

        layout = QVBoxLayout(self)
        layout.addWidget(self.mode_label)
        layout.addWidget(self.preview)
        layout.addLayout(form)
        layout.addWidget(self.buttons)

        for signal in (
            self.threshold_slider.valueChanged,
            self.invert_check.toggled,
            self.outer_edge_check.toggled,
            self.speck_spin.valueChanged,
        ):
            signal.connect(self._update_preview)
        self._update_preview()

    def options(self) -> TraceOptions:
        return TraceOptions(
            threshold=self.threshold_slider.value(),
            invert=self.invert_check.isChecked(),
            outer_edge_only=self.outer_edge_check.isChecked(),
            speck_area_px=self.speck_spin.value(),
        )

    def _update_preview(self) -> None:
        # Speck size is in full-image pixels; scale it to the preview copy.
        scale = self._preview_source.width() / self.image.width()
        preview_options = replace(self.options(), speck_area_px=round(self.options().speck_area_px * scale * scale))
        contour = trace_image(self._preview_source, preview_options)

        pixmap = QPixmap(self._preview_source.size())
        pixmap.fill(Qt.GlobalColor.white)
        painter = QPainter(pixmap)
        if self.transparent:
            _paint_checkerboard(painter, pixmap.width(), pixmap.height())
        painter.drawImage(0, 0, self._preview_source)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing)
        painter.setPen(QPen(QColor("#e74c3c"), 2))
        painter.drawPath(contour)
        painter.end()
        self.preview.setPixmap(pixmap)

        ok_button = self.buttons.button(QDialogButtonBox.StandardButton.Ok)
        ok_button.setEnabled(not contour.isEmpty())
        ok_button.setToolTip("" if not contour.isEmpty() else self.tr("Nothing to trace with these settings"))

    @staticmethod
    def get_options(image: QImage, parent=None) -> TraceOptions | None:
        dialog = ImportImageDialog(image, parent)
        if dialog.exec() == QDialog.DialogCode.Accepted:
            return dialog.options()
        return None


def _paint_checkerboard(painter: QPainter, width: int, height: int) -> None:
    light, dark = QColor(255, 255, 255), QColor(220, 220, 220)
    for y in range(0, height, _CHECKER_PX):
        for x in range(0, width, _CHECKER_PX):
            dark_square = (x // _CHECKER_PX + y // _CHECKER_PX) % 2
            painter.fillRect(QRectF(x, y, _CHECKER_PX, _CHECKER_PX), dark if dark_square else light)
