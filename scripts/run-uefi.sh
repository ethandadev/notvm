#!/bin/sh
# Boot Arch Linux ARM through UEFI + ACPI from the GPT disk (build the firmware with scripts/build-firmware.sh and
# the disk with scripts/make-uefi-disk.py first). Login: root / root.   Quit: Ctrl-A x
# NOTVM_ARGS adds options, e.g. NOTVM_ARGS="--screenshot /tmp/screen.png".
cd "$(dirname "$0")/.."
exec ./target/release/notvm --firmware artifacts/notvm-efi.fd --disk artifacts/arch-uefi.img \
  --cpus "${CPUS:-4}" --mem "${MEM:-4096}" $NOTVM_ARGS "$@"
