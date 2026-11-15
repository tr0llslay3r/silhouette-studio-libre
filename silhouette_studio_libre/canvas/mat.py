"""The cutting mat / sheet background, drawn behind all shapes so sizes are
easy to judge at a glance. Silhouette Studio always shows this; our canvas
was missing it entirely, which is why it looked like a blank black void
with no sense of scale.

Scene units are millimetres throughout this app (what eventually gets sent
to the cutter), so the grid is a plain metric grid: a line every
centimetre, a bolder labelled line every 5cm.
"""

from PySide6.QtCore import QRectF, Qt
from PySide6.QtGui import QColor, QFont, QPen
from PySide6.QtWidgets import QGraphicsItem

# Standard Cameo mat sizes in millimetres, for a future mat-size picker.
# Matches the mat table in inkscape-silhouette's CAMEO_MATS.
MAT_SIZES_MM = {
    "Cameo 12x12 in": (304.8, 304.8),
    "Cameo 12x24 in": (304.8, 609.6),
    "Portrait 8x12 in": (203.2, 304.8),
}
DEFAULT_MAT_SIZE_MM = MAT_SIZES_MM["Cameo 12x12 in"]

_MINOR_STEP_MM = 10.0  # 1cm
_MAJOR_EVERY = 5  # every 5th minor line (5cm) is bold + labelled

_SHADOW_OFFSET = 2.5
_SHADOW_COLOR = QColor(0, 0, 0, 70)
_MAT_COLOR = QColor(255, 255, 255)
_BORDER_COLOR = QColor(170, 170, 170)
_MINOR_GRID_COLOR = QColor(232, 232, 232)
_MAJOR_GRID_COLOR = QColor(195, 195, 195)
_LABEL_COLOR = QColor(140, 140, 140)

# The scene background outside the mat. Set explicitly rather than left to
# the OS/Qt style's palette, which is what was rendering as plain black.
CANVAS_BACKGROUND_COLOR = QColor(45, 45, 48)


class MatBackgroundItem(QGraphicsItem):
    """A non-interactive page background: white sheet, soft drop shadow,
    and a centimetre grid with 5cm labels."""

    def __init__(self, width_mm: float, height_mm: float):
        super().__init__()
        self._width = width_mm
        self._height = height_mm
        self.setFlag(QGraphicsItem.GraphicsItemFlag.ItemIsSelectable, False)
        self.setFlag(QGraphicsItem.GraphicsItemFlag.ItemIsMovable, False)
        self.setZValue(-1000)

    def size_mm(self) -> tuple[float, float]:
        return self._width, self._height

    def set_size_mm(self, width_mm: float, height_mm: float) -> None:
        self.prepareGeometryChange()
        self._width = width_mm
        self._height = height_mm
        self.update()

    def boundingRect(self) -> QRectF:
        margin = _SHADOW_OFFSET + 1
        return QRectF(-margin, -margin, self._width + 2 * margin, self._height + 2 * margin)

    def paint(self, painter, option, widget=None) -> None:
        rect = QRectF(0, 0, self._width, self._height)

        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(_SHADOW_COLOR)
        painter.drawRect(rect.translated(_SHADOW_OFFSET, _SHADOW_OFFSET))

        painter.setBrush(_MAT_COLOR)
        painter.setPen(QPen(_BORDER_COLOR, 0))  # width 0 = cosmetic 1px
        painter.drawRect(rect)

        self._draw_grid(painter, rect)

    def _draw_grid(self, painter, rect: QRectF) -> None:
        minor_pen = QPen(_MINOR_GRID_COLOR, 0)
        major_pen = QPen(_MAJOR_GRID_COLOR, 0)
        font = QFont()
        font.setPointSizeF(7)
        painter.setFont(font)

        n_cols = int(self._width // _MINOR_STEP_MM) + 1
        for i in range(n_cols + 1):
            x = i * _MINOR_STEP_MM
            if x > self._width:
                break
            is_major = i % _MAJOR_EVERY == 0
            painter.setPen(major_pen if is_major else minor_pen)
            painter.drawLine(x, 0, x, self._height)
            if is_major and i > 0:
                painter.setPen(_LABEL_COLOR)
                painter.drawText(QRectF(x + 2, 1, 30, 10), Qt.AlignmentFlag.AlignLeft, str(i))

        n_rows = int(self._height // _MINOR_STEP_MM) + 1
        for i in range(n_rows + 1):
            y = i * _MINOR_STEP_MM
            if y > self._height:
                break
            is_major = i % _MAJOR_EVERY == 0
            painter.setPen(major_pen if is_major else minor_pen)
            painter.drawLine(0, y, self._width, y)
            if is_major and i > 0:
                painter.setPen(_LABEL_COLOR)
                painter.drawText(QRectF(2, y + 1, 30, 10), Qt.AlignmentFlag.AlignLeft, str(i))

        painter.setPen(_LABEL_COLOR)
        painter.drawText(QRectF(2, 2, 30, 10), Qt.AlignmentFlag.AlignLeft, "cm")
