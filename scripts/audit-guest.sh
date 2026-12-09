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
