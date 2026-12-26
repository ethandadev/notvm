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
