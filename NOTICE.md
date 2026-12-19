# Attribution

The cutter protocol (`crates/ssl-core/src/device/`) follows
[`inkscape-silhouette`](https://github.com/fablabnbg/inkscape-silhouette),
specifically `silhouette/Graphtec.py` and `silhouette/Transport.py`, Copyright (C) the
`inkscape-silhouette` contributors, licensed under the GNU General Public License
v2.0 (GPL-2.0). That project in turn credits
[`robocut`](https://github.com/nosliwneb/robocut) and
[`gerber2graphtec`](https://github.com/pmonta/gerber2graphtec) as prior art for the
Graphtec/Silhouette USB protocol.

Because this project incorporates GPL-2.0 licensed code, the project as a whole is
licensed under GPL-2.0 — see `LICENSE`.

Image tracing (`crates/ssl-core/src/tracing.rs`) links the system's
[potrace](https://potrace.sourceforge.net/) library by Peter Selinger (GPL-2.0+).

The `.studio3` reader (`crates/ssl-core/src/studio3.rs`) follows the
reverse-engineered format description of
[`studio3svg`](https://github.com/zaydmulani09/studio3svg) (MIT).
