#!/bin/sh
# Build notvm and sign it with the hypervisor entitlement (ad-hoc signature).
set -e
cd "$(dirname "$0")"
PROFILE=${1:-release}
if [ "$PROFILE" = release ]; then cargo build --release; else cargo build; fi
codesign --force --sign - --entitlements entitlements.plist "target/$PROFILE/notvm"
echo "built target/$PROFILE/notvm"
