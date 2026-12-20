#!/bin/sh
# Opt-in, run INSIDE the Debian 13 arm64 guest (not on the Mac): build Mesa 26.1.6 with only the Zink driver and the
# adjacency patch into ~/m261z/root. Nothing system-wide changes. Takes about 40 minutes on 2 vCPUs.
#   tar c scripts/build-zink-guest.sh patches/mesa-zink | scripts/lab-vm.sh ssh 'mkdir -p ~/notvm-zink && tar x -C ~/notvm-zink'
#   scripts/lab-vm.sh ssh 'sh ~/notvm-zink/scripts/build-zink-guest.sh'
# Then run a program with:  . ~/m261z/zink.sh; blender
set -eu
HERE=$(cd "$(dirname "$0")/.." && pwd)
V=26.1.6
SHA256=5296b88a0f1e012e2cb9ada150a2bbadf728ca81e5a4fb2ab43c83a4d2158606   # same as Debian's mesa_$V.orig.tar.xz in its .dsc
W=$HOME/m261z
sudo DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends gcc g++ meson ninja-build bison flex pkgconf \
  python3-mako python3-yaml python3-packaging python3-setuptools libdrm-dev libx11-dev libxext-dev libxcb1-dev libexpat1-dev \
  zlib1g-dev libzstd-dev libvulkan-dev glslang-tools libx11-xcb-dev libxfixes-dev libxshmfence-dev libxxf86vm-dev libxrandr-dev \
  libxcb-dri3-dev libxcb-present-dev libxcb-sync-dev libxcb-randr0-dev libxcb-shm0-dev libxcb-xfixes0-dev libxcb-glx0-dev \
  libxcb-dri2-0-dev libelf-dev libudev-dev libwayland-dev wayland-protocols libffi-dev libglvnd-dev curl ca-certificates xz-utils patch
mkdir -p "$W"; cd "$W"
[ -f mesa-$V.tar.xz ] || curl -fLO https://archive.mesa3d.org/mesa-$V.tar.xz
echo "$SHA256  mesa-$V.tar.xz" | sha256sum -c -
rm -rf mesa-$V build; tar xf mesa-$V.tar.xz
cd mesa-$V
for p in "$HERE"/patches/mesa-zink/*.patch; do patch -p1 <"$p"; done
meson setup "$W/build" -Dprefix="$W/root" -Dlibdir=lib/aarch64-linux-gnu -Dbuildtype=release -Dgallium-drivers=zink \
  -Dvulkan-drivers= -Dglx=dri -Dglvnd=enabled -Dllvm=disabled -Dgallium-rusticl=false -Dplatforms=x11 -Degl=disabled \
  -Dgbm=disabled -Dgles1=disabled -Dgles2=disabled -Dvideo-codecs= -Dgallium-va=disabled -Dbuild-tests=false -Dtools= \
  -Dvalgrind=disabled -Dlibunwind=disabled -Dlmsensors=disabled
nice ninja -C "$W/build" -j2
ninja -C "$W/build" install
cat >"$W/zink.sh" <<EOS
export DISPLAY=:0 XAUTHORITY=\$HOME/.Xauthority LD_LIBRARY_PATH=$W/root/lib/aarch64-linux-gnu LIBGL_DRIVERS_PATH=$W/root/lib/aarch64-linux-gnu/dri MESA_LOADER_DRIVER_OVERRIDE=zink MESA_GL_VERSION_OVERRIDE=4.3 MESA_GLSL_VERSION_OVERRIDE=430
EOS
echo "built; use: . $W/zink.sh"
