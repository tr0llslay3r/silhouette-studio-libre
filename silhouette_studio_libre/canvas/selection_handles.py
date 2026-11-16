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
from shiboken6 import isValid
from PySide6.QtGui import QBrush, QColor, QPen
from PySide6.QtWidgets import QGraphicsItem, QGraphicsRectItem

from silhouette_studio_libre.canvas.shapes import scene_geometry_rect
from silhouette_studio_libre.canvas.transforms import group_scene_rect, scale_rect_into_group, set_item_scene_rect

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
        self._drag_start_group_rect: QRectF | None = None
        self._drag_start_item_rects: dict = {}

    def mousePressEvent(self, event):
        items = self._controller.targets
        if items:
            self._drag_start_group_rect = group_scene_rect(items)
            self._drag_start_item_rects = {item: scene_geometry_rect(item) for item in items}
        event.accept()

    def mouseMoveEvent(self, event):
        if not self._controller.targets or self._drag_start_group_rect is None:
            return
        rect = QRectF(self._drag_start_group_rect)
        fx, fy = _ANCHORS[self.anchor]
        pos = event.scenePos()
        if self._controller.snap is not None:
            # Only the axes this handle moves along (an edge handle moves
            # one edge), and never onto the shapes being resized.
            pos = self._controller.snap(
                pos,
                event.modifiers(),
                exclude=self._controller.targets,
                snap_x=fx != 0.5,
                snap_y=fy != 0.5,
            )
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
            set_item_scene_rect(item, scale_rect_into_group(old_item_rect, self._drag_start_group_rect, rect))
        self._controller.refresh()
        event.accept()

    def mouseReleaseEvent(self, event):
        if self._controller.snap_done is not None:
            self._controller.snap_done()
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
        # Set by the view: snap(point, modifiers, exclude, snap_x, snap_y)
        # -> point, and snap_done() to hide the snap guides again.
        self.snap = None
        self.snap_done = None
        scene.selectionChanged.connect(self._on_selection_changed)

    def _on_selection_changed(self) -> None:
        if not isValid(self.scene):  # the scene is being torn down
            return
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

    def is_handle(self, item) -> bool:
        return item in self._handles.values()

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
        rect = group_scene_rect(self.targets)
        for anchor, handle in self._handles.items():
            fx, fy = _ANCHORS[anchor]
            handle.setPos(rect.left() + fx * rect.width(), rect.top() + fy * rect.height())
