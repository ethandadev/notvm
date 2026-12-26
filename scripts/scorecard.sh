#!/bin/sh
# The virtualization detectors that run inside a Linux guest, each with its verdict and the line it was judged on.
# `notvm scorecard` sends this script to a running machine over ssh and makes the table; it can also be run by hand in
# any Linux machine (`sh scorecard.sh [host-epoch-seconds]`), real or not, which is the point: the same checks on a
# real laptop show what a pass looks like.
#
# Output, one record per line, fields separated by a tab:
#   META  <key>  <value>
#   CHECK <id>   <PASS|FAIL|INFO>  <what was checked>  <the evidence>
# PASS: no tell found. FAIL: a detector would flag this, or two things that should agree do not. INFO: a number or a
# fact with no verdict (also a check whose tool is not installed, which says so). The checks are not tuned: a FAIL
# stays a FAIL. Needs, for full coverage: dmidecode pciutils usbutils virt-what (apt install ...), and root or
# `sudo -n` for dmidecode, dmesg and the ACPI tables. perl or python3 for the timing probe.
#
# Read-only, except that it burns the processors for about three seconds (the timing probes).

TAB=$(printf '\t')
HOST_EPOCH=${1:-}

# What reads the machine as root where it can.
if [ "$(id -u)" = 0 ]; then
  SUDO=
elif command -v sudo >/dev/null 2>&1 && sudo -n true >/dev/null 2>&1; then
  SUDO="sudo -n"
else
  SUDO=
  NOROOT=1
fi

PATH=$PATH:/usr/sbin:/sbin

# The counters program (scorecard-counters.c), which `notvm scorecard` writes into the next line. By hand, name a built
# one in COUNTERS=.
COUNTERS_B64=
COUNTERS=${COUNTERS:-}
made=
if [ -n "$COUNTERS_B64" ] && [ "$(uname -m)" = aarch64 ]; then
  made=$(mktemp) && printf '%s' "$COUNTERS_B64" | base64 -d >"$made" 2>/dev/null && chmod 700 "$made" && COUNTERS=$made
  trap 'rm -f "$made"' EXIT
fi

have() { command -v "$1" >/dev/null 2>&1; }

# One line, no tabs, not too long: the evidence of a check.
oneline() { tr '\n\t' '  ' | sed 's/  */ /g; s/^ //; s/ $//' | cut -c1-420; }

meta() { printf 'META\t%s\t%s\n' "$1" "$(printf '%s' "$2" | oneline)"; }

# check <id> <PASS|FAIL|INFO> <title> <evidence>
check() { printf 'CHECK\t%s\t%s\t%s\t%s\n' "$1" "$2" "$3" "$(printf '%s' "$4" | oneline)"; }

# The words that give a virtual machine away when a vendor, product, device or driver string holds one.
VM_WORDS='virtual|qemu|vmware|vbox|virtualbox|innotek|parallels|xen|bochs|bxpc|kvm|virtio|hyper-v|hyperv|apple|virt\b|red hat|notvm|tcg|bhyve'

# ---------------------------------------------------------------------------------------------------------------- meta
meta kernel "$(uname -sr)"
meta arch "$(uname -m)"
meta cpus "$(nproc 2>/dev/null || grep -c '^processor' /proc/cpuinfo)"
meta os "$( (. /etc/os-release 2>/dev/null && echo "$PRETTY_NAME") || echo unknown)"
dmi() { cat "/sys/class/dmi/id/$1" 2>/dev/null; }
meta dmi_vendor "$(dmi sys_vendor)"
meta dmi_product "$(dmi product_name)"
meta dmi_version "$(dmi product_version)"
[ -n "${NOROOT:-}" ] && meta note "no root and no passwordless sudo: dmidecode, dmesg and the ACPI tables may be unreadable"

# ------------------------------------------------------------------------------------------------ systemd-detect-virt
if have systemd-detect-virt; then
  out=$(systemd-detect-virt 2>&1)
  [ "$out" = none ] && check systemd-detect-virt PASS "systemd-detect-virt says none" "$out" ||
    check systemd-detect-virt FAIL "systemd-detect-virt says none" "$out"
else
  check systemd-detect-virt INFO "systemd-detect-virt says none" "not installed"
fi

# -------------------------------------------------------------------------------------------------------------- virt-what
if have virt-what; then
  out=$($SUDO virt-what 2>&1)
  [ -z "$out" ] && check virt-what PASS "virt-what prints nothing" "(nothing)" ||
    check virt-what FAIL "virt-what prints nothing" "$out"
else
  check virt-what INFO "virt-what prints nothing" "not installed (apt install virt-what)"
fi

# ----------------------------------------------------------------------------------------------------------- dmidecode
if have dmidecode; then
  dump=$($SUDO dmidecode 2>&1)
  if printf '%s\n' "$dump" | head -4 | grep -qiE 'permission denied|/dev/mem|no smbios|command not found'; then
    check dmidecode FAIL "no virtual-machine strings in dmidecode" "$(printf '%s' "$dump" | head -3)"
  else
    found=$(printf '%s\n' "$dump" | grep -iE "$VM_WORDS" | grep -viE 'handle|^ *dmi type' | sort -u | head -6)
    [ -z "$found" ] && check dmidecode PASS "no virtual-machine strings in dmidecode" \
      "$(printf '%s' "$dump" | grep -E '^[[:space:]]*(Manufacturer|Product Name|Version):' | sed -n '1,6p')" ||
      check dmidecode FAIL "no virtual-machine strings in dmidecode" "$found"
  fi
else
  check dmidecode INFO "no virtual-machine strings in dmidecode" "not installed (apt install dmidecode)"
fi

