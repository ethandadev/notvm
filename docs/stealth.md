# Stealth notes

Goal: the guest should look like a real arm64 machine. This is a best-effort target, not a guarantee.

The `--gpu` display adapter is virtio, which any guest can recognise (PCI vendor 1af4). It cannot be disguised: a
guest's stock driver finds it by that number, and under any other it would not drive it. It is a deliberate trade-off
for a working desktop. The shared folder (`--share`) and the memory balloon (`--balloon`) are virtio too.
With `--stealth` the adapter is left out unless it is asked for ([below](#stealth-with-3d)).

## Hidden by default

These cost the guest nothing, so every machine has them, with or without `--stealth`:

| What gives it away | What every machine does |
|--------------------|-------------------------|
| A counter that says how long the Mac has been up | starts the guest's counter at zero when the machine is switched on. A machine resumed from a suspend carries on from the counter it was saved with, so its time stays continuous |
| The same serial numbers, UUID and MAC on every Mac | a machine made now draws them once and keeps them in `<disk>.identity`, on a disk made by `notvm img create` or the app, and on a raw disk file that nothing has ever run on (below) |
| No host bridge, as no PC is without | lists Intel's (13th generation), 8086:a706, which has no driver |
| USB and audio IDs that VirtualBox, VMware and QEMU use | the IDs of a current Intel chipset in a Lenovo laptop: USB 8086:51ed, audio 8086:51ca |

**Which machines get the serial numbers, the host bridge and the chipset IDs.** A disk that was running before this has
been given the fixed default identity, and Windows' activation and other licences may be tied to it, so it keeps that
identity and its old hardware exactly. The `<disk>.identity` file decides, and `notvm` never changes a machine that
has run:

- A disk with no `.identity` file keeps the fixed default, unless it is brand new: a plain raw file with no data
  written, and none of `.nvram`, `.tpm`, `.suspend` or `.snapshots` beside it. Then the file is made on its first start
  and the machine is made as a new one. A `.ndisk` or `.nenc` is told by its name, never as new, and so is any file that
  has data in it; any doubt means the default. Nothing is written for a disk in a folder that cannot be written to.
- `notvm img create` (and so the app) writes the file as it makes the disk. A disk laid on another one (`--backing`)
  takes the one underneath's, with its UEFI variables and TPM.
- The second line of the file, `default`, marks a machine made with all of the table above. A file without the mark
  (made by `--stealth` before this) is a machine that has them only with `--stealth`, as it always was.
- A machine restored from a suspend, or forked from a snapshot, keeps what it was saved with.
  `notvm snapshot <disk> fork <new disk> --new-identity` draws new serial numbers and a new network and keeps the mark.

A raw disk made another way, or imported, keeps the default; write the file by hand (a hexadecimal number, then a line
`default`) to give it the new identity before its first start.

Checked with a Debian 13 guest on a `cp -c` copy of the lab machine. Without a file: `/proc/uptime` read 9.7 s a few
seconds after the boot, the serial numbers, UUID and MAC were the defaults (`PF3K7RQ2`, `S4EVNM0R603821J`,
`00:1b:21:3a:5c:7e`) and `lspci` listed the NVMe disk, the Intel network card and the xHCI controller 8086:1e31, as
before. With a file made as above: another set of serial numbers and MAC (`50:c7:bf:...`), `lspci` also listed the
host bridge `8086:a706`, the xHCI controller was `8086:51ed` and with audio on the HDA controller `8086:51ca`
(`snd_hda_intel` binds, a card appears), the network and USB devices worked, and a suspend and resume left the
guest's uptime where it had been, with the same serial numbers.

## `--stealth`

For where being taken for a real machine matters more than speed of drawing, and what the ones above cannot do without
losing something. On top of the above it does the following; with `--stealth` every machine also has the table above, a
disk that was running without it included (it is given an identity file without the mark). In the app: "Hide that it is
a virtual machine". Tried with Linux, and with Windows only as far as its installer, which is given `--no-usb-display`
and keeps drawing on the firmware's screen.

| What gives it away | What `--stealth` does | Why it is not the default |
|--------------------|-----------------------|---------------------------|
| Virtio devices | refuses `--share` and `--balloon`, and `--gamepad`. `--gpu` is let through only when asked for, with one line on stderr ([below](#stealth-with-3d)) | they are functions a guest uses |
| No display adapter, as no PC is without | lists Intel's graphics function (8086:a7a1), which has no driver | it sits where the Intel network card is. The card moves to USB with `--stealth`; without, the guest would lose its network |
| The virtual display adapter, which a desktop needs | a DisplayLink USB display adapter, a real product that Linux drives with `udl`. KDE Plasma runs on it, drawn by the processor | it is drawn by the processor, slower than the virtio adapter |
| A desktop network card from 2002 in a laptop | a TP-Link USB adapter | it replaces the Intel card, which every system and installer drives; the Windows installer is given a USB card separately (`--nic usb`) |
| QEMU's network (10.0.2.15, `52:55:0a:00:02:02`) and the same IPv6 network (`fd00:a::/64`) on every machine | a 192.168 subnet with a TP-Link router's address, and a unique local IPv6 network of the machine's own | 10.0.2.2 is what the helper scripts, `--host-port` and the documentation use, so moving it takes them with it |
| Every answer from the internet one hop away | a lower TTL and hop limit, and a router as the first hop of a traceroute, over IPv4 and IPv6 | it changes what the guest, the helper scripts and the documentation see: `--host-port` and the scripts reach the Mac at 10.0.2.2, and a lower TTL is not what a script that counts hops expects |
| A disk with no identity file, which has the default | draws one and keeps it, unmarked | it would change a machine that has run |

### Stealth with 3D

`--stealth --gpu` (with `NOTVM_3D=1` for OpenGL, and `NOTVM_VULKAN=1` as well for Vulkan; in the app: "Hide that it is a
virtual machine" with "3D acceleration" on) keeps everything above and adds the virtio-gpu adapter, because 3D has no
other way into a guest. At start it prints one line:

```
notvm: --stealth with --gpu: the guest sees a virtio-gpu display adapter (PCI 1af4:1050, as every virtio-gpu is). Everything else stays hidden
```

What changes: the USB display adapter and the quiet Intel display function are not added (the guest has one display, the
working one), and the guest's screen is drawn by the virtio adapter. Names, SMBIOS and ACPI, the disk and its serials,
the USB and audio IDs, the network and its router, and the missing hypervisor flags are as without `--gpu`.
`--share` and `--balloon` are still refused.

What a guest can still see because of the adapter, and what cannot be changed:

- **PCI 1af4:1050**, class VGA (030000), `lspci -nn` and `/sys/bus/pci/devices`. Checked with Arch (kernel 7.3) under
  `--stealth --gpu`: `lspci -nn` lists the Intel host bridge, a Samsung NVMe disk, an Intel xHCI controller, and
  `00:04.0 VGA compatible controller [0300]: Red Hat, Inc. Virtio 1.0 GPU [1af4:1050]` (the name is from the PCI ID
  database, which names vendor 1af4 after Red Hat). DMI says LENOVO, `systemd-detect-virt` says `none`, and `dmesg` says
  `virtio-pci 0000:00:04.0`, `[drm] pci: virtio-vga detected` and `+virgl`. Linux's `virtio_gpu` binds on exactly
  vendor 0x1af4 and device 0x1050, and the virtio-pci driver finds the device by its vendor capabilities, so neither
  can be given another number without the driver no longer loading. The subsystem IDs are already Lenovo's (17aa:2315),
  like the rest of the machine's, and nothing in the driver checks them. Nothing more can safely be changed.
- **The kernel's own messages and the DRM device**: `virtio_gpu` and `[drm] features: +virgl ...` in `dmesg`, the module
  name in `lsmod`, `/sys/class/drm/card0/device/driver` pointing at `virtio_gpu`.
- **The OpenGL and Vulkan names**: Mesa reports `virgl (Apple M3 Max)` and `Virtio-GPU Venus (Apple M3 Max)`, which
  come from the guest's own drivers. A guest can rename them with Mesa's overrides (`force_vk_devicename`), which is
  inside the guest and so not something notvm does for it. The Apple GPU's name also tells the Mac.
- **Frame timing**: a 3D frame has a round trip to the Mac's GPU of about a millisecond, which a precise test can tell
  from a real graphics card's.
- The virtio adapter's interrupt and memory window sit where `/proc/iomem` and `/proc/interrupts` show a virtio device.

It is therefore a machine that is hidden except for one device, which is what the line at start says. Whoever needs the
last part hidden too has to run without 3D, where the USB display adapter takes its place.

A machine that has run is not changed without `--stealth`, so a suspended one resumes and Windows sees no new hardware.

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
- Timing can give the machine away ([below](#timing)).
- The MIDR part number is an M2 Max value; the host is an M3 Max, so ID-register feature bits and MIDR disagree slightly.
- Intel parts under an Apple CPU are a pairing no real machine has ([below](#intel-parts-under-an-apple-processor)).
  The Intel display adapter (`--stealth`) and host bridge have no driver bound, which a real one would.
- The SMBIOS identity is a Lenovo laptop, but the processor reports itself as Apple's. Real machines do not. Calling it a Mac instead would not help:
  no Apple-processor Mac starts through UEFI and ACPI.
- Direct boot has no DMI or ACPI at all, which a physical PC would have; use the UEFI path.
- Without `--gpu` or `--stealth` there is no monitor EDID, and no `/dev/dri` on a kernel without `simpledrm` (Arch
  Linux ARM's has none), so a Wayland desktop does not start.
- The USB display adapter takes pictures far faster than a real one could over USB 2.0, and Linux's older `udlfb`
  driver logs that it could not use it (it is told no screen size fits, so that `udl` takes it).
- Ping times and everything behind them are the Mac's network, but a traceroute shows one router and then silence.

## Intel parts under an Apple processor

A machine made now (and any with `--stealth`) lists a 13th-generation Core's host bridge (8086:a706), with `--stealth`
graphics (8086:a7a1, not with `--gpu`), and Intel's USB (8086:51ed) and audio (8086:51ca) controllers, all with Lenovo's subsystem IDs. That set
agrees with itself and with the DMI identity (a ThinkPad X1 Carbon Gen 11 is such a machine). The processor does not
agree: it says Apple. Looked at, and no identity was found that fixes this:

| Machine to copy | Why it does not work |
|-----------------|----------------------|
| A Mac, which has the processor | Its PCIe carries Apple's bridges and add-on chips; its disk and USB are not PCI devices. It starts from neither UEFI alone nor ACPI, so the firmware tables could not be a Mac's |
| A Snapdragon laptop, which is an Arm laptop with UEFI | The processor would have to claim to be Qualcomm's. The MIDR can be set, but the feature registers would stay Apple's, and systems choose errata workarounds by MIDR. Its USB and audio are parts of the chip that ACPI describes, not PCI devices, so ours would still not match. Distributions know these laptops by name and load drivers for hardware that is not here (Ubuntu hung at boot as a ThinkPad X13s) |
| An Arm workstation or server | Not a laptop, and the processor is still not the one it has |
| The same machine with another maker's controllers | Swaps one vendor that is not Apple for another. Some have drivers that expect firmware in the chip (Renesas USB) |

The IDs could be changed without losing drivers: Linux and Windows take USB and audio controllers by their class. The
gap is that no real machine has this processor together with the devices notvm has, so there is nothing to copy.
Removing the two Intel functions that have no driver would leave a PC without a host bridge or a display adapter,
which is stranger. So the IDs stay as they are, and machines see no new hardware.

## Timing

What a guest can time, and what notvm does about it:

- **Counter frequency.** The guest reads the Mac's own counter, 24 MHz on an M3 Max, which is what Apple's M1 to M3
  give a system running on them directly. It agrees with the processor the guest is told it has, so it is left alone.
- **The counter's value.** The virtual counter is the Mac's, less the time the machine was held or suspended, so a
  machine that has just started reads roughly how long the Mac has been up. It now starts at zero for every
  machine, with or without `--stealth`. This is safe only because every read of the physical counter comes to notvm, which
  answers it from the same offset: a guest that could read the Mac's counter past the offset would see the two differ,
  which only a hypervisor causes. Linux booted and suspended with and without it shows no clock or timer complaint;
  4 s of uptime into a `--stealth` boot the counter read about 10 s (the firmware's time is in it), against more
  than a day without.
- **The physical counter.** Hypervisor.framework sends every read of it out to notvm (1,000,000 of 1,000,000 on an M3
  Max with macOS 26.6). notvm used to answer zero, a clock that never runs; it now gives what the virtual counter
  reads. Such a read takes about 740 ns, against 0.4 ns for the virtual counter, where a real machine reads both as
  fast. Nothing can be done about that: the framework has no way to let the read through. Only the kernel can make it
  on Linux, which keeps programs from the physical counter, and it uses the virtual one.
- **Exits.** Measured on that Mac with nothing behind them: an HVC and back 720 ns, a read of a device register 800
  ns. An uncached read of a real PCIe device's register takes around a microsecond, so the bare cost does not stand
  out. What an emulated device adds on top has not been measured.
- **Idle processors.** A processor that waits for an interrupt is put to sleep for 50 microseconds, doubling to 1
  millisecond while it stays idle, and the timer is not looked at meanwhile. By the code, a timer can therefore fire up
  to a millisecond late, which a latency test (`cyclictest`) would see. Sleeping no longer than to the timer's deadline
  would mend it, but it has not been measured in a guest, so it is not changed.

`crates/notvm-hv/examples/timing_probe.rs` measures the counter and the exit costs with a machine of one processor and
one page; how to build and sign it is at the top of the file.

## Regenerating the DSDT

Edit `crates/notvm-core/acpi/dsdt.asl`, then run `scripts/build-dsdt.sh` (needs `iasl`) and commit the `.aml`.

## Sleep

The machine has no sleep states: no S3, and it does not claim modern standby (S0 low-power idle), which most laptops of
its kind have. Claiming it made Windows turn its screen off, rather than shut down, when the power button was pressed.
