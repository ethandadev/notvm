#!/bin/sh
# Gather the app's user-facing strings into app/Localizable.xcstrings, the catalog a translation is added to (in
# Xcode, or by hand). The compiler finds them, so none are listed here. Run after changing any.
set -e
cd "$(dirname "$0")/.."
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
# A build of its own, from nothing: an incremental one would only tell of the files it compiled.
swift build --package-path app --scratch-path "$WORK/build" \
    -Xswiftc -emit-localized-strings -Xswiftc -emit-localized-strings-path -Xswiftc "$WORK" >/dev/null
CATALOG=app/Localizable.xcstrings
[ -f "$CATALOG" ] || printf '{\n  "sourceLanguage" : "en",\n  "strings" : {},\n  "version" : "1.0"\n}\n' >"$CATALOG"
set --
for found in "$WORK"/*.stringsdata; do set -- "$@" --stringsdata "$found"; done
xcrun xcstringstool sync "$CATALOG" "$@"
echo "updated $CATALOG"
