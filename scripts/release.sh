#!/bin/sh
# From a commit to a release that only has to be published: a clean checkout is built, signed, notarized and checked, the
# last release is updated to it, and the commands that publish it are printed. Nothing is published, tagged or pushed.
#
#   SIGN_IDENTITY=… NOTARY_PROFILE=… scripts/release.sh [--rehearse] [--accept CHECK]... COMMIT
#
#   --rehearse       go on although the notes are a draft, CI has not passed or the version is out already
#   --accept CHECK   go on although CHECK failed, for a difference there is a reason for: notes, ci, version, files,
#                    libraries, entitlements or size. Every other check always stops it.
#
# SIGN_IDENTITY and NOTARY_PROFILE are build-app.sh's. NOTVM_FIRMWARE_7=file gives the firmware of hardware revision 7,
# built from the commit, for the first release that has it: every later one takes the last release's.
# The older firmware is the last release's, or NOTVM_FIRMWARE=file, and always the one with OLDER_FIRMWARE's checksum.
# What comes out is in build/release-<version>. Needs gh, meson, ninja and what build-app.sh needs, and takes some
# twenty-five minutes, the longest part building the Vulkan driver, and some waiting for Apple.
set -eu
REPO=ethandadev/notvm
TAP=ethandadev/homebrew-tap
usage() { sed -n '2,17s/^# \{0,1\}//p' "$0" >&2; exit 2; }
accepted=" "
rehearsal=
commit=
while [ $# -gt 0 ]; do
    case $1 in
        --rehearse) rehearsal=1; accepted="$accepted notes ci version " ;;
        --accept) [ $# -ge 2 ] || usage; accepted="$accepted $2 "; shift ;;
        -*) usage ;;
        *) [ -z "$commit" ] || usage; commit=$1 ;;
    esac
    shift
done
[ -n "$commit" ] || usage
[ -n "${SIGN_IDENTITY:-}" ] && [ -n "${NOTARY_PROFILE:-}" ] || { echo "set SIGN_IDENTITY and NOTARY_PROFILE" >&2; exit 2; }
cd "$(dirname "$0")/.."
ROOT=$(pwd)

# MARK: Saying how it goes

started=$(date +%s)
notready=
step() { printf '\n[%3ds] %s\n' $(($(date +%s) - started)) "$1"; }
ok() { echo "  ok: $1"; }
stop() { echo "  STOPPED: $1" >&2; exit 1; }
# soft <check> <what is wrong>: stops, unless that check's failure has been accepted.
soft() {
    case $accepted in
        *" $1 "*) echo "  ACCEPTED ($1): $2"; notready="$notready
#   $1: $2" ;;
        *) stop "$2 (--accept $1, if there is a reason for it)" ;;
    esac
}
# logged <name> <command>...: what it says goes to a file, and is shown only if it fails.
logged() {
    log=$OUT/$1.log
    shift
    "$@" >"$log" 2>&1 || { tail -40 "$log" >&2; stop "$1 failed; all it said is in $log"; }
}
# GitHub does not always answer the first time.
again() {
    for attempt in 1 2 3 4; do
        "$@" && return 0
        sleep 5
    done
    return 1
}
mounts=
attach() {
    mkdir -p "$2"
    hdiutil attach -quiet -readonly -nobrowse -noautoopen -mountpoint "$2" "$1"
    mounts="$mounts $2"
}
finish() {
    status=$?
    trap - EXIT
    for mount in $mounts; do hdiutil detach -quiet "$mount" || hdiutil detach -quiet -force "$mount" || true; done
    if [ $status -eq 0 ]; then rm -rf "$WORK"; else echo "not finished; what there is of it is in $WORK" >&2; fi
    exit $status
}

# MARK: Is this commit one to release

