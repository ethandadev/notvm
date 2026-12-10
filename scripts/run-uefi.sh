#!/bin/sh
# Boot Arch Linux ARM through UEFI + ACPI from the GPT disk (build the firmware with scripts/build-firmware.sh and
# the disk with scripts/make-uefi-disk.py first). Login: root / root.   Quit: Ctrl-A x
# SSH from this Mac: ssh -p 2222 alarm@127.0.0.1 (SSH_PORT changes the port).
# NOTVM_ARGS adds options, e.g. NOTVM_ARGS="--screenshot /tmp/screen.png".
# GPU=0 leaves out the virtio-gpu display adapter (needed for a desktop, but recognisably virtual).
cd "$(dirname "$0")/.."
GPU_FLAG=--gpu
[ "${GPU:-1}" = 0 ] && GPU_FLAG=
exec ./target/release/notvm --firmware artifacts/notvm-efi.fd --disk artifacts/arch-uefi.img \
  --cpus "${CPUS:-4}" --mem "${MEM:-4096}" --forward "${SSH_PORT:-2222}:22" $GPU_FLAG $NOTVM_ARGS "$@"
