# Architecture

```
crates/
  notvm-hv       Hypervisor.framework FFI + safe wrappers (Vm, Vcpu, Gic)
  notvm-core     guest RAM, MMIO bus, device tree, Linux boot loader, vCPU threads, PSCI/SMCCC (over SMC),
                 ACPI + SMBIOS table generators, hardware profile
  notvm-devices  device models (PL011 UART, PL031 RTC, PCIe host, NVMe with MSI-X, e1000 NIC or USB CDC-NCM adapter,
                 xHCI USB, virtio-gpu, sound, TPM, shared folder, balloon)
  notvm-net      the NAT, and the services it offers the guest (clipboard and file helper, printing, web share)
  notvm-display  the native window that shows the guest framebuffer
  notvm-cli      the `notvm` binary (and the supervisor that restarts it on guest reboot)
app/             the SwiftUI app for macOS, which runs `notvm`
firmware/        EDK2 platform, libraries and the table-installing driver
scripts/         fetch, build and run helpers (guest artifacts are never committed)
tests/           end-to-end smoke tests
docs/            short design notes
```

Flow: `notvm-cli` parses args -> creates the VM and GIC (`notvm-hv`) -> maps RAM and loads the kernel + device tree
(`notvm-core`) -> registers devices on the MMIO bus (`notvm-devices`) -> `Machine::run` starts one thread per vCPU.
A data abort on an unmapped address becomes an MMIO access routed through the bus.
With `--firmware`, the UEFI image is loaded instead of a kernel, along with the ACPI and SMBIOS table pack
([firmware.md](firmware.md)).

## Display and input

`--screen` maps a framebuffer at `0x7_0000_0000` (`fb.rs`), outside RAM like a graphics adapter's memory. The device
tree describes it, which is enough for Linux (`simplefb`) and for our firmware's `NotvmDisplayDxe` (UEFI graphics
output, which Linux then drives with `efifb`). `notvm-display` copies it to a window and turns key and pointer events
into USB HID reports for the xHCI keyboard and mouse.

With `--gpu` there is a virtio-gpu adapter as well. It is 2D by default, so the guest draws in software. Experimental
3D for Linux sends OpenGL to virglrenderer and Vulkan to its render server ([vulkan-plan.md](vulkan-plan.md)).

## Process model and reboot

The process you start only supervises; the VM runs in a child process. A guest reset makes the child exit, and a new
child is started once it is gone. The VM is never recreated inside a process that held one: restarting in place
coincided with host kernel panics.

## Guest-visible machine

Fixed memory map (see `crates/notvm-core/src/boot.rs`), deliberately unlike QEMU's `virt`:

| Region | Address |
|--------|---------|
| GICv3 distributor / redistributors | `0x2_0000_0000` / `0x2_0010_0000` |
| PL011 UART / PL031 RTC | `0x2_0100_0000` / `0x9000_0000` |
| PCIe I/O window | `0x2_0200_0000` |
| PCIe ECAM | `0x2_8000_0000` |
| PCI memory window | `0xa000_0000` (1 GiB) |
| RAM | `0x8_0000_0000` |

PSCI uses the SMC conduit like real firmware, SMCCC advertises a TRNG (the guest sees a hardware RNG), and the
core reports an Apple MIDR. CPU clusters and caches are described the same way in the device tree and in ACPI
(`topology.rs`). DMI strings, disk identity and the NIC MAC come from one `HardwareProfile`.