step "The commit"
again git fetch --quiet --tags origin main || stop "GitHub could not be reached"
commit=$(git rev-parse --verify --quiet "$commit^{commit}") || stop "there is no such commit"
short=$(git rev-parse --short=12 "$commit")
git merge-base --is-ancestor "$commit" origin/main || stop "$short is not on origin/main"
ok "$short is on origin/main: $(git show --no-patch --format=%s "$commit")"
version=$(git show "$commit:Cargo.toml" | awk -F'"' '/^\[workspace.package\]/ { on = 1 } on && /^version/ { print $2; exit }')
echo "$version" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$' || stop "Cargo.toml's version is '$version', which the updater cannot read"
tag=v$version
# A path that names nobody, because a build puts it into the programs.
WORK=$(mktemp -d "${NOTVM_RELEASE_TMP:-/private/tmp}/notvm-release.XXXXXX")
trap finish EXIT
trap 'exit 130' INT
trap 'exit 143' TERM HUP
SRC=$WORK/notvm
git clone --quiet --local --no-checkout "$ROOT" "$SRC"
git -C "$SRC" checkout --quiet --detach "$commit"
for key in CFBundleShortVersionString CFBundleVersion; do
    [ "$(plutil -extract $key raw "$SRC/app/Info.plist")" = "$version" ] || stop "$key in app/Info.plist is not $version"
done
awk '/^name = "notvm/ { getline; print $3 }' "$SRC/Cargo.lock" | grep -qvx "\"$version\"" && stop "Cargo.lock has another version"
ok "it is $version in Cargo.toml, Cargo.lock and Info.plist"

again gh api "repos/$REPO/releases/latest" >"$WORK/latest.json" || stop "GitHub did not say which release is the last"
last=$(plutil -extract tag_name raw "$WORK/latest.json")
if [ "$(printf '%s\n%s\n' "${last#v}" "$version" | sort -V | tail -1)" != "$version" ] || [ "$last" = "$tag" ]; then
    soft version "the last release is $last, which this does not come after"
fi
if [ -n "$(again git ls-remote origin "refs/tags/$tag")" ]; then soft version "the tag $tag is there already"; fi
ok "the last release is $last"

NOTES=$SRC/docs/releases/$version.md
[ -s "$NOTES" ] || stop "there are no notes in docs/releases/$version.md"
[ "$(wc -m <"$NOTES")" -le 125000 ] || stop "GitHub takes no more than 125000 characters of notes"
open=$(grep -nE 'TO CONFIRM|TO FILL IN|^Draft' "$NOTES" | cut -d: -f1 | tr '\n' ' ')
if [ -n "$open" ]; then soft notes "docs/releases/$version.md is still a draft, at lines ${open% }"; else ok "the notes are finished"; fi
passed=$(again gh run list --repo "$REPO" --workflow CI --commit "$commit" --json conclusion --jq '.[].conclusion') || passed=unknown
case $passed in
    *success*) ok "CI passed" ;;
    *) soft ci "CI has not passed for $short (it says: ${passed:-nothing yet})" ;;
esac

# Only now, so that a commit turned down leaves what an earlier one made.
OUT=$ROOT/build/release-$version
rm -rf "$OUT"
mkdir -p "$OUT"

step "This Mac"
security find-identity -v -p codesigning | grep -qF "$SIGN_IDENTITY" || stop "the keychain does not have SIGN_IDENTITY"
xcrun notarytool history --keychain-profile "$NOTARY_PROFILE" >/dev/null 2>&1 || stop "notarytool cannot use NOTARY_PROFILE"
[ "$(df -g "$WORK" | awk 'NR == 2 { print $4 }')" -ge 10 ] || stop "there is less than 10 GB free"
{
    echo "notvm $version, $commit"
    sw_vers
    xcodebuild -version
    swift --version 2>/dev/null
    rustc --version
    brew list --versions libtpms libusb libepoxy vulkan-loader openssl@4 spirv-tools zstd meson ninja llvm libclc \
        spirv-llvm-translator glslang vulkan-headers bison 2>/dev/null || true
} >"$OUT/built-with.txt"
ok "it can sign and notarize; what it builds with is in built-with.txt"

# MARK: Building

step "The last release"
(cd "$WORK" && again gh release download "$last" --repo "$REPO" --pattern "notvm-${last#v}.dmg" --clobber) ||
    stop "$last could not be downloaded"
attach "$WORK/notvm-${last#v}.dmg" "$WORK/last-image"
ditto "$WORK/last-image/notvm.app" "$WORK/last.app"
LAST=$WORK/last.app
team=$(codesign -dv "$LAST" 2>&1 | sed -n 's/^TeamIdentifier=//p')
ok "$last is signed by the team $team"

