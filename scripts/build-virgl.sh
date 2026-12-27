#!/bin/sh
# Build virglrenderer with Venus (Vulkan) for macOS into build/virgl (or into $NOTVM_VIRGL_OUT/virgl, with its work
# and download folders beside it, to try a change without touching build/). Homebrew's build has no render server, so it
# cannot do Vulkan. Needs: meson, ninja, pkg-config, a python3 with PyYAML, `brew install libepoxy`, and the Vulkan
# loader at run time (`brew install vulkan-loader`, or the LunarG SDK).
set -eu
cd "$(dirname "$0")/.."
ROOT=$PWD
VERSION=1.3.0
COMMIT=ca50e008863837e094747a69974dde3ae148aeaa   # what upstream's tag 1.3.0 names
SHA256=088040d130eaa0458a978fe7867fbfb1fcf1fdff52bf3b27a00658828bc4189f
OUT=${NOTVM_VIRGL_OUT:-$ROOT/build}
WORK=$OUT/virgl-work
PREFIX=$OUT/virgl
ARCHIVE=$OUT/virglrenderer-$VERSION.tar.bz2

mkdir -p "$OUT"
# Made from the commit rather than downloaded: GitLab makes its archives anew when asked, and names the folder in them
# after whichever tag it picks, so their checksum changes though the source does not.
if [ ! -f "$ARCHIVE" ]; then
    SOURCE=$(mktemp -d)
    trap 'rm -rf "$SOURCE" "$ARCHIVE.part"' EXIT
    git init -q --bare "$SOURCE"
    git -C "$SOURCE" fetch -q --depth 1 https://gitlab.freedesktop.org/virgl/virglrenderer.git "$COMMIT"
    git -C "$SOURCE" archive --format=tar --prefix="virglrenderer-$VERSION/" "$COMMIT" -o "$SOURCE/source.tar"
    bzip2 -c "$SOURCE/source.tar" >"$ARCHIVE.part"
    mv "$ARCHIVE.part" "$ARCHIVE"
fi
echo "$SHA256  $ARCHIVE" | shasum -a 256 -c -

rm -rf "$WORK" "$PREFIX"
mkdir -p "$WORK"
tar -xjf "$ARCHIVE" -C "$WORK"
cd "$WORK/virglrenderer-$VERSION"
for patch in "$ROOT"/patches/virglrenderer/*.patch; do
    patch -p1 --forward <"$patch"
done
# shellcheck disable=SC2086 # more settings, for scripts/fuzz-virgl.sh
meson setup "$WORK/build" -Dvenus=true -Drender-server-worker=thread ${NOTVM_VIRGL_MESON:-} --prefix="$PREFIX"
ninja -C "$WORK/build" install
echo "built $PREFIX"
