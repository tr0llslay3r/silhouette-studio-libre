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

Vector canvas is working: draw/select/resize rectangles, ellipses and paths, tag each
one with a line type (Cut/Score/Draw/No-cut), and save/load projects as SVG. Device
support (actually driving a Cameo 4) is deferred until the hardware is available --
see the plan for the current build order.

## Development

```sh
python3 -m venv --system-site-packages .venv   # reuses the system PySide6 (pacman) install
.venv/bin/pip install -r requirements-dev.txt
.venv/bin/python -m silhouette_studio_libre     # run the app
.venv/bin/python -m pytest tests/ -v            # run tests (headless via QT_QPA_PLATFORM=offscreen)
```

## Device support

USB communication with the Cameo 4 is adapted from the open-source
[`inkscape-silhouette`](https://github.com/fablabnbg/inkscape-silhouette) project
(GPL-2.0), which already supports the Cameo 4 / Cameo 4 Plus / Cameo 4 Pro over
`pyusb`. See `NOTICE.md` for attribution details. Because of this, this project is
licensed GPL-2.0 as well (see `LICENSE`).

## License

GPL-2.0. See `LICENSE` and `NOTICE.md`.
