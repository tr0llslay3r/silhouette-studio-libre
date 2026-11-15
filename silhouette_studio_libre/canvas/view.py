from enum import Enum

from PySide6.QtCore import QPointF, QRectF, Qt
from PySide6.QtGui import QPainter, QPainterPath
from PySide6.QtWidgets import QGraphicsView

from silhouette_studio_libre.canvas.boolean_ops import (
    BOOLEAN_OP_LABELS,
    BooleanOp,
    BooleanOutcome,
    combine,
    fragment,
    has_open_subpath,
)
from silhouette_studio_libre.canvas.line_type import LineType
from silhouette_studio_libre.canvas.scene import CanvasScene
from silhouette_studio_libre.canvas.selection_handles import SelectionHandleController
from silhouette_studio_libre.canvas.shapes import (
    DEFAULT_FILL_COLOR,
    DEFAULT_LINE_COLOR,
    clone_shape_item,
    item_geometry_path,
)
from silhouette_studio_libre.canvas.text_dialog import TextInputDialog
from silhouette_studio_libre.canvas.text_shape import build_text_path
from silhouette_studio_libre.canvas.undo import UndoHistory

# How far apart (mm) successive Ctrl+D duplicates or Ctrl+V pastes land, so
# they don't stack exactly on top of the original and go unnoticed.
_DUPLICATE_OFFSET_MM = 10.0


class Tool(Enum):
    SELECT = "select"
    RECT = "rect"
    ELLIPSE = "ellipse"
    PATH = "path"
    TEXT = "text"


