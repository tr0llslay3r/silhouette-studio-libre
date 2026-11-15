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
        self._previous_selection: set = set()
        self._expanding_selection = False
        # Connected first, so every other listener sees the expanded result.
        self.selectionChanged.connect(self._select_whole_groups)

    # -- groups ---------------------------------------------------------------

    def group_members(self, group_id: str) -> list:
        """Every shape in the outermost group group_id."""
        return [item for item in self.shape_items() if item.group_path[:1] == (group_id,)]

    def _select_whole_groups(self) -> None:
        """Keep groups selected or deselected as a whole.

        Diffed against the previous selection, so deselecting one member
        (Ctrl+click) deselects its group rather than the rest of the group
        immediately re-selecting it.
        """
        if self._expanding_selection:
            return
        current = {item for item in self.selectedItems() if hasattr(item, "group_path")}
        added = current - self._previous_selection
        removed = self._previous_selection - current
        self._expanding_selection = True
        try:
            for item, selected in [*((item, False) for item in removed), *((item, True) for item in added)]:
                if item.group_path:
                    for member in self.group_members(item.group_path[0]):
                        member.setSelected(selected)
        finally:
            self._expanding_selection = False
        self._previous_selection = {item for item in self.selectedItems() if hasattr(item, "group_path")}

    def drawBackground(self, painter, rect) -> None:
        # Explicit fill instead of relying on the view/OS palette, which is
        # what was rendering as an undifferentiated black void.
        painter.fillRect(rect, CANVAS_BACKGROUND_COLOR)

    def clear_shapes(self) -> None:
        """Remove design shapes but keep the mat background -- QGraphicsScene.clear()
        would delete the mat item too."""
        for item in self.shape_items():
            self.removeItem(item)

    def add_rect(self, rect, line_type: LineType = LineType.CUT, **attributes) -> RectShapeItem:
        item = RectShapeItem(rect, line_type, **attributes)
        self.addItem(item)
        return item

    def add_ellipse(self, rect, line_type: LineType = LineType.CUT, **attributes) -> EllipseShapeItem:
        item = EllipseShapeItem(rect, line_type, **attributes)
        self.addItem(item)
        return item

    def add_path(self, path, line_type: LineType = LineType.CUT, **attributes) -> PathShapeItem:
        item = PathShapeItem(path, line_type, **attributes)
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
