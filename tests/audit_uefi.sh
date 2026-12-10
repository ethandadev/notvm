#!/bin/sh
# Boots Arch through UEFI + ACPI, runs scripts/audit-guest.sh inside it and fails on any FAIL line.
set -e
cd "$(dirname "$0")/.."
export GPU=0 # the stealth profile has no virtio devices
SCRIPT=$(base64 < scripts/audit-guest.sh | tr -d '\n')
OUT=$(./scripts/guest-run.py "echo $SCRIPT | base64 -d > /tmp/a.sh; sh /tmp/a.sh 2>&1; echo AUDIT_END") || true
echo "$OUT" | grep -a "^AUDIT " || true
echo "$OUT" | grep -aq "^AUDIT_END" || { echo "$OUT" | tail -20; echo "FAIL: audit did not finish"; exit 1; }
if echo "$OUT" | grep -aq "^AUDIT .* FAIL"; then echo "FAIL: stealth audit found tells"; exit 1; fi
echo "PASS: guest stealth audit clean (through UEFI + ACPI)"
