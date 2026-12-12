#!/bin/sh
# Fetch the Arch Linux ARM aarch64 rootfs tarball into artifacts/ (not committed).
set -e
cd "$(dirname "$0")/.."
mkdir -p artifacts
# Arch Linux ARM's server has no HTTPS. The checksum finds a damaged download, not one that was tampered with on the
# way; their signature (the .sig file beside the tarball) does, for those who check it with gpg.
URL=http://os.archlinuxarm.org/os/ArchLinuxARM-aarch64-latest.tar.gz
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
