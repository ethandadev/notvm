#!/bin/sh
# Build the macOS app into build/notvm.app. It runs the notvm of this checkout.
#
# It is signed for this Mac only, unless told otherwise:
#   SIGN_IDENTITY="Developer ID Application: …"  signs with that certificate, with the hardened runtime Apple asks for
#   NOTARY_PROFILE=name                          with --dmg, also notarizes the app and the image, using the credentials
#                                                saved by `xcrun notarytool store-credentials name`
#   HARDENED=1                                   the hardened runtime without a certificate, to try it out
set -e

# codesign with Apple's timestamp, which its server does not always give the first time.
timestamped() {
    for attempt in 1 2 3 4 5 6 7 8; do
        said=$(codesign "$@" 2>&1) && { echo "$said"; return 0; }
        case $said in
            *timestamp*) echo "$said (try $attempt)"; sleep $((attempt * 5)) ;;
            *) break ;;
        esac
    done
    echo "$said" >&2
    return 1
}
# What was asked for is kept here, because `set --` below takes over the arguments.
WANT_DMG=
if [ "$1" = --dmg ]; then WANT_DMG=1; fi
IDENTITY=${SIGN_IDENTITY:--}
if [ -n "$NOTARY_PROFILE" ] && [ "$IDENTITY" = - ]; then
    echo "NOTARY_PROFILE needs SIGN_IDENTITY: Apple only notarizes what a Developer ID signed" >&2
    exit 1
fi
cd "$(dirname "$0")/.."
ROOT=$(pwd)
# With SIGN_IDENTITY and NOTARY_PROFILE both set, a part that is missing stops the build, where otherwise it is warned of.
. scripts/release-checks.sh
# Before anything is built: both firmware files have to be there.
need_firmware artifacts
./build.sh
# The compiler also writes down what the App Intents of the app are, for the metadata made below. Those flags are an
# extra: if this compiler will not take them, the app is built without and only lacks the metadata.
set -- -Xswiftc -emit-const-values -Xswiftc -Xfrontend -Xswiftc -const-gather-protocols-file -Xswiftc -Xfrontend -Xswiftc \
    "$ROOT/scripts/appintents-protocols.json"
if ! swift build -c release --package-path app "$@"; then
    echo "warning: the build with the App Intents flags failed; building again without them" >&2
    swift build -c release --package-path app
fi
# The program that runs macOS machines, also left beside notvm for running from the checkout.
cp "$(swift build -c release --package-path app --show-bin-path)/notvm-mac" target/release/notvm-mac
codesign --force --sign - --entitlements app/mac.entitlements target/release/notvm-mac
APP=build/notvm.app
mkdir -p "$APP/Contents/MacOS"
cp "$(swift build -c release --package-path app --show-bin-path)/Notvm" "$APP/Contents/MacOS/Notvm"
cp app/Info.plist "$APP/Contents/Info.plist"
# The commit it is built from, for About and bug reports. Before the app is signed.
plutil -replace NotvmCommit -string "$(git rev-parse --short=12 HEAD 2>/dev/null || echo unknown)" "$APP/Contents/Info.plist"
# The layered icon, which macOS renders as glass.
mkdir -p "$APP/Contents/Resources"
xcrun actool "$ROOT/app/AppIcon.icon" --compile "$ROOT/$APP/Contents/Resources" --app-icon AppIcon --platform macosx \
    --minimum-deployment-target 26.0 --output-partial-info-plist "$ROOT/build/icon-info.plist" --errors --warnings >/dev/null
