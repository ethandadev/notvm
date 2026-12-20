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
exit $failed
