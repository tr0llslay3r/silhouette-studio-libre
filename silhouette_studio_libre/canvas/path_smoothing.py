"""Turn jittery polylines (freehand strokes, traced outlines, DXF
polylines) into a few smooth cubic Bézier curves.

A freehand stroke is one point per mouse-move event: hundreds of tiny
straight segments, which a cutter reproduces as a visibly jagged line.
smooth_polyline() fits curves to them instead:

1. drop near-duplicate points,
2. split at sharp corners, so they stay corners instead of being rounded
   off,
3. fit each piece with cubic Béziers by least squares, splitting a piece
   at its worst point until every curve stays within the tolerance.

Where a curve meets nothing (the stroke's ends, a corner) its handle is
solved for freely. Only where two fitted curves meet is the direction
pinned, so they join smoothly, and that direction is taken from the curve
already fitted there, not from the jittery points.
"""

from __future__ import annotations

import math

import numpy as np
from PySide6.QtCore import QPointF
from PySide6.QtGui import QPainterPath

# A turn sharper than this (between the directions into and out of a
# point, measured over a short window) is kept as a corner.
CORNER_ANGLE_DEG = 60.0
_MAX_REPARAMETERIZE = 12
# Jitter is averaged out over this many tolerances of arc length on each
# side of a point (see _denoise).
_DENOISE_REACH = 2.0
_MAX_DEPTH = 40

Point = tuple[float, float]


def _sub(a: Point, b: Point) -> Point:
    return a[0] - b[0], a[1] - b[1]


def _add(a: Point, b: Point) -> Point:
    return a[0] + b[0], a[1] + b[1]


def _mul(a: Point, s: float) -> Point:
    return a[0] * s, a[1] * s


def _dot(a: Point, b: Point) -> float:
    return a[0] * b[0] + a[1] * b[1]


def _length(a: Point) -> float:
    return math.hypot(a[0], a[1])


def _normalized(a: Point) -> Point:
    length = _length(a)
    return (a[0] / length, a[1] / length) if length > 1e-12 else (0.0, 0.0)


# -- preparing the points -------------------------------------------------------


def _dedupe(points: list[Point], min_distance: float) -> list[Point]:
    """Drop points closer than min_distance to the previously kept one,
    keeping the very last point so the stroke still ends where it did."""
    if not points:
        return []
    kept = [points[0]]
    for point in points[1:]:
        if _length(_sub(point, kept[-1])) >= min_distance:
            kept.append(point)
    if points[-1] != kept[-1]:
        if len(kept) > 1:
            kept[-1] = points[-1]
        else:
            kept.append(points[-1])
    return kept


def _turn_at(points: list[Point], i: int, window: float) -> float:
    """1 - cos of the turn at points[i], with the directions in and out
    measured over about `window` of arc length (so jitter on a straight
    stretch doesn't look like a corner). 0 = straight, 2 = reversal."""
    n = len(points)
    before = i
    while before > 0 and _length(_sub(points[i], points[before])) < window:
        before -= 1
    after = i
    while after < n - 1 and _length(_sub(points[after], points[i])) < window:
        after += 1
    incoming = _normalized(_sub(points[i], points[before]))
    outgoing = _normalized(_sub(points[after], points[i]))
    if incoming == (0.0, 0.0) or outgoing == (0.0, 0.0):
        return 0.0
    return 1.0 - _dot(incoming, outgoing)


def _corner_indices(points: list[Point], window: float) -> list[int]:
    limit = 1.0 - math.cos(math.radians(CORNER_ANGLE_DEG))
    corners: list[int] = []
    for i in range(1, len(points) - 1):
        turn = _turn_at(points, i, window)
        if turn <= limit:
            continue
        # One corner smeared over neighbouring points: keep the sharpest.
        if corners and _length(_sub(points[i], points[corners[-1]])) < window:
            if turn > _turn_at(points, corners[-1], window):
                corners[-1] = i
        else:
            corners.append(i)
    return corners


