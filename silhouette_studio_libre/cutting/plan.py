"""Turning the design into a cut job: which lines get cut, in what order,
in which direction, and roughly how long it takes.

Kept free of any UI and of the USB layer, so the cut preview shows
exactly the job that will later be sent to the cutter.

Order:
- by line type: draw first, then score, then cut -- the material has to
  stay in one piece while it's drawn on and scored;
- within a line type, inner contours before the contours around them
  (the hole of an "O" before its outline, a window before the house):
  once an outline is cut, what's inside it can shift on the mat and the
  inner cuts would come out wrong;
- otherwise nearest next, so the knife travels as little as possible.
  Closed contours start at their point nearest the knife; open paths are
  cut from whichever end is nearer.
"""

from __future__ import annotations

import math
from dataclasses import dataclass, field

from PySide6.QtCore import QPointF, QRectF
from PySide6.QtGui import QPainterPath

from silhouette_studio_libre.canvas.line_type import LineType
from silhouette_studio_libre.canvas.shapes import item_geometry_path

# Line types in the order they are processed; NO_CUT never is.
LINE_TYPE_ORDER = (LineType.DRAW, LineType.SCORE, LineType.CUT)
# How closely curves are followed when turned into the short straight
# moves a cutter makes (mm). Far below what the blade can resolve.
FLATTEN_TOLERANCE_MM = 0.05
# Lifting and lowering the tool between strokes (seconds), for the
# estimate. A rough figure; the real one depends on the machine.
TOOL_CHANGE_SECONDS = 0.25

Point = tuple[float, float]


@dataclass
class Stroke:
    """One continuous tool-down movement."""

    points: list[Point]
    line_type: LineType
    closed: bool
    order: int = 0  # 1-based position in the job

    @property
    def start(self) -> Point:
        return self.points[0]

    @property
    def end(self) -> Point:
        return self.points[-1]

    @property
    def length(self) -> float:
        return _polyline_length(self.points)


@dataclass
class CutPlan:
    strokes: list[Stroke]
    origin: Point = (0.0, 0.0)  # where the tool starts and returns to
    outside_media: int = 0  # strokes that leave the mat/roll

    @property
    def cut_length(self) -> float:
        return sum(stroke.length for stroke in self.strokes)

    def length_by_type(self) -> dict[LineType, float]:
        lengths: dict[LineType, float] = {}
        for stroke in self.strokes:
            lengths[stroke.line_type] = lengths.get(stroke.line_type, 0.0) + stroke.length
        return lengths

    def travel_moves(self) -> list[tuple[Point, Point]]:
        """Tool-up moves: from the origin to the first stroke, between
        strokes, and back to the origin at the end."""
        moves = []
        position = self.origin
        for stroke in self.strokes:
            moves.append((position, stroke.start))
            position = stroke.end
        if self.strokes:
            moves.append((position, self.origin))
        return moves

    @property
    def travel_length(self) -> float:
        return sum(_distance(a, b) for a, b in self.travel_moves())

    def estimated_seconds(self, speed_cm_per_s: float, passes: int = 1) -> float:
        """Rough duration: every stroke `passes` times at the given speed
        (the material preset's speed setting is about cm/s), travel once,
        plus lifting the tool between strokes."""
        speed_mm = max(speed_cm_per_s, 0.1) * 10
        passes = max(1, passes)
        drawing = self.cut_length * passes / speed_mm
        travel = self.travel_length / speed_mm
        return drawing + travel + len(self.strokes) * passes * TOOL_CHANGE_SECONDS


# -- geometry helpers -------------------------------------------------------------


def _distance(a: Point, b: Point) -> float:
    return math.hypot(b[0] - a[0], b[1] - a[1])


def _polyline_length(points: list[Point]) -> float:
    return sum(_distance(a, b) for a, b in zip(points, points[1:]))


def _bounds(points: list[Point]) -> tuple[float, float, float, float]:
    xs = [p[0] for p in points]
    ys = [p[1] for p in points]
    return min(xs), min(ys), max(xs), max(ys)


def _contains_point(polygon: list[Point], point: Point) -> bool:
    """Even-odd ray casting."""
    x, y = point
    inside = False
    j = len(polygon) - 1
    for i in range(len(polygon)):
        xi, yi = polygon[i]
        xj, yj = polygon[j]
        if (yi > y) != (yj > y) and x < (xj - xi) * (y - yi) / (yj - yi) + xi:
            inside = not inside
        j = i
    return inside


def _flatten_cubic(p0: Point, p1: Point, p2: Point, p3: Point, tolerance: float, out: list[Point], depth=0) -> None:
    """Append points approximating the cubic (excluding p0) by recursive
    subdivision until it is flat within tolerance."""
    # Flatness: how far the control points stray from the chord.
    dx, dy = p3[0] - p0[0], p3[1] - p0[1]
    chord = math.hypot(dx, dy)
    if chord > 1e-12:
        d1 = abs((p1[0] - p3[0]) * dy - (p1[1] - p3[1]) * dx) / chord
        d2 = abs((p2[0] - p3[0]) * dy - (p2[1] - p3[1]) * dx) / chord
        flat = d1 + d2
    else:
        flat = _distance(p0, p1) + _distance(p0, p2)
    if flat <= tolerance * 4 / 3 or depth >= 16:
        out.append(p3)
        return
    mid = lambda a, b: ((a[0] + b[0]) / 2, (a[1] + b[1]) / 2)  # noqa: E731
    p01, p12, p23 = mid(p0, p1), mid(p1, p2), mid(p2, p3)
    p012, p123 = mid(p01, p12), mid(p12, p23)
    centre = mid(p012, p123)
    _flatten_cubic(p0, p01, p012, centre, tolerance, out, depth + 1)
    _flatten_cubic(centre, p123, p23, p3, tolerance, out, depth + 1)