# ------------------------------------------------------------------------------------------------------ /sys/class/dmi
if [ -d /sys/class/dmi/id ]; then
  all=""
  for f in sys_vendor product_name product_version product_serial product_sku product_family bios_vendor bios_version \
    bios_date board_vendor board_name board_version board_serial chassis_vendor chassis_version chassis_serial; do
    v=$(dmi "$f")
    [ -n "$v" ] && all="$all$f=$v;"
  done
  hit=$(printf '%s' "$all" | tr ';' '\n' | grep -iE "$VM_WORDS" | head -5)
  [ -z "$hit" ] && check dmi-sysfs PASS "no virtual-machine strings in /sys/class/dmi/id" "$all" ||
    check dmi-sysfs FAIL "no virtual-machine strings in /sys/class/dmi/id" "$hit"
else
  check dmi-sysfs FAIL "no virtual-machine strings in /sys/class/dmi/id" "no /sys/class/dmi/id: no SMBIOS table at all, which every PC and every Arm laptop has"
fi

# ------------------------------------------------------------------------------------------------------------------ lscpu
if have lscpu; then
  L=$(lscpu 2>&1)
  hv=$(printf '%s\n' "$L" | grep -iE 'hypervisor|^virtualization type')
  [ -z "$hv" ] && check lscpu-hypervisor PASS "lscpu has no Hypervisor vendor line" "none; $(printf '%s\n' "$L" | grep -E '^(Model name|Vendor ID|Architecture):' | tr '\n' ' ')" ||
    check lscpu-hypervisor FAIL "lscpu has no Hypervisor vendor line" "$hv"
  check lscpu-model INFO "lscpu processor identity" \
    "$(printf '%s\n' "$L" | grep -E '^(Model name|Vendor ID|Model|CPU\(s\)|Thread\(s\) per core|Core\(s\) per (socket|cluster)|Socket\(s\)|BogoMIPS):' | tr '\n' ' ')"
else
  check lscpu-hypervisor INFO "lscpu has no Hypervisor vendor line" "not installed (apt install util-linux)"
fi

# ----------------------------------------------------------------------------------------------------- /proc/cpuinfo
if grep -qwi hypervisor /proc/cpuinfo; then
  check cpuinfo-flags FAIL "no hypervisor flag in /proc/cpuinfo" "$(grep -m1 -iE '^(flags|Features)' /proc/cpuinfo | cut -c1-200)"
else
  check cpuinfo-flags PASS "no hypervisor flag in /proc/cpuinfo" "no 'hypervisor' flag; $(grep -m1 -E '^(CPU implementer|vendor_id)' /proc/cpuinfo) $(grep -m1 -E '^(CPU part|model name)' /proc/cpuinfo)"
fi

# -------------------------------------------------------------------------------------- the processor's names agree
# SMBIOS processor string, lscpu's model name and MIDR_EL1's implementer (arm64) or CPUID vendor (x86) must name one maker.
maker_of() { # a free-text name to a maker
  case $(printf '%s' "$1" | tr 'A-Z' 'a-z') in
    *apple*) echo apple ;;
    *qualcomm* | *snapdragon* | *oryon*) echo qualcomm ;;
    *intel* | *core\(tm\)* | *xeon*) echo intel ;;
    *amd* | *ryzen*) echo amd ;;
    *ampere* | *altra*) echo ampere ;;
    *cortex* | *neoverse* | *arm\ ltd* | *arm\ limited*) echo arm ;;
    *) echo unknown ;;
  esac
}
smbios_cpu=""
if have dmidecode; then
  smbios_cpu=$($SUDO dmidecode -t processor 2>/dev/null | grep -E '^[[:space:]]*(Version|Manufacturer):' | sed 's/^[[:space:]]*//' | tr '\n' ' ')
fi
lscpu_model=""
have lscpu && lscpu_model=$(lscpu 2>/dev/null | sed -n 's/^Model name:[[:space:]]*//p' | head -1)
implementer=""
midr=""
if [ -r /sys/devices/system/cpu/cpu0/regs/identification/midr_el1 ] || $SUDO test -r /sys/devices/system/cpu/cpu0/regs/identification/midr_el1 2>/dev/null; then
  midr=$($SUDO cat /sys/devices/system/cpu/cpu0/regs/identification/midr_el1 2>/dev/null)
fi
if [ -n "$midr" ]; then
  # implementer is bits 31:24 of the register
  hex=${midr#0x}
  impl=$(printf '%s' "$hex" | sed 's/^0*\([0-9a-fA-F]*\)$/\1/' | awk '{ s = $1; while (length(s) < 16) s = "0" s; print substr(s, 9, 2) }')
  case $(printf '%s' "$impl" | tr 'A-F' 'a-f') in
    61) implementer=apple ;;
    51) implementer=qualcomm ;;
    41) implementer=arm ;;
    c0) implementer=ampere ;;
    *) implementer="unknown(0x$impl)" ;;
  esac
elif [ "$(uname -m)" = x86_64 ]; then
  implementer=$(maker_of "$(grep -m1 vendor_id /proc/cpuinfo | sed 's/.*: //') $(grep -m1 'model name' /proc/cpuinfo)")
fi
m_smbios=$(maker_of "$smbios_cpu")
m_lscpu=$(maker_of "$lscpu_model")
evidence="SMBIOS: ${smbios_cpu:-none}| lscpu: ${lscpu_model:-none}| MIDR_EL1: ${midr:-unreadable} implementer: ${implementer:-unknown}"
bad=""
[ "$m_smbios" != unknown ] && [ -n "$implementer" ] && [ "$m_smbios" != "$implementer" ] && bad="SMBIOS names $m_smbios but the processor's own ID says $implementer"
[ "$m_lscpu" != unknown ] && [ "$m_smbios" != unknown ] && [ "$m_lscpu" != "$m_smbios" ] && bad="$bad; SMBIOS names $m_smbios but lscpu says $m_lscpu"
if [ "$(uname -m)" = aarch64 ] && { [ "$m_smbios" = intel ] || [ "$m_smbios" = amd ]; }; then
  bad="$bad; SMBIOS names an x86 part on an arm64 processor"
