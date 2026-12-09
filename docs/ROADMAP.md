# Roadmap

Status of notvm, honestly. Items are grouped by stage; `[x]` is done and covered by a test or a verified manual run.

## Stage A: Linux boots
- [x] Hypervisor.framework FFI, vCPU threads, in-kernel GICv3, PSCI
- [x] arm64 Image + DTB + initramfs direct boot, PL011 console
- [x] SMP (4 vCPUs), WFI idle with backoff, exit counters (`--timings`)

## Stage B: Arch Linux, realistic hardware
- [x] PCIe ECAM host, NVMe disk (Samsung identity, sparse 500 GB), Intel e1000 NIC with NAT, xHCI USB keyboard and mouse
- [x] Non-QEMU memory map, Apple core MIDR, neutral board name
- [x] PSCI over SMC, SMCCC TRNG (hardware RNG), PL031 RTC
- [ ] SMBIOS tables (generator written in Rust, handed to firmware)
- [ ] ACPI tables (RSDP/XSDT/FADT/MADT/GTDT/MCFG/SPCR/DSDT)
- [ ] UEFI firmware (custom EDK2 platform using our memory map), pflash variable store
- [ ] ESP/GPT Arch disk with a bootloader

## Stage C: KDE Plasma and fast GPU
- [ ] Display window (Metal layer) and input routing
- [ ] virtio-gpu 3D: blob resources, Venus (Vulkan) to MoltenVK, GL via ANGLE
- [ ] Vsync-paced zero-copy present

## Stage D: Windows 11 ARM
- [ ] TPM 2.0 (CRB), Secure Boot variables
- [ ] Complete ACPI (IORT, battery, thermal, lid)
- [ ] Inbox-driver-only install

## Pro features
- [ ] Own copy-on-write disk format, snapshots, clones
- [ ] TOML config + `notvm` subcommands + control socket
- [ ] GUI shell
- [ ] Opt-in shared folders, ballooning, USB passthrough, audio
- [ ] Benchmarks against Virtualization.framework

## Stealth backlog (see docs/stealth.md)
- [x] H1 memory map, H2 disk identity, M1 MIDR, M2 RTC/RNG, M3 board identity
- [ ] H3 Intel device IDs on an Apple CPU (needs a consistent hardware story)
- [ ] L1 timing, L2 DMI/ACPI via firmware
- [ ] Thermal, battery and fan ACPI devices
