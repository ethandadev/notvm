# Morning summary

## Needs you
1. **EDK2 firmware build.** You said you would run it; `artifacts/edk2-src/Build` does not exist yet, so I could not use it. Command (run in your terminal):
   ```
   cd artifacts/edk2-src && export PATH=/opt/homebrew/opt/llvm/bin:$PATH WORKSPACE=$PWD PACKAGES_PATH=$PWD && . edksetup.sh && make -C BaseTools -j8 && build -a AARCH64 -t CLANGDWARF -p ArmVirtPkg/ArmVirtQemu.dsc -b DEBUG
   ```
   Tell me when it finishes; I will boot it and read the DEBUG output. Recommendation: after that, build a custom platform with our memory map instead of the QEMU-virt layout, because ACPI/SMBIOS (already generated) are only visible to the guest through UEFI (arm64 Linux needs EFI to find ACPI).
2. Nothing else.

## Done (all pushed to `main`; all verified in this session)
- `cargo fmt`, `clippy -D warnings` and `cargo test --workspace` pass (26 unit tests).
- End-to-end tests pass: `tests/boot_linux.sh`, `boot_arch.sh`, `net_arch.sh`, `usb_arch.sh`, new `audit_arch.sh`.
- Stealth fixes from your detection report: disk identity (H2), non-QEMU memory map (H1), Apple MIDR (M1), neutral board name (M3), RTC + hardware RNG (M2: PL031 clock, SMCCC TRNG), PSCI over SMC like real firmware.
- Bugs found and fixed on the way: device tree truncated 64-bit addresses (UART, ECAM, I/O); e1000 now reports a 64-bit bus so its driver uses 64-bit DMA with RAM above 4 GB.
- New generators, unit-tested, not yet visible to a guest: SMBIOS 3.5 (`crates/notvm-core/src/smbios.rs`), ACPI 6.3 RSDP/XSDT/FADT/MADT/GTDT/MCFG/SPCR + DSDT with PCI root, UART, battery, AC adapter, thermal zone (`acpi.rs`, `acpi/dsdt.asl`; every table passes `iasl`).
- `--profile <file>` overrides DMI strings, disk model/serial/size and MAC (`docs/profile.example`).
- `./tests/audit_arch.sh` boots Arch and checks the guest for virtualization tells (result: clean).
- Docs: `docs/ROADMAP.md`, `docs/stealth.md`, architecture memory map, README.

## Decisions I made
- MIDR is an M2 Max value (0x610f0390); I have no verified M3 number. Easy to change in `machine.rs`.
- Kept Intel e1000/xHCI (H3) because Windows has inbox drivers for them.
- Timing (L1): reviewed, no change; HVF already provides a continuous 24 MHz counter.
- The audit ignores `kvm: HYP mode not available` (every EL1-entered kernel prints it).
- Battery/thermal values in the DSDT are static placeholders.
- CI now installs `acpica` so the iasl test runs there (the test skips itself if iasl is missing).

## Not finished
- UEFI boot (blocked on the EDK2 build above), publishing ACPI/SMBIOS to the guest, pflash variable store, ESP/GPT disk with a bootloader.
- H3, L1, thermal readings that change, anything in stages C and D.
- GitHub Actions results not checked (not run locally).

## Files changed
New: `crates/notvm-core/src/{acpi,smbios}.rs`, `crates/notvm-core/acpi/dsdt.{asl,aml}`, `crates/notvm-devices/src/pl031.rs`, `scripts/{audit-guest,build-dsdt}.sh`, `tests/audit_arch.sh`, `docs/{ROADMAP,stealth}.md`, `docs/profile.example`.
Changed: `crates/notvm-core/src/{boot,machine,lib}.rs`, `crates/notvm-hv/src/ffi.rs`, `crates/notvm-devices/src/{e1000,lib}.rs`, `crates/notvm-cli/src/main.rs`, `scripts/run-arch.sh`, `README.md`, `docs/architecture.md`, `.github/workflows/ci.yml`, `GOODNIGHT_LOG.md`, `MORNING_SUMMARY.md`.

## Suggested next step
Run the EDK2 build and tell me; I then boot it with the new memory map patched in.
