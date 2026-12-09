#!/bin/sh
# Smoke test: Arch gets an address via DHCP and can ping and fetch HTTPS through the NAT.
set -e
cd "$(dirname "$0")/.."
OUT=$( (sleep 28; printf 'root\r'; sleep 2; printf 'root\r'; sleep 3; printf 'sleep 8; ip -4 -br addr show enp0s2; ping -c 2 -W 3 1.1.1.1 | tail -1; curl -sI -m 8 https://archlinux.org | head -1; echo NET_DONE\r'; sleep 25; printf 'sync; poweroff -f\r'; sleep 2) |
  timeout 120 ./scripts/run-arch.sh 2>&1 | python3 scripts/clean-tty.py || true)
echo "$OUT" | grep -aq "10.0.2.15" || { echo "FAIL: no DHCP lease"; exit 1; }
echo "$OUT" | grep -aq "rtt min" || { echo "FAIL: ping"; exit 1; }
echo "$OUT" | grep -aq "HTTP/2 200" || { echo "FAIL: https"; exit 1; }
echo "PASS: DHCP, ping and HTTPS work through the user-mode NAT"
