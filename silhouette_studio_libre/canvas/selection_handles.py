"""Resize handles drawn around the current selection.

Eight small squares (corners + edge midpoints) that stay a constant pixel
size regardless of zoom (ItemIgnoresTransformations) and, when dragged,
resize the single selected shape item by remapping its bounding box.
"""

from PySide6.QtCore import QRectF, Qt
from PySide6.QtGui import QBrush, QColor, QPen
from PySide6.QtWidgets import QGraphicsItem, QGraphicsRectItem

from silhouette_studio_libre.canvas.shapes import scene_geometry_rect, set_item_local_rect

_HANDLE_SIZE = 8
# anchor name -> (fraction of rect width, fraction of rect height)
_ANCHORS = {
    "tl": (0.0, 0.0),
    "tm": (0.5, 0.0),
    "tr": (1.0, 0.0),
    "ml": (0.0, 0.5),
    "mr": (1.0, 0.5),
    "bl": (0.0, 1.0),
    "bm": (0.5, 1.0),
    "br": (1.0, 1.0),
}


def _lock_aspect_ratio(rect: QRectF, start_rect: QRectF, fx: float, fy: float) -> QRectF:
    """Rescale rect proportionally to start_rect, keeping the corner
    opposite (fx, fy) fixed -- the same corner that stays put during a
    plain (non-aspect-locked) drag, so Shift only adds the constraint
    without changing the anchor point.
    """
    if start_rect.width() <= 0 or start_rect.height() <= 0:
        return rect
    scale = max(rect.width() / start_rect.width(), rect.height() / start_rect.height(), 0.01)
    new_width = start_rect.width() * scale
    new_height = start_rect.height() * scale

    fixed_x = start_rect.left() if fx == 1.0 else start_rect.right()
    fixed_y = start_rect.top() if fy == 1.0 else start_rect.bottom()

    left, right = (fixed_x, fixed_x + new_width) if fx == 1.0 else (fixed_x - new_width, fixed_x)
    top, bottom = (fixed_y, fixed_y + new_height) if fy == 1.0 else (fixed_y - new_height, fixed_y)
    return QRectF(left, top, right - left, bottom - top)


class _ResizeHandle(QGraphicsRectItem):
    def __init__(self, controller: "SelectionHandleController", anchor: str):
        super().__init__(-_HANDLE_SIZE / 2, -_HANDLE_SIZE / 2, _HANDLE_SIZE, _HANDLE_SIZE)
        self._controller = controller
        self.anchor = anchor
        self.setFlag(QGraphicsItem.GraphicsItemFlag.ItemIgnoresTransformations)
        self.setBrush(QBrush(QColor("#2a82da")))
        self.setPen(QPen(Qt.GlobalColor.white))
        self.setZValue(1000)
        self.setCursor(Qt.CursorShape.SizeAllCursor)
        self._drag_start_scene_rect: QRectF | None = None

    def mousePressEvent(self, event):
        item = self._controller.target
        if item is not None:
            self._drag_start_scene_rect = scene_geometry_rect(item)
        event.accept()

    def mouseMoveEvent(self, event):
        item = self._controller.target
        if item is None or self._drag_start_scene_rect is None:
            return
        rect = QRectF(self._drag_start_scene_rect)
        pos = event.scenePos()
        fx, fy = _ANCHORS[self.anchor]
        if fx == 0.0:
            rect.setLeft(pos.x())
        elif fx == 1.0:
            rect.setRight(pos.x())
        if fy == 0.0:
            rect.setTop(pos.y())
        elif fy == 1.0:
            rect.setBottom(pos.y())
        rect = rect.normalized()

        is_corner = fx != 0.5 and fy != 0.5
        if is_corner and event.modifiers() & Qt.KeyboardModifier.ShiftModifier:
            rect = _lock_aspect_ratio(rect, self._drag_start_scene_rect, fx, fy)

        if rect.width() < 2 or rect.height() < 2:
            return
        top_left_local = item.mapFromScene(rect.topLeft())
        bottom_right_local = item.mapFromScene(rect.bottomRight())
        set_item_local_rect(item, QRectF(top_left_local, bottom_right_local).normalized())
        self._controller.refresh()
        event.accept()

    def mouseReleaseEvent(self, event):
        self._drag_start_scene_rect = None
        event.accept()


class SelectionHandleController:
    """Owns the 8 handle items for whichever single item is selected."""

    def __init__(self, scene):
        self.scene = scene
        self.target = None
        self._handles: dict[str, _ResizeHandle] = {}
        scene.selectionChanged.connect(self._on_selection_changed)

    def _on_selection_changed(self) -> None:
        selected = self.scene.selectedItems()
        new_target = selected[0] if len(selected) == 1 else None
        if new_target is self.target:
            self.refresh()
            return
        self._clear_handles()
        self.target = new_target
        if self.target is not None:
            for anchor in _ANCHORS:
                handle = _ResizeHandle(self, anchor)
                self.scene.addItem(handle)
                self._handles[anchor] = handle
            self.refresh()

    def _clear_handles(self) -> None:
        for handle in self._handles.values():
            self.scene.removeItem(handle)
        self._handles.clear()

    def refresh(self) -> None:
        """Re-sync handle positions to the target's current bounding box.

        Called after any resize drag, and should also be called by the view
        after a plain item move, since moving an item doesn't go through
        this controller.
        """
        if self.target is None:
            return
        rect = scene_geometry_rect(self.target)
        for anchor, handle in self._handles.items():
            fx, fy = _ANCHORS[anchor]
            handle.setPos(rect.left() + fx * rect.width(), rect.top() + fy * rect.height())
