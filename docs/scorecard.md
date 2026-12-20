# The scorecard

`notvm scorecard` runs the usual virtualization detectors inside a running Linux machine and prints a table of PASS,
FAIL and INFO with the line of evidence each was judged on, so that "tries not to look like a VM" can be measured, again
and again, by anyone. This page holds the results of one run per profile. **The failures are left in.** The checks are
not tuned to pass, and nothing in notvm was changed to make a number better.

## Results

**Version: notvm 0.8.0.** Everything in the table below, and the files in [scorecard/](scorecard/), is from 0.8.0, run on
17 December 2026 with the 30 checks `scripts/scorecard.sh` had then. It has not been rerun for 0.9.0 or 1.0.0. The script
has since gained eleven checks, and the hardware has changed (battery, SMBIOS, NVMe, PCI Express); a later run on the
default machine, on a different guest and with the later script, is described in the
[audit of 2026-12-20](stealth.md#audit-of-2026-12-20), and it is not in this table.

Run on 2026-12-17 with notvm `0.8.0 (7d2a3019d1db)` (what `notvm --version` printed), on an Apple M3 Max with macOS 26.6.2, in the Debian 13 lab
guest ([lab-vm.md](lab-vm.md); kernel 6.12.122, arm64) with 4 vCPUs and 4 GiB, a fresh `cp -c` clone of the same disk
for each profile, one machine at a time, no window. The tools the checks need (`dmidecode`, `virt-what`, `ieee-data`;
`lspci`, `lsusb`, `lscpu` and `perl` were there) were installed in the disk before it was cloned. The three laptop
runs are a `--profile` file with `preset = "<id>"` and `--midr profile`
([Arm laptop profiles](stealth.md#arm-laptop-profiles)); "default" is a machine started with no stealth option at all.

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
| the core count fits the claimed machine | **FAIL** | **FAIL** | **FAIL** | **FAIL** | **FAIL** | **FAIL** |
| the claimed laptop exists with an Arm processor | **FAIL** | **FAIL** | **FAIL** | PASS | PASS | PASS |
| an Arm SoC has no CPU socket in SMBIOS | **FAIL** | **FAIL** | **FAIL** | PASS | PASS | PASS |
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
| the counter and uptime (the raw counter cannot be read from a shell) | INFO | INFO | INFO | INFO | INFO | INFO |
| the MAC has a real maker's OUI | PASS | PASS | PASS | PASS | PASS | PASS |
| the disk has a real model and serial, and the size its name says | **FAIL** | **FAIL** | **FAIL** | **FAIL** | **FAIL** | **FAIL** |
| timing of a trapping access (PCI config read, ns per read) | INFO | INFO | INFO | INFO | INFO | INFO |
| the temperature moves with load | INFO | INFO | INFO | INFO | INFO | INFO |
| **Total** | 17 PASS, **6 FAIL**, 7 INFO | 17 PASS, **6 FAIL**, 7 INFO | 14 PASS, **9 FAIL**, 7 INFO | 20 PASS, **3 FAIL**, 7 INFO | 20 PASS, **3 FAIL**, 7 INFO | 20 PASS, **3 FAIL**, 7 INFO |

Every row's evidence, per profile, is in [scorecard/](scorecard/): `default.md`, `stealth.md`, `stealth-gpu.md`,
`surface-laptop-7.md`, `thinkpad-t14s-gen-6.md` and `dell-xps-13-9345.md`, each with a `.json` beside it. The commit in
those files is the one the binary was built from; `scripts/scorecard.sh` has not changed since.

## What each FAIL means

**dmidecode finds "Apple" (default, `--stealth`, `--stealth --gpu`).** The SMBIOS processor record of these machines
says `Apple M2 Max`, and "apple" is on the list of words that give a machine away. It is true: the default machine is a
Lenovo ThinkPad that has an Apple processor. The three laptop profiles name a Qualcomm part instead and pass. Fixable by
choosing a profile; the default keeps its identity to the byte on purpose, so it stays.

**The ThinkPad X1 Carbon has an Arm processor (`product-arch`, same three).** No such laptop exists: the X1 Carbon is an
Intel machine. The check knows a short list of real Arm laptops (it is written in the script, and includes the three
profiles' models, which are real) and flags any other Lenovo, Dell, HP, Microsoft, ASUS, Acer or Samsung model on an
arm64 processor, so a real Arm laptop that is not on the list would also FAIL. Same remedy and reason as above.

**An Arm SoC with a socket (`smbios-socket`, same three).** The default processor record says "Upgrade: Socket
LGA2011-3", an Intel server socket. The laptop profiles leave the socket out. Same remedy and reason.

**The core count (all six).** The SMBIOS core count equals the machine's own count (4, as the lab was run to keep the Mac
cool), but the processor named has 12 cores (Apple M2 Max, X1E78100, X1E80100) or 10 (X1P64100), and no laptop with
that part has 4. This is a property of this run, not of the profiles: a profile starts with the part's own number of
cores unless `--cpus` says otherwise. A run with 10 or 12 vCPUs should pass; it was **not** done here.

**dmesg: `kvm [1]: HYP mode not available` (all six).** The guest kernel is entered at EL1, and Linux says so, in a line
with "KVM" in it, which the dmesg pattern catches. [Known residual tells](stealth.md#known-residual-tells) notes that
real firmware that drops to EL1 prints it too, so a detector cannot be sure; it is the one FAIL every profile has, and
notvm cannot remove it without starting the guest at EL2 (`--nested` may do that; it is a different machine and was
not run here). Unfixable in the current design.

**The disk (all six).** The disk is called "Samsung SSD 970 EVO Plus 500GB" and the lab's is 40 GB (`disk_bytes` in
`lab.profile`; a machine whose profile says nothing is given 500 GB). A setting of the lab, not of notvm, and fixed by
a disk of 500 GB. It stays a FAIL here because that is what the lab machine showed. (The serial number is a made-up one
in Samsung's shape; the check only asks that there is one.)

**`--stealth --gpu`: the display adapter is a virtio GPU (four more FAILs).** `--gpu` is a virtio-gpu, so `lspci` lists
"Red Hat, Inc. Virtio 1.0 GPU", there is a device under `/sys/bus/virtio`, the `virtio_gpu` module loads, and dmesg names
virtio on four lines. This is documented ([Stealth with 3D](stealth.md#stealth-with-3d)): a guest sees that the adapter is
virtual, and as long as the GPU is virtio, it will. Unfixable with `--gpu`; `--stealth` alone gives a USB display
adapter instead, which none of these checks objects to.

## What the INFO lines say

- **The timing probe** reads a PCI config register through sysfs 20,000 times: each read is a trapped access to the
  PCIe config window, which a virtual machine has to handle in the hypervisor. It took 1.65 to 2.04 microseconds per
  read in the six runs (a plain system call took about 0.36). A physical PCIe config read is around a microsecond,
  so the number neither convicts nor clears the machine; [Timing](stealth.md#timing) has the exit costs measured
  directly. It is not an instruction loop: a program cannot make most trapping instructions (`mrs` of the physical
  counter, for one) from Linux userspace, so a device register is what it can reach.
- **The counter and uptime** shows the guest's uptime and the kernel's timer lines. The raw counter register cannot be
  read from a shell, so "the counter starts at zero" is **not** checked here, only that uptime and the clocks are sane
  ([Timing](stealth.md#timing) says what notvm does).
- **The temperature follows the load**: the one thermal zone read 2 to 5 degrees higher after three seconds of
  work on every processor, in every run.
- **The PCI devices** (an NVMe controller, an Intel 82540EM network card and an Intel USB controller, in every profile
  but `--stealth --gpu`, which adds the graphics) are not a list that agrees with a Qualcomm laptop; the check
  looks for virtual vendors only, so a detector that knows what a Snapdragon laptop has would still notice. See
  [Intel parts under an Apple processor](stealth.md#intel-parts-under-an-apple-processor).

## Not run

- **pafish and al-khaser are Windows programs and were not run.** They need a Windows guest and a person. To do by
  hand in a Windows machine: `pafish.exe` and `al-khaser.exe` (they look at the processor, the BIOS and registry, devices, and timing). Their
  output belongs in this page too, dated, with the failures kept.
- Only Linux guests with `ssh` and `sh` can be scored; a machine over the serial console alone is not supported.
- **Only 4 vCPUs and 4 GiB were run** (see the core count above), and only the laptop profiles with a Linux kernel
  and `--midr profile`; Windows guests have not been scored.
- The checks cover what a program in the guest can read from the usual places. Timing across the whole machine,
  the processor's feature registers against its model, the monitor's EDID, sound, and Wi-Fi are not checked.

## Running it

```sh
# a machine started with --forward 2222:22 (or the lab's: scripts/lab-vm.sh start)
notvm scorecard --ssh lab@127.0.0.1:2222 -i ~/notvm-lab/key --profile-name "default" > scorecard.md
notvm scorecard --ssh lab@127.0.0.1:2222 -i ~/notvm-lab/key --json > scorecard.json

# a machine that runs without a forward: ask it for one (stays until the machine stops)
notvm scorecard ~/disk.img --user lab -i ~/.ssh/id_ed25519
```

It needs ssh into the guest by key, `sh`, and for every check to run, passwordless `sudo` and
`apt install dmidecode pciutils usbutils virt-what` (plus `ieee-data` for the MAC's maker); a tool that is
not there is an INFO line that says so. `scripts/scorecard.sh` is the whole of the checks and is built into the
program; it can be run by hand in any Linux machine, a real laptop included, and on one it shows what a PASS looks
like. The scorecard reads the guest and changes nothing, except that it burns the processors for three seconds.
