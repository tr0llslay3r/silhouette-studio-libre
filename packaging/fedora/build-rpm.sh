#!/bin/sh
# Builds an .rpm of the committed state of this checkout inside a Fedora
# container (docker).
#
#   packaging/fedora/build-rpm.sh [OUTPUT_DIR] [FEDORA_RELEASE]
#
# Defaults: OUTPUT_DIR=packaging/fedora/out, FEDORA_RELEASE=latest.
# The version comes from packaging/version.sh. The cargo download cache is
# kept in OUTPUT_DIR/.cache between runs.
set -eu

repo=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
out=$(realpath -m "${1:-$repo/packaging/fedora/out}")
release=${2:-latest}
mkdir -p "$out/.cache"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
git -C "$repo" archive --format=tar.gz -o "$work/silhouette-studio-libre.tar.gz" HEAD
git -C "$repo" show HEAD:packaging/fedora/silhouette-studio-libre.spec > "$work/silhouette-studio-libre.spec"

version=$("$repo/packaging/version.sh" rpm)

docker run --rm \
  -v "$work:/work:ro" -v "$out:/out" -v "$out/.cache:/cache" \
  -e VERSION="$version" -e HOST_UID="$(id -u)" -e HOST_GID="$(id -g)" \
  "fedora:$release" sh -euc '
    dnf install -y -q rpm-build >/dev/null
    dnf builddep -y -q --define "ssl_version $VERSION" /work/silhouette-studio-libre.spec >/dev/null
    top=/tmp/rpmbuild
    mkdir -p "$top/SOURCES"
    cp /work/silhouette-studio-libre.tar.gz "$top/SOURCES/"
    CARGO_HOME=/cache/cargo rpmbuild -bb \
      --define "_topdir $top" --define "ssl_version $VERSION" \
      /work/silhouette-studio-libre.spec
    cp "$top"/RPMS/*/*.rpm /out/
    (cd "$top"/RPMS/* && ls *.rpm) > /out/.built
    chown -R "$HOST_UID:$HOST_GID" /out /cache
  '
# The container lists what it built (a pipe here would hide its exit code).
sed "s|^|$out/|" "$out/.built"
