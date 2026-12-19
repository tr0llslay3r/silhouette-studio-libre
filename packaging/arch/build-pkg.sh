#!/bin/sh
# Builds the Arch package of the committed state of this checkout inside
# an Arch Linux container (docker), for machines that aren't Arch, such as
# CI. On Arch itself, `makepkg -si` in silhouette-studio-libre/ does the
# same.
#
#   packaging/arch/build-pkg.sh [OUTPUT_DIR]
#
# Default: OUTPUT_DIR=packaging/arch/out. The cargo download cache is kept
# in OUTPUT_DIR/.cache between runs.
set -eu

repo=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
out=$(realpath -m "${1:-$repo/packaging/arch/out}")
mkdir -p "$out/.cache"

docker run --rm \
  -v "$repo:/repo:ro" -v "$out:/out" -v "$out/.cache:/cache" \
  -e HOST_UID="$(id -u)" -e HOST_GID="$(id -g)" \
  archlinux:base-devel sh -euc '
    pacman -Syu --noconfirm --needed -q git rust potrace ttf-dejavu \
      libglvnd libxkbcommon wayland libx11 libxcursor libxi libxrandr >/dev/null
    useradd -m builder
    mkdir -p /cache/cargo && chown -R builder /cache/cargo
    # A clone on a branch, so makepkg (which clones it again) gets the
    # same commit even when the checkout is a detached tag.
    git config --system --add safe.directory "*"
    su builder -c "set -e
      git clone -q --no-local /repo /home/builder/repo
      git -C /home/builder/repo checkout -q -B build
      cd /home/builder/repo/packaging/arch/silhouette-studio-libre
      CARGO_HOME=/cache/cargo PKGDEST=/home/builder/pkgs makepkg --noconfirm
    "
    cp /home/builder/pkgs/*.pkg.tar.zst /out/
    (cd /home/builder/pkgs && ls *.pkg.tar.zst) > /out/.built
    chown -R "$HOST_UID:$HOST_GID" /out /cache
  '
# The container lists what it built (a pipe here would hide its exit code).
sed "s|^|$out/|" "$out/.built"
