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

import uuid

from PySide6.QtCore import QPointF, QRectF, Qt
from PySide6.QtGui import QBrush, QColor, QPainterPath, QPen, QTransform
from PySide6.QtWidgets import QGraphicsEllipseItem, QGraphicsItem, QGraphicsPathItem, QGraphicsRectItem, QStyle

from silhouette_studio_libre.canvas.line_type import LINE_TYPE_DASH_STYLES, LineType
from silhouette_studio_libre.canvas.text_shape import TextStyle, build_text_path

_SHARED_FLAGS = (
    QGraphicsItem.GraphicsItemFlag.ItemIsSelectable
    | QGraphicsItem.GraphicsItemFlag.ItemIsMovable
    | QGraphicsItem.GraphicsItemFlag.ItemSendsGeometryChanges
)

DEFAULT_LINE_COLOR = QColor(Qt.GlobalColor.black)
DEFAULT_FILL_COLOR = QColor(0, 0, 0, 0)  # transparent = "no fill"


def new_group_id() -> str:
    return uuid.uuid4().hex[:12]


class ShapeMixin:
    """Common line-type/color/grouping behavior shared by every shape item.

    Not a QObject itself -- it only works as a mixin alongside a
    QGraphicsItem subclass, which supplies setFlags/setPen/setBrush/etc.

    Grouping is logical, not a QGraphicsItemGroup: every shape stays a
    top-level scene item and just carries group_path, its group ids from
    outermost to innermost. Selecting any member selects its whole
    outermost group (see CanvasScene), so moving, resizing, flipping,
    recoloring etc. all work on groups without knowing about them.
    """

    def __init__(
        self,
        line_type: LineType = LineType.CUT,
        line_color: QColor = DEFAULT_LINE_COLOR,
        fill_color: QColor = DEFAULT_FILL_COLOR,
        group_path: tuple = (),
    ):
        self._line_type = line_type
        self._line_color = QColor(line_color)
        self._fill_color = QColor(fill_color)
        self.group_path = tuple(group_path)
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
    """A rectangle, optionally with rounded corners.

    corner_radius is in mm and stays exact when the rectangle is resized
    (rather than the corners being stretched along with it); it is limited
    to half the shorter side, where the short sides become semicircles.
    """

    def __init__(self, rect, line_type: LineType = LineType.CUT, corner_radius: float = 0.0, **attributes):
        QGraphicsRectItem.__init__(self, rect)
        self._corner_radius = max(0.0, float(corner_radius))
        ShapeMixin.__init__(self, line_type, **attributes)

    @property
    def corner_radius(self) -> float:
        return self._corner_radius

    @corner_radius.setter
    def corner_radius(self, value: float) -> None:
        self._corner_radius = max(0.0, float(value))
        self.update()

    def effective_corner_radius(self) -> float:
        rect = self.rect()
        return min(self._corner_radius, abs(rect.width()) / 2, abs(rect.height()) / 2)

    def paint(self, painter, option, widget=None) -> None:
        radius = self.effective_corner_radius()
        if radius <= 0:
            super().paint(painter, option, widget)
            return
        painter.setPen(self.pen())
        painter.setBrush(self.brush())
        painter.drawRoundedRect(self.rect(), radius, radius)
        if option.state & QStyle.StateFlag.State_Selected:
            # What QGraphicsRectItem draws for a selected item: a dashed
            # frame around the bounds.
            frame = QPen(QColor(Qt.GlobalColor.black), 0, Qt.PenStyle.DashLine)
            painter.setPen(frame)
            painter.setBrush(Qt.BrushStyle.NoBrush)
            painter.drawRect(self.rect())


class EllipseShapeItem(ShapeMixin, QGraphicsEllipseItem):
    def __init__(self, rect, line_type: LineType = LineType.CUT, **attributes):
        QGraphicsEllipseItem.__init__(self, rect)
        ShapeMixin.__init__(self, line_type, **attributes)


class PathShapeItem(ShapeMixin, QGraphicsPathItem):
    def __init__(self, path, line_type: LineType = LineType.CUT, **attributes):
        QGraphicsPathItem.__init__(self, path)
        ShapeMixin.__init__(self, line_type, **attributes)


