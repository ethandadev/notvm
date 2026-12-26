#!/bin/sh
# Build the kernels of kernels.c. Without an argument, kernels.bin, the flat x86-64 binary that is committed;
# with a directory, the Mac's own program `kernels` into it, which is not. Needs Xcode's tools.
set -eu
out=${1:+$(cd "$1" && pwd)}
cd "$(dirname "$0")"

# The same on both sides: no vectors and nothing that asks for a library.
flags="-O2 -ffreestanding -fno-builtin -fno-vectorize -fno-slp-vectorize -fno-unroll-loops -fno-jump-tables \
    -fno-stack-protector -fno-asynchronous-unwind-tables"

if [ -n "$out" ]; then
    clang -arch arm64 $flags -DNATIVE kernels.c -o "$out/kernels"
    exit
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# -mgeneral-regs-only: the machine need not have SSE's state set up.
clang -arch x86_64 $flags -mgeneral-regs-only -nostdlib -static -Wl,-e,_start kernels.c -o "$work/kernels"
segedit "$work/kernels" -extract __TEXT __text kernels.bin
# Nothing else may be needed to run it, and it has to begin with `_start`.
if otool -l "$work/kernels" | grep -E 'sectname (__const|__data|__bss|__cstring|__literal)'; then
    echo "the binary needs more than its code" >&2
    exit 1
fi
otool -tV "$work/kernels" | sed -n '2,5p'