fi
if [ -z "$smbios_cpu" ]; then
  check names-agree FAIL "SMBIOS processor, lscpu and MIDR name one maker" "no SMBIOS processor record. $evidence"
elif [ -n "$bad" ]; then
  check names-agree FAIL "SMBIOS processor, lscpu and MIDR name one maker" "$bad. $evidence"
else
  check names-agree PASS "SMBIOS processor, lscpu and MIDR name one maker" "$evidence"
fi

# ------------------------------------------------------------------------------------ the core count fits the claim
ncpu=$(nproc 2>/dev/null || grep -c '^processor' /proc/cpuinfo)
claimed=""
if have dmidecode; then
  claimed=$($SUDO dmidecode -t processor 2>/dev/null | sed -n 's/^[[:space:]]*Core Count:[[:space:]]*//p' | head -1)
fi
prod="$(dmi product_name) $(dmi product_version) $(printf '%s' "$smbios_cpu")"
want="" # the part's own core count, where the profile names a known part
case $prod in
  *X1E78100* | *X1E80100*) want=12 ;;
  *X1P64100*) want=10 ;;
  *'Apple M2 Max'*) want=12 ;;
esac
msg="$ncpu logical processors; SMBIOS Core Count: ${claimed:-none}; the claimed part has: ${want:-unknown}"
if [ -n "$claimed" ] && [ "$claimed" != "$ncpu" ]; then
  check cores-plausible FAIL "the core count fits the claimed machine" "$msg (SMBIOS and the kernel disagree)"
elif [ -n "$want" ] && [ "$want" != "$ncpu" ]; then
  check cores-plausible FAIL "the core count fits the claimed machine" "$msg (the machine has fewer or more cores than the processor it names)"
elif [ "$(uname -m)" = aarch64 ] && [ "$ncpu" -lt 4 ] 2>/dev/null; then
  check cores-plausible FAIL "the core count fits the claimed machine" "$msg (no current laptop has under 4 cores)"
else
  check cores-plausible PASS "the core count fits the claimed machine" "$msg"
fi

# ------------------------------------------------------------------------------- the product can have this processor
# A laptop maker's x86 model does not come with an Arm processor. The models below are the Arm laptops this check knows;
# any other Lenovo, Dell, HP, Microsoft, ASUS, Acer or Samsung product on an arm64 processor is flagged.
vendor=$(dmi sys_vendor)
prodtext="$(dmi product_name) $(dmi product_version) $(dmi product_family)"
ARM_MODELS='Surface Laptop.*7th|Surface Laptop 7|Surface Pro.*11|Surface Pro 11|T14s Gen 6|X13s|XPS 13 9345|Latitude 7455|Inspiron 14 Plus 7441|Yoga Slim 7x|IdeaPad 5x|Galaxy Book4 Edge|OmniBook X|EliteBook Ultra|Vivobook S 15 S5507|Zenbook A14'
if [ "$(uname -m)" = aarch64 ]; then
  case $vendor in
    LENOVO* | Lenovo* | Dell* | HP* | Hewlett* | Microsoft* | ASUS* | Acer* | SAMSUNG* | Samsung*)
      if printf '%s' "$prodtext" | grep -qiE "$ARM_MODELS"; then
        check product-arch PASS "the claimed laptop exists with an Arm processor" "$vendor $prodtext is a known Arm model"
      else
        check product-arch FAIL "the claimed laptop exists with an Arm processor" "$vendor $prodtext is not one of the Arm laptops this check knows ($ARM_MODELS), and the processor is arm64"
      fi ;;
    *) check product-arch INFO "the claimed laptop exists with an Arm processor" "vendor '$vendor' is not one the check has a list for" ;;
  esac
else
  check product-arch INFO "the claimed laptop exists with an Arm processor" "not an arm64 machine"
fi
if [ "$(uname -m)" = aarch64 ] && have dmidecode; then
  upgrade=$($SUDO dmidecode -t processor 2>/dev/null | sed -n 's/^[[:space:]]*Upgrade:[[:space:]]*//p' | head -1)
  case $upgrade in
    *LGA* | *PGA* | *Socket* | *Slot*) check smbios-socket FAIL "an Arm SoC has no CPU socket in SMBIOS" "SMBIOS processor Upgrade: $upgrade" ;;
    *) check smbios-socket PASS "an Arm SoC has no CPU socket in SMBIOS" "SMBIOS processor Upgrade: ${upgrade:-none}" ;;
  esac
fi

# ----------------------------------------------------------------------------------------------------------------- PCI
if have lspci; then
  P=$(lspci -nn 2>&1)
  hit=$(printf '%s\n' "$P" | grep -iE "$VM_WORDS|\[(1af4|1b36|1234|15ad|80ee|1ab8|5853|106b|1414):" | head -5)
  [ -z "$hit" ] && check pci PASS "no virtual vendor on the PCI bus" "$(printf '%s\n' "$P" | wc -l | tr -d ' ') devices, none virtual; $(printf '%s\n' "$P" | sed -n '1,4p' | cut -c1-100 | tr '\n' '|')" ||
    check pci FAIL "no virtual vendor on the PCI bus" "$hit"
  check pci-list INFO "the PCI devices" "$(printf '%s\n' "$P" | cut -c1-90 | tr '\n' '|')"
else
  check pci INFO "no virtual vendor on the PCI bus" "lspci not installed (apt install pciutils)"
fi
if [ -d /sys/bus/virtio/devices ] && [ -n "$(ls /sys/bus/virtio/devices 2>/dev/null)" ]; then
  check virtio-bus FAIL "no virtio devices on the guest" "$(ls /sys/bus/virtio/devices | tr '\n' ' ')"
else
  check virtio-bus PASS "no virtio devices on the guest" "no /sys/bus/virtio devices"
fi

