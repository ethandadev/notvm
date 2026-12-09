#!/bin/sh
# Build an ext4 disk image (default 8G, sparse) from the Arch Linux ARM rootfs tarball.
# Also extracts the Arch kernel to artifacts/arch-Image. Needs: brew install e2fsprogs
set -e
cd "$(dirname "$0")/.."
SIZE=${1:-8G}
TAR=artifacts/archlinuxarm.tar.gz
tar -xzOf "$TAR" ./boot/Image > artifacts/arch-Image
rm -f artifacts/arch.img
truncate -s "$SIZE" artifacts/arch.img
mke2fs -q -t ext4 -L archroot -O ^has_journal,^dir_index artifacts/arch.img
python3 scripts/tar2ext4.py "$TAR" artifacts/arch.img
/opt/homebrew/opt/e2fsprogs/sbin/e2fsck -fn artifacts/arch.img | tail -3 || true
ls -lsh artifacts/arch.img artifacts/arch-Image
tar -xzOf "$TAR" ./boot/initramfs-linux.img > artifacts/arch-initramfs.img
