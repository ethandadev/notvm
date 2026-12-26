#!/bin/sh
# Smoke test: boot Alpine on 4 vCPUs, run nproc in the guest shell, expect "4".
set -e
cd "$(dirname "$0")/.."
./scripts/fetch-alpine.sh >/dev/null 2>&1
OUT=$( (sleep 9; printf 'nproc\r'; sleep 1; printf 'poweroff -f\r'; sleep 2) |
  timeout 40 "${NOTVM:-./target/release/notvm}" --kernel artifacts/Image --initrd artifacts/initramfs-virt --cpus 4 2>&1 || true)
echo "$OUT" | grep -aq "SMP: Total of 4 processors activated" || { echo "FAIL: SMP not up"; exit 1; }
echo "$OUT" | tr -d '\r' | grep -aqx "4" || { echo "FAIL: nproc != 4"; exit 1; }
echo "PASS: Linux booted with 4 vCPUs and an interactive shell"
