# Bringing a machine from UTM or Parallels

A single disk of another program (qcow2, VMDK, VDI, VHD or VHDX) is brought over the same way: drop it, or pick it
with Use an Existing Disk. The machine gets a copy, and the file is only read.

- A fixed-size VHD, the kind with all its room taken from the start, is copied like the others, whatever it is called.
  As a second disk or a USB drive it is refused: copy the disk out of it first, with `notvm img import`. A disk that a
  machine has already run from, which shows by the variables, TPM state, snapshots or saved state beside it, is taken as
  it is. If you added such a file in 1.5.0 or before and never started the machine, the start is refused: remove the
  machine from the list, then drop the file on notvm.
- Some images need other files: the disk they sit on, their parts, or the one that holds their data. The app shows the
  name of every one and asks before it reads them. It reads none for a disk that a machine lists or that is in the app's own folder
  of disks, and it does not read such a disk for another image.

Drop a `.utm` or `.pvm` on the window or the welcome, open it with notvm, or pick it with Use an Existing Disk. The new
machine gets the old one's name, processor count, memory, disks (copied), network kind and, from UTM's QEMU machines, its
boot entries. The original is only read.

**No export made by the real programs has been tried.** The readers follow UTM's sources, QEMU's description of the
Parallels disk format and the XML that Parallels writes, and are tested on files made by hand after them. Nor has an
imported machine been booted.

| | UTM, QEMU | UTM, Apple | Parallels |
|---|---|---|---|
| Disks | qcow2 or raw | raw | expanding or plain, with snapshots applied |
| Firmware variables | boot entries, shim's keys | not carried | not carried |
| macOS | | disk and the Mac's identity | not read |

- A machine for Intel processors is refused. Parallels does not say which processor a machine is for in a documented
  way, so the boot programs on its EFI system partition are asked. One without that partition that starts through BIOS
  is refused too.
- Two disks at most come over, and one of a macOS machine; CD and DVD images do not.
- A bridged network becomes the usual one, since a bridge needs an administrator.
- A saved state does not come over. A Parallels machine that is running, or was not shut down, is refused, and so is an
  encrypted one.
- Secure Boot keys do not come over: notvm's firmware puts in its own.
- Drivers for the other program's hardware stay in the guest. Windows may need the drivers of the usual notvm hardware.

What the machine leaves behind is written in its notes.
