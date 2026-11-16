"""The node-edit tool: click a shape to show its nodes, then drag nodes or
handles, double-click the outline to add a node, double-click a node to
toggle corner/smooth, Delete/Backspace to remove the selected node, Esc to
stop editing that shape.

Hit testing is done here, in screen pixels, rather than through marker
items with their own mouse handlers -- the markers are purely visual.
Rect/ellipse shapes are only converted to paths on their first actual
edit, so merely clicking one in this tool changes nothing.
"""

import math

from PySide6.QtCore import QPointF, Qt
from shiboken6 import isValid
from PySide6.QtGui import QBrush, QColor, QPainterPath, QPen
from PySide6.QtWidgets import QGraphicsEllipseItem, QGraphicsItem, QGraphicsPathItem, QGraphicsRectItem

from silhouette_studio_libre.canvas.node_editing import EditablePath, NodeRef
from silhouette_studio_libre.canvas.shapes import PathShapeItem, TextShapeItem, item_local_path

_HIT_PX = 7
_OUTLINE_SAMPLES = 40  # per segment, for finding where a double-click hits the outline
_MARKER_PX = 7
_OVERLAY_Z = 998
_COLOR = QColor("#2a82da")

EDIT_KEYS = {Qt.Key.Key_Delete, Qt.Key.Key_Backspace, Qt.Key.Key_Escape}


