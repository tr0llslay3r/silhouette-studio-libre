"""Line-type definitions: cut/score/draw/no-cut, stored as a plain custom
SVG attribute rather than inferred from stroke color.

Line color and fill color are a separate, user-settable concern (see
ShapeMixin in shapes.py) -- they're for previewing what the finished piece
will actually look like, matching Silhouette Studio's fill/line color
panel. So the line *type* can't also be color-coded; it's shown via dash
pattern instead (solid/dashed/dotted/dash-dot), which stays legible
regardless of whatever color the user picks.
"""

from enum import Enum

from PySide6.QtCore import QT_TRANSLATE_NOOP, QCoreApplication, Qt


class LineType(str, Enum):
    CUT = "cut"
    SCORE = "score"
    DRAW = "draw"
    NO_CUT = "no_cut"


LINE_TYPE_DASH_STYLES = {
    LineType.CUT: Qt.PenStyle.SolidLine,
    LineType.SCORE: Qt.PenStyle.DashLine,
    LineType.DRAW: Qt.PenStyle.DotLine,
    LineType.NO_CUT: Qt.PenStyle.DashDotLine,
}

# English; show them through line_type_label(), which translates.
LINE_TYPE_LABELS = {
    LineType.CUT: QT_TRANSLATE_NOOP("LineType", "Cut"),
    LineType.SCORE: QT_TRANSLATE_NOOP("LineType", "Score"),
    LineType.DRAW: QT_TRANSLATE_NOOP("LineType", "Draw"),
    LineType.NO_CUT: QT_TRANSLATE_NOOP("LineType", "No cut"),
}


def line_type_label(line_type: LineType) -> str:
    return QCoreApplication.translate("LineType", LINE_TYPE_LABELS[line_type])

# Namespace used for the custom attribute we stamp onto SVG elements so a
# project round-trips losslessly without needing a different file format.
SSL_NAMESPACE = "https://github.com/tr0llslay3r/silhouette-studio-libre"
SSL_LINE_TYPE_ATTR = "data-ssl-line-type"
