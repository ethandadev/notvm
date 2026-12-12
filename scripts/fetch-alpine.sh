#!/bin/sh
# Fetch Alpine aarch64 netboot kernel + initramfs into artifacts/ (not committed).
set -e
cd "$(dirname "$0")/.."
B=https://dl-cdn.alpinelinux.org/alpine/latest-stable/releases/aarch64/netboot
mkdir -p artifacts
for f in vmlinuz-virt initramfs-virt; do
  # Under another name until it is whole, so that half a download is not taken for one.
  [ -f "artifacts/$f" ] || { curl -fL -o "artifacts/$f.part" "$B/$f" && mv "artifacts/$f.part" "artifacts/$f"; }
done
ls -lh artifacts

# vmlinuz is an EFI zboot image; unwrap the gzip'd arm64 Image (payload offset/size at bytes 8/12).
if [ ! -f artifacts/Image ]; then
  OFF=$(od -An -t u4 -j 8 -N 4 artifacts/vmlinuz-virt | tr -d ' ')
  SZ=$(od -An -t u4 -j 12 -N 4 artifacts/vmlinuz-virt | tr -d ' ')
  dd if=artifacts/vmlinuz-virt bs=1 skip="$OFF" count="$SZ" 2>/dev/null | gunzip > artifacts/Image.part
  mv artifacts/Image.part artifacts/Image
  echo "extracted artifacts/Image"
fi
