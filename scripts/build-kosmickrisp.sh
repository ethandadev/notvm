#!/bin/sh
# Build the Mac's Vulkan driver that the app carries: Mesa's KosmicKrisp (Vulkan on Metal) with the patches in
# patches/mesa-kosmickrisp (geometry shaders, wireframe, custom border colours, cheaper draws), from the released source
# whose checksum is below, into build/kosmickrisp (or $NOTVM_KK_DIR). scripts/build-app.sh puts it in the app. Homebrew's
# Mesa is not touched. To use it from a checkout, point VK_DRIVER_FILES at the folder this prints (docs/command-line.md).
#
# The same source, patches, Xcode and Homebrew tools give the same bytes, wherever the checkout is: the library is
# configured for a prefix that exists nowhere, keeps no path of the machine that built it, and is stripped.
#
# Needs (all from Homebrew): meson ninja llvm libclc spirv-llvm-translator spirv-tools zstd glslang vulkan-headers bison,
# and a python3 with mako, PyYAML and packaging. Takes about 15 minutes at -j2 (NOTVM_KK_JOBS) at the lowest priority.
set -eu
cd "$(dirname "$0")/.."
ROOT=$PWD
. scripts/release-checks.sh
VERSION=26.3.2
SHA256=a517285df253e605b5f5cb3ed600c2b2d44540e32ce46aa118d244bec89b103d
BASE=${NOTVM_KK_DIR:-$ROOT/build/kosmickrisp}
mkdir -p "$BASE"
BASE=$(cd "$BASE" && pwd -P)
ARCHIVE=$BASE/mesa-$VERSION.tar.xz
WORK=$BASE/work
ICD=$BASE/icd
# Not installed there: this is only what gets compiled into the driver, the same for everyone.
PREFIX=/opt/notvm-kosmickrisp
# What the app says it needs (app/Info.plist), so that the driver does not ask for the builder's own macOS.
export MACOSX_DEPLOYMENT_TARGET=26.0
export SOURCE_DATE_EPOCH=0 ZERO_AR_DATE=1 PYTHONHASHSEED=0 LC_ALL=C

if [ ! -f "$ARCHIVE" ]; then
    curl -fL --proto '=https' -o "$ARCHIVE.part" "https://archive.mesa3d.org/mesa-$VERSION.tar.xz"
    mv "$ARCHIVE.part" "$ARCHIVE"
fi
echo "$SHA256  $ARCHIVE" | shasum -a 256 -c -