class CanvasView(QGraphicsView):
    """Drag-to-create shapes when a draw tool is active; otherwise plain
    Qt rubber-band selection + item move, which QGraphicsView gives for
    free via drag mode + the items' own ItemIsMovable/ItemIsSelectable
    flags.
    """

    def __init__(self, scene: CanvasScene, parent=None):
        super().__init__(scene, parent)
        self.setRenderHint(QPainter.RenderHint.Antialiasing)
        self.setDragMode(QGraphicsView.DragMode.RubberBandDrag)
        self.tool = Tool.SELECT
        self.default_line_type = LineType.CUT
        self.default_line_color = DEFAULT_LINE_COLOR
        self.default_fill_color = DEFAULT_FILL_COLOR
        self.selection_controller = SelectionHandleController(scene)
        self.history = UndoHistory(scene, self)
        self._draw_start: QPointF | None = None
        self._draw_item = None
        self._clipboard: list = []
        self._paste_count = 0

    def fit_mat(self) -> None:
        """Frame the whole mat in the viewport, with a little breathing
        room, instead of opening zoomed into an arbitrary corner of the
        scene."""
        mat = self.scene().mat
        width, height = mat.size_mm()
        padding = max(width, height) * 0.05
        self.fitInView(QRectF(-padding, -padding, width + 2 * padding, height + 2 * padding), Qt.AspectRatioMode.KeepAspectRatio)

    def set_tool(self, tool: Tool) -> None:
        self.tool = tool
        self.setDragMode(
            QGraphicsView.DragMode.RubberBandDrag if tool is Tool.SELECT else QGraphicsView.DragMode.NoDrag
        )

    # -- shape creation -------------------------------------------------

    def mousePressEvent(self, event):
        if self.tool is Tool.SELECT:
            super().mousePressEvent(event)
            self.selection_controller.refresh()
            return

        if self.tool is Tool.TEXT:
            self._prompt_for_text(self.mapToScene(event.position().toPoint()))
            event.accept()
            return

        self._draw_start = self.mapToScene(event.position().toPoint())
        colors = self._default_color_kwargs()
        if self.tool is Tool.RECT:
            self._draw_item = self.scene().add_rect(
                QRectF(self._draw_start, self._draw_start), self.default_line_type, **colors
            )
        elif self.tool is Tool.ELLIPSE:
            self._draw_item = self.scene().add_ellipse(
                QRectF(self._draw_start, self._draw_start), self.default_line_type, **colors
            )
        elif self.tool is Tool.PATH:
            path = QPainterPath(self._draw_start)
            self._draw_item = self.scene().add_path(path, self.default_line_type, **colors)
        event.accept()

    def _default_color_kwargs(self) -> dict:
        return {"line_color": self.default_line_color, "fill_color": self.default_fill_color}

    def mouseMoveEvent(self, event):
        if self.tool is Tool.SELECT:
            super().mouseMoveEvent(event)
            self.selection_controller.refresh()
            return

        if self._draw_item is None or self._draw_start is None:
            return
        pos = self.mapToScene(event.position().toPoint())
        if self.tool in (Tool.RECT, Tool.ELLIPSE):
            self._draw_item.setRect(QRectF(self._draw_start, pos).normalized())
        elif self.tool is Tool.PATH:
            path = self._draw_item.path()
            path.lineTo(pos)
            self._draw_item.setPath(path)
        event.accept()

    def mouseReleaseEvent(self, event):
        if self.tool is Tool.SELECT:
            super().mouseReleaseEvent(event)
            self.selection_controller.refresh()
            # A drag-move or a resize-handle drag both end here; a plain
            # click or rubber-band selection changes nothing and records
            # nothing (record() is diff-based).
            self.history.record("Move/resize")
            return

        if self._draw_item is not None:
            self.scene().clearSelection()
            self._draw_item.setSelected(True)
        self._draw_start = None
        self._draw_item = None
        self.set_tool(Tool.SELECT)
        self.history.record("Add shape")
        event.accept()

    # -- text: one-shot dialog, converted straight to a path -------------

    def _prompt_for_text(self, scene_pos: QPointF) -> None:
        result = TextInputDialog.get_text_and_font(self)
        self.set_tool(Tool.SELECT)
        if result is not None:
            text, font = result
            self.add_text_item(scene_pos, text, font)

    def add_text_item(self, scene_pos: QPointF, text: str, font):
        """Split out from _prompt_for_text so this can be driven directly
        (tests, or any future non-dialog entry point) without going
        through the modal QDialog."""
        path = build_text_path(text, font, scene_pos)
        item = self.scene().add_path(path, self.default_line_type, **self._default_color_kwargs())
        self.scene().clearSelection()
        item.setSelected(True)
        self.history.record("Add text")
        return item

    # -- copy / paste / duplicate -----------------------------------------

    def _select_only(self, items: list) -> None:
        self.scene().clearSelection()
        for item in items:
            item.setSelected(True)

    def copy_selection(self) -> None:
        selected = self.selected_shapes_bottom_to_top()
        if not selected:
            return
        self._clipboard = [clone_shape_item(item) for item in selected]
        self._paste_count = 0

    def paste_clipboard(self) -> None:
        if not self._clipboard:
            return
        self._paste_count += 1
        offset = QPointF(_DUPLICATE_OFFSET_MM, _DUPLICATE_OFFSET_MM) * self._paste_count
        pasted = []
        for template in self._clipboard:
            clone = clone_shape_item(template)
            clone.setPos(clone.pos() + offset)
            self.scene().addItem(clone)
            pasted.append(clone)
        self._select_only(pasted)
        self.history.record("Paste")

    def duplicate_selection(self) -> None:
        """Ctrl+D: clone the current selection in place, independent of
        whatever is (or isn't) on the clipboard."""
        selected = self.selected_shapes_bottom_to_top()
        if not selected:
            return
        offset = QPointF(_DUPLICATE_OFFSET_MM, _DUPLICATE_OFFSET_MM)
        duplicates = []
        for item in selected:
            clone = clone_shape_item(item)
            clone.setPos(clone.pos() + offset)
            self.scene().addItem(clone)
            duplicates.append(clone)
        self._select_only(duplicates)
        self.history.record("Duplicate")

    def delete_selection(self) -> None:
        selected = self.selected_shapes_bottom_to_top()
        if not selected:
            return
        for item in selected:
            self.scene().removeItem(item)
        self.history.record("Delete")

    # -- stacking order ---------------------------------------------------
    #
    # Every shape keeps zValue 1; stacking is purely insertion order. So
    # reordering means re-inserting the shapes in the new order, which also
    # keeps newly drawn shapes landing on top -- with z-values, a new z=1
    # shape would end up underneath anything ever raised above it.

    def bring_to_front(self) -> None:
        order = self.shapes_bottom_to_top()
        selected = [item for item in order if item.isSelected()]
        self._restack([item for item in order if not item.isSelected()] + selected)

    def send_to_back(self) -> None:
        order = self.shapes_bottom_to_top()
        selected = [item for item in order if item.isSelected()]
        self._restack(selected + [item for item in order if not item.isSelected()])

    def bring_forward(self) -> None:
        order = self.shapes_bottom_to_top()
        for i in range(len(order) - 2, -1, -1):
            if order[i].isSelected() and not order[i + 1].isSelected():
                order[i], order[i + 1] = order[i + 1], order[i]
        self._restack(order)

    def send_backward(self) -> None:
        order = self.shapes_bottom_to_top()
        for i in range(1, len(order)):
            if order[i].isSelected() and not order[i - 1].isSelected():
                order[i], order[i - 1] = order[i - 1], order[i]
        self._restack(order)

    def shapes_bottom_to_top(self) -> list:
        return list(reversed(self.scene().shape_items()))

    def _restack(self, new_bottom_to_top: list) -> None:
        if new_bottom_to_top == self.shapes_bottom_to_top():
            return
        selected = [item for item in new_bottom_to_top if item.isSelected()]
        for item in new_bottom_to_top:
            self.scene().removeItem(item)
        for item in new_bottom_to_top:
            self.scene().addItem(item)
        self._select_only(selected)
        self.history.record("Arrange")

    # -- combining shapes (weld / subtract / intersect / exclude) ----------

    def selected_shapes_bottom_to_top(self) -> list:
        return [item for item in reversed(self.scene().items()) if item.isSelected() and hasattr(item, "line_type")]

    def apply_boolean(self, op: BooleanOp) -> BooleanOutcome:
        """Replace the selected shapes with one combined path. The result
        takes line type and colors from the bottom-most shape -- the base
        that the others are welded onto or cut out of."""
        items = self.selected_shapes_bottom_to_top()
        if len(items) < 2:
            return BooleanOutcome(applied=False, closed_open_paths=False)

        paths = [item_geometry_path(item) for item in items]
        closed_open_paths = any(has_open_subpath(path) for path in paths)
        result = combine(paths, op)
        if result.isEmpty():
            return BooleanOutcome(applied=False, closed_open_paths=closed_open_paths)

        base = items[0]
        for item in items:
            self.scene().removeItem(item)
        combined = self.scene().add_path(
            result, base.line_type, line_color=base.line_color, fill_color=base.fill_color
        )
        self._select_only([combined])
        self.history.record(BOOLEAN_OP_LABELS[op])
        return BooleanOutcome(applied=True, closed_open_paths=closed_open_paths)

    def apply_fragment(self) -> BooleanOutcome:
        """Replace the selected shapes with every separate piece their
        overlaps form. Each piece keeps the style of the topmost shape
        covering it, so the result looks the same as before -- just cut
        apart."""
        items = self.selected_shapes_bottom_to_top()
        if len(items) < 2:
            return BooleanOutcome(applied=False, closed_open_paths=False)

        paths = [item_geometry_path(item) for item in items]
        closed_open_paths = any(has_open_subpath(path) for path in paths)
        pieces = fragment(paths)
        if not pieces:
            return BooleanOutcome(applied=False, closed_open_paths=closed_open_paths)

        for item in items:
            self.scene().removeItem(item)
        new_items = []
        for path, owner in pieces:
            source = items[owner]
            new_items.append(
                self.scene().add_path(
                    path, source.line_type, line_color=source.line_color, fill_color=source.fill_color
                )
            )
        self._select_only(new_items)
        self.history.record("Fragment")
        return BooleanOutcome(applied=True, closed_open_paths=closed_open_paths)

    # -- zoom -------------------------------------------------------------

    def wheelEvent(self, event):
        if event.modifiers() & Qt.KeyboardModifier.ControlModifier:
            factor = 1.15 if event.angleDelta().y() > 0 else 1 / 1.15
            self.scale(factor, factor)
            event.accept()
        else:
            super().wheelEvent(event)
