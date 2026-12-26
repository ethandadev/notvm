#!/bin/sh
# Opt-in: build Mesa's KosmicKrisp (Vulkan on Metal) from source with the patches in patches/mesa-kosmickrisp (geometry
# shaders, wireframe, custom border colours, cheaper draws),
# into build/kosmickrisp (or $NOTVM_KK_DIR). Homebrew's Mesa is not touched, and the app does not use this one unless it
# is told to: point VK_DRIVER_FILES at the folder this prints (see docs/command-line.md and docs/gl-on-angle.md).
#
# Needs (all from Homebrew): meson ninja llvm libclc spirv-llvm-translator spirv-tools glslang vulkan-headers bison,
# and a python3 with mako, PyYAML and packaging. Takes about 15 minutes at -j2 and runs at the lowest priority.
set -eu
cd "$(dirname "$0")/.."
ROOT=$PWD
VERSION=26.3.2
SHA256=a517285df253e605b5f5cb3ed600c2b2d44540e32ce46aa118d244bec89b103d
BASE=${NOTVM_KK_DIR:-$ROOT/build/kosmickrisp}
ARCHIVE=$BASE/mesa-$VERSION.tar.xz
WORK=$BASE/work
PREFIX=$BASE/prefix
ICD=$BASE/icd

mkdir -p "$BASE"
[ -f "$ARCHIVE" ] || curl -fL -o "$ARCHIVE" "https://archive.mesa3d.org/mesa-$VERSION.tar.xz"
echo "$SHA256  $ARCHIVE" | shasum -a 256 -c -

rm -rf "$WORK" "$PREFIX" "$ICD"
mkdir -p "$WORK"
tar -xJf "$ARCHIVE" -C "$WORK"
cd "$WORK/mesa-$VERSION"
for patch in "$ROOT"/patches/mesa-kosmickrisp/*.patch; do
    patch -p1 --forward <"$patch"
done
export PATH="/opt/homebrew/opt/llvm/bin:/opt/homebrew/opt/bison/bin:$PATH"
# meson keeps assertions in a release build unless told not to, and they cost frame time
meson setup "$WORK/build" --prefix "$PREFIX" -Dbuildtype=release -Db_ndebug=true -Dvulkan-drivers=kosmickrisp -Dgallium-drivers= \
    -Dplatforms=macos -Dglx=disabled -Degl=disabled -Dgbm=disabled -Dllvm=enabled -Dvulkan-layers= -Dtools=
taskpolicy -b ninja -C "$WORK/build" -j"${NOTVM_KK_JOBS:-2}" install

# One folder with the manifest and the library, which is what the render server's sandbox lets it read (a manifest
# alone in a folder of its own is not enough: the sandbox allows the folder VK_DRIVER_FILES names).
mkdir -p "$ICD"
cp "$PREFIX/lib/libvulkan_kosmickrisp.dylib" "$ICD/"
sed 's|"library_path": ".*"|"library_path": "./libvulkan_kosmickrisp.dylib"|' \
    "$PREFIX/share/vulkan/icd.d/kosmickrisp_mesa_icd.aarch64.json" >"$ICD/kosmickrisp_mesa_icd.aarch64.json"
echo "built $ICD"
echo "use it with:  VK_DRIVER_FILES=$ICD"
