import os
import time

from PySide6.QtCore import QRectF, Qt, QTimer
from PySide6.QtGui import QAction, QActionGroup, QImage, QKeySequence, QTransform
from shiboken6 import isValid
from PySide6.QtWidgets import (
    QCheckBox,
    QComboBox,
    QDockWidget,
    QDoubleSpinBox,
    QSpinBox,
    QFileDialog,
    QFormLayout,
    QInputDialog,
    QLabel,
    QListWidget,
    QMainWindow,
    QMessageBox,
    QStackedWidget,
    QToolBar,
    QVBoxLayout,
    QWidget,
)

from silhouette_studio_libre.app.color_button import ColorButton
from silhouette_studio_libre.app.cut_preview_dialog import CutPreviewDialog
from silhouette_studio_libre.app.import_image_dialog import ImportImageDialog
from silhouette_studio_libre.app.offset_dialog import OffsetDialog
from silhouette_studio_libre.app.i18n import LANGUAGES, SYSTEM, language_setting, set_language_setting
from silhouette_studio_libre.app.rulers import RulerFrame
from silhouette_studio_libre.app.user_data import RecentFiles, RecoveryEntry, RecoveryFile, find_orphaned_recoveries
from silhouette_studio_libre.app.smooth_dialog import SmoothDialog
from silhouette_studio_libre.canvas.dxf_io import DxfReadError, read_dxf
from silhouette_studio_libre.canvas.tracing import TraceOptions, image_size_mm, trace_image
from silhouette_studio_libre.canvas.boolean_ops import BooleanOp, boolean_op_label
from silhouette_studio_libre.canvas.line_type import LineType, line_type_label
from silhouette_studio_libre.canvas.mat import (
    DEFAULT_MATERIAL_COLOR,
    DEFAULT_ROLL_LENGTH_MM,
    DEFAULT_ROLL_WIDTH_MM,
    MAT_SIZES_MM,
    ROLL_MAX_WIDTH_MM,
    MediaType,
)
from silhouette_studio_libre.canvas.scene import CanvasScene
from silhouette_studio_libre.canvas.shape_geometry import MAX_POINTS, MAX_SIDES, MIN_POINTS, MIN_SIDES
from silhouette_studio_libre.canvas.shapes import RectShapeItem, TextShapeItem
from silhouette_studio_libre.canvas.snapping import GRID_SPACINGS_MM
from silhouette_studio_libre.canvas.shapes import DEFAULT_FILL_COLOR, DEFAULT_LINE_COLOR
from silhouette_studio_libre.canvas.transforms import Alignment, group_scene_rect
from silhouette_studio_libre.canvas.view import CanvasView, Tool
from silhouette_studio_libre.materials.presets import load_presets
from silhouette_studio_libre.project.io import PROJECT_EXTENSION, open_project, save_project


# How often unsaved work is copied for crash recovery.
AUTOSAVE_INTERVAL_MS = 60_000


