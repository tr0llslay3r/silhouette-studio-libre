from enum import Enum

from PySide6.QtCore import QPointF, QRectF, Qt, Signal
from PySide6.QtGui import QPainter, QPainterPath, QTransform
from PySide6.QtWidgets import QGraphicsView

from silhouette_studio_libre.canvas.boolean_ops import (
    BOOLEAN_OP_LABELS,
    BooleanOp,
    BooleanOutcome,
    combine,
    fragment,
    has_open_subpath,
    offset_paths,
)
from silhouette_studio_libre.canvas.line_type import LineType
from silhouette_studio_libre.canvas.scene import CanvasScene
from silhouette_studio_libre.canvas.selection_handles import SelectionHandleController
from silhouette_studio_libre.canvas.shapes import (
    DEFAULT_FILL_COLOR,
    DEFAULT_LINE_COLOR,
    PathShapeItem,
    clone_shapes,
    item_geometry_path,
    new_group_id,
)
from silhouette_studio_libre.canvas.text_dialog import TextInputDialog
from silhouette_studio_libre.canvas.text_shape import build_text_path
from silhouette_studio_libre.canvas.transforms import (
    Alignment,
    about_center,
    align_units,
    distribute_units,
    group_scene_rect,
    set_group_rect,
    transform_items,
)
from silhouette_studio_libre.canvas.undo import UndoHistory

# How far apart (mm) successive Ctrl+D duplicates or Ctrl+V pastes land, so
# they don't stack exactly on top of the original and go unnoticed.
_DUPLICATE_OFFSET_MM = 10.0

