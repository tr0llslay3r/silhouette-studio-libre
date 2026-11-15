"""Resize handles drawn around the current selection.

Eight small squares (corners + edge midpoints) that stay a constant pixel
size regardless of zoom (ItemIgnoresTransformations) and, when dragged,
resize the selected shape item(s) by remapping their bounding box. A
single selected item is just the one-item case of the general
multi-selection logic below: the handles always frame the union bounding
box of the whole selection, and a drag rescales every selected item's
position and size proportionally within that box.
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


def _group_scene_rect(items) -> QRectF:
    """Union bounding rect, in scene coordinates, of several items' true
    (pen-width-excluding) geometry."""
    rect = scene_geometry_rect(items[0])
    for item in items[1:]:
        rect = rect.united(scene_geometry_rect(item))
    return rect


def _scale_rect_into_group(old_item_rect: QRectF, old_group_rect: QRectF, new_group_rect: QRectF) -> QRectF:
    """Map one item's rect from the old group bounding box into the new
    one: both its size and its position within the group scale together.
    This is what "resize a multi-selection as a group" means -- items
    don't just grow in place, they also move apart/together.
    """
    sx = new_group_rect.width() / old_group_rect.width() if old_group_rect.width() else 1.0
    sy = new_group_rect.height() / old_group_rect.height() if old_group_rect.height() else 1.0
    left = new_group_rect.left() + (old_item_rect.left() - old_group_rect.left()) * sx
    top = new_group_rect.top() + (old_item_rect.top() - old_group_rect.top()) * sy
    return QRectF(left, top, old_item_rect.width() * sx, old_item_rect.height() * sy)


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
        self._drag_start_group_rect: QRectF | None = None
        self._drag_start_item_rects: dict = {}

    def mousePressEvent(self, event):
        items = self._controller.targets
        if items:
            self._drag_start_group_rect = _group_scene_rect(items)
            self._drag_start_item_rects = {item: scene_geometry_rect(item) for item in items}
        event.accept()

    def mouseMoveEvent(self, event):
        if not self._controller.targets or self._drag_start_group_rect is None:
            return
        rect = QRectF(self._drag_start_group_rect)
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
            rect = _lock_aspect_ratio(rect, self._drag_start_group_rect, fx, fy)

        if rect.width() < 2 or rect.height() < 2:
            return

        for item, old_item_rect in self._drag_start_item_rects.items():
            new_item_rect = _scale_rect_into_group(old_item_rect, self._drag_start_group_rect, rect)
            top_left_local = item.mapFromScene(new_item_rect.topLeft())
            bottom_right_local = item.mapFromScene(new_item_rect.bottomRight())
            set_item_local_rect(item, QRectF(top_left_local, bottom_right_local).normalized())
        self._controller.refresh()
        event.accept()

    def mouseReleaseEvent(self, event):
        self._drag_start_group_rect = None
        self._drag_start_item_rects = {}
        event.accept()


class SelectionHandleController:
    """Owns the 8 handle items for the current selection -- one item, or a
    multi-selection resized together as a group."""

    def __init__(self, scene):
        self.scene = scene
        self.targets: list = []
        self._handles: dict[str, _ResizeHandle] = {}
        scene.selectionChanged.connect(self._on_selection_changed)

    def _on_selection_changed(self) -> None:
        new_targets = self.scene.selectedItems()
        if set(new_targets) == set(self.targets):
            self.refresh()
            return
        self._clear_handles()
        self.targets = new_targets
        if self.targets:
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
        """Re-sync handle positions to the selection's current union
        bounding box.

        Called after any resize drag, and should also be called by the
        view after a plain item move, since moving an item doesn't go
        through this controller.
        """
        if not self.targets:
            return
        rect = _group_scene_rect(self.targets)
        for anchor, handle in self._handles.items():
            fx, fy = _ANCHORS[anchor]
            handle.setPos(rect.left() + fx * rect.width(), rect.top() + fy * rect.height())
