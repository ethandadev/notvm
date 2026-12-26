#!/bin/sh
# Build the notvm UEFI firmware (EDK2 platform in firmware/NotvmVirt.dsc).
#
#   scripts/build-firmware.sh [RELEASE|DEBUG] [laptop]   (default RELEASE; DEBUG logs verbosely on the serial port)
#
# With `laptop` it builds the firmware of hardware revision 5 and later, artifacts/notvm-efi-5.fd. Without, it builds
# artifacts/notvm-efi.fd, which machines made before that keep.
#
# Requires an EDK2 checkout with submodules and BaseTools built (see docs/firmware.md).
# Default checkout: artifacts/edk2-src (override with EDK2_DIR). Output: artifacts/notvm-efi.fd (or -5)
set -e
cd "$(dirname "$0")/.."
ROOT=$PWD
TARGET=${1:-RELEASE}
case ${2:-} in
  '') OUT=notvm-efi.fd ;;
  laptop) OUT=notvm-efi-5.fd ;;
  *) echo "the second word is 'laptop' or nothing" >&2; exit 2 ;;
esac
# Its own build folder, so that neither firmware is made of what the other left.
OUTPUT=Build/NotvmVirt-AARCH64${2:+-$2}
EDK2_DIR=${EDK2_DIR:-$ROOT/artifacts/edk2-src}
[ -f "$EDK2_DIR/edksetup.sh" ] || { echo "EDK2 not found at $EDK2_DIR (set EDK2_DIR)"; exit 1; }
# LLVM_BIN: where clang (and a matching ld.lld) come from, if Homebrew's current pair do not match.
export PATH=${LLVM_BIN:-/opt/homebrew/opt/llvm/bin}:$PATH
export WORKSPACE=$EDK2_DIR
export PACKAGES_PATH=$EDK2_DIR:$ROOT/firmware
cd "$EDK2_DIR"
# edksetup.sh must be sourced with an explicit path (a bare name is searched in PATH).
set --
. ./edksetup.sh >/dev/null
[ -x BaseTools/Source/C/bin/GenFw ] || make -C BaseTools -j8
# Secure Boot keys are built in if they have been fetched (scripts/fetch-secureboot-keys.sh).
[ -f "$ROOT/artifacts/secureboot/pk.esl" ] && set -- -D "NOTVM_KEYS=$ROOT/artifacts/secureboot"
[ "$OUT" = notvm-efi.fd ] || set -- "$@" -D NOTVM_LAPTOP=TRUE -D "EDK2_OUT_DIR=$OUTPUT"
mkdir -p "$ROOT/artifacts"
build -a AARCH64 -t CLANGDWARF -p NotvmVirt.dsc -b "$TARGET" "$@"
cp "$OUTPUT/${TARGET}_CLANGDWARF/FV/KVMTOOL_EFI.fd" "$ROOT/artifacts/$OUT"
echo "firmware: $ROOT/artifacts/$OUT"
