"""Project save/load. A project *is* an SVG file (see canvas/svg_io.py) --
there's no separate project format, database, or account to sign into."""

from silhouette_studio_libre.canvas.scene import CanvasScene
from silhouette_studio_libre.canvas.svg_io import load_svg, save_svg

PROJECT_EXTENSION = ".svg"


def open_project(file_path: str, scene: CanvasScene) -> None:
    scene.clear_shapes()
    load_svg(file_path, scene)


def save_project(file_path: str, scene: CanvasScene) -> None:
    save_svg(file_path, scene)
