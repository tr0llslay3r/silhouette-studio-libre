"""Text outlines. A cutter cuts the outline, not the glyph, so text is
always shown and cut as its outline; TextShapeItem (in shapes.py) also
keeps the text and font, so it can still be edited until it is converted
to a plain path.
"""

from dataclasses import dataclass

from PySide6.QtCore import QPointF
from PySide6.QtGui import QFont, QPainterPath

# Distance between baselines, as a multiple of the text height.
LINE_SPACING = 1.25


@dataclass(frozen=True)
class TextStyle:
    family: str
    height_mm: float
    bold: bool = False
    italic: bool = False

    def font(self) -> QFont:
        font = QFont(self.family)
        font.setPointSizeF(self.height_mm)
        font.setBold(self.bold)
        font.setItalic(self.italic)
        return font

    @classmethod
    def from_font(cls, font: QFont) -> "TextStyle":
        return cls(font.family(), font.pointSizeF(), font.bold(), font.italic())


def build_text_path(text: str, font: QFont, origin: QPointF) -> QPainterPath:
    """The outline of `text` set in `font`, the first line's baseline
    starting at `origin` (scene coordinates, i.e. millimetres). Further
    lines (separated by newlines) go below, left-aligned.

    QPainterPath.addText scales glyphs directly by QFont.pointSizeF with no
    DPI conversion involved (there's no paint device in play here), so a
    pointSizeF of e.g. 20 produces glyphs ~20 units tall. We lean on that:
    the text dialog's "height" field is honest millimetres, fed straight
    into pointSizeF, keeping this app's single mm-everywhere unit system
    instead of introducing typographic points as a second unit.
    """
    path = QPainterPath()
    advance = font.pointSizeF() * LINE_SPACING
    for index, line in enumerate(text.split("\n")):
        if line:
            path.addText(QPointF(0, index * advance), font, line)
    path.translate(origin)
    return path
