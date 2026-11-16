"""Cut preview: plays back the cut job on the mat -- which line is cut
when, in which direction, where the knife travels in between -- with
the job's length and an estimated duration."""

from __future__ import annotations

import bisect
import math

from PySide6.QtCore import QPointF, QRectF, Qt, QTimer
from PySide6.QtGui import QBrush, QColor, QPainter, QPainterPath, QPen, QPolygonF
from PySide6.QtWidgets import (
    QCheckBox,
    QComboBox,
    QDialog,
    QDialogButtonBox,
    QFormLayout,
    QGraphicsEllipseItem,
    QGraphicsItem,
    QGraphicsPathItem,
    QGraphicsPolygonItem,
    QGraphicsScene,
    QGraphicsSimpleTextItem,
    QGraphicsView,
    QHBoxLayout,
    QLabel,
    QPushButton,
    QSlider,
    QVBoxLayout,
    QWidget,
)

from silhouette_studio_libre.canvas.line_type import LineType, line_type_label
from silhouette_studio_libre.canvas.mat import CANVAS_BACKGROUND_COLOR, MatBackgroundItem
from silhouette_studio_libre.canvas.shapes import item_geometry_path
from silhouette_studio_libre.cutting.plan import LINE_TYPE_ORDER, CutPlan, plan_cut

LINE_TYPE_COLORS = {
    LineType.CUT: QColor(214, 40, 40),
    LineType.SCORE: QColor(31, 119, 180),
    LineType.DRAW: QColor(42, 157, 143),
}
_TRAVEL_COLOR = QColor(120, 120, 120)
_GHOST_COLOR = QColor(160, 160, 160)
_KNIFE_COLOR = QColor(255, 170, 0)
# Above this many strokes, numbering every start point is just noise.
MAX_LABELLED_STROKES = 150
PLAYBACK_SPEEDS = (1, 2, 5, 10, 20, 50, 100)
DEFAULT_PLAYBACK_SPEED = 10
_FRAME_MS = 33
_SLIDER_STEPS = 1000


def format_duration(seconds: float) -> str:
    seconds = max(0, round(seconds))
    minutes, seconds = divmod(seconds, 60)
    hours, minutes = divmod(minutes, 60)
    if hours:
        return f"{hours}:{minutes:02d}:{seconds:02d} h"
    if minutes:
        return f"{minutes}:{seconds:02d} min"
    return f"{seconds} s"


def _polyline_path(points) -> QPainterPath:
    path = QPainterPath()
    if points:
        path.moveTo(*points[0])
        for point in points[1:]:
            path.lineTo(*point)
    return path


class _Timeline:
    """The whole job as one sequence of moves -- travel, stroke, travel,
    stroke, ..., travel home -- measured along the distance the tool
    covers, so a position on the timeline is a distance in mm."""

    def __init__(self, plan: CutPlan):
        self.moves: list[tuple[str, list, LineType | None]] = []  # (kind, points, line type)
        travel = plan.travel_moves()
        for index, stroke in enumerate(plan.strokes):
            self.moves.append(("travel", list(travel[index]), None))
            self.moves.append(("stroke", stroke.points, stroke.line_type))
        if travel:
            self.moves.append(("travel", list(travel[-1]), None))
        self.starts: list[float] = []  # distance at which each move begins
        self.move_lengths: list[list[float]] = []  # cumulative length within each move
        total = 0.0
        for _, points, _ in self.moves:
            self.starts.append(total)
            cumulative = [0.0]
            for a, b in zip(points, points[1:]):
                cumulative.append(cumulative[-1] + math.hypot(b[0] - a[0], b[1] - a[1]))
            self.move_lengths.append(cumulative)
            total += cumulative[-1]
        self.total = total

    def locate(self, distance: float) -> tuple[int, list, QPointF]:
        """(index of the move in progress, its points covered so far,
        tool position) at `distance` along the job."""
        if not self.moves:
            return 0, [], QPointF(0, 0)
        distance = min(max(distance, 0.0), self.total)
        index = max(0, bisect.bisect_right(self.starts, distance) - 1)
        # Skip zero-length moves sitting at this distance.
        while index + 1 < len(self.moves) and self.starts[index + 1] <= distance and self.move_lengths[index][-1] == 0:
            index += 1
        _, points, _ = self.moves[index]
        cumulative = self.move_lengths[index]
        along = distance - self.starts[index]
        k = max(0, bisect.bisect_right(cumulative, along) - 1)
        if k >= len(points) - 1:
            return index, list(points), QPointF(*points[-1])
        a, b = points[k], points[k + 1]
        span = cumulative[k + 1] - cumulative[k]
        t = (along - cumulative[k]) / span if span > 0 else 0.0
        position = (a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t)
        return index, list(points[: k + 1]) + [position], QPointF(*position)


