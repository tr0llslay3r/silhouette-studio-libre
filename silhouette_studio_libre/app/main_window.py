from PySide6.QtCore import QRectF, Qt, QTimer
from PySide6.QtGui import QAction, QActionGroup
from PySide6.QtWidgets import (
    QComboBox,
    QDockWidget,
    QFileDialog,
    QLabel,
    QListWidget,
    QMainWindow,
    QToolBar,
    QVBoxLayout,
    QWidget,
)

from silhouette_studio_libre.canvas.line_type import LINE_TYPE_LABELS, LineType
from silhouette_studio_libre.canvas.scene import CanvasScene
from silhouette_studio_libre.canvas.view import CanvasView, Tool
from silhouette_studio_libre.materials.presets import load_presets
from silhouette_studio_libre.project.io import PROJECT_EXTENSION, open_project, save_project


class MainWindow(QMainWindow):
    def __init__(self):
        super().__init__()
        self.setWindowTitle("Silhouette Studio Libre")
        self.resize(1100, 750)

        self.current_file_path: str | None = None

        self.scene = CanvasScene()
        mat_width, mat_height = self.scene.mat.size_mm()
        margin = 150  # room to work/pan just outside the mat
        self.scene.setSceneRect(-margin, -margin, mat_width + 2 * margin, mat_height + 2 * margin)
        self.view = CanvasView(self.scene)
        self.setCentralWidget(self.view)

        self._build_tool_bar()
        self._build_materials_dock()
        self._build_menu()

        # Deferred to after the window is actually shown/sized, since
        # fitInView needs the viewport's final size to compute the zoom.
        QTimer.singleShot(0, self.view.fit_mat)

    # -- toolbar: drawing tools + line-type picker -------------------------

    def _build_tool_bar(self) -> None:
        bar = QToolBar("Tools", self)
        self.addToolBar(bar)

        tool_group = QActionGroup(self)
        tool_group.setExclusive(True)

        def add_tool_action(label: str, tool: Tool):
            action = QAction(label, self)
            action.setCheckable(True)
            action.triggered.connect(lambda: self.view.set_tool(tool))
            tool_group.addAction(action)
            bar.addAction(action)
            return action

        select_action = add_tool_action("Select", Tool.SELECT)
        add_tool_action("Rectangle", Tool.RECT)
        add_tool_action("Ellipse", Tool.ELLIPSE)
        add_tool_action("Path", Tool.PATH)
        select_action.setChecked(True)

        bar.addSeparator()
        bar.addWidget(QLabel("Line type: "))
        self.line_type_combo = QComboBox()
        for line_type in LineType:
            self.line_type_combo.addItem(LINE_TYPE_LABELS[line_type], line_type)
        self.line_type_combo.currentIndexChanged.connect(self._on_line_type_changed)
        bar.addWidget(self.line_type_combo)

    def _on_line_type_changed(self, index: int) -> None:
        line_type = self.line_type_combo.itemData(index)
        self.view.default_line_type = line_type
        self.scene.set_line_type_for_selection(line_type)

    # -- materials dock -----------------------------------------------------

    def _build_materials_dock(self) -> None:
        dock = QDockWidget("Materials", self)
        panel = QWidget()
        layout = QVBoxLayout(panel)
        self.materials_list = QListWidget()
        self.presets = load_presets()
        for preset in self.presets:
            self.materials_list.addItem(
                f"{preset.name}  (depth {preset.blade_depth}, force {preset.force}, speed {preset.speed})"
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
        menu = self.menuBar().addMenu("File")

        new_action = QAction("New", self)
        new_action.triggered.connect(self._on_new)
        menu.addAction(new_action)

        open_action = QAction("Open...", self)
        open_action.triggered.connect(self._on_open)
        menu.addAction(open_action)

        save_action = QAction("Save As...", self)
        save_action.triggered.connect(self._on_save_as)
        menu.addAction(save_action)

        menu.addSeparator()
        quit_action = QAction("Quit", self)
        quit_action.triggered.connect(self.close)
        menu.addAction(quit_action)

    def _on_new(self) -> None:
        self.scene.clear_shapes()
        self.current_file_path = None

    def _on_open(self) -> None:
        path, _ = QFileDialog.getOpenFileName(self, "Open project", "", "SVG files (*.svg)")
        if path:
            open_project(path, self.scene)
            self.current_file_path = path

    def _on_save_as(self) -> None:
        path, _ = QFileDialog.getSaveFileName(
            self, "Save project", self.current_file_path or f"untitled{PROJECT_EXTENSION}", "SVG files (*.svg)"
        )
        if path:
            save_project(path, self.scene)
            self.current_file_path = path