# ----------------------------------------------------------------------------------------------------------------- USB
if have lsusb; then
  U=$(lsusb 2>&1)
  hit=$(printf '%s\n' "$U" | grep -iE "$VM_WORDS|ID (0627|0e0f|80ee|1ab8|05ac):" | grep -viE 'root hub' | head -4)
  [ -z "$hit" ] && check usb PASS "no virtual vendor on the USB bus" "$(printf '%s\n' "$U" | grep -viE 'root hub' | sed 's/^Bus [0-9]* Device [0-9]*: //' | tr '\n' '|')" ||
    check usb FAIL "no virtual vendor on the USB bus" "$hit"
else
  check usb INFO "no virtual vendor on the USB bus" "lsusb not installed (apt install usbutils)"
fi

# --------------------------------------------------------------------------------------------------------------- dmesg
D=$($SUDO dmesg 2>&1)
if printf '%s' "$D" | grep -qiE 'operation not permitted|permission denied|read kernel buffer failed'; then
  check dmesg INFO "dmesg has no Hypervisor|virtual|QEMU|KVM|virtio|Apple" "unreadable: needs root"
else
  hit=$(printf '%s\n' "$D" | grep -iE 'Hypervisor|virtual|QEMU|KVM|virtio|Apple')
  n=$(printf '%s' "$hit" | grep -c . )
  [ "$n" = 0 ] && check dmesg PASS "dmesg has no Hypervisor|virtual|QEMU|KVM|virtio|Apple" "0 matching lines of $(printf '%s\n' "$D" | wc -l | tr -d ' ')" ||
    check dmesg FAIL "dmesg has no Hypervisor|virtual|QEMU|KVM|virtio|Apple" "$n matching lines: $(printf '%s\n' "$hit" | sed 's/^\[[ 0-9.]*\] //' | head -4 | tr '\n' '|')"
fi
fw=$(printf '%s\n' "$D" | grep -iE 'efi: EFI v|SMBIOS [0-9.]+ present|ACPI: RSDP|Machine model|DMI:' | sed 's/^\[[ 0-9.]*\] //' | head -4 | tr '\n' '|')
check firmware-boot INFO "how the kernel was started (dmesg)" "${fw:-no EFI, SMBIOS, ACPI or DMI line}"

# --------------------------------------------------------------------------------------------------------- hypervisor nodes
# /sys/hypervisor is an empty directory on every kernel; only what is in it (Xen's type and version) is a tell.
hv_files=$(ls -A /sys/hypervisor 2>/dev/null | tr '\n' ' ')
if [ -n "$hv_files" ] || [ -e /proc/device-tree/hypervisor ] || [ -e /sys/firmware/devicetree/base/hypervisor ]; then
  check hypervisor-node FAIL "nothing in /sys/hypervisor, no device-tree hypervisor node" "/sys/hypervisor: $hv_files $(ls -d /proc/device-tree/hypervisor /sys/firmware/devicetree/base/hypervisor 2>/dev/null | tr '\n' ' ')"
else
  check hypervisor-node PASS "nothing in /sys/hypervisor, no device-tree hypervisor node" "/sys/hypervisor is empty, no hypervisor node"
fi
mods=$(lsmod 2>/dev/null | awk 'NR > 1 { print $1 }' | grep -iE 'virtio|vmw|hv_|xen|vbox|qemu|9pnet|vhost' | tr '\n' ' ')
[ -z "$mods" ] && check modules PASS "no virtual-machine kernel modules loaded" "none of virtio, vmw, hv_, xen, vbox, 9p, vhost" ||
  check modules FAIL "no virtual-machine kernel modules loaded" "$mods"

# ---------------------------------------------------------------------------------------------------------------- ACPI
if [ -d /sys/firmware/acpi/tables ]; then
  ids=""
  for t in $($SUDO ls /sys/firmware/acpi/tables 2>/dev/null); do
    f=/sys/firmware/acpi/tables/$t
    $SUDO test -f "$f" || continue
    # the header: signature 0-3, length 4-7, revision 8, checksum 9, OEM ID 10-15, OEM table ID 16-23
    o=$($SUDO dd if="$f" bs=1 skip=10 count=14 2>/dev/null | tr -c '[:print:]' '.')
    [ -n "$o" ] && ids="$ids$t:$(printf '%.6s' "$o")/$(printf '%s' "$o" | cut -c7-14);"
  done
  vm=$(printf '%s' "$ids" | tr ';' '\n' | grep -iE 'qemu|bochs|bxpc|vbox|vmw|xen|prls|apple|notvm|kvm|virt|armltd|ovmf|edk' | head -5)
  uniq_ids=$(printf '%s' "$ids" | tr ';' '\n' | sed 's/^[^:]*://' | sort | uniq -c | sort -rn | head -4 | awk '{ printf "%sx %s; ", $1, $2 }')
  if [ -z "$ids" ]; then
    check acpi-oem INFO "no virtual OEM ID in the ACPI tables" "tables unreadable (needs root)"
  elif [ -n "$vm" ]; then
    check acpi-oem FAIL "no virtual OEM ID in the ACPI tables" "$vm | all: $uniq_ids"
  else
    check acpi-oem PASS "no virtual OEM ID in the ACPI tables" "$uniq_ids"
  fi
else
  check acpi-oem FAIL "no virtual OEM ID in the ACPI tables" "no /sys/firmware/acpi/tables: the kernel did not start through ACPI, as every Arm laptop does"
fi

