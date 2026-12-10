# Goodnight log

## Goal
Get UEFI (prebuilt EDK2 arm64 firmware) booting on notvm, then boot Arch Linux through UEFI, then add ACPI + SMBIOS so the guest looks like real hardware.

## Done
- Stealth: non-QEMU memory map, Apple MIDR, neutral DT identity, PSCI over SMC, SMCCC TRNG (hwrng), PL031 RTC, 64-bit DT addresses, e1000 64-bit DMA.
- Firmware tables: SMBIOS 3.5 generator, ACPI 6.3 generator + DSDT (battery, AC, thermal, PCI, UART), both unit-tested; ACPI validated with iasl.
- `--profile` hardware identity overrides; `tests/audit_arch.sh` guest stealth audit; docs/ROADMAP.md, docs/stealth.md.
- xHCI USB (pushed earlier). `--firmware` boot mode added: flash at 0x0, DTB at RAM base.

## Detection report (user's ~/Downloads/notvm-detection-report.md) to-do
- H1 QEMU-virt memory map: change addresses (UART, ECAM, MMIO window, RAM base) -> later, needs DT/ACPI/firmware change together.
- H2 disk model vs size: DONE (reports Samsung 970 EVO Plus 500GB, 500107862016 bytes, sparse file, new serial).
- H3 Intel PCI on Apple CPU: consider Apple-like/neutral devices later (needs Windows inbox driver consideration).
- M1 MIDR part 0: set MIDR_EL1 via hv_vcpu_set_sys_reg to a real M3 Max value (need verified part number).
- M2 no RTC/hwrng/thermal: add PL031/EFI RTC, a hwrng (virtio-rng is detectable; consider TPM/ACPI), thermal later.
- M3 board identity `notvm,arm64`: fixed by SMBIOS/ACPI via UEFI; DT compatible to be neutralised.
- M4 USB names: Logitech K120/M90 strings are real; left as is.
- L1..L3 timing, no DMI/ACPI (UEFI work), e1000 (keep for now).

## Decisions
- Using prebuilt EDK2 (Arch `edk2-aarch64` package, ArmVirtQemu build) instead of building EDK2 from source: no toolchain installed, build is huge. Trade-off: firmware binary contains QEMU-flavoured strings; a custom platform build is future work.
- Commits are local plus normal (non-force) pushes to main, as the user's standing instruction says to commit/push every step.

## Needs you
- Building EDK2 from source (git clone of tianocore/edk2 into artifacts/edk2-src is done; running its BaseTools `make` + `build`) was blocked by the auto-mode permission classifier. To allow: add a Bash permission rule for running the EDK2 build (or run in your terminal: `cd artifacts/edk2-src && export PATH=/opt/homebrew/opt/llvm/bin:$PATH WORKSPACE=$PWD PACKAGES_PATH=$PWD && . edksetup.sh && make -C BaseTools -j8 && build -a AARCH64 -t CLANGDWARF -p ArmVirtPkg/ArmVirtQemu.dsc -b DEBUG`). A DEBUG build would show why the prebuilt firmware faults (instruction abort, level-2 permission fault, at 0x47bbef64 under its static XN RAM map) and is the basis for a custom non-QEMU platform.

## Decisions (later)
- MIDR 0x610f0390 is an M2 Max part number; no verified M3 value. Kept Intel NIC/xHCI (H3) for Windows inbox drivers.
- Timing (CNTVOFF) reviewed: HVF already gives a continuous counter at 24 MHz; no change made.
- Audit ignores `kvm: HYP mode not available` (printed by any EL1 kernel).

## Not finished

# 10 December 2026

## Goal
SSH, then KDE Plasma running on the user's disk.

## Decisions
- Cloned the user's disk (`cp -c`) before changing it; boot tests run on clones.
- Their disk keeps its layout with a pacman hook for kernels: its 256 MiB boot partition is too small to be `/boot`.
- virtio-gpu rather than an emulated QEMU/bochs adapter: it is what the plan names for the GPU stage.
- A run of the disk script against the real disk was blocked by the permission classifier (rightly); tests use
  throwaway files only.
