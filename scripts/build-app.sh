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
codesign --force --sign - "$APP"
echo "built $APP"