def _denoise(points: list[Point], reach: float) -> list[Point]:
    """Average each point with its neighbours within `reach` of arc
    length on either side; the two end points stay put.

    Without this the fitted curves would be pinned to raw, jittery points
    wherever a piece is split, and on a stroke whose jitter is about the
    tolerance every split would need further splits. Precise input (DXF
    polylines, traced outlines) whose points are further apart than
    `reach` is left unchanged.
    """
    n = len(points)
    if n < 3 or reach <= 0:
        return list(points)
    arc = [0.0]
    for a, b in zip(points, points[1:]):
        arc.append(arc[-1] + _length(_sub(b, a)))
    result = [points[0]]
    low = high = 0
    for i in range(1, n - 1):
        # Symmetric window, shrunk near the ends so they don't drag the
        # average sideways.
        r = min(reach, arc[i] - arc[0], arc[-1] - arc[i])
        while arc[low] < arc[i] - r:
            low += 1
        high = max(high, i)
        while high + 1 < n and arc[high + 1] <= arc[i] + r:
            high += 1
        window = points[low : high + 1]
        result.append((sum(p[0] for p in window) / len(window), sum(p[1] for p in window) / len(window)))
    result.append(points[-1])
    return result


# -- Bézier evaluation ------------------------------------------------------------


def _bezier(ctrl: list[Point], t: float) -> Point:
    mt = 1 - t
    a, b, c, d = mt * mt * mt, 3 * mt * mt * t, 3 * mt * t * t, t * t * t
    return (
        a * ctrl[0][0] + b * ctrl[1][0] + c * ctrl[2][0] + d * ctrl[3][0],
        a * ctrl[0][1] + b * ctrl[1][1] + c * ctrl[2][1] + d * ctrl[3][1],
    )


def _bezier_d1(ctrl: list[Point], t: float) -> Point:
    mt = 1 - t
    return _add(
        _add(_mul(_sub(ctrl[1], ctrl[0]), 3 * mt * mt), _mul(_sub(ctrl[2], ctrl[1]), 6 * mt * t)),
        _mul(_sub(ctrl[3], ctrl[2]), 3 * t * t),
    )


def _bezier_d2(ctrl: list[Point], t: float) -> Point:
    first = _add(_sub(ctrl[2], _mul(ctrl[1], 2)), ctrl[0])
    second = _add(_sub(ctrl[3], _mul(ctrl[2], 2)), ctrl[1])
    return _add(_mul(first, 6 * (1 - t)), _mul(second, 6 * t))


# -- fitting ---------------------------------------------------------------------


def _chord_parameters(points: list[Point]) -> list[float]:
    """Initial curve parameter per point: its share of the arc length."""
    distances = [0.0]
    for a, b in zip(points, points[1:]):
        distances.append(distances[-1] + _length(_sub(b, a)))
    total = distances[-1]
    if total <= 0:
        return [i / (len(points) - 1) for i in range(len(points))]
    return [d / total for d in distances]


def _generate_bezier(
    points: list[Point], params: list[float], tan_start: Point | None, tan_end: Point | None
) -> list[Point]:
    """Least-squares cubic through both end points.

    An end with a tangent gets its handle along that direction (only the
    handle length is solved for); an end with None gets a free handle.
    """
    first, last = points[0], points[-1]
    t = np.asarray(params)
    mt = 1 - t
    b0, b1, b2, b3 = mt**3, 3 * mt * mt * t, 3 * mt * t * t, t**3
    pts = np.asarray(points)
    target = pts - np.outer(b0, first) - np.outer(b3, last)

    columns = []  # each: (2N,) column of the design matrix, x rows then y rows
    if tan_start is None:
        columns += [np.concatenate([b1, 0 * b1]), np.concatenate([0 * b1, b1])]
    else:
        columns.append(np.concatenate([b1 * tan_start[0], b1 * tan_start[1]]))
        target -= np.outer(b1, first)
    if tan_end is None:
        columns += [np.concatenate([b2, 0 * b2]), np.concatenate([0 * b2, b2])]
    else:
        columns.append(np.concatenate([b2 * tan_end[0], b2 * tan_end[1]]))
        target -= np.outer(b2, last)

    design = np.stack(columns, axis=1)
    rhs = np.concatenate([target[:, 0], target[:, 1]])
    chord = _length(_sub(last, first))
    try:
        solution, *_ = np.linalg.lstsq(design, rhs, rcond=None)
    except np.linalg.LinAlgError:
        solution = None

    def fallback_start() -> Point:
        direction = tan_start if tan_start is not None else _normalized(_sub(last, first))
        return _add(first, _mul(direction, chord / 3))

    def fallback_end() -> Point:
        direction = tan_end if tan_end is not None else _normalized(_sub(first, last))
        return _add(last, _mul(direction, chord / 3))

    if solution is None or not np.all(np.isfinite(solution)):
        return [first, fallback_start(), fallback_end(), last]

    values = list(solution)
    if tan_start is None:
        c1 = (values.pop(0), values.pop(0))
    else:
        alpha = values.pop(0)
        # A backwards or vanishing handle along a pinned tangent would
        # make a cusp; use the usual third-of-the-chord instead.
        c1 = _add(first, _mul(tan_start, alpha)) if alpha > 1e-6 * chord else fallback_start()
    if tan_end is None:
        c2 = (values.pop(0), values.pop(0))
    else:
        alpha = values.pop(0)
        c2 = _add(last, _mul(tan_end, alpha)) if alpha > 1e-6 * chord else fallback_end()
    return [first, c1, c2, last]


