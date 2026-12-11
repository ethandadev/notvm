#!/bin/sh
# Build the macOS app into build/notvm.app. It runs the notvm of this checkout.
#
# It is signed for this Mac only, unless told otherwise:
#   SIGN_IDENTITY="Developer ID Application: …"  signs with that certificate, with the hardened runtime Apple asks for
#   NOTARY_PROFILE=name                          with --dmg, also notarizes the image, using the credentials saved by
#                                                `xcrun notarytool store-credentials name`
#   HARDENED=1                                   the hardened runtime without a certificate, to try it out
set -e
IDENTITY=${SIGN_IDENTITY:--}
if [ -n "$NOTARY_PROFILE" ] && [ "$IDENTITY" = - ]; then
    echo "NOTARY_PROFILE needs SIGN_IDENTITY: Apple only notarizes what a Developer ID signed" >&2
    exit 1
fi
cd "$(dirname "$0")/.."
ROOT=$(pwd)
./build.sh
swift build -c release --package-path app
APP=build/notvm.app
mkdir -p "$APP/Contents/MacOS"
cp "$(swift build -c release --package-path app --show-bin-path)/Notvm" "$APP/Contents/MacOS/Notvm"
cp app/Info.plist "$APP/Contents/Info.plist"
# The layered icon, which macOS renders as glass.
mkdir -p "$APP/Contents/Resources"
xcrun actool app/AppIcon.icon --compile "$APP/Contents/Resources" --app-icon AppIcon --platform macosx \
    --minimum-deployment-target 26.0 --output-partial-info-plist build/icon-info.plist --errors --warnings >/dev/null
plutil -replace NotvmRoot -string "$ROOT" "$APP/Contents/Info.plist"
# The app carries the program and the firmware, so that it works wherever it is put. The program is signed by itself,
# with the right to use the hypervisor; signing the app afterwards leaves that signature alone.
mkdir -p "$APP/Contents/Helpers"
cp target/release/notvm "$APP/Contents/Helpers/notvm"
# sign <entitlements for this Mac only> <entitlements for the hardened runtime> <what>
sign() {
    if [ "$IDENTITY" != - ]; then
        codesign --force --sign "$IDENTITY" --timestamp --options runtime --entitlements "$2" "$3"
    elif [ -n "$HARDENED" ]; then
        codesign --force --sign - --options runtime --entitlements "$2" "$3"
    elif [ -n "$1" ]; then
        codesign --force --sign - --entitlements "$1" "$3"
    else
        codesign --force --sign - "$3"
    fi
}
sign entitlements.plist app/Helper.entitlements "$APP/Contents/Helpers/notvm"
if [ -f artifacts/notvm-efi.fd ]; then
    cp artifacts/notvm-efi.fd "$APP/Contents/Resources/notvm-efi.fd"
else
    echo "warning: artifacts/notvm-efi.fd is missing (scripts/build-firmware.sh); the app will not start machines"
fi
sign "" app/App.entitlements "$APP"
echo "built $APP"
# `--dmg` also makes a disk image to install from.
if [ "$1" = --dmg ]; then
    rm -rf build/dmg build/notvm.dmg
    mkdir -p build/dmg
    cp -R "$APP" build/dmg/
    ln -s /Applications build/dmg/Applications
    hdiutil create -quiet -volname notvm -srcfolder build/dmg -format UDZO build/notvm.dmg
    rm -rf build/dmg
    echo "built build/notvm.dmg"
    if [ "$IDENTITY" != - ]; then
        codesign --force --sign "$IDENTITY" --timestamp build/notvm.dmg
    fi
    if [ -n "$NOTARY_PROFILE" ]; then
        xcrun notarytool submit build/notvm.dmg --keychain-profile "$NOTARY_PROFILE" --wait
        # Fails unless Apple accepted it.
        xcrun stapler staple build/notvm.dmg
        echo "notarized build/notvm.dmg"
    fi
fi