def flatten_path(path: QPainterPath, tolerance: float = FLATTEN_TOLERANCE_MM) -> list[tuple[list[Point], bool]]:
    """The path's subpaths as polylines (with whether each is closed),
    curves followed within `tolerance`."""
    result: list[tuple[list[Point], bool]] = []
    current: list[Point] = []

    def finish():
        if len(current) >= 2:
            closed = _distance(current[0], current[-1]) < 1e-6
            if closed:
                current[-1] = current[0]
            result.append((list(current), closed and len(current) > 2))

    i = 0
    count = path.elementCount()
    while i < count:
        element = path.elementAt(i)
        kind = element.type
        if kind == QPainterPath.ElementType.MoveToElement:
            finish()
            current = [(element.x, element.y)]
            i += 1
        elif kind == QPainterPath.ElementType.LineToElement:
            point = (element.x, element.y)
            if not current or point != current[-1]:
                current.append(point)
            i += 1
        elif kind == QPainterPath.ElementType.CurveToElement:
            c1 = (element.x, element.y)
            c2 = (path.elementAt(i + 1).x, path.elementAt(i + 1).y)
            end = (path.elementAt(i + 2).x, path.elementAt(i + 2).y)
            _flatten_cubic(current[-1], c1, c2, end, tolerance, current)
            i += 3
        else:
            i += 1
    finish()
    return result


# -- planning ------------------------------------------------------------------------


@dataclass
class _Contour:
    points: list[Point]
    closed: bool
    line_type: LineType
    bounds: tuple[float, float, float, float] = field(init=False)
    children: int = 0  # contours inside this one not yet cut
    parents: list["_Contour"] = field(default_factory=list)

    def __post_init__(self):
        self.bounds = _bounds(self.points)

    def bounds_distance(self, point: Point) -> float:
        """Lower bound for the distance from point to any of its points."""
        left, top, right, bottom = self.bounds
        dx = max(left - point[0], 0.0, point[0] - right)
        dy = max(top - point[1], 0.0, point[1] - bottom)
        return math.hypot(dx, dy)

    def best_entry(self, point: Point) -> tuple[float, int, bool]:
        """(distance, start index, reversed) of the cheapest way to start
        this contour from point."""
        if self.closed:
            best = min(range(len(self.points) - 1), key=lambda k: _distance(point, self.points[k]))
            return _distance(point, self.points[best]), best, False
        to_start, to_end = _distance(point, self.points[0]), _distance(point, self.points[-1])
        return (to_end, 0, True) if to_end < to_start else (to_start, 0, False)

    def as_stroke(self, start_index: int, reverse: bool) -> Stroke:
        if self.closed:
            ring = self.points[:-1]
            points = ring[start_index:] + ring[:start_index]
            points.append(points[0])
        else:
            points = list(reversed(self.points)) if reverse else list(self.points)
        return Stroke(points, self.line_type, self.closed)


def _link_containment(contours: list[_Contour]) -> None:
    """parents/children: which contours lie inside which closed ones."""
    closed = [c for c in contours if c.closed]
    for inner in contours:
        left, top, right, bottom = inner.bounds
        for outer in closed:
            if outer is inner:
                continue
            o_left, o_top, o_right, o_bottom = outer.bounds
            if not (o_left <= left and o_top <= top and right <= o_right and bottom <= o_bottom):
                continue
            # Same bounds both ways (two copies on top of each other):
            # neither is "inside", or each would wait for the other.
            if (o_left, o_top, o_right, o_bottom) == (left, top, right, bottom):
                continue
            probe = inner.points[0]
            if _contains_point(outer.points, probe):
                inner.parents.append(outer)
                outer.children += 1


def _order(contours: list[_Contour], position: Point) -> tuple[list[Stroke], Point]:
    _link_containment(contours)
    remaining = list(contours)
    strokes = []
    while remaining:
        available = [c for c in remaining if c.children == 0]
        if not available:  # can't happen with a proper nesting; never hang
            available = remaining
        available.sort(key=lambda c: c.bounds_distance(position))
        best = None
        for contour in available:
            if best is not None and contour.bounds_distance(position) >= best[0]:
                break
            entry = contour.best_entry(position)
            if best is None or entry[0] < best[0]:
                best = (entry[0], contour, entry[1], entry[2])
        _, contour, start_index, reverse = best
        stroke = contour.as_stroke(start_index, reverse)
        strokes.append(stroke)
        position = stroke.end
        remaining.remove(contour)
        for parent in contour.parents:
            parent.children -= 1
    return strokes, position


def plan_cut(items, media_rect: QRectF | None = None, origin: Point = (0.0, 0.0)) -> CutPlan:
    """The cut job for the given shape items (any order)."""
    by_type: dict[LineType, list[_Contour]] = {line_type: [] for line_type in LINE_TYPE_ORDER}
    for item in items:
        line_type = item.line_type
        if line_type not in by_type:
            continue  # no-cut lines are for show only
        for points, closed in flatten_path(item_geometry_path(item)):
            by_type[line_type].append(_Contour(points, closed, line_type))

    strokes: list[Stroke] = []
    position = origin
    for line_type in LINE_TYPE_ORDER:
        ordered, position = _order(by_type[line_type], position)
        strokes.extend(ordered)
    for number, stroke in enumerate(strokes, start=1):
        stroke.order = number

    outside = 0
    if media_rect is not None:
        tolerance = 1e-6
        allowed = media_rect.adjusted(-tolerance, -tolerance, tolerance, tolerance)
        outside = sum(
            1 for stroke in strokes if any(not allowed.contains(QPointF(x, y)) for x, y in stroke.points)
        )
    return CutPlan(strokes, origin, outside)
