#!/bin/sh
# Fetch Alpine aarch64 netboot kernel + initramfs into artifacts/ (not committed), from the netboot tarball that
# Alpine's own checksum file (latest-releases.yaml) lists, checked against the sha256 it gives. The tarball is large
# (about 450 MB, modloops included); the two files are taken out of it and the rest is thrown away.
set -e
cd "$(dirname "$0")/.."
B=${ALPINE_BASE:-https://dl-cdn.alpinelinux.org/alpine/latest-stable/releases/aarch64}
case "$B" in https://* | file://*) ;; *) echo "fetch-alpine.sh: $B is not an https URL" >&2; exit 1 ;; esac
mkdir -p artifacts
if [ ! -f artifacts/vmlinuz-virt ] || [ ! -f artifacts/initramfs-virt ]; then
  YAML=artifacts/latest-releases.yaml.part
  curl -fsSL -o "$YAML" "$B/latest-releases.yaml"
  # The entry whose flavor is alpine-netboot: its file name and sha256.
  FIELDS=$(awk '
    /^-$/ { if (flavor == "alpine-netboot" && file != "" && sum != "") { print file, sum; exit } file = ""; sum = ""; flavor = "" }
    $1 == "flavor:" { flavor = $2 }
    $1 == "file:" { file = $2 }
    $1 == "sha256:" { sum = $2 }
    END { if (flavor == "alpine-netboot" && file != "" && sum != "") print file, sum }
  ' "$YAML" | head -n 1)
  rm -f "$YAML"
  FILE=${FIELDS%% *}
  WANT=${FIELDS#* }
  case "$FILE" in alpine-netboot-*-aarch64.tar.gz) ;; *) echo "no netboot tarball in Alpine's latest-releases.yaml" >&2; exit 1 ;; esac
  case "$WANT" in *[!0-9a-f]* | "") echo "no sha256 for $FILE in Alpine's latest-releases.yaml" >&2; exit 1 ;; esac
  [ "${#WANT}" -eq 64 ] || { echo "the sha256 of $FILE is not one" >&2; exit 1; }
  TAR=artifacts/$FILE.part
  # Under another name until it is whole and checked, so that half a download is not taken for one.
  curl -fL -o "$TAR" "$B/$FILE"
  HAVE=$(shasum -a 256 "$TAR" | awk '{ print $1 }')
  if [ "$HAVE" != "$WANT" ]; then
    echo "$FILE: sha256 $HAVE is not the $WANT Alpine publishes; not used" >&2
    rm -f "$TAR"
    exit 1
  fi
  OUT=$(mktemp -d artifacts/alpine-netboot.XXXXXX)
  tar -xzf "$TAR" -C "$OUT" --include='*vmlinuz-virt' --include='*initramfs-virt'
  rm -f "$TAR"
  for f in vmlinuz-virt initramfs-virt; do
    found=$(find "$OUT" -name "$f" -type f | head -n 1)
    [ -n "$found" ] || { echo "$FILE has no $f" >&2; rm -rf "$OUT"; exit 1; }
    mv -f "$found" "artifacts/$f"
  done
  rm -rf "$OUT"
  echo "checked $FILE against its published sha256"
fi
ls -lh artifacts

# vmlinuz is an EFI zboot image; unwrap the gzip'd arm64 Image (payload offset/size at bytes 8/12).
if [ ! -f artifacts/Image ]; then
  OFF=$(od -An -t u4 -j 8 -N 4 artifacts/vmlinuz-virt | tr -d ' ')
  SZ=$(od -An -t u4 -j 12 -N 4 artifacts/vmlinuz-virt | tr -d ' ')
  dd if=artifacts/vmlinuz-virt bs=1 skip="$OFF" count="$SZ" 2>/dev/null | gunzip > artifacts/Image.part
  mv artifacts/Image.part artifacts/Image
  echo "extracted artifacts/Image"
fi
