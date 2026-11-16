"""SVG is this project's native project format (see README: we deliberately
avoid the undocumented, proprietary .studio3 format). Shapes round-trip via
a custom `data-ssl-line-type` attribute rather than relying on stroke color,
so loading a project back is lossless regardless of what color the user
picked to view it.
"""

from pathlib import Path as FilePath
from xml.sax.saxutils import escape

from PySide6.QtCore import QRectF, Qt
from PySide6.QtGui import QColor, QPainterPath, QTransform
from svgelements import SVG, Arc, Close, CubicBezier, Line, Move, Path as SvgElementsPath, QuadraticBezier

from silhouette_studio_libre.canvas.line_type import LineType, SSL_LINE_TYPE_ATTR
from silhouette_studio_libre.canvas.mat import describe_media
from silhouette_studio_libre.canvas.scene import CanvasScene
from silhouette_studio_libre.canvas.shapes import (
    DEFAULT_FILL_COLOR,
    DEFAULT_LINE_COLOR,
    TextShapeItem,
    item_geometry_path,
)
from silhouette_studio_libre.canvas.text_shape import TextStyle

SSL_MATERIAL_COLOR_ATTR = "data-ssl-material-color"
# Space-separated group ids, outermost first (see ShapeMixin.group_path).
# Kept as a flat attribute rather than nested <g> elements so loading
# doesn't depend on how svgelements flattens groups.
SSL_GROUPS_ATTR = "data-ssl-groups"

# Editable text: the text itself, its style, and the transform from the
# plain outline to the saved (scene-coordinate) path. The path is still
# saved as the outline, so other programs -- and this one, if the font is
# missing -- show exactly what will be cut.
SSL_TEXT_ATTR = "data-ssl-text"
SSL_FONT_ATTR = "data-ssl-font"
SSL_TEXT_HEIGHT_ATTR = "data-ssl-text-height"
SSL_TEXT_STYLE_ATTR = "data-ssl-text-style"  # "bold", "italic", "bold italic" or ""
SSL_TEXT_TRANSFORM_ATTR = "data-ssl-text-transform"  # "m11 m12 m21 m22 dx dy"

# Holes (a letter "o", a circle subtracted from a square) only survive a
# round-trip if the fill rule does. SVG's own default is nonzero, so that's
# also what an imported file without the attribute means.
_SVG_FILL_RULES = {Qt.FillRule.OddEvenFill: "evenodd", Qt.FillRule.WindingFill: "nonzero"}


def _color_to_svg_attrs(prefix: str, color: QColor) -> str:
    """fill="..."/stroke="..." (+ opacity if not fully opaque), or "none"
    for a fully transparent color -- see shapes.py: "no fill" is just
    alpha=0, not a separate state.
    """
    if color.alpha() == 0:
        return f'{prefix}="none"'
    attrs = f'{prefix}="{color.name()}"'
    if color.alpha() != 255:
        attrs += f' {prefix}-opacity="{color.alphaF():.3f}"'
    return attrs


def _parse_svg_color(color_str: str | None, opacity_str: str | None, default: QColor) -> QColor:
    if color_str is None:
        return QColor(default)
    if color_str == "none":
        return QColor(0, 0, 0, 0)
    color = QColor(color_str)
    if not color.isValid():
        return QColor(default)
    if opacity_str:
        try:
            color.setAlphaF(float(opacity_str))
        except ValueError:
            pass
    return color


