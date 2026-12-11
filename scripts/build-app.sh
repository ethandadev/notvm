#!/bin/sh
# Build the macOS app into build/notvm.app. It runs the notvm of this checkout.
set -e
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
codesign --force --sign - --entitlements entitlements.plist "$APP/Contents/Helpers/notvm"
if [ -f artifacts/notvm-efi.fd ]; then
    cp artifacts/notvm-efi.fd "$APP/Contents/Resources/notvm-efi.fd"
else
    echo "warning: artifacts/notvm-efi.fd is missing (scripts/build-firmware.sh); the app will not start machines"
fi
codesign --force --sign - "$APP"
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
fi