step "The firmware, the renderer and the Vulkan driver"
mkdir -p "$SRC/artifacts"
# The older firmware is the one that machines of hardware revision 6 and before may have sealed a key to: 1.2.1's,
# for good. The newer one (hardware revision 7) was built from the source once, and is as fixed. Their checksums are in
# scripts/release-checks.sh.
. "$SRC/scripts/release-checks.sh"
if [ -n "${NOTVM_FIRMWARE:-}" ]; then
    cp "$NOTVM_FIRMWARE" "$SRC/artifacts/notvm-efi.fd"
    ok "the firmware is $NOTVM_FIRMWARE"
else
    cp "$LAST/Contents/Resources/notvm-efi.fd" "$SRC/artifacts/notvm-efi.fd"
    ok "the firmware is the one that $last has"
fi
is_firmware "$SRC/artifacts/notvm-efi.fd" "$OLDER_FIRMWARE" ||
    stop "that is not the firmware that the machines of hardware revision 6 and older have ($OLDER_FIRMWARE)"
if [ -f "$LAST/Contents/Resources/notvm-efi-7.fd" ]; then
    cp "$LAST/Contents/Resources/notvm-efi-7.fd" "$SRC/artifacts/notvm-efi-7.fd"
    ok "the firmware of hardware revision 7 is the one that $last has"
    git diff --quiet "$last" "$commit" -- firmware ':!firmware/NotvmX64' ||
        echo "  its source has changed since $last: that is for machines of a newer revision, and a file of their own"
elif [ -n "${NOTVM_FIRMWARE_7:-}" ]; then
    cp "$NOTVM_FIRMWARE_7" "$SRC/artifacts/notvm-efi-7.fd"
    ok "the firmware of hardware revision 7 is $NOTVM_FIRMWARE_7"
else
    stop "build the firmware of hardware revision 7 (docs/firmware.md) and name it with NOTVM_FIRMWARE_7"
fi
is_firmware "$SRC/artifacts/notvm-efi-7.fd" "$FIRMWARE_7" ||
    stop "that is not the firmware of hardware revision 7 ($FIRMWARE_7)"
# Always from the commit's own patches: there is no telling by dates which patches an older build has.
mkdir -p "$SRC/build"
for archive in "$ROOT"/build/virglrenderer-*.tar.bz2; do [ ! -f "$archive" ] || cp "$archive" "$SRC/build/"; done
logged virgl "$SRC/scripts/build-virgl.sh"
cp "$SRC"/build/virglrenderer-*.tar.bz2 "$ROOT/build/"
ok "virglrenderer is built from the $(ls "$SRC"/patches/virglrenderer/*.patch | wc -l | tr -d ' ') patches of $short"

mkdir -p "$SRC/build/kosmickrisp" "$ROOT/build/kosmickrisp"
# The source that was fetched once is kept; the script checks it each time.
for archive in "$ROOT"/build/kosmickrisp/mesa-*.tar.xz; do [ ! -f "$archive" ] || cp "$archive" "$SRC/build/kosmickrisp/"; done
logged kosmickrisp "$SRC/scripts/build-kosmickrisp.sh"
cp "$SRC"/build/kosmickrisp/mesa-*.tar.xz "$ROOT/build/kosmickrisp/"
ok "the Vulkan driver is built from the $(ls "$SRC"/patches/mesa-kosmickrisp/*.patch | wc -l | tr -d ' ') patches of $short"

step "The app: building, signing, and waiting for Apple twice"
export SIGN_IDENTITY NOTARY_PROFILE
# The names of the folders of whoever builds it are nobody's business.
export RUSTFLAGS="--remap-path-prefix=$SRC=/notvm --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo"
logged build-app "$SRC/scripts/build-app.sh" --dmg
unset RUSTFLAGS
[ -z "$(git -C "$SRC" status --porcelain --untracked-files=no)" ] || stop "building changed files that git tracks"
if grep -E '^warning: ' "$OUT/build-app.log" | grep -vE '^warning: (unused|variable)' | grep -E 'missing|no Vulkan|older than|App Intents'; then
    stop "the app was built without something (above)"
fi
# The name that the updater looks for.
DMG=$OUT/notvm-$version.dmg
mv "$SRC/build/notvm.dmg" "$DMG"
ok "$DMG"

# MARK: Checking it, as it will come to somebody

