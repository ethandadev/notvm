# Read by build-app.sh (`. scripts/release-checks.sh`), and by tests/test_release_checks.sh.
#
# A release build is one that others are given: it is signed with a Developer ID and notarized, which is to say that
# SIGN_IDENTITY and NOTARY_PROFILE are both set. Whatever is missing from one is a reason to stop and not to carry on,
# because a missing part is not noticed until a user's Mac lacks it. A build for this Mac only keeps to warnings.

release_build() { [ -n "$SIGN_IDENTITY" ] && [ -n "$NOTARY_PROFILE" ]; }

# shortfall "what is missing": stops a release build with it, and says it to a developer's build.
shortfall() {
    if release_build; then
        echo "error: $1; a release build needs it" >&2
        exit 1
    fi
    echo "warning: $1" >&2
}

# newer_than LIBRARY FILE...: the files that were changed after the library was made. None, if there is no library.
newer_than() {
    library=$1
    shift
    [ -f "$library" ] || return 0
    for file in "$@"; do
        if [ -f "$file" ] && [ "$file" -nt "$library" ]; then echo "$file"; fi
    done
}

# kosmickrisp_stamp: what the Vulkan driver of this checkout is built from (scripts/build-kosmickrisp.sh writes it beside
# the driver). By content and not by date, since a checkout or a clone gives every file a new one. Run in the checkout.
kosmickrisp_stamp() {
    cat scripts/build-kosmickrisp.sh patches/mesa-kosmickrisp/*.patch | shasum -a 256 | cut -d' ' -f1
}

# kosmickrisp_current DIR: whether DIR holds a driver built from what this checkout says it should be.
kosmickrisp_current() {
    [ -f "$1/libvulkan_kosmickrisp.dylib" ] && [ -f "$1/built-from" ] && [ "$(cat "$1/built-from")" = "$(kosmickrisp_stamp)" ]
}

# The two firmware files a release has, by checksum (docs/firmware.md): the one for machines of hardware revision 6 and
# before, 1.2.1's for good, and the one for revision 7. Machines may have sealed a key to them, so no release changes them.
OLDER_FIRMWARE=3e40477d089abfe00dcdece17b22383c229914e6
FIRMWARE_7=a307c84ac9b2ef3f5dac4e7e986ca50dc4fd400c

# is_firmware FILE CHECKSUM: whether FILE is that one.
is_firmware() { [ -f "$1" ] && [ "$(shasum "$1" | cut -c1-40)" = "$2" ]; }

# need_firmware DIR: stops any build that does not have both files, and a release build whose files are not those two. Only
# with NOTVM_NO_FIRMWARE=1, to try the building itself, does a build that is no release go on without.
need_firmware() {
    for file in notvm-efi.fd notvm-efi-7.fd; do
        [ ! -s "$1/$file" ] || continue
        if ! release_build && [ "${NOTVM_NO_FIRMWARE:-}" = 1 ]; then
            echo "warning: $1/$file is missing; machines that need it will not start" >&2
            continue
        fi
        echo "error: $1/$file is missing; the app needs both firmware files. Take them from a release's app" \
            "(Contents/Resources) or build them (docs/firmware.md)" >&2
        exit 1
    done
    release_build || return 0
    is_firmware "$1/notvm-efi.fd" "$OLDER_FIRMWARE" ||
        { echo "error: $1/notvm-efi.fd is not the firmware of hardware revision 6 and before ($OLDER_FIRMWARE)" >&2; exit 1; }
    is_firmware "$1/notvm-efi-7.fd" "$FIRMWARE_7" ||
        { echo "error: $1/notvm-efi-7.fd is not the firmware of hardware revision 7 ($FIRMWARE_7)" >&2; exit 1; }
}
