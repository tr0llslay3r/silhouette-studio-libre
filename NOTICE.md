# Attribution

This project's device-control layer (`silhouette_studio_libre/device/`) is adapted
from [`inkscape-silhouette`](https://github.com/fablabnbg/inkscape-silhouette),
specifically `silhouette/Graphtec.py` and `silhouette/Transport.py`, Copyright (C) the
`inkscape-silhouette` contributors, licensed under the GNU General Public License
v2.0 (GPL-2.0). That project in turn credits
[`robocut`](https://github.com/nosliwneb/robocut) and
[`gerber2graphtec`](https://github.com/pmonta/gerber2graphtec) as prior art for the
Graphtec/Silhouette USB protocol.

Because this project incorporates GPL-2.0 licensed code, the project as a whole is
licensed under GPL-2.0 — see `LICENSE`.

Image tracing (`silhouette_studio_libre/canvas/tracing.py`) uses
[`potracer`](https://github.com/tatarize/potrace) (GPLv2+), a pure-Python port of
Peter Selinger's [potrace](https://potrace.sourceforge.net/) bitmap tracing
algorithm, as a library dependency.

In the Rust app, the cutter protocol (`crates/ssl-core/src/device/`) follows the same
`inkscape-silhouette` code; image tracing links the system's potrace library
(GPL-2.0+); and the `.studio3` reader (`crates/ssl-core/src/studio3.rs`) follows the
reverse-engineered format description of
[`studio3svg`](https://github.com/zaydmulani09/studio3svg) (MIT).
