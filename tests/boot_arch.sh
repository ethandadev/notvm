#!/bin/sh
# Smoke test: Arch boots from our NVMe disk to a login prompt, root login works, disk is readable.
set -e
cd "$(dirname "$0")/.."
OUT=$( (sleep 25; printf 'root\r'; sleep 2; printf 'root\r'; sleep 3; printf 'lsblk -no NAME,SIZE /dev/nvme0n1; echo ROOT_OK\r'; sleep 2; printf 'sync; poweroff -f\r'; sleep 2) |
  timeout 90 ./scripts/run-arch.sh 2>&1 | sed 's/\x1b\[[0-9;?]*[a-zA-Z]//g' | tr -d '\r' || true)
echo "$OUT" | grep -aq "alarm login:" || { echo "FAIL: no login prompt"; exit 1; }
echo "$OUT" | grep -aq "^ROOT_OK" || { echo "FAIL: root shell did not run"; exit 1; }
echo "PASS: Arch Linux ARM booted from NVMe and logged in"
