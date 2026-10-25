from PySide6.QtWidgets import QGraphicsScene

from silhouette_studio_libre.canvas.line_type import LineType
from silhouette_studio_libre.canvas.shapes import EllipseShapeItem, PathShapeItem, RectShapeItem


class CanvasScene(QGraphicsScene):
    """The design surface. Holds shape items; knows nothing about tools,
    the toolbar, or the device -- those live in the view and the app layer.
    """

    def add_rect(self, rect, line_type: LineType = LineType.CUT) -> RectShapeItem:
        item = RectShapeItem(rect, line_type)
        self.addItem(item)
        return item

    def add_ellipse(self, rect, line_type: LineType = LineType.CUT) -> EllipseShapeItem:
        item = EllipseShapeItem(rect, line_type)
        self.addItem(item)
        return item

    def add_path(self, path, line_type: LineType = LineType.CUT) -> PathShapeItem:
        item = PathShapeItem(path, line_type)
        self.addItem(item)
        return item

    def shape_items(self) -> list:
        return [item for item in self.items() if hasattr(item, "line_type")]

    def set_line_type_for_selection(self, line_type: LineType) -> None:
        for item in self.selectedItems():
            if hasattr(item, "line_type"):
                item.line_type = line_type
