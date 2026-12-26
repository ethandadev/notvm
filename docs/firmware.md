# UEFI firmware

notvm boots guests either directly (kernel + device tree) or through UEFI + ACPI. The UEFI path uses an EDK2
platform of our own, [firmware/NotvmVirt.dsc](../firmware/NotvmVirt.dsc), built for notvm's memory map.

## Build

Needs `brew install llvm lld acpica mtools e2fsprogs` and an EDK2 checkout (tested with commit `e01949c`):

```sh
git clone --recurse-submodules https://github.com/tianocore/edk2.git artifacts/edk2-src
./scripts/build-firmware.sh          # RELEASE; use DEBUG for verbose serial logs
```

The result is `artifacts/notvm-efi.fd`.

## Boot Arch through it

```sh
./scripts/fetch-arch.sh && ./scripts/make-arch-disk.sh   # rootfs, kernel, initramfs
./scripts/make-uefi-disk.py                              # GPT disk: ESP with systemd-boot + the root filesystem
./scripts/run-uefi.sh                                    # login: root / root
```

The disk's `/boot` is the ESP, so a kernel update inside the guest (`pacman -Syu`) is what boots next, and the root
filesystem is grown to 64 GiB (`--root-size`). The script will not replace an existing disk without `--force`, which
erases everything installed in the guest.

## How the tables get there

The VMM writes a "table pack" into guest RAM and points at it from the device tree it gives the firmware. The
format is documented in [tablepack.rs](../crates/notvm-core/src/tablepack.rs). Our `NotvmTablesDxe` driver:

- installs the ACPI tables (FADT, MADT, GTDT, MCFG, SPCR, PPTT, SSDT, DSDT) with the standard ACPI protocol;
- publishes the SMBIOS 3 entry point;
- sets the firmware vendor and revision in the EFI system table to match the SMBIOS BIOS vendor.

So the identity comes from one `HardwareProfile`, and changing it needs no firmware rebuild.

## Display

With `--screen WxH`, `NotvmDisplayDxe` offers UEFI graphics output on the VMM's framebuffer, so firmware messages,
the boot loader and the OS console appear on screen before any OS graphics driver loads.

## Limits

- The serial console still shows a generic EDK2 banner before the OS starts. Guest software cannot read it.

If the build dies in the linker with `Symbol not found` or `Library not loaded`, Homebrew's `llvm` and `lld` are out
of step. Upgrade both, or point `LLVM_BIN` at a directory with a `clang` and `ld.lld` that match.

## Nested virtualization

With `--nested` the firmware starts at EL2, the hypervisor's level, and hands over there, so that the guest has KVM. Two
things of Apple's Hypervisor.framework are not as EDK2 expects, both measured by
[el2_timers.rs](../crates/notvm-hv/examples/el2_timers.rs) on an M3 Max with macOS 26:

- The virtual timer, which EDK2's platforms for virtual machines use, never fires at EL2. `NotvmTimerCounterLib` uses
  the physical timer there, and the virtual one at EL1 as before.
- Interrupts come to EL2 only when HCR_EL2 asks for them by name (IMO). EDK2 sets TGE, which the architecture says is
  enough. `NotvmPlatformPeiLib` sets IMO, FMO and AMO as well.

## UEFI variables

Boot entries and Secure Boot keys live in a 1 MiB NOR flash, saved to the file given with `--nvram` (by default
`<disk>.nvram`). A `--disposable` VM starts from that file and leaves it unchanged.

## TPM 2.0

A firmware boot has a TPM when libtpms is installed (`brew install libtpms`); `--no-tpm` leaves it out. notvm provides
the registers and the ACPI table, libtpms carries out the commands, and the TPM answers as a chip from a hardware maker
rather than as software. Its keys and counters are saved to `<disk>.tpm`, which belongs with the disk: a system that has
sealed something to the TPM (BitLocker does) will not unlock without it. `NotvmTpmDxe` starts it, since this firmware
has no PEI phase to do so.

## The setup screen's part

notvm's own setup screen ([setup-screen.md](setup-screen.md)) edits this firmware's variables before the machine starts:
`BootOrder` (the boot order), `BootNext` (boot once) and, for Secure Boot off, the removal of `PK`. It reads and writes the
variable store in `<disk>.nvram` in place, with the same format the firmware uses, and only for variables that are there.

## Secure Boot

Off by default, because Arch Linux ARM's kernel is not signed. To turn it on, fetch Microsoft's keys, build the
firmware with them and start the VM with `--secure-boot`:

```sh
./scripts/fetch-secureboot-keys.sh
./scripts/build-firmware.sh
```

On that first start the firmware enrols the keys and restarts. They are then in `<disk>.nvram`, so Secure Boot stays on
without the flag. Deleting that file turns it off again (and loses the other UEFI variables).