class NodeEditTool:
    def __init__(self, view):
        self.view = view
        self.target = None
        self.model: EditablePath | None = None
        self.selected: NodeRef | None = None
        self._drag = None  # (kind, ref, keep_smooth, anchor grab offset) while dragging
        self._outline_item = None
        self._handles_item = None
        self._anchor_markers: list = []
        self._handle_markers: list = []
        # Undo/redo rebuilds the shapes, which would leave us editing a
        # shape that's no longer in the scene.
        view.history.stack.indexChanged.connect(self._drop_target_if_gone)

    # -- events from the view ----------------------------------------------

    def press(self, view_pos: QPointF, modifiers) -> None:
        hit = self._hit_marker(view_pos)
        if hit is not None:
            kind, ref = hit
            self.selected = ref
            keep_smooth = (
                kind != "anchor"
                and self.model.is_smooth(ref)
                and not modifiers & Qt.KeyboardModifier.AltModifier
            )
            # For an anchor: its offset from the mouse, so it moves with the
            # mouse without jumping onto it. Handles go where the mouse is.
            grab = self.model.node(ref).anchor - self._to_local(view_pos) if kind == "anchor" else None
            self._drag = (kind, ref, keep_smooth, grab)
            self._refresh()
            return
        shape = self._shape_at(view_pos)
        if shape is not self.target:
            self._set_target(shape)
        else:
            self.selected = None
            self._refresh()

    def move(self, view_pos: QPointF, modifiers=Qt.KeyboardModifier.NoModifier) -> None:
        if self._drag is None:
            return
        kind, ref, keep_smooth, grab = self._drag
        local = self._to_local(view_pos)
        if kind == "anchor":
            # grab = anchor minus mouse at the press: the anchor would sit
            # at mouse + grab, and that unsnapped spot is what snaps. (Not
            # the current, possibly snapped, anchor: that would stick to a
            # target and drift away from the mouse.)
            wanted = local + grab
            snapped = self.target.mapFromScene(
                self.view.snap_scene_point(self.target.mapToScene(wanted), modifiers, exclude=[self.target])
            )
            anchor = self.model.node(ref).anchor
            if snapped == anchor:
                return
            self._before_edit()
            self.model.move_anchor(ref, snapped - anchor)
        else:
            self._before_edit()
            self.model.move_handle(ref, kind, local, keep_smooth)
        self._apply()

    def release(self) -> None:
        if self._drag is not None:
            self._drag = None
            self.view.history.record("Edit nodes")

    def double_click(self, view_pos: QPointF) -> None:
        if self.target is None:
            return
        hit = self._hit_marker(view_pos)
        if hit is not None and hit[0] == "anchor":
            self._before_edit()
            self.model.toggle_smooth(hit[1])
            self.selected = hit[1]
        else:
            segment_hit = self._hit_outline(view_pos)
            if segment_hit is None:
                return
            self._before_edit()
            self.selected = self.model.insert_node(*segment_hit)
        self._apply(structure_changed=True)
        self.view.history.record("Edit nodes")

    def wants_key(self, key) -> bool:
        if key == Qt.Key.Key_Escape:
            return self.target is not None
        return key in EDIT_KEYS and self.selected is not None

    def key(self, key) -> None:
        if key == Qt.Key.Key_Escape:
            self._set_target(None)
            return
        self._before_edit()
        if self.model.delete_node(self.selected):
            self.selected = None
            self._apply(structure_changed=True)
            self.view.history.record("Edit nodes")

    def deactivate(self) -> None:
        self._set_target(None)

    # -- target ---------------------------------------------------------------

    def _set_target(self, item) -> None:
        self.target = item
        self.model = EditablePath.from_path(item_local_path(item)) if item is not None else None
        self.selected = None
        self._drag = None
        self.view.scene().clearSelection()  # resize handles would just get in the way here
        self._rebuild_overlay()

    def _drop_target_if_gone(self) -> None:
        if not isValid(self.view):  # the window is being torn down
            return
        if self.target is not None and (not isValid(self.target) or self.target.scene() is None):
            self._set_target(None)

    def _before_edit(self) -> None:
        """Swap a rect/ellipse for an equivalent path the first time it's
        actually edited, at the same stacking position."""
        # Plain paths are edited in place. Text becomes a plain path here
        # too: an edited outline no longer matches its text.
        if isinstance(self.target, PathShapeItem) and not isinstance(self.target, TextShapeItem):
            return
        old = self.target
        replacement = PathShapeItem(
            item_local_path(old),
            old.line_type,
            line_color=old.line_color,
            fill_color=old.fill_color,
            group_path=old.group_path,
        )
        replacement.setPos(old.pos())
        order = [replacement if item is old else item for item in self.view.shapes_bottom_to_top()]
        self.view._reinsert(order, [])
        self.target = replacement

    def _apply(self, structure_changed: bool = False) -> None:
        self.target.setPath(self.model.to_path())
        if structure_changed:
            self._rebuild_overlay()
        else:
            self._refresh()

    # -- hit testing ------------------------------------------------------------

    def _to_local(self, view_pos: QPointF) -> QPointF:
        scene_pos = self.view.viewportTransform().inverted()[0].map(view_pos)
        return self.target.mapFromScene(scene_pos)

    def _to_view(self, local: QPointF) -> QPointF:
        return self.view.viewportTransform().map(self.target.mapToScene(local))

    def _shape_at(self, view_pos: QPointF):
        for item in self.view.items(view_pos.toPoint()):
            if hasattr(item, "line_type"):
                return item
        return None

    def _hit_marker(self, view_pos: QPointF):
        if self.model is None:
            return None
        candidates = []
        if self.selected is not None:
            node = self.model.node(self.selected)
            for kind in ("in", "out"):
                handle = getattr(node, f"handle_{kind}")
                if handle is not None:
                    candidates.append((kind, self.selected, handle))
        candidates.extend(("anchor", ref, self.model.node(ref).anchor) for ref in self.model.refs())

        best, best_distance = None, _HIT_PX
        for kind, ref, point in candidates:
            distance = _distance(view_pos, self._to_view(point))
            if distance <= best_distance:
                best, best_distance = (kind, ref), distance
        return best

    def _hit_outline(self, view_pos: QPointF):
        best, best_distance = None, _HIT_PX
        for segment in self.model.segments():
            for k in range(1, _OUTLINE_SAMPLES):
                t = k / _OUTLINE_SAMPLES
                distance = _distance(view_pos, self._to_view(self.model.segment_point(segment, t)))
                if distance < best_distance:
                    best, best_distance = (segment, t), distance
        return best

    # -- overlay ----------------------------------------------------------------

    def _rebuild_overlay(self) -> None:
        scene = self.view.scene()
        for item in [self._outline_item, self._handles_item, *self._anchor_markers, *self._handle_markers]:
            if item is not None:
                scene.removeItem(item)
        self._outline_item = self._handles_item = None
        self._anchor_markers, self._handle_markers = [], []
        if self.target is None:
            return

        outline_pen = QPen(_COLOR, 1.5)
        outline_pen.setCosmetic(True)
        handle_pen = QPen(_COLOR, 1, Qt.PenStyle.DashLine)
        handle_pen.setCosmetic(True)
        self._outline_item = _add(scene, QGraphicsPathItem(), outline_pen)
        self._handles_item = _add(scene, QGraphicsPathItem(), handle_pen)
        half = _MARKER_PX / 2
        for _ref in self.model.refs():
            marker = QGraphicsRectItem(-half, -half, _MARKER_PX, _MARKER_PX)
            marker.setFlag(QGraphicsItem.GraphicsItemFlag.ItemIgnoresTransformations)
            self._anchor_markers.append(_add(scene, marker, QPen(_COLOR, 1)))
        for _ in range(2):
            marker = QGraphicsEllipseItem(-half, -half, _MARKER_PX, _MARKER_PX)
            marker.setFlag(QGraphicsItem.GraphicsItemFlag.ItemIgnoresTransformations)
            marker.setBrush(QBrush(_COLOR))
            self._handle_markers.append(_add(scene, marker, QPen(_COLOR, 1)))
        self._refresh()

    def _refresh(self) -> None:
        """Reposition the existing overlay; cheap enough for every mouse
        move during a drag."""
        if self.target is None:
            return
        to_scene = self.target.mapToScene
        self._outline_item.setPath(self.target.sceneTransform().map(self.model.to_path()))
        for ref, marker in zip(self.model.refs(), self._anchor_markers):
            marker.setPos(to_scene(self.model.node(ref).anchor))
            marker.setBrush(QBrush(_COLOR if ref == self.selected else Qt.GlobalColor.white))

        handle_lines = QPainterPath()
        handles = []
        if self.selected is not None:
            node = self.model.node(self.selected)
            handles = [h for h in (node.handle_in, node.handle_out) if h is not None]
            for handle in handles:
                handle_lines.moveTo(to_scene(node.anchor))
                handle_lines.lineTo(to_scene(handle))
        self._handles_item.setPath(handle_lines)
        for i, marker in enumerate(self._handle_markers):
            marker.setVisible(i < len(handles))
            if i < len(handles):
                marker.setPos(to_scene(handles[i]))


def _add(scene, item, pen: QPen):
    pen.setCosmetic(True)
    item.setPen(pen)
    item.setZValue(_OVERLAY_Z)
    scene.addItem(item)
    return item


def _distance(a: QPointF, b: QPointF) -> float:
    return math.hypot(a.x() - b.x(), a.y() - b.y())
