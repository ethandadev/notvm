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
