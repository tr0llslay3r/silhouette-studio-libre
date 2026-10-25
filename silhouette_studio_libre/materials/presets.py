"""Local material/tool presets: blade depth/force/speed, stored as a plain
JSON file on disk. No network calls anywhere in this module -- the whole
point of this project is that nothing here ever phones home.
"""

import json
from dataclasses import asdict, dataclass
from pathlib import Path

DEFAULT_PRESETS_PATH = Path.home() / ".config" / "silhouette-studio-libre" / "materials.json"


@dataclass
class MaterialPreset:
    name: str
    blade_depth: int = 3
    force: int = 10
    speed: int = 5
    passes: int = 1


def _builtin_defaults() -> list[MaterialPreset]:
    return [
        MaterialPreset(name="Cardstock (light)", blade_depth=2, force=8, speed=8, passes=1),
        MaterialPreset(name="Cardstock (heavy)", blade_depth=4, force=15, speed=5, passes=1),
        MaterialPreset(name="Vinyl", blade_depth=1, force=6, speed=10, passes=1),
        MaterialPreset(name="Felt", blade_depth=6, force=25, speed=3, passes=2),
    ]


def load_presets(path: Path = DEFAULT_PRESETS_PATH) -> list[MaterialPreset]:
    if not path.exists():
        presets = _builtin_defaults()
        save_presets(presets, path)
        return presets
    data = json.loads(path.read_text(encoding="utf-8"))
    return [MaterialPreset(**entry) for entry in data]


def save_presets(presets: list[MaterialPreset], path: Path = DEFAULT_PRESETS_PATH) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps([asdict(p) for p in presets], indent=2), encoding="utf-8")
