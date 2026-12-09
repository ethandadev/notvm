#!/bin/sh
# Smoke test: the guest enumerates the xHCI keyboard/mouse and receives a typed key from the host.
set -e
cd "$(dirname "$0")/.."
OUT=$( (sleep 30; printf 'root\r'; sleep 2; printf 'root\r'; sleep 3; printf 'grep -E "Name" /proc/bus/input/devices; timeout 20 cat /dev/input/event0 > /tmp/ev; od -An -tx1 /tmp/ev | head -4; echo USB_DONE\r'; sleep 30; printf 'sync; poweroff -f\r'; sleep 2) |
  NOTVM_USB_TYPE="a" NOTVM_USB_DELAY=30 NOTVM_USB_REPEAT=4 timeout 150 ./scripts/run-arch.sh 2>&1 | python3 scripts/clean-tty.py || true)
echo "$OUT" | grep -aq "Logitech USB Keyboard" || { echo "FAIL: keyboard not enumerated"; exit 1; }
echo "$OUT" | grep -aq "Logitech USB Optical Mouse" || { echo "FAIL: mouse not enumerated"; exit 1; }
echo "$OUT" | grep -aqE "01 00 1e 00" || { echo "FAIL: key event not received"; exit 1; }
echo "PASS: xHCI enumerated a USB keyboard and mouse and delivered a key press"
