"""Shape items for the design canvas.

Each shape item carries three independent things:
- line_type (cut/score/draw/no-cut): the cutting instruction, shown via
  dash pattern (solid/dashed/dotted/dash-dot) so it stays legible no
  matter what color is chosen below.
- line_color: the stroke color, purely a preview of what the finished
  piece looks like (e.g. a drawn line's actual pen color).
- fill_color: the fill color, same idea -- lets a design be previewed
  close to how it'll actually look once cut from colored material.

"No fill" is just fill_color with alpha=0, not a separate None/NoBrush
state, so color pickers (including alpha) are the only UI needed.
"""

from PySide6.QtCore import QRectF, Qt
from PySide6.QtGui import QBrush, QColor, QPainterPath, QPen
from PySide6.QtWidgets import QGraphicsEllipseItem, QGraphicsItem, QGraphicsPathItem, QGraphicsRectItem

from silhouette_studio_libre.canvas.line_type import LINE_TYPE_DASH_STYLES, LineType

_SHARED_FLAGS = (
    QGraphicsItem.GraphicsItemFlag.ItemIsSelectable
    | QGraphicsItem.GraphicsItemFlag.ItemIsMovable
    | QGraphicsItem.GraphicsItemFlag.ItemSendsGeometryChanges
)

DEFAULT_LINE_COLOR = QColor(Qt.GlobalColor.black)
DEFAULT_FILL_COLOR = QColor(0, 0, 0, 0)  # transparent = "no fill"


class ShapeMixin:
    """Common line-type/color behavior shared by every shape item.

    Not a QObject itself -- it only works as a mixin alongside a
    QGraphicsItem subclass, which supplies setFlags/setPen/setBrush/etc.
    """

    def __init__(
        self,
        line_type: LineType = LineType.CUT,
        line_color: QColor = DEFAULT_LINE_COLOR,
        fill_color: QColor = DEFAULT_FILL_COLOR,
    ):
        self._line_type = line_type
        self._line_color = QColor(line_color)
        self._fill_color = QColor(fill_color)
        self.setFlags(_SHARED_FLAGS)
        self.setZValue(1)
        self._apply_pen()
        self._apply_brush()

    @property
    def line_type(self) -> LineType:
        return self._line_type

    @line_type.setter
    def line_type(self, value: LineType) -> None:
        self._line_type = value
        self._apply_pen()

    @property
    def line_color(self) -> QColor:
        return QColor(self._line_color)

    @line_color.setter
    def line_color(self, value: QColor) -> None:
        self._line_color = QColor(value)
        self._apply_pen()

    @property
    def fill_color(self) -> QColor:
        return QColor(self._fill_color)

    @fill_color.setter
    def fill_color(self, value: QColor) -> None:
        self._fill_color = QColor(value)
        self._apply_brush()

    def _apply_pen(self) -> None:
        pen = QPen(self._line_color)
        pen.setStyle(LINE_TYPE_DASH_STYLES[self._line_type])
        pen.setWidthF(1.2)
        pen.setCosmetic(True)
        self.setPen(pen)

    def _apply_brush(self) -> None:
        self.setBrush(QBrush(self._fill_color))


class RectShapeItem(ShapeMixin, QGraphicsRectItem):
    def __init__(self, rect, line_type: LineType = LineType.CUT, **color_kwargs):
        QGraphicsRectItem.__init__(self, rect)
        ShapeMixin.__init__(self, line_type, **color_kwargs)


class EllipseShapeItem(ShapeMixin, QGraphicsEllipseItem):
    def __init__(self, rect, line_type: LineType = LineType.CUT, **color_kwargs):
        QGraphicsEllipseItem.__init__(self, rect)
        ShapeMixin.__init__(self, line_type, **color_kwargs)


class PathShapeItem(ShapeMixin, QGraphicsPathItem):
    def __init__(self, path, line_type: LineType = LineType.CUT, **color_kwargs):
        QGraphicsPathItem.__init__(self, path)
        ShapeMixin.__init__(self, line_type, **color_kwargs)


def clone_shape_item(item):
    """A detached copy of item (same class, geometry, position, line type
    and colors), not yet added to any scene. Used for both copy/paste (the
    clipboard holds detached clones; pasting clones them again, since one
    item instance can only ever belong to one scene) and Ctrl+D duplicate.
    """
    color_kwargs = {"line_color": item.line_color, "fill_color": item.fill_color}
    if isinstance(item, RectShapeItem):
        clone = RectShapeItem(QRectF(item.rect()), item.line_type, **color_kwargs)
    elif isinstance(item, EllipseShapeItem):
        clone = EllipseShapeItem(QRectF(item.rect()), item.line_type, **color_kwargs)
    elif isinstance(item, PathShapeItem):
        clone = PathShapeItem(QPainterPath(item.path()), item.line_type, **color_kwargs)
    else:
        raise TypeError(f"Cannot clone item of type {type(item)!r}")
    clone.setPos(item.pos())
    return clone


def item_geometry_path(item) -> QPainterPath:
    """The item's true outline as a path in scene coordinates.

    Never use QGraphicsItem.shape() for this: for shape items it returns
    the *stroked* pen outline (a 10x10 rect comes back as a 27-element
    path padded by half the pen width), which is a hit-testing shape, not
    the geometry the cutter should follow.
    """
    if isinstance(item, RectShapeItem):
        path = QPainterPath()
        path.addRect(item.rect())
    elif isinstance(item, EllipseShapeItem):
        path = QPainterPath()
        path.addEllipse(item.rect())
    else:
        path = QPainterPath(item.path())
    return item.sceneTransform().map(path)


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
