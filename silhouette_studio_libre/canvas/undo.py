"""Snapshot-based undo/redo.

Each recorded step stores the complete list of shape states before and
after, rather than one hand-written QUndoCommand per kind of edit. At the
size of a cutting design that's cheap, and it means every edit -- including
ones added later -- is undoable just by calling record() afterwards, with
no per-edit inverse logic to get wrong.

record() is diff-based: calling it when nothing actually changed (a click
on empty canvas, a line-type change with nothing selected) pushes nothing.
"""

from dataclasses import dataclass, field

from PySide6.QtCore import QRectF
from PySide6.QtGui import QColor, QPainterPath, QTransform, QUndoCommand, QUndoStack

from silhouette_studio_libre.canvas.line_type import LineType
from silhouette_studio_libre.canvas.shapes import EllipseShapeItem, PathShapeItem, RectShapeItem, TextShapeItem


@dataclass(frozen=True)
class _ShapeState:
    key: tuple
    kind: str = field(compare=False)
    geometry: object = field(compare=False)
    pos: tuple = field(compare=False)
    line_type: LineType = field(compare=False)
    line_rgba: int = field(compare=False)
    fill_rgba: int = field(compare=False)
    group_path: tuple = field(compare=False)
    corner_radius: float = field(default=0.0, compare=False)
    # For text: (text, TextStyle, QTransform) to keep it editable.
    text: tuple | None = field(default=None, compare=False)


def _path_key(path: QPainterPath) -> tuple:
    elements = (path.elementAt(i) for i in range(path.elementCount()))
    return (path.fillRule().value, tuple((el.type.value, el.x, el.y) for el in elements))


def _transform_key(transform: QTransform) -> tuple:
    return (transform.m11(), transform.m12(), transform.m21(), transform.m22(), transform.dx(), transform.dy())


def capture(scene) -> tuple:
    """All shape states, bottom-to-top, so restoring preserves stacking."""
    states = []
    for item in reversed(scene.shape_items()):
        if isinstance(item, (RectShapeItem, EllipseShapeItem)):
            kind = "rect" if isinstance(item, RectShapeItem) else "ellipse"
            geometry = QRectF(item.rect())
            geometry_key = (geometry.x(), geometry.y(), geometry.width(), geometry.height())
            if isinstance(item, RectShapeItem):
                geometry_key += (item.corner_radius,)
        else:
            kind = "text" if isinstance(item, TextShapeItem) else "path"
            geometry = QPainterPath(item.path())
            geometry_key = _path_key(geometry)
            if kind == "text":
                geometry_key += (item.text, item.style, _transform_key(item.text_transform))
        pos = (item.pos().x(), item.pos().y())
        line_rgba, fill_rgba = item.line_color.rgba(), item.fill_color.rgba()
        key = (kind, geometry_key, pos, item.line_type.value, line_rgba, fill_rgba, item.group_path)
        radius = item.corner_radius if isinstance(item, RectShapeItem) else 0.0
        text = (item.text, item.style, QTransform(item.text_transform)) if kind == "text" else None
        states.append(
            _ShapeState(key, kind, geometry, pos, item.line_type, line_rgba, fill_rgba, item.group_path, radius, text)
        )
    return tuple(states)


def restore(scene, snapshot: tuple) -> None:
    scene.clear_shapes()
    item_classes = {"rect": RectShapeItem, "ellipse": EllipseShapeItem, "path": PathShapeItem}
    for state in snapshot:
        attributes = {
            "line_color": QColor.fromRgba(state.line_rgba),
            "fill_color": QColor.fromRgba(state.fill_rgba),
            "group_path": state.group_path,
        }
        if state.kind == "text":
            text, style, text_transform = state.text
            item = TextShapeItem(
                text, style, text_transform, state.line_type, path=QPainterPath(state.geometry), **attributes
            )
        else:
            geometry = QRectF(state.geometry) if state.kind in ("rect", "ellipse") else QPainterPath(state.geometry)
            item = item_classes[state.kind](geometry, state.line_type, **attributes)
        if state.kind == "rect":
            item.corner_radius = state.corner_radius
        item.setPos(*state.pos)
        scene.addItem(item)


_MERGEABLE_ID = 1


class _SnapshotCommand(QUndoCommand):
    def __init__(self, history: "UndoHistory", before: tuple, after: tuple, label: str, merge: bool = False):
        super().__init__(label)
        self._history = history
        self._before = before
        self._after = after
        self._merge = merge
        # QUndoStack.push() calls redo() immediately, but the scene is
        # already in the "after" state at that point -- skip that one.
        self._pushed = False

    def id(self) -> int:
        return _MERGEABLE_ID if self._merge else -1

    def mergeWith(self, other: QUndoCommand) -> bool:
        # QUndoStack only asks when ids match and never merges into the
        # saved (clean) state, so unsaved-change tracking stays correct.
        if self.text() != other.text():
            return False
        self._after = other._after
        return True

    def redo(self) -> None:
        if not self._pushed:
            self._pushed = True
            return
        self._history._restore(self._after)

    def undo(self) -> None:
        self._history._restore(self._before)


class UndoHistory:
    def __init__(self, scene, parent=None):
        self.scene = scene
        self.stack = QUndoStack(parent)
        self._last = capture(scene)

    def record(self, label: str, merge: bool = False) -> None:
        """merge=True folds consecutive steps with the same label into one
        undo step -- e.g. holding an arrow key to nudge."""
        current = capture(self.scene)
        if current == self._last:
            return
        self.stack.push(_SnapshotCommand(self, self._last, current, label, merge))
        self._last = current

    def reset(self) -> None:
        """Forget all history, e.g. after opening or starting a project."""
        self.stack.clear()
        self._last = capture(self.scene)

    def _restore(self, snapshot: tuple) -> None:
        restore(self.scene, snapshot)
        self._last = snapshot
