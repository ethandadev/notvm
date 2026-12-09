#!/bin/sh
# Boot Arch Linux ARM from the NVMe disk image (build it first with scripts/make-arch-disk.sh).
# Login: root / root.   Quit: Ctrl-A x
cd "$(dirname "$0")/.."
exec ./target/release/notvm --kernel artifacts/arch-Image --initrd artifacts/arch-initramfs.img \
  --disk artifacts/arch.img --cpus "${CPUS:-4}" --mem "${MEM:-4096}" \
  --cmdline "console=ttyAMA0 earlycon=pl011,0x201000000 root=/dev/nvme0n1 rw"