def _max_error(points: list[Point], ctrl: list[Point], params: list[float]) -> tuple[float, int]:
    worst, worst_index = 0.0, len(points) // 2
    for i, (point, t) in enumerate(zip(points, params)):
        distance = _length(_sub(_bezier(ctrl, t), point))
        if distance > worst:
            worst, worst_index = distance, i
    return worst, worst_index


def _reparameterize(points: list[Point], ctrl: list[Point], params: list[float]) -> list[float]:
    """One Newton step per point towards the parameter of the closest
    point on the curve."""
    result = []
    for point, t in zip(points, params):
        diff = _sub(_bezier(ctrl, t), point)
        d1 = _bezier_d1(ctrl, t)
        d2 = _bezier_d2(ctrl, t)
        denominator = _dot(d1, d1) + _dot(diff, d2)
        if abs(denominator) > 1e-12:
            t -= _dot(diff, d1) / denominator
        result.append(min(1.0, max(0.0, t)))
    # Keep the parameters in order; Newton can swap neighbours on tight bends.
    for i in range(1, len(result)):
        result[i] = max(result[i], result[i - 1])
    return result


def _fit(
    points: list[Point],
    tan_start: Point | None,
    tan_end: Point | None,
    tolerance: float,
    out: list[list[Point]],
    depth: int = 0,
) -> None:
    """Append cubic segments for `points` to `out`.

    tan_start points from the first point into the curve; tan_end points
    from the last point back into it. None = no constraint.
    """
    if len(points) == 2:
        third = _length(_sub(points[1], points[0])) / 3.0
        forward = _normalized(_sub(points[1], points[0]))
        start_dir = tan_start if tan_start is not None else forward
        end_dir = tan_end if tan_end is not None else _mul(forward, -1)
        out.append([points[0], _add(points[0], _mul(start_dir, third)), _add(points[1], _mul(end_dir, third)), points[1]])
        return

    params = _chord_parameters(points)
    ctrl = _generate_bezier(points, params, tan_start, tan_end)
    error, split = _max_error(points, ctrl, params)
    if error > tolerance:
        for _ in range(_MAX_REPARAMETERIZE):
            params = _reparameterize(points, ctrl, params)
            ctrl = _generate_bezier(points, params, tan_start, tan_end)
            error, split = _max_error(points, ctrl, params)
            if error <= tolerance:
                break
    if error <= tolerance or depth >= _MAX_DEPTH or len(points) < 4:
        out.append(ctrl)
        return

    split = min(max(split, 1), len(points) - 2)
    # Both halves must leave the split point in the same direction; take
    # it from the (smooth) curve just fitted rather than from the noisy
    # neighbouring points.
    direction = _normalized(_bezier_d1(ctrl, params[split]))
    if direction == (0.0, 0.0):
        direction = _normalized(_sub(points[split + 1], points[split - 1]))
    _fit(points[: split + 1], tan_start, _mul(direction, -1), tolerance, out, depth + 1)
    _fit(points[split:], direction, tan_end, tolerance, out, depth + 1)


