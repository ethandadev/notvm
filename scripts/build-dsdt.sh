#!/bin/sh
# Recompile the DSDT after editing dsdt.asl (needs iasl: brew install acpica).
set -e
cd "$(dirname "$0")/../crates/notvm-core/acpi"
iasl -p dsdt dsdt.asl
iasl -p tpm tpm.asl
