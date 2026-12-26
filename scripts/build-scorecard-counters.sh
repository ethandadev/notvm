#!/bin/sh
# Build scripts/scorecard-counters.bin from scripts/scorecard-counters.c: the program `notvm scorecard` takes into the
# guest. Needs clang and the linker that comes with Rust; installs nothing.
set -eu
cd "$(dirname "$0")"
lld=$(rustc --print sysroot)/lib/rustlib/$(rustc -vV | sed -n 's/^host: //p')/bin/rust-lld
object=$(mktemp)
trap 'rm -f "$object"' EXIT
clang --target=aarch64-linux-gnu -Os -ffreestanding -fno-stack-protector -fno-builtin -fno-pic \
  -fno-asynchronous-unwind-tables -mgeneral-regs-only -fno-ident -c scorecard-counters.c -o "$object"
"$lld" -flavor gnu -static -s -n --build-id=none -z noexecstack -o scorecard-counters.bin "$object"
chmod 644 scorecard-counters.bin