def _seam_direction(points: list[Point], reach: float) -> Point | None:
    """For a closed outline whose start is no corner: the direction of the
    outline through its start point, from a free fit across the seam."""
    ring = points[:-1]  # last point repeats the first
    n = len(ring)
    if n < 4:
        return None
    before, travelled, i = [], 0.0, 0
    while travelled < reach and i < n // 2:
        i += 1
        travelled += _length(_sub(ring[-i + 1] if i > 1 else ring[0], ring[-i]))
        before.append(ring[-i])
    after, travelled, j = [], 0.0, 0
    while travelled < reach and j < n // 2:
        j += 1
        travelled += _length(_sub(ring[j], ring[j - 1]))
        after.append(ring[j])
    window = [*reversed(before), ring[0], *after]
    if len(window) < 4:
        return None
    params = _chord_parameters(window)
    ctrl = _generate_bezier(window, params, None, None)
    direction = _normalized(_bezier_d1(ctrl, params[len(before)]))
    return direction if direction != (0.0, 0.0) else None


def fit_curves(points: list[Point], tolerance: float, closed: bool = False) -> list[list[Point]]:
    """Cubic Bézier segments (each [p0, c1, c2, p3]) approximating the
    polyline within `tolerance`, with sharp corners kept. For a closed
    outline, points[-1] should equal points[0]."""
    points = _dedupe(points, tolerance * 0.25)
    if len(points) < 2:
        return []
    window = tolerance * 4
    corners = _corner_indices(points, window)

    tan_start = tan_end = None
    if closed and len(points) > 3:
        if _turn_at(points[-2:-1] + points[:2], 1, 0) <= 1.0 - math.cos(math.radians(CORNER_ANGLE_DEG)):
            seam = _seam_direction(points, tolerance * 30)
            if seam is not None:
                tan_start, tan_end = seam, _mul(seam, -1)

    cuts = [0, *corners, len(points) - 1]
    segments: list[list[Point]] = []
    for index, (start, end) in enumerate(zip(cuts, cuts[1:])):
        piece = _denoise(points[start : end + 1], tolerance * _DENOISE_REACH)
        if len(piece) < 2:
            continue
        first_piece, last_piece = index == 0, index == len(cuts) - 2
        _fit(
            piece,
            tan_start if first_piece else None,
            tan_end if last_piece else None,
            tolerance,
            segments,
        )
    return segments


# -- QPainterPath interface ------------------------------------------------------


def _subpaths(path: QPainterPath) -> list[tuple[list[Point], bool]]:
    """The path's subpaths as flattened point lists, with whether each is
    closed (ends where it started)."""
    result = []
    for polygon in path.toSubpathPolygons():
        points = [(p.x(), p.y()) for p in polygon]
        if len(points) < 2:
            continue
        closed = len(points) > 2 and _length(_sub(points[0], points[-1])) < 1e-6
        result.append((points, closed))
    return result


def smooth_polyline(points: list[Point], tolerance: float, closed: bool = False) -> QPainterPath:
    path = QPainterPath()
    segments = fit_curves(points, tolerance, closed)
    if not segments:
        if points:
            path.moveTo(*points[0])
            for point in points[1:]:
                path.lineTo(*point)
        return path
    path.moveTo(*segments[0][0])
    for _, c1, c2, end in segments:
        path.cubicTo(QPointF(*c1), QPointF(*c2), QPointF(*end))
    if closed:
        path.closeSubpath()
    return path


def smooth_path(path: QPainterPath, tolerance: float) -> QPainterPath:
    """Every subpath of `path` refitted; closed subpaths stay closed and
    the fill rule is kept (holes stay holes)."""
    result = QPainterPath()
    result.setFillRule(path.fillRule())
    for points, closed in _subpaths(path):
        result.addPath(smooth_polyline(points, tolerance, closed))
    return result


def on_curve_points(path: QPainterPath) -> list[QPointF]:
    """The path's nodes: move/line targets and curve end points, without
    curve control points. (Qt stores a cubic as CurveToElement = first
    control point, then two CurveToDataElements = second control point and
    end point.)"""
    nodes = []
    i = 0
    count = path.elementCount()
    while i < count:
        element = path.elementAt(i)
        if element.type == QPainterPath.ElementType.CurveToElement:
            end = path.elementAt(i + 2)
            nodes.append(QPointF(end.x, end.y))
            i += 3
        else:
            nodes.append(QPointF(element.x, element.y))
            i += 1
    return nodes


def node_count(path: QPainterPath) -> int:
    return len(on_curve_points(path))