class TextShapeItem(PathShapeItem):
    """Text that is still editable: shown and cut as its outline (it *is*
    a path item, so everything that works on paths works on it), but it
    also keeps the text and style to rebuild that outline from.

    text_transform maps the plain outline (as build_text_path makes it,
    first baseline starting at the origin) onto the item's local
    coordinates. Resizing, mirroring and rotating go through
    apply_local_transform, which updates it, so edited text keeps the
    size, slant and orientation the old text had been given.
    """

    def __init__(
        self,
        text: str,
        style: TextStyle,
        text_transform: QTransform,
        line_type: LineType = LineType.CUT,
        path: QPainterPath | None = None,
        **attributes,
    ):
        self.text = text
        self.style = style
        self.text_transform = QTransform(text_transform)
        if path is None:
            path = self._outline()
        super().__init__(path, line_type, **attributes)

    def _outline(self) -> QPainterPath:
        return self.text_transform.map(build_text_path(self.text, self.style.font(), QPointF(0, 0)))

    def set_text(self, text: str, style: TextStyle) -> None:
        self.text = text
        self.style = style
        self.setPath(self._outline())

    def shape(self) -> QPainterPath:
        """Clickable area: the text's whole box, not just the glyph
        outlines -- otherwise a click between two letters (or inside an
        unfilled letter) would miss the text."""
        area = QPainterPath()
        area.addRect(self.path().boundingRect())
        return area

    def apply_local_transform(self, transform: QTransform) -> None:
        """Transform the outline in local coordinates, remembering it."""
        self.text_transform = self.text_transform * transform
        self.setPath(transform.map(self.path()))


def clone_shape_item(item):
    """A detached copy of item (same class, geometry, position, line type,
    colors and group path), not yet added to any scene. Copying several
    items should go through clone_shapes(), which gives the copies their
    own groups."""
    attributes = {"line_color": item.line_color, "fill_color": item.fill_color, "group_path": item.group_path}
    if isinstance(item, RectShapeItem):
        clone = RectShapeItem(QRectF(item.rect()), item.line_type, corner_radius=item.corner_radius, **attributes)
    elif isinstance(item, EllipseShapeItem):
        clone = EllipseShapeItem(QRectF(item.rect()), item.line_type, **attributes)
    elif isinstance(item, TextShapeItem):
        clone = TextShapeItem(
            item.text, item.style, item.text_transform, item.line_type, path=QPainterPath(item.path()), **attributes
        )
    elif isinstance(item, PathShapeItem):
        clone = PathShapeItem(QPainterPath(item.path()), item.line_type, **attributes)
    else:
        raise TypeError(f"Cannot clone item of type {type(item)!r}")
    clone.setPos(item.pos())
    return clone


def clone_shapes(items) -> list:
    """Detached clones of several items, for copy/paste and Ctrl+D. Group
    ids are remapped to fresh ones (consistently across the batch), so the
    copies form groups of their own instead of joining the originals' --
    otherwise selecting a duplicate would also select the original."""
    fresh_ids: dict[str, str] = {}
    clones = []
    for item in items:
        clone = clone_shape_item(item)
        clone.group_path = tuple(fresh_ids.setdefault(gid, new_group_id()) for gid in item.group_path)
        clones.append(clone)
    return clones


def item_geometry_path(item) -> QPainterPath:
    """The item's true outline as a path in scene coordinates.

    Never use QGraphicsItem.shape() for this: for shape items it returns
    the *stroked* pen outline (a 10x10 rect comes back as a 27-element
    path padded by half the pen width), which is a hit-testing shape, not
    the geometry the cutter should follow.
    """
    return item.sceneTransform().map(item_local_path(item))


def item_local_path(item) -> QPainterPath:
    """The item's true outline as a path in its own local coordinates."""
    if isinstance(item, RectShapeItem):
        path = QPainterPath()
        radius = item.effective_corner_radius()
        if radius > 0:
            path.addRoundedRect(item.rect(), radius, radius)
        else:
            path.addRect(item.rect())
        return path
    if isinstance(item, EllipseShapeItem):
        path = QPainterPath()
        path.addEllipse(item.rect())
        return path
    return QPainterPath(item.path())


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

    old_rect = item.path().boundingRect()
    if old_rect.width() == 0 and old_rect.height() == 0:
        return
    # A straight horizontal/vertical line has no height/width to scale;
    # it just keeps that dimension (zero) and scales along the other.
    sx = new_local_rect.width() / old_rect.width() if old_rect.width() else 1.0
    sy = new_local_rect.height() / old_rect.height() if old_rect.height() else 1.0
    transform = QTransform()
    transform.translate(new_local_rect.left(), new_local_rect.top())
    transform.scale(sx, sy)
    transform.translate(-old_rect.left(), -old_rect.top())
    if isinstance(item, TextShapeItem):
        item.apply_local_transform(transform)
    else:
        item.setPath(transform.map(item.path()))
