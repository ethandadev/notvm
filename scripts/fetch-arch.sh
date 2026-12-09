#!/bin/sh
# Fetch the Arch Linux ARM aarch64 rootfs tarball into artifacts/ (not committed).
set -e
cd "$(dirname "$0")/.."
mkdir -p artifacts
curl -fL -C - -o artifacts/archlinuxarm.tar.gz http://os.archlinuxarm.org/os/ArchLinuxARM-aarch64-latest.tar.gz
ls -lh artifacts/archlinuxarm.tar.gz
