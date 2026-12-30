<div align="center">

<img src="docs/images/icon.png" width="112" alt="">

# notvm

**A virtual machine for your Mac that thinks it's a laptop.**

Run Linux and Windows on Apple silicon, in a machine that tries not to look like one.

[![Latest release](https://img.shields.io/github/v/release/ethandadev/notvm?label=release&color=6d4aff)](https://github.com/ethandadev/notvm/releases/latest)
![macOS 26](https://img.shields.io/badge/macOS-26-1c1650)
![Apple silicon](https://img.shields.io/badge/Apple-silicon-1c1650)
![MIT licence](https://img.shields.io/badge/licence-MIT-ff7a59)
[![GitHub stars](https://img.shields.io/github/stars/ethandadev/notvm?style=flat&color=6d4aff)](https://github.com/ethandadev/notvm)

### [Download for macOS](https://github.com/ethandadev/notvm/releases/latest)

Free and open source. Needs an M1 or newer Mac on macOS 26.

If notvm is useful to you, a [star on GitHub](https://github.com/ethandadev/notvm) helps other people find it.

[Website](https://notvm.ethandadev.com) &nbsp; [Getting started](#getting-started) &nbsp; [Features](#what-you-can-do-with-it) &nbsp; [Speed](#speed) &nbsp; [Limits](#what-it-cant-do) &nbsp; [Help](#getting-help) &nbsp; [Developers](#for-developers)

<br>

<img src="docs/images/app.png" width="720" alt="The notvm app with a running Debian machine: its desktop, its processor and memory, and its hardware settings">

<br><br>

<a href="https://github.com/ethandadev/notvm/raw/main/app/Resources/Film.mp4"><img src="docs/images/film.jpg" width="860" alt="Watch the notvm film: a laptop on black under the words It just thinks it is"></a>

<a href="https://github.com/ethandadev/notvm/raw/main/app/Resources/Film.mp4">Watch the film (53 seconds)</a>

</div>

**It is for you if** you want a Linux desktop or server on your Mac, a safe place to try something, or a machine that
looks to its own system like a real laptop.

**It is not for you yet if** you depend on Windows every day, need 3D in Windows, or need a system made for Intel PCs.

Inside, the machine calls itself a ThinkPad X1 Carbon (or a Dell, HP, ASUS, Framework, or whatever you type), with an NVMe
drive, an Intel network card and ordinary USB. Nothing needs to be installed in it. notvm is written from scratch in Rust
on Apple's `Hypervisor.framework`, without QEMU.

## Getting started

1. Open the `.dmg` and drag notvm into Applications. Or use Homebrew, which also gives you the `notvm` command:

   ```bash
   brew install --cask ethandadev/tap/notvm
   ```

2. Choose **Get an Installer** and pick Debian, Ubuntu Server, Fedora Server, Alpine, Arch Linux ARM (the installer of
   [Archboot](https://archboot.com/), a community project), FreeBSD or OpenBSD.
3. The installer starts in the machine's window. Answer its questions there.

**Have an installer already?** Drop it on the window. notvm offers a throwaway machine, which is deleted, disk and all,
when it powers off.

**Have a disk from another program?** Drop a qcow2, VMDK or raw image on the window, and notvm copies it into a disk of
its own. Images written by QEMU's `qemu-img` came across byte for byte; none from VMware has been tried.
VirtualBox's VDI, and VHD and VHDX, are read on the command line only, by `notvm img import`.
[What is read](docs/command-line.md#disks-from-other-programs)

**Have a machine in UTM or Parallels?** Drop its `.utm` or `.pvm` on the window. This was tried only with bundles made by
hand, not with a real one. [What comes over](docs/importing.md)

**Windows** needs your own Windows 11 ARM installer and licence. **How to Get Windows 11…**, in **Get an Installer**, walks
you through Microsoft's download page.

**macOS** is not proven. **Get an Installer** can fetch it from Apple (about 17 GB), but no installation has finished in a
test. It runs on Apple's Virtualization framework, not notvm's engine, so it has no snapshots, suspend, hardware names or
USB passthrough.

<table>
<tr>
<td width="50%"><img src="docs/images/linux-desktop.jpg" alt="A KDE Plasma desktop running in notvm"></td>
<td width="50%"><img src="docs/images/windows-desktop.jpg" alt="The Windows 11 desktop running in notvm"></td>
</tr>
<tr>
<td align="center">Arch Linux with KDE Plasma</td>
<td align="center">Windows 11 ARM</td>
</tr>
</table>

## Which systems work

| System | Tested so far |
|---|---|
| **Debian 13** | Works: installed, and tested the most |
| **Fedora KDE Plasma 45** | Works: installed, with its desktop, sound and 3D |
| **Kali, Void, NixOS, Chimera, Alpine** | Work: installed, with a small desktop and 3D. On Alpine no sound was tried |
| **Ubuntu Server 26.10, Rocky Linux 10.3, Gentoo** | Work: installed, text only |
| **Arch Linux ARM** | Works, with a KDE Plasma desktop and 3D. Not tried again since 1.0.0 |
| **FreeBSD 15.2** | Works: installed, text only. The screen keeps its size when the window changes |
| **OpenBSD 8.0** | Works, with its own small desktop, once installed over the serial console. The screen keeps its size |
| **OpenWrt 25.12** | Runs, but has no network until you add a driver. The new VirtIO network card may do without; not tried |
| **Windows 11 ARM** | Installs and runs to the desktop on machines made by 0.9.0. No 3D. On new 1.0.0 machines, only the start of its installer was tried. Not tried with 1.1.0 or later |
| **openSUSE Tumbleweed** | Only its installer was started |
| **macOS** | Not proven: no installation finished in a test yet |
| **Systems for Intel PCs** | Don't run |

Only ARM (arm64) systems run. The Linux and BSD systems were tried with 1.1.0 or a test build of it, except Arch. Of 99
programs and games, nearly all in Debian and most of them tried with that test build or 1.0.0, 74 worked, 4 had a
problem, 1 did not work, and 20 were only started or not tried. Three earlier problems in notvm's 3D are fixed in 1.2. [The details](docs/compatibility.md)

## What you can do with it

**In the app**

- **Suspend** a running machine and pick it up later with everything still open. It can also suspend by itself when idle.
- **Go back**: take a snapshot before an update and restore it if the update goes wrong. They can
  be renamed, and seen as a tree.
- **Try something risky** in a throwaway machine that is gone when you shut it down.
- **Fork a running machine** into a second one that carries on from the same moment.
- **Copy a machine**, keep one as a template, or export it as one `.notvm` file for another Mac.
- **Send it to another Mac** on your network, paired by a six-digit code. Not tried between two real Macs yet.
  [How it works](docs/app-extras.md#send-to-another-mac)
- **Encrypt a new machine** with a password: its disk, UEFI variables, TPM and suspended memory.
  [What is protected](docs/encryption.md)
- **Fill the screen**: <kbd>⌃</kbd> <kbd>⌥</kbd> <kbd>↩</kbd> hands over the display and the whole keyboard, ⌘Tab
  included. [Immersive mode](docs/immersive.md)
- **Move files**: share a folder from your Mac, or drop files on a running machine's page. A small optional script adds a
  shared clipboard. [Sharing](docs/sharing.md)
- **Lend it your camera, microphone, trackpad, game controller or a USB device**, or Touch ID as a
  [fingerprint reader](docs/fingerprint.md). All are off until you turn them on. No real controller or finger was tried yet.
- **Plug in disk images** while it runs, as a CD or a USB stick.
- **Cut it off** from the internet, or give several machines a private network of their own.
- **Give a Linux machine up to four monitors**, each in a window of its own. Not tried on real displays yet.
- **Freeze a machine's picture** with <kbd>⌃</kbd> <kbd>⌥</kbd> <kbd>L</kbd> to select text and click links in it. Not tried in a
  real machine's window yet. [Live Screen](docs/app-extras.md#live-screen)
- **Copy the text** on a machine's screen, and send it keys that the Mac keeps for itself, such as Alt-Tab.
- **Play games in Linux**: a game gets the mouse by itself. Minecraft 26.4.1 was played with 3D on.
- **Choose what the Command key is** in the machine: Super, Control, Alt or automatic.
- **Record the screen** to an MP4, with the machine's sound if you like.
- **Let it feel like a laptop**: the Mac's volume and brightness keys in immersive mode, its light sensor, a battery you can
  pretend to run on, and a fan you can hear. The real keys and the fan were not tried yet.
- **Choose what it calls itself**, Arm laptops included: Surface Laptop 7, ThinkPad T14s, XPS 13.
- **Hold it back**: limit its network, keep it on the efficiency cores. Its process runs in a macOS
  [sandbox](docs/sandbox.md), with a few exceptions.
- **Run x86-64 programs in a Linux machine**, through box64 or FEX-Emu, set up from the Machine menu. Not every program works.
  [What was tried](docs/x86-programs.md)
- **Find it quickly**: search, tags, pins, and a command palette on <kbd>⌘</kbd> <kbd>K</kbd>. [App extras](docs/app-extras.md)

**From the command line only, for now**

- Virtual machines inside a Linux machine (`--nested`), on an M3 or newer.
- An encrypted second disk, and a serial port.
- `notvm scorecard`, which shows [what virtualization detectors still see](docs/scorecard.md).

Everything is in the [command line guide](docs/command-line.md), with the keys that work in a machine's window.

## Speed

Against Apple's Virtualization.framework, with the same Linux on the same Mac (M3 Max, 4 cores, 4 GiB, median of three
runs):

| | notvm | Apple |
|---|---|---|
| Start to login prompt | 6.9 s | 7.0 s |
| SHA-256, one core | 2,916 MB/s | 2,949 MB/s |
| AES-256-GCM, four cores | 28.0 GB/s | 27.8 GB/s |
| Python loop | 1.28 s | 1.29 s |
| 2000 process starts | 0.47 s | 0.48 s |
| Disk write, 1 GiB | 1.7 GB/s | 1.7 GB/s |
| Disk read, 1 GiB | 8.2 GB/s | 6.0 GB/s |
| 4 KiB disk reads, one at a time | 118,000 /s | 23,000 /s |
| 4 KiB disk writes, each flushed | 1,700 /s | 6,700 /s |

Measured on 12 December 2026 with an early build, and not measured again on 1.0.0. The disk reads are of data the Mac
already had in memory; reads from the drive itself are slower. The last row is slower on purpose: notvm puts a write
barrier after each flushed write, so that what the machine has saved is still there if the Mac crashes. Up to 1.3.0 a raw
disk could lose some of it. A real power cut was not tried.

3D in Linux got faster in 1.0.0. In the lab machine glmark2 (OpenGL) went from 460 to 1049, on the Mac's efficiency
cores, and vkmark (Vulkan) from 907 to 1465, at normal priority. [All the numbers, and how they were
taken](docs/benchmarks.md)

## What it can't do

- **Hide completely.** In Linux, `systemd-detect-virt` and `virt-what` find nothing. A closer look does: of the 41 checks in
  notvm's own [scorecard](docs/scorecard.md), a new machine passes 28 and fails 5, and 8 only inform (with an Arm laptop
  profile: 30, 3 and 8). An Intel laptop with an Apple processor is one giveaway, timing is another, and 3D is a virtual device by name. [What shows, and what
  `--stealth` hides](docs/stealth.md)
- **Run systems made for Intel PCs.** Only ARM systems run. Single x86-64 programs can run inside Linux, slowly and not all
  of them.
- **Promise much about Windows.** It installs, with TPM and Secure Boot, and runs to the desktop on machines made by
  0.9.0. On new 1.0.0 machines only the start of its installer was tried. Little else has been tested.
- **Speed up Windows graphics.** 3D is for Linux only, experimental and off by default. Use it only with a machine you
  trust.
- **Use your Mac's built-in Wi-Fi or Bluetooth.** The machine shares your Mac's connection instead. A USB device can be
  handed over, but one that macOS already uses must be ejected first, and needs `sudo`.
- **Show several monitors in Windows.** Only Linux machines can have more than one, and Immersive fills one display.
- **Join your network as a computer of its own**, except with `--bridge` and `sudo`, which has not been tried on a real
  network.
- **Run Vulkan safely.** Leave it off for now: a faulty program in a machine that has it turned on may be able to crash
  the whole Mac. It is off unless you turned it on, and the usual 3D (OpenGL) does not use it.
- **Confine everything.** Machines with the camera, the microphone, the fingerprint reader or Vulkan run outside the
  sandbox, and it has not been tried in a window yet. [What it covers](docs/sandbox.md)

## Updating

**Check for Updates…**, in the notvm menu, finds the newest release and offers to install it. notvm can look once a day by
itself: it asks you once, and **Settings ▸ General** changes your answer. A check is one anonymous request to GitHub.

An update is installed only if it is newer, signed by the same developer and notarized by Apple, and never while a machine
is running. If notvm can't replace itself, it offers the download page. Updating from the app is fine with Homebrew too.

## Getting help

In the app, **Help ▸ Report a Bug**; from the command line, `notvm report <machine>`. Both make a report on your Mac
that you look through and attach yourself; nothing is sent for you. Then
[open a bug report](https://github.com/ethandadev/notvm/issues/new?template=bug_report.yml). For other help see
[SUPPORT.md](SUPPORT.md), and report security problems privately as [SECURITY.md](SECURITY.md) says.

## For developers

- [Building from source](docs/developing.md)
- [Command line](docs/command-line.md)
- [How it works](docs/architecture.md)
- [Roadmap](ROADMAP.md), [status](docs/status.md) and [contributing](CONTRIBUTING.md)

MIT licence. Third-party notices are in [NOTICE.md](NOTICE.md).
