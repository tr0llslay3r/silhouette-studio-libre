from enum import Enum

from PySide6.QtCore import QPointF, QRectF, Qt
from PySide6.QtGui import QPainter, QPainterPath
from PySide6.QtWidgets import QGraphicsView

from silhouette_studio_libre.canvas.line_type import LineType
from silhouette_studio_libre.canvas.scene import CanvasScene
from silhouette_studio_libre.canvas.selection_handles import SelectionHandleController


class Tool(Enum):
    SELECT = "select"
    RECT = "rect"
    ELLIPSE = "ellipse"
    PATH = "path"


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
        self.selection_controller = SelectionHandleController(scene)
        self._draw_start: QPointF | None = None
        self._draw_item = None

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

        self._draw_start = self.mapToScene(event.position().toPoint())
        if self.tool is Tool.RECT:
            self._draw_item = self.scene().add_rect(QRectF(self._draw_start, self._draw_start), self.default_line_type)
        elif self.tool is Tool.ELLIPSE:
            self._draw_item = self.scene().add_ellipse(
                QRectF(self._draw_start, self._draw_start), self.default_line_type
            )
        elif self.tool is Tool.PATH:
            path = QPainterPath(self._draw_start)
            self._draw_item = self.scene().add_path(path, self.default_line_type)
        event.accept()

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
            return

        if self._draw_item is not None:
            self.scene().clearSelection()
            self._draw_item.setSelected(True)
        self._draw_start = None
        self._draw_item = None
        self.set_tool(Tool.SELECT)
        event.accept()

    # -- zoom -------------------------------------------------------------

    def wheelEvent(self, event):
        if event.modifiers() & Qt.KeyboardModifier.ControlModifier:
            factor = 1.15 if event.angleDelta().y() > 0 else 1 / 1.15
            self.scale(factor, factor)
            event.accept()
        else:
            super().wheelEvent(event)