step "The disk image"
codesign --verify --strict "$DMG" || stop "the image's signature does not hold"
xcrun stapler validate -q "$DMG" || stop "the image has no ticket from Apple"
spctl --assess --type open --context context:primary-signature "$DMG" || stop "Gatekeeper refuses the image"
hdiutil verify -quiet "$DMG" || stop "the image is damaged"
attach "$DMG" "$WORK/image"
found=$(cd "$WORK/image" && ls -A | LC_ALL=C sort | tr '\n' ' ')
[ "$found" = ".DS_Store .VolumeIcon.icns .background Applications notvm.app " ] || stop "the image holds: $found"
[ "$(readlink "$WORK/image/Applications")" = /Applications ] || stop "the image's Applications points elsewhere"
ok "signed, notarized, stapled, whole; notvm.app is at its top level"

step "The app"
APP=$WORK/downloaded/notvm.app
mkdir "$WORK/downloaded"
ditto "$WORK/image/notvm.app" "$APP"
xattr -w com.apple.quarantine "0083;$(printf %x "$started");Safari;" "$APP"
codesign --verify --deep --strict "$APP" || stop "the app's signature does not hold"
codesign --verify -R=notarized --check-notarization "$APP" || stop "the app is not notarized"
xcrun stapler validate -q "$APP" || stop "the app has no ticket of its own"
spctl --assess --type execute "$APP" || stop "Gatekeeper refuses the app"
ok "a downloaded copy passes codesign, stapler and Gatekeeper"

info() { plutil -extract "$1" raw "$APP/Contents/Info.plist"; }
[ "$(info CFBundleIdentifier)" = "$(plutil -extract CFBundleIdentifier raw "$LAST/Contents/Info.plist")" ] || stop "it has another identifier"
[ "$(info CFBundleShortVersionString)" = "$version" ] || stop "Info.plist has another version"
[ "$(info NotvmCommit)" = "$short" ] || stop "Info.plist names another commit"
if info NotvmRoot >/dev/null 2>&1; then stop "Info.plist names the checkout"; fi
# Run from the image: once something of a copy has run, macOS does not let this script change or remove that copy.
said=$("$WORK/image/notvm.app/Contents/Helpers/notvm" --version)
[ "$said" = "notvm $version ($short)" ] || stop "notvm says it is '$said'"
ok "it says $version ($short) in Info.plist and in notvm --version"

