"""Turning a raster image into a cut contour.

PNGs with transparency are traced along the edge of their visible part,
like Silhouette's PNG import; images without transparency are traced
along their dark areas, below a brightness threshold. The tracing itself
is potrace (via the pure-Python potracer port, GPLv2+), the same
algorithm Inkscape uses, so the result is smooth Bézier curves rather
than pixel staircases.
"""

from dataclasses import dataclass

import numpy as np
import potrace
from PySide6.QtCore import Qt
from PySide6.QtGui import QImage, QPainterPath, QTransform

from silhouette_studio_libre.canvas.boolean_ops import outer_outline

# Larger images are scaled down before tracing: at 2000 px a 30 cm cut is
# still ~0.15 mm per pixel, well below what a blade can follow.
MAX_TRACE_SIDE_PX = 2000
_FALLBACK_DPI = 96.0


@dataclass
class TraceOptions:
    threshold: int = 128  # alpha (transparency mode) or brightness (otherwise), 0..255
    invert: bool = False  # trace the light areas instead of the dark ones (no-transparency mode)
    outer_edge_only: bool = False
    speck_area_px: int = 4  # ignore blobs smaller than this many source pixels


def has_transparency(image: QImage) -> bool:
    """True if the image actually uses its alpha channel -- an alpha
    channel that's fully opaque everywhere doesn't count."""
    if not image.hasAlphaChannel():
        return False
    return bool((_rgba(image)[:, :, 3] < 255).any())


def image_mask(image: QImage, options: TraceOptions) -> np.ndarray:
    """Boolean array, True where the contour should enclose."""
    rgba = _rgba(image)
    if has_transparency(image):
        return rgba[:, :, 3] >= options.threshold
    luminance = rgba[:, :, 0] * 0.299 + rgba[:, :, 1] * 0.587 + rgba[:, :, 2] * 0.114
    mask = luminance < options.threshold
    return ~mask if options.invert else mask


def trace_image(image: QImage, options: TraceOptions, max_side: int = MAX_TRACE_SIDE_PX) -> QPainterPath:
    """The contour of image as a path in the image's own pixel coordinates
    (even if it was scaled down for tracing)."""
    scale = min(1.0, max_side / max(image.width(), image.height(), 1))
    traced = image
    if scale < 1.0:
        traced = image.scaled(
            max(1, round(image.width() * scale)),
            max(1, round(image.height() * scale)),
            Qt.AspectRatioMode.IgnoreAspectRatio,
            Qt.TransformationMode.SmoothTransformation,
        )
        scale = traced.width() / image.width()

    mask = image_mask(traced, options)
    speck_area = max(0, round(options.speck_area_px * scale * scale))
    path = _potrace_to_path(mask, speck_area)
    if options.outer_edge_only:
        path = outer_outline(path)
    return QTransform.fromScale(1 / scale, 1 / scale).map(path) if scale != 1.0 else path


def image_size_mm(image: QImage) -> tuple[float, float]:
    """Physical size from the image's own resolution, if it has a sane one."""
    dots_per_mm = image.dotsPerMeterX() / 1000.0
    if dots_per_mm <= 0.5:  # missing or nonsense resolution metadata
        dots_per_mm = _FALLBACK_DPI / 25.4
    return image.width() / dots_per_mm, image.height() / dots_per_mm


def _potrace_to_path(mask: np.ndarray, speck_area: int) -> QPainterPath:
    path = QPainterPath()
    path.setFillRule(Qt.FillRule.OddEvenFill)  # nested curves alternate outline/hole
    if not mask.any():
        return path
    # potracer traces the False pixels, so hand it the inverted mask.
    for curve in potrace.Bitmap(~mask).trace(turdsize=speck_area):
        path.moveTo(curve.start_point.x, curve.start_point.y)
        for segment in curve.segments:
            end = segment.end_point
            if segment.is_corner:
                # potrace corner: straight to the corner point, then straight on
                path.lineTo(segment.c.x, segment.c.y)
                path.lineTo(end.x, end.y)
            else:
                path.cubicTo(segment.c1.x, segment.c1.y, segment.c2.x, segment.c2.y, end.x, end.y)
        path.closeSubpath()
    return path


def _rgba(image: QImage) -> np.ndarray:
    converted = image.convertToFormat(QImage.Format.Format_RGBA8888)
    buffer = np.frombuffer(converted.constBits(), dtype=np.uint8, count=converted.sizeInBytes())
    rows = buffer.reshape(converted.height(), converted.bytesPerLine())
    # .copy() is essential: the buffer is a view into `converted`'s memory,
    # which is freed as soon as this function returns -- returning the view
    # itself made the mask read garbage.
    return rows[:, : converted.width() * 4].reshape(converted.height(), converted.width(), 4).copy()
