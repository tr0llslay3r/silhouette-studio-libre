from enum import Enum

from PySide6.QtCore import QEvent, QPointF, QRectF, Qt, Signal
from PySide6.QtGui import QBrush, QColor, QMouseEvent, QPainter, QPainterPath, QPen, QTransform
from PySide6.QtWidgets import QGraphicsEllipseItem, QGraphicsItem, QGraphicsPathItem, QGraphicsView

from silhouette_studio_libre.canvas.bezier import BezierNode, build_path, preview_path
from silhouette_studio_libre.canvas.node_tool import NodeEditTool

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
from silhouette_studio_libre.canvas.path_smoothing import smooth_path
from silhouette_studio_libre.canvas.scene import CanvasScene
from silhouette_studio_libre.canvas.shape_geometry import (
    DEFAULT_INNER_RATIO,
    DEFAULT_POINTS,
    DEFAULT_SIDES,
    constrain_angle,
    line_path,
    polygon_path,
    square_rect,
    star_path,
)
from silhouette_studio_libre.canvas.selection_handles import SelectionHandleController
from silhouette_studio_libre.canvas.snapping import SnapGuides, Snapper, threshold_mm
from silhouette_studio_libre.canvas.shapes import (
    DEFAULT_FILL_COLOR,
    DEFAULT_LINE_COLOR,
    PathShapeItem,
    RectShapeItem,
    TextShapeItem,
    clone_shapes,
    scene_geometry_rect,
    item_geometry_path,
    new_group_id,
)
from silhouette_studio_libre.canvas.text_dialog import TextInputDialog
from silhouette_studio_libre.canvas.text_shape import TextStyle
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


# Tools drawn by dragging out a box; Shift makes the box square.
_BOX_TOOLS = None  # filled in below the enum


class Tool(Enum):
    SELECT = "select"
    RECT = "rect"
    ELLIPSE = "ellipse"
    LINE = "line"
    POLYGON = "polygon"
    STAR = "star"
    PATH = "path"
    TEXT = "text"
    BEZIER = "bezier"
    NODE = "node"


_BOX_TOOLS = frozenset({Tool.RECT, Tool.ELLIPSE, Tool.POLYGON, Tool.STAR})


# Pen tool: how close (screen px) a click must land to the first node to
# close the path, and how far a press must drag before it counts as a drag
# (giving a smooth node) rather than a click (a corner node).
_CLOSE_SNAP_PX = 8
_DRAG_THRESHOLD_PX = 3
# Freehand strokes are refitted with smooth curves on release, staying
# within this many screen pixels of the drawn line (so the result looks
# the same at any zoom, just without the mouse jitter).
_FREEHAND_TOLERANCE_PX = 1.5
# While the pen tool has unfinished nodes, these keys belong to it rather
# than to window-wide shortcuts (Backspace would otherwise delete the
# selected shapes instead of the last node).
_BEZIER_KEYS = {Qt.Key.Key_Return, Qt.Key.Key_Enter, Qt.Key.Key_Escape, Qt.Key.Key_Backspace, Qt.Key.Key_Delete}
_PREVIEW_COLOR = QColor("#2a82da")


