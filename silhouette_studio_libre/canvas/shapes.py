"""Shape items for the design canvas.

Each shape item carries a LineType (cut/score/draw/no-cut) and renders its
pen color from that type, so the on-screen color always reflects what will
actually happen on the cutter -- there is no separate "assign a color, hope
it maps to the right action" step like in Silhouette Studio.
"""

from PySide6.QtCore import QRectF, Qt
from PySide6.QtGui import QPainterPath, QPen
from PySide6.QtWidgets import QGraphicsEllipseItem, QGraphicsItem, QGraphicsPathItem, QGraphicsRectItem

from silhouette_studio_libre.canvas.line_type import LINE_TYPE_COLORS, LineType

_SHARED_FLAGS = (
    QGraphicsItem.GraphicsItemFlag.ItemIsSelectable
    | QGraphicsItem.GraphicsItemFlag.ItemIsMovable
    | QGraphicsItem.GraphicsItemFlag.ItemSendsGeometryChanges
)


class ShapeMixin:
    """Common line-type behavior shared by every shape item.

    Not a QObject itself -- it only works as a mixin alongside a
    QGraphicsItem subclass, which supplies setFlags/setPen/etc.
    """

    def __init__(self, line_type: LineType = LineType.CUT):
        self._line_type = line_type
        self.setFlags(_SHARED_FLAGS)
        self.setZValue(1)
        self._apply_pen()

    @property
    def line_type(self) -> LineType:
        return self._line_type

    @line_type.setter
    def line_type(self, value: LineType) -> None:
        self._line_type = value
        self._apply_pen()

    def _apply_pen(self) -> None:
        pen = QPen(Qt.GlobalColor.black)
        pen.setColor(LINE_TYPE_COLORS[self._line_type])
        pen.setWidthF(1.2)
        pen.setCosmetic(True)
        self.setPen(pen)


class RectShapeItem(ShapeMixin, QGraphicsRectItem):
    def __init__(self, rect, line_type: LineType = LineType.CUT):
        QGraphicsRectItem.__init__(self, rect)
        ShapeMixin.__init__(self, line_type)


class EllipseShapeItem(ShapeMixin, QGraphicsEllipseItem):
    def __init__(self, rect, line_type: LineType = LineType.CUT):
        QGraphicsEllipseItem.__init__(self, rect)
        ShapeMixin.__init__(self, line_type)


class PathShapeItem(ShapeMixin, QGraphicsPathItem):
    def __init__(self, path, line_type: LineType = LineType.CUT):
        QGraphicsPathItem.__init__(self, path)
        ShapeMixin.__init__(self, line_type)


def clone_shape_item(item):
    """A detached copy of item (same class, geometry, position and line
    type), not yet added to any scene. Used for both copy/paste (the
    clipboard holds detached clones; pasting clones them again, since one
    item instance can only ever belong to one scene) and Ctrl+D duplicate.
    """
    if isinstance(item, RectShapeItem):
        clone = RectShapeItem(QRectF(item.rect()), item.line_type)
    elif isinstance(item, EllipseShapeItem):
        clone = EllipseShapeItem(QRectF(item.rect()), item.line_type)
    elif isinstance(item, PathShapeItem):
        clone = PathShapeItem(QPainterPath(item.path()), item.line_type)
    else:
        raise TypeError(f"Cannot clone item of type {type(item)!r}")
    clone.setPos(item.pos())
    return clone


def scene_geometry_rect(item):
    """The item's true geometric bounds in scene coordinates, without the
    pen-width padding QGraphicsItem.sceneBoundingRect() adds. That padding
    is cosmetic/view-dependent and must never leak into resize math, since
    a cut-ready shape's geometry has to stay exact to the cutter.
    """
    local_rect = item.rect() if isinstance(item, (RectShapeItem, EllipseShapeItem)) else item.path().boundingRect()
    return item.sceneTransform().mapRect(local_rect)


def set_item_local_rect(item, new_local_rect) -> None:
    """Resize a shape item so its local bounding box becomes new_local_rect.

    Rect/ellipse items just get a new rect(). A path item (freehand shapes,
    text-to-path, imported SVG paths) gets its point geometry rescaled by
    the transform that maps its old bounding box onto the new one, so the
    stroke width (cosmetic, via the pen) is unaffected.
    """
    if isinstance(item, (RectShapeItem, EllipseShapeItem)):
        item.setRect(new_local_rect)
        return

    from PySide6.QtGui import QTransform

    old_rect = item.path().boundingRect()
    if old_rect.width() == 0 or old_rect.height() == 0:
        return
    sx = new_local_rect.width() / old_rect.width()
    sy = new_local_rect.height() / old_rect.height()
    transform = QTransform()
    transform.translate(new_local_rect.left(), new_local_rect.top())
    transform.scale(sx, sy)
    transform.translate(-old_rect.left(), -old_rect.top())
    item.setPath(transform.map(item.path()))
