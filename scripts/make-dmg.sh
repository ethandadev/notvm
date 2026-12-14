#!/bin/sh
# Make the disk image to install the app from: a window with the app, an arrow and Applications to drag it into.
#
#   scripts/make-dmg.sh <app> <out.dmg>
#
# The image is not signed or notarized here; scripts/build-app.sh does that. Nothing is opened or shown while it is made,
# and it can be made while another volume of the same name is mounted.
set -eu
if [ $# -ne 2 ]; then
    echo "usage: make-dmg.sh <app> <out.dmg>" >&2
    exit 2
fi
app=${1%/}
out=$2
scripts=$(cd "$(dirname "$0")" && pwd)
name=$(basename "$app")
icon=$app/Contents/Resources/AppIcon.icns
[ -d "$app" ] || { echo "make-dmg: there is no app at $app" >&2; exit 1; }
[ -f "$icon" ] || { echo "make-dmg: the app has no icon at $icon" >&2; exit 1; }
case $out in
    *.dmg) ;;
    *) echo "make-dmg: the image's name must end in .dmg: $out" >&2; exit 1 ;;
esac

# The window, in points, and where the middle of each icon goes. The picture is drawn to fit these.
width=660
height=420
icon_y=214
app_x=170
applications_x=490
# Where the hidden files go, for someone whose Finder shows them: far below what the window shows.
hidden_y=900

work=$(mktemp -d "${TMPDIR:-/tmp}/notvm-dmg.XXXXXX")
work=$(cd "$work" && pwd -P)
mount=$work/volume

mounted() {
    mount | grep -F " on $mount (" >/dev/null
}
# Something may still be reading the volume just after it was written, so this tries more than once.
detach() {
    for attempt in 1 2 3 4 5 6 7 8; do
        hdiutil detach -quiet "$mount" && return 0
        sleep 1
    done
    hdiutil detach -quiet -force "$mount"
}
cleanup() {
    status=$?
    trap - EXIT
    # A second Ctrl-C must not stop the tidying half way.
    trap '' INT TERM HUP
    if mounted && ! detach; then
        echo "make-dmg: could not detach $mount; it is still mounted" >&2
        exit 1
    fi
    rm -rf "$work"
    exit $status
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM HUP

xcrun swift "$scripts/dmg-background.swift" "$work" $width $height $app_x $applications_x $icon_y

# An image with room to spare, which is taken back once everything is in.
kilobytes=$(($(du -sk "$app" | cut -f1) + 32768))
hdiutil create -quiet -size ${kilobytes}k -fs HFS+ -volname notvm -type UDIF "$work/writable.dmg"
mkdir "$mount"
hdiutil attach -quiet -readwrite -noverify -noautoopen -nobrowse -mountpoint "$mount" "$work/writable.dmg"

ditto "$app" "$mount/$name"
ln -s /Applications "$mount/Applications"
mkdir "$mount/.background"
# tiffutil says what it wrote where errors go, so what it says is shown only if it fails.
said=$(tiffutil -cathidpicheck "$work/background.png" "$work/background@2x.png" \
    -out "$mount/.background/background.tiff" 2>&1) || { echo "$said" >&2; exit 1; }
# The volume's own icon: the file, and the flag on the volume that says to look for it.
cp "$icon" "$mount/.VolumeIcon.icns"
xcrun SetFile -a C "$mount"

python3 "$scripts/dmg-ds-store.py" "$mount" \
    --window $width $height \
    --icon "$name" $app_x $icon_y \
    --icon Applications $applications_x $icon_y \
    --icon .background 100 $hidden_y \
    --icon .VolumeIcon.icns 260 $hidden_y \
    --icon .fseventsd 420 $hidden_y \
    --icon .Trashes 560 $hidden_y \
    --background "$mount/.background/background.tiff"

# Readable by everyone, writable by nobody else, and without what macOS leaves on a volume it has had mounted.
chmod -R go-w "$mount/$name" "$mount/.background" "$mount/.VolumeIcon.icns" "$mount/.DS_Store"
rm -rf "$mount/.fseventsd" "$mount/.Trashes" "$mount/.Spotlight-V100"
sync
detach

# As small as what is on it, then compressed and read-only.
hdiutil resize -quiet -sectors min "$work/writable.dmg"
hdiutil convert -quiet "$work/writable.dmg" -format UDZO -imagekey zlib-level=9 -o "$work/compressed.dmg"
mv -f "$work/compressed.dmg" "$out"
