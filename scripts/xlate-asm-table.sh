#!/bin/sh
# Makes crates/notvm-xlate/tests/asm/*.tbl again from clang's assembler. Needs Xcode's clang.
# It fails, naming the lines, where clang's bytes differ from ours or clang takes what we refuse.
set -eu
cd "$(dirname "$0")/.."
XLATE_CLANG=1 exec cargo test -p notvm-xlate --test asm "$@"
