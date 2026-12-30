# UEFI firmware

notvm boots guests either directly (kernel + device tree) or through UEFI + ACPI. The UEFI path uses an EDK2
platform of our own, [firmware/NotvmVirt.dsc](../firmware/NotvmVirt.dsc), built for notvm's memory map.

## Build

Needs `brew install llvm lld acpica mtools e2fsprogs` and an EDK2 checkout (tested with commit `e01949c`):

```sh
git clone --recurse-submodules https://github.com/tianocore/edk2.git artifacts/edk2-src
./scripts/build-firmware.sh                    # RELEASE; use DEBUG for verbose serial logs
./scripts/build-firmware.sh RELEASE laptop     # the firmware of hardware revision 7 and later
```

The results are `artifacts/notvm-efi.fd` and `artifacts/notvm-efi-7.fd`.

## Two firmwares

A machine that exists keeps the firmware it has: a system that sealed a key to it (BitLocker) may ask for its recovery
key after a change. So there are two files side by side, in the app and in
`artifacts/`, and the machine's [hardware revision](stealth.md#the-hardware-revision) says which one it starts with
(`firmware_for` in [hardware.rs](../crates/notvm-core/src/hardware.rs)):

- `notvm-efi.fd`, for a machine of revision 6 or older. In a release it is the file 1.2.1 had, byte for byte (sha1
  `3e40477d089abfe00dcdece17b22383c229914e6`), and `scripts/release.sh` stops at any other. It is not built again: the
  source has moved on, and what `build-firmware.sh` makes by that name is for trying things from the source.
- `notvm-efi-7.fd`, for a machine of revision 7 or later. `--firmware` still names `notvm-efi.fd`, and the engine takes
  the newer file from the same folder.

No machine ever changes from one to the other by itself. Every release has both files; where the newer one is missing,
beside an engine built from the source:

- a new machine is made with revision 6, which is said in one line, and keeps it when the newer file is there later.
  `notvm img create`, which is told of no firmware, looks where its own program's is: in the app, or in `artifacts/`;
- a machine that is of revision 7 is not started, and the message says which file is missing and where it comes from.

Any other `--firmware` file is used as it is, whatever the machine.

`notvm-efi-7.fd` is as fixed as the older file (sha1 `a307c84ac9b2ef3f5dac4e7e986ca50dc4fd400c`), since the machines of
revision 7 may have sealed a key to it. A release build stops at any other, and once a release has it, `release.sh` takes
it from there. `build-app.sh` stops before it builds anything if one of the two files is missing. A firmware changed after that needs a revision and a name of its own.

`notvm-efi-7.fd` differs in what a guest sees:

- an ACPI **BGRT** table. The splash picture it describes is a plain white ring, drawn by `NotvmLaptopDxe`; it needs a
  screen, so a machine started without one has no BGRT;
- an ACPI **FPDT** table. When the loader was loaded and started is recorded only for a boot through a `Boot####` entry,
  not through the disk's fallback loader, and the reset's end is always 0. Linux reads it only if built with
  `CONFIG_ACPI_FPDT` (Debian 13's arm64 kernel is not);
- the boot menu's entry is called **Setup**, not `UiApp`. An `nvram` file that already has the entry keeps its name;
- BGRT, FPDT, XSDT and RSDP carry the OEM ID of the other tables, which matters for the Dell and Surface profiles;
- it can start at EL2, so `--nested` works ([below](#nested-virtualization)). The older file cannot.

What the TPM of one Debian machine measured (PCR 0 to 7, SHA-256) was the same with both files, with Secure Boot and
without, on 30 December 2026: neither firmware measures itself, and an `nvram` file that exists keeps its boot entries.
On a machine with a new `nvram` file PCR 1 differs, as the boot menu's entry has another name. Windows with BitLocker was
not tried, so nothing here relies on this.

## The same source, the same bytes

`build-firmware.sh` gives the same file in any folder, at any time and for any user, from the same EDK2 commit, the same
clang and lld and the same Secure Boot keys (`fetch-secureboot-keys.sh` fetches pinned ones); it prints the first two
with the file's checksum. For that it takes the date in the file from EDK2's commit, gives EDK2's stack guards fixed
values instead of random ones, and calls EDK2's `GenFw` through [a script](../firmware/BuildTools/GenFw) that keeps the
folder's path out. No path of the Mac that built it is in the file: the script looks before the parts are packed, and stops if
there is one.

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
