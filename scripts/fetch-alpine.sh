#!/bin/sh
# Fetch Alpine aarch64 netboot kernel + initramfs into artifacts/ (not committed).
set -e
cd "$(dirname "$0")/.."
B=https://dl-cdn.alpinelinux.org/alpine/latest-stable/releases/aarch64/netboot
mkdir -p artifacts
for f in vmlinuz-virt initramfs-virt; do
  [ -f "artifacts/$f" ] || curl -fL -o "artifacts/$f" "$B/$f"
done
ls -lh artifacts