# ------------------------------------------------------------------------------------------------------------ battery
bat=$(ls -d /sys/class/power_supply/BAT* /sys/class/power_supply/battery 2>/dev/null | head -1)
chassis=$(dmi chassis_type)
case $chassis in 8 | 9 | 10 | 14 | 30 | 31 | 32) laptop=1 ;; *) laptop= ;; esac
if [ -n "$bat" ]; then
  b() { cat "$bat/$1" 2>/dev/null; }
  desc="$(basename "$bat"): status=$(b status) capacity=$(b capacity)% design_energy=$(b energy_full_design) design_charge=$(b charge_full_design) manufacturer=$(b manufacturer) model=$(b model_name) technology=$(b technology)"
  design=$(b energy_full_design)
  [ -z "$design" ] && design=$(b charge_full_design)
  if printf '%s' "$desc" | grep -qiE "$VM_WORDS"; then
    check battery FAIL "a laptop has a plausible battery" "$desc"
  elif [ -z "$design" ] || [ "$design" = 0 ]; then
    check battery FAIL "a laptop has a plausible battery" "no design capacity: $desc"
  else
    check battery PASS "a laptop has a plausible battery" "$desc"
  fi
elif [ -n "$laptop" ]; then
  check battery FAIL "a laptop has a plausible battery" "chassis type $chassis claims a laptop and /sys/class/power_supply has no battery"
else
  check battery INFO "a laptop has a plausible battery" "no battery, and chassis type ${chassis:-unknown} is not a laptop's"
fi
ac=$(ls /sys/class/power_supply 2>/dev/null | tr '\n' ' ')
check power-supplies INFO "power supplies" "${ac:-none}; chassis type ${chassis:-unknown}"

# --------------------------------------------------------------------------------------------------------------- thermal
zones=$(ls -d /sys/class/thermal/thermal_zone* 2>/dev/null)
if [ -n "$zones" ]; then
  z0=$(echo "$zones" | head -1)
  temps=""
  for z in $zones; do temps="$temps$(cat "$z/type" 2>/dev/null)=$(cat "$z/temp" 2>/dev/null) "; done
  check thermal PASS "thermal zones exist and report a temperature" "$(echo "$zones" | wc -l | tr -d ' ') zones: $temps"
else
  check thermal FAIL "thermal zones exist and report a temperature" "no /sys/class/thermal/thermal_zone*; hwmon: $(ls /sys/class/hwmon 2>/dev/null | tr '\n' ' ')"
  z0=
fi

# ----------------------------------------------------------------------------------------------------------- the clock
up=$(cut -d' ' -f1 /proc/uptime)
now=$(date +%s)
if [ -n "$HOST_EPOCH" ]; then
  skew=$((now - HOST_EPOCH))
  [ "$skew" -lt 0 ] && skew=$((0 - skew))
  if [ "$skew" -le 30 ]; then
    check clock-wall PASS "the guest's wall clock matches the host's within 30 s" "skew ${skew}s (taken when the script started)"
  else
    check clock-wall FAIL "the guest's wall clock matches the host's within 30 s" "skew ${skew}s"
  fi
else
  check clock-wall INFO "the guest's wall clock matches the host's within 30 s" "no host time given"
fi
rtc=$(cat /sys/class/rtc/rtc0/since_epoch 2>/dev/null)
if [ -n "$rtc" ]; then
  d=$((now - rtc))
  [ "$d" -lt 0 ] && d=$((0 - d))
  [ "$d" -le 5 ] && check clock-rtc PASS "an RTC exists and agrees with the system clock" "rtc0 $(cat /sys/class/rtc/rtc0/name 2>/dev/null), off by ${d}s" ||
    check clock-rtc FAIL "an RTC exists and agrees with the system clock" "rtc0 off by ${d}s"
else
  check clock-rtc FAIL "an RTC exists and agrees with the system clock" "no /sys/class/rtc/rtc0"
fi
first=$(printf '%s\n' "$D" | head -1 | cut -c1-60)
timer=$(printf '%s\n' "$D" | grep -iE 'arch_timer|clocksource|sched_clock' | sed 's/^\[[ 0-9.]*\] //' | head -3 | tr '\n' '|')
counted=
[ -n "$COUNTERS" ] && counted=$("$COUNTERS" 2>/dev/null)
check clock-counter INFO "the counter and uptime" "${counted:-the raw counter cannot be read from a shell}; uptime ${up}s; first dmesg line: $first; $timer"

# ---------------------------------------------------------------------------------------------------------------- MAC
mac_verdict=PASS
mac_ev=""
for n in /sys/class/net/*; do
  name=$(basename "$n")
  [ "$name" = lo ] && continue
  [ -e "$n/device" ] || [ "$(cat "$n/type" 2>/dev/null)" = 1 ] || continue
  a=$(cat "$n/address" 2>/dev/null)
  [ -n "$a" ] || continue
  oui=$(printf '%s' "$a" | cut -c1-8)
  first=$(printf '%s' "$a" | cut -c1-2)
  vendor=""
  for f in /usr/share/ieee-data/oui.txt /var/lib/ieee-data/oui.txt; do
    [ -r $f ] && vendor=$(grep -i "^$(printf '%s' "$oui" | tr -d ':' | tr 'a-f' 'A-F')[[:space:]]*(base 16)" $f | head -1 | sed 's/.*(base 16)[[:space:]]*//') && break
  done
  note=""
  case $(printf '%s' "$oui" | tr 'A-F' 'a-f') in
    52:54:00 | 00:05:69 | 00:0c:29 | 00:1c:14 | 00:50:56 | 08:00:27 | 0a:00:27 | 00:1c:42 | 00:16:3e | 00:15:5d | 00:03:ff | 00:1c:b3 | 00:17:f2 | ac:de:48 | 02:00:4c)
      note=" known virtual OUI"; mac_verdict=FAIL ;;
  esac
  if [ $((0x$first & 2)) -ne 0 ]; then note="$note locally administered bit set"; mac_verdict=FAIL; fi
  mac_ev="$mac_ev$name $a${vendor:+ ($vendor)}$note; "
done
[ -z "$mac_ev" ] && { mac_verdict=INFO; mac_ev="no physical-looking interface"; }
check mac-oui "$mac_verdict" "the MAC has a real maker's OUI" "$mac_ev"
[ "$mac_verdict" = PASS ] || true

