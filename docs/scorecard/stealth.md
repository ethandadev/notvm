# notvm scorecard

- notvm: 1.1.0 (a5f985a6d6bb)
- date: 2026-12-26 (UTC)
- profile: stealth
- kernel: Linux 6.12.121+deb13-arm64
- guest: aarch64, 12 logical processors, Debian GNU/Linux 13 (trixie)

**28 PASS, 6 FAIL, 7 INFO**

| Result | Check | Evidence |
|---|---|---|
| PASS | systemd-detect-virt says none | `none` |
| PASS | virt-what prints nothing | `(nothing)` |
| FAIL | no virtual-machine strings in dmidecode | `Manufacturer: Apple Version: Apple M2 Max` |
| PASS | no virtual-machine strings in /sys/class/dmi/id | `sys_vendor=LENOVO;product_name=21HMCTO1WW;product_version=ThinkPad X1 Carbon Gen 11;product_sku=LENOVO_MT_21HM_BU_Think_FM_ThinkPad X1 Carbon Gen 11;product_family=ThinkPad X1 Carbon Gen 11;bios_vendor=LENOVO;bios_version=N3XET52W (1.27 );bios_date=09/12/2025;board_vendor=LENOVO;board_name=21HMCTO1WW;board_version=SDK0T76530 WIN;chassis_vendor=LENOVO;chassis_version=None;` |
| PASS | lscpu has no Hypervisor vendor line | `none; Architecture: aarch64 Vendor ID: Apple Model name: Avalanche-M2-Max` |
| INFO | lscpu processor identity | `CPU(s): 12 Vendor ID: Apple Model name: Avalanche-M2-Max Model: 0 Thread(s) per core: 1 Core(s) per socket: 12 Socket(s): 1 BogoMIPS: 48.00` |
| PASS | no hypervisor flag in /proc/cpuinfo | `no 'hypervisor' flag; CPU implementer : 0x61 CPU part : 0x039` |
| PASS | SMBIOS processor, lscpu and MIDR name one maker | `SMBIOS: Manufacturer: Apple Version: Apple M2 Max \| lscpu: Avalanche-M2-Max\| MIDR_EL1: 0x00000000610f0390 implementer: apple` |
| PASS | the core count fits the claimed machine | `12 logical processors; SMBIOS Core Count: 12; the claimed part has: 12` |
| FAIL | the claimed laptop exists with an Arm processor | `LENOVO 21HMCTO1WW ThinkPad X1 Carbon Gen 11 ThinkPad X1 Carbon Gen 11 is not one of the Arm laptops this check knows (Surface Laptop.*7th\|Surface Laptop 7\|Surface Pro.*11\|Surface Pro 11\|T14s Gen 6\|X13s\|XPS 13 9345\|Latitude 7455\|Inspiron 14 Plus 7441\|Yoga Slim 7x\|IdeaPad 5x\|Galaxy Book4 Edge\|OmniBook X\|EliteBook Ultra\|Vivobook S 15 S5507\|Zenbook A14), and the processor is arm64` |
| PASS | an Arm SoC has no CPU socket in SMBIOS | `SMBIOS processor Upgrade: None` |
| PASS | no virtual vendor on the PCI bus | `5 devices, none virtual; 00:00.0 Host bridge [0600]: Intel Corporation Raptor Lake-P 6p+8e cores Host Bridge/DRAM Controller \|00:01.0 Non-Volatile memory controller [0108]: Samsung Electronics Co Ltd NVMe SSD Controller SM981/\|00:02.0 VGA compatible controller [0300]: Intel Corporation Raptor Lake-P [Iris Xe Graphics] [8086:a\|00:03.0 USB controller [0c03]: Intel Corporation Alder Lake PCH USB 3.2 xHCI Host Controller` |
| INFO | the PCI devices | `00:00.0 Host bridge [0600]: Intel Corporation Raptor Lake-P 6p+8e cores Host Bridge/DRAM C\|00:01.0 Non-Volatile memory controller [0108]: Samsung Electronics Co Ltd NVMe SSD Control\|00:02.0 VGA compatible controller [0300]: Intel Corporation Raptor Lake-P [Iris Xe Graphic\|00:03.0 USB controller [0c03]: Intel Corporation Alder Lake PCH USB 3.2 xHCI Host Controll\|00:05.0 Audio device [0403]: Intel Corporation Raptor La` |
| PASS | no virtio devices on the guest | `no /sys/bus/virtio devices` |
| PASS | no virtual vendor on the USB bus | `ID 046d:c31c Logitech, Inc. Keyboard K120\|ID 04d9:a09f Holtek Semiconductor, Inc. E-Signal LUOM G10 Mechanical Gaming Mouse\|ID 2357:0602 TP-Link USB 10/100/1000 LAN\|ID 046d:c077 Logitech, Inc. Mouse\|` |
| FAIL | dmesg has no Hypervisor\|virtual\|QEMU\|KVM\|virtio\|Apple | `1 matching lines: kvm [1]: HYP mode not available\|` |
| INFO | how the kernel was started (dmesg) | `efi: EFI v2.7 by LENOVO\|ACPI: RSDP 0x00000008CF8D3018 000024 (v02 LENOVO)\|SMBIOS 3.5.0 present.\|DMI: LENOVO 21HMCTO1WW/21HMCTO1WW, BIOS N3XET52W (1.27 ) 09/12/2025\|` |
| PASS | nothing in /sys/hypervisor, no device-tree hypervisor node | `/sys/hypervisor is empty, no hypervisor node` |
| PASS | no virtual-machine kernel modules loaded | `none of virtio, vmw, hv_, xen, vbox, 9p, vhost` |
| PASS | no virtual OEM ID in the ACPI tables | `10x LENOVO/TP-N3H;` |
| PASS | a laptop has a plausible battery | `BAT0: status=Discharging capacity=71% design_energy=57000000 design_charge= manufacturer=LGC model=02DL029 technology=Li-ion` |
| INFO | power supplies | `ADP1 BAT0 ; chassis type 10` |
| PASS | thermal zones exist and report a temperature | `1 zones: acpitz=43800` |
| PASS | the guest's wall clock matches the host's within 30 s | `skew 1s (taken when the script started)` |
| PASS | an RTC exists and agrees with the system clock | `rtc0 rtc-efi rtc-efi.0, off by 0s` |
| INFO | the counter and uptime | `freq=24000000 count=35 boot=32 read_ns=10 ; uptime 32.18s; first dmesg line: [ 0.000000] Booting Linux on physical CPU 0x0000000000 [0; clocksource: jiffies: mask: 0xffffffff max_cycles: 0xffffffff, max_idle_ns: 7645041785100000 ns\|arch_timer: cp15 timer(s) running at 24.00MHz (virt).\|clocksource: arch_sys_counter: mask: 0xffffffffffffff max_cycles: 0x588fe9dc0, max_idle_ns: 440795202592 ns\|` |
| PASS | the MAC has a real maker's OUI | `enx50c7bfe7c2d4 50:c7:bf:e7:c2:d4 (TP-LINK TECHNOLOGIES CO.,LTD.);` |
| PASS | the disk has a real model and serial, and the size its name says | `nvme0n1 model='Samsung SSD 970 EVO Plus 500GB ' serial='S4EVNM0R463631J ' vendor='' 465 GiB;` |
| PASS | no virtual-machine names inside the ACPI tables | `10 tables, strings searched` |
| PASS | SMBIOS has the structures a laptop's firmware has | `types: 0 1 2 3 4 7 16 17 19 22 32 127` |
| PASS | SMBIOS records agree with each other | `BIOS 1.27/1.27; memory LPDDR5 Row Of Chips` |
| FAIL | UEFI boot entries and firmware vendor are a vendor's, not EDK II's | `; entries: UiApp FvVol(8a91c08e-7d9d-4933-84d6-901d\|` |
| PASS | NVMe identify data looks like the drive it names | `Samsung SSD 970 EVO Plus 500GB oacs=0x17 npss=0 nqn.1994-11.com.samsung:nvme:970EVOPlus:M.2:S4EVNM0R463631J` |
| PASS | a TPM 2.0 is present and is not a software TPM | `tpm0 v2 (manufacturer not read: apt install tpm2-tools)` |
| FAIL | NVMe, USB, display and audio controllers have a PCI Express capability | `00:02.0 VGA compatible controller: Intel Corporation Raptor Lake-P [Ir\|00:05.0 Audio device: Intel Corporation Raptor Lake-P/U/H cAVS (rev 01` |
| PASS | no virtual-machine strings in USB descriptors (lsusb -v) | `none` |
| PASS | the processors have frequency scaling (cpufreq) | `/sys/devices/system/cpu/cpu0/cpufreq` |
| FAIL | a laptop has a screen backlight, Wi-Fi, Bluetooth, a camera or sound | `chassis type 10 claims a laptop and none of the five is there` |
| PASS | serial numbers and UUID are a machine's own, not placeholders or a shared default | `serial PFFHK98K, disk S4EVNM0R463631J` |
| INFO | timing of a trapping access (PCI config read, ns per read) | `config read 1544 ns, plain read 145 ns, ratio 10 (a real PCIe read is under about 2000 ns; informational)` |
| INFO | the temperature moves with load | `acpitz 43800 -> 44500 millidegrees after 3 s on every processor` |
