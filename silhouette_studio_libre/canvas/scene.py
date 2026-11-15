from PySide6.QtWidgets import QGraphicsScene

from silhouette_studio_libre.canvas.line_type import LineType
from silhouette_studio_libre.canvas.mat import (
    CANVAS_BACKGROUND_COLOR,
    DEFAULT_MAT_SIZE_MM,
    DEFAULT_MAT_TITLE,
    MatBackgroundItem,
)
from silhouette_studio_libre.canvas.shapes import EllipseShapeItem, PathShapeItem, RectShapeItem


class CanvasScene(QGraphicsScene):
    """The design surface. Holds shape items plus the mat background;
    knows nothing about tools or the toolbar -- those live in the view and
    the app layer.

    Scene units are millimetres, matching the mat and what eventually gets
    sent to the cutter.
    """

    def __init__(self, parent=None):
        super().__init__(parent)
        self.mat = MatBackgroundItem(*DEFAULT_MAT_SIZE_MM, title=DEFAULT_MAT_TITLE)
        self.addItem(self.mat)

    def drawBackground(self, painter, rect) -> None:
        # Explicit fill instead of relying on the view/OS palette, which is
        # what was rendering as an undifferentiated black void.
        painter.fillRect(rect, CANVAS_BACKGROUND_COLOR)

    def clear_shapes(self) -> None:
        """Remove design shapes but keep the mat background -- QGraphicsScene.clear()
        would delete the mat item too."""
        for item in self.shape_items():
            self.removeItem(item)

    def add_rect(self, rect, line_type: LineType = LineType.CUT, **color_kwargs) -> RectShapeItem:
        item = RectShapeItem(rect, line_type, **color_kwargs)
        self.addItem(item)
        return item

    def add_ellipse(self, rect, line_type: LineType = LineType.CUT, **color_kwargs) -> EllipseShapeItem:
        item = EllipseShapeItem(rect, line_type, **color_kwargs)
        self.addItem(item)
        return item

    def add_path(self, path, line_type: LineType = LineType.CUT, **color_kwargs) -> PathShapeItem:
        item = PathShapeItem(path, line_type, **color_kwargs)
        self.addItem(item)
        return item

    def shape_items(self) -> list:
        return [item for item in self.items() if hasattr(item, "line_type")]

    def set_line_type_for_selection(self, line_type: LineType) -> None:
        for item in self.selectedItems():
            if hasattr(item, "line_type"):
                item.line_type = line_type

    def set_line_color_for_selection(self, color) -> None:
        for item in self.selectedItems():
            if hasattr(item, "line_color"):
                item.line_color = color

    def set_fill_color_for_selection(self, color) -> None:
        for item in self.selectedItems():
            if hasattr(item, "fill_color"):
                item.fill_color = color