minimum=$(info LSMinimumSystemVersion)
entitlements() { codesign -d --entitlements - --xml "$1" 2>/dev/null | plutil -convert xml1 -o - - 2>/dev/null || echo none; }
(cd "$APP" && find . -type f) | LC_ALL=C sort >"$WORK/files"
(cd "$LAST" && find . -type f) | LC_ALL=C sort >"$WORK/last-files"
programs=0
while read -r file; do
    file -b "$APP/$file" | grep -q '^Mach-O' || continue
    programs=$((programs + 1))
    [ "$(lipo -archs "$APP/$file")" = arm64 ] || stop "$file is not arm64 alone"
    codesign --verify --strict "$APP/$file" || stop "$file's signature does not hold"
    codesign -dvv "$APP/$file" >"$WORK/signature" 2>&1
    grep -qx "TeamIdentifier=$team" "$WORK/signature" || stop "$file is not signed by $team"
    grep -q '^Authority=Developer ID Application' "$WORK/signature" || stop "$file is not signed with a Developer ID"
    grep -q '^CodeDirectory.*(runtime)' "$WORK/signature" || stop "$file does not have the hardened runtime"
    grep -q '^Timestamp=' "$WORK/signature" || stop "$file's signature has no timestamp"
    needs=$(vtool -show-build "$APP/$file" | awk '$1 == "minos" { print $2 }')
    [ "$(printf '%s\n%s\n' "$needs" "$minimum" | sort -V | tail -1)" = "$minimum" ] || stop "$file needs macOS $needs, the app says $minimum"
    # What it loads, and where it looks: in the app or the system.
    otool -l "$APP/$file" | awk '/cmd LC_(LOAD|LOAD_WEAK|REEXPORT|LAZY_LOAD)_DYLIB$/ { on = 1 } /cmd LC_RPATH$/ { on = 1 }
        on && ($1 == "name" || $1 == "path") { print $1, $2; on = 0 }' >"$WORK/loads"
    while read -r kind path; do
        case $kind:$path in
            *:/usr/lib/* | *:/System/* | name:@rpath/libswift* | path:@loader_path*) ;;
            name:@loader_path/*) [ -e "$(dirname "$APP/$file")/${path#@loader_path/}" ] || stop "$file loads $path, which is not there" ;;
            *) stop "$file loads or looks in $path" ;;
        esac
    done <"$WORK/loads"
    if [ -f "$LAST/$file" ]; then
        entitlements "$APP/$file" >"$WORK/entitled"
        entitlements "$LAST/$file" | diff - "$WORK/entitled" || soft entitlements "$file has other entitlements than in $last"
    fi
done <"$WORK/files"
[ $programs -gt 0 ] || stop "there is no program in it"
ok "$programs programs and libraries: arm64, signed by $team, hardened, for macOS $minimum, loading nothing from elsewhere"
# As on a Mac without Homebrew: every library with all that it loads.
sandbox-exec -p '(version 1)(allow default)(deny file-read* (subpath "/opt/homebrew") (subpath "/usr/local"))' \
    "$(xcrun -f python3)" -I -c 'import ctypes, sys; [ctypes.CDLL(p) for p in sys.argv[1:]]' "$WORK"/image/notvm.app/Contents/Frameworks/*.dylib ||
    stop "a library does not load without Homebrew"
ok "its libraries load with Homebrew out of reach"
# The older firmware has a path of the Mac that built it, which is out already.
named=$(LC_ALL=C grep -rlaF -e "$HOME/" -e "$(id -un)" -e "$(git config user.email || echo "$HOME/")" "$APP" "$WORK/image/.DS_Store" |
    while read -r file; do
        cmp -s "$file" "$LAST/Contents/Resources/notvm-efi.fd" || echo "${file#"$WORK/"}"
    done)
[ -z "$named" ] || stop "these name whoever built it: $named"
ok "nothing in it names whoever built it, but for the older firmware"

gone=$(LC_ALL=C comm -13 "$WORK/files" "$WORK/last-files" | tr '\n' ' ')
[ -z "$gone" ] || soft files "$last had these too: $gone"
new=$(LC_ALL=C comm -23 "$WORK/files" "$WORK/last-files" | grep '/Frameworks/' | tr '\n' ' ') || true
[ -z "$new" ] || soft libraries "these are new, and need a licence in the app and in NOTICE.md: $new"
resources=$APP/Contents/Resources
cmp -s "$resources/Film.mp4" "$SRC/app/Resources/Film.mp4" || stop "the film is not the commit's"
cmp -s "$resources/notvm-efi.fd" "$SRC/artifacts/notvm-efi.fd" || stop "the firmware is not the one put in"
cmp -s "$resources/notvm-efi-7.fd" "$SRC/artifacts/notvm-efi-7.fd" || stop "the newer firmware is not the one put in"
cmp -s "$resources/Licenses/notvm-NOTICE.md" "$SRC/NOTICE.md" || stop "NOTICE.md is not the commit's"
# Nothing, as long as the catalog has English alone: that is what is in the program.
mkdir "$WORK/strings"
xcrun xcstringstool compile "$SRC/app/Localizable.xcstrings" --output-directory "$WORK/strings"
(cd "$WORK/strings" && find . -type f) >"$WORK/translations"
while read -r file; do [ -s "$resources/$file" ] || stop "the translation $file is missing"; done <"$WORK/translations"
actions=$(plutil -extract actions raw "$resources/Metadata.appintents/extract.actionsdata" | wc -l | tr -d ' ')
[ "$actions" -gt 0 ] || stop "Shortcuts would see no actions"
[ -f "$resources/vulkan/kosmickrisp.json" ] || stop "there is no Vulkan driver"
ok "all that $last had is in it, with the film, every translation there is, firmware, licences, Vulkan and $actions actions for Shortcuts"
bytes=$(stat -f %z "$DMG")
before=$(stat -f %z "$WORK/notvm-${last#v}.dmg")
percent=$((bytes * 100 / before))
if [ $percent -gt 150 ] || [ $percent -lt 70 ]; then soft size "the image is $percent% of $last's size"; fi
ok "$((bytes / 1000000)) MB, $percent% of $last"
ditto "$WORK/image/notvm.app" "$OUT/notvm.app"
echo "$commit" >"$OUT/commit.txt"

# MARK: The update

step "Updating $last to it, by the updater of $last"
sum=$(shasum -a 256 "$DMG" | cut -d' ' -f1)
echo "$sum  notvm-$version.dmg" >"$DMG.sha256"
# What GitHub says of the last release, as it will say it of this one.
python3 -I - "$WORK/latest.json" "$DMG" "$sum" "$NOTES" "$REPO" "$version" >"$WORK/answer.json" <<'PYTHON'
import json, os, sys
latest, image, digest, notes, repository, version = sys.argv[1:]
release = json.load(open(latest))
page, tag, name = f"https://github.com/{repository}/releases", f"v{version}", os.path.basename(image)
asset = next(a for a in release["assets"] if a["name"].endswith(".dmg"))
asset.update(name=name, size=os.path.getsize(image), digest=f"sha256:{digest}",
             browser_download_url=f"{page}/download/{tag}/{name}")
release.update(tag_name=tag, name=f"notvm {version}", body=open(notes).read(), html_url=f"{page}/tag/{tag}",
               assets=[asset])
json.dump(release, sys.stdout)
PYTHON
git clone --quiet --local --no-checkout "$ROOT" "$WORK/last-source"
git -C "$WORK/last-source" checkout --quiet --detach "$last"
cp "$SRC/app/Tests/NotvmTests/UpdateFromLastReleaseTests.swift" "$WORK/last-source/app/Tests/NotvmTests/"
logged update env NOTVM_UPDATE_FROM="$LAST" NOTVM_UPDATE_TO="$DMG" NOTVM_UPDATE_ANSWER="$WORK/answer.json" \
    swift test --package-path "$WORK/last-source/app" --filter theLastReleaseUpdatesToTheNextOne
grep -q 'theLastReleaseUpdatesToTheNextOne() passed' "$OUT/update.log" || stop "the test of the update did not run"
ok "it finds, downloads, accepts and installs it, and not while a machine runs"

# MARK: Homebrew

step "The Homebrew cask"
mkdir -p "$WORK/tap/a/Casks" "$WORK/tap/b/Casks"
again gh api "repos/$TAP/contents/Casks/notvm.rb" -H 'Accept: application/vnd.github.raw' >"$WORK/tap/a/Casks/notvm.rb" ||
    stop "the cask could not be read"
sed -e "s/^  version \".*\"/  version \"$version\"/" -e "s/^  sha256 \".*\"/  sha256 \"$sum\"/" \
    "$WORK/tap/a/Casks/notvm.rb" >"$WORK/tap/b/Casks/notvm.rb"
grep -qx "  version \"$version\"" "$WORK/tap/b/Casks/notvm.rb" && grep -qx "  sha256 \"$sum\"" "$WORK/tap/b/Casks/notvm.rb" ||
    stop "the cask is not written as it was"
PATCH=$OUT/homebrew-cask.patch
(cd "$WORK/tap" && diff -u a/Casks/notvm.rb b/Casks/notvm.rb | sed -E 's/^((---|\+\+\+) [^[:space:]]+).*/\1/') >"$PATCH" || true
(cd "$WORK/tap/a" && git apply --check "$PATCH") || stop "the cask's patch does not apply"
HOMEBREW_NO_AUTO_UPDATE=1 logged cask brew style "$WORK/tap/b/Casks/notvm.rb"
ok "$PATCH, and brew style has nothing against it"

# MARK: What is left to do by hand

cp "$NOTES" "$OUT/notes.md"
{
    echo "# Publish notvm $version ($short). Run these one at a time, in the checkout."
    if [ -n "$notready$rehearsal" ]; then echo "# NOT READY TO PUBLISH. This was a rehearsal, or something was let pass:$notready"; fi
    cat <<COMMANDS
git tag -a $tag $commit -m "notvm $version"
git push origin $tag
gh release create $tag "$DMG" --repo $REPO --verify-tag --latest \\
    --title "notvm $version" --notes-file "$OUT/notes.md"

# What people now get is this image: the line has to end in OK.
curl -fsSL https://github.com/$REPO/releases/latest/download/notvm-$version.dmg | shasum -a 256 | grep $sum && echo OK

# Homebrew, only after that.
tap=\$(mktemp -d) && git clone https://github.com/$TAP "\$tap"
git -C "\$tap" apply "$PATCH" && git -C "\$tap" commit -am "notvm $version" && git -C "\$tap" push
COMMANDS
} >"$OUT/publish.txt"
step "Done. The image's sha256 is $sum"
echo
cat "$OUT/publish.txt"
