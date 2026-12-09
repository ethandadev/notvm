# Stealth notes

Goal: the guest should look like a real arm64 machine. This is a best-effort target, not a guarantee.

## What the guest sees today

| Area | What we present | Check |
|------|-----------------|-------|
| CPU | Apple MIDR (`0x610f0390`, M2 Max Avalanche); no hypervisor flags | `lscpu` |
| Board | DT model "ARMv8 Workstation"; DMI/ACPI generators use a laptop profile (not yet published: needs UEFI) | `/sys/firmware/devicetree/base/model` |
| Disk | NVMe, "Samsung SSD 970 EVO Plus 500GB", sparse 500 GB | `lsblk`, `nvme id-ctrl` |
| NIC | Intel 82540EM with an Intel OUI MAC | `lspci -nn` |
| USB | xHCI with a Logitech keyboard and mouse | `lsusb` |
| Power/clock | PSCI over SMC, SMCCC TRNG hardware RNG, PL031 RTC | `dmesg`, `/dev/rtc0` |
| Memory map | not QEMU's `virt` layout | `/proc/iomem` |

`./tests/audit_arch.sh` boots Arch and runs [scripts/audit-guest.sh](../scripts/audit-guest.sh) inside it. It fails if the
guest sees "hypervisor", virtio, QEMU/VMware strings, a known virtual MAC OUI, `systemd-detect-virt` output, or lacks
an RTC or hardware RNG.

## Known residual tells

- `kvm: HYP mode not available` in dmesg (any kernel entered at EL1 prints it; also true on real firmware that drops to EL1).
- Timing: every MMIO access is a VM exit, so a precise timing test can see us. The CPU, timer and interrupt controller
  run in hardware or in the kernel (no exits for ticks).
- The MIDR part number is an M2 Max value; the host is an M3 Max, so ID-register feature bits and MIDR disagree slightly.
- Intel NIC/xHCI under an Apple CPU is an unusual pairing (report finding H3).
- DMI/ACPI tables exist as generators but are only visible once a UEFI firmware publishes them.

## Regenerating the DSDT

Edit `crates/notvm-core/acpi/dsdt.asl`, then run `scripts/build-dsdt.sh` (needs `iasl`) and commit the `.aml`.
