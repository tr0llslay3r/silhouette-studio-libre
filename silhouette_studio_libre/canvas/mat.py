"""The cutting mat / sheet background, drawn behind all shapes so sizes are
easy to judge at a glance. Silhouette Studio always shows this; our canvas
was missing it entirely, which is why it looked like a blank black void
with no sense of scale.

Scene units are millimetres throughout this app (what eventually gets sent
to the cutter), so the grid is a plain metric grid: a line every
centimetre, a bolder labelled line every 5cm.
"""

from enum import Enum

from PySide6.QtCore import QCoreApplication, QRectF, Qt
from PySide6.QtGui import QColor, QFont, QPen
from PySide6.QtWidgets import QGraphicsItem


class MediaType(str, Enum):
    MAT = "mat"
    ROLL = "roll"


# Standard Cameo mat sizes in millimetres. Matches the mat table in
# inkscape-silhouette's CAMEO_MATS.
MAT_SIZES_MM = {
    "Cameo 12x12 in": (304.8, 304.8),
    "Cameo 12x24 in": (304.8, 609.6),
    "Portrait 8x12 in": (203.2, 304.8),
}
DEFAULT_MAT_TITLE = "Cameo 12x12 in"
DEFAULT_MAT_SIZE_MM = MAT_SIZES_MM[DEFAULT_MAT_TITLE]

# Roll-fed media (no mat): the Cameo 4 can only grip/cut up to ~12in of
# width without a mat. Length is whatever the user wants to use for this
# job, not a hardware limit.
ROLL_MAX_WIDTH_MM = 305.0
DEFAULT_ROLL_WIDTH_MM = 305.0
DEFAULT_ROLL_LENGTH_MM = 1000.0

_SIZE_MATCH_TOLERANCE_MM = 0.1


def describe_media(width_mm: float, height_mm: float) -> str:
    """A human title for a given page size: the matching mat preset's name
    if there is one, otherwise a Roll/Custom label. Shared by the media
    dock and by SVG project loading, so a loaded project's background
    always reflects what it was actually saved as.
    """
    for name, (preset_width, preset_height) in MAT_SIZES_MM.items():
        if abs(preset_width - width_mm) < _SIZE_MATCH_TOLERANCE_MM and abs(preset_height - height_mm) < _SIZE_MATCH_TOLERANCE_MM:
            return name
    if width_mm <= ROLL_MAX_WIDTH_MM + _SIZE_MATCH_TOLERANCE_MM:
        text = QCoreApplication.translate("Media", "Roll · {width} × {height} mm")
    else:
        text = QCoreApplication.translate("Media", "Custom · {width} × {height} mm")
    return text.format(width=f"{width_mm:.0f}", height=f"{height_mm:.0f}")

_MINOR_STEP_MM = 10.0  # 1cm
_MAJOR_EVERY = 5  # every 5th minor line (5cm) is bold + labelled

_SHADOW_OFFSET = 2.5
_SHADOW_COLOR = QColor(0, 0, 0, 70)
DEFAULT_MATERIAL_COLOR = QColor(255, 255, 255)
_BORDER_COLOR = QColor(170, 170, 170)

# Grid/label colors flip between dark-on-light and light-on-dark depending
# on the chosen material color, so e.g. black vinyl still has a usable,
# visible grid instead of dark-gray-on-black.
_GRID_LIGHT = (QColor(232, 232, 232), QColor(195, 195, 195), QColor(140, 140, 140))
_GRID_DARK = (QColor(255, 255, 255, 50), QColor(255, 255, 255, 100), QColor(225, 225, 225))

# The scene background outside the mat. Set explicitly rather than left to
# the OS/Qt style's palette, which is what was rendering as plain black.
CANVAS_BACKGROUND_COLOR = QColor(45, 45, 48)


def _is_dark(color: QColor) -> bool:
    luminance = 0.299 * color.red() + 0.587 * color.green() + 0.114 * color.blue()
    return luminance < 128


class MatBackgroundItem(QGraphicsItem):
    """A non-interactive page background: the material's own color (so you
    can preview e.g. what a design cut from black vinyl will look like),
    soft drop shadow, and a centimetre grid with 5cm labels."""

    def __init__(self, width_mm: float, height_mm: float, title: str = "", material_color: QColor = None):
        super().__init__()
        self._width = width_mm
        self._height = height_mm
        self._title = title
        self._material_color = QColor(material_color) if material_color is not None else QColor(DEFAULT_MATERIAL_COLOR)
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

    def set_title(self, title: str) -> None:
        self._title = title
        self.update()

    def material_color(self) -> QColor:
        return QColor(self._material_color)

    def set_material_color(self, color: QColor) -> None:
        self._material_color = QColor(color)
        self.update()

    def boundingRect(self) -> QRectF:
        margin = _SHADOW_OFFSET + 1
        return QRectF(-margin, -margin, self._width + 2 * margin, self._height + 2 * margin)

    def paint(self, painter, option, widget=None) -> None:
        rect = QRectF(0, 0, self._width, self._height)

        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(_SHADOW_COLOR)
        painter.drawRect(rect.translated(_SHADOW_OFFSET, _SHADOW_OFFSET))

        painter.setBrush(self._material_color)
        painter.setPen(QPen(_BORDER_COLOR, 0))  # width 0 = cosmetic 1px
        painter.drawRect(rect)

        self._draw_grid(painter, rect)

    def _draw_grid(self, painter, rect: QRectF) -> None:
        minor_color, major_color, label_color = _GRID_DARK if _is_dark(self._material_color) else _GRID_LIGHT
        minor_pen = QPen(minor_color, 0)
        major_pen = QPen(major_color, 0)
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
                painter.setPen(label_color)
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
                painter.setPen(label_color)
                painter.drawText(QRectF(2, y + 1, 30, 10), Qt.AlignmentFlag.AlignLeft, str(i))

        painter.setPen(label_color)
        painter.drawText(QRectF(2, 2, 30, 10), Qt.AlignmentFlag.AlignLeft, "cm")

        if self._title:
            # One row below the "cm"/number labels, so it never collides
            # with the major gridline label nearest the right edge.
            painter.setPen(label_color)
            painter.drawText(QRectF(0, 13, self._width - 4, 10), Qt.AlignmentFlag.AlignRight, self._title)