_NUDGE_DIRECTIONS = {
    Qt.Key.Key_Left: (-1, 0),
    Qt.Key.Key_Right: (1, 0),
    Qt.Key.Key_Up: (0, -1),
    Qt.Key.Key_Down: (0, 1),
}
_NUDGE_MM = 1.0
_NUDGE_SHIFT_MM = 10.0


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

    toolChanged = Signal(object)

    def __init__(self, scene: CanvasScene, parent=None):
        super().__init__(scene, parent)
        self.setRenderHint(QPainter.RenderHint.Antialiasing)
        self.setDragMode(QGraphicsView.DragMode.RubberBandDrag)
        self.setFocusPolicy(Qt.FocusPolicy.StrongFocus)  # arrow-key nudging needs keyboard focus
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
        self.toolChanged.emit(tool)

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
        self._clipboard = clone_shapes(selected)
        self._paste_count = 0

    def paste_clipboard(self) -> None:
        if not self._clipboard:
            return
        self._paste_count += 1
        offset = QPointF(_DUPLICATE_OFFSET_MM, _DUPLICATE_OFFSET_MM) * self._paste_count
        pasted = clone_shapes(self._clipboard)  # fresh group ids for every paste
        for clone in pasted:
            clone.setPos(clone.pos() + offset)
            self.scene().addItem(clone)
        self._select_only(pasted)
        self.history.record("Paste")

    def duplicate_selection(self) -> None:
        """Ctrl+D: clone the current selection in place, independent of
        whatever is (or isn't) on the clipboard."""
        selected = self.selected_shapes_bottom_to_top()
        if not selected:
            return
        offset = QPointF(_DUPLICATE_OFFSET_MM, _DUPLICATE_OFFSET_MM)
        duplicates = clone_shapes(selected)
        for clone in duplicates:
            clone.setPos(clone.pos() + offset)
            self.scene().addItem(clone)
        self._select_only(duplicates)
        self.history.record("Duplicate")

    # -- groups ---------------------------------------------------------------

    def group_selection(self) -> None:
        """Ctrl+G: wrap the selection in a new outermost group. Selected
        groups become nested groups rather than being flattened."""
        items = self.selected_shapes_bottom_to_top()
        if len(items) < 2:
            return
        group_id = new_group_id()
        for item in items:
            item.group_path = (group_id, *item.group_path)
        self.history.record("Group")

    def ungroup_selection(self) -> None:
        """Ctrl+Shift+G: remove one level of grouping -- nested groups
        come back out as groups."""
        items = [item for item in self.selected_shapes_bottom_to_top() if item.group_path]
        if not items:
            return
        for item in items:
            item.group_path = item.group_path[1:]
        self.history.record("Ungroup")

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
        self._reinsert(new_bottom_to_top, [item for item in new_bottom_to_top if item.isSelected()])
        self.history.record("Arrange")

    def _reinsert(self, bottom_to_top: list, select: list) -> None:
        """Make the scene's shapes exactly bottom_to_top, in that stacking
        order. Shapes not in the list are dropped -- which is how a rotated
        rect/ellipse gets swapped for its path replacement in place."""
        for item in self.scene().shape_items():
            self.scene().removeItem(item)
        for item in bottom_to_top:
            self.scene().addItem(item)
        self._select_only(select)

    # -- move / flip / rotate / exact size ---------------------------------

    def move_selection(self, dx: float, dy: float, label: str = "Move", merge: bool = False) -> None:
        items = self.selected_shapes_bottom_to_top()
        if not items:
            return
        for item in items:
            item.moveBy(dx, dy)
        self.selection_controller.refresh()
        self.history.record(label, merge=merge)

    def set_selection_rect(self, rect: QRectF) -> None:
        """Move/resize the selection so its bounding box is exactly rect
        (mm, scene coordinates) -- for typed-in sizes."""
        items = self.selected_shapes_bottom_to_top()
        if not items:
            return
        set_group_rect(items, rect)
        self.selection_controller.refresh()
        self.history.record("Transform")

    def selection_units(self) -> list[list]:
        """The selection split into things that move as one: each outermost
        group is one unit, each ungrouped shape is its own."""
        units: dict = {}
        for item in self.selected_shapes_bottom_to_top():
            units.setdefault(item.group_path[0] if item.group_path else id(item), []).append(item)
        return list(units.values())

    def align_selection(self, alignment: Alignment) -> None:
        """Align units to each other -- or, with just one unit selected, to
        the mat/roll, which is how you center a design on the material."""
        units = self.selection_units()
        if not units:
            return
        if len(units) == 1:
            reference = QRectF(0, 0, *self.scene().mat.size_mm())
        else:
            reference = group_scene_rect([item for unit in units for item in unit])
        align_units(units, alignment, reference)
        self.selection_controller.refresh()
        self.history.record("Align")

    def distribute_selection(self, horizontal: bool) -> None:
        distribute_units(self.selection_units(), horizontal)
        self.selection_controller.refresh()
        self.history.record("Distribute")

    def flip_selection(self, horizontal: bool) -> None:
        """Mirror the selection as a whole, about its own center -- e.g.
        for iron-on vinyl, which is cut from the back and must be mirrored."""
        self._transform_selection(QTransform.fromScale(-1, 1) if horizontal else QTransform.fromScale(1, -1), "Flip")

    def rotate_selection(self, degrees: float) -> None:
        """Rotate the selection as a whole about its center; positive is
        clockwise on screen (scene y points down)."""
        self._transform_selection(QTransform().rotate(degrees % 360), "Rotate")

    def _transform_selection(self, transform: QTransform, label: str) -> None:
        items = self.selected_shapes_bottom_to_top()
        if not items:
            return
        replacements = dict(transform_items(items, about_center(group_scene_rect(items).center(), transform)))
        if replacements:
            order = [replacements.get(item, item) for item in self.shapes_bottom_to_top()]
            self._reinsert(order, [replacements.get(item, item) for item in items])
        self.selection_controller.refresh()
        self.history.record(label)

    def keyPressEvent(self, event):
        direction = _NUDGE_DIRECTIONS.get(event.key())
        if direction and self.tool is Tool.SELECT and self.selected_shapes_bottom_to_top():
            step = _NUDGE_SHIFT_MM if event.modifiers() & Qt.KeyboardModifier.ShiftModifier else _NUDGE_MM
            self.move_selection(direction[0] * step, direction[1] * step, label="Nudge", merge=True)
            event.accept()
            return
        super().keyPressEvent(event)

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

    def add_offset(self, distance: float, round_corners: bool = True):
        """Add one new shape outlining the selection offset by distance mm
        (positive = outward, negative = inward). The originals stay. An
        outward offset goes directly beneath the selection (a border or
        backing layer), an inward one directly above it.

        Returns the new shape, or None if nothing is left (an inward
        offset larger than the shape).
        """
        items = self.selected_shapes_bottom_to_top()
        if not items or distance == 0:
            return None
        outline = offset_paths([item_geometry_path(item) for item in items], distance, round_corners)
        if outline.isEmpty():
            return None

        offset_item = PathShapeItem(outline, self.default_line_type, **self._default_color_kwargs())
        order = self.shapes_bottom_to_top()
        if distance > 0:
            order.insert(order.index(items[0]), offset_item)
        else:
            order.insert(order.index(items[-1]) + 1, offset_item)
        self._reinsert(order, [offset_item])
        self.history.record("Offset")
        return offset_item

    # -- zoom -------------------------------------------------------------

    def wheelEvent(self, event):
        if event.modifiers() & Qt.KeyboardModifier.ControlModifier:
            factor = 1.15 if event.angleDelta().y() > 0 else 1 / 1.15
            self.scale(factor, factor)
            event.accept()
        else:
            super().wheelEvent(event)
