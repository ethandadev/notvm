# notvm scorecard

- notvm: 0.8.0 (7d2a3019d1db)
- date: 2026-12-17 (UTC)
- profile: default machine (ThinkPad X1 Carbon Gen 11, no options)
- kernel: Linux 6.12.122+deb13-arm64
- guest: aarch64, 4 logical processors, Debian GNU/Linux 13 (trixie)

**17 PASS, 6 FAIL, 7 INFO**

| Result | Check | Evidence |
|---|---|---|
| PASS | systemd-detect-virt says none | `none` |
| PASS | virt-what prints nothing | `(nothing)` |
| FAIL | no virtual-machine strings in dmidecode | `Manufacturer: Apple Version: Apple M2 Max` |
| PASS | no virtual-machine strings in /sys/class/dmi/id | `sys_vendor=LENOVO;product_name=21HMCTO1WW;product_version=ThinkPad X1 Carbon Gen 11;product_sku=LENOVO_MT_21HM_BU_Think_FM_ThinkPad X1 Carbon Gen 11;product_family=ThinkPad X1 Carbon Gen 11;bios_vendor=LENOVO;bios_version=N3XET52W (1.27 );bios_date=09/12/2025;board_vendor=LENOVO;board_name=21HMCTO1WW;board_version=SDK0T76530 WIN;chassis_vendor=LENOVO;chassis_version=None;` |
| PASS | lscpu has no Hypervisor vendor line | `none; Architecture: aarch64 Vendor ID: Apple Model name: Avalanche-M2-Max` |
| INFO | lscpu processor identity | `CPU(s): 4 Vendor ID: Apple Model name: Avalanche-M2-Max Model: 0 Thread(s) per core: 1 Core(s) per socket: 4 Socket(s): 1 BogoMIPS: 48.00` |
| PASS | no hypervisor flag in /proc/cpuinfo | `no 'hypervisor' flag; CPU implementer : 0x61 CPU part : 0x039` |
| PASS | SMBIOS processor, lscpu and MIDR name one maker | `SMBIOS: Manufacturer: Apple Version: Apple M2 Max \| lscpu: Avalanche-M2-Max\| MIDR_EL1: 0x00000000610f0390 implementer: apple` |
| FAIL | the core count fits the claimed machine | `4 logical processors; SMBIOS Core Count: 4; the claimed part has: 12 (the machine has fewer or more cores than the processor it names)` |
| FAIL | the claimed laptop exists with an Arm processor | `LENOVO 21HMCTO1WW ThinkPad X1 Carbon Gen 11 ThinkPad X1 Carbon Gen 11 is not one of the Arm laptops this check knows (Surface Laptop.*7th\|Surface Laptop 7\|Surface Pro.*11\|Surface Pro 11\|T14s Gen 6\|X13s\|XPS 13 9345\|Latitude 7455\|Inspiron 14 Plus 7441\|Yoga Slim 7x\|IdeaPad 5x\|Galaxy Book4 Edge\|OmniBook X\|EliteBook Ultra\|Vivobook S 15 S5507\|Zenbook A14), and the processor is arm64` |
| FAIL | an Arm SoC has no CPU socket in SMBIOS | `SMBIOS processor Upgrade: Socket LGA2011-3` |
| PASS | no virtual vendor on the PCI bus | `3 devices, none virtual; 00:01.0 Non-Volatile memory controller [0108]: Samsung Electronics Co Ltd NVMe SSD Controller SM981/\|00:02.0 Ethernet controller [0200]: Intel Corporation 82540EM Gigabit Ethernet Controller [8086:100e\|00:03.0 USB controller [0c03]: Intel Corporation 7 Series/C210 Series Chipset Family USB xHCI Host C\|` |
| INFO | the PCI devices | `00:01.0 Non-Volatile memory controller [0108]: Samsung Electronics Co Ltd NVMe SSD Control\|00:02.0 Ethernet controller [0200]: Intel Corporation 82540EM Gigabit Ethernet Controller \|00:03.0 USB controller [0c03]: Intel Corporation 7 Series/C210 Series Chipset Family USB x\|` |
| PASS | no virtio devices on the guest | `no /sys/bus/virtio devices` |
| PASS | no virtual vendor on the USB bus | `ID 046d:c31c Logitech, Inc. Keyboard K120\|ID 04d9:a09f Holtek Semiconductor, Inc. E-Signal LUOM G10 Mechanical Gaming Mouse\|ID 046d:c077 Logitech, Inc. Mouse\|` |
| FAIL | dmesg has no Hypervisor\|virtual\|QEMU\|KVM\|virtio\|Apple | `1 matching lines: kvm [1]: HYP mode not available\|` |
| INFO | how the kernel was started (dmesg) | `efi: EFI v2.7 by LENOVO\|ACPI: RSDP 0x00000008CF8D3018 000024 (v02 LENOVO)\|SMBIOS 3.5.0 present.\|DMI: LENOVO 21HMCTO1WW/21HMCTO1WW, BIOS N3XET52W (1.27 ) 09/12/2025\|` |
| PASS | nothing in /sys/hypervisor, no device-tree hypervisor node | `/sys/hypervisor is empty, no hypervisor node` |
| PASS | no virtual-machine kernel modules loaded | `none of virtio, vmw, hv_, xen, vbox, 9p, vhost` |
| PASS | no virtual OEM ID in the ACPI tables | `9x LENOVO/TP-N3H;` |
| PASS | a laptop has a plausible battery | `BAT0: status=Not charging capacity=80% design_energy= design_charge=49500000 manufacturer=LGC model=BAT0 technology=Li-ion` |
| INFO | power supplies | `ADP1 BAT0 ; chassis type 10` |
| PASS | thermal zones exist and report a temperature | `1 zones: acpitz=40000` |
| PASS | the guest's wall clock matches the host's within 30 s | `skew 0s (taken when the script started)` |
| PASS | an RTC exists and agrees with the system clock | `rtc0 rtc-efi rtc-efi.0, off by 1s` |
| INFO | the counter and uptime (the raw counter cannot be read from a shell) | `uptime 24.55s; first dmesg line: [ 0.000000] Booting Linux on physical CPU 0x0000000000 [0; clocksource: jiffies: mask: 0xffffffff max_cycles: 0xffffffff, max_idle_ns: 7645041785100000 ns\|arch_timer: cp15 timer(s) running at 24.00MHz (virt).\|clocksource: arch_sys_counter: mask: 0xffffffffffffff max_cycles: 0x588fe9dc0, max_idle_ns: 440795202592 ns\|` |
| PASS | the MAC has a real maker's OUI | `enp0s2 00:1b:21:3a:5c:7e (Intel Corporate);` |
| FAIL | the disk has a real model and serial, and the size its name says | `nvme0n1 model='Samsung SSD 970 EVO Plus 500GB ' serial='S4EVNM0R603821J ' vendor='' 40 GiB; (the name says 500 GB, the disk is 40 GiB)` |
| INFO | timing of a trapping access (PCI config read, ns per read) | `config read 1665 ns, plain read 356 ns, ratio 4 (a real PCIe read is under about 2000 ns; informational)` |
| INFO | the temperature moves with load | `acpitz 40000 -> 46800 millidegrees after 3 s on every processor` |
