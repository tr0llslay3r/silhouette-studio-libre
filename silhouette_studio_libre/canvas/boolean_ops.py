"""Combining shapes like cookie cutters: weld, subtract, intersect, exclude.

Built on QPainterPath's own boolean operations, so no extra dependency.
Trade-off: Qt flattens curves into line segments along the way (a 5cm
circle comes out as ~50 segments, ~0.05mm off the true arc), which is well
below what a blade can resolve. If that ever matters for large shapes,
skia-pathops keeps curves and would be the drop-in replacement here.
"""

from dataclasses import dataclass
from enum import Enum

from PySide6.QtGui import QPainterPath


class BooleanOp(Enum):
    WELD = "weld"
    SUBTRACT = "subtract"
    INTERSECT = "intersect"
    EXCLUDE = "exclude"


BOOLEAN_OP_LABELS = {
    BooleanOp.WELD: "Weld",
    BooleanOp.SUBTRACT: "Subtract",
    BooleanOp.INTERSECT: "Intersect",
    BooleanOp.EXCLUDE: "Exclude",
}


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