def _qpainterpath_from_svgelements_path(path: SvgElementsPath) -> QPainterPath:
    qpath = QPainterPath()
    for segment in path:
        if isinstance(segment, Move):
            qpath.moveTo(segment.end.real, segment.end.imag)
        elif isinstance(segment, Line):
            qpath.lineTo(segment.end.real, segment.end.imag)
        elif isinstance(segment, Close):
            qpath.closeSubpath()
        elif isinstance(segment, QuadraticBezier):
            qpath.quadTo(segment.control.real, segment.control.imag, segment.end.real, segment.end.imag)
        elif isinstance(segment, CubicBezier):
            qpath.cubicTo(
                segment.control1.real,
                segment.control1.imag,
                segment.control2.real,
                segment.control2.imag,
                segment.end.real,
                segment.end.imag,
            )
        elif isinstance(segment, Arc):
            # svgelements doesn't guarantee a cubic-curve decomposition across
            # versions, so approximate with a short polyline -- fine for a
            # cut outline, which only cares about the path it traces.
            for t in (0.25, 0.5, 0.75, 1.0):
                p = segment.point(t)
                qpath.lineTo(p.real, p.imag)
    return qpath


def _qpainterpath_to_svg_d(path: QPainterPath) -> str:
    parts = []
    i = 0
    count = path.elementCount()
    while i < count:
        el = path.elementAt(i)
        if el.type == QPainterPath.ElementType.MoveToElement:
            parts.append(f"M {el.x} {el.y}")
            i += 1
        elif el.type == QPainterPath.ElementType.LineToElement:
            parts.append(f"L {el.x} {el.y}")
            i += 1
        elif el.type == QPainterPath.ElementType.CurveToElement:
            c1, c2 = path.elementAt(i + 1), path.elementAt(i + 2)
            parts.append(f"C {el.x} {el.y} {c1.x} {c1.y} {c2.x} {c2.y}")
            i += 3
        else:
            i += 1
    return " ".join(parts)


def _text_attrs(item: TextShapeItem) -> str:
    """The data-ssl-text* attributes for a text item; its transform is
    saved in scene coordinates, like the path."""
    scene_transform = item.text_transform * QTransform.fromTranslate(item.pos().x(), item.pos().y())
    numbers = (
        scene_transform.m11(),
        scene_transform.m12(),
        scene_transform.m21(),
        scene_transform.m22(),
        scene_transform.dx(),
        scene_transform.dy(),
    )
    style_words = " ".join(word for word, on in (("bold", item.style.bold), ("italic", item.style.italic)) if on)
    entities = {'"': "&quot;", "\n": "&#10;", "\r": "&#13;", "\t": "&#9;"}
    return (
        f' {SSL_TEXT_ATTR}="{escape(item.text, entities)}"'
        f' {SSL_FONT_ATTR}="{escape(item.style.family, entities)}"'
        f' {SSL_TEXT_HEIGHT_ATTR}="{item.style.height_mm!r}"'
        f' {SSL_TEXT_STYLE_ATTR}="{style_words}"'
        f' {SSL_TEXT_TRANSFORM_ATTR}="{" ".join(repr(n) for n in numbers)}"'
    )


def _text_item_from_attrs(raw_attrs: dict, path: QPainterPath, line_type, attributes: dict):
    text = raw_attrs.get(SSL_TEXT_ATTR)
    if text is None:
        return None
    try:
        height = float(raw_attrs.get(SSL_TEXT_HEIGHT_ATTR, ""))
        numbers = [float(n) for n in raw_attrs.get(SSL_TEXT_TRANSFORM_ATTR, "").split()]
    except ValueError:
        return None
    if len(numbers) != 6 or height <= 0:
        return None
    style_words = (raw_attrs.get(SSL_TEXT_STYLE_ATTR) or "").split()
    style = TextStyle(raw_attrs.get(SSL_FONT_ATTR) or "", height, "bold" in style_words, "italic" in style_words)
    return TextShapeItem(text, style, QTransform(*numbers), line_type, path=path, **attributes)