class _PreviewView(QGraphicsView):
    def __init__(self, scene, frame_rect: QRectF, parent=None):
        super().__init__(scene, parent)
        self.frame_rect = frame_rect  # the media plus anything sticking out of it
        self.setRenderHint(QPainter.RenderHint.Antialiasing)
        self.setBackgroundBrush(CANVAS_BACKGROUND_COLOR)
        self.setHorizontalScrollBarPolicy(Qt.ScrollBarPolicy.ScrollBarAlwaysOff)
        self.setVerticalScrollBarPolicy(Qt.ScrollBarPolicy.ScrollBarAlwaysOff)
        self.setMinimumSize(420, 420)

    def fit(self) -> None:
        pad = max(self.frame_rect.width(), self.frame_rect.height()) * 0.04
        framed = self.frame_rect.adjusted(-pad, -pad, pad, pad)
        self.setSceneRect(framed)
        self.fitInView(framed, Qt.AspectRatioMode.KeepAspectRatio)

    def resizeEvent(self, event) -> None:
        super().resizeEvent(event)
        self.fit()


class CutPreviewDialog(QDialog):
    def __init__(self, canvas_scene, presets, preset_index: int = 0, parent=None):
        super().__init__(parent)
        self.setWindowTitle(self.tr("Cut preview"))
        self.presets = presets
        width, height = canvas_scene.mat.size_mm()
        self.media_rect = QRectF(0, 0, width, height)
        self.plan = plan_cut(canvas_scene.shape_items(), self.media_rect)
        self.timeline = _Timeline(self.plan)
        self.distance = 0.0
        self.playing = False

        self.preview_scene = QGraphicsScene(self)
        self._build_scene(canvas_scene)
        frame = QRectF(self.media_rect)
        for stroke in self.plan.strokes:
            xs = [p[0] for p in stroke.points]
            ys = [p[1] for p in stroke.points]
            frame = frame.united(QRectF(QPointF(min(xs), min(ys)), QPointF(max(xs), max(ys))))
        self.view = _PreviewView(self.preview_scene, frame)

        self.timer = QTimer(self)
        self.timer.setInterval(_FRAME_MS)
        self.timer.timeout.connect(self._tick)

        self._build_controls(preset_index)
        self._update_summary()
        self.seek(0.0)

    # -- scene ---------------------------------------------------------------------

    def _build_scene(self, canvas_scene) -> None:
        mat = MatBackgroundItem(
            self.media_rect.width(), self.media_rect.height(), material_color=canvas_scene.mat.material_color()
        )
        self.preview_scene.addItem(mat)
        ghost_pen = QPen(_GHOST_COLOR, 0, Qt.PenStyle.DashLine)
        for item in canvas_scene.shape_items():
            ghost = QGraphicsPathItem(item_geometry_path(item))
            ghost.setPen(ghost_pen)
            fill = item.fill_color
            fill.setAlphaF(fill.alphaF() * 0.35)
            ghost.setBrush(QBrush(fill))
            self.preview_scene.addItem(ghost)

        # Everything cut so far, per line type, and travel so far.
        self.done_items = {}
        for line_type in LINE_TYPE_ORDER:
            done = QGraphicsPathItem()
            pen = QPen(LINE_TYPE_COLORS[line_type], 2.2)
            pen.setCosmetic(True)
            done.setPen(pen)
            done.setZValue(10)
            self.preview_scene.addItem(done)
            self.done_items[line_type] = done
        self.travel_item = QGraphicsPathItem()
        travel_pen = QPen(_TRAVEL_COLOR, 1, Qt.PenStyle.DashLine)
        travel_pen.setCosmetic(True)
        self.travel_item.setPen(travel_pen)
        self.travel_item.setZValue(9)
        self.preview_scene.addItem(self.travel_item)

        self.knife = QGraphicsEllipseItem(-5, -5, 10, 10)
        self.knife.setBrush(_KNIFE_COLOR)
        self.knife.setPen(QPen(QColor(Qt.GlobalColor.black), 1))
        self.knife.setFlag(QGraphicsItem.GraphicsItemFlag.ItemIgnoresTransformations)
        self.knife.setZValue(20)
        self.preview_scene.addItem(self.knife)

        self.order_markers = []
        if len(self.plan.strokes) <= MAX_LABELLED_STROKES:
            for stroke in self.plan.strokes:
                self.order_markers.extend(self._start_marker(stroke))

        self._done_cache: dict[LineType, QPainterPath] = {}
        self._travel_cache = QPainterPath()
        self._cached_upto = 0  # moves fully drawn into the caches

    def _start_marker(self, stroke) -> list:
        """Order number and a direction arrow at the stroke's start."""
        color = LINE_TYPE_COLORS[stroke.line_type]
        start = QPointF(*stroke.start)
        label = QGraphicsSimpleTextItem(str(stroke.order))
        label.setBrush(color)
        label.setFlag(QGraphicsItem.GraphicsItemFlag.ItemIgnoresTransformations)
        label.setPos(start)
        label.setZValue(15)
        self.preview_scene.addItem(label)

        # Direction: towards the first point a little way along.
        target = stroke.points[1] if len(stroke.points) > 1 else stroke.start
        for point in stroke.points[1:]:
            target = point
            if math.hypot(point[0] - start.x(), point[1] - start.y()) > 1.0:
                break
        angle = math.degrees(math.atan2(target[1] - start.y(), target[0] - start.x()))
        arrow = QGraphicsPolygonItem(QPolygonF([QPointF(9, 0), QPointF(0, -4.5), QPointF(0, 4.5)]))
        arrow.setBrush(color)
        arrow.setPen(QPen(Qt.PenStyle.NoPen))
        arrow.setFlag(QGraphicsItem.GraphicsItemFlag.ItemIgnoresTransformations)
        arrow.setPos(start)
        arrow.setRotation(angle)
        arrow.setZValue(15)
        self.preview_scene.addItem(arrow)
        return [label, arrow]

    # -- controls ---------------------------------------------------------------------

    def _build_controls(self, preset_index: int) -> None:
        self.play_button = QPushButton(self.tr("Play"))
        self.play_button.clicked.connect(self.toggle_play)
        self.restart_button = QPushButton(self.tr("Restart"))
        self.restart_button.clicked.connect(self.restart)
        self.slider = QSlider(Qt.Orientation.Horizontal)
        self.slider.setRange(0, _SLIDER_STEPS)
        self.slider.valueChanged.connect(self._on_slider)
        self.speed_combo = QComboBox()
        for speed in PLAYBACK_SPEEDS:
            self.speed_combo.addItem(f"{speed}×", speed)
        self.speed_combo.setCurrentIndex(PLAYBACK_SPEEDS.index(DEFAULT_PLAYBACK_SPEED))
        self.speed_combo.setToolTip(self.tr("Playback speed, relative to the estimated real cutting time"))

        playback = QHBoxLayout()
        playback.addWidget(self.play_button)
        playback.addWidget(self.restart_button)
        playback.addWidget(self.slider, 1)
        playback.addWidget(self.speed_combo)

        self.material_combo = QComboBox()
        for preset in self.presets:
            self.material_combo.addItem(preset.name)
        if self.presets:
            self.material_combo.setCurrentIndex(min(max(preset_index, 0), len(self.presets) - 1))
        self.material_combo.currentIndexChanged.connect(self._update_summary)

        self.numbers_check = QCheckBox(self.tr("Show order and direction"))
        self.numbers_check.setChecked(True)
        self.numbers_check.setEnabled(bool(self.order_markers))
        self.numbers_check.toggled.connect(lambda on: [marker.setVisible(on) for marker in self.order_markers])

        self.summary_label = QLabel()
        self.summary_label.setTextFormat(Qt.TextFormat.RichText)
        self.summary_label.setWordWrap(True)
        self.summary_label.setAlignment(Qt.AlignmentFlag.AlignTop)
        self.position_label = QLabel()

        side = QWidget()
        side_layout = QVBoxLayout(side)
        form = QFormLayout()
        form.addRow(self.tr("Material"), self.material_combo)
        side_layout.addLayout(form)
        side_layout.addWidget(self.summary_label)
        side_layout.addWidget(self.numbers_check)
        side_layout.addWidget(self._legend())
        side_layout.addStretch()
        side_layout.addWidget(self.position_label)
        side.setMinimumWidth(260)

        top = QHBoxLayout()
        top.addWidget(self.view, 1)
        top.addWidget(side)

        buttons = QDialogButtonBox(QDialogButtonBox.StandardButton.Close)
        buttons.rejected.connect(self.reject)

        layout = QVBoxLayout(self)
        layout.addLayout(top, 1)
        layout.addLayout(playback)
        layout.addWidget(buttons)
        self.resize(1000, 720)

        has_job = bool(self.plan.strokes)
        for widget in (self.play_button, self.restart_button, self.slider, self.speed_combo):
            widget.setEnabled(has_job)

    def _legend(self) -> QLabel:
        rows = [
            f'<span style="color:{LINE_TYPE_COLORS[t].name()}">━━</span> {line_type_label(t)}'
            for t in LINE_TYPE_ORDER
        ]
        rows.append(f'<span style="color:{_TRAVEL_COLOR.name()}">┅┅</span> ' + self.tr("Travel (blade up)"))
        legend = QLabel("<br>".join(rows))
        legend.setTextFormat(Qt.TextFormat.RichText)
        return legend

    @property
    def preset(self):
        index = self.material_combo.currentIndex()
        return self.presets[index] if 0 <= index < len(self.presets) else None

    @property
    def speed_cm_per_s(self) -> float:
        return float(self.preset.speed) if self.preset else 5.0

    @property
    def passes(self) -> int:
        return self.preset.passes if self.preset else 1

    def estimated_seconds(self) -> float:
        return self.plan.estimated_seconds(self.speed_cm_per_s, self.passes)

    def _update_summary(self) -> None:
        plan = self.plan
        if not plan.strokes:
            self.summary_label.setText(
                "<b>" + self.tr("Nothing to cut.") + "</b><br>"
                + self.tr("Shapes set to “No cut” are left out.")
            )
            return
        rows = [
            self.tr("<b>1</b> path")
            if len(plan.strokes) == 1
            else self.tr("<b>{count}</b> paths").format(count=len(plan.strokes))
        ]
        for line_type, length in plan.length_by_type().items():
            rows.append(
                self.tr("{kind}: {length} cm").format(kind=line_type_label(line_type), length=f"{length / 10:.1f}")
            )
        rows.append(self.tr("Travel: {length} cm").format(length=f"{plan.travel_length / 10:.1f}"))
        passes = self.tr(", {passes} passes").format(passes=self.passes) if self.passes > 1 else ""
        basis = self.tr("at speed {speed}{passes}").format(speed=self.preset.speed if self.preset else "?", passes=passes)
        estimate = self.tr("Estimated time: <b>about {duration}</b>").format(
            duration=format_duration(self.estimated_seconds())
        )
        rows.append(f"{estimate}<br><small>{basis}</small>")
        if plan.outside_media:
            warning = (
                self.tr("1 path extends beyond the mat/roll and can't be cut completely.")
                if plan.outside_media == 1
                else self.tr("{count} paths extend beyond the mat/roll and can't be cut completely.").format(
                    count=plan.outside_media
                )
            )
            rows.append(f'<span style="color:#d62828"><b>{warning}</b></span>')
        self.summary_label.setText("<br>".join(rows))

    # -- playback -------------------------------------------------------------------------

    def toggle_play(self) -> None:
        if self.playing:
            self.pause()
        else:
            if self.distance >= self.timeline.total:
                self.seek(0.0)
            self.playing = True
            self.play_button.setText(self.tr("Pause"))
            self.timer.start()

    def pause(self) -> None:
        self.playing = False
        self.play_button.setText(self.tr("Play"))
        self.timer.stop()

    def restart(self) -> None:
        self.seek(0.0)
        if not self.playing:
            self.toggle_play()

    def _tick(self) -> None:
        total_seconds = max(self.estimated_seconds(), 1e-6)
        speed_factor = self.speed_combo.currentData() or 1
        # Distance per real second, so the playback runs at "speed x" the
        # estimated real time (travel and cutting at the same pace).
        mm_per_second = self.timeline.total / total_seconds * speed_factor
        self.seek(self.distance + mm_per_second * _FRAME_MS / 1000)
        if self.distance >= self.timeline.total:
            self.pause()

    def _on_slider(self, value: int) -> None:
        if self.slider.isSliderDown() or not self.playing:
            self.seek(self.timeline.total * value / _SLIDER_STEPS, from_slider=True)

    def seek(self, distance: float, from_slider: bool = False) -> None:
        self.distance = min(max(distance, 0.0), self.timeline.total)
        index, partial, position = self.timeline.locate(self.distance)
        if index < self._cached_upto:
            self._done_cache = {}
            self._travel_cache = QPainterPath()
            self._cached_upto = 0
        for move_index in range(self._cached_upto, index):
            kind, points, line_type = self.timeline.moves[move_index]
            target = self._travel_cache if kind == "travel" else self._done_cache.setdefault(line_type, QPainterPath())
            target.addPath(_polyline_path(points))
        self._cached_upto = index

        current_kind, _, current_type = self.timeline.moves[index] if self.timeline.moves else ("travel", [], None)
        for line_type, item in self.done_items.items():
            path = QPainterPath(self._done_cache.get(line_type, QPainterPath()))
            if current_kind == "stroke" and current_type is line_type and len(partial) > 1:
                path.addPath(_polyline_path(partial))
            item.setPath(path)
        travel = QPainterPath(self._travel_cache)
        if current_kind == "travel" and len(partial) > 1:
            travel.addPath(_polyline_path(partial))
        self.travel_item.setPath(travel)
        self.knife.setPos(position)

        if not from_slider:
            self.slider.blockSignals(True)
            self.slider.setValue(round(_SLIDER_STEPS * self.distance / self.timeline.total) if self.timeline.total else 0)
            self.slider.blockSignals(False)
        done_strokes = sum(1 for kind, _, _ in self.timeline.moves[:index] if kind == "stroke")
        if current_kind == "stroke" and self.distance >= self.timeline.total:
            done_strokes += 1
        elapsed = self.estimated_seconds() * (self.distance / self.timeline.total if self.timeline.total else 0)
        self.position_label.setText(
            self.tr("Path {current} of {count} · {elapsed} of about {total}").format(
                current=min(done_strokes + (1 if current_kind == "stroke" else 0), len(self.plan.strokes)),
                count=len(self.plan.strokes),
                elapsed=format_duration(elapsed),
                total=format_duration(self.estimated_seconds()),
            )
        )

    def showEvent(self, event) -> None:
        super().showEvent(event)
        self.view.fit()

    def done(self, result: int) -> None:
        self.timer.stop()
        super().done(result)