# ------------------------------------------------------------------------------------------------------------- disk
disk_ev=""
disk_verdict=PASS
for b in /sys/block/*; do
  name=$(basename "$b")
  case $name in loop* | ram* | zram* | dm-* | md* | sr* | nbd*) continue ;; esac
  model=$(cat "$b/device/model" 2>/dev/null)
  serial=$(cat "$b/device/serial" 2>/dev/null)
  vendor=$(cat "$b/device/vendor" 2>/dev/null)
  size=$(cat "$b/size" 2>/dev/null)
  if [ -z "$model" ] && [ -r "/sys/class/nvme/${name%n[0-9]*}/model" ]; then
    model=$(cat "/sys/class/nvme/${name%n[0-9]*}/model")
    serial=$(cat "/sys/class/nvme/${name%n[0-9]*}/serial" 2>/dev/null)
  fi
  [ -z "$serial" ] && have lsblk && serial=$(lsblk -dno SERIAL "/dev/$name" 2>/dev/null)
  [ -z "$model" ] && have lsblk && model=$(lsblk -dno MODEL "/dev/$name" 2>/dev/null)
  disk_ev="$disk_ev$name model='$model' serial='$serial' vendor='$vendor' $((${size:-0} / 2097152)) GiB; "
  if printf '%s %s %s' "$model" "$serial" "$vendor" | grep -qiE "$VM_WORDS|harddisk|msft|vbox"; then disk_verdict=FAIL; fi
  [ -z "$model" ] || [ -z "$serial" ] && disk_verdict=FAIL
  # The size in the model's name (a "500GB" drive) against the size of the disk the guest sees.
  named=$(printf '%s' "$model" | sed -n 's/.*[^0-9]\([0-9][0-9]*\)[[:space:]]*\(GB\|TB\).*/\1 \2/p')
  if [ -n "$named" ]; then
    if ! printf '%s %s\n' "$named" "${size:-0}" | awk '{ want = $1 * ($2 == "TB" ? 1e12 : 1e9); have = $3 * 512; exit !(have > want * 0.9 && have < want * 1.1) }'; then
      disk_verdict=FAIL
      disk_ev="$disk_ev(the name says $named, the disk is $((${size:-0} / 2097152)) GiB) "
    fi
  fi
done
[ -z "$disk_ev" ] && { disk_verdict=INFO; disk_ev="no disk"; }
check disk "$disk_verdict" "the disk has a real model and serial, and the size its name says" "$disk_ev"

# ------------------------------------------------------------------------------------- the strings in every ACPI table
# The OEM IDs are checked above; the bodies (AML device and method names, strings) hold names too.
if [ -d /sys/firmware/acpi/tables ]; then
  aml_hit=""; aml_n=0
  for f in $($SUDO find /sys/firmware/acpi/tables -type f 2>/dev/null); do
    aml_n=$((aml_n + 1))
    h=$($SUDO cat "$f" 2>/dev/null | tr -c '[:print:]' '\n' | grep -E '.{4,}' | grep -iE 'qemu|bochs|bxpc|vbox|vmw|xen|prls|apple|notvm|kvm|virt|armltd|ovmf|edk|tianocore|hvf|hyper-v|lnro' | head -2 | tr '\n' ' ')
    [ -n "$h" ] && aml_hit="$aml_hit$(basename "$f"): $h;"
  done
  if [ "$aml_n" = 0 ]; then
    check acpi-aml INFO "no virtual-machine names inside the ACPI tables" "tables unreadable (needs root)"
  elif [ -n "$aml_hit" ]; then
    check acpi-aml FAIL "no virtual-machine names inside the ACPI tables" "$aml_hit"
  else
    check acpi-aml PASS "no virtual-machine names inside the ACPI tables" "$aml_n tables, strings searched"
  fi
fi

# ------------------------------------------------------------------------------------------ SMBIOS structure coverage
# A laptop's firmware describes its caches (7), battery (22) and boot status (32) as well as the board and chip.
if have dmidecode; then
  types=$($SUDO dmidecode 2>/dev/null | sed -n 's/^Handle [^,]*, DMI type \([0-9]*\),.*/\1/p' | sort -n | uniq | tr '\n' ' ')
  if [ -z "$types" ]; then
    check smbios-types INFO "SMBIOS has the structures a laptop's firmware has" "unreadable"
  else
    miss=""
    for t in 7 22 32; do case " $types" in *" $t "*) ;; *) miss="$miss$t " ;; esac; done
    [ -z "$miss" ] && check smbios-types PASS "SMBIOS has the structures a laptop's firmware has" "types: $types" ||
      check smbios-types FAIL "SMBIOS has the structures a laptop's firmware has" "missing types: $miss(7 cache, 22 battery, 32 boot status); present: $types"
  fi
fi

