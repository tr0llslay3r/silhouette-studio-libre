"""Rulers along the top and left of the canvas, in centimetres from the
media's top-left corner (like the mat grid), with tick spacing that
follows the zoom and a marker at the mouse position."""

from __future__ import annotations

from PySide6.QtCore import QPoint, QPointF, QRect, QRectF, Qt
from PySide6.QtGui import QColor, QFont, QPainter, QPen
from PySide6.QtWidgets import QGridLayout, QLabel, QWidget

RULER_THICKNESS = 22
# Labelled tick spacings to choose from (mm); the smallest one whose
# labels are at least _MIN_LABEL_SPACING_PX apart is used.
_MAJOR_STEPS_MM = (1, 2, 5, 10, 20, 50, 100, 200, 500, 1000, 2000, 5000)
_MIN_LABEL_SPACING_PX = 60
_MIN_TICK_SPACING_PX = 5

_BACKGROUND = QColor(58, 58, 62)
_TICK = QColor(170, 170, 175)
_LABEL = QColor(215, 215, 220)
_MEDIA_BAND = QColor(80, 80, 86)
_MARKER = QColor("#2a82da")


def tick_steps(pixels_per_mm: float) -> tuple[float, float]:
    """(labelled step, minor step) in mm for the given zoom."""
    major = _MAJOR_STEPS_MM[-1]
    for step in _MAJOR_STEPS_MM:
        if step * pixels_per_mm >= _MIN_LABEL_SPACING_PX:
            major = step
            break
    for divisions in (10, 5, 2, 1):
        if major / divisions * pixels_per_mm >= _MIN_TICK_SPACING_PX:
            return float(major), major / divisions
    return float(major), float(major)


def format_cm(mm: float) -> str:
    return f"{mm / 10:g}"


