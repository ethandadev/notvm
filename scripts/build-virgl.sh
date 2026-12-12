#!/bin/sh
# Build virglrenderer with Venus (Vulkan) for macOS into build/virgl. Homebrew's build has no render server, so it
# cannot do Vulkan. Needs: meson, ninja, pkg-config, a python3 with PyYAML, `brew install libepoxy`, and the Vulkan
# loader at run time (`brew install vulkan-loader`, or the LunarG SDK).
set -eu
cd "$(dirname "$0")/.."
ROOT=$PWD
VERSION=1.3.0
SHA256=088040d130eaa0458a978fe7867fbfb1fcf1fdff52bf3b27a00658828bc4189f
WORK=$ROOT/build/virgl-work
PREFIX=$ROOT/build/virgl
ARCHIVE=$ROOT/build/virglrenderer-$VERSION.tar.bz2

mkdir -p "$ROOT/build"
[ -f "$ARCHIVE" ] || curl -fL -o "$ARCHIVE" \
    "https://gitlab.freedesktop.org/virgl/virglrenderer/-/archive/$VERSION/virglrenderer-$VERSION.tar.bz2"
echo "$SHA256  $ARCHIVE" | shasum -a 256 -c -

rm -rf "$WORK" "$PREFIX"
mkdir -p "$WORK"
tar -xjf "$ARCHIVE" -C "$WORK"
cd "$WORK/virglrenderer-$VERSION"
for patch in "$ROOT"/patches/virglrenderer/*.patch; do
    patch -p1 --forward <"$patch"
done
meson setup "$WORK/build" -Dvenus=true -Drender-server-worker=thread --prefix="$PREFIX"
ninja -C "$WORK/build" install
echo "built $PREFIX"
