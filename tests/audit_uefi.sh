#!/bin/sh
# Boots Arch through UEFI + ACPI, runs scripts/audit-guest.sh inside it and fails on any FAIL line.
set -e
cd "$(dirname "$0")/.."
SCRIPT=$(base64 < scripts/audit-guest.sh | tr -d '\n')
OUT=$( (sleep 30; printf 'root\r'; sleep 2; printf 'root\r'; sleep 3;
  printf 'echo %s | base64 -d > /tmp/a.sh; sh /tmp/a.sh > /tmp/audit.txt 2>&1; cat /tmp/audit.txt; echo AUDIT_END\r' "$SCRIPT"; sleep 12; printf 'sync; poweroff -f\r'; sleep 2) |
  timeout 120 ./scripts/run-uefi.sh 2>&1 | sed 's/\x1b\[[0-9;?]*[a-zA-Z]//g' | tr -d '\r' || true)
echo "$OUT" | grep -a "^AUDIT " || true
echo "$OUT" | grep -aq "^AUDIT_END" || { echo "FAIL: audit did not finish"; exit 1; }
if echo "$OUT" | grep -aq "^AUDIT .* FAIL"; then echo "FAIL: stealth audit found tells"; exit 1; fi
echo "PASS: guest stealth audit clean (UEFI + ACPI)"
