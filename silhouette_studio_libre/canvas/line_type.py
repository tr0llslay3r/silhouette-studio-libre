"""Line-type definitions: the local equivalent of Silhouette Studio's
line-color-to-action convention, but explicit and stored as plain SVG
attributes rather than inferred from stroke color."""

from enum import Enum


class LineType(str, Enum):
    CUT = "cut"
    SCORE = "score"
    DRAW = "draw"
    NO_CUT = "no_cut"


LINE_TYPE_COLORS = {
    LineType.CUT: "#ff0000",
    LineType.SCORE: "#0000ff",
    LineType.DRAW: "#000000",
    LineType.NO_CUT: "#999999",
}

LINE_TYPE_LABELS = {
    LineType.CUT: "Cut",
    LineType.SCORE: "Score",
    LineType.DRAW: "Draw",
    LineType.NO_CUT: "No cut",
}

# Namespace used for the custom attribute we stamp onto SVG elements so a
# project round-trips losslessly without needing a different file format.
SSL_NAMESPACE = "https://github.com/tr0llslay3r/silhouette-studio-libre"
SSL_LINE_TYPE_ATTR = "data-ssl-line-type"
