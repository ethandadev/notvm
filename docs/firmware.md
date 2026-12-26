# UEFI firmware

notvm boots guests either directly (kernel + device tree) or through UEFI + ACPI. The UEFI path uses an EDK2
platform of our own, [firmware/NotvmVirt.dsc](../firmware/NotvmVirt.dsc), built for notvm's memory map.

## Build

Needs `brew install llvm lld acpica mtools e2fsprogs` and an EDK2 checkout (tested with commit `e01949c`):

```sh
git clone --recurse-submodules https://github.com/tianocore/edk2.git artifacts/edk2-src
./scripts/build-firmware.sh                    # RELEASE; use DEBUG for verbose serial logs
./scripts/build-firmware.sh RELEASE laptop     # the firmware of hardware revision 5 and later
```

The results are `artifacts/notvm-efi.fd` and `artifacts/notvm-efi-5.fd`.

## Two firmwares

A TPM measures the firmware, so a machine that exists keeps the one it has: a system that sealed a key to it
(BitLocker) would ask for its recovery key after a change. `notvm-efi.fd` is that firmware. A machine of
[hardware revision](stealth.md#the-hardware-revision) 5 started with a file of that name gets `notvm-efi-5.fd` from the
same folder instead, if it is there; if it is not, the machine starts with `notvm-efi.fd` and says so, and its firmware
changes once the newer file is put there. Any other `--firmware` file is used as it is. Releases keep shipping the last
release's `notvm-efi.fd` (`scripts/release.sh`).

`notvm-efi-5.fd` differs in what a guest sees:

- an ACPI **BGRT** table. The splash picture it describes is a plain white ring, drawn by `NotvmLaptopDxe`; it needs a
  screen, so a machine started without one has no BGRT;
- an ACPI **FPDT** table. When the loader was loaded and started is recorded only for a boot through a `Boot####` entry,
  not through the disk's fallback loader, and the reset's end is always 0. Linux reads it only if built with
  `CONFIG_ACPI_FPDT` (Debian 13's arm64 kernel is not);
- the boot menu's entry is called **Setup**, not `UiApp`. An `nvram` file that already has the entry keeps its name;
- BGRT, FPDT, XSDT and RSDP carry the OEM ID of the other tables, which matters for the Dell and Surface profiles.

The firmware file holds the path it was built at. Build one that is to be released from a folder that names nobody:
`release.sh` stops otherwise.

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
