"""Geometry operations on one or more shape items treated as a group:
resizing to an exact rect, mirroring, rotating.

Shape items never carry a QGraphicsItem transform -- position lives in
pos(), everything else is baked into the rect/path geometry, which keeps
resize math simple and saved coordinates exact. So all of this works by
computing new scene-space geometry and mapping it back into each item's
local coordinates.
"""

from PySide6.QtCore import QRectF
from PySide6.QtGui import QTransform

from silhouette_studio_libre.canvas.shapes import (
    EllipseShapeItem,
    PathShapeItem,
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
        if isinstance(item, PathShapeItem):
            item.setPath(item.mapFromScene(path))
        else:
            replacement = PathShapeItem(
                path, item.line_type, line_color=item.line_color, fill_color=item.fill_color, group_path=item.group_path
            )
            replacements.append((item, replacement))
    return replacements


def about_center(center, transform: QTransform) -> QTransform:
    """transform, applied around center instead of the scene origin."""
    return QTransform.fromTranslate(-center.x(), -center.y()) * transform * QTransform.fromTranslate(
        center.x(), center.y()
    )


def _keeps_axis_aligned(transform: QTransform, tolerance: float = 1e-9) -> bool:
    no_shear = abs(transform.m12()) < tolerance and abs(transform.m21()) < tolerance
    quarter_turn = abs(transform.m11()) < tolerance and abs(transform.m22()) < tolerance
    return no_shear or quarter_turn
