"""Geometry operations on one or more shape items treated as a group:
resizing to an exact rect, mirroring, rotating.

Shape items never carry a QGraphicsItem transform -- position lives in
pos(), everything else is baked into the rect/path geometry, which keeps
resize math simple and saved coordinates exact. So all of this works by
computing new scene-space geometry and mapping it back into each item's
local coordinates.
"""

from enum import Enum

from PySide6.QtCore import QRectF
from PySide6.QtGui import QTransform

from silhouette_studio_libre.canvas.shapes import (
    EllipseShapeItem,
    PathShapeItem,
    TextShapeItem,
    RectShapeItem,
    item_geometry_path,
    scene_geometry_rect,
    set_item_local_rect,
)


def group_scene_rect(items) -> QRectF:
    """Union bounding rect, in scene coordinates, of several items' true
    (pen-width-excluding) geometry."""
    rect = scene_geometry_rect(items[0])
    for item in items[1:]:
        rect = rect.united(scene_geometry_rect(item))
    return rect


def scale_rect_into_group(old_item_rect: QRectF, old_group_rect: QRectF, new_group_rect: QRectF) -> QRectF:
    """Map one item's rect from the old group bounding box into the new
    one: both its size and its position within the group scale together.
    This is what "resize a multi-selection as a group" means -- items
    don't just grow in place, they also move apart/together.
    """
    sx = new_group_rect.width() / old_group_rect.width() if old_group_rect.width() else 1.0
    sy = new_group_rect.height() / old_group_rect.height() if old_group_rect.height() else 1.0
    left = new_group_rect.left() + (old_item_rect.left() - old_group_rect.left()) * sx
    top = new_group_rect.top() + (old_item_rect.top() - old_group_rect.top()) * sy
    return QRectF(left, top, old_item_rect.width() * sx, old_item_rect.height() * sy)


def set_item_scene_rect(item, scene_rect: QRectF) -> None:
    top_left = item.mapFromScene(scene_rect.topLeft())
    bottom_right = item.mapFromScene(scene_rect.bottomRight())
    set_item_local_rect(item, QRectF(top_left, bottom_right).normalized())


def set_group_rect(items, new_group_rect: QRectF) -> None:
    old_group_rect = group_scene_rect(items)
    old_item_rects = [scene_geometry_rect(item) for item in items]
    for item, old_item_rect in zip(items, old_item_rects):
        set_item_scene_rect(item, scale_rect_into_group(old_item_rect, old_group_rect, new_group_rect))


def transform_items(items, transform: QTransform) -> list[tuple]:
    """Apply an affine scene-space transform to each item's geometry.

    Rect/ellipse items stay rect/ellipse items when the transform keeps
    them axis-aligned (mirroring, multiples of 90 degrees). Otherwise they
    have to become paths; those are returned as (old_item, replacement)
    pairs rather than swapped in here, because only the caller can put the
    replacement back at the same position in the stacking order.
    """
    replacements = []
    keeps_axis_aligned = _keeps_axis_aligned(transform)
    for item in items:
        if isinstance(item, (RectShapeItem, EllipseShapeItem)) and keeps_axis_aligned:
            set_item_scene_rect(item, transform.mapRect(scene_geometry_rect(item)))
            continue
        path = transform.map(item_geometry_path(item))
        if isinstance(item, TextShapeItem):
            # Shapes carry no transform beyond pos(): local = scene - pos.
            # Remembered by the text, so editing it keeps the flip/rotation.
            offset = item.pos()
            local = (
                QTransform.fromTranslate(offset.x(), offset.y())
                * transform
                * QTransform.fromTranslate(-offset.x(), -offset.y())
            )
            item.apply_local_transform(local)
        elif isinstance(item, PathShapeItem):
            item.setPath(item.mapFromScene(path))
        else:
            replacement = PathShapeItem(
                path, item.line_type, line_color=item.line_color, fill_color=item.fill_color, group_path=item.group_path
            )
            replacements.append((item, replacement))
    return replacements


class Alignment(Enum):
    LEFT = "left"
    H_CENTER = "h_center"
    RIGHT = "right"
    TOP = "top"
    V_CENTER = "v_center"
    BOTTOM = "bottom"


def align_units(units: list[list], alignment: Alignment, reference: QRectF) -> None:
    """Move each unit (a list of items that moves as one -- a group, or a
    single shape) so the given edge/center lines up with reference."""
    for unit in units:
        rect = group_scene_rect(unit)
        dx = {
            Alignment.LEFT: reference.left() - rect.left(),
            Alignment.H_CENTER: reference.center().x() - rect.center().x(),
            Alignment.RIGHT: reference.right() - rect.right(),
        }.get(alignment, 0.0)
        dy = {
            Alignment.TOP: reference.top() - rect.top(),
            Alignment.V_CENTER: reference.center().y() - rect.center().y(),
            Alignment.BOTTOM: reference.bottom() - rect.bottom(),
        }.get(alignment, 0.0)
        for item in unit:
            item.moveBy(dx, dy)


def distribute_units(units: list[list], horizontal: bool) -> None:
    """Equal gaps between neighbouring units; the outermost two stay put.
    Gaps rather than evenly spaced centers, since what matters when nesting
    shapes on material is the spacing between them."""
    if len(units) < 3:
        return
    start, size = (QRectF.left, QRectF.width) if horizontal else (QRectF.top, QRectF.height)
    rects = {id(unit): group_scene_rect(unit) for unit in units}
    ordered = sorted(units, key=lambda unit: start(rects[id(unit)]))
    first, last = rects[id(ordered[0])], rects[id(ordered[-1])]
    span = start(last) + size(last) - start(first)
    gap = (span - sum(size(rects[id(unit)]) for unit in ordered)) / (len(ordered) - 1)

    position = start(first)
    for unit in ordered:
        delta = position - start(rects[id(unit)])
        for item in unit:
            item.moveBy(delta, 0) if horizontal else item.moveBy(0, delta)
        position += size(rects[id(unit)]) + gap


def about_center(center, transform: QTransform) -> QTransform:
    """transform, applied around center instead of the scene origin."""
    return QTransform.fromTranslate(-center.x(), -center.y()) * transform * QTransform.fromTranslate(
        center.x(), center.y()
    )


def _keeps_axis_aligned(transform: QTransform, tolerance: float = 1e-9) -> bool:
    no_shear = abs(transform.m12()) < tolerance and abs(transform.m21()) < tolerance
    quarter_turn = abs(transform.m11()) < tolerance and abs(transform.m22()) < tolerance
    return no_shear or quarter_turn
