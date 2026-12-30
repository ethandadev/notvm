#!/bin/sh
# Assemble each kernel into its .bin, the bytes to be loaded at BASE. Needs Xcode's tools.
set -eu
cd "$(dirname "$0")"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
for source in *.S; do
    name=${source%.S}
    clang -arch x86_64 -nostdlib -static -Wl,-e,_start "$source" -o "$work/$name"
    segedit "$work/$name" -extract __TEXT __text "$name.bin"
done
# The ones that drive devices: devices.S brings them to 64-bit mode, the rest is C. Everything they are made of has
# to be in the one section that is taken, in the order it was given.
for source in *.c; do
    name=${source%.c}
    clang -arch x86_64 -O2 -ffreestanding -fno-builtin -fno-jump-tables -fno-stack-protector -mno-red-zone \
        -mgeneral-regs-only -fno-asynchronous-unwind-tables -nostdlib -static -Wl,-e,_start \
        -Wl,-rename_section,__TEXT,__cstring,__TEXT,__text -x assembler-with-cpp devices.src -x c "$source" \
        -o "$work/$name"
    segedit "$work/$name" -extract __TEXT __text "$name.bin"
    if otool -l "$work/$name" | grep -E 'sectname (__const|__data|__bss|__cstring|__literal)'; then
        echo "$name needs more than its code" >&2
        exit 1
    fi
done
