"""Combining shapes like cookie cutters: weld, subtract, intersect, exclude.

Built on QPainterPath's own boolean operations, so no extra dependency.
Trade-off: Qt flattens curves into line segments along the way (a 5cm
circle comes out as ~50 segments, ~0.05mm off the true arc), which is well
below what a blade can resolve. If that ever matters for large shapes,
skia-pathops keeps curves and would be the drop-in replacement here.
"""

from dataclasses import dataclass
from enum import Enum

from PySide6.QtCore import QT_TRANSLATE_NOOP, QCoreApplication, QPointF, Qt
from PySide6.QtGui import QPainterPath, QPainterPathStroker, QPolygonF

# Fragments thinner than this are float noise from the curve flattening
# along shared edges, not real pieces anyone would want to cut.
_MIN_FRAGMENT_AREA_MM2 = 0.01


class BooleanOp(Enum):
    WELD = "weld"
    SUBTRACT = "subtract"
    INTERSECT = "intersect"
    EXCLUDE = "exclude"


# English (also the undo labels); show them through boolean_op_label().
BOOLEAN_OP_LABELS = {
    BooleanOp.WELD: QT_TRANSLATE_NOOP("BooleanOp", "Weld"),
    BooleanOp.SUBTRACT: QT_TRANSLATE_NOOP("BooleanOp", "Subtract"),
    BooleanOp.INTERSECT: QT_TRANSLATE_NOOP("BooleanOp", "Intersect"),
    BooleanOp.EXCLUDE: QT_TRANSLATE_NOOP("BooleanOp", "Exclude"),
}


def boolean_op_label(op: BooleanOp) -> str:
    return QCoreApplication.translate("BooleanOp", BOOLEAN_OP_LABELS[op])


@dataclass(frozen=True)
class BooleanOutcome:
    applied: bool
    closed_open_paths: bool


def combine(paths: list[QPainterPath], op: BooleanOp) -> QPainterPath:
    """Combine paths ordered bottom-to-top. For SUBTRACT the bottom-most
    path is the base and every path above it is cut out of it, like a
    cookie cutter pressed into dough."""
    if len(paths) < 2:
        raise ValueError("combine() needs at least two paths")

    if op is BooleanOp.SUBTRACT:
        cutters = paths[1]
        for path in paths[2:]:
            cutters = cutters.united(path)
        return paths[0].subtracted(cutters).simplified()

    result = paths[0]
    for path in paths[1:]:
        if op is BooleanOp.WELD:
            result = result.united(path)
        elif op is BooleanOp.INTERSECT:
            result = result.intersected(path)
        else:
            result = result.united(path).subtracted(result.intersected(path))
    return result.simplified()


def fragment(paths: list[QPainterPath]) -> list[tuple[QPainterPath, int]]:
    """Split overlapping paths (ordered bottom-to-top) into every distinct
    region they form, each as its own piece.

    Returns (piece, owner) pairs, where owner is the index of the topmost
    input path covering that piece -- the one whose color you saw there on
    screen before fragmenting. Disconnected parts of a region become
    separate pieces; holes stay attached to the outline around them.
    """
    if len(paths) < 2:
        raise ValueError("fragment() needs at least two paths")

    pieces: list[tuple[QPainterPath, int]] = []
    for index, path in enumerate(paths):
        updated = []
        remainder = path
        for piece, owner in pieces:
            overlap = piece.intersected(path)
            outside = piece.subtracted(path)
            if not overlap.isEmpty():
                updated.append((overlap, index))
            if not outside.isEmpty():
                updated.append((outside, owner))
            remainder = remainder.subtracted(piece)
        if not remainder.isEmpty():
            updated.append((remainder, index))
        pieces = updated

    return [
        (component, owner)
        for piece, owner in pieces
        for component in split_components(piece.simplified())
    ]


def split_components(path: QPainterPath) -> list[QPainterPath]:
    """Split a path into its separate pieces, keeping each hole with the
    outline that surrounds it.

    Every closed ring's nesting depth (how many other rings contain it)
    decides its role: even depth is an outline, odd depth is a hole in the
    ring one level up that contains it.
    """
    rings = _rings(path)
    polygons = [ring.toFillPolygon() for ring in rings]
    depths = _nesting_depths(polygons)

    components = []
    for i, ring in enumerate(rings):
        if depths[i] % 2:
            continue
        holes = [
            j
            for j in range(len(rings))
            if depths[j] == depths[i] + 1 and polygons[i].containsPoint(polygons[j][0], Qt.FillRule.OddEvenFill)
        ]
        area = abs(_shoelace(polygons[i])) - sum(abs(_shoelace(polygons[j])) for j in holes)
        if area < _MIN_FRAGMENT_AREA_MM2:
            continue
        component = QPainterPath()
        component.setFillRule(Qt.FillRule.OddEvenFill)
        component.addPath(ring)
        for j in holes:
            component.addPath(rings[j])
        components.append(component)
    return components


