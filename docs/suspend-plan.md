# Suspend and resume

Save a running machine to the disk and carry on later where it was, open windows and all.

## How it works

`notvm ctl <disk> suspend` holds every processor, stops the devices' own work, writes `<disk>.suspend` and ends the
process. The next start of the same machine finds the file, loads it and carries on. The file is removed before the
guest runs a single instruction: going back to it a second time, after the disk has moved on, would corrupt the guest's
filesystem.

The file holds, in order: a header (version, the machine's shape), the interrupt controller, each processor, each
device, then the memory, leaving out pages that are all zeros.

A machine only resumes with the shape it was suspended with (memory, processors, devices) and with a disk that has not
changed since. Otherwise notvm says why and does not start; `--discard-state` boots it afresh.

## What can be suspended

Each device says how it is saved. One that does not say refuses, so a new device can never be left out by accident.

First: processors, timers, interrupt controller, memory, serial port, clock, firmware variables, TPM, disk, network
adapter, USB keyboard and pointer, the screen without 3D, sound, balloon.

Refused, with a message saying which: 3D acceleration (the picture lives in the Mac's GPU), a shared folder (open
files), USB devices and drives handed through, the camera, disposable machines.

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

Not tested yet: a signed-in Windows desktop, playing sound across a suspend, and the app's buttons by hand.

## Approaches

- **Save the whole machine (chosen).** What VMware, Parallels and UTM do. Needs nothing from the guest.
- **Ask the guest to hibernate.** Far less code, but every guest must be set up with swap, and it takes as long as a
  shutdown and boot.
