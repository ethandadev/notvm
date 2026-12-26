#!/bin/sh
# Recompile the DSDT after editing dsdt.asl (needs iasl: brew install acpica).
# dsdt.aml is every machine without a laptop profile; the others carry a profile's battery (see laptops.rs).
set -e
cd "$(dirname "$0")/../crates/notvm-core/acpi"
iasl -p dsdt dsdt.asl
iasl -p dsdt-surface-laptop-7 -D BATTERY_SURFACE_LAPTOP_7 dsdt.asl
iasl -p dsdt-thinkpad-t14s-gen-6 -D BATTERY_THINKPAD_T14S_GEN_6 dsdt.asl
iasl -p dsdt-xps-13-9345 -D BATTERY_XPS_13_9345 dsdt.asl
iasl -p dsdt-thinkpad-x1-carbon-11 -D BATTERY_THINKPAD_X1_CARBON_11 dsdt.asl
iasl -p tpm tpm.asl
iasl -p power power.asl
