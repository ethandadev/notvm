#!/bin/sh
# Takes a CPU offline and back online twice inside the guest, as on physical hardware (PSCI CPU_OFF / CPU_ON).
set -e
cd "$(dirname "$0")/.."
OUT=$(./scripts/guest-run.py 'c=/sys/devices/system/cpu/cpu2/online; for i in 1 2; do echo 0 > $c; echo off=$(nproc); echo 1 > $c; sleep 1; echo on=$(nproc); done; dmesg | grep -ci "may not have shut down\|failed to boot\|call trace"')
echo "$OUT"
[ "$(echo "$OUT" | grep -c '^off=3')" = 2 ] && [ "$(echo "$OUT" | grep -c '^on=4')" = 2 ] && echo "$OUT" | grep -qx 0 ||
  { echo "FAIL: CPU hotplug"; exit 1; }
echo "PASS: CPU offline/online"
