#!/bin/sh
# Builds a .deb of the committed state of this checkout, inside a Debian
# container (docker), so the binary only needs the C library of that
# release: built on bookworm (Debian 12), it also runs on trixie (13) and
# later. Next to it, a .tar.gz of the same files, for other distributions.
#
#   packaging/debian/build-deb.sh [OUTPUT_DIR] [DEBIAN_RELEASE]
#
# Defaults: OUTPUT_DIR=packaging/debian/out, DEBIAN_RELEASE=bookworm.
# The version comes from packaging/version.sh.
# The cargo download cache is kept in OUTPUT_DIR/.cache between runs.
set -eu

repo=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
out=$(realpath -m "${1:-$repo/packaging/debian/out}")
release=${2:-bookworm}
mkdir -p "$out/.cache"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
git -C "$repo" archive --format=tar HEAD | tar -x -C "$work"

version=$("$repo/packaging/version.sh" deb)

docker run --rm \
  -v "$work:/src" -v "$out:/out" -v "$out/.cache:/cache" \
  -e VERSION="$version" \
  -e HOST_UID="$(id -u)" -e HOST_GID="$(id -g)" \
  "debian:$release" sh -euc '
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -qq
    apt-get install -y -qq --no-install-recommends \
      build-essential ca-certificates curl fonts-dejavu-core libpotrace-dev pkg-config >/dev/null
    export CARGO_HOME=/cache/cargo RUSTUP_HOME=/cache/rustup
    if [ ! -x "$CARGO_HOME/bin/cargo" ]; then
      curl -sSf https://sh.rustup.rs | sh -s -- -y -q --profile minimal --default-toolchain stable
    fi
    export PATH="$CARGO_HOME/bin:$PATH"
    rustup update -q stable >/dev/null 2>&1 || true
    cd /src
    export CARGO_TARGET_DIR=/cache/target
    cargo build --locked --release -p ssl-app \
      --config "build.rustflags=[\"--remap-path-prefix=/src=/build\"]"
    HOME=/tmp/test-home cargo test --locked --workspace -q

    arch=$(dpkg --print-architecture)
    pkg=/tmp/pkg
    install -Dm755 "$CARGO_TARGET_DIR/release/silhouette-studio-libre" "$pkg/usr/bin/silhouette-studio-libre"
    strip "$pkg/usr/bin/silhouette-studio-libre"
    install -Dm644 packaging/linux/silhouette-studio-libre.desktop "$pkg/usr/share/applications/silhouette-studio-libre.desktop"
    install -Dm644 packaging/linux/silhouette-studio-libre.svg "$pkg/usr/share/icons/hicolor/scalable/apps/silhouette-studio-libre.svg"
    install -Dm644 packaging/linux/70-silhouette-cutters.rules "$pkg/usr/lib/udev/rules.d/70-silhouette-cutters.rules"
    install -Dm644 NOTICE.md "$pkg/usr/share/doc/silhouette-studio-libre/NOTICE.md"
    install -Dm644 LICENSE "$pkg/usr/share/doc/silhouette-studio-libre/copyright"

    # Linked libraries, from the binary; the windowing and OpenGL ones are
    # loaded at run time, so they are listed by hand.
    mkdir -p "$pkg/DEBIAN" /tmp/shlibs/debian
    echo "Source: silhouette-studio-libre" > /tmp/shlibs/debian/control
    linked=$(cd /tmp/shlibs && dpkg-shlibdeps -O "$pkg/usr/bin/silhouette-studio-libre" | sed "s/^shlibs:Depends=//")
    size=$(du -sk "$pkg" | cut -f1)
    cat > "$pkg/DEBIAN/control" <<EOF
Package: silhouette-studio-libre
Version: $VERSION
Architecture: $arch
Maintainer: Silhouette Studio Libre <noreply@localhost>
Installed-Size: $size
Depends: $linked, libegl1, libgl1, libxkbcommon0, libwayland-client0, libwayland-egl1, libwayland-cursor0, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxrandr2, udev
Recommends: xdg-desktop-portal, fonts-dejavu-core
Section: graphics
Priority: optional
Homepage: https://github.com/tr0llslay3r/silhouette-studio-libre
Description: Local-only cutting-design app for Silhouette cutters
 Design and cut for the Silhouette Cameo without an account or the cloud:
 shapes, text, DXF and image import with tracing, Silhouette Studio
 .studio3 files, cut preview, and sending jobs to the cutter over USB.
EOF
    cat > "$pkg/DEBIAN/postinst" <<"EOF"
#!/bin/sh
set -e
if [ "$1" = configure ] && command -v udevadm >/dev/null; then
  udevadm control --reload-rules || true
  udevadm trigger --subsystem-match=usb --attr-match=idVendor=0b4d || true
  udevadm trigger --subsystem-match=usbmisc || true
fi
EOF
    chmod 755 "$pkg/DEBIAN/postinst"
    name="silhouette-studio-libre_${VERSION}_${arch}.deb"
    dpkg-deb --root-owner-group --build "$pkg" "/out/$name" >/dev/null

    # The same files as a tarball, laid out like /usr.
    tarname="silhouette-studio-libre-${VERSION}-linux-$(uname -m)"
    mkdir -p "/tmp/tar/$tarname"
    cp -a "$pkg/usr/." "/tmp/tar/$tarname/"
    tar -C /tmp/tar --owner=0 --group=0 -czf "/out/$tarname.tar.gz" "$tarname"

    printf "%s\n" "$name" "$tarname.tar.gz" > /out/.built
    chown -R "$HOST_UID:$HOST_GID" /out
  '
# The container lists what it built (a pipe here would hide its exit code).
sed "s|^|$out/|" "$out/.built"
