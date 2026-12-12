#!/bin/sh
# Build an ext4 disk image (default 8G, sparse) from the Arch Linux ARM rootfs tarball.
# Also extracts the Arch kernel to artifacts/arch-Image. Needs: brew install e2fsprogs
set -e
cd "$(dirname "$0")/.."
SIZE=8G
FORCE=
for a in "$@"; do
  case $a in
    --force) FORCE=1 ;;
    *) SIZE=$a ;;
  esac
done
TAR=artifacts/archlinuxarm.tar.gz
# A disk that has been used holds its owner's files.
if [ -e artifacts/arch.img ] && [ -z "$FORCE" ]; then
  echo "artifacts/arch.img exists. Move it away, or run this with --force to replace it." >&2
  exit 1
fi
tar -xzOf "$TAR" ./boot/Image > artifacts/arch-Image
# Built under another name, so that a run that stops half way leaves nothing that looks like a disk.
PART=artifacts/arch.img.part
rm -f "$PART"
truncate -s "$SIZE" "$PART"
mke2fs -q -t ext4 -L archroot -O ^dir_index "$PART"
python3 scripts/tar2ext4.py "$TAR" "$PART"
/opt/homebrew/opt/e2fsprogs/sbin/e2fsck -fn "$PART" | tail -3 || true
mv -f "$PART" artifacts/arch.img
ls -lsh artifacts/arch.img artifacts/arch-Image
tar -xzOf "$TAR" ./boot/initramfs-linux.img > artifacts/arch-initramfs.img
