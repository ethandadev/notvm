#!/bin/sh
# Recompile the x86-64 PC's DSDT after editing dsdt.asl (needs iasl: brew install acpica).
set -e
cd "$(dirname "$0")/../crates/notvm-pc/acpi"
iasl -p dsdt dsdt.asl