# ----------------------------------------------------------------------------------- SMBIOS agrees with itself
if have dmidecode; then
  dd_=$($SUDO dmidecode -t 0 -t 17 2>/dev/null)
  bad=""
  ver=$(printf '%s\n' "$dd_" | sed -n 's/^[[:space:]]*Version: .*(\([0-9]*\.[0-9]*\)[ )].*/\1/p' | head -1)
  rev=$(printf '%s\n' "$dd_" | sed -n 's/^[[:space:]]*BIOS Revision: //p' | head -1)
  [ -n "$ver" ] && [ -n "$rev" ] && [ "$ver" != "$rev" ] && bad="$bad BIOS version string says $ver, BIOS Revision says $rev;"
  mt=$(printf '%s\n' "$dd_" | sed -n 's/^[[:space:]]*Type: //p' | grep -E 'DDR|LPDDR' | head -1)
  ff=$(printf '%s\n' "$dd_" | sed -n 's/^[[:space:]]*Form Factor: //p' | head -1)
  case "$mt/$ff" in LPDDR*/*DIMM*) bad="$bad memory is $mt in a $ff (LPDDR is soldered);" ;; esac
  [ -z "$bad" ] && check smbios-agree PASS "SMBIOS records agree with each other" "BIOS ${ver:-?}/${rev:-?}; memory ${mt:-?} $ff" ||
    check smbios-agree FAIL "SMBIOS records agree with each other" "$bad"
fi

# ---------------------------------------------------------------------------------------------- UEFI boot entries
if [ -d /sys/firmware/efi ]; then
  ent=$($SUDO efibootmgr 2>/dev/null | grep -E '^Boot[0-9A-F]{4}' | sed 's/^Boot[0-9A-F]*\*\? *//' | cut -c1-40 | tr '\n' '|')
  fwv=$(dmesg 2>/dev/null | grep -i 'efi: EFI v' | sed 's/^\[[ 0-9.]*\] //' | head -1)
  if printf '%s %s' "$ent" "$fwv" | grep -qiE 'uiapp|edk|tiano|ovmf|qemu|efi internal shell'; then
    check efi-boot FAIL "UEFI boot entries and firmware vendor are a vendor's, not EDK II's" "$fwv; entries: $ent"
  else
    check efi-boot PASS "UEFI boot entries and firmware vendor are a vendor's, not EDK II's" "$fwv; entries: ${ent:-none}"
  fi
fi

# --------------------------------------------------------------------------------------------- NVMe identify data
if have nvme && [ -e /dev/nvme0 ]; then
  idc=$($SUDO nvme id-ctrl /dev/nvme0 2>/dev/null)
  f_() { printf '%s\n' "$idc" | sed -n "s/^$1 *: *//p" | head -1 | sed 's/ *$//'; }
  mn=$(f_ mn); oacs=$(f_ oacs); npss=$(f_ npss); nqn=$(f_ subnqn)
  bad=""
  case "$mn" in Samsung*) case "$nqn" in nqn.1994-11.com.samsung*) ;; *) bad="$bad subsystem NQN '$nqn' is not Samsung's;" ;; esac ;; esac
  printf '%s' "$nqn" | grep -qiE "$VM_WORDS" && bad="$bad NQN names a virtual maker;"
  [ "${oacs:-0}" = 0 ] && [ "${npss:-0}" = 0 ] && bad="$bad oacs=0 and npss=0 (a real drive reports admin commands and power states);"
  [ -z "$bad" ] && check nvme-id PASS "NVMe identify data looks like the drive it names" "$mn oacs=$oacs npss=$npss $nqn" ||
    check nvme-id FAIL "NVMe identify data looks like the drive it names" "$mn:$bad"
fi

# ----------------------------------------------------------------------------------------------------------- TPM
if [ -d /sys/class/tpm/tpm0 ]; then
  tv=$(cat /sys/class/tpm/tpm0/tpm_version_major 2>/dev/null)
  mfr=""
  have tpm2_getcap && mfr=$($SUDO tpm2_getcap properties-fixed 2>/dev/null | grep -A1 'TPM2_PT_MANUFACTURER' | grep value | head -1)
  if printf '%s' "$mfr" | grep -qE 'IBM|SW  |QEMU'; then
    check tpm FAIL "a TPM 2.0 is present and is not a software TPM" "tpm0 v$tv $mfr"
  else
    check tpm PASS "a TPM 2.0 is present and is not a software TPM" "tpm0 v$tv ${mfr:-(manufacturer not read: apt install tpm2-tools)}"
  fi
else
  check tpm FAIL "a TPM 2.0 is present and is not a software TPM" "no /sys/class/tpm/tpm0 (every Windows 11 laptop has one)"
fi

# ------------------------------------------------------------------------------------- PCI Express capabilities
# NVMe and xHCI controllers are PCI Express devices: lspci -vv shows an Express capability.
if have lspci; then
  vv=$($SUDO lspci -vv 2>/dev/null)
  noexp=$(printf '%s\n' "$vv" | awk '/^[0-9a-f]+:[0-9a-f.]+ /{ if (dev != "" && want && !ex) print dev; dev=$0; want=($0 ~ /Non-Volatile|USB controller|Network controller|VGA|Audio/); ex=0 } /Capabilities: \[[0-9a-f]+\] Express/{ex=1} END{ if (dev != "" && want && !ex) print dev }' | cut -c1-70)
  [ -z "$noexp" ] && check pcie-cap PASS "NVMe, USB, display and audio controllers have a PCI Express capability" "all have one" ||
    check pcie-cap FAIL "NVMe, USB, display and audio controllers have a PCI Express capability" "$(printf '%s' "$noexp" | tr '\n' '|')"
fi

# ---------------------------------------------------------------------------------------- USB descriptor strings
if have lsusb; then
  ud=$($SUDO lsusb -v 2>/dev/null | grep -E 'iManufacturer|iProduct|iSerial' | grep -iE 'qemu|virtual|vmware|vbox|innotek|bochs|virtio|notvm|hvf')
  [ -z "$ud" ] && check usb-desc PASS "no virtual-machine strings in USB descriptors (lsusb -v)" "none" ||
    check usb-desc FAIL "no virtual-machine strings in USB descriptors (lsusb -v)" "$ud"
fi

# --------------------------------------------------------------------------------------- a laptop's own hardware
cf=$(ls -d /sys/devices/system/cpu/cpu0/cpufreq 2>/dev/null)
[ -n "$cf" ] && check cpufreq PASS "the processors have frequency scaling (cpufreq)" "$cf" ||
  check cpufreq FAIL "the processors have frequency scaling (cpufreq)" "no /sys/devices/system/cpu/cpu0/cpufreq; lscpu shows no CPU max MHz"
