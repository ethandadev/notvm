#!/bin/sh
# Build the notvm UEFI firmware (EDK2 platform in firmware/NotvmVirt.dsc).
#
#   scripts/build-firmware.sh [RELEASE|DEBUG] [laptop]   (default RELEASE; DEBUG logs verbosely on the serial port)
#
# With `laptop` it builds the firmware of hardware revision 7 and later, artifacts/notvm-efi-7.fd. Without, it builds
# artifacts/notvm-efi.fd, which machines made before that keep.
#
# Requires an EDK2 checkout with submodules and BaseTools built (see docs/firmware.md).
# Default checkout: artifacts/edk2-src (override with EDK2_DIR). Output: artifacts/notvm-efi.fd (or -7)
set -e
cd "$(dirname "$0")/.."
ROOT=$PWD
TARGET=${1:-RELEASE}
case ${2:-} in
  '') OUT=notvm-efi.fd ;;
  laptop) OUT=notvm-efi-7.fd ;;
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
# After it, as it puts EDK2's own first: our GenFw keeps this Mac's paths out of the firmware.
export PATH=$ROOT/firmware/BuildTools:$PATH
# The same source gives the same bytes, wherever and whenever it is built: the date the firmware has in it is EDK2's.
SOURCE_DATE_EPOCH=$(git log -1 --format=%ct)
export SOURCE_DATE_EPOCH
[ -x BaseTools/Source/C/bin/GenFw ] || make -C BaseTools -j8
# Secure Boot keys are built in if they have been fetched (scripts/fetch-secureboot-keys.sh).
if [ -f "$ROOT/artifacts/secureboot/pk.esl" ]; then
    set -- -D "NOTVM_KEYS=$ROOT/artifacts/secureboot"
else
    echo "warning: no Secure Boot keys (scripts/fetch-secureboot-keys.sh): --secure-boot will not work" >&2
fi
[ "$OUT" = notvm-efi.fd ] || set -- "$@" -D NOTVM_LAPTOP=TRUE -D "EDK2_OUT_DIR=$OUTPUT"
mkdir -p "$ROOT/artifacts" "$OUTPUT/${TARGET}_CLANGDWARF"
# EDK2 draws the stack's guard values at random for each build folder, and picks one by a hash that Python seeds anew
# each time. Fixed ones here: they are no secret in a file that everybody has.
export PYTHONHASHSEED=0
python3 - "$OUTPUT/${TARGET}_CLANGDWARF" <<'PY'
import hashlib, json, sys
for bits in (32, 64):
    values = [int(hashlib.sha256(b"notvm %d" % n).hexdigest()[: bits // 4], 16) for n in range(100)]
    with open(f"{sys.argv[1]}/StackCookieValues{bits}.json", "w") as file:
        json.dump(values, file)
PY
build -a AARCH64 -t CLANGDWARF -p NotvmVirt.dsc -b "$TARGET" "$@"
# Looked for before it is packed: in the file itself nothing can be read. A DEBUG build has the paths of its sources.
if [ "$TARGET" = RELEASE ] &&
    LC_ALL=C grep -laF -e "$HOME/" -e "$EDK2_DIR/" -e "$ROOT/" "$OUTPUT/${TARGET}_CLANGDWARF"/FV/*.Fv; then
    echo "it has a path of this Mac inside" >&2
    exit 1
fi
cp "$OUTPUT/${TARGET}_CLANGDWARF/FV/KVMTOOL_EFI.fd" "$ROOT/artifacts/$OUT"
echo "firmware: $ROOT/artifacts/$OUT"
echo "sha1 $(shasum "$ROOT/artifacts/$OUT" | cut -c1-40), of EDK2 $(git rev-parse --short=7 HEAD) with $(clang --version | head -1)"
