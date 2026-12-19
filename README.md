# Silhouette Studio Libre

A native Linux, fully local design-and-cut app for the Silhouette Cameo 4.

![Silhouette Studio Libre with a project on a 12×12 in mat](docs/screenshot.png)

Not affiliated with, endorsed by, or derived from Silhouette America or Graphtec. This
is an independent application inspired by the general design/cut workflow that
Silhouette Studio and similar cutting-machine software use (vector canvas, a per-line
"cut / score / draw" action, material presets, send-to-cutter). It does not reuse
Silhouette Studio's code or UI assets. Projects are plain SVG files with a few custom
attributes; Silhouette Studio's own `.studio3` files can be opened (read-only).

## Why

Silhouette Studio only runs on Windows/Mac and increasingly depends on an online
"Design Store." This project exists to drive a Cameo 4 from Linux without any cloud
dependency: no account, no online library, no telemetry.

## Features

- **Drawing:** rectangle (optionally rounded), ellipse, line, polygon, star, freehand
  (smoothed into clean curves), Bézier pen, text (stays editable until converted to
  outlines), node editing of any shape
- **Editing:** move/resize (Shift keeps proportions), multi-selection, groups, flip,
  rotate, exact mm position/size, arrow-key nudging, align/distribute, stacking order,
  copy/paste/duplicate, undo/redo
- Rulers, and snapping to other shapes, the mat/roll and a grid (Alt: don't snap)
- **Shape operations:** weld, subtract, intersect, exclude, fragment, offset, smooth
- Cut line types (cut / score / draw / no cut), fill and line colors, mat or roll media
  with its own material color
- **Materials:** presets with blade depth, force and speed (Poli-Flex Turbo and Oracal
  751C included), editable
- **Cut preview:** plays back the job (draw, then score, then cut; inner shapes before
  the ones around them; short travel) with an estimated time
- **Send to cutter:** shows the cutter's state and loaded tools, sets holder, force,
  speed, AutoBlade depth and passes per line type, progress and Stop; on roll media it
  feeds past the cut so it can be cut off
- **Import:** images with automatic contour tracing (PNG transparency is detected), DXF
  at exact 1:1 size, Silhouette Studio `.studio3` files (outlines only)
- Projects are plain SVG files; recent files, autosave and crash recovery
- English and German interface (View > Language; follows the desktop by default)

Tested with the Cameo 4. The protocol is the one other Graphtec-based Silhouette
cutters speak, so others may work, but haven't been tried.

## Install

Download the package for your distribution from the
[latest release](https://github.com/tr0llslay3r/silhouette-studio-libre/releases/latest):

| Distribution | File | Install |
|---|---|---|
| Debian 12+, Ubuntu 24.04+ | `.deb` | `sudo apt install ./silhouette-studio-libre_*.deb` |
| Arch Linux, CachyOS, Manjaro | `.pkg.tar.zst` | `sudo pacman -U silhouette-studio-libre-*.pkg.tar.zst` |
| Fedora | `.rpm` | `sudo dnf install ./silhouette-studio-libre-*.rpm` |
| Others (glibc 2.36+, needs potrace) | `.tar.gz` | unpack; copy `bin/` and `share/` into `/usr/local/`, `lib/udev/rules.d/*` into `/etc/udev/rules.d/` |

### Building the packages yourself

Each format builds in a container of its distribution (needs docker), from the
committed state of the checkout; the packages land in `packaging/*/out/`:

```sh
packaging/debian/build-deb.sh     # .deb and .tar.gz
packaging/arch/build-pkg.sh       # .pkg.tar.zst
packaging/fedora/build-rpm.sh     # .rpm
```

On Arch itself, without docker:

```sh
(cd packaging/arch/silhouette-studio-libre && makepkg -si)   # builds the committed state of this checkout
```

The packages install the `silhouette-studio-libre` command, a start-menu entry with icon
("Open with" works for `.svg` projects, `.dxf` drawings and images) and a udev rule so
the cutter can be used without root. Replug the cutter once after installing.

## Development

The app is written in Rust (egui). You need a stable Rust toolchain (1.92 or newer)
and the potrace library (`potrace` on Arch, `libpotrace-dev` on Debian).

```sh
cargo run -p ssl-app --release [FILE]   # run the app, optionally opening a file
cargo test --workspace                  # run the tests
```

- `crates/ssl-core`: document model, geometry, SVG/DXF/.studio3 import and export,
  cut planning, tracing, materials and the cutter protocol, all without UI
- `crates/ssl-app`: the window: canvas, tools, panels, dialogs, cut preview

Useful for hardware work:

- `cargo run -p ssl-core --example cutter_info` lists attached cutters with firmware,
  status and tools. It only queries: nothing moves.
- `SSL_DEVICE_LOG=<file>` logs everything sent to and read from the cutter.

Interface texts are English in the code; German translations live in
`crates/ssl-core/i18n/de.toml`. A test makes sure every text has one.

### Releases

Every push builds and tests all packages on GitHub Actions (downloadable from the
run). To publish a release, set the version in `Cargo.toml`, commit, and push a
matching tag:

```sh
git tag v1.1.0 && git push origin main v1.1.0
```

The tag must match `Cargo.toml`, or the build fails. Builds between releases are
versioned after the last one, e.g. `1.0.0+r52.abc1234` (see `packaging/version.sh`).

## Device support

The USB command set for the Cameo 4 follows the open-source
[`inkscape-silhouette`](https://github.com/fablabnbg/inkscape-silhouette) project
(GPL-2.0). See `NOTICE.md` for attribution details. Because of this, this project is
licensed GPL-2.0 as well (see `LICENSE`).

## License

GPL-2.0. See `LICENSE` and `NOTICE.md`.
