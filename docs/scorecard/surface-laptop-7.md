# notvm scorecard

- notvm: 1.1.0 (a5f985a6d6bb)
- date: 2026-12-26 (UTC)
- profile: surface-laptop-7
- kernel: Linux 6.12.121+deb13-arm64
- guest: aarch64, 10 logical processors, Debian GNU/Linux 13 (trixie)

**30 PASS, 3 FAIL, 8 INFO**

| Result | Check | Evidence |
|---|---|---|
| PASS | systemd-detect-virt says none | `none` |
| PASS | virt-what prints nothing | `(nothing)` |
| PASS | no virtual-machine strings in dmidecode | `Version: 175.327.235 Manufacturer: Microsoft Corporation Product Name: Microsoft Surface Laptop, 7th Edition Version: 124I:00108T:000M:0000000F:0B:10C:10M:02D:03U:07T:2R:21S:0A:0 Manufacturer: Microsoft Corporation Product Name: Microsoft Surface Laptop, 7th Edition` |
| PASS | no virtual-machine strings in /sys/class/dmi/id | `sys_vendor=Microsoft Corporation;product_name=Microsoft Surface Laptop, 7th Edition;product_version=124I:00108T:000M:0000000F:0B:10C:10M:02D:03U:07T:2R:21S:0A:0;product_sku=Surface_Laptop_7th_Edition_2036;product_family=Surface;bios_vendor=Microsoft Corporation;bios_version=175.327.235;bios_date=06/24/2026;board_vendor=Microsoft Corporation;board_name=Microsoft Surface Laptop, 7th Edition;chassis_vendor=Microsoft Cor` |
| PASS | lscpu has no Hypervisor vendor line | `none; Architecture: aarch64 Vendor ID: Qualcomm Model name: Oryon` |
| INFO | lscpu processor identity | `CPU(s): 10 Vendor ID: Qualcomm Model name: Oryon Model: 0 Thread(s) per core: 1 Core(s) per socket: 10 Socket(s): 1 BogoMIPS: 48.00` |
| PASS | no hypervisor flag in /proc/cpuinfo | `no 'hypervisor' flag; CPU implementer : 0x51 CPU part : 0x001` |
| PASS | SMBIOS processor, lscpu and MIDR name one maker | `SMBIOS: Manufacturer: Qualcomm Technologies Inc Version: Snapdragon(R) X Plus - X1P64100 - Qualcomm(R) Oryon(TM) CPU \| lscpu: Oryon\| MIDR_EL1: 0x00000000511f0010 implementer: qualcomm` |
| PASS | the core count fits the claimed machine | `10 logical processors; SMBIOS Core Count: 10; the claimed part has: 10` |
| PASS | the claimed laptop exists with an Arm processor | `Microsoft Corporation Microsoft Surface Laptop, 7th Edition 124I:00108T:000M:0000000F:0B:10C:10M:02D:03U:07T:2R:21S:0A:0 Surface is a known Arm model` |
| PASS | an Arm SoC has no CPU socket in SMBIOS | `SMBIOS processor Upgrade: None` |
| PASS | no virtual vendor on the PCI bus | `4 devices, none virtual; 00:00.0 Host bridge [0600]: Qualcomm Technologies, Inc SC8380XP PCIe Root Complex [Snapdragon X / X \|00:01.0 Non-Volatile memory controller [0108]: Samsung Electronics Co Ltd NVMe SSD Controller PM9B1 \|00:03.0 USB controller [0c03]: Qualcomm Technologies, Inc Device [17cb:0115] (rev 01)\|00:05.0 Audio device [0403]: Intel Corporation Raptor Lake-P/U/H cAVS [8086:51ca] (rev 01)\|` |
| INFO | the PCI devices | `00:00.0 Host bridge [0600]: Qualcomm Technologies, Inc SC8380XP PCIe Root Complex [Snapdra\|00:01.0 Non-Volatile memory controller [0108]: Samsung Electronics Co Ltd NVMe SSD Control\|00:03.0 USB controller [0c03]: Qualcomm Technologies, Inc Device [17cb:0115] (rev 01)\|00:05.0 Audio device [0403]: Intel Corporation Raptor Lake-P/U/H cAVS [8086:51ca] (rev 01)\|` |
| PASS | no virtio devices on the guest | `no /sys/bus/virtio devices` |
| PASS | no virtual vendor on the USB bus | `ID 046d:c31c Logitech, Inc. Keyboard K120\|ID 04d9:a09f Holtek Semiconductor, Inc. E-Signal LUOM G10 Mechanical Gaming Mouse\|ID 2357:0602 TP-Link USB 10/100/1000 LAN\|ID 046d:c077 Logitech, Inc. Mouse\|` |
| FAIL | dmesg has no Hypervisor\|virtual\|QEMU\|KVM\|virtio\|Apple | `1 matching lines: kvm [1]: HYP mode not available\|` |
| INFO | how the kernel was started (dmesg) | `efi: EFI v2.7 by Microsoft Corporation\|ACPI: RSDP 0x00000008CF8D3018 000024 (v02 MSFT )\|SMBIOS 3.5.0 present.\|DMI: Microsoft Corporation Microsoft Surface Laptop, 7th Edition/Microsoft Surface Laptop, 7th Edition, BIOS 175.327.235 06/24/2026\|` |
| PASS | nothing in /sys/hypervisor, no device-tree hypervisor node | `/sys/hypervisor is empty, no hypervisor node` |
| PASS | no virtual-machine kernel modules loaded | `none of virtio, vmw, hv_, xen, vbox, 9p, vhost` |
| PASS | no virtual OEM ID in the ACPI tables | `10x MSFT;` |
| PASS | a laptop has a plausible battery | `BAT0: status=Discharging capacity=77% design_energy=54000000 design_charge= manufacturer=Microsoft model=BAT0 technology=Li-ion` |
| INFO | power supplies | `ADP1 BAT0 ; chassis type 10` |
| PASS | thermal zones exist and report a temperature | `1 zones: acpitz=45000` |
| PASS | the guest's wall clock matches the host's within 30 s | `skew 0s (taken when the script started)` |
| PASS | an RTC exists and agrees with the system clock | `rtc0 rtc-efi rtc-efi.0, off by 0s` |
| INFO | the counter and uptime | `freq=24000000 count=38 boot=35 read_ns=8 ; uptime 35.31s; first dmesg line: [ 0.000000] Booting Linux on physical CPU 0x0000000000 [0; clocksource: jiffies: mask: 0xffffffff max_cycles: 0xffffffff, max_idle_ns: 7645041785100000 ns\|arch_timer: cp15 timer(s) running at 24.00MHz (virt).\|clocksource: arch_sys_counter: mask: 0xffffffffffffff max_cycles: 0x588fe9dc0, max_idle_ns: 440795202592 ns\|` |
| PASS | the MAC has a real maker's OUI | `enx50c7bfa22b9a 50:c7:bf:a2:2b:9a (TP-LINK TECHNOLOGIES CO.,LTD.);` |
| PASS | the disk has a real model and serial, and the size its name says | `nvme0n1 model='SAMSUNG MZVL4512HBLU-00B07 ' serial='S65DNE0R701722 ' vendor='' 476 GiB;` |
| PASS | no virtual-machine names inside the ACPI tables | `10 tables, strings searched` |
| PASS | SMBIOS has the structures a laptop's firmware has | `types: 0 1 2 3 4 7 16 17 19 22 32 127` |
| PASS | SMBIOS records agree with each other | `BIOS ?/1.50; memory LPDDR5 Row Of Chips` |
| FAIL | UEFI boot entries and firmware vendor are a vendor's, not EDK II's | `; entries: UiApp FvVol(8a91c08e-7d9d-4933-84d6-901d\|` |
| PASS | NVMe identify data looks like the drive it names | `SAMSUNG MZVL4512HBLU-00B07 oacs=0x17 npss=0 nqn.1994-11.com.samsung:nvme:PM9B1:M.2:S65DNE0R701722` |
| PASS | a TPM 2.0 is present and is not a software TPM | `tpm0 v2 (manufacturer not read: apt install tpm2-tools)` |
| FAIL | NVMe, USB, display and audio controllers have a PCI Express capability | `00:05.0 Audio device: Intel Corporation Raptor Lake-P/U/H cAVS (rev 01` |
| PASS | no virtual-machine strings in USB descriptors (lsusb -v) | `none` |
| PASS | the processors have frequency scaling (cpufreq) | `/sys/devices/system/cpu/cpu0/cpufreq` |
| INFO | a laptop has a screen backlight, Wi-Fi, Bluetooth, a camera or sound | `present: audio; chassis 10` |
| PASS | serial numbers and UUID are a machine's own, not placeholders or a shared default | `serial 932442944649, disk S65DNE0R701722` |
| INFO | timing of a trapping access (PCI config read, ns per read) | `config read 1422 ns, plain read 158 ns, ratio 9 (a real PCIe read is under about 2000 ns; informational)` |
| INFO | the temperature moves with load | `acpitz 45000 -> 45600 millidegrees after 3 s on every processor` |
