# The scorecard

`notvm scorecard` runs the usual virtualization detectors inside a running Linux machine and prints a table of PASS,
FAIL and INFO with the line of evidence each was judged on, so that "tries not to look like a VM" can be measured, again
and again, by anyone. This page holds the results of one run per profile. **The failures are left in.**

## Results

Run on 26 December 2026 with notvm `1.1.0 (a5f985a6d6bb)` (a build of the 1.2 work), on an Apple M3 Max, in the Debian 13
lab guest ([lab-vm.md](lab-vm.md); kernel 6.12.121, arm64) with 4 GiB, over the serial console, a fresh `cp -c` clone of
the same disk for each profile, one machine at a time, no window. Every machine is a new one (hardware revision 4,
[the hardware revision](stealth.md#the-hardware-revision)) with as many processors as the part it names has: 12 for the
default machine and both `--stealth` runs (`--cpus 12`), and each laptop's own number for the three laptops, which are a
`--profile` file with `preset = "<id>"` and `--midr profile` ([Arm laptop profiles](stealth.md#arm-laptop-profiles)).
"default" is a machine started with no stealth option. The guest was set to start without its desktop and sound
services, so that nothing played through the Mac.

The **default** and **dell-xps-13-9345** columns are a later run, on 26 December 2026 (UTC) with
`1.2.0 (cf908cc36b99)`, on machines with the
[firmware](firmware.md#two-firmwares) of hardware revision 7, which that build still called 5: 12 processors, `--screen 1280x800` (BGRT needs a screen), over ssh, muted, the
disk grown to the size its drive's name says. On both, the only row that changed is the UEFI boot entry's. A control run
of the default machine at revision 4, the same way, still failed it with `UiApp`. The other four columns were not run
again.

| Check | default | `--stealth` | `--stealth --gpu` | surface-laptop-7 | thinkpad-t14s-gen-6 | dell-xps-13-9345 |
|---|---|---|---|---|---|---|
| systemd-detect-virt says none | PASS | PASS | PASS | PASS | PASS | PASS |
| virt-what prints nothing | PASS | PASS | PASS | PASS | PASS | PASS |
| no virtual-machine strings in dmidecode | **FAIL** | **FAIL** | **FAIL** | PASS | PASS | PASS |
| no virtual-machine strings in /sys/class/dmi/id | PASS | PASS | PASS | PASS | PASS | PASS |
| lscpu has no Hypervisor vendor line | PASS | PASS | PASS | PASS | PASS | PASS |
| lscpu processor identity | INFO | INFO | INFO | INFO | INFO | INFO |
| no hypervisor flag in /proc/cpuinfo | PASS | PASS | PASS | PASS | PASS | PASS |
| SMBIOS processor, lscpu and MIDR name one maker | PASS | PASS | PASS | PASS | PASS | PASS |
| the core count fits the claimed machine | PASS | PASS | PASS | PASS | PASS | PASS |
| the claimed laptop exists with an Arm processor | **FAIL** | **FAIL** | **FAIL** | PASS | PASS | PASS |
| an Arm SoC has no CPU socket in SMBIOS | PASS | PASS | PASS | PASS | PASS | PASS |
| no virtual vendor on the PCI bus | PASS | PASS | **FAIL** | PASS | PASS | PASS |
| the PCI devices | INFO | INFO | INFO | INFO | INFO | INFO |
| no virtio devices on the guest | PASS | PASS | **FAIL** | PASS | PASS | PASS |
| no virtual vendor on the USB bus | PASS | PASS | PASS | PASS | PASS | PASS |
| dmesg has no Hypervisor\|virtual\|QEMU\|KVM\|virtio\|Apple | **FAIL** | **FAIL** | **FAIL** | **FAIL** | **FAIL** | **FAIL** |
| how the kernel was started (dmesg) | INFO | INFO | INFO | INFO | INFO | INFO |
| nothing in /sys/hypervisor, no device-tree hypervisor node | PASS | PASS | PASS | PASS | PASS | PASS |
| no virtual-machine kernel modules loaded | PASS | PASS | **FAIL** | PASS | PASS | PASS |
| no virtual OEM ID in the ACPI tables | PASS | PASS | PASS | PASS | PASS | PASS |
| a laptop has a plausible battery | PASS | PASS | PASS | PASS | PASS | PASS |
| power supplies | INFO | INFO | INFO | INFO | INFO | INFO |
| thermal zones exist and report a temperature | PASS | PASS | PASS | PASS | PASS | PASS |
| the guest's wall clock matches the host's within 30 s | PASS | PASS | PASS | PASS | PASS | PASS |
| an RTC exists and agrees with the system clock | PASS | PASS | PASS | PASS | PASS | PASS |
| the counter and uptime | INFO | INFO | INFO | INFO | INFO | INFO |
| the MAC has a real maker's OUI | PASS | PASS | PASS | PASS | PASS | PASS |
| the disk has a real model and serial, and the size its name says | PASS | PASS | PASS | PASS | PASS | PASS |
| no virtual-machine names inside the ACPI tables | PASS | PASS | PASS | PASS | PASS | PASS |
| SMBIOS has the structures a laptop's firmware has | PASS | PASS | PASS | PASS | PASS | PASS |
| SMBIOS records agree with each other | PASS | PASS | PASS | PASS | PASS | PASS |
| UEFI boot entries and firmware vendor are a vendor's, not EDK II's | PASS | **FAIL** | **FAIL** | **FAIL** | **FAIL** | PASS |
| NVMe identify data looks like the drive it names | PASS | PASS | PASS | PASS | PASS | PASS |
| a TPM 2.0 is present and is not a software TPM | PASS | PASS | PASS | PASS | PASS | PASS |
| NVMe, USB, display and audio controllers have a PCI Express capability | **FAIL** | **FAIL** | **FAIL** | **FAIL** | **FAIL** | **FAIL** |
| no virtual-machine strings in USB descriptors (lsusb -v) | PASS | PASS | PASS | PASS | PASS | PASS |
| the processors have frequency scaling (cpufreq) | PASS | PASS | PASS | PASS | PASS | PASS |
| a laptop has a screen backlight, Wi-Fi, Bluetooth, a camera or sound | INFO | **FAIL** | INFO | INFO | INFO | INFO |
| serial numbers and UUID are a machine's own, not placeholders or a shared default | PASS | PASS | PASS | PASS | PASS | PASS |
| timing of a trapping access (PCI config read, ns per read) | INFO | INFO | INFO | INFO | INFO | INFO |
| the temperature moves with load | INFO | INFO | INFO | INFO | INFO | INFO |
| **Total** | 29 PASS, **4 FAIL**, 8 INFO | 28 PASS, **6 FAIL**, 7 INFO | 25 PASS, **8 FAIL**, 8 INFO | 30 PASS, **3 FAIL**, 8 INFO | 30 PASS, **3 FAIL**, 8 INFO | 31 PASS, **2 FAIL**, 8 INFO |

Every row's evidence, per profile, is in [scorecard/](scorecard/): `default.md`, `stealth.md`, `stealth-gpu.md`,
`surface-laptop-7.md`, `thinkpad-t14s-gen-6.md` and `dell-xps-13-9345.md`, each with a `.json` beside it. The commit in
those files is the one the binary was built from. The table this one replaces was from 0.8.0, with 30 checks
and 4 processors in every machine; it is in the history of this file.

The three laptop runs were made while their preset still set a 512.1 GB drive (476 GiB in their disk line). The drive now
keeps the size the machine has, so the same machine reads 465 GiB.

## What each FAIL means

**Every profile**

- **`HYP mode not available` in dmesg.** Any kernel started at EL1 prints it, on some real firmware too
  ([Known residual tells](stealth.md#known-residual-tells)).
- **`UiApp` among the UEFI boot entries** (the four columns of revision 4). EDK II's own menu, by the name EDK II gives
  it. From revision 7 the firmware calls it `Setup`.
- **The sound controller has no PCI Express capability** (nor the Intel display function with `--stealth`, nor the
  virtio display with `--gpu`). The drive and the USB controller have one.

**The default machine and both `--stealth` runs**, which are a ThinkPad X1 Carbon with an Apple processor:

- **`Apple M2 Max` in dmidecode.** It is true, and no X1 Carbon has one.
- **The claimed laptop has no Arm processor** (`product-arch`). The X1 Carbon is an Intel machine. The check knows a short
  list of real Arm laptops, written in the script. Both are fixed by choosing one of the three laptop profiles.

**`--stealth` alone: no camera, sound or other laptop hardware.** The machine has a sound controller, but Linux's driver
did not bind to it in this run (`lspci -k` names no driver for it, and there is no sound card); the run without
`--stealth` has one. What differs is the Intel display function at 00:02.0, which Intel's sound driver is known to look
for. Fixed from hardware revision 4 on, after this run (see [stealth.md](stealth.md)); a machine of an earlier revision
still has no sound.

**`--stealth --gpu`: the display adapter is a virtio GPU** (four more FAILs). `lspci` lists "Red Hat, Inc. Virtio 1.0
GPU", there is a device under `/sys/bus/virtio`, the `virtio_gpu` module loads and dmesg names virtio. See
[Stealth with 3D](stealth.md#stealth-with-3d): as long as the adapter is virtio, a guest sees it.

## What a PASS does not say

The checks look for virtual vendors and for names that contradict each other. A detector that knows what a given laptop
has would still notice:

- On a laptop profile the host bridge and USB controller say Qualcomm and the drive is an OEM one, but the sound
  controller is Intel's (Linux's driver would not take it otherwise) and no Snapdragon laptop has a PCI sound or USB
  controller at all. The default machine's network card is still Intel's 82540EM.
- The feature registers, cache layout and timer are the Mac's ([what stays Apple's](stealth.md#what-stays-apples-whatever-the-profile-says)).

## What the INFO lines say

- **The timing probe** reads a PCI config register through sysfs 20,000 times: each read is a trapped access, which a
  virtual machine handles in the hypervisor. It took 1.4 to 1.6 microseconds in the six runs, against 0.13 to 0.16 for a
  plain system call. A physical config read is around a microsecond, so the number neither convicts nor clears the
  machine ([Timing](stealth.md#timing)).
- **The counter and uptime.** A small program the scorecard takes into the guest reads the generic timer: 24 MHz, a
  count that was 3 to 4 seconds ahead of the kernel's uptime (the firmware's time: the counter starts when the machine
  does, not when the Mac did), and 8 to 10 ns for a read.
- **The temperature follows the load** after three seconds of work on every processor.

## Not run

- **pafish and al-khaser are Windows programs and were not run.** They need a Windows guest and a person. Their output
  belongs in this page too, dated, with the failures kept.
- Only Linux was scored, one distribution and kernel; no desktop was running.
- Timing across the whole machine, the processor's feature registers against its model, the monitor's EDID and Wi-Fi are
  not checked.

## Running it

```sh
# over the serial console: no network or ssh needed in the guest
notvm --serial-socket /tmp/serial.sock ...                  # the machine
notvm scorecard --serial /tmp/serial.sock > scorecard.md    # a shell is logged in on its console
printf '%s\n' "$PASSWORD" | notvm scorecard --serial /tmp/serial.sock --user me --password-stdin

# over ssh: a machine started with --forward 2222:22 (or the lab's: scripts/lab-vm.sh start)
notvm scorecard --ssh lab@127.0.0.1:2222 -i ~/notvm-lab/key --json > scorecard.json

# a machine that runs without a forward: ask it for one (stays until the machine stops)
notvm scorecard ~/disk.img --user lab -i ~/.ssh/id_ed25519
```

The guest needs `sh`, a system that puts a login or a shell on its serial console (or ssh by key), and for every check to
run passwordless `sudo` and `apt install dmidecode pciutils usbutils virt-what nvme-cli efibootmgr` (plus `ieee-data`
for the MAC's maker); a tool that is not there is mostly an INFO line that says so. `scripts/scorecard.sh` is the whole
of the checks and is built into the program; it can be run by hand in any Linux machine, a real laptop included, and on
one it shows what a PASS looks like. `scripts/scorecard-counters.c` is the program for the counters
(`scripts/build-scorecard-counters.sh` builds it). The scorecard changes nothing in the guest, except that it burns the
processors for three seconds.
