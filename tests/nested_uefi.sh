#!/bin/bash
# Boot the lab machine (docs/lab-vm.md) through the UEFI firmware with --nested, and have its KVM run a guest of three
# instructions, which writes the exception level it is at. Then restart it from inside and do that again.
#
#   NOTVM_BIN=target/release/notvm NOTVM_FIRMWARE=artifacts/notvm-efi.fd tests/nested_uefi.sh
#
# It needs an M3 or newer, macOS 15 and a stopped lab machine ($NOTVM_LAB), whose files change as in any other start.
set -eu
lab() { "$(dirname "$0")/../scripts/lab-vm.sh" "$@"; }

inside() {
  lab ssh 'sudo python3 -' <<'PY'
import ctypes, fcntl, mmap, os, struct
kvm = os.open("/dev/kvm", os.O_RDWR)
vm = fcntl.ioctl(kvm, 0xAE01, 0)  # KVM_CREATE_VM
code = mmap.mmap(-1, 4096)
# movz x1, #0x1000, lsl #16; mrs x0, CurrentEL; str w0, [x1]; b .
code.write(struct.pack("<4I", 0xD2A20001, 0xD5384240, 0xB9000020, 0x14000000))
at = ctypes.addressof(ctypes.c_char.from_buffer(code))
fcntl.ioctl(vm, 0x4020AE46, struct.pack("<IIQQQ", 0, 0, 0x40000000, 4096, at))  # KVM_SET_USER_MEMORY_REGION
cpu = fcntl.ioctl(vm, 0xAE41, 0)  # KVM_CREATE_VCPU
target = fcntl.ioctl(vm, 0x8020AEAF, bytes(32))  # KVM_ARM_PREFERRED_TARGET
fcntl.ioctl(cpu, 0x4020AEAE, target)  # KVM_ARM_VCPU_INIT
pc = ctypes.c_uint64(0x40000000)
fcntl.ioctl(cpu, 0x4010AEAC, struct.pack("<QQ", 0x6030000000100040, ctypes.addressof(pc)))  # KVM_SET_ONE_REG
run = mmap.mmap(cpu, fcntl.ioctl(kvm, 0xAE04, 0))  # KVM_GET_VCPU_MMAP_SIZE
fcntl.ioctl(cpu, 0xAE80, 0)  # KVM_RUN
reason, = struct.unpack_from("<I", run, 8)
address, value, size, write = struct.unpack_from("<QQIB", run, 32)
assert (reason, address, size, write) == (6, 0x10000000, 4, 1), (reason, hex(address), size, write)
assert value & 0xFFFFFFFF == 4, "the guest inside is not at EL1: %#x" % value
print("the guest inside ran, at EL1")
PY
}

# A machine that is running already is someone else's: the trap below must not stop it.
[ "$(lab status)" = "not running" ] || { echo "nested_uefi: the lab machine is running: stop it first" >&2; exit 1; }
trap 'lab stop >/dev/null 2>&1 || true' EXIT
lab start --opt --nested
inside
before=$(lab ssh 'cat /proc/sys/kernel/random/boot_id')
lab ssh 'sudo reboot' || true
for _ in $(seq 60); do
  sleep 1
  now=$(lab ssh 'cat /proc/sys/kernel/random/boot_id' 2>/dev/null) || continue
  [ "$now" = "$before" ] || break
done
[ "${now:-$before}" != "$before" ] || { echo "nested_uefi: the machine did not come back from its restart" >&2; exit 1; }
inside
echo "nested_uefi: passed"
