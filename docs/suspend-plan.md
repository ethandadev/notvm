# Suspend and resume

Save a running machine to the disk and carry on later where it was, open windows and all.

## How it works

`notvm ctl <disk> suspend` holds every processor, stops the devices' own work, writes `<disk>.suspend` and ends the
process. The next start of the same machine finds the file, loads it and carries on. The file is removed before the
guest runs a single instruction: going back to it a second time, after the disk has moved on, would corrupt the guest's
filesystem.

The version number says how the file is laid out, for which hardware, and which release's devices filled it in. A notvm
that does not know the number says that another version wrote the file, and leaves it as it is. So 1.5.1 and older do
with every file of 1.6, and 1.6 reads all of theirs.

The file holds, in order: a header (version, the machine's shape), the interrupt controller, each processor, each
device, then the memory, leaving out pages that are all zeros.

A machine only resumes with the shape it was suspended with (memory, processors, devices) and with a disk that has not
changed since. Otherwise notvm says why and does not start; `--discard-state` boots it afresh.

## What can be suspended

Each device says how it is saved. One that does not say refuses, so a new device can never be left out by accident.

First: processors, timers, interrupt controller, memory, serial port, clock, firmware variables, TPM, disk, network
adapter, USB keyboard and pointer, the screen without 3D, sound, balloon.

Later additions:

- **Shared folder.** The files the guest has open are recorded and opened again; deleted files still open keep their
  contents, up to 256 MiB.
- **USB.** A virtual drive saves the command in hand, and comes back as a new drive if its image changed. The camera
  saves how it was set up. A real device is shown to the guest as unplugged and plugged in again.
- **3D.** virglrenderer has no way to save itself. The adapter keeps each resource's arguments and, per OpenGL
  context, the commands that would make its objects and current state again; contents are read back from the GPU. On
  resume they are all made again under the same numbers. Multisampled contents are not kept.

Refused, with a message saying which: a running Vulkan program (its state is in the renderer's own process), and
disposable machines.

Network connections that were open are lost, as when a laptop sleeps for long.

## Tested

On copies of the Arch Linux ARM disks, on an M3 Max with macOS 26:

- A kernel boot with a serial console: shell variables, a file in `/tmp`, a background loop, disk writes and network
  all carried over, through two suspends in a row.
- A firmware boot with screen, sound, TPM and balloon: the same TPM measurements, the KDE login screen back pixel
  for pixel, and typing into it worked.

- A copy of a Windows 11 machine (6 processors, 8 GB, Secure Boot, USB network adapter), three suspends in a row at
  the sign-in screen: the same picture back, mouse and keyboard working, and network traffic after resuming. The
  file was 7 GB and took about 6 seconds to write. Windows was not signed in to, so open programs were not checked.

- KDE Plasma with 3D, with Konsole, Dolphin and a running OpenGL program, two suspends in a row: the same picture,
  the program still drawing, menus and typing working.
- The same with the Vulkan switch on and no Vulkan program running.

- The Debian lab machine (December 16): with a desktop and with `--stealth`, two suspends in a row each, and once
  with 20 processors on a 14-core M3 Max. A loop left running carried on, every processor ran a program afterwards,
  and the kernel logged nothing. A forwarded port did not answer for about 25 seconds after a resume, which is fixed.

The guest's clock does not count the time it was suspended (its counter is not moved on: a jump of hours would trip
the guest's lockup detectors and watchdogs). Nothing tells the guest it was away, so it does not read the clock chip
again. The network cable is replugged after a resume for time services that watch it; in the lab machine, which
reaches no time server, the clock stayed behind until the helper script's [`clock` mode](sharing.md#the-clock-linux)
was installed, and with it was right within 12 s of resuming.

Not tested yet: a signed-in Windows desktop, playing sound across a suspend, a shared folder or virtual USB drive in a
running guest, refusing a running Vulkan program, and the app's buttons by hand.

## Approaches

- **Save the whole machine (chosen).** What VMware, Parallels and UTM do. Needs nothing from the guest.
- **Ask the guest to hibernate.** Far less code, but every guest must be set up with swap, and it takes as long as a
  shutdown and boot.
