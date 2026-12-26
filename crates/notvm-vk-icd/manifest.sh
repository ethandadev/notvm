#!/bin/sh
# manifest.sh LIBRARY [OUTPUT]: writes the manifest by which the Vulkan loader finds our driver
# (VK_DRIVER_FILES=OUTPUT). LIBRARY is the built libnotvm_vk_icd.dylib; without OUTPUT the manifest
# goes beside it, as notvm_vk_icd.json.
#
#   cargo build --release -p notvm-vk-icd
#   crates/notvm-vk-icd/manifest.sh target/release/libnotvm_vk_icd.dylib
set -eu
[ $# -ge 1 ] && [ -f "$1" ] || { echo "usage: $0 LIBRARY [OUTPUT]" >&2; exit 2; }
directory=$(cd "$(dirname "$1")" && pwd)
library=$directory/$(basename "$1")
output=${2:-$directory/notvm_vk_icd.json}
# The path goes into a JSON string and through sed.
case $library in
    *[\"\\\|\&]*) echo "$0: a path with a quote, a backslash, | or &: $library" >&2; exit 2 ;;
esac
sed "s|@LIBRARY@|$library|" "$(dirname "$0")/manifest.json.in" >"$output"
echo "$output"
