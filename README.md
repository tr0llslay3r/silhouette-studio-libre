# Silhouette Studio Libre

A native Linux, fully local vector cutting-design app for the Silhouette Cameo 4.

Not affiliated with, endorsed by, or derived from Silhouette America or Graphtec. This
is an independent, clean-room application inspired by the general design/cut workflow
that Silhouette Studio and similar cutting-machine software use (vector canvas, a
per-line "cut / score / draw" action, material/tool presets, send-to-cutter) — it does
not reuse Silhouette Studio's code, UI assets, or its proprietary `.studio3` file
format. Project files are plain SVG with a small set of custom attributes.

## Why

Silhouette Studio only runs on Windows/Mac and increasingly depends on an online
"Design Store." This project exists to drive a Cameo 4 from Linux without any cloud
dependency: no account, no online library, no telemetry.

## Status

The design side is in place:

- Drawing: rectangle (optionally rounded), ellipse, line, polygon, star, freehand
  (smoothed into clean curves), Bézier pen, text (stays editable until converted to
  outlines), node editing of any shape
- Editing: move/resize (Shift keeps proportions), multi-selection, groups, flip,
  rotate, exact mm position/size, arrow-key nudging, align/distribute, stacking order,
  copy/paste/duplicate, undo/redo
- Rulers, and snapping to other shapes, the mat/roll and a grid (Alt: don't snap)
- Shape operations: weld, subtract, intersect, exclude, fragment, offset, smooth
- Cut line types (cut/score/draw/no-cut), fill and line colors, mat or roll media with
  its own material color
- Cut preview: plays back the job (draw, then score, then cut; inner shapes before the
  ones around them; short travel) with an estimated time
- Import: images with automatic contour tracing (PNG transparency is detected), DXF
  at exact 1:1 size
- Projects are plain SVG files; recent files, autosave and crash recovery
- English and German interface (View > Language; follows the desktop by default)

Not yet: actually sending a job to the Cameo (waiting for hardware access to test).

## Install (Arch / CachyOS)

```sh
paru -S python-svgelements                                    # dependency from the AUR
(cd packaging/arch/python-ezdxf-core && makepkg -si)          # see below
(cd packaging/arch/python-potracer && makepkg -si)            # not packaged anywhere else
(cd packaging/arch/silhouette-studio-libre && makepkg -si)    # builds the committed state of this checkout
```

`python-ezdxf-core` replaces the AUR's `python-ezdxf`, whose build currently fails
(its own query-language tests break with pyparsing 3.3) and which pulls in PyQt5,
PyMuPDF and matplotlib as hard dependencies although ezdxf only needs them for an
optional drawing add-on.

This installs the `silhouette-studio-libre` command, a start-menu entry with icon
("Open with" works for `.svg` projects, `.dxf` drawings and images), and a udev rule
so the cutter can be used without root. Replug the cutter once after installing.

## Development

```sh
python3 -m venv --system-site-packages .venv   # reuses the system PySide6 (pacman) install
.venv/bin/pip install -r requirements-dev.txt
.venv/bin/python -m silhouette_studio_libre     # run the app
.venv/bin/python -m pytest tests/ -v            # run tests (headless via QT_QPA_PLATFORM=offscreen)
```

Interface texts are English in the code (`self.tr(...)`). After adding or changing
any, run `tools/update-translations.sh` (needs `qt6-tools`): it adds them to
`translations/*.ts`, where they get translated (by hand or with Qt Linguist), and
compiles the `.qm` files the app loads. The tests check that nothing is left
untranslated.

## Device support

USB communication with the Cameo 4 is adapted from the open-source
[`inkscape-silhouette`](https://github.com/fablabnbg/inkscape-silhouette) project
(GPL-2.0), which already supports the Cameo 4 / Cameo 4 Plus / Cameo 4 Pro over
`pyusb`. See `NOTICE.md` for attribution details. Because of this, this project is
licensed GPL-2.0 as well (see `LICENSE`).

## License

GPL-2.0. See `LICENSE` and `NOTICE.md`.
