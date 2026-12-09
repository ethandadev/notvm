# Architecture

```
crates/
  notvm-hv       Hypervisor.framework FFI + safe wrappers (Vm, Vcpu, Gic)
  notvm-core     guest RAM, MMIO bus, device tree, Linux boot loader, vCPU threads + PSCI
  notvm-devices  device models (PL011 UART today; NVMe, PCIe, xHCI, NIC, GPU next)
  notvm-cli      the `notvm` binary
scripts/         fetch-*.sh helpers for guest artifacts (never committed)
tests/           end-to-end smoke tests
docs/            short design notes
```

Flow: `notvm-cli` parses args -> creates the VM and GIC (`notvm-hv`) -> maps RAM and loads the kernel + device tree
(`notvm-core`) -> registers devices on the MMIO bus (`notvm-devices`) -> `Machine::run` starts one thread per vCPU.
A data abort on an unmapped address becomes an MMIO access routed through the bus.