class CanvasView(QGraphicsView):
    """Drag-to-create shapes when a draw tool is active; otherwise plain
    Qt rubber-band selection + item move, which QGraphicsView gives for
    free via drag mode + the items' own ItemIsMovable/ItemIsSelectable
    flags.
    """

    toolChanged = Signal(object)
    # Scrolled, zoomed or resized: anything drawn relative to the visible
    # area (the rulers) needs a repaint.
    viewChanged = Signal()
    # Mouse position in scene mm, or None when it left the canvas.
    cursorMoved = Signal(object)

    def __init__(self, scene: CanvasScene, parent=None):
        super().__init__(scene, parent)
        self.setRenderHint(QPainter.RenderHint.Antialiasing)
        self.setDragMode(QGraphicsView.DragMode.RubberBandDrag)
        self.setFocusPolicy(Qt.FocusPolicy.StrongFocus)  # arrow-key nudging needs keyboard focus
        # Hover moves: the pen tool's rubber-band preview and the rulers'
        # mouse marker. The other tools ignore moves without a button.
        self.viewport().setMouseTracking(True)
        self.tool = Tool.SELECT
        self.default_line_type = LineType.CUT
        self.default_line_color = DEFAULT_LINE_COLOR
        self.default_fill_color = DEFAULT_FILL_COLOR
        # Shape tool options (the main window's shape-options bar edits these).
        self.corner_radius = 0.0
        self.polygon_sides = DEFAULT_SIDES
        self.star_points = DEFAULT_POINTS
        self.star_inner_ratio = DEFAULT_INNER_RATIO
        self._last_text_style: TextStyle | None = None  # new text starts in the last style used
        self.selection_controller = SelectionHandleController(scene)
        self.snapper = Snapper(scene)
        self.snap_guides = SnapGuides(scene)
        self.selection_controller.snap = self.snap_scene_point
        self.selection_controller.snap_done = self.snap_guides.clear
        self.history = UndoHistory(scene, self)
        self.node_tool = NodeEditTool(self)
        self._draw_start: QPointF | None = None
        self._draw_item = None
        # The freehand stroke being drawn. Kept here rather than read back
        # from the item: Qt drops a path that is only a moveTo, so the
        # item's path() of a fresh stroke comes back empty and the next
        # lineTo would start at (0, 0).
        self._freehand_path: QPainterPath | None = None
        self._pan_last: QPointF | None = None
        self._clipboard: list = []
        self._paste_count = 0
        self._bezier_nodes: list[BezierNode] = []
        self._bezier_dragging = False
        self._bezier_press_pos = QPointF()
        self._bezier_cursor = QPointF()
        self._bezier_preview_items: list = []
        self._shift_extends_selection = False

    def fit_mat(self) -> None:
        """Frame the whole mat in the viewport, with a little breathing
        room, instead of opening zoomed into an arbitrary corner of the
        scene."""
        mat = self.scene().mat
        width, height = mat.size_mm()
        padding = max(width, height) * 0.05
        self.fitInView(QRectF(-padding, -padding, width + 2 * padding, height + 2 * padding), Qt.AspectRatioMode.KeepAspectRatio)

    def set_tool(self, tool: Tool) -> None:
        if self.tool is Tool.BEZIER and tool is not Tool.BEZIER:
            # Switching away mid-drawing keeps what was drawn so far.
            self._commit_bezier(closed=False)
        if self.tool is Tool.NODE and tool is not Tool.NODE:
            self.node_tool.deactivate()
        self.tool = tool
        self.setDragMode(
            QGraphicsView.DragMode.RubberBandDrag if tool is Tool.SELECT else QGraphicsView.DragMode.NoDrag
        )
        self.toolChanged.emit(tool)

    # -- shape creation -------------------------------------------------

    def mousePressEvent(self, event):
        if event.button() == Qt.MouseButton.MiddleButton:
            self._start_pan(event.position())
            event.accept()
            return

        if self.tool is Tool.SELECT:
            # Shift-click / Shift-rubber-band should add to the selection, as
            # in most design tools. Qt already does exactly that for Ctrl, so
            # the gesture is passed on as if Ctrl were held -- except on a
            # resize handle, where Shift means "keep proportions".
            on_handle = any(self.selection_controller.is_handle(item) for item in self.items(event.position().toPoint()))
            self._shift_extends_selection = bool(event.modifiers() & Qt.KeyboardModifier.ShiftModifier) and not on_handle
            super().mousePressEvent(self._as_selection_gesture(event))
            self.selection_controller.refresh()
            return

        if self.tool is Tool.BEZIER:
            self._bezier_press(event.position(), event.modifiers())
            event.accept()
            return

        if self.tool is Tool.NODE:
            self.node_tool.press(event.position(), event.modifiers())
            event.accept()
            return

        if self.tool is Tool.TEXT:
            point = self.snap_scene_point(self.mapToScene(event.position().toPoint()), event.modifiers())
            self.snap_guides.clear()
            self._prompt_for_text(point)
            event.accept()
            return

        self._draw_start = self.mapToScene(event.position().toPoint())
        if self.tool is not Tool.PATH:
            self._draw_start = self.snap_scene_point(self._draw_start, event.modifiers())
        colors = self._default_color_kwargs()
        if self.tool is Tool.RECT:
            self._draw_item = self.scene().add_rect(
                QRectF(self._draw_start, self._draw_start), self.default_line_type, **colors
            )
            self._draw_item.corner_radius = self.corner_radius
        elif self.tool in (Tool.LINE, Tool.POLYGON, Tool.STAR):
            # Geometry follows on the first move (an empty path until then).
            self._draw_item = self.scene().add_path(QPainterPath(), self.default_line_type, **colors)
        elif self.tool is Tool.ELLIPSE:
            self._draw_item = self.scene().add_ellipse(
                QRectF(self._draw_start, self._draw_start), self.default_line_type, **colors
            )
        elif self.tool is Tool.PATH:
            self._freehand_path = QPainterPath(self._draw_start)
            self._draw_item = self.scene().add_path(self._freehand_path, self.default_line_type, **colors)
        event.accept()

    def _as_selection_gesture(self, event):
        """The event as Qt's selection handling should see it: with Ctrl
        added while a Shift gesture is extending the selection. Applied to
        the press, every move and the release alike, since Qt decides about
        toggling a clicked item only on release."""
        if not self._shift_extends_selection:
            return event
        return QMouseEvent(
            event.type(),
            event.position(),
            event.globalPosition(),
            event.button(),
            event.buttons(),
            event.modifiers() | Qt.KeyboardModifier.ControlModifier,
        )

    def select_all(self) -> None:
        """Ctrl+A. One setSelectionArea call instead of selecting shape by
        shape, so listeners see a single selectionChanged."""
        if self.tool is not Tool.SELECT:
            self.set_tool(Tool.SELECT)
        scene = self.scene()
        if not scene.shape_items():
            return
        everything = QPainterPath()
        everything.addRect(scene.itemsBoundingRect().adjusted(-1, -1, 1, 1))
        scene.setSelectionArea(
            everything, Qt.ItemSelectionOperation.ReplaceSelection, Qt.ItemSelectionMode.IntersectsItemShape
        )

    def _default_color_kwargs(self) -> dict:
        return {"line_color": self.default_line_color, "fill_color": self.default_fill_color}

    def mouseMoveEvent(self, event):
        self.cursorMoved.emit(self.mapToScene(event.position().toPoint()))
        if self._pan_last is not None:
            self._pan_to(event.position())
            event.accept()
            return

        if self.tool is Tool.SELECT:
            super().mouseMoveEvent(self._as_selection_gesture(event))
            self._snap_dragged_selection(event.modifiers())
            self.selection_controller.refresh()
            return

        if self.tool is Tool.BEZIER:
            self._bezier_move(event.position(), event.modifiers())
            event.accept()
            return

        if self.tool is Tool.NODE:
            self.node_tool.move(event.position(), event.modifiers())
            event.accept()
            return

        if self._draw_item is None or self._draw_start is None:
            return
        pos = self.mapToScene(event.position().toPoint())
        shift = bool(event.modifiers() & Qt.KeyboardModifier.ShiftModifier)
        if self.tool in _BOX_TOOLS:
            pos = self.snap_scene_point(pos, event.modifiers(), exclude=[self._draw_item])
            box = square_rect(self._draw_start, pos) if shift else QRectF(self._draw_start, pos).normalized()
            if self.tool is Tool.POLYGON:
                self._draw_item.setPath(polygon_path(box, self.polygon_sides))
            elif self.tool is Tool.STAR:
                self._draw_item.setPath(star_path(box, self.star_points, self.star_inner_ratio))
            else:
                self._draw_item.setRect(box)
        elif self.tool is Tool.LINE:
            if shift:
                # Angle steps rather than snap targets: the two would fight.
                self.snap_guides.clear()
                pos = constrain_angle(self._draw_start, pos)
            else:
                pos = self.snap_scene_point(pos, event.modifiers(), exclude=[self._draw_item])
            self._draw_item.setPath(line_path(self._draw_start, pos))
        elif self.tool is Tool.PATH and self._freehand_path is not None:
            self._freehand_path.lineTo(pos)
            self._draw_item.setPath(self._freehand_path)
        event.accept()

    def mouseReleaseEvent(self, event):
        if event.button() == Qt.MouseButton.MiddleButton:
            self._end_pan()
            event.accept()
            return
        if self._pan_last is not None:
            # Another button let go mid-pan: not the end of a draw gesture.
            event.accept()
            return
        self.snap_guides.clear()

        if self.tool is Tool.SELECT:
            super().mouseReleaseEvent(self._as_selection_gesture(event))
            self._shift_extends_selection = False
            self.selection_controller.refresh()
            # A drag-move or a resize-handle drag both end here; a plain
            # click or rubber-band selection changes nothing and records
            # nothing (record() is diff-based).
            self.history.record("Move/resize")
            return

        if self.tool is Tool.BEZIER:
            self._bezier_dragging = False
            event.accept()
            return

        if self.tool is Tool.NODE:
            self.node_tool.release()
            event.accept()
            return

        if self._draw_item is not None and self._freehand_path is not None:
            self._finish_freehand()
        if self._draw_item is not None and self._is_degenerate(self._draw_item):
            # A click without a drag: nothing worth keeping.
            self.scene().removeItem(self._draw_item)
            self._draw_item = None
        if self._draw_item is not None:
            self.scene().clearSelection()
            self._draw_item.setSelected(True)
        self._draw_start = None
        self._draw_item = None
        self._freehand_path = None
        self.set_tool(Tool.SELECT)
        self.history.record("Add shape")
        event.accept()

    # -- Bézier pen ---------------------------------------------------------
    #
    # Click: corner node. Click-drag: smooth node (drag sets the handle).
    # Click the first node: close. Double-click/Enter: finish open.
    # Backspace/Delete: drop the last node. Esc: discard the path.

    def mouseDoubleClickEvent(self, event):
        if self.tool is Tool.BEZIER:
            # The double-click's first press already placed the end node.
            self.finish_bezier(closed=False)
            event.accept()
            return
        if self.tool is Tool.NODE:
            self.node_tool.double_click(event.position())
            event.accept()
            return
        if self.tool is Tool.SELECT and event.button() == Qt.MouseButton.LeftButton:
            text_item = self._text_item_at(event.position().toPoint())
            if text_item is not None:
                event.accept()
                self.edit_text_item(text_item)
                return
        super().mouseDoubleClickEvent(event)

    def finish_bezier(self, closed: bool = False) -> None:
        self._commit_bezier(closed)
        self.set_tool(Tool.SELECT)

    def _commit_bezier(self, closed: bool) -> None:
        nodes = self._bezier_nodes
        path = build_path(nodes, closed) if len(nodes) >= 2 else None
        self._clear_bezier()
        if path is not None:
            item = self.scene().add_path(path, self.default_line_type, **self._default_color_kwargs())
            self._select_only([item])
            self.history.record("Draw path")

    def _bezier_press(self, view_pos: QPointF, modifiers=Qt.KeyboardModifier.NoModifier) -> None:
        nodes = self._bezier_nodes
        if len(nodes) >= 2 and self._is_near_on_screen(view_pos, nodes[0].anchor):
            self.finish_bezier(closed=True)
            return
        nodes.append(BezierNode(self.snap_scene_point(self.mapToScene(view_pos.toPoint()), modifiers)))
        self._bezier_press_pos = view_pos
        self._bezier_dragging = True
        self._update_bezier_preview()

    def _bezier_move(self, view_pos: QPointF, modifiers=Qt.KeyboardModifier.NoModifier) -> None:
        self._bezier_cursor = self.mapToScene(view_pos.toPoint())
        if not self._bezier_dragging:
            # Show where the next node would land; while dragging out a
            # handle the cursor is a handle position, which doesn't snap.
            self._bezier_cursor = self.snap_scene_point(self._bezier_cursor, modifiers)
        if not self._bezier_nodes:
            return
        if self._bezier_dragging and (view_pos - self._bezier_press_pos).manhattanLength() >= _DRAG_THRESHOLD_PX:
            self._bezier_nodes[-1].make_smooth(self._bezier_cursor)
        self._update_bezier_preview()

    def _bezier_key(self, key) -> None:
        if key in (Qt.Key.Key_Return, Qt.Key.Key_Enter):
            self.finish_bezier(closed=False)
        elif key == Qt.Key.Key_Escape:
            self._clear_bezier()
        else:  # Backspace / Delete
            self._bezier_nodes.pop()
            if self._bezier_nodes:
                self._update_bezier_preview()
            else:
                self._clear_bezier()

    def _is_near_on_screen(self, view_pos: QPointF, scene_point: QPointF) -> bool:
        return (view_pos - QPointF(self.mapFromScene(scene_point))).manhattanLength() <= _CLOSE_SNAP_PX

    def _update_bezier_preview(self) -> None:
        if not self._bezier_preview_items:
            self._create_bezier_preview_items()
        curve_item, handles_item, start_marker = self._bezier_preview_items
        nodes = self._bezier_nodes
        # While dragging out a handle the node isn't placed yet, so there's
        # no rubber-band segment to the cursor -- just the curve so far.
        curve_item.setPath(build_path(nodes) if self._bezier_dragging else preview_path(nodes, self._bezier_cursor))

        handles = QPainterPath()
        last = nodes[-1]
        for handle in (last.handle_in, last.handle_out):
            if handle is not None:
                handles.moveTo(last.anchor)
                handles.lineTo(handle)
        handles_item.setPath(handles)
        start_marker.setPos(nodes[0].anchor)

    def _create_bezier_preview_items(self) -> None:
        """Temporary on-canvas feedback. Plain QGraphicsItems without a
        line_type, so they're never treated as shapes (not selectable,
        not saved, not in undo snapshots)."""
        curve_pen = QPen(_PREVIEW_COLOR, 1.5)
        curve_pen.setCosmetic(True)
        handle_pen = QPen(_PREVIEW_COLOR, 1, Qt.PenStyle.DashLine)
        handle_pen.setCosmetic(True)

        curve_item = QGraphicsPathItem()
        curve_item.setPen(curve_pen)
        handles_item = QGraphicsPathItem()
        handles_item.setPen(handle_pen)
        start_marker = QGraphicsEllipseItem(-5, -5, 10, 10)
        start_marker.setFlag(QGraphicsItem.GraphicsItemFlag.ItemIgnoresTransformations)
        start_marker.setPen(QPen(_PREVIEW_COLOR, 1.5))
        start_marker.setBrush(QBrush(Qt.GlobalColor.white))

        self._bezier_preview_items = [curve_item, handles_item, start_marker]
        for item in self._bezier_preview_items:
            item.setZValue(999)
            self.scene().addItem(item)

    def _clear_bezier(self) -> None:
        for item in self._bezier_preview_items:
            self.scene().removeItem(item)
        self._bezier_preview_items = []
        self._bezier_nodes = []
        self._bezier_dragging = False

    # -- text: one-shot dialog, converted straight to a path -------------

    def _prompt_for_text(self, scene_pos: QPointF) -> None:
        existing = self._text_item_at(self.mapFromScene(scene_pos))
        if existing is not None:
            # Clicking existing text with the text tool edits it.
            self.set_tool(Tool.SELECT)
            self.edit_text_item(existing)
            return
        result = TextInputDialog.get_text_and_style(self, style=self._last_text_style)
        self.set_tool(Tool.SELECT)
        if result is not None:
            text, style = result
            self.add_text_item(scene_pos, text, style)

    def add_text_item(self, scene_pos: QPointF, text: str, style):
        """Split out from _prompt_for_text so this can be driven directly
        (tests, or any future non-dialog entry point) without going
        through the modal QDialog. style: a TextStyle or a QFont."""
        if not isinstance(style, TextStyle):
            style = TextStyle.from_font(style)
        self._last_text_style = style
        item = TextShapeItem(
            text,
            style,
            QTransform.fromTranslate(scene_pos.x(), scene_pos.y()),
            self.default_line_type,
            **self._default_color_kwargs(),
        )
        self.scene().addItem(item)
        self.scene().clearSelection()
        item.setSelected(True)
        self.history.record("Add text")
        return item

    def _text_item_at(self, view_pos) -> "TextShapeItem | None":
        for item in self.items(view_pos):
            if isinstance(item, TextShapeItem):
                return item
        return None

    def edit_text_item(self, item) -> bool:
        """Open the text dialog for an existing text item; returns whether
        it changed."""
        result = TextInputDialog.get_text_and_style(self, item.text, item.style)
        if result is None:
            return False
        return self.set_text_of(item, *result)

    def set_text_of(self, item, text: str, style) -> bool:
        """New text and style for a text item, keeping its size changes,
        mirroring and rotation (see TextShapeItem.text_transform)."""
        if (text, style) == (item.text, item.style):
            return False
        item.set_text(text, style)
        self._last_text_style = style
        self.selection_controller.refresh()
        self.history.record("Edit text")
        return True

    def convert_text_to_outlines(self) -> int:
        """Replace the selected text items with plain paths of the same
        outline (no longer editable as text, but free for node editing
        and anything else). Returns how many were converted."""
        replacements = {}
        for item in self.selected_shapes_bottom_to_top():
            if isinstance(item, TextShapeItem):
                plain = PathShapeItem(
                    QPainterPath(item.path()),
                    item.line_type,
                    line_color=item.line_color,
                    fill_color=item.fill_color,
                    group_path=item.group_path,
                )
                plain.setPos(item.pos())
                replacements[item] = plain
        if not replacements:
            return 0
        selection = [replacements.get(item, item) for item in self.selected_shapes_bottom_to_top()]
        order = [replacements.get(item, item) for item in self.shapes_bottom_to_top()]
        self._reinsert(order, selection)
        self.history.record("Convert to outlines")
        return len(replacements)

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

    def _tool_owns_key(self, key) -> bool:
        """Keys the active editing tool needs, ahead of window-wide
        shortcuts -- otherwise Backspace/Delete would delete the selected
        shapes instead of the last pen node or the selected path node."""
        if self.tool is Tool.BEZIER:
            return bool(self._bezier_nodes) and key in _BEZIER_KEYS
        if self.tool is Tool.NODE:
            return self.node_tool.wants_key(key)
        return False

    def event(self, event):
        if event.type() == QEvent.Type.ShortcutOverride and self._tool_owns_key(event.key()):
            event.accept()  # deliver it to keyPressEvent instead of a shortcut
            return True
        return super().event(event)

    def keyPressEvent(self, event):
        if self._tool_owns_key(event.key()):
            if self.tool is Tool.BEZIER:
                self._bezier_key(event.key())
            else:
                self.node_tool.key(event.key())
            event.accept()
            return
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

    def add_imported_paths(self, paths: list[QPainterPath], label: str, scale_to_fit: bool):
        """Add imported shapes (already in mm) as one unit, centered on the
        mat. Several shapes are grouped so the drawing moves as a whole.

        scale_to_fit shrinks anything larger than 90% of the mat -- right
        for a traced image, whose size is only a guess from its dpi, wrong
        for a DXF, whose dimensions are exact and must stay 1:1.

        Returns (items, scaled_down, fits_on_mat).
        """
        mat_width, mat_height = self.scene().mat.size_mm()
        bounds = paths[0].boundingRect()
        for path in paths[1:]:
            bounds = bounds.united(path.boundingRect())
        scale = 1.0
        if scale_to_fit:
            scale = min(1.0, 0.9 * mat_width / max(bounds.width(), 1e-9), 0.9 * mat_height / max(bounds.height(), 1e-9))
        placement = (
            QTransform.fromTranslate(-bounds.center().x(), -bounds.center().y())
            * QTransform.fromScale(scale, scale)
            * QTransform.fromTranslate(mat_width / 2, mat_height / 2)
        )
        group_path = (new_group_id(),) if len(paths) > 1 else ()
        items = [
            self.scene().add_path(
                placement.map(path), self.default_line_type, group_path=group_path, **self._default_color_kwargs()
            )
            for path in paths
        ]
        self._select_only(items)
        self.history.record(label)
        fits_on_mat = bounds.width() * scale <= mat_width and bounds.height() * scale <= mat_height
        return items, scale < 1.0, fits_on_mat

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

    @staticmethod
    def _is_degenerate(item) -> bool:
        rect = scene_geometry_rect(item)
        if isinstance(item, PathShapeItem) and item.path().elementCount() == 2:  # a line
            return rect.width() < 1e-6 and rect.height() < 1e-6
        return rect.width() < 1e-6 or rect.height() < 1e-6

    # -- smoothing ------------------------------------------------------------

    def _finish_freehand(self) -> None:
        """Replace the raw stroke (one point per mouse move) with fitted
        curves; a click without a drag leaves nothing worth keeping."""
        item = self._draw_item
        stroke = self._freehand_path
        if stroke.elementCount() < 2 or stroke.length() == 0:
            self.scene().removeItem(item)
            self._draw_item = None
            return
        tolerance = _FREEHAND_TOLERANCE_PX / max(self.transform().m11(), 1e-6)
        item.setPath(smooth_path(stroke, tolerance))

    def smooth_selection(self, tolerance_mm: float) -> int:
        """Refit the selected paths with smooth curves, staying within
        tolerance_mm of their current outline. Rectangles and ellipses
        are already smooth and stay as they are. Returns how many shapes
        changed."""
        changed = 0
        for item in self.selected_shapes_bottom_to_top():
            # Text outlines are already smooth curves from the font.
            if not isinstance(item, PathShapeItem) or isinstance(item, TextShapeItem):
                continue
            smoothed = smooth_path(item.path(), tolerance_mm)
            if smoothed.isEmpty():
                continue
            item.setPath(smoothed)
            changed += 1
        if changed:
            self.selection_controller.refresh()
            self.history.record("Smooth")
        return changed

    # -- snapping ----------------------------------------------------------------

    def snap_scene_point(
        self, point: QPointF, modifiers=Qt.KeyboardModifier.NoModifier, exclude=(), snap_x=True, snap_y=True
    ) -> QPointF:
        """point pulled onto a nearby snap target (showing a guide for
        it). Alt held = no snapping."""
        if modifiers & Qt.KeyboardModifier.AltModifier or not self.snapper.settings.enabled:
            self.snap_guides.clear()
            return QPointF(point)
        snapped, result = self.snapper.snap_point_axes(point, threshold_mm(self), snap_x, snap_y, exclude)
        self.snap_guides.show(result.guides)
        return snapped

    def _snap_dragged_selection(self, modifiers) -> None:
        """After Qt moved the selection during a drag, nudge it so its
        edges/centre line up with something nearby. Qt places dragged items
        from their positions at the press each time, so these nudges don't
        accumulate."""
        grabber = self.scene().mouseGrabberItem()
        if grabber is None or not hasattr(grabber, "line_type") or not grabber.isSelected():
            return
        items = self.selected_shapes_bottom_to_top()
        if not items:
            return
        if modifiers & Qt.KeyboardModifier.AltModifier or not self.snapper.settings.enabled:
            self.snap_guides.clear()
            return
        result = self.snapper.snap_rect(group_scene_rect(items), threshold_mm(self), exclude=items)
        if result.dx or result.dy:
            for item in items:
                item.moveBy(result.dx, result.dy)
        self.snap_guides.show(result.guides)

    # -- pan (middle mouse button) ------------------------------------------

    def _start_pan(self, pos: QPointF) -> None:
        self._pan_last = QPointF(pos)
        self.viewport().setCursor(Qt.CursorShape.ClosedHandCursor)

    def _pan_to(self, pos: QPointF) -> None:
        delta = pos - self._pan_last
        self._pan_last = QPointF(pos)
        horizontal, vertical = self.horizontalScrollBar(), self.verticalScrollBar()
        horizontal.setValue(horizontal.value() - round(delta.x()))
        vertical.setValue(vertical.value() - round(delta.y()))

    def _end_pan(self) -> None:
        self._pan_last = None
        self.viewport().unsetCursor()

    # -- notifying the rulers ------------------------------------------------

    def drawForeground(self, painter, rect) -> None:
        # Every scroll, zoom and resize repaints the viewport, so this
        # catches them all (including fitInView and scale() from anywhere).
        super().drawForeground(painter, rect)
        self.viewChanged.emit()

    def leaveEvent(self, event) -> None:
        self.cursorMoved.emit(None)
        super().leaveEvent(event)

    # -- zoom -------------------------------------------------------------

    def wheelEvent(self, event):
        if event.modifiers() & Qt.KeyboardModifier.ControlModifier:
            factor = 1.15 if event.angleDelta().y() > 0 else 1 / 1.15
            self.scale(factor, factor)
            event.accept()
        else:
            super().wheelEvent(event)