# The film the welcome's first step offers.
cp app/Resources/Film.mp4 "$APP/Contents/Resources/Film.mp4"
# The app's strings, in every language the catalog has.
xcrun xcstringstool compile app/Localizable.xcstrings --output-directory "$APP/Contents/Resources"
# What Shortcuts and Spotlight read to find the app's actions. Xcode makes it in its own build; swift build does not, so it
# is made here from what the compiler wrote down. If it fails, a build for this Mac goes on, without the actions being
# seen, and a release build stops.
appintents_metadata() (
    list=$(mktemp -d) || return 1
    trap 'rm -rf "$list"' EXIT
    # Where the compiler's notes are depends on which build system SwiftPM uses: the older one (Swift 6.3 and before)
    # keeps them beside the program, the newer one in a tree of its own.
    notes=$(swift build -c release --package-path app --show-bin-path)/Notvm.build
    [ -d "$notes" ] || notes=app/.build/out/Intermediates.noindex/Notvm.build/Release
    find "$notes" -name '*.swiftconstvalues' >"$list/const.txt" || return 1
    [ -s "$list/const.txt" ] || { echo "no constant values from the compiler in $notes" >&2; return 1; }
    find "$ROOT/app/Sources/Notvm" -name '*.swift' >"$list/sources.txt" || return 1
    rm -rf "$APP/Contents/Resources/Metadata.appintents"
    # It says much when all is well, so that is shown only when it fails.
    xcrun appintentsmetadataprocessor --output "$APP/Contents/Resources" \
        --toolchain-dir "$(dirname "$(dirname "$(dirname "$(xcrun -f swiftc)")")")" --module-name Notvm \
        --sdk-root "$(xcrun --show-sdk-path)" \
        --xcode-version "$(xcodebuild -version | awk '/Build version/ { print $3 }')" --platform-family macOS \
        --deployment-target 26.0 --target-triple arm64-apple-macosx26.0 \
        --source-file-list "$list/sources.txt" --swift-const-vals-list "$list/const.txt" >"$list/log" 2>&1 ||
        { cat "$list/log" >&2; return 1; }
    # It can succeed having found nothing: every intent of the sources has to be in what it wrote.
    data=$APP/Contents/Resources/Metadata.appintents/extract.actionsdata
    intents=$(find "$ROOT/app/Sources/Notvm" -name '*.swift' -exec sed -n 's/^struct \([A-Za-z0-9_]*\): AppIntent {.*/\1/p' {} +)
    [ -n "$intents" ] || { echo "no App Intents found in the sources" >&2; return 1; }
    for intent in $intents; do
        plutil -extract "actions.$intent" json -o /dev/null "$data" >/dev/null 2>&1 ||
            { cat "$list/log" >&2; echo "$intent is not in the metadata" >&2; return 1; }
    done
)
appintents_metadata || shortfall "no App Intents metadata; Shortcuts will not see the app's actions"
# A checkout's path is for running from the checkout; an app that others are given has no use for it, and it names the
# user.
if [ "$IDENTITY" = - ]; then
    plutil -replace NotvmRoot -string "$ROOT" "$APP/Contents/Info.plist"
fi
# The app carries the program and the firmware, so that it works wherever it is put. The program is signed by itself,
# with the right to use the hypervisor; signing the app afterwards leaves that signature alone.
mkdir -p "$APP/Contents/Helpers"
cp target/release/notvm "$APP/Contents/Helpers/notvm"
# sign <entitlements for this Mac only> <entitlements for the hardened runtime> <what>
sign() {
    if [ "$IDENTITY" != - ]; then
        timestamped --force --sign "$IDENTITY" --timestamp --options runtime --entitlements "$2" "$3"
    elif [ -n "$HARDENED" ]; then
        codesign --force --sign - --options runtime --entitlements "$2" "$3"
    elif [ -n "$1" ]; then
        codesign --force --sign - --entitlements "$1" "$3"
    else
        codesign --force --sign - "$3"
    fi
}
# The libraries the program loads on demand (the TPM, USB drives of the Mac, 3D graphics) go in with it, so that the
# app works on a Mac that has none of them. They come from Homebrew: brew install libtpms libusb virglrenderer.
FRAMEWORKS="$APP/Contents/Frameworks"
rm -rf "$FRAMEWORKS"
mkdir -p "$FRAMEWORKS"
bundle() {
    local name dependency; name=$(basename "$1")
    [ -f "$FRAMEWORKS/$name" ] && return
    cp -L "$1" "$FRAMEWORKS/$name"
    chmod u+w "$FRAMEWORKS/$name"
    # notvm is arm64 only, and `otool` lists a two-architecture file in a way the check below would misread.
    if [ "$(lipo -archs "$FRAMEWORKS/$name")" != arm64 ]; then
        lipo "$FRAMEWORKS/$name" -thin arm64 -output "$FRAMEWORKS/$name"
    fi
    install_name_tool -id "@loader_path/$name" "$FRAMEWORKS/$name" 2>/dev/null
    for dependency in $(otool -L "$1" | awk 'NR > 1 { print $1 }' | grep '^/opt/homebrew/'); do
        bundle "$dependency"
        install_name_tool -change "$dependency" "@loader_path/$(basename "$dependency")" "$FRAMEWORKS/$name" 2>/dev/null
    done
}
require() {
    if [ -f "$1" ]; then
        bundle "$1"
    else
        shortfall "$1 is missing; the app will not have it"
        return 1
    fi
}
for library in libtpms/lib/libtpms.0.dylib libusb/lib/libusb-1.0.0.dylib; do
    require "/opt/homebrew/opt/$library" || true
