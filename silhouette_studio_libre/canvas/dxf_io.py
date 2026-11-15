"""DXF import.

Unlike a traced image, a DXF carries exact dimensions, so it's imported
at 1:1 in the file's own units -- never scaled to fit. Three things the
raw file needs before it's useful for cutting:

- Loose segments are joined: CAD drawings often build a rectangle from
  four separate LINEs. Joined, it's one closed outline that can be
  filled, welded, and cut in one pass instead of lifting the blade at
  every corner.
- Closed outlines nested inside each other become one shape with holes
  (a flange with its drill holes), so the preview shows holes as holes.
  The cut contours are the same either way.
- DXF's y axis points up; ours points down.

Block references are exploded; entities that aren't geometry (TEXT,
DIMENSION, ...) are skipped and reported.
"""

from collections import Counter, defaultdict
from dataclasses import dataclass

import ezdxf
from ezdxf import disassemble, recover
from ezdxf.math import Matrix44
from ezdxf.path import Curve3To, Curve4To, LineTo, MoveTo, from_hatch, make_path, single_paths
from PySide6.QtCore import Qt
from PySide6.QtGui import QPainterPath

from silhouette_studio_libre.canvas.boolean_ops import split_components

# $INSUNITS codes -> (millimetres per unit, display name)
_UNITS = {
    1: (25.4, "inches"),
    2: (304.8, "feet"),
    4: (1.0, "mm"),
    5: (10.0, "cm"),
    6: (1000.0, "m"),
    9: (0.0254, "mils"),
    10: (914.4, "yards"),
    14: (100.0, "dm"),
}
# Endpoints closer than this are treated as connected when joining.
JOIN_TOLERANCE_MM = 0.01


class DxfReadError(Exception):
    pass


@dataclass
class DxfDrawing:
    paths: list[QPainterPath]  # in mm, y pointing down, one per resulting shape
    skipped: Counter  # DXF entity type -> how many were skipped
    unit_name: str


def read_dxf(file_path: str) -> DxfDrawing:
    try:
        # recover tolerates the slightly malformed files many CAD exporters write
        doc, _auditor = recover.readfile(file_path)
    except (OSError, ezdxf.DXFError) as error:
        raise DxfReadError(str(error)) from error

    mm_per_unit, unit_name = _UNITS.get(doc.header.get("$INSUNITS", 0), (1.0, "none given, assumed mm"))
    to_mm = Matrix44.scale(mm_per_unit, -mm_per_unit, 1)

    dxf_paths, skipped = [], Counter()
    for entity in disassemble.recursive_decompose(doc.modelspace()):
        try:
            entity_paths = from_hatch(entity) if entity.dxftype() == "HATCH" else [make_path(entity)]
        except TypeError:
            skipped[entity.dxftype()] += 1
            continue
        dxf_paths.extend(path.transform(to_mm) for path in single_paths(entity_paths) if len(path))

    closed, open_chains = _join(dxf_paths, JOIN_TOLERANCE_MM)

    outlines = QPainterPath()
    outlines.setFillRule(Qt.FillRule.OddEvenFill)
    for path in closed:
        outlines.addPath(_to_qpainterpath(path))
    paths = split_components(outlines) if closed else []
    paths.extend(_to_qpainterpath(path) for path in open_chains)
    return DxfDrawing(paths, skipped, unit_name)


def _join(paths, tolerance: float):
    """Chain open paths whose endpoints meet into longer paths, closing
    any chain that ends where it starts. Returns (closed, still_open).

    Endpoints are bucketed on a tolerance-sized grid so this stays linear
    even for drawings made of thousands of loose LINEs.
    """
    closed, pending = [], {}
    for path in paths:
        if path.is_closed or (len(path) > 1 and _near(path.start, path.end, tolerance)):
            closed.append(path)
        else:
            pending[len(pending)] = path

    buckets: dict = defaultdict(set)

    def cell(point):
        return round(point.x / tolerance), round(point.y / tolerance)

    for index, path in pending.items():
        buckets[cell(path.start)].add((index, "start"))
        buckets[cell(path.end)].add((index, "end"))

    def take(index):
        path = pending.pop(index)
        buckets[cell(path.start)].discard((index, "start"))
        buckets[cell(path.end)].discard((index, "end"))
        return path

    def find(point):
        cx, cy = cell(point)
        for dx in (-1, 0, 1):
            for dy in (-1, 0, 1):
                for index, end in buckets[(cx + dx, cy + dy)]:
                    endpoint = pending[index].start if end == "start" else pending[index].end
                    if _near(point, endpoint, tolerance):
                        return index, end
        return None

    still_open = []
    while pending:
        chain = take(next(iter(pending)))
        while (hit := find(chain.end)) is not None:
            index, end = hit
            piece = take(index)
            chain.append_path(piece if end == "start" else piece.reversed())
        while (hit := find(chain.start)) is not None:
            index, end = hit
            piece = take(index)
            piece = piece if end == "end" else piece.reversed()
            piece.append_path(chain)
            chain = piece
        if len(chain) > 1 and _near(chain.start, chain.end, tolerance):
            chain.close()
            closed.append(chain)
        else:
            still_open.append(chain)
    return closed, still_open


def _to_qpainterpath(path) -> QPainterPath:
    qpath = QPainterPath()
    qpath.moveTo(path.start.x, path.start.y)
    for command in path.commands():
        end = command.end
        if isinstance(command, LineTo):
            qpath.lineTo(end.x, end.y)
        elif isinstance(command, Curve4To):
            qpath.cubicTo(command.ctrl1.x, command.ctrl1.y, command.ctrl2.x, command.ctrl2.y, end.x, end.y)
        elif isinstance(command, Curve3To):
            qpath.quadTo(command.ctrl.x, command.ctrl.y, end.x, end.y)
        elif isinstance(command, MoveTo):
            qpath.moveTo(end.x, end.y)
    if path.is_closed:
        qpath.closeSubpath()
    return qpath


def _near(a, b, tolerance: float) -> bool:
    return abs(a.x - b.x) <= tolerance and abs(a.y - b.y) <= tolerance
