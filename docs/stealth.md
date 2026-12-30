# Stealth notes

Goal: the guest should look like a real arm64 machine. This is a best-effort target, not a guarantee.

The `--gpu` display adapter is virtio, which any guest can recognise (PCI vendor 1af4). Its PCI ID cannot be disguised:
a guest's stock driver finds it by that number, and under any other it would not drive it. The names that the guest's
OpenGL and Vulkan report for the graphics can be set, and are for machines made with 1.0.0 ([below](#stealth-with-3d)).
The adapter is a deliberate trade-off for a working desktop. The shared folder (`--share`) and the memory balloon (`--balloon`) are virtio too.
With `--stealth` the adapter is left out unless it is asked for ([below](#stealth-with-3d)).

**New hardware applies to new machines.** The hardware details that 1.0.0 added (the laptop's battery, caches and boot
status in SMBIOS, the NVMe drive's Samsung identify data, the PCI Express capability of the drive and the xHCI controller, the graphics'
name) are for machines created with 1.0.0 or later. A machine that existed before keeps the 0.9.0 hardware, so that
Windows' activation and a suspended machine see no change. The machine's hardware revision decides, and one line opts an
old machine in ([The hardware revision](#the-hardware-revision)).

## Hidden by default

These cost the guest nothing, so every machine has them, with or without `--stealth`:

| What gives it away | What every machine does |
|--------------------|-------------------------|
| A counter that says how long the Mac has been up | starts the guest's counter at zero when the machine is switched on. A machine resumed from a suspend carries on from the counter it was saved with, so its time stays continuous |
| The same serial numbers, UUID and MAC on every Mac | a machine made now draws them once and keeps them in `<disk>.identity`, on a disk made by `notvm img create` or the app, and on a raw disk file that nothing has ever run on (below) |
| No host bridge, as no PC is without | lists Intel's (13th generation), 8086:a706, which has no driver |
| USB and audio IDs that VirtualBox, VMware and QEMU use | the IDs of a current Intel chipset in a Lenovo laptop: USB 8086:51ed, audio 8086:51ca (8086:9ca0 from revision 4 beside the display function) |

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

### The hardware revision

Every change to what a guest sees after v0.9.0 (the list at the end of this page) depends on a **hardware revision**
kept in the machine's `<disk>.identity` file, as a line `hardware 2`:

- No such line, and no file at all, is revision 1: exactly the hardware v0.9.0 showed, to the byte (the tests compare
  the firmware tables, the NVMe and xHCI configuration space, identify data and registers, and the graphics' names with
  what a v0.9.0 checkout makes). That is every machine made by 0.8 or 0.9, with or without `--stealth`, and any machine
  with no file.
- A machine made by this version (`notvm img create`, the app, a raw disk that nothing has run on) gets the newest
  revision when its file is made, or 6 where the firmware of 7 is not there. From revision 7 it starts with [another firmware](firmware.md#two-firmwares), which
  has BGRT and FPDT tables and calls its boot menu `Setup`.
- The line is copied with the file: a duplicate, a fork, a snapshot (and a restore), a disk laid on another one and a
  suspended machine all keep the revision of the machine they came from, and `fork --new-identity` draws new serial
  numbers and keeps it. A machine suspended by 0.9 and resumed here has no line, so it resumes on the hardware it was
  suspended with. An older `notvm` reads a file with the line as it read the file before.
- The revision is given to the NVMe drives, the xHCI controller, the SMBIOS and ACPI tables and the graphics' names of
  every machine whose file is in force (it has the `default` line, or `--stealth` is given). The line does nothing in a
  file that is not.

Revision 3, which a machine made by 1.1 gets, adds to that for a machine with an identity of its own: the battery's
`_BIX`, with the cycle count of the Mac's battery and the share of its design capacity it still holds, and `_CPC`, the
performance controls a guest's frequency driver (`cppc_cpufreq` in Linux) reads. The speeds are made up to match SMBIOS,
and what the guest asks for changes nothing: the Mac decides how fast its cores go. Windows has not been tried with it.

A machine of revision 3 that was suspended by 1.1 is not resumed by 1.0.0, which does not have that hardware: it says that
another version wrote the file, and leaves it for 1.1. Older revisions can be resumed by either.

Revision 4, which a machine made by 1.2 gets, changes a machine of an [Arm laptop profile](#arm-laptop-profiles): its
drive is the laptop's kind, its host bridge and USB controller say Qualcomm, it has no Intel display function and its
network is on USB. A machine that shows Intel's quiet display function (`--stealth` without `--gpu`) has the sound
controller 8086:9ca0 ([why](#intel-parts-under-an-apple-processor)); no other machine is shown anything new. A machine of revision 4 that was suspended by 1.2 is not resumed by 1.0.0 or 1.1.0, which say the same
and leave the file for 1.2.

Revision 5, which a machine made by 1.3 gets, tells a Linux guest with Vulkan on of the graphics memory notvm can give it, 3.75 GiB, where older ones hear
of the Mac's, most of which cannot be mapped. A machine of revision 5 that was suspended is not resumed by 1.2 or
earlier, which say the same and leave the file for the version that wrote it.

Revision 6, which a machine made by 1.5 gets, adds a second interface to the USB keyboard, with keys for volume, mute,
brightness and microphone mute; the ACPI tables are unchanged. A machine of revision 6 that was suspended is not resumed
by 1.4 or earlier, which say the same and leave the file for the version that wrote it.

Revision 7, which a machine made by 1.6 gets, starts with [another firmware](firmware.md#two-firmwares) and changes
nothing else. Where that file is missing the machine is not started, rather than with the older one. A machine of any revision that was suspended by 1.6 is not resumed by 1.5 or earlier, which say the same and leave
the file for the version that wrote it. Once it is shut down they do start it, with the older firmware: a system that
sealed a key to its firmware (BitLocker) may then ask for its recovery key.

**To give a machine that exists the new hardware**, when its guest can take new hardware (Linux can; Windows may ask
for its drivers again, or to be activated again), shut it down (a suspended machine keeps the hardware it was suspended
with, so do not suspend it) and add the line to its file:

```
printf 'hardware 2\n' >> disk.img.identity
```

That is the whole step. The machine needs a file with the `default` line (any machine the app made, or a new one made
by 0.9); one made by `--stealth` alone has to be run with `--stealth` as before, and a machine with no file has no
identity to show. Delete the line to go back.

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

**The graphics' name.** A machine created with 1.0.0 or later does not tell its guest the name of the Mac's GPU. notvm gives the virgl library the name in the capability set
it hands the guest, and gives the Venus render server a name and a PCI vendor and device ID in its environment
(`NOTVM_VENUS_DEVICE_NAME`, `NOTVM_VENUS_PCI_ID`, read by `patches/virglrenderer/0013` and `0014`, which
`scripts/build-virgl.sh` applies). The default ThinkPad is given `Mesa Intel(R) Iris(R) Xe Graphics (RPL-P)` and PCI ID
8086:a7a1, the display function that `--stealth` already lists. The Arm laptop profiles are given an Adreno name and
Qualcomm's ID in the code (`smbios.rs`); those were not read back in a guest.

Checked in a guest, with the default ThinkPad: the names reach the guest, so the environment passes through the render
server's sandbox, and guest Mesa works with them: `glxinfo` reports `virgl (Mesa Intel(R) Iris(R) Xe Graphics (RPL-P))`
and `vulkaninfo` reports `Virtio-GPU Venus (Mesa Intel(R) Iris(R) Xe Graphics (RPL-P))`, `vkcube` and `glmark2` run.
The Vulkan vendor and device ID were read too, with the Intel ThinkPad profile: `vendorID` 0x8086, `deviceID` 0xa7a1. The Adreno names and Qualcomm ID of the Arm laptop profiles were not read back. A machine that
existed before 1.0.0 keeps the 0.9.0 hardware and its GPU name; see [Which machines get the serial numbers, the host bridge
and the chipset IDs](#hidden-by-default).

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
- **What is left of the OpenGL and Vulkan names.** The name of the graphics is set from outside the guest, for a machine
  made with 1.0.0 (below). The words around it are Mesa's own and are not changed: OpenGL says `virgl (...)` and Vulkan
  says `Virtio-GPU Venus (...)` with `driverName` `venus`, and Vulkan also lists a CPU-type device (the guest's software
  renderer). A machine made before 1.0.0 keeps what it had: `virgl (Apple M3 Max)` and `Virtio-GPU Venus (Apple M3 Max)`,
  which also tell the Mac.
- **Frame timing**: a 3D frame has a round trip to the Mac's GPU of about a millisecond, which a precise test can tell
  from a real graphics card's.
- The virtio adapter's interrupt and memory window sit where `/proc/iomem` and `/proc/interrupts` show a virtio device.

It is therefore a machine that is hidden except for one device, which is what the line at start says. Whoever needs the
last part hidden too has to run without 3D, where the USB display adapter takes its place.

A machine that has run is not changed without `--stealth`, so a suspended one resumes and Windows sees no new hardware.

## What the guest sees today

| Area | What we present | Check |
|------|-----------------|-------|
| CPU | Apple MIDR (`0x610f0390`, M2 Max Avalanche); no hypervisor flags. With an [Arm laptop profile](#arm-laptop-profiles) and `--midr profile`, Qualcomm's Oryon MIDR (`0x511f0010`) | `lscpu` |
| Board | Through UEFI: a laptop profile in DMI, ACPI OEM IDs and the EFI vendor. Direct boot: DT model "ARMv8 Workstation" | `dmidecode`, `/sys/class/dmi/id` |
| Topology | clusters of 4 cores with a shared 16 MB L2, private L1 caches | `lscpu -e` |
| Disk | NVMe, "Samsung SSD 970 EVO Plus 500GB", sparse 500 GB; in the app, the size picked for a machine made with 1.0.0, named for it (250GB, 1TB and so on) where such a drive exists | `lsblk`, `nvme id-ctrl` |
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

`notvm scorecard` runs the usual detectors (`systemd-detect-virt`, `virt-what`, `dmidecode`, `lspci`, `dmesg`, the
ACPI tables and more) in a running machine and prints a PASS/FAIL table; [scorecard.md](scorecard.md) has the dated
results for the default machine, `--stealth`, `--stealth --gpu` and the three Arm laptop profiles, failures included.

## Audit of 2026-12-20

`scripts/scorecard.sh` (`notvm scorecard`) gained eleven checks: `acpi-aml` (names inside the ACPI tables, not only their
headers), `smbios-types` (cache, battery and boot-status structures), `smbios-agree` (BIOS revision against the version
string, memory type against form factor), `efi-boot` (EDK II's boot entry and firmware vendor), `nvme-id` (the identify
data and subsystem NQN against the drive named), `tpm`, `pcie-cap` (a PCI Express capability on NVMe, USB, display and
audio controllers), `usb-desc` (`lsusb -v` strings), `cpufreq`, `laptop-hw` (backlight, Wi-Fi, Bluetooth, camera, sound)
and `identity` (placeholder or shared-default serials). They are not tuned: new failures are left in.

Leaks found in the lab guest (Debian 13, UEFI, no `--stealth`), most often checked first:

1. `kvm [1]: HYP mode not available` in `dmesg`. Unchanged, see [Known residual tells](#known-residual-tells).
2. The fixed default identity (`PF3K7RQ2`, `S4EVNM0R603821J`, MAC `00:1b:21:3a:5c:7e`) on every machine that has run
   before: a detector that knows notvm needs no other test. A machine with its own identity file has its own.
3. The battery: a default machine reported 49.5 Ah at 11.5 V (570 Wh, `charge_full_design=49500000`), model `BAT0`,
   serial `0001`. Fixed for machines with their own identity (below).
4. SMBIOS held nine structure types, none of the cache (7), battery (22) or boot status (32) that every laptop has; the
   BIOS revision said 1.50 against a version string of 1.27; the memory was LPDDR4 in a SODIMM; the processor sat in an
   Intel server socket.
5. `efibootmgr` listed `UiApp`, EDK II's own boot entry name. Not fixed (firmware rebuild, see below).
6. The NVMe drive's subsystem NQN was the generic `nqn.2014-08.org.nvmexpress:uuid:<serial>` (Samsung's are
   `nqn.1994-11.com.samsung:nvme:970EVOPlus:M.2:<serial>`), and `id-ctrl` had `oacs 0`, `npss 0`; `lspci -vv` showed no
   PCI Express capability and no link speed on NVMe or xHCI.
7. No cpufreq, backlight, Wi-Fi, Bluetooth, camera or sound card, on a machine that claims to be a laptop.
8. `--gpu`: the guest's OpenGL and Vulkan name the Mac's GPU ("virgl (Apple M3 Max)", "Virtio-GPU Venus (Apple M3 Max)",
   Vulkan vendor 0x106b) and the PCI function is a virtio-gpu.

What changed, for a machine with hardware revision 2 and its own identity file (`<disk>.identity`) unless noted, so that a machine that exists
keeps its firmware tables to the byte (the default machine's pinned hash did not move):

- SMBIOS: LPDDR5 soldered ("row of chips", 6400 MT/s), no processor socket, the BIOS release taken from the version
  string, three Type 7 caches (the sizes the guest's PPTT gives) that Type 4 points at, a Type 22 battery and a Type 32
  boot status.
- ACPI: a DSDT whose battery is 57 Wh in mWh with a model (`02DL029`) and serial.
- NVMe (hardware revision 2; a machine that has run keeps its old drive data): Samsung's subsystem NQN, NVMe 1.3 and the optional admin commands a 970 EVO Plus lists; a
  PCI Express capability on the drive and the xHCI controller. It first said a regular Endpoint with a link (8 GT/s, x4
  and x1), which Windows 11's installer would not start on the root bus with no root port above it (no USB, so no
  keyboard and no disc); it now says a Root Complex Integrated Endpoint, which has no link and shows no link speed. A
  real laptop's drive is behind a root port and shows one: that is a tell this leaves.
- GPU (`--gpu`, with an identity file or a laptop profile): the guest's OpenGL renderer string and Vulkan device name
  are the machine's own graphics (Intel Iris Xe, RPL-P, the PCI ID 8086:a7a1 the `--stealth` display function already
  carries; or an Adreno for the Arm laptops) and Vulkan's vendor and device ID follow. The Vulkan names need
  `patches/virglrenderer/0013` and `0014`, which `scripts/build-virgl.sh` applies, and a render server built with them.

Measured (lab machine, 2 vCPUs, UEFI, same disk image; before is the commit before this audit with the 11 new checks
run against it, after is a machine with its own identity file):

| | before | after |
|---|---|---|
| scorecard PASS / FAIL / INFO | 20 / 14 / 8 | 24 / 9 / 8 |
| newly passing | | `smbios-socket`, `smbios-types`, `smbios-agree`, `nvme-id`, `identity` |

Failing after: `dmidecode` (the processor says Apple), `cores-plausible`, `product-arch` (an Intel ThinkPad with an Apple
processor), `dmesg` (the HYP line), `disk` (a 500 GB name on the lab's 40 GB disk), `efi-boot`, `cpufreq`, `laptop-hw`
and, until the xHCI capability, `pcie-cap`.

GPU strings, before (`--vulkan`, default machine, `glxinfo -B` and `vulkaninfo --summary` in the lab guest):

```
OpenGL renderer string: virgl (Apple M3 Max)        Device: virgl (Apple M3 Max) (0x1010)
GPU0: vendorID 0x106b, deviceID 0x0064, deviceName Virtio-GPU Venus (Apple M3 Max), driverName venus
lspci: 00:04.0 VGA compatible controller [0300]: Red Hat, Inc. Virtio 1.0 GPU [1af4:1050], subsystem 17aa:2315
glmark2 --off-screen build: 939 (before, 2 vCPUs)
```

After: measured later the same day in a guest, on a machine made with the new hardware (the default ThinkPad): the names
reach the guest. `glxinfo -B` reports `virgl (Mesa Intel(R) Iris(R) Xe Graphics (RPL-P))` and `vulkaninfo --summary`
`Virtio-GPU Venus (Mesa Intel(R) Iris(R) Xe Graphics (RPL-P))`; guest Mesa works with them, and `vkcube` and `glmark2` run.
The `glmark2` score of that run is not recorded here: the same day the GPU's waiting between contexts was changed, and
[benchmarks.md](benchmarks.md) has the before and after of that. What stays: `virgl` and `Venus` in the names, PCI
1af4:1050, and a CPU-type device in Vulkan's list.

**Rerun on the 1.0.0 engine, after the last PCI Express and NVMe fixes** (26 December, lab machine, 2 vCPUs, UEFI, with
`efibootmgr` installed in the guest, since `efi-boot` passes unearned without it):

| | PASS / FAIL / INFO |
|---|---|
| new machine | 25 / 9 / 7 |
| new machine, Vulkan on | 22 / 12 / 7 |
| machine made before 1.0.0 (0.9.0 hardware) | 20 / 14 / 7 |

`nvme-id` passes on a new machine. `pcie-cap` still fails there: the drive and the USB controller now have the capability,
the sound controller (and with 3D the virtio display) does not. The other eight failures are the ones listed above.

### Residual tells this audit left

- **EDK II's `UiApp` boot entry**, on a machine of a hardware revision before 7. Later ones call it `Setup`.
- **cpufreq**: real laptops have `/sys/devices/system/cpu/cpu0/cpufreq` (CPPC in ACPI); a machine
  from before hardware revision 3 has no `_CPC`.
- **No Wi-Fi, Bluetooth, camera, backlight or sound** on a laptop; adding devices a guest then loads firmware for would
  fill `dmesg` with failures, which is a worse tell.
- **ACPI**: no IORT or DBG2, which an Arm laptop's firmware has (nor, before hardware revision 7, FPDT and BGRT). The MSI controller is a GICv2m on a GICv3
  machine; a Snapdragon laptop uses an ITS. Every table carries the same creator revision.
- **USB**: a Logitech keyboard and two mice are the only devices; no webcam, no Bluetooth controller, no fingerprint
  reader as a laptop has.
- **Intel parts under an Apple processor** and the Intel 82540EM network card in a laptop: unchanged, see above.
- **GPU**: PCI 1af4:1050, `virtio_gpu`, `virtio-pci` in `dmesg`, capset IDs 1, 2 and 4 (the guest asks for them by number)
  and the words of the virgl and Venus driver names ("virgl (...)", "Virtio-GPU Venus (...)", `driverName = venus`) are
  the guest's own and cannot be set from here; the name inside the brackets is set ([above](#stealth-with-3d)). A CPU-type
  device in Vulkan's list is the guest's software renderer. The Vulkan device and driver UUIDs still come from the Mac's driver.
- **virtio-mmio instead of PCI was not tried**: notvm has no virtio-mmio transport (the GPU is its own PCI function with
  its own register interface), so it would take a new transport, a memory window and interrupt, and a DSDT/SSDT entry
  `LNRO0005`. Linux would then show `/sys/bus/virtio/devices/virtio0`, `virtio_mmio` in `dmesg` and `lsmod`, and an
  `LNRO0005` entry in `/proc/iomem`, so it would trade one tell for others; Windows has no virtio-mmio driver.

## Shared folders on any system

`--web-share <dir>` (or `--web-share-ro`) serves a folder to the guest at `http://10.0.2.2/`, or the router's address
with `--stealth`, as a WebDAV folder. Windows (Map network drive), Linux (`dav://` in the file manager), BSD and macOS
open it without extra drivers. Only the guest can reach it, and nothing outside the folder can be reached through it.
`--share-quota` and `--share-file-max` [limit it](command-line.md) as they limit `--share`.
Windows itself limits files fetched this way to 50 MB unless its `FileSizeLimitInBytes` setting is raised.

## Known residual tells

- `kvm: HYP mode not available` in dmesg (any kernel entered at EL1 prints it; also true on real firmware that drops to EL1).
- Timing can give the machine away ([below](#timing)).
- The MIDR part number is an M2 Max value; the host is an M3 Max, so ID-register feature bits and MIDR disagree slightly.
- Intel parts under an Apple CPU are a pairing no real machine has ([below](#intel-parts-under-an-apple-processor)).
  The Intel display adapter (`--stealth`) and host bridge have no driver bound, which a real one would.
- The SMBIOS identity is a Lenovo laptop, but the processor reports itself as Apple's. Real machines do not. (An [Arm laptop profile](#arm-laptop-profiles) makes the names and the MIDR agree, and nothing else about the processor.) Calling it a Mac instead would not help:
  no Apple-processor Mac starts through UEFI and ACPI.
- Direct boot has no DMI or ACPI at all, which a physical PC would have; use the UEFI path.
- Without `--gpu` or `--stealth` there is no monitor EDID, and no `/dev/dri` on a kernel without `simpledrm` (Arch
  Linux ARM's has none), so a Wayland desktop does not start.
- The USB display adapter takes pictures far faster than a real one could over USB 2.0, and Linux's older `udlfb`
  driver logs that it could not use it (it is told no screen size fits, so that `udl` takes it).
- Ping times and everything behind them are the Mac's network, but a traceroute shows one router and then silence.

## Intel parts under an Apple processor

A machine made now (and any with `--stealth`) lists a 13th-generation Core's host bridge (8086:a706), with `--stealth`
graphics (8086:a7a1, not with `--gpu`), and Intel's USB (8086:51ed) and audio (8086:51ca; 8086:9ca0 from revision 4 beside the display function) controllers, all with Lenovo's subsystem IDs. That set
agrees with itself and with the DMI identity (a ThinkPad X1 Carbon Gen 11 is such a machine). The processor does not
agree: it says Apple. Looked at, and no identity was found that fixes this:

**Sound beside the display function.** Linux drives the 8086:51ca sound controller only once Intel's graphics driver has
answered it, and on an Arm machine none does: up to revision 3, a Linux guest under `--stealth` without `--gpu` has no
sound (`snd_hda_intel: couldn't bind with audio component` in `dmesg`). A machine of
[hardware revision](#the-hardware-revision) 4 that shows the display function has Broadwell's laptop sound controller in
its place, 8086:9ca0, whose sound needs no graphics driver: one more part of another generation than the rest. Tried
with a Debian 13 guest, which played a tone through it (with revision 6 too, where a recording of the machine held the
tone as played); not with Windows.

| Machine to copy | Why it does not work |
|-----------------|----------------------|
| A Mac, which has the processor | Its PCIe carries Apple's bridges and add-on chips; its disk and USB are not PCI devices. It starts from neither UEFI alone nor ACPI, so the firmware tables could not be a Mac's |
| A Snapdragon laptop, which is an Arm laptop with UEFI | The processor would have to claim to be Qualcomm's. The MIDR can be set (it now can, for [three laptops](#arm-laptop-profiles), and was tried in Linux), but the feature registers stay Apple's, and systems choose errata workarounds by MIDR. Its USB and audio are parts of the chip that ACPI describes, not PCI devices, so ours would still not match. Distributions know these laptops by name and load drivers for hardware that is not here (Ubuntu hung at boot as a ThinkPad X13s) |
| An Arm workstation or server | Not a laptop, and the processor is still not the one it has |
| The same machine with another maker's controllers | Swaps one vendor that is not Apple for another. Some have drivers that expect firmware in the chip (Renesas USB) |

The IDs could be changed without losing drivers: Linux and Windows take USB and audio controllers by their class. The
gap is that no real machine has this processor together with the devices notvm has, so there is nothing to copy.
Removing the two Intel functions that have no driver would leave a PC without a host bridge or a display adapter,
which is stranger. So the IDs stay as they are, and machines see no new hardware.

## ARM laptop profiles

The default machine is an Intel ThinkPad with an Apple processor, a pairing no real machine has. A profile of a real Arm
laptop makes the names agree with each other: SMBIOS says a Snapdragon X laptop, the processor's name says Qualcomm
Oryon, and (with `--midr profile`) so does `MIDR_EL1`. Three exist, opt-in by choosing them; the Intel models and the
ThinkPad stay, and the ThinkPad is still what every machine is without being told. A machine that exists keeps its
identity to the byte (a test pins the firmware tables of the default machine).

| id (`preset = "..."` in a `--profile` file) | In the app | Part | vCPUs and memory by default |
|---|---|---|---|
| `surface-laptop-7` | Surface Laptop 7 | Snapdragon X Plus X1P64100, 10 cores | 10, 16 GB |
| `thinkpad-t14s-gen-6` | ThinkPad T14s Gen 6 | Snapdragon X Elite X1E78100, 12 cores | 12, 32 GB |
| `dell-xps-13-9345` | Dell XPS 13 9345 | Snapdragon X Elite X1E80100, 12 cores | 12, 16 GB |

The defaults apply only where nothing was chosen: on the command line `--cpus` and `--mem` win, in the app a new machine
starts with the laptop's number of cores and memory cut to what the Mac has (or what was set in Settings), and a machine
that exists keeps its own. SMBIOS counts the machine's own processors and memory, as it always did.

What a profile sets: SMBIOS type 0 (BIOS), 1 (system), 2 (board), 3 (chassis; no height), 4 (processor name, maker, max
speed, no socket), 17 (LPDDR5 soldered "row of chips", 8448 MT/s, no memory maker or part number), the OEM ID and OEM
table ID of every ACPI table, the battery's `_BIF` (in mWh, with the laptop's design capacity) and the serial numbers in
the maker's shape. `--midr profile` (the app passes it for Linux machines, and for Windows only if "Report the laptop's
Qualcomm processor ID" is on) sets `MIDR_EL1`.

### Where each value comes from

Everything is in `crates/notvm-core/src/laptops.rs`. "Cited" means a public page or dump shows the value; "derived"
means it follows a pattern that a cited dump shows; "unsupported" means nothing public found supports it, so it is the
least specific plausible value and is marked as such here.

| Value | Source |
|---|---|
| Qualcomm implementer 0x51, Oryon part 0x001 | cited: Linux `arch/arm64/include/asm/cputype.h` (`ARM_CPU_IMP_QCOM` 0x51, `QCOM_CPU_PART_ORYON_X1` 0x001, `MIDR_QCOM_ORYON_X1`) |
| MIDR variant 1, revision 0 (`0x511f0010`) | unsupported by the header (it gives no variant); r1p0 is what `lscpu` is remembered to show on these machines. Guest `lscpu` here shows "Qualcomm Oryon, variant 0x1, part 0x001" |
| T14s: product `21N1CTO1WW`, version and family `ThinkPad T14s Gen 6`, SKU `LENOVO_MT_21N1_BU_Think_FM_ThinkPad T14s Gen 6`, BIOS `N42ET85W (2.15)` 11/22/2024, processor `Snapdragon(R) X Elite - X1E78100 - Qualcomm(R) Oryon(TM) CPU`, maker `Qualcomm Technologies Inc`, 3417 MHz, 12 cores | cited: dmidecode and lshw output in [Ubuntu bug 2084178](https://bugs.launchpad.net/ubuntu-concept/+bug/2084178), comment 31 |
| T14s board version `SDK0T76574 WIN` | cited with a doubt: the same lshw says `SDK0T76574 WINptal`; the `ptal` looks like an artefact, so `WIN` (the suffix Lenovo's other boards carry) is used |
| T14s ACPI OEM ID `LENOVO`, table ID `TP-N42  ` | OEM ID: the one every Lenovo table carries here. Table ID: derived from Lenovo's pattern (`TP-` and the BIOS prefix, `N42`); unsupported by any T14s ACPI dump |
| T14s 58 Wh battery, 32 GB LPDDR5x (run at 8448 MT/s) | cited: Lenovo PSREF [ThinkPad T14s Gen 6 Qualcomm spec](https://psref.lenovo.com/syspool/Sys/PDF/ThinkPad/ThinkPad_T14s_Gen_6_Qualcomm/ThinkPad_T14s_Gen_6_Qualcomm_Spec.pdf) (58Wh; "installed memory is LPDDR5x-8533 but runs as LPDDR5x-8448") |
| Surface Laptop 7: manufacturer `Microsoft Corporation`, product and board `Microsoft Surface Laptop, 7th Edition`, family `Surface`, SKU `Surface_Laptop_7th_Edition_2036`, version `124I:00108T:...`, firmware `175.327.235` 06/24/2026, processor X1P64100, 3.40 GHz | cited: hardware report of one unit, [omarchy-hardware-reports PR 24](https://github.com/turbineBMW/omarchy-hardware-reports/pull/24) (a Windows-side SMBIOS read). The version string encodes that unit's configuration and the SKU number differs by configuration |
| Surface processor string `Snapdragon(R) X Plus - X1P64100 - Qualcomm(R) Oryon(TM) CPU` | derived from the T14s string's pattern; the report only gives Windows' name `Snapdragon(R) X 10-core X1P64100 @ 3.40 GHz` |
| Surface battery 54 Wh (13.8 inch) | cited: the Wikipedia entry for the 7th Edition via [Wikiwand](https://www.wikiwand.com/en/articles/Surface_Laptop_7th_Edition) (54 Wh, 13.8 inch; 66 Wh, 15 inch). 16 GB: RTINGS' reviewed configuration |
| Surface ACPI `MSFT  ` / `SURFACE ` | unsupported (no dump found); the ID is Microsoft's registered one, the table ID is made up |
| Dell: manufacturer `Dell Inc.`, product `XPS 13 9345`, version "Not Specified" | cited second-hand: a web search reported dmidecode output in a May 2026 Ubuntu Launchpad bug for this laptop (manufacturer `Dell Inc.`, product `XPS 13 9345`, version `Not Specified`); the bug page itself could not be opened to check it. Dell's [spec page](https://www.dell.com/en-us/shop/laptops/snapdragon/spd/xps-13-9345-laptop) and the [Linux devicetree](https://gbmc.googlesource.com/linux/+/ccd1cdca5cd433c8a5dff78b69a79b31d9b77ee1/arch/arm64/boot/dts/qcom/x1e80100-dell-xps13-9345.dts) (`model = "Dell XPS 13 9345"`) agree on the name |
| Dell family `XPS`, board product `XPS 13 9345`, SKU left empty | unsupported: Dell's real board code and SKU were not found |
| Dell BIOS `2.12.0`, 04/23/2026 | cited: Dell security advisory [DSA-2026-035](https://www.dell.com/support/kbdoc/en-in/000412304/dsa-2026-035) (the version and date that fix the XPS 13 9345); it is a release, not a dump of one machine |
| Dell processor string `Snapdragon(R) X Elite - X1E80100 - Qualcomm(R) Oryon(TM) CPU`, 3417 MHz | derived (T14s's pattern); Dell's spec page gives X1E-80-100, 12 cores, 3.4 GHz all-core, 4 GHz boost |
| Dell 55 Wh battery, 16 GB LPDDR5X 8448 MT/s | cited: [Dell tech specs](https://www.dell.com/en-us/shop/laptops/snapdragon/spd/xps-13-9345-laptop) |
| Dell ACPI `DELL  ` / `XPS9345 ` | the ID is Dell's; the table ID is made up |
| Serial numbers: Lenovo `PF` + 6, Dell 7 capitals or digits, Surface 12 digits | Dell: its support pages call the Service Tag seven alphanumeric characters. Surface: Microsoft's [serial number page](https://support.microsoft.com/help/4023480) says 12 digits or 14 alphanumeric characters. Lenovo: the shape the default machine already has |
| Battery maker `LGC` (Lenovo), `DELL`, `Microsoft` and serial `0001` | unsupported: no public dump of these laptops' battery strings was found; the maker words are the least specific that fit |
| Memory maker and part: "Not Specified" | unsupported: the memory chips of these laptops are not published |
| Battery capacities as seen by the guest | the design capacity is the cited Wh; the last full capacity is made up (97% of it, as a used battery) |
| BIOS date/versions of the Intel models, and everything else not listed | unchanged |

#### The devices, from hardware revision 4

A machine of a laptop profile with [hardware revision](#the-hardware-revision) 4 and an identity of its own also has:

| Device | What it is | Source |
|---|---|---|
| Drive | Samsung PM9B1: `SAMSUNG MZVL4512HBLU-00B07`, 144d:a80b, Samsung's subsystem NQN; 256 GB and 1 TB models for disks of those sizes; the disk keeps the size the machine has | cited: [Notebookcheck](https://www.notebookcheck.net/Microsoft-Surface-Laptop-7-13-8-Copilot-review-Thanks-to-Snapdragon-X-Elite-finally-a-serious-MacBook-Air-competitor.857051.0.html) found a 512 GB PM9B1 in a Surface Laptop 7. For the other two laptops unsupported. The serial number's shape and the 256 GB and 1 TB model strings are unsupported; the firmware revision is still the 970 EVO Plus's |
| Host bridge | 17cb:0111 | cited: `pci.ids` names it the SC8380XP (Snapdragon X) PCIe root complex |
| USB controller | 17cb:0115 | unsupported: the laptop's USB is part of the chip and not on PCI. The ID is one `pci.ids` gives to nothing; drivers take the controller by its class |
| Sound controller | 8086:51ca, Intel's | Linux's `snd_hda_intel` takes HD Audio by class from Intel, AMD, ATI and NVIDIA only (`modinfo`), so a Qualcomm ID would mean no sound |
| Subsystem vendor of the last three | Microsoft 1414, Lenovo 17aa, Dell 1028 | the maker's PCI vendor ID |
| Network | the TP-Link USB adapter; no Intel network card. `--nic intel` still gives the card. The adapter's cable is not replugged after the Mac sleeps or its routes change, so a Linux guest does not ask for the time or its address again then | a Snapdragon laptop's network is Qualcomm Wi-Fi, which notvm does not have |
| Display function (`--stealth`) | none | the laptop's GPU is not on PCI |

A machine that existed before keeps what it had. Still not the laptop's: the sound codec's subsystem (Lenovo's), the
virtio GPU's subsystem (`--gpu`), the keyboard and pointing devices on USB, and there is no Wi-Fi, camera or sensor.

### What stays Apple's whatever the profile says

The profile makes a detector that compares *names with each other* agree. It does not make the processor a Qualcomm one:

- The `ID_AA64*` feature registers (`ID_AA64ISAR0/1`, `ID_AA64MMFR*`, `ID_AA64PFR*`, `ID_AA64DFR0` apart from the PMU
  version notvm sets): the Mac's own, so the features Linux lists in `lscpu` (`atomics fphp asimdhp cpuid`, no SVE) are
  an Apple core's, not an Oryon's (which has other ones), and they disagree with the MIDR.
- `CTR_EL0`, `CLIDR_EL1`, the cache sizes and topology: Apple's cache line sizes, and notvm's own clusters of four
  cores sharing 16 MB of L2 (`lscpu` shows `L1d 512 KiB (4 instances)`, `L2 16 MiB (1 instance)`), which a 12-core Oryon
  does not have either (its cache layout was not looked up).
- The counter (24 MHz, the Mac's; a Snapdragon X system's frequency was not looked up), the GIC (notvm's GICv3 and its layout, not the one a Snapdragon laptop's firmware describes), the memory map, PSCI over SMC, and the timing of
  everything.
- The host is an M3 Max; the MIDR says Oryon, so a detector that reads the feature registers and the MIDR finds two
  different families, exactly as it already finds an Apple MIDR on an M3 Max's registers.

### What was tried with `MIDR_EL1`

`hv_vcpu_set_sys_reg(HV_SYS_REG_MIDR_EL1)` works on this Mac (macOS 26.6, M3 Max): notvm has always used it for the Apple
value, and the guest reads what was set (`lscpu`: `Vendor ID: Qualcomm`, `Model name: Oryon`, `CPU variant 0x1`,
`part 0x001`; dmesg: `Booting Linux on physical CPU 0x0 [0x511f0010]`).

Linux turns errata workarounds on and off by MIDR, so each profile was booted in the Debian 13 lab guest (kernel
6.12.122, a `cp -c` clone of the lab machine, 4 vCPUs, 4 GiB) three ways: the usual machine, the profile with the Apple
MIDR, and the profile with its own. `dmesg` was reduced to every line about processors, features, errata, mitigations,
alternatives, timers, caches, warnings and faults (124 distinct lines) and compared:

- For all three profiles the profile with the Apple MIDR and the usual machine differ only in the DMI and ACPI lines
  that the profile is for; with `--midr profile` the 124 processor lines are the same too, except the lines that print
  the MIDR itself (`Booting Linux on physical CPU ... [0x511f0010]` and the three secondaries).
- `CPU features: detected: ...` (the same 21 lines, among them Spectre-BHB, Spectre-v4, LSE, PAN, BTI, CNP, E0PD),
  the `Spectre v2: CSV2, but not BHB`, `Spec store bypass: Vulnerable` lines of `lscpu` and the errata lines (none) did
  not change: this kernel has no workaround keyed to Oryon, and none that the Apple MIDR enabled went away.
- No warning, oops, firmware complaint or failed unit was new. The one warning, `regulatory.db` failing to load, is in the
  usual machine too.
- A soak: the T14s profile with its MIDR ran `stress-ng` (4 CPU, 2 VM, 2 matrix stressors, 120 s: 8 passed, 0 failed),
  and a reboot of the guest, with no new line in `dmesg` and `journalctl -k -p warning`.

So the MIDR change ships for Linux machines (the app passes `--midr profile` for them). Limits of this test: one kernel.
A kernel newer than 6.12 that has Oryon-specific workarounds or feature handling keyed to `MIDR_QCOM_ORYON_X1` may do
something else when it sees one (for instance enabling a workaround for a core whose bug the Apple core does not
have, or trusting a feature that this core's registers say it lacks); that was not tried, nor was Ubuntu (which hung at
boot as an X13s, matching a laptop by its name, so a distribution that picks a Snapdragon devicetree or driver set by
DMI name may do the same for the T14s or the Surface), nor Fedora, Arch or any BSD.

**Windows** reads `MIDR_EL1` as well (to pick processor-specific workarounds, and its Qualcomm-specific drivers key off
the platform, not the MIDR), and cannot be tried here: the Windows machines were only run as far as the installer. So
for Windows machines the app leaves the Apple MIDR in unless "Report the laptop's Qualcomm processor ID" is switched on
(off by default, with a note), and the command line takes `--midr profile` only when asked.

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