done
# What makes the frozen picture of a machine's screen touchable, built with the app. Beside the engine for a checkout too.
require "$(swift build -c release --package-path app --show-bin-path)/libNotvmLive.dylib"
cp "$FRAMEWORKS/libNotvmLive.dylib" target/release/libNotvmLive.dylib
# 3D graphics. With scripts/build-virgl.sh having been run, the renderer that also does Vulkan goes in, with its own
# process, the Vulkan loader and Mesa's KosmicKrisp driver: ours, built by scripts/build-kosmickrisp.sh. Without ours a
# build for this Mac takes Homebrew's (brew install mesa) and a release build stops. Without virglrenderer's build,
# Homebrew's, OpenGL only.
rm -f "$APP/Contents/Helpers/virgl_render_server"
rm -rf "$APP/Contents/Resources/vulkan"
LOADER=${VULKAN_LOADER:-/opt/homebrew/lib/libvulkan.1.dylib}
[ -f "$LOADER" ] || LOADER=/usr/local/lib/libvulkan.1.dylib
KOSMICKRISP=${NOTVM_KK_DIR:-build/kosmickrisp}/icd
if kosmickrisp_current "$KOSMICKRISP"; then
    DRIVER=$KOSMICKRISP/libvulkan_kosmickrisp.dylib
    DRIVER_LICENSE=$KOSMICKRISP/license.rst
else
    shortfall "no Vulkan driver of our own in $KOSMICKRISP, or an old one (run scripts/build-kosmickrisp.sh)"
    DRIVER=/opt/homebrew/opt/mesa/lib/libvulkan_kosmickrisp.dylib
    DRIVER_LICENSE=/opt/homebrew/opt/mesa/license.rst