def load_svg(file_path: str, scene: CanvasScene) -> None:
    """Parse an SVG file and populate scene with shape items.

    Also restores the page (mat/roll) size from the root <svg> width/height
    -- those are exactly our mm values (see save_svg), so a project saved
    with roll-fed media reopens showing that roll, not whatever page
    happened to be selected before.
    """
    svg = SVG.parse(file_path)
    if svg.width and svg.height:
        scene.mat.set_size_mm(svg.width, svg.height)
        scene.mat.set_title(describe_media(svg.width, svg.height))
    root_attrs = getattr(svg, "values", {}) or {}
    material_color = root_attrs.get(SSL_MATERIAL_COLOR_ATTR)
    if material_color:
        scene.mat.set_material_color(_parse_svg_color(material_color, None, scene.mat.material_color()))

    for element in svg.elements():
        if not isinstance(element, SvgElementsPath):
            continue
        qpath = _qpainterpath_from_svgelements_path(element)
        if qpath.isEmpty():
            continue
        raw_attrs = getattr(element, "values", {}) or {}
        qpath.setFillRule(
            Qt.FillRule.OddEvenFill if raw_attrs.get("fill-rule") == "evenodd" else Qt.FillRule.WindingFill
        )
        line_type_value = raw_attrs.get(SSL_LINE_TYPE_ATTR)
        try:
            line_type = LineType(line_type_value) if line_type_value else LineType.CUT
        except ValueError:
            line_type = LineType.CUT
        line_color = _parse_svg_color(raw_attrs.get("stroke"), raw_attrs.get("stroke-opacity"), DEFAULT_LINE_COLOR)
        fill_color = _parse_svg_color(raw_attrs.get("fill"), raw_attrs.get("fill-opacity"), DEFAULT_FILL_COLOR)
        group_path = tuple((raw_attrs.get(SSL_GROUPS_ATTR) or "").split())
        attributes = {"line_color": line_color, "fill_color": fill_color, "group_path": group_path}
        text_item = _text_item_from_attrs(raw_attrs, qpath, line_type, attributes)
        if text_item is not None:
            scene.addItem(text_item)
        else:
            scene.add_path(qpath, line_type, **attributes)


def save_svg(file_path: str, scene: CanvasScene) -> None:
    """Write scene out as a plain SVG with our custom line-type attribute
    on each element, so it re-opens losslessly and still opens fine (minus
    the custom attribute, which other viewers just ignore) in any SVG
    viewer.
    """
    # The page is the mat, not an auto-cropped bounding box of whatever
    # shapes happen to be on it -- that keeps the exported coordinate
    # space matching the cutter's mat origin every time.
    mat_width, mat_height = scene.mat.size_mm()
    bounds = QRectF(0, 0, mat_width, mat_height)
    lines = [
        '<?xml version="1.0" encoding="UTF-8"?>',
        f'<svg xmlns="http://www.w3.org/2000/svg" '
        f'width="{bounds.width():.3f}" height="{bounds.height():.3f}" '
        f'viewBox="{bounds.left():.3f} {bounds.top():.3f} {bounds.width():.3f} {bounds.height():.3f}" '
        f'{SSL_MATERIAL_COLOR_ATTR}="{scene.mat.material_color().name()}">',
    ]
    # Bottom-most first: SVG paints in document order, and load_svg adds
    # shapes in document order, so this keeps stacking intact on reload.
    for item in reversed(scene.shape_items()):
        geometry = item_geometry_path(item)
        d = _qpainterpath_to_svg_d(geometry)
        fill_rule = _SVG_FILL_RULES[geometry.fillRule()]
        fill_attrs = _color_to_svg_attrs("fill", item.fill_color)
        stroke_attrs = _color_to_svg_attrs("stroke", item.line_color)
        group_attr = f' {SSL_GROUPS_ATTR}="{" ".join(item.group_path)}"' if item.group_path else ""
        text_attrs = _text_attrs(item) if isinstance(item, TextShapeItem) else ""
        lines.append(
            f'  <path d="{d}" fill-rule="{fill_rule}" {fill_attrs} {stroke_attrs} '
            f'{SSL_LINE_TYPE_ATTR}="{item.line_type.value}"{group_attr}{text_attrs} />'
        )
    lines.append("</svg>")
    FilePath(file_path).write_text("\n".join(lines), encoding="utf-8")
