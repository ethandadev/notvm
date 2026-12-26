#!/bin/sh
# Assemble machine.S into machine.bin, the bytes to be loaded at BASE. Needs Xcode's tools.
set -eu
cd "$(dirname "$0")"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
clang -arch x86_64 -nostdlib -static -Wl,-e,_start machine.S -o "$work/machine"
segedit "$work/machine" -extract __TEXT __text machine.bin
