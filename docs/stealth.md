# Stealth notes

Goal: the guest should look like a real arm64 machine. This is a best-effort target, not a guarantee.

The `--gpu` display adapter is virtio, which any guest can recognise (PCI vendor 1af4). It cannot be disguised: a
guest's stock driver finds it by that number, and under any other it would not drive it. It is a deliberate trade-off
for a working desktop. The shared folder (`--share`) and the memory balloon (`--balloon`) are virtio too.

## `--stealth`

For where being taken for a real machine matters more than speed of drawing. In the app: "Hide that it is a virtual
machine". Tried with Linux, and with Windows only as far as its installer, which is given `--no-usb-display` and
keeps drawing on the firmware's screen.

| What gives it away | What `--stealth` does |
|--------------------|-----------------------|
| Virtio devices | refuses `--gpu`, `--share` and `--balloon` |
| The same serial numbers, UUID and MAC on every Mac | draws them once for each disk, kept in `<disk>.identity` |
| No host bridge or display adapter, as no PC is without | lists Intel's (13th generation). Neither has a driver |
| The virtual display adapter, which a desktop needs | a DisplayLink USB display adapter, a real product that Linux drives with `udl`. KDE Plasma runs on it, drawn by the processor |
| USB and audio IDs that VirtualBox, VMware and QEMU use | IDs of a current Intel chipset in a Lenovo laptop |
| A desktop network card from 2002 in a laptop | a TP-Link USB adapter |
| QEMU's network (10.0.2.15, `52:55:0a:00:02:02`) and the same IPv6 network (`fd00:a::/64`) on every machine | a 192.168 subnet with a TP-Link router's address, and a unique local IPv6 network of the machine's own |
| Every answer from the internet one hop away | a lower TTL and hop limit, and a router as the first hop of a traceroute, over IPv4 and IPv6 |

Without it, machines stay as they were, so a suspended one resumes and Windows sees no new hardware.

## What the guest sees today

| Area | What we present | Check |
|------|-----------------|-------|
| CPU | Apple MIDR (`0x610f0390`, M2 Max Avalanche); no hypervisor flags | `lscpu` |
| Board | Through UEFI: a laptop profile in DMI, ACPI OEM IDs and the EFI vendor. Direct boot: DT model "ARMv8 Workstation" | `dmidecode`, `/sys/class/dmi/id` |
| Topology | clusters of 4 cores with a shared 16 MB L2, private L1 caches | `lscpu -e` |
| Disk | NVMe, "Samsung SSD 970 EVO Plus 500GB", sparse 500 GB | `lsblk`, `nvme id-ctrl` |
| NIC | Intel 82540EM with an Intel OUI MAC | `lspci -nn` |
| Sensors | lid, battery (the Mac's), and a temperature and fan that follow the load | `/sys/class/thermal`, `/sys/class/hwmon` |
| Drive health | a temperature, power-on hours, power cycles and data read and written | `smartctl -a`, `nvme smart-log` |
| Screen | a plain framebuffer (`efifb`), only with `--screen` or `--window`; `--stealth` adds a USB display adapter | `cat /proc/fb` |
| USB | xHCI with a Logitech keyboard and a Holtek pointing device that reports positions, as KVM switches do (`--pointer mouse` for a Logitech mouse) | `lsusb` |
| Power/clock | PSCI over SMC, SMCCC TRNG hardware RNG, PL031 RTC | `dmesg`, `/dev/rtc0` |
| Memory map | not QEMU's `virt` layout | `/proc/iomem` |

`./tests/audit_uefi.sh` (UEFI + ACPI) and `./tests/audit_arch.sh` (direct boot) boot Arch and run [scripts/audit-guest.sh](../scripts/audit-guest.sh) inside it. It fails if the
guest sees "hypervisor", virtio, QEMU/VMware strings, a known virtual MAC OUI, `systemd-detect-virt` output, or lacks
an RTC or hardware RNG, or if the kernel logged a stack trace or a firmware complaint. Under UEFI it also checks DMI,
ACPI OEM IDs and the EFI vendor.

## Shared folders on any system

`--web-share <dir>` (or `--web-share-ro`) serves a folder to the guest at `http://10.0.2.2/`, or the router's address
with `--stealth`, as a WebDAV folder. Windows (Map network drive), Linux (`dav://` in the file manager), BSD and macOS
open it without extra drivers. Only the guest can reach it, and nothing outside the folder can be reached through it.
Windows itself limits files fetched this way to 50 MB unless its `FileSizeLimitInBytes` setting is raised.

## Known residual tells

- `kvm: HYP mode not available` in dmesg (any kernel entered at EL1 prints it; also true on real firmware that drops to EL1).
- Timing: every MMIO access is a VM exit, so a precise timing test can see us. The CPU, timer and interrupt controller
  run in hardware or in the kernel (no exits for ticks).
- The MIDR part number is an M2 Max value; the host is an M3 Max, so ID-register feature bits and MIDR disagree slightly.
- Intel parts under an Apple CPU are an unusual pairing. With `--stealth`, the Intel display adapter and host bridge
  have no driver bound, which a real one would.
- The SMBIOS identity is a Lenovo laptop, but the processor reports itself as Apple's. Real machines do not. Calling it a Mac instead would not help:
  no Apple-processor Mac starts through UEFI and ACPI.
- Direct boot has no DMI or ACPI at all, which a physical PC would have; use the UEFI path.
- Without `--gpu` or `--stealth` there is no monitor EDID, and no `/dev/dri` on a kernel without `simpledrm` (Arch
  Linux ARM's has none), so a Wayland desktop does not start.
- The USB display adapter takes pictures far faster than a real one could over USB 2.0, and Linux's older `udlfb`
  driver logs that it could not use it (it is told no screen size fits, so that `udl` takes it).
- Ping times and everything behind them are the Mac's network, but a traceroute shows one router and then silence.

## Regenerating the DSDT

Edit `crates/notvm-core/acpi/dsdt.asl`, then run `scripts/build-dsdt.sh` (needs `iasl`) and commit the `.aml`.

## Sleep

The machine has no sleep states: no S3, and it does not claim modern standby (S0 low-power idle), which most laptops of
its kind have. Claiming it made Windows turn its screen off, rather than shut down, when the power button was pressed.