def outer_outline(path: QPainterPath) -> QPainterPath:
    """Only the outermost rings of path: holes and anything nested inside
    them are dropped -- Silhouette's "trace outer edge"."""
    rings = _rings(path)
    depths = _nesting_depths([ring.toFillPolygon() for ring in rings])
    result = QPainterPath()
    result.setFillRule(Qt.FillRule.OddEvenFill)
    for ring, depth in zip(rings, depths):
        if depth == 0:
            result.addPath(ring)
    return result


def _nesting_depths(polygons: list[QPolygonF]) -> list[int]:
    """For each ring, how many other rings contain it."""
    return [
        sum(
            1
            for j, other in enumerate(polygons)
            if j != i and other.containsPoint(polygons[i][0], Qt.FillRule.OddEvenFill)
        )
        for i in range(len(polygons))
    ]


def _rings(path: QPainterPath) -> list[QPainterPath]:
    rings = []
    current = None
    i = 0
    count = path.elementCount()
    while i < count:
        el = path.elementAt(i)
        if el.type == QPainterPath.ElementType.MoveToElement:
            if current is not None and current.elementCount() > 1:
                current.closeSubpath()
                rings.append(current)
            current = QPainterPath(QPointF(el.x, el.y))
            i += 1
        elif el.type == QPainterPath.ElementType.CurveToElement:
            c2, end = path.elementAt(i + 1), path.elementAt(i + 2)
            current.cubicTo(el.x, el.y, c2.x, c2.y, end.x, end.y)
            i += 3
        else:
            current.lineTo(el.x, el.y)
            i += 1
    if current is not None and current.elementCount() > 1:
        current.closeSubpath()
        rings.append(current)
    return rings


def _shoelace(polygon: QPolygonF) -> float:
    points = [polygon[k] for k in range(polygon.size())]
    return 0.5 * sum(a.x() * b.y() - b.x() * a.y() for a, b in zip(points, points[1:] + points[:1]))


def offset_paths(paths: list[QPainterPath], distance: float, round_corners: bool = True) -> QPainterPath:
    """One outline offset by distance mm around all paths together:
    positive grows (e.g. a sticker border), negative shrinks.

    Closed shapes are welded first and then offset, which is what you want
    for shrinking: two overlapping shapes shrink as their combined outline,
    not each on its own. Open paths (freehand strokes) have no area to
    grow from -- they get a band around the line instead of being closed
    implicitly, and contribute nothing to an inward offset.
    """
    stroker = QPainterPathStroker()
    stroker.setWidth(2 * abs(distance))
    stroker.setJoinStyle(Qt.PenJoinStyle.RoundJoin if round_corners else Qt.PenJoinStyle.MiterJoin)
    stroker.setCapStyle(Qt.PenCapStyle.RoundCap if round_corners else Qt.PenCapStyle.SquareCap)
    stroker.setMiterLimit(4.0)  # keeps fairly sharp corners sharp; only very acute ones get beveled

    closed = [path for path in paths if not has_open_subpath(path)]
    open_paths = [path for path in paths if has_open_subpath(path)]

    result = QPainterPath()
    if closed:
        welded = closed[0]
        for path in closed[1:]:
            welded = welded.united(path)
        band = stroker.createStroke(welded)
        result = welded.united(band) if distance > 0 else welded.subtracted(band)
    if distance > 0:
        for path in open_paths:
            result = result.united(stroker.createStroke(path))
    return result.simplified()


def has_open_subpath(path: QPainterPath, tolerance: float = 1e-6) -> bool:
    """True if any subpath doesn't end where it started (e.g. a freehand
    stroke). Qt implicitly closes those in boolean operations, which the
    user should be told about rather than be surprised by."""
    start = last = None
    for i in range(path.elementCount()):
        el = path.elementAt(i)
        if el.type == QPainterPath.ElementType.MoveToElement:
            if start is not None and _distance(start, last) > tolerance:
                return True
            start = last = (el.x, el.y)
        else:
            last = (el.x, el.y)
    return start is not None and _distance(start, last) > tolerance


def _distance(a: tuple, b: tuple) -> float:
    return ((a[0] - b[0]) ** 2 + (a[1] - b[1]) ** 2) ** 0.5
