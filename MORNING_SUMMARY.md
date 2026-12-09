# Morning summary

## Needs you
1. **Permission to build EDK2 from source.** The auto-mode permission classifier blocked running the EDK2 build (BaseTools `make` and `build`) on the freshly cloned tianocore/edk2 in `artifacts/edk2-src` (already cloned, git-ignored; `iasl` installed via brew). Either add a Bash permission rule or run it in your own terminal:
   ```
   cd artifacts/edk2-src && export PATH=/opt/homebrew/opt/llvm/bin:$PATH WORKSPACE=$PWD PACKAGES_PATH=$PWD && . edksetup.sh && make -C BaseTools -j8 && build -a AARCH64 -t CLANGDWARF -p ArmVirtPkg/ArmVirtQemu.dsc -b DEBUG
   ```
   Why it matters: UEFI/ACPI/SMBIOS (the next stealth step) needs a firmware we control. I recommend a custom platform (not QEMU-virt) built from this tree.
2. Recommendation: stop pursuing the prebuilt Arch `QEMU_EFI.fd`. I tried it: it starts (prints its banner) then takes an instruction-abort permission fault (ESR 0x8600000e at 0x47bbef64) because its static page tables mark RAM non-executable. It is also hard-wired to QEMU's virt layout (RAM at 0x40000000, fw_cfg, flash vars), which is exactly what the detection report (H1) says to get away from. A custom platform build is the right path.

## Done (all pushed to main, all tests pass)
- xHCI USB controller + virtual Logitech keyboard/mouse; Linux enumerates them and receives key presses (`tests/usb_arch.sh`).
- From your detection report:
  - H2 fixed: disk now reports `Samsung SSD 970 EVO Plus 500GB`, serial `S4EVNM0R603821J`, 500107862016 bytes (465.8G in `lsblk`), backed by a sparse file (unwritten blocks read as zeros).
  - H1 fixed: memory map no longer matches QEMU virt. RAM 0x8_0000_0000, GIC 0x2_0000_0000, UART 0x2_0100_0000, PCIe ECAM 0x2_8000_0000, PCI memory window 0xa000_0000, I/O 0x2_0200_0000.
  - M1 fixed: MIDR_EL1 = 0x610f0390 (Apple M2 Max "Avalanche"); `lscpu` now shows `Avalanche-M2-Max`.
  - M3 fixed: device-tree identity is now `generic,armv8-workstation` / "ARMv8 Workstation" instead of `notvm,arm64`.
- Fixed bugs this exposed: DT addresses were truncated to 32 bits (UART, ECAM, I/O range); the e1000 now reports PCI-X 64-bit so its driver uses 64-bit DMA with RAM above 4 GB.
- `--firmware` boot mode, MMIO tracing (`NOTVM_TRACE_MMIO=1`) and an EL1 fault dump for firmware debugging.

## Decisions I made
- MIDR part 0x039 (M2 Max) taken from Linux's cputype.h list; your host is an M3 Max, so ID-register feature bits and MIDR are slightly inconsistent. Easy to change in `crates/notvm-core/src/machine.rs`. I did not verify an M3 part number.
- Kept the Intel e1000/xHCI (H3) and the Logitech USB names (M4; those are real product strings). Replacing Intel devices needs Windows-inbox-driver thought, deferred.
- Kept the e1000 STATUS register PCI-X flag (a believable 82540EM mode) rather than lowering the memory base below 4 GB.
- Pushed with normal (non-force) pushes to main, per your standing "commit and push every step" instruction.

## Not finished
- UEFI + ACPI + SMBIOS (blocked on item 1).
- M2 (no RTC/hwrng/thermal), L1 timing, moving PSCI to SMC conduit, `--firmware` mode currently assumes QEMU layout and will not work with the new memory map until a custom firmware exists.

## Files changed
`crates/notvm-core/src/{boot,machine}.rs`, `crates/notvm-hv/src/{ffi,lib}.rs`, `crates/notvm-devices/src/{nvme,e1000}.rs`, `crates/notvm-devices/src/xhci/{mod,usb}.rs` (new), `crates/notvm-cli/src/main.rs`, `scripts/run-arch.sh`, `tests/usb_arch.sh` (new), `GOODNIGHT_LOG.md` (new), `MORNING_SUMMARY.md` (new).

## Suggested next step
Run the EDK2 build command above (or grant permission), then I build a custom ArmVirt-style platform with our memory map, no fw_cfg, and our own ACPI/SMBIOS tables.