rm -rf "$WORK" "$ICD"
mkdir -p "$WORK"
tar -xJf "$ARCHIVE" -C "$WORK"
cd "$WORK/mesa-$VERSION"
for patch in "$ROOT"/patches/mesa-kosmickrisp/*.patch; do
    patch -p1 --forward <"$patch"
done
export PATH="/opt/homebrew/opt/llvm/bin:/opt/homebrew/opt/bison/bin:$PATH"
map="-ffile-prefix-map=$WORK=."
export CFLAGS="$map" CXXFLAGS="$map" OBJCFLAGS="$map" OBJCXXFLAGS="$map"
# meson keeps assertions in a release build unless told not to, and they cost frame time. Every library that it would
# otherwise take or leave by what happens to be installed is named, and it downloads nothing (wrap_mode).
meson setup "$WORK/build" --prefix "$PREFIX" --wrap-mode=nodownload -Dbuildtype=release -Db_ndebug=true \
    -Dvulkan-drivers=kosmickrisp -Dgallium-drivers= -Dplatforms=macos -Dglx=disabled -Degl=disabled -Dgbm=disabled \
    -Dllvm=enabled -Dvulkan-layers= -Dtools= -Dzstd=enabled -Dzlib=enabled -Dexpat=enabled -Dvalgrind=disabled \
    -Dlibunwind=disabled
taskpolicy -b ninja -C "$WORK/build" -j"${NOTVM_KK_JOBS:-2}"
DESTDIR="$WORK/installed" meson install -C "$WORK/build" --no-rebuild >/dev/null

# One folder with the manifest and the library, which is what the render server's sandbox lets it read (a manifest
# alone in a folder of its own is not enough: the sandbox allows the folder VK_DRIVER_FILES names).
mkdir -p "$ICD"
LIBRARY=$ICD/libvulkan_kosmickrisp.dylib
cp "$WORK/installed$PREFIX/lib/libvulkan_kosmickrisp.dylib" "$LIBRARY"
chmod u+w "$LIBRARY"
install_name_tool -id @loader_path/libvulkan_kosmickrisp.dylib "$LIBRARY" 2>/dev/null
strip -x -S "$LIBRARY"
codesign --force --sign - "$LIBRARY"
sed 's|"library_path": ".*"|"library_path": "./libvulkan_kosmickrisp.dylib"|' \
    "$WORK/installed$PREFIX/share/vulkan/icd.d/kosmickrisp_mesa_icd.aarch64.json" >"$ICD/kosmickrisp_mesa_icd.aarch64.json"

# What the app is given: an arm64 library for the app's macOS, loading only the system's libraries and the two of
# Homebrew that build-app.sh carries along, and naming nobody.
[ "$(lipo -archs "$LIBRARY")" = arm64 ] || { echo "error: $LIBRARY is not arm64 alone" >&2; exit 1; }
[ "$(vtool -show-build "$LIBRARY" | awk '$1 == "minos" { print $2 }')" = "$MACOSX_DEPLOYMENT_TARGET" ] ||
    { echo "error: $LIBRARY is not for macOS $MACOSX_DEPLOYMENT_TARGET" >&2; exit 1; }
if otool -L "$LIBRARY" | tail -n +3 | awk '{ print $1 }' |
    grep -v -E '^(/usr/lib/|/System/|/opt/homebrew/opt/(zstd|spirv-tools)/lib/)' | grep .; then
    echo "error: $LIBRARY loads a library that was not expected (listed above)" >&2
    exit 1
fi
if grep -qaF -e "$HOME/" -e "$BASE" -e "$ROOT" "$LIBRARY"; then
    echo "error: $LIBRARY names a folder of this Mac" >&2
    exit 1
fi

# The licence that goes into the app with it: Mesa's own account of its licences, the MIT text of most files with the
# holders that the built folders name in place of its blank line, and the notices of the two BSD parts compiled in,
# which have to go with a binary.
SOURCE=$WORK/mesa-$VERSION
(cd "$SOURCE" && grep -rhoE '(SPDX-FileCopyrightText:|Copyright)[^"*\\]*' \
    src/kosmickrisp src/vulkan src/util src/compiler src/poly) |
    grep -E '[0-9]{4}|\([Cc]\)|©|SPDX-' |
    sed -E 's/^SPDX-FileCopyrightText: *//; s/[[:space:]]+/ /g; s/ $//' | sort -u >"$WORK/copyrights"
{ cat "$SOURCE/docs/license.rst"
  printf '\n\nThe MIT licence\n===============\n\n'
  sed -e "/<copyright holders>/{r $WORK/copyrights" -e 'd;}' "$SOURCE/licenses/MIT"
  for file in src/util/xxhash.h src/util/softfloat.c; do
      printf '\n\n%s\n\n' "$file"
      awk '{ print } /\*\// { exit }' "$SOURCE/$file"
  done; } >"$ICD/license.rst"
if grep -q '<copyright holders>' "$ICD/license.rst" || ! grep -q 'Yann Collet' "$ICD/license.rst" ||
    ! grep -q 'Regents' "$ICD/license.rst"; then
    echo "error: $ICD/license.rst lacks a copyright notice" >&2
    exit 1
fi
# What it was made from, so that build-app.sh can tell an old build from the patches of this checkout.
(cd "$ROOT" && kosmickrisp_stamp) >"$ICD/built-from"
echo "built $ICD"
echo "use it with:  VK_DRIVER_FILES=$ICD"