class Ruler(QWidget):
    def __init__(self, view, orientation: Qt.Orientation, parent=None):
        super().__init__(parent)
        self.view = view
        self.orientation = orientation
        self.cursor_scene_pos: QPointF | None = None
        if orientation == Qt.Orientation.Horizontal:
            self.setFixedHeight(RULER_THICKNESS)
        else:
            self.setFixedWidth(RULER_THICKNESS)
        font = QFont()
        font.setPointSizeF(7)
        self.setFont(font)

    @property
    def horizontal(self) -> bool:
        return self.orientation == Qt.Orientation.Horizontal

    def set_cursor(self, scene_pos: QPointF | None) -> None:
        self.cursor_scene_pos = scene_pos
        self.update()

    def _to_ruler(self, scene_value: float) -> float:
        """Ruler-widget pixel coordinate (along the ruler) of a scene
        coordinate."""
        viewport = self.view.viewport()
        point = QPointF(scene_value, 0) if self.horizontal else QPointF(0, scene_value)
        in_viewport = self.view.mapFromScene(point)
        global_point = viewport.mapToGlobal(in_viewport)
        local = self.mapFromGlobal(global_point)
        return float(local.x() if self.horizontal else local.y())

    def visible_range_mm(self) -> tuple[float, float]:
        viewport = self.view.viewport()
        top_left = self.view.mapToScene(QPoint(0, 0))
        bottom_right = self.view.mapToScene(QPoint(viewport.width(), viewport.height()))
        if self.horizontal:
            return top_left.x(), bottom_right.x()
        return top_left.y(), bottom_right.y()

    def paintEvent(self, event) -> None:
        painter = QPainter(self)
        painter.fillRect(self.rect(), _BACKGROUND)
        scale = abs(self.view.transform().m11()) or 1.0
        major, minor = tick_steps(scale)
        first, last = self.visible_range_mm()
        length = self.width() if self.horizontal else self.height()
        thickness = RULER_THICKNESS

        # The media's extent as a lighter band, so the ruler reads as
        # "where on the mat" at a glance.
        width_mm, height_mm = self.view.scene().mat.size_mm()
        extent = width_mm if self.horizontal else height_mm
        band_start, band_end = self._to_ruler(0), self._to_ruler(extent)
        if self.horizontal:
            painter.fillRect(QRectF(band_start, 0, band_end - band_start, thickness), _MEDIA_BAND)
        else:
            painter.fillRect(QRectF(0, band_start, thickness, band_end - band_start), _MEDIA_BAND)

        painter.setPen(QPen(_TICK, 0))
        index = int(first // minor) - 1
        end_index = int(last // minor) + 2
        ratio = round(major / minor)
        for i in range(index, end_index):
            mm = i * minor
            pos = self._to_ruler(mm)
            if pos < -1 or pos > length + 1:
                continue
            if i % ratio == 0:
                tick = thickness
            elif ratio % 2 == 0 and i % (ratio // 2) == 0:
                tick = thickness * 0.45
            else:
                tick = thickness * 0.25
            if self.horizontal:
                painter.drawLine(QPointF(pos, thickness - tick), QPointF(pos, thickness))
            else:
                painter.drawLine(QPointF(thickness - tick, pos), QPointF(thickness, pos))
            if i % ratio == 0:
                painter.setPen(_LABEL)
                label = format_cm(mm)
                if self.horizontal:
                    painter.drawText(QRectF(pos + 3, 1, 60, 12), Qt.AlignmentFlag.AlignLeft, label)
                else:
                    painter.save()
                    painter.translate(1, pos + 3)
                    painter.rotate(90)
                    painter.drawText(QRectF(0, -12, 60, 12), Qt.AlignmentFlag.AlignLeft, label)
                    painter.restore()
                painter.setPen(QPen(_TICK, 0))

        if self.cursor_scene_pos is not None:
            value = self.cursor_scene_pos.x() if self.horizontal else self.cursor_scene_pos.y()
            pos = self._to_ruler(value)
            painter.setPen(QPen(_MARKER, 1))
            if self.horizontal:
                painter.drawLine(QPointF(pos, 0), QPointF(pos, thickness))
            else:
                painter.drawLine(QPointF(0, pos), QPointF(thickness, pos))

        # Separator towards the canvas.
        painter.setPen(QPen(QColor(30, 30, 32), 1))
        if self.horizontal:
            painter.drawLine(0, thickness - 1, length, thickness - 1)
        else:
            painter.drawLine(thickness - 1, 0, thickness - 1, length)
        painter.end()


class RulerFrame(QWidget):
    """The canvas view with a ruler on top and on the left."""

    def __init__(self, view, parent=None):
        super().__init__(parent)
        self.view = view
        self.top_ruler = Ruler(view, Qt.Orientation.Horizontal)
        self.left_ruler = Ruler(view, Qt.Orientation.Vertical)
        corner = QLabel("cm")
        corner.setFixedSize(RULER_THICKNESS, RULER_THICKNESS)
        corner.setAlignment(Qt.AlignmentFlag.AlignCenter)
        corner.setStyleSheet(
            f"background: {_BACKGROUND.name()}; color: {_LABEL.name()}; font-size: 7pt;"
        )

        layout = QGridLayout(self)
        layout.setContentsMargins(0, 0, 0, 0)
        layout.setSpacing(0)
        layout.addWidget(corner, 0, 0)
        layout.addWidget(self.top_ruler, 0, 1)
        layout.addWidget(self.left_ruler, 1, 0)
        layout.addWidget(view, 1, 1)

        view.viewChanged.connect(self._update_rulers)
        view.cursorMoved.connect(self._set_cursor)

    def _update_rulers(self) -> None:
        self.top_ruler.update()
        self.left_ruler.update()

    def _set_cursor(self, scene_pos) -> None:
        self.top_ruler.set_cursor(scene_pos)
        self.left_ruler.set_cursor(scene_pos)

    def set_rulers_visible(self, visible: bool) -> None:
        for widget in (self.top_ruler, self.left_ruler, self.layout().itemAtPosition(0, 0).widget()):
            widget.setVisible(visible)
