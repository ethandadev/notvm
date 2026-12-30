#!/bin/sh
# Tests scripts/release-checks.sh in a folder of its own, with nothing built: sh tests/test_release_checks.sh
cd "$(dirname "$0")/.."
CHECKS=$(pwd)/scripts/release-checks.sh
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
failed=0
check() { # description, command that must succeed
    if sh -c "$2"; then echo "ok: $1"; else echo "FAILED: $1"; failed=1; fi
}
cd "$WORK"
# A developer's build only warns, and carries on.
check "an ad-hoc build warns and goes on" \
    ". '$CHECKS'; unset SIGN_IDENTITY NOTARY_PROFILE; shortfall 'nothing here' 2>err; [ \$? -eq 0 ] && grep -q '^warning: nothing here' err"
check "a signed build without a notary profile only warns" \
    ". '$CHECKS'; SIGN_IDENTITY=x; unset NOTARY_PROFILE; shortfall 'nothing here' 2>err; [ \$? -eq 0 ] && grep -q '^warning:' err"
# A release build stops.
check "a release build stops with an error" \
    ". '$CHECKS'; SIGN_IDENTITY=x NOTARY_PROFILE=y; (shortfall 'no firmware' 2>err); [ \$? -eq 1 ] && grep -q '^error: no firmware' err"
# The patches against the renderer.
mkdir -p patches build/virgl/lib
touch build/virgl/lib/libvirglrenderer.1.dylib
touch -t 202001010000 build/virgl/lib/libvirglrenderer.1.dylib
touch -t 201901010000 patches/0001-old.patch
check "a patch older than the library is not stale" \
    ". '$CHECKS'; [ -z \"\$(newer_than build/virgl/lib/libvirglrenderer.1.dylib patches/*.patch)\" ]"
touch patches/0002-new.patch
check "a patch newer than the library is named" \
    ". '$CHECKS'; [ \"\$(newer_than build/virgl/lib/libvirglrenderer.1.dylib patches/*.patch)\" = patches/0002-new.patch ]"
check "no library, nothing is stale" \
    ". '$CHECKS'; [ -z \"\$(newer_than build/none.dylib patches/*.patch)\" ]"
check "a pattern that matches nothing is not a patch" \
    ". '$CHECKS'; [ -z \"\$(newer_than build/virgl/lib/libvirglrenderer.1.dylib nothing/*.patch)\" ]"
# The Vulkan driver is told by what it was built from, not by its date.
mkdir -p scripts patches/mesa-kosmickrisp build/kosmickrisp/icd
echo build >scripts/build-kosmickrisp.sh
echo one >patches/mesa-kosmickrisp/0001.patch
check "no driver is not current" \
    ". '$CHECKS'; ! kosmickrisp_current build/kosmickrisp/icd"
touch build/kosmickrisp/icd/libvulkan_kosmickrisp.dylib
check "a driver that does not say what it is from is not current" \
    ". '$CHECKS'; ! kosmickrisp_current build/kosmickrisp/icd"
sh -c ". '$CHECKS'; kosmickrisp_stamp" >build/kosmickrisp/icd/built-from
check "a driver built from these patches is current, whatever their dates" \
    "touch patches/mesa-kosmickrisp/0001.patch; . '$CHECKS'; kosmickrisp_current build/kosmickrisp/icd"
echo two >patches/mesa-kosmickrisp/0002.patch
check "a new patch makes it old" \
    ". '$CHECKS'; ! kosmickrisp_current build/kosmickrisp/icd"
rm patches/mesa-kosmickrisp/0002.patch
echo changed >scripts/build-kosmickrisp.sh
check "a changed build script makes it old" \
    ". '$CHECKS'; ! kosmickrisp_current build/kosmickrisp/icd"
# Both firmware files, before anything is built.
mkdir -p artifacts
W=". '$CHECKS'; unset SIGN_IDENTITY NOTARY_PROFILE NOTVM_NO_FIRMWARE;"
R=". '$CHECKS'; SIGN_IDENTITY=x NOTARY_PROFILE=y;"
echo old >artifacts/notvm-efi.fd
check "a build without the newer firmware stops, also for this Mac only" \
    "$W (need_firmware artifacts 2>err); [ \$? -eq 1 ] && grep -q '^error: artifacts/notvm-efi-7.fd is missing' err"
mv artifacts/notvm-efi.fd artifacts/notvm-efi-7.fd
check "a build without the older firmware stops, also for this Mac only" \
    "$W (need_firmware artifacts 2>err); [ \$? -eq 1 ] && grep -q '^error: artifacts/notvm-efi.fd is missing' err"
check "it can be told to go on" \
    "$W NOTVM_NO_FIRMWARE=1; need_firmware artifacts 2>err; [ \$? -eq 0 ] && grep -q '^warning: ' err"
check "a release build cannot" \
    "$R NOTVM_NO_FIRMWARE=1; (need_firmware artifacts 2>err); [ \$? -eq 1 ] && grep -q '^error: ' err"
echo old >artifacts/notvm-efi.fd
check "with both a build for this Mac goes on, whatever they are" \
    "$W need_firmware artifacts"
check "a release build takes no other older firmware" \
    "$R FIRMWARE_7=\$(shasum artifacts/notvm-efi-7.fd | cut -c1-40); (need_firmware artifacts 2>err); [ \$? -eq 1 ] && grep -q 'revision 6' err"
check "a release build takes no other newer firmware" \
    "$R OLDER_FIRMWARE=\$(shasum artifacts/notvm-efi.fd | cut -c1-40); (need_firmware artifacts 2>err); [ \$? -eq 1 ] && grep -q 'revision 7' err"
check "a release build goes on with the two it has to have" \
    "$R OLDER_FIRMWARE=\$(shasum artifacts/notvm-efi.fd | cut -c1-40) FIRMWARE_7=\$OLDER_FIRMWARE; need_firmware artifacts"
exit $failed
