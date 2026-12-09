# Architecture

```
crates/
  notvm-hv       Hypervisor.framework FFI + safe wrappers (Vm, Vcpu, Gic)
  notvm-core     guest RAM, MMIO bus, device tree, Linux boot loader, vCPU threads, PSCI/SMCCC (over SMC),
                 ACPI + SMBIOS table generators, hardware profile
  notvm-devices  device models (PL011 UART, PL031 RTC, PCIe host, NVMe, e1000 NIC + NAT, xHCI USB; GPU next)
  notvm-cli      the `notvm` binary
scripts/         fetch-*.sh helpers for guest artifacts (never committed)
tests/           end-to-end smoke tests
docs/            short design notes
```

Flow: `notvm-cli` parses args -> creates the VM and GIC (`notvm-hv`) -> maps RAM and loads the kernel + device tree
(`notvm-core`) -> registers devices on the MMIO bus (`notvm-devices`) -> `Machine::run` starts one thread per vCPU.
A data abort on an unmapped address becomes an MMIO access routed through the bus.

## Guest-visible machine

Fixed memory map (see `crates/notvm-core/src/boot.rs`), deliberately unlike QEMU's `virt`:

| Region | Address |
|--------|---------|
| GICv3 distributor / redistributors | `0x2_0000_0000` / `0x2_0010_0000` |
| PL011 UART / PL031 RTC | `0x2_0100_0000` / `0x2_0101_0000` |
| PCIe I/O window | `0x2_0200_0000` |
| PCIe ECAM | `0x2_8000_0000` |
| PCI memory window | `0xa000_0000` (1 GiB) |
| RAM | `0x8_0000_0000` |

PSCI uses the SMC conduit like real firmware, SMCCC advertises a TRNG (the guest sees a hardware RNG), and the
core reports an Apple MIDR. DMI strings, disk identity and the NIC MAC come from one `HardwareProfile`.