fi
# A renderer that is older than a patch does not have it.
stale=$(newer_than build/virgl/lib/libvirglrenderer.1.dylib patches/virglrenderer/*.patch | tr '\n' ' ')
[ -z "$stale" ] || shortfall "build/virgl is older than ${stale% }; run scripts/build-virgl.sh"
if [ -f build/virgl/lib/libvirglrenderer.1.dylib ] && [ -f "$LOADER" ] && [ -f "$DRIVER" ]; then
    bundle build/virgl/lib/libvirglrenderer.1.dylib
    bundle "$LOADER"
    bundle "$DRIVER"
    cp build/virgl/libexec/virgl_render_server "$APP/Contents/Helpers/virgl_render_server"
    mkdir -p "$APP/Contents/Resources/vulkan"
    printf '{"file_format_version": "1.0.1", "ICD": {"api_version": "1.4.0", "library_path": "%s"}}\n' \
        ../../Frameworks/libvulkan_kosmickrisp.dylib >"$APP/Contents/Resources/vulkan/kosmickrisp.json"
else
    shortfall "no Vulkan in this build (run scripts/build-virgl.sh; brew install mesa)"
    require /opt/homebrew/opt/virglrenderer/lib/libvirglrenderer.1.dylib || true
fi
# Nothing in the app may still point outside it, or it would work only on a Mac that has Homebrew.
for library in "$FRAMEWORKS"/*.dylib; do
    [ -f "$library" ] || continue
    if otool -L "$library" | tail -n +2 | awk '{ print $1 }' | grep -v -E '^(@loader_path/|/usr/lib/|/System/)' | grep .; then
        echo "error: $library depends on a library outside the app (listed above)" >&2
        exit 1
    fi
done
# Their licences. Homebrew's driver loads X11's libraries, which ours does not.
rm -rf "$APP/Contents/Resources/Licenses"
mkdir -p "$APP/Contents/Resources/Licenses"
x11=
[ ! -f "$FRAMEWORKS/libxcb.1.dylib" ] ||
    x11="libxcb/COPYING libx11/COPYING libxau/COPYING libxdmcp/COPYING xcb-util-keysyms/COPYING"
for notice in libtpms/LICENSE libusb/COPYING virglrenderer/COPYING libepoxy/COPYING openssl@4/LICENSE.txt \
    spirv-tools/LICENSE zstd/LICENSE $x11; do
    [ -f "/opt/homebrew/opt/$notice" ] && cp "/opt/homebrew/opt/$notice" "$APP/Contents/Resources/Licenses/$(dirname "$notice")-$(basename "$notice")"
done
[ ! -f "$FRAMEWORKS/libvulkan_kosmickrisp.dylib" ] || cp "$DRIVER_LICENSE" "$APP/Contents/Resources/Licenses/mesa-license.rst"
cp NOTICE.md "$APP/Contents/Resources/Licenses/notvm-NOTICE.md" 2>/dev/null || true
# The Vulkan loader may come from LunarG's SDK, which installs no licence file: it is Apache-2.0, as SPIRV-Tools is.
if [ -f "$FRAMEWORKS/libvulkan.1.dylib" ]; then
    { echo "The Vulkan loader, https://github.com/KhronosGroup/Vulkan-Loader, is under this licence:"
      echo
      cat /opt/homebrew/opt/spirv-tools/LICENSE; } >"$APP/Contents/Resources/Licenses/vulkan-loader-LICENSE.txt"
fi
for library in "$FRAMEWORKS"/*.dylib; do
    [ -f "$library" ] || continue
    if [ "$IDENTITY" != - ]; then
        timestamped --force --sign "$IDENTITY" --timestamp --options runtime "$library"
    else
        codesign --force --sign - "$library"
    fi
done
if [ -f "$APP/Contents/Helpers/virgl_render_server" ]; then
    sign "" app/Renderer.entitlements "$APP/Contents/Helpers/virgl_render_server"
fi
# The libraries above are signed with the same certificate as the program, which is what library validation asks of
# them. Without a certificate there is no such thing as the same one, so a build for this Mac only is let load them.
HELPER_ENTITLEMENTS=app/Helper.entitlements
if [ "$IDENTITY" = - ]; then
    HELPER_ENTITLEMENTS=build/Helper-this-mac.entitlements
    cp app/Helper.entitlements "$HELPER_ENTITLEMENTS"
    plutil -insert 'com\.apple\.security\.cs\.disable-library-validation' -bool true "$HELPER_ENTITLEMENTS"
fi
sign entitlements.plist "$HELPER_ENTITLEMENTS" "$APP/Contents/Helpers/notvm"
cp target/release/notvm-mac "$APP/Contents/Helpers/notvm-mac"
sign app/mac.entitlements app/mac.entitlements "$APP/Contents/Helpers/notvm-mac"
# The firmware of machines of hardware revision 6 and before, and beside it that of revision 7 and later, which the engine
# takes by itself. None stays from a build before.
for firmware in notvm-efi.fd notvm-efi-7.fd; do
    rm -f "$APP/Contents/Resources/$firmware"
    [ ! -s "artifacts/$firmware" ] || cp "artifacts/$firmware" "$APP/Contents/Resources/$firmware"
done
# Quick Look's preview of an exported machine. swift build makes no app extensions, so it is compiled here: the one
# file of the extension with the app's reader of exports, entered through Foundation. It goes in before the app is
# signed, and is signed with its own entitlements either way, as macOS loads no extension that is not sandboxed.
APPEX=$APP/Contents/PlugIns/NotvmQuickLook.appex
rm -rf "$APPEX"
mkdir -p "$APPEX/Contents/MacOS"
xcrun swiftc -O -swift-version 5 -target arm64-apple-macos26.0 -parse-as-library -application-extension \
    -module-name NotvmQuickLook -Xlinker -e -Xlinker _NSExtensionMain \
    -o "$APPEX/Contents/MacOS/NotvmQuickLook" app/QuickLook/PreviewProvider.swift app/Sources/Notvm/MachinePreview.swift
cp app/QuickLook/Info.plist "$APPEX/Contents/Info.plist"
# It has the app's version, whatever its own file says.
for key in CFBundleShortVersionString CFBundleVersion; do
    plutil -replace "$key" -string "$(plutil -extract "$key" raw app/Info.plist)" "$APPEX/Contents/Info.plist"
done
sign app/QuickLook/QuickLook.entitlements app/QuickLook/QuickLook.entitlements "$APPEX"
sign "" app/App.entitlements "$APP"
echo "built $APP"
# send_to_apple <file>: on a slow line the upload breaks off now and then, which says nothing about the file, so it is begun
# again, every second time without Amazon's faster route. Any other answer, such as Apple refusing the file, counts at once.
send_to_apple() {
    local answer route code
    answer=$(mktemp)
    for attempt in 1 2 3 4 5 6 7 8 9 10; do
        route=--s3-acceleration
        [ $((attempt % 2)) = 0 ] && route=--no-s3-acceleration
        code=0
        xcrun notarytool submit "$1" --keychain-profile "$NOTARY_PROFILE" --wait "$route" > "$answer" 2>&1 || code=$?
        [ "$code" != 0 ] && grep -qE "abortedUpload|deadlineExceeded|HTTPClientError|NSURLErrorDomain" "$answer" || break
        echo "the upload to Apple broke off (try $attempt)"
        sleep 5
    done
    cat "$answer"
    rm -f "$answer"
    return "$code"
}
# notarize <file to send> <what to staple>: Apple's ticket is put on the thing itself, so that a Mac without a network can
# tell that it was notarized. A ticket can take a moment to be there after Apple has accepted, so it is asked for again.
notarize() {
    send_to_apple "$1"
    # Fails unless Apple accepted it.
    for attempt in 1 2 3 4; do
        xcrun stapler staple "$2" && return 0
        sleep 15
    done
    echo "error: Apple's ticket could not be put on $2" >&2
    return 1
}
# `--dmg` also makes a disk image to install from.
if [ -n "$WANT_DMG" ]; then
    # The app by itself first: it is copied out of the image, and leaves the image's ticket behind.
    if [ -n "$NOTARY_PROFILE" ]; then
        rm -f build/notvm.zip
        ditto -c -k --keepParent "$APP" build/notvm.zip
        notarize build/notvm.zip "$APP"
        rm -f build/notvm.zip
    fi
    rm -f build/notvm.dmg
    ./scripts/make-dmg.sh "$APP" build/notvm.dmg
    echo "built build/notvm.dmg"
    if [ "$IDENTITY" != - ]; then
        timestamped --force --sign "$IDENTITY" --timestamp build/notvm.dmg
    fi
    if [ -n "$NOTARY_PROFILE" ]; then
        notarize build/notvm.dmg build/notvm.dmg
        echo "notarized build/notvm.dmg"
    fi
fi