have_hw=""
ls /sys/class/backlight/* >/dev/null 2>&1 && have_hw="$have_hw backlight"
for n in /sys/class/net/*/wireless; do [ -e "$n" ] && have_hw="$have_hw wifi" && break; done
ls /sys/class/bluetooth/* >/dev/null 2>&1 && have_hw="$have_hw bluetooth"
ls /dev/video* >/dev/null 2>&1 && have_hw="$have_hw camera"
# (A file in /proc has no size, so it is read, not asked how long it is.)
grep -q '^ *[0-9]' /proc/asound/cards 2>/dev/null && have_hw="$have_hw audio"
if [ -n "$laptop" ] && [ -z "$have_hw" ]; then
  check laptop-hw FAIL "a laptop has a screen backlight, Wi-Fi, Bluetooth, a camera or sound" "chassis type $chassis claims a laptop and none of the five is there"
else
  check laptop-hw INFO "a laptop has a screen backlight, Wi-Fi, Bluetooth, a camera or sound" "present:${have_hw:- none}; chassis ${chassis:-unknown}"
fi

# ---------------------------------------------------------------------------------------- serial numbers and UUID
ds=$(cat /sys/class/nvme/nvme0/serial 2>/dev/null | sed 's/ *$//')
bad=""; unread=""
# The kernel lets only root read the serial number and the UUID: one that cannot be read is said to be, not failed.
ps=""; pu=""
if [ -e /sys/class/dmi/id/product_serial ] && ! $SUDO test -r /sys/class/dmi/id/product_serial; then
  unread="$unread product serial" ps=unread
else
  ps=$($SUDO cat /sys/class/dmi/id/product_serial 2>/dev/null)
fi
if [ -e /sys/class/dmi/id/product_uuid ] && ! $SUDO test -r /sys/class/dmi/id/product_uuid; then
  unread="$unread UUID" pu=unread
else
  pu=$($SUDO cat /sys/class/dmi/id/product_uuid 2>/dev/null)
fi
case "$ps" in "" | 0 | None | "Not Specified" | "To Be Filled By O.E.M." | "Default string" | 1234567890 | 0123456789) bad="$bad product serial '$ps' is a placeholder;" ;; esac
case "$pu" in "" | 00000000-0000-0000-0000-000000000000 | ffffffff-ffff-ffff-ffff-ffffffffffff) bad="$bad UUID '$pu' is a placeholder;" ;; esac
# The identity every machine of one release shares: a detector that knows it needs no other test.
[ "$ps" = PF3K7RQ2 ] && bad="$bad product serial is the fixed default shared by every unpersonalised machine;"
[ "$ds" = S4EVNM0R603821J ] && bad="$bad disk serial is the fixed default;"
what="serial numbers and UUID are a machine's own, not placeholders or a shared default"
if [ -n "$bad" ]; then
  check identity FAIL "$what" "$bad"
elif [ -n "$unread" ]; then
  check identity INFO "$what" "not readable without root:$unread; disk $ds"
else
  check identity PASS "$what" "serial $ps, disk $ds"
fi

# --------------------------------------------------------------------------------------------------------------- timing
# Reading a PCI config register through sysfs makes the kernel do an MMIO read of the PCIe config window (ECAM), which
# a virtual machine has to trap and handle in the hypervisor, and costs a physical machine a PCIe round trip. The same
# loop on /dev/zero is the baseline of one system call. The number depends on the host and on what the hypervisor does;
# it is reported, not judged.
cfg=""
for d in /sys/bus/pci/devices/*; do
  [ -r "$d/config" ] && cfg="$d/config" && break
done
probe() { # a file, the number of reads of 4 bytes: nanoseconds per read
  if have perl; then
    perl -MTime::HiRes=time -e 'open(my $f, "<:raw", $ARGV[0]) or exit 1; my $b; my $t = time; for (1 .. $ARGV[1]) { sysseek($f, 0, 0); sysread($f, $b, 4) } printf "%d\n", (time - $t) * 1e9 / $ARGV[1]' "$1" "$2"
  elif have python3; then
    python3 -c 'import os, sys, time
fd = os.open(sys.argv[1], os.O_RDONLY)
n = int(sys.argv[2])
t = time.perf_counter()
for _ in range(n):
    os.pread(fd, 4, 0)
print(int((time.perf_counter() - t) * 1e9 / n))' "$1" "$2"
  else
    return 1
  fi
}
if [ -n "$cfg" ]; then
  base= mmio=
  timed=
  [ -n "$COUNTERS" ] && timed=$($SUDO "$COUNTERS" "$cfg" 20000 2>/dev/null)
  for w in $timed; do
    case $w in call_ns=*) base=${w#*=} ;; file_ns=*) mmio=${w#*=} ;; esac
  done
  if [ -z "$base" ] || [ -z "$mmio" ] || [ "$mmio" = 0 ]; then
    base=$(probe /dev/zero 20000)
    mmio=$(probe "$cfg" 20000)
  fi
  if [ -n "$base" ] && [ -n "$mmio" ]; then
    check timing-mmio INFO "timing of a trapping access (PCI config read, ns per read)" "config read ${mmio} ns, plain read ${base} ns, ratio $((mmio / (base + (base == 0)))) (a real PCIe read is under about 2000 ns; informational)"
  else
    check timing-mmio INFO "timing of a trapping access (PCI config read, ns per read)" "needs perl or python3"
  fi
else
  check timing-mmio INFO "timing of a trapping access (PCI config read, ns per read)" "no PCI device to read"
fi

# The temperature must follow the load on a real laptop: three seconds of work on every processor, then look again.
if [ -n "$z0" ] && [ -r "$z0/temp" ]; then
  t0=$(cat "$z0/temp")
  i=0
  while [ $i -lt "$ncpu" ]; do
    ( end=$(($(date +%s) + 3)); while [ "$(date +%s)" -lt $end ]; do :; done ) &
    i=$((i + 1))
  done
  wait
  t1=$(cat "$z0/temp")
  check thermal-load INFO "the temperature moves with load" "$(cat "$z0/type" 2>/dev/null) ${t0} -> ${t1} millidegrees after 3 s on every processor"
fi

meta end 1