class MainWindow(QMainWindow):
    def __init__(self):
        super().__init__()
        self.setWindowTitle("Silhouette Studio Libre")
        self.resize(1100, 750)

        self.current_file_path: str | None = None
        self.recent_files = RecentFiles()
        self.recovery_file = RecoveryFile()
        # Restored-from-autosave work counts as unsaved until saved, even
        # though nothing has been edited since restoring it.
        self._restored_unsaved = False

        self.scene = CanvasScene()
        self.view = CanvasView(self.scene)
        self.ruler_frame = RulerFrame(self.view)
        self.setCentralWidget(self.ruler_frame)

        self._build_tool_bar()
        self._build_shape_options_bar()
        self._build_transform_dock()
        self._build_media_dock()
        self._build_materials_dock()
        self._build_menu()
        self._build_edit_menu()
        self._build_object_menu()
        self._build_shapes_menu()
        self._build_view_menu()
        self._build_cut_menu()

        # Syncs the scene rect to the media dock's initial selection (a
        # mat preset by default), which also matches the scene's own
        # built-in default mat -- single source of truth from here on.
        self._apply_media()
        self._mark_saved()

        # Deferred to after the window is actually shown/sized, since
        # fitInView needs the viewport's final size to compute the zoom.
        QTimer.singleShot(0, self.view.fit_mat)

        self.autosave_timer = QTimer(self)
        self.autosave_timer.setInterval(AUTOSAVE_INTERVAL_MS)
        self.autosave_timer.timeout.connect(self.autosave)
        self.autosave_timer.start()

    # -- toolbar: drawing tools + line-type picker -------------------------

    def _build_tool_bar(self) -> None:
        bar = QToolBar(self.tr("Tools"), self)
        self.addToolBar(bar)

        tool_group = QActionGroup(self)
        tool_group.setExclusive(True)

        self.tool_actions: dict[Tool, QAction] = {}
        for label, tool in (
            (self.tr("Select"), Tool.SELECT),
            (self.tr("Nodes"), Tool.NODE),
            (self.tr("Rectangle"), Tool.RECT),
            (self.tr("Ellipse"), Tool.ELLIPSE),
            (self.tr("Line"), Tool.LINE),
            (self.tr("Polygon"), Tool.POLYGON),
            (self.tr("Star"), Tool.STAR),
            (self.tr("Freehand"), Tool.PATH),
            (self.tr("Bézier"), Tool.BEZIER),
            (self.tr("Text"), Tool.TEXT),
        ):
            action = QAction(label, self)
            action.setCheckable(True)
            action.triggered.connect(lambda _checked=False, tool=tool: self.view.set_tool(tool))
            tool_group.addAction(action)
            bar.addAction(action)
            self.tool_actions[tool] = action
        self.tool_actions[Tool.SELECT].setChecked(True)
        # The view switches back to Select on its own after each drawn
        # shape; without this the toolbar kept highlighting the draw tool.
        self.view.toolChanged.connect(self._on_tool_changed)

        bar.addSeparator()
        bar.addWidget(QLabel(self.tr("Line type: ")))
        self.line_type_combo = QComboBox()
        for line_type in LineType:
            self.line_type_combo.addItem(line_type_label(line_type), line_type)
        self.line_type_combo.currentIndexChanged.connect(self._on_line_type_changed)
        bar.addWidget(self.line_type_combo)

        bar.addSeparator()
        bar.addWidget(QLabel(self.tr("Fill: ")))
        self.fill_color_button = ColorButton(DEFAULT_FILL_COLOR)
        self.fill_color_button.colorChanged.connect(self._on_fill_color_changed)
        bar.addWidget(self.fill_color_button)

        bar.addWidget(QLabel(self.tr("Line color: ")))
        self.line_color_button = ColorButton(DEFAULT_LINE_COLOR)
        self.line_color_button.colorChanged.connect(self._on_line_color_changed)
        bar.addWidget(self.line_color_button)

        # Keeps these controls showing the selected shape's own line
        # type/colors instead of whatever was last picked for new shapes.
        self.scene.selectionChanged.connect(self._sync_shape_controls_from_selection)

    def _on_tool_changed(self, tool: Tool) -> None:
        self.tool_actions[tool].setChecked(True)
        # The pen and node tools rely on gestures (double-click, Alt-drag)
        # that nothing on screen would otherwise reveal.
        hints = {
            Tool.NODE: self.tr(
                "Click a shape to edit its points. Drag points or handles (Alt: break a smooth point); "
                "double-click the outline to add a point, a point to toggle corner/smooth; Delete removes it."
            ),
            Tool.BEZIER: self.tr(
                "Click: corner point. Drag: smooth point. Click the start point to close; "
                "double-click or Enter to finish; Backspace removes the last point; Esc discards."
            ),
            Tool.LINE: self.tr("Drag to draw a line. Shift: 15° steps."),
            Tool.RECT: self.tr("Drag to draw a rectangle. Shift: square. Corner radius in the bar above."),
            Tool.ELLIPSE: self.tr("Drag to draw an ellipse. Shift: circle."),
            Tool.TEXT: self.tr(
                "Click to place text, or click existing text to edit it. "
                "Text stays editable (double-click it) until converted to outlines."
            ),
            Tool.POLYGON: self.tr(
                "Drag to draw a polygon filling the box. Shift: regular. Number of sides in the bar above."
            ),
            Tool.STAR: self.tr(
                "Drag to draw a star filling the box. Shift: regular. Points and inner radius in the bar above."
            ),
        }
        if tool in hints:
            self.statusBar().showMessage(hints[tool])
        else:
            self.statusBar().clearMessage()
        self._update_shape_options()

    # -- shape options bar: corner radius, polygon sides, star points ------------

    def _build_shape_options_bar(self) -> None:
        self.addToolBarBreak()
        bar = QToolBar(self.tr("Shape options"), self)
        bar.setObjectName("shape-options")
        self.addToolBar(bar)
        self.shape_options_bar = bar

        def spin(minimum, maximum, value, suffix="", decimals=None):
            box = QDoubleSpinBox() if decimals is not None else QSpinBox()
            if decimals is not None:
                box.setDecimals(decimals)
            box.setRange(minimum, maximum)
            box.setValue(value)
            box.setSuffix(suffix)
            return box

        self.corner_radius_spin = spin(0.0, 500.0, self.view.corner_radius, " mm", decimals=1)
        self.corner_radius_spin.setToolTip(self.tr("Rounded corners for new rectangles, and for the selected ones"))
        self.corner_radius_spin.valueChanged.connect(self._on_corner_radius_changed)
        self.polygon_sides_spin = spin(MIN_SIDES, MAX_SIDES, self.view.polygon_sides)
        self.polygon_sides_spin.valueChanged.connect(lambda value: setattr(self.view, "polygon_sides", value))
        self.star_points_spin = spin(MIN_POINTS, MAX_POINTS, self.view.star_points)
        self.star_points_spin.valueChanged.connect(lambda value: setattr(self.view, "star_points", value))
        self.star_inner_spin = spin(5, 95, round(self.view.star_inner_ratio * 100), " %")
        self.star_inner_spin.setToolTip(self.tr("Inner radius as a share of the outer one: small = spiky, large = blunt"))
        self.star_inner_spin.valueChanged.connect(lambda value: setattr(self.view, "star_inner_ratio", value / 100))

        # Each option as a (label, widget) pair of toolbar actions, so a
        # whole option can be shown or hidden.
        self._shape_option_actions = {}
        for key, label, widget in (
            ("corner_radius", self.tr("Corner radius: "), self.corner_radius_spin),
            ("sides", self.tr("Sides: "), self.polygon_sides_spin),
            ("points", self.tr("Points: "), self.star_points_spin),
            ("inner", self.tr("Inner radius: "), self.star_inner_spin),
        ):
            self._shape_option_actions[key] = (bar.addWidget(QLabel(label)), bar.addWidget(widget))
        self._no_shape_options = bar.addWidget(QLabel(self.tr("No options for this tool or selection.")))
        self._no_shape_options.defaultWidget().setEnabled(False)

        self.scene.selectionChanged.connect(self._update_shape_options)
        self._update_shape_options()

    def _selected_rects(self) -> list:
        return [item for item in self.view.selected_shapes_bottom_to_top() if isinstance(item, RectShapeItem)]

    def _update_shape_options(self) -> None:
        if not isValid(self.scene):  # the scene is being torn down
            return
        tool = self.view.tool
        rects = self._selected_rects() if tool is Tool.SELECT else []
        visible = {
            "corner_radius": tool is Tool.RECT or bool(rects),
            "sides": tool is Tool.POLYGON,
            "points": tool is Tool.STAR,
            "inner": tool is Tool.STAR,
        }
        for key, actions in self._shape_option_actions.items():
            for action in actions:
                action.setVisible(visible[key])
        self._no_shape_options.setVisible(not any(visible.values()))
        # Show the selected rectangle's own radius (without applying it).
        value = rects[0].corner_radius if rects else self.view.corner_radius
        self.corner_radius_spin.blockSignals(True)
        self.corner_radius_spin.setValue(value)
        self.corner_radius_spin.blockSignals(False)

    def _on_corner_radius_changed(self, value: float) -> None:
        rects = self._selected_rects() if self.view.tool is Tool.SELECT else []
        if not rects:
            self.view.corner_radius = value
            return
        for item in rects:
            item.corner_radius = value
        self.view.history.record("Corner radius", merge=True)

    def _on_line_type_changed(self, index: int) -> None:
        line_type = self.line_type_combo.itemData(index)
        self.view.default_line_type = line_type
        self.scene.set_line_type_for_selection(line_type)
        self.view.history.record("Change line type")

    def _on_fill_color_changed(self, color) -> None:
        self.view.default_fill_color = color
        self.scene.set_fill_color_for_selection(color)
        self.view.history.record("Change fill color")

    def _on_line_color_changed(self, color) -> None:
        self.view.default_line_color = color
        self.scene.set_line_color_for_selection(color)
        self.view.history.record("Change line color")

    def _sync_shape_controls_from_selection(self) -> None:
        """Show the selected shape's own line type/colors in the toolbar;
        with nothing selected, show the defaults the next new shape will
        get. (Leaving the last selection's values up after deselecting
        made the swatches lie about what drawing would produce.)
        """
        if not isValid(self.scene):  # the scene is being torn down
            return
        selected = [item for item in self.scene.selectedItems() if hasattr(item, "line_type")]
        if selected:
            line_type, fill, line = selected[0].line_type, selected[0].fill_color, selected[0].line_color
        else:
            line_type = self.view.default_line_type
            fill, line = self.view.default_fill_color, self.view.default_line_color

        self.line_type_combo.blockSignals(True)
        index = self.line_type_combo.findData(line_type)
        if index >= 0:
            self.line_type_combo.setCurrentIndex(index)
        self.line_type_combo.blockSignals(False)

        self.fill_color_button.set_color(fill)
        self.line_color_button.set_color(line)

    # -- page/media dock: mat presets, or roll-fed media -----------------

    def _build_media_dock(self) -> None:
        dock = QDockWidget(self.tr("Page"), self)
        panel = QWidget()
        layout = QVBoxLayout(panel)

        self.media_type_combo = QComboBox()
        self.media_type_combo.addItem(self.tr("Mat"), MediaType.MAT)
        self.media_type_combo.addItem(self.tr("Roll"), MediaType.ROLL)
        self.media_type_combo.currentIndexChanged.connect(self._on_media_type_changed)
        layout.addWidget(self.media_type_combo)

        self.media_stack = QStackedWidget()

        self.mat_preset_combo = QComboBox()
        for name, size in MAT_SIZES_MM.items():
            self.mat_preset_combo.addItem(name, size)
        self.mat_preset_combo.currentIndexChanged.connect(self._apply_media)
        self.media_stack.addWidget(self.mat_preset_combo)

        roll_widget = QWidget()
        roll_form = QFormLayout(roll_widget)
        self.roll_width_spin = QDoubleSpinBox()
        self.roll_width_spin.setRange(10.0, ROLL_MAX_WIDTH_MM)
        self.roll_width_spin.setSuffix(" mm")
        self.roll_width_spin.setValue(DEFAULT_ROLL_WIDTH_MM)
        self.roll_width_spin.valueChanged.connect(self._apply_media)
        self.roll_length_spin = QDoubleSpinBox()
        self.roll_length_spin.setRange(10.0, 20000.0)
        self.roll_length_spin.setSuffix(" mm")
        self.roll_length_spin.setValue(DEFAULT_ROLL_LENGTH_MM)
        self.roll_length_spin.valueChanged.connect(self._apply_media)
        roll_form.addRow(self.tr("Width (max 305mm)"), self.roll_width_spin)
        roll_form.addRow(self.tr("Length"), self.roll_length_spin)
        self.media_stack.addWidget(roll_widget)

        layout.addWidget(self.media_stack)

        material_row = QWidget()
        material_layout = QFormLayout(material_row)
        self.material_color_button = ColorButton(DEFAULT_MATERIAL_COLOR)
        self.material_color_button.colorChanged.connect(self._on_material_color_changed)
        material_layout.addRow(self.tr("Material color"), self.material_color_button)
        layout.addWidget(material_row)

        layout.addStretch(1)
        dock.setWidget(panel)
        self.addDockWidget(Qt.DockWidgetArea.RightDockWidgetArea, dock)

    def _on_material_color_changed(self, color) -> None:
        self.scene.mat.set_material_color(color)
        self._update_window_title()

    def _on_media_type_changed(self, index: int) -> None:
        self.media_stack.setCurrentIndex(index)
        self._apply_media()

    def _apply_media(self) -> None:
        if self.media_type_combo.currentData() == MediaType.MAT:
            width, height = self.mat_preset_combo.currentData()
            title = self.mat_preset_combo.currentText()
        else:
            width = self.roll_width_spin.value()
            height = self.roll_length_spin.value()
            title = self.tr("Roll · {width} × {height} mm").format(width=f"{width:.0f}", height=f"{height:.0f}")

        self.scene.mat.set_size_mm(width, height)
        self.scene.mat.set_title(title)
        # Generous room around the media, so it can be panned (middle mouse)
        # well off-center even when zoomed out to fit.
        margin = max(width, height)
        self.scene.setSceneRect(-margin, -margin, width + 2 * margin, height + 2 * margin)
        self.view.fit_mat()
        self._update_window_title()

    def _sync_media_controls_from_scene(self) -> None:
        """After opening a project, make the dock reflect whatever page
        size load_svg just restored on the mat -- otherwise the controls
        would show stale state while the canvas shows a different page."""
        width, height = self.scene.mat.size_mm()
        match_index = next(
            (
                i
                for i in range(self.mat_preset_combo.count())
                if all(abs(a - b) < 0.1 for a, b in zip(self.mat_preset_combo.itemData(i), (width, height)))
            ),
            None,
        )
        controls = (self.media_type_combo, self.mat_preset_combo, self.roll_width_spin, self.roll_length_spin)
        for widget in controls:
            widget.blockSignals(True)
        try:
            if match_index is not None:
                self.media_type_combo.setCurrentIndex(0)
                self.mat_preset_combo.setCurrentIndex(match_index)
            else:
                self.media_type_combo.setCurrentIndex(1)
                self.roll_width_spin.setValue(
                    min(max(width, self.roll_width_spin.minimum()), self.roll_width_spin.maximum())
                )
                self.roll_length_spin.setValue(
                    min(max(height, self.roll_length_spin.minimum()), self.roll_length_spin.maximum())
                )
            self.media_stack.setCurrentIndex(self.media_type_combo.currentIndex())
        finally:
            for widget in controls:
                widget.blockSignals(False)
        self._apply_media()
        # load_svg already applied the loaded material color to scene.mat
        # directly; this just brings the button's swatch back in sync.
        self.material_color_button.set_color(self.scene.mat.material_color())

    # -- materials dock -----------------------------------------------------

    def _build_materials_dock(self) -> None:
        dock = QDockWidget(self.tr("Materials"), self)
        panel = QWidget()
        layout = QVBoxLayout(panel)
        self.materials_list = QListWidget()
        self.presets = load_presets()
        for preset in self.presets:
            self.materials_list.addItem(
                self.tr("{name}  (depth {depth}, force {force}, speed {speed})").format(
                    name=preset.name, depth=preset.blade_depth, force=preset.force, speed=preset.speed
                )
            )
        if self.presets:
            self.materials_list.setCurrentRow(0)
        layout.addWidget(self.materials_list)
        dock.setWidget(panel)
        self.addDockWidget(Qt.DockWidgetArea.RightDockWidgetArea, dock)

    @property
    def active_preset(self):
        row = self.materials_list.currentRow()
        return self.presets[row] if 0 <= row < len(self.presets) else None

    # -- menu: project file I/O ---------------------------------------------

    def _build_menu(self) -> None:
        menu = self.menuBar().addMenu(self.tr("File"))

        def add(label: str, shortcut, slot) -> None:
            action = QAction(label, self)
            action.setShortcut(shortcut)
            action.triggered.connect(slot)
            menu.addAction(action)

        add(self.tr("New"), QKeySequence.StandardKey.New, self._on_new)
        add(self.tr("Open..."), QKeySequence.StandardKey.Open, self._on_open)
        self.recent_menu = menu.addMenu(self.tr("Open Recent"))
        self.recent_menu.aboutToShow.connect(self._fill_recent_menu)
        add(self.tr("Import (Image / DXF)..."), QKeySequence("Ctrl+I"), self._on_import)
        add(self.tr("Save"), QKeySequence.StandardKey.Save, self._save)
        add(self.tr("Save As..."), QKeySequence("Ctrl+Shift+S"), self._save_as)
        menu.addSeparator()
        add(self.tr("Quit"), QKeySequence.StandardKey.Quit, self.close)

        self.view.history.stack.cleanChanged.connect(self._update_window_title)

    # -- unsaved changes ----------------------------------------------------
    #
    # Shape edits are tracked by the undo stack's clean state (undoing back
    # to the saved state counts as unmodified again). Page settings aren't
    # on the undo stack, so they're compared against what was last saved.

    def _page_state(self) -> tuple:
        return (self.scene.mat.size_mm(), self.scene.mat.material_color().rgba())

    def is_modified(self) -> bool:
        return (
            self._restored_unsaved
            or not self.view.history.stack.isClean()
            or self._page_state() != self._saved_page_state
        )

    def _mark_saved(self) -> None:
        """The project now matches its file (or is a fresh, empty one), so
        there's nothing to recover any more."""
        self.view.history.stack.setClean()
        self._saved_page_state = self._page_state()
        self._restored_unsaved = False
        self.recovery_file.discard()
        self._update_window_title()

    # -- autosave / crash recovery --------------------------------------------

    def autosave(self) -> bool:
        """Copy unsaved work to this window's recovery file (and drop the
        copy once there's nothing unsaved). Returns whether it wrote."""
        if not self.is_modified():
            self.recovery_file.discard()
            return False
        try:
            self.recovery_file.write(lambda path: save_project(str(path), self.scene), self.current_file_path)
        except OSError as error:
            self.statusBar().showMessage(self.tr("Autosave failed: {error}").format(error=error), 8000)
            return False
        return True

    def offer_recovery(self) -> bool:
        """At startup: offer to restore work left behind by a session that
        crashed, newest first. Returns whether something was restored."""
        for entry in find_orphaned_recoveries(self.recovery_file.directory):
            answer = self._ask_restore(entry)
            if answer == QMessageBox.StandardButton.Yes:
                if self.restore_recovery(entry):
                    return True
            elif answer == QMessageBox.StandardButton.No:
                entry.discard()
            # Cancel ("Later"): keep it for the next start.
        return False

    def _ask_restore(self, entry: RecoveryEntry) -> QMessageBox.StandardButton:
        name = os.path.basename(entry.original_path) if entry.original_path else self.tr("an untitled project")
        when = time.strftime("%Y-%m-%d %H:%M", time.localtime(entry.saved_at))
        box = QMessageBox(self)
        box.setIcon(QMessageBox.Icon.Question)
        box.setWindowTitle(self.tr("Restore unsaved work?"))
        box.setText(
            self.tr(
                "Silhouette Studio Libre was not closed properly.\n"
                "Restore the unsaved changes to {name} from {when}?"
            ).format(name=name, when=when)
        )
        box.setStandardButtons(
            QMessageBox.StandardButton.Yes | QMessageBox.StandardButton.No | QMessageBox.StandardButton.Cancel
        )
        box.button(QMessageBox.StandardButton.Yes).setText(self.tr("Restore"))
        box.button(QMessageBox.StandardButton.No).setText(self.tr("Discard"))
        box.button(QMessageBox.StandardButton.Cancel).setText(self.tr("Later"))
        box.setDefaultButton(QMessageBox.StandardButton.Yes)
        return QMessageBox.StandardButton(box.exec())

    def restore_recovery(self, entry: RecoveryEntry) -> bool:
        try:
            open_project(str(entry.project_path), self.scene)
        except (OSError, ValueError, SyntaxError) as error:
            QMessageBox.warning(
                self, self.tr("Restore"), self.tr("Could not restore the autosaved work:\n{error}").format(error=error)
            )
            return False
        self.current_file_path = entry.original_path
        self._sync_media_controls_from_scene()
        self.view.history.reset()
        self._mark_saved()
        self._restored_unsaved = True
        entry.discard()
        self.autosave()  # it's this session's unsaved work now
        self._update_window_title()
        self.statusBar().showMessage(self.tr("Restored unsaved work. Save it to keep it."), 10000)
        return True

    # -- recent files ---------------------------------------------------------

    def _fill_recent_menu(self) -> None:
        self.recent_menu.clear()
        entries = self.recent_files.entries()
        if not entries:
            placeholder = self.recent_menu.addAction(self.tr("No recent files"))
            placeholder.setEnabled(False)
            return
        for number, path in enumerate(entries, start=1):
            # "&" is Qt's mnemonic marker: doubled in names to show as itself.
            name, folder = (part.replace("&", "&&") for part in (os.path.basename(path), os.path.dirname(path)))
            action = self.recent_menu.addAction(f"&{number % 10}  {name}  —  {folder}")
            action.setToolTip(path)
            action.triggered.connect(lambda _=False, path=path: self.open_recent(path))
        self.recent_menu.addSeparator()
        self.recent_menu.addAction(self.tr("Clear List"), self.recent_files.clear)

    def open_recent(self, path: str) -> bool:
        if not os.path.exists(path):
            QMessageBox.warning(
                self, self.tr("Open Recent"), self.tr("{path}\nno longer exists; removed from the list.").format(path=path)
            )
            self.recent_files.remove(path)
            return False
        if not self._confirm_discard_changes():
            return False
        return self.open_project_file(path)

    def _update_window_title(self) -> None:
        if not hasattr(self, "_saved_page_state"):
            return  # still constructing; __init__ marks the initial state saved
        name = os.path.basename(self.current_file_path) if self.current_file_path else self.tr("Untitled")
        self.setWindowTitle(f"{name}[*] — Silhouette Studio Libre")
        self.setWindowModified(self.is_modified())

    def _ask_save_changes(self) -> QMessageBox.StandardButton:
        return QMessageBox.question(
            self,
            self.tr("Unsaved changes"),
            self.tr("This project has unsaved changes. Save them first?"),
            QMessageBox.StandardButton.Save | QMessageBox.StandardButton.Discard | QMessageBox.StandardButton.Cancel,
            QMessageBox.StandardButton.Save,
        )

    def _confirm_discard_changes(self) -> bool:
        """True if it's fine to throw away the current project now."""
        if not self.is_modified():
            return True
        answer = self._ask_save_changes()
        if answer == QMessageBox.StandardButton.Save:
            return self._save()
        return answer == QMessageBox.StandardButton.Discard

    def closeEvent(self, event) -> None:
        if self._confirm_discard_changes():
            # Closed on purpose: whatever wasn't saved was let go.
            self.autosave_timer.stop()
            self.recovery_file.discard()
            event.accept()
        else:
            event.ignore()

    # -- menu: copy/paste/duplicate ------------------------------------------

    def _build_edit_menu(self) -> None:
        menu = self.menuBar().addMenu(self.tr("Edit"))

        undo_action = self.view.history.stack.createUndoAction(self, self.tr("Undo"))
        undo_action.setShortcut(QKeySequence.StandardKey.Undo)
        menu.addAction(undo_action)

        redo_action = self.view.history.stack.createRedoAction(self, self.tr("Redo"))
        redo_action.setShortcut(QKeySequence.StandardKey.Redo)
        menu.addAction(redo_action)

        menu.addSeparator()
        select_all_action = QAction(self.tr("Select All"), self)
        select_all_action.setShortcut(QKeySequence.StandardKey.SelectAll)
        select_all_action.triggered.connect(self.view.select_all)
        menu.addAction(select_all_action)

        menu.addSeparator()
        copy_action = QAction(self.tr("Copy"), self)
        copy_action.setShortcut(QKeySequence.StandardKey.Copy)
        copy_action.triggered.connect(self.view.copy_selection)
        menu.addAction(copy_action)

        paste_action = QAction(self.tr("Paste"), self)
        paste_action.setShortcut(QKeySequence.StandardKey.Paste)
        paste_action.triggered.connect(self.view.paste_clipboard)
        menu.addAction(paste_action)

        duplicate_action = QAction(self.tr("Duplicate"), self)
        duplicate_action.setShortcut(QKeySequence("Ctrl+D"))
        duplicate_action.triggered.connect(self.view.duplicate_selection)
        menu.addAction(duplicate_action)

        delete_action = QAction(self.tr("Delete"), self)
        delete_action.setShortcuts([QKeySequence(QKeySequence.StandardKey.Delete), QKeySequence(Qt.Key.Key_Backspace)])
        delete_action.triggered.connect(self.view.delete_selection)
        menu.addAction(delete_action)

    # -- menu: object stacking order ------------------------------------------

    def _build_object_menu(self) -> None:
        menu = self.menuBar().addMenu(self.tr("Object"))
        # Inkscape's keys: layout-independent, unlike Ctrl+[ / Ctrl+], which
        # need AltGr on a German keyboard.
        for label, key, slot in (
            (self.tr("Bring to Front"), Qt.Key.Key_Home, self.view.bring_to_front),
            (self.tr("Bring Forward"), Qt.Key.Key_PageUp, self.view.bring_forward),
            (self.tr("Send Backward"), Qt.Key.Key_PageDown, self.view.send_backward),
            (self.tr("Send to Back"), Qt.Key.Key_End, self.view.send_to_back),
        ):
            action = QAction(label, self)
            action.setShortcut(QKeySequence(key))
            action.triggered.connect(slot)
            menu.addAction(action)

        align_menu = menu.addMenu(self.tr("Align && Distribute"))
        align_menu.setToolTipsVisible(True)
        for label, alignment in (
            (self.tr("Align Left"), Alignment.LEFT),
            (self.tr("Align Center"), Alignment.H_CENTER),
            (self.tr("Align Right"), Alignment.RIGHT),
            (self.tr("Align Top"), Alignment.TOP),
            (self.tr("Align Middle"), Alignment.V_CENTER),
            (self.tr("Align Bottom"), Alignment.BOTTOM),
        ):
            action = QAction(label, self)
            action.setToolTip(self.tr("Aligns to each other -- or to the mat, if only one shape/group is selected"))
            action.triggered.connect(lambda _checked=False, alignment=alignment: self.view.align_selection(alignment))
            align_menu.addAction(action)
        align_menu.addSeparator()
        for label, horizontal in ((self.tr("Distribute Horizontally"), True), (self.tr("Distribute Vertically"), False)):
            action = QAction(label, self)
            action.setToolTip(self.tr("Equal gaps between three or more shapes/groups"))
            action.triggered.connect(lambda _checked=False, horizontal=horizontal: self.view.distribute_selection(horizontal))
            align_menu.addAction(action)

        menu.addSeparator()
        for label, shortcut, slot in (
            (self.tr("Group"), QKeySequence("Ctrl+G"), self.view.group_selection),
            (self.tr("Ungroup"), QKeySequence("Ctrl+Shift+G"), self.view.ungroup_selection),
        ):
            action = QAction(label, self)
            action.setShortcut(shortcut)
            action.triggered.connect(slot)
            menu.addAction(action)

        menu.addSeparator()
        self.edit_text_action = QAction(self.tr("Edit Text..."), self)
        self.edit_text_action.setStatusTip(self.tr("Change the selected text (or double-click it)"))
        self.edit_text_action.triggered.connect(self._on_edit_text)
        menu.addAction(self.edit_text_action)
        self.convert_text_action = QAction(self.tr("Convert Text to Outlines"), self)
        self.convert_text_action.setShortcut(QKeySequence("Ctrl+Shift+O"))
        self.convert_text_action.setStatusTip(self.tr("Turn the selected text into plain paths (no longer editable as text)"))
        self.convert_text_action.triggered.connect(self.view.convert_text_to_outlines)
        menu.addAction(self.convert_text_action)
        self.scene.selectionChanged.connect(self._update_text_actions)
        self._update_text_actions()

        menu.addSeparator()
        for label, shortcut, slot in (
            (self.tr("Flip Horizontal"), QKeySequence("H"), lambda: self.view.flip_selection(horizontal=True)),
            (self.tr("Flip Vertical"), QKeySequence("V"), lambda: self.view.flip_selection(horizontal=False)),
            (self.tr("Rotate 90° Clockwise"), QKeySequence("Ctrl+R"), lambda: self.view.rotate_selection(90)),
            (self.tr("Rotate 90° Counter-clockwise"), QKeySequence("Ctrl+Shift+R"), lambda: self.view.rotate_selection(-90)),
            (self.tr("Rotate 180°"), QKeySequence(), lambda: self.view.rotate_selection(180)),
            (self.tr("Rotate..."), QKeySequence(), self._on_rotate_by),
        ):
            action = QAction(label, self)
            action.setShortcut(shortcut)
            action.triggered.connect(slot)
            menu.addAction(action)

    def _on_rotate_by(self) -> None:
        if not self.view.selected_shapes_bottom_to_top():
            return
        degrees, accepted = QInputDialog.getDouble(
            self, self.tr("Rotate"), self.tr("Angle (degrees, clockwise):"), 15.0, -360.0, 360.0, 2
        )
        if accepted:
            self.view.rotate_selection(degrees)

    # -- dock: exact position/size in mm ------------------------------------

    def _build_transform_dock(self) -> None:
        dock = QDockWidget(self.tr("Transform"), self)
        self.transform_panel = QWidget()
        form = QFormLayout(self.transform_panel)

        self.transform_spins: dict[str, QDoubleSpinBox] = {}
        for key, label, minimum in (("x", "X", -10000.0), ("y", "Y", -10000.0), ("w", self.tr("Width"), 0.0), ("h", self.tr("Height"), 0.0)):
            spin = QDoubleSpinBox()
            spin.setRange(minimum, 10000.0)
            spin.setDecimals(2)
            spin.setSuffix(" mm")
            # typed values apply on Enter/focus-out, not on every keystroke
            spin.setKeyboardTracking(False)
            spin.valueChanged.connect(lambda value, key=key: self._on_transform_edited(key, value))
            form.addRow(label, spin)
            self.transform_spins[key] = spin

        self.keep_proportions_check = QCheckBox(self.tr("Keep proportions"))
        self.keep_proportions_check.setChecked(True)
        form.addRow(self.keep_proportions_check)

        dock.setWidget(self.transform_panel)
        self.addDockWidget(Qt.DockWidgetArea.RightDockWidgetArea, dock)

        self.scene.selectionChanged.connect(self._sync_transform_panel)
        # covers drag moves/resizes (recorded on release), nudges, undo/redo
        self.view.history.stack.indexChanged.connect(self._sync_transform_panel)
        self._sync_transform_panel()

    def _sync_transform_panel(self) -> None:
        if not isValid(self.scene):  # the scene is being torn down
            return
        items = self.view.selected_shapes_bottom_to_top()
        self.transform_panel.setEnabled(bool(items))
        rect = group_scene_rect(items) if items else QRectF()
        for key, value in (("x", rect.x()), ("y", rect.y()), ("w", rect.width()), ("h", rect.height())):
            spin = self.transform_spins[key]
            spin.blockSignals(True)
            spin.setValue(value)
            spin.blockSignals(False)

    def _on_transform_edited(self, key: str, value: float) -> None:
        items = self.view.selected_shapes_bottom_to_top()
        if not items:
            return
        # Build the target from the exact current rect, changing only the
        # edited field -- reading all four (2-decimal) spinboxes back would
        # quietly resize by rounding error on a plain move.
        current = group_scene_rect(items)
        if key == "x":
            self.view.move_selection(value - current.x(), 0)
        elif key == "y":
            self.view.move_selection(0, value - current.y())
        else:
            width, height = current.width(), current.height()
            if value <= 0 or width <= 0 or height <= 0:
                self._sync_transform_panel()
                return
            keep = self.keep_proportions_check.isChecked()
            if key == "w":
                width, height = value, (height * value / width if keep else height)
            else:
                width, height = (width * value / height if keep else width), value
            self.view.set_selection_rect(QRectF(current.x(), current.y(), width, height))
        self._sync_transform_panel()

    # -- menu + toolbar: combining shapes ---------------------------------

    def _selected_text_items(self) -> list:
        return [item for item in self.view.selected_shapes_bottom_to_top() if isinstance(item, TextShapeItem)]

    def _update_text_actions(self) -> None:
        if not isValid(self.scene):  # the scene is being torn down
            return
        texts = self._selected_text_items()
        self.edit_text_action.setEnabled(len(texts) == 1)
        self.convert_text_action.setEnabled(bool(texts))

    def _on_edit_text(self) -> None:
        texts = self._selected_text_items()
        if len(texts) == 1:
            self.view.edit_text_item(texts[0])

    def _build_view_menu(self) -> None:
        menu = self.menuBar().addMenu(self.tr("View"))
        settings = self.view.snapper.settings

        self.show_rulers_action = QAction(self.tr("Rulers"), self, checkable=True, checked=True)
        self.show_rulers_action.toggled.connect(self.ruler_frame.set_rulers_visible)
        menu.addAction(self.show_rulers_action)

        menu.addSeparator()
        self.snap_objects_action = QAction(self.tr("Snap to Objects && Media"), self, checkable=True, checked=settings.objects)
        self.snap_objects_action.setStatusTip(self.tr("Line up with the edges and centres of other shapes and of the mat/roll (hold Alt to not snap)"))
        self.snap_objects_action.toggled.connect(lambda on: setattr(settings, "objects", on))
        menu.addAction(self.snap_objects_action)

        self.snap_grid_action = QAction(self.tr("Snap to Grid"), self, checkable=True, checked=settings.grid)
        self.snap_grid_action.setStatusTip(self.tr("Snap to a grid of the chosen spacing (hold Alt to not snap)"))
        self.snap_grid_action.toggled.connect(lambda on: setattr(settings, "grid", on))
        menu.addAction(self.snap_grid_action)

        spacing_menu = menu.addMenu(self.tr("Grid Spacing"))
        spacing_group = QActionGroup(self)
        self.grid_spacing_actions = {}
        for spacing in GRID_SPACINGS_MM:
            action = QAction(f"{spacing:g} mm", self, checkable=True, checked=spacing == settings.grid_mm)
            action.triggered.connect(lambda _=False, value=spacing: setattr(settings, "grid_mm", value))
            spacing_group.addAction(action)
            spacing_menu.addAction(action)
            self.grid_spacing_actions[spacing] = action

        menu.addSeparator()
        language_menu = menu.addMenu(self.tr("Language"))
        language_group = QActionGroup(self)
        current = language_setting()
        self.language_actions = {}
        for code, label in ((SYSTEM, self.tr("System default")), *LANGUAGES.items()):
            action = QAction(label, self, checkable=True, checked=code == current)
            action.triggered.connect(lambda _=False, code=code: self._choose_language(code))
            language_group.addAction(action)
            language_menu.addAction(action)
            self.language_actions[code] = action

    def _build_cut_menu(self) -> None:
        menu = self.menuBar().addMenu(self.tr("Cut"))
        self.cut_preview_action = QAction(self.tr("Cut Preview..."), self)
        self.cut_preview_action.setShortcut(QKeySequence("Ctrl+Shift+P"))
        self.cut_preview_action.setStatusTip(
            self.tr("Play back the cut: order, direction and travel of the blade, with an estimated time")
        )
        self.cut_preview_action.triggered.connect(self.show_cut_preview)
        menu.addAction(self.cut_preview_action)

    def show_cut_preview(self) -> None:
        index = self.materials_list.currentRow()
        dialog = CutPreviewDialog(self.scene, self.presets, index, self)
        dialog.exec()

    def _choose_language(self, code: str) -> None:
        if code == language_setting():
            return
        set_language_setting(code)
        QMessageBox.information(
            self,
            self.tr("Language"),
            self.tr("The new language is used the next time Silhouette Studio Libre starts."),
        )

    def _build_shapes_menu(self) -> None:
        menu = self.menuBar().addMenu(self.tr("Shapes"))
        bar = QToolBar(self.tr("Shapes"), self)
        self.addToolBar(bar)

        self.boolean_actions: dict[BooleanOp, QAction] = {}
        tooltips = {
            BooleanOp.WELD: self.tr("Merge the selected shapes into one"),
            BooleanOp.SUBTRACT: self.tr("Cut every shape above the bottom-most one out of it"),
            BooleanOp.INTERSECT: self.tr("Keep only the area where all selected shapes overlap"),
            BooleanOp.EXCLUDE: self.tr("Keep everything except where the shapes overlap"),
        }
        for op in BooleanOp:
            action = QAction(boolean_op_label(op), self)
            action.setToolTip(tooltips[op])
            action.setStatusTip(tooltips[op])
            action.triggered.connect(lambda _checked=False, op=op: self._on_boolean(op))
            menu.addAction(action)
            bar.addAction(action)
            self.boolean_actions[op] = action

        menu.addSeparator()
        bar.addSeparator()
        self.fragment_action = QAction(self.tr("Fragment"), self)
        fragment_tip = self.tr("Split the selected shapes into separate pieces along every overlap")
        self.fragment_action.setToolTip(fragment_tip)
        self.fragment_action.setStatusTip(fragment_tip)
        self.fragment_action.triggered.connect(self._on_fragment)
        menu.addAction(self.fragment_action)
        bar.addAction(self.fragment_action)

        menu.addSeparator()
        bar.addSeparator()
        self.offset_action = QAction(self.tr("Offset..."), self)
        offset_tip = self.tr("Add an outline around (or inside) the selection, e.g. a sticker border")
        self.offset_action.setToolTip(offset_tip)
        self.offset_action.setStatusTip(offset_tip)
        self.offset_action.triggered.connect(self._on_offset)
        menu.addAction(self.offset_action)
        bar.addAction(self.offset_action)

        self.smooth_action = QAction(self.tr("Smooth..."), self)
        smooth_tip = self.tr("Replace jagged outlines (freehand, traced images, DXF polylines) with smooth curves")
        self.smooth_action.setToolTip(smooth_tip)
        self.smooth_action.setStatusTip(smooth_tip)
        self.smooth_action.triggered.connect(self._on_smooth)
        menu.addAction(self.smooth_action)

        self.scene.selectionChanged.connect(self._update_boolean_actions)
        self._update_boolean_actions()

    def _update_boolean_actions(self) -> None:
        if not isValid(self.scene):  # the scene is being torn down
            return
        count = len(self.view.selected_shapes_bottom_to_top())
        for action in [*self.boolean_actions.values(), self.fragment_action]:
            action.setEnabled(count >= 2)
        self.offset_action.setEnabled(count >= 1)
        self.smooth_action.setEnabled(count >= 1)

    def _on_offset(self) -> None:
        result = OffsetDialog.get_offset(self)
        if result is None:
            return
        distance, round_corners = result
        if self.view.add_offset(distance, round_corners) is None:
            self.statusBar().showMessage(self.tr("Offset: nothing left -- the inward distance is larger than the shape."), 5000)

    def _on_smooth(self) -> None:
        tolerance = SmoothDialog.get_tolerance(self)
        if tolerance is None:
            return
        if self.view.smooth_selection(tolerance) == 0:
            self.statusBar().showMessage(self.tr("Smooth: only paths can be smoothed -- rectangles and ellipses already are."), 5000)

    def _on_boolean(self, op: BooleanOp) -> None:
        self._report_outcome(boolean_op_label(op), self.view.apply_boolean(op))

    def _on_fragment(self) -> None:
        self._report_outcome(self.tr("Fragment"), self.view.apply_fragment())

    def _report_outcome(self, label: str, outcome) -> None:
        if not outcome.applied:
            self.statusBar().showMessage(
                self.tr("{operation}: the result would be empty -- do the shapes overlap?").format(operation=label), 5000
            )
        elif outcome.closed_open_paths:
            self.statusBar().showMessage(
                self.tr("{operation}: open paths were treated as closed. Ctrl+Z to undo.").format(operation=label), 5000
            )

    def _on_new(self) -> None:
        if not self._confirm_discard_changes():
            return
        self.scene.clear_shapes()
        self.current_file_path = None
        self.view.history.reset()
        self._mark_saved()

    def _on_import(self) -> None:
        images = "*.png *.jpg *.jpeg *.bmp *.gif *.webp"
        path, _ = QFileDialog.getOpenFileName(
            self,
            self.tr("Import"),
            "",
            self.tr("Images and DXF drawings ({images} *.dxf);;Images ({images});;DXF drawings (*.dxf)").format(
                images=images
            ),
        )
        if not path:
            return
        if path.lower().endswith(".dxf"):
            self.import_dxf_file(path)
        else:
            self._import_image_file(path)

    def import_dxf_file(self, path: str) -> bool:
        """Import a DXF 1:1 in its own units, centered on the mat and grouped."""
        try:
            drawing = read_dxf(path)
        except DxfReadError as error:
            QMessageBox.warning(
                self,
                self.tr("Import DXF"),
                self.tr("Could not read {file}:\n{error}").format(file=os.path.basename(path), error=error),
            )
            return False
        if not drawing.paths:
            self.statusBar().showMessage(self.tr("Import DXF: no cuttable geometry found in the file."), 8000)
            return False

        items, _, fits_on_mat = self.view.add_imported_paths(drawing.paths, "Import DXF", scale_to_fit=False)
        size = group_scene_rect(items)
        parts = [
            (
                self.tr("Imported 1 shape: {width} × {height} mm (units: {units})")
                if len(items) == 1
                else self.tr("Imported {count} shapes: {width} × {height} mm (units: {units})")
            ).format(
                count=len(items), width=f"{size.width():.1f}", height=f"{size.height():.1f}", units=drawing.unit_name
            )
        ]
        if drawing.skipped:
            skipped = ", ".join(f"{count}× {kind}" for kind, count in sorted(drawing.skipped.items()))
            parts.append(self.tr("skipped {entities}").format(entities=skipped))
        if not fits_on_mat:
            parts.append(self.tr("WARNING: larger than the mat/roll"))
        self.statusBar().showMessage(" -- ".join(parts), 15000)
        return True

    def _import_image_file(self, path: str) -> None:
        image = QImage(path)
        if image.isNull():
            QMessageBox.warning(
                self,
                self.tr("Import image"),
                self.tr("Could not read {file} as an image.").format(file=os.path.basename(path)),
            )
            return
        options = ImportImageDialog.get_options(image, self)
        if options is not None:
            self.import_traced_image(image, options)

    def import_traced_image(self, image: QImage, options: TraceOptions) -> bool:
        """Trace image and add the contour as one cut shape, sized from the
        image's resolution and centered on the mat."""
        contour = trace_image(image, options)
        if contour.isEmpty():
            self.statusBar().showMessage(self.tr("Import image: nothing to trace with these settings."), 5000)
            return False
        width_mm, _ = image_size_mm(image)
        mm_per_px = width_mm / image.width()
        items, scaled_down, _ = self.view.add_imported_paths(
            [QTransform.fromScale(mm_per_px, mm_per_px).map(contour)], "Import image", scale_to_fit=True
        )
        size = group_scene_rect(items)
        message = (
            self.tr("Imported contour: {width} × {height} mm (scaled down to fit the mat)")
            if scaled_down
            else self.tr("Imported contour: {width} × {height} mm")
        )
        self.statusBar().showMessage(message.format(width=f"{size.width():.1f}", height=f"{size.height():.1f}"), 8000)
        return True

    def _on_open(self) -> None:
        if not self._confirm_discard_changes():
            return
        path, _ = QFileDialog.getOpenFileName(self, self.tr("Open project"), "", self.tr("SVG files (*.svg)"))
        if path:
            self.open_project_file(path)

    def open_project_file(self, path: str) -> bool:
        try:
            open_project(path, self.scene)
        # A file from outside the app: report what's wrong rather than crash.
        # (xml ParseError is a SyntaxError subclass.)
        except (OSError, ValueError, SyntaxError) as error:
            QMessageBox.warning(
                self,
                self.tr("Open project"),
                self.tr("Could not open {file}:\n{error}").format(file=os.path.basename(path), error=error),
            )
            return False
        self.current_file_path = path
        self._sync_media_controls_from_scene()
        self.view.history.reset()
        self._mark_saved()
        self.recent_files.add(path)
        return True

    def open_from_command_line(self, path: str) -> None:
        """What "Open with..." in a file manager ends up calling: projects
        (.svg) are opened, DXF drawings and images are imported."""
        lower = path.lower()
        if lower.endswith(".svg"):
            self.open_project_file(path)
        elif lower.endswith(".dxf"):
            self.import_dxf_file(path)
        else:
            self._import_image_file(path)

    def _save(self) -> bool:
        if not self.current_file_path:
            return self._save_as()
        return self._write_project(self.current_file_path)

    def _save_as(self) -> bool:
        path, _ = QFileDialog.getSaveFileName(
            self,
            self.tr("Save project"),
            self.current_file_path or f"untitled{PROJECT_EXTENSION}",
            self.tr("SVG files (*.svg)"),
        )
        return bool(path) and self._write_project(path)

    def _write_project(self, path: str) -> bool:
        try:
            save_project(path, self.scene)
        except OSError as error:
            QMessageBox.critical(
                self, self.tr("Save failed"), self.tr("Could not save {file}:\n{error}").format(file=path, error=error)
            )
            return False
        self.current_file_path = path
        self._mark_saved()
        self.recent_files.add(path)
        return True
