#!/bin/sh
# Prints the package version of the committed state of this checkout.
#
#   packaging/version.sh [deb|arch|rpm|plain]
#
# On a commit tagged v<version> (<version> from Cargo.toml) that version
# as is, e.g. 1.0.0. Anywhere else a snapshot after it, with the number of
# commits and the commit hash, in the spelling of each package format so
# it sorts after the release and before the next one:
#
#   deb   1.0.0+r52.abc1234
#   arch  1.0.0.r52.abc1234
#   rpm   1.0.0^r52.abc1234
#   plain 1.0.0+r52.abc1234
#
# A v* tag on HEAD that doesn't match Cargo.toml is an error, so a release
# can't go out with the wrong version.
set -eu

repo=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
version=$(git -C "$repo" show HEAD:Cargo.toml |
  sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p')
[ -n "$version" ] || { echo "no version in Cargo.toml" >&2; exit 1; }

for tag in $(git -C "$repo" tag --points-at HEAD --list 'v*'); do
  if [ "$tag" = "v$version" ]; then
    echo "$version"
    exit 0
  fi
  echo "tag $tag doesn't match version $version in Cargo.toml" >&2
  exit 1
done

snapshot="r$(git -C "$repo" rev-list --count HEAD).$(git -C "$repo" rev-parse --short=7 HEAD)"
case "${1:-plain}" in
  arch) echo "$version.$snapshot" ;;
  rpm) echo "$version^$snapshot" ;;
  deb | plain) echo "$version+$snapshot" ;;
  *) echo "unknown format: $1" >&2; exit 1 ;;
esac
