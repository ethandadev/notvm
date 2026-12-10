#!/bin/sh
# Guest-side stealth audit: run INSIDE the guest. Prints one "AUDIT <name> <PASS|FAIL> <detail>" line per check.
# Usage (host): tests/audit_arch.sh   Usage (guest): sh audit-guest.sh
chk() { # name, bad-pattern, text
  if printf '%s' "$3" | grep -qiE "$2"; then echo "AUDIT $1 FAIL $(printf '%s' "$3" | grep -iE "$2" | head -1 | cut -c1-80)"; else echo "AUDIT $1 PASS"; fi
}
echo
chk cpuinfo-hypervisor 'hypervisor' "$(lscpu 2>/dev/null)"
# "kvm: HYP mode not available" is printed by any kernel entered at EL1 (also by real firmware that drops to EL1): not a tell.
chk dmesg-virt 'hypervisor|virtualiz|qemu|kvm|virtio|vmware|xen|bochs' "$(dmesg 2>/dev/null | grep -v 'HYP mode not available')"
chk lspci-virt 'virtio|qemu|vmware|red hat|redhat|innotek|virtualbox' "$(lspci -nn 2>/dev/null)"
chk block-model 'qemu|virtual|vbox|vmware' "$(cat /sys/class/nvme/nvme0/model 2>/dev/null)"
chk mac-oui '^(52:54:00|08:00:27|00:0c:29|00:50:56|00:1c:42|00:16:3e)' "$(cat /sys/class/net/e*/address 2>/dev/null)"
chk dt-model 'qemu|virt|notvm' "$(cat /sys/firmware/devicetree/base/model 2>/dev/null; cat /sys/firmware/devicetree/base/compatible 2>/dev/null)"
chk detect-virt '^[a-z]' "$(systemd-detect-virt 2>/dev/null | grep -v '^none$')"
chk modules 'virtio|vmw|hv_|xen' "$(lsmod 2>/dev/null)"
chk rtc 'zzz' "$(ls /dev/rtc0 >/dev/null 2>&1 || echo zzz)"
chk hwrng 'zzz' "$([ -s /sys/class/misc/hw_random/rng_current ] && grep -qv none /sys/class/misc/hw_random/rng_current || echo zzz)"
# Kernel faults and firmware complaints: physical machines boot without them, and several here have meant a
# hole in our ACPI tables.
chk dmesg-faults 'cut here|call trace|firmware bug|ACPI (BIOS )?Error|no PPTT|unable to detect cache|failed to register|may not have shut down' "$(dmesg 2>/dev/null)"
# Only meaningful when booted through UEFI + ACPI (the firmware path); skipped on the direct device-tree boot.
if [ -d /sys/firmware/acpi/tables ]; then
  chk dmi-virt 'qemu|virtual|kvm|vmware|bochs|innotek|xen|edk|tiano|ovmf|notvm|vbox' "$(cat /sys/class/dmi/id/sys_vendor /sys/class/dmi/id/product_name /sys/class/dmi/id/product_version /sys/class/dmi/id/board_vendor /sys/class/dmi/id/board_name /sys/class/dmi/id/bios_vendor /sys/class/dmi/id/bios_version /sys/class/dmi/id/chassis_vendor 2>/dev/null)"
  chk dmi-present 'zzz' "$([ -s /sys/class/dmi/id/sys_vendor ] || echo zzz)"
  chk acpi-oem 'qemu|bochs|edk|tiano|armltd|kvmtool|virt|vmware|xen|notvm' "$(cd /sys/firmware/acpi/tables && for t in *; do [ -f "$t" ] && head -c 36 "$t" | strings -n 4; done 2>/dev/null)"
  chk efi-vendor 'edk|tiano|ovmf|qemu' "$(dmesg 2>/dev/null | grep -i 'efi: EFI v')"
fi
