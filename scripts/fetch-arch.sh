#!/bin/sh
# Fetch the Arch Linux ARM aarch64 rootfs tarball into artifacts/ (not committed).
set -e
cd "$(dirname "$0")/.."
mkdir -p artifacts
# os.archlinuxarm.org has no valid certificate for its own name, so a mirror of the project that has one is used, over
# HTTPS. The md5 file comes from the same server: it finds a damaged download, not a tampered one; their signature (the
# .sig file beside the tarball) does, for those who check it with gpg.
URL=${ARCH_URL:-https://de3.mirror.archlinuxarm.org/os/ArchLinuxARM-aarch64-latest.tar.gz}
case "$URL" in https://* | file://*) ;; *) echo "fetch-arch.sh: $URL is not an https URL" >&2; exit 1 ;; esac
TAR=artifacts/archlinuxarm.tar.gz
# Under another name until it is whole. Not resumed: "latest" may have become another release.
curl -fL -o "$TAR.part" "$URL"
WANT=$(curl -fsSL "$URL.md5" | awk '{ print $1 }')
if [ "$(md5 -q "$TAR.part")" != "$WANT" ]; then
  echo "the download does not have the published checksum; run this again" >&2
  rm -f "$TAR.part"
  exit 1
fi
mv -f "$TAR.part" "$TAR"
ls -lh artifacts/archlinuxarm.tar.gz
