"""Text is converted straight to a cuttable outline on insertion -- there's
no live/editable text object in this app, matching how a cutter actually
uses text (it cuts the outline, not the glyph).
"""

from PySide6.QtCore import QPointF
from PySide6.QtGui import QFont, QPainterPath


def build_text_path(text: str, font: QFont, origin: QPointF) -> QPainterPath:
    """The outline of `text` set in `font`, placed with its baseline-start
    at `origin` (scene coordinates, i.e. millimetres).

    QPainterPath.addText scales glyphs directly by QFont.pointSizeF with no
    DPI conversion involved (there's no paint device in play here), so a
    pointSizeF of e.g. 20 produces glyphs ~20 units tall. We lean on that:
    the text dialog's "height" field is honest millimetres, fed straight
    into pointSizeF, keeping this app's single mm-everywhere unit system
    instead of introducing typographic points as a second unit.
    """
    path = QPainterPath()
    path.addText(QPointF(0, 0), font, text)
    path.translate(origin)
    return path
