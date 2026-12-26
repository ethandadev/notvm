# The setup screen

Press F2 or Delete at the start of a machine and notvm shows its own setup screen, the kind a PC's firmware has: blue and
grey, a bitmap font of our own (5 by 7 dots, no outside font or logo), pages along the top. It is not part of the
guest's firmware. notvm draws it into the guest's framebuffer before the guest starts, reads the keys itself (they never
reach the guest), and the guest starts, or starts again, when you leave. Every option is a real setting of the machine.

![The prompt before the machine starts](setup-screen-splash.png)

## When it is there

- With a window (`--window`, and so every machine started from the app) a machine that starts from firmware shows the
  prompt for two seconds ("Setup prompt at start" on the Main page changes that, down to Off). Any other key, Enter,
  Esc or the end of the time starts the machine. A machine that is resumed from a saved state skips it.
- Without a window nothing is shown, so scripts and CI are as they were. `--setup-screen` shows it anyway (with
  `--screenshot` the pictures are the machine's screen; `notvm ctl <disk> key F2` types the key).
- `--no-setup-screen` leaves it out. In the app: the machine's setting "Setup screen at start (F2 or Delete)".
- `--stealth` may have it. A machine that hides it is virtual keeps its USB network adapter, and that row says so.
- It needs a screen and a USB keyboard. A machine started with `--kernel` (no firmware) has no setup screen.

## Pages

![Main](setup-screen-main.png)

- **Main**: the model, serial number, firmware, disk, processors and memory as the guest sees them, and the prompt time.
- **Boot**: the 1st, 2nd and 3rd boot device (hard disk, USB and CD images, network) and "Boot once from". The firmware's
  boot entries are listed. Changing a slot swaps it with the one that has the device, so the order stays complete.
- **Security**: Secure Boot (on enrolls Microsoft's keys at the next start, off removes the platform key) and the TPM.
- **Hardware**: processors (1 up to the Mac's), memory, the USB display adapter and the network adapter (Intel PCI card,
  USB adapter, none).
- **Exit**: save and restart, discard and boot, load defaults.

![Boot](setup-screen-boot.png) ![Hardware](setup-screen-hardware.png)

Keys: Left and Right choose the page, Up and Down the row, `+`, `-`, Enter and Page Up/Down change it, F9 loads the
defaults (what the command line and the app give), F10 saves and restarts, Esc leaves (to the Exit page if something
changed). The bottom line says what is different from before.

## Where the settings go

F10 writes `<disk>.setup` beside the disk (for a machine of the app that is next to its `.nvram` and `.tpm`; the app's
Library renames and deletes it with the disk; an exported or sent machine carries it, without a chosen network card\nand with processors and memory cut to what the other Mac has). It is the same flat `name = value` syntax as a machine's file:

```toml
cpus = 2
mem = 3072
secure-boot = false
tpm = true
nic = "usb"            # intel, usb, virtio or none
usb-display = false
boot-order = ["usb", "disk", "net"]
boot-once = "disk"     # used for one start, then removed
setup-delay = 5        # seconds of the prompt; 0 is off
```

Only what differs from the command line and the app is written, and a setting changed back to what they say is taken out
again; with nothing left the file is removed. Its settings come after the command line's, are applied on the next start
(the screen's save restarts the machine for you: the supervisor starts the VMM again) and the console says so ("the
setup screen's settings apply: ..."). A file that cannot be understood is left out with a word on the console, and the
machine starts as the command line says. It is written with mode 0600, by a rename.

How each reaches the machine:

- `cpus`, `mem`, `tpm`, `nic`, `usb-display`, `secure-boot`: the options of the same names (`--cpus`, `--mem`, `--no-tpm`,
  `--nic`, `--no-usb-display`, `--secure-boot`) are set from them.
- `boot-order`, `boot-once`, Secure Boot off: before the firmware starts, notvm edits its variable store, `<disk>.nvram`:
  `BootOrder` is sorted by device class (disk, USB or CD, network; the firmware's own entries such as the UEFI shell stay
  last), `BootNext` is set once, and `PK` is deleted. Nothing outside the variable store is touched. See
  [firmware.md](firmware.md).

## No bootable device

![No bootable device](setup-screen-noboot.png)

If no disk is attached, or neither the disk nor a USB or CD image looks bootable (a boot signature or partition table at
the start, or an ISO 9660 image), the same screen says "No bootable device" instead of a black screen, and with a sound
card the machine beeps once long and twice short through it (the guest's own audio is left alone if it is playing).
F2 or Delete opens setup; Enter starts the firmware anyway (which then shows its own menu).

## What was tried

In the Debian lab guest (a clone of the lab machine; headless, `--screenshot`, F2 typed by `ctl key F2`):

- Every page was drawn and looked at. Boot order changed to USB first and saved: `boot-order` in the file, the firmware's
  `BootOrder` changed from `[UiApp, Shell]` to the Samsung disk first, and the machine came up.
- Processors 4 to 2, saved: after the restart `nproc` said 2. 3 as well. Setting it back to 4 removed the file's line.
- Secure Boot on, saved: the guest's `SecureBoot` variable read 1 and `PK` was there. Off, saved: 0, and no `PK`.
- TPM off, saved: `/dev/tpm0` was gone in the guest.
- The file written with `--sandbox` on (the sandbox allows `<disk>.setup` and its temporary file).
- An empty disk: the "No bootable device" screen, and Enter started the firmware's menu.

Not tried: the real window (see below), hearing the beep (the code plays it through the sound card; nothing listened),
a USB or network entry in the boot order of a real machine (the firmware here persists no entry for a USB image or a
network, so there was nothing to put first; the unit tests cover the variable editing on a built store), memory and the
network adapter in a guest, Windows, macOS guests (no firmware, no setup screen). The 5 by 7 font draws the descenders
of g, p, q and y short, so "setup" reads a little like "setuP".

Limits worth knowing: a first start of a new disk has no boot entries yet, so a boot order takes effect from the second
start; it is applied to entries the firmware keeps, not to devices as such. Keys that reach the stage are the USB
keyboard's; a machine with `--no-usb` cannot be typed on.

## Checklist for the real window

The headless path shares everything but the window. In the real one, please look at:

1. Start a machine from the app (Debian or any with firmware). The blue prompt shows for two seconds, then the firmware's
   own logo or console follows without a flash of the old screen.
2. Press F2 while it is up, and also Delete: setup opens. The window's keys all go to it (arrows, F-keys, `+`, `-`
   on the main row and the keypad). Nothing arrives in the guest afterwards (type nothing at the login prompt and check it
   is empty).
3. With the app's "Setup screen at start" off, the prompt is not there.
4. Change processors to 2, F10: the window stays, the screen goes blank, the guest starts with 2 (`nproc`).
5. Resize the window and go full screen while setup is up: the picture scales without blur (the setup is an integer
   multiple of the framebuffer's size, centered).
6. A new machine with an empty disk shows "No bootable device", and you hear the beep.
7. Pause, Suspend and Close while the prompt is up do not hang.
