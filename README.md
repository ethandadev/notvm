<div align="center">

<img src="docs/images/banner.svg" alt="notvm: Linux and Windows on your Mac, in a machine that doesn't look virtual" width="100%">

<br>

[![Download for Mac](https://img.shields.io/badge/⬇_Download_for_Mac-Apple_silicon-7c5cff?style=for-the-badge)](https://github.com/ethandadev/notvm/releases/latest)

[![Latest release](https://img.shields.io/github/v/release/ethandadev/notvm?label=latest)](https://github.com/ethandadev/notvm/releases)
[![CI](https://github.com/ethandadev/notvm/actions/workflows/ci.yml/badge.svg)](https://github.com/ethandadev/notvm/actions)
![macOS 26](https://img.shields.io/badge/macOS-26-black)
![License](https://img.shields.io/badge/license-MIT-blue)

**[See it](#see-it)** · **[Get started](#get-started)** · **[What it does](#what-it-does)** · **[Speed](#speed)** · **[Questions](#questions)** · **[For developers](#for-developers)**

</div>

## See it

<p align="center">
  <img src="docs/images/app.png" alt="The notvm app running a Linux machine" width="820">
  <br><sub>Your machines, live, in a native Mac app</sub>
</p>

<table>
<tr>
<td width="50%"><img src="docs/images/linux-desktop.jpg" alt="A KDE Plasma desktop running in notvm"><br><div align="center"><sub>Linux with KDE Plasma</sub></div></td>
<td width="50%"><img src="docs/images/windows-setup.jpg" alt="Windows 11 ARM's first-run setup running in notvm"><br><div align="center"><sub>Windows 11 ARM at first-run setup</sub></div></td>
</tr>
</table>

## Why notvm?

<table>
<tr>
<td width="33%" valign="top">

### 🕶️ Looks like a laptop
Inside, it calls itself a ThinkPad X1 Carbon, with an ordinary disk, network card and USB. Pick a Dell, HP, ASUS or Framework instead, or type your own.

</td>
<td width="33%" valign="top">

### ⚡ Fast
Computing runs at 92–99% of the Mac itself. It starts and reads disks as fast as Apple's own virtualization, or faster.

</td>
<td width="33%" valign="top">

### 🧳 Nothing to install inside
No guest tools. Linux and Windows use drivers they already have.

</td>
</tr>
</table>

> [!NOTE]
> "Doesn't look virtual" is a goal, not a promise. The screen adapter a desktop needs, shared folders and timing can all give a virtual machine away. [Details](#questions).

## Get started

**1.** [Download the latest `notvm.dmg`](https://github.com/ethandadev/notvm/releases/latest) and drag notvm into Applications. It's signed and notarized.

**2.** Open it. A short welcome shows you around.

**3.** Choose **Get an Installer**, pick Debian, Ubuntu Server or Fedora Server, and press Start.

You need a Mac with Apple silicon (M1 or newer) and macOS 26.

## What it does

Click to open any of these.

<details>
<summary><b>🖥️ A screen that feels native</b></summary>
<br>

The guest's pointer follows your Mac's, with nothing to capture or release. Linux changes resolution as you resize the window.

| Keys | What they do |
| --- | --- |
| ⌃⌥↩ | **Immersive mode**: the whole display and the whole keyboard, ⌘Tab included. Same keys to leave |
| ⌘V | Types your Mac's clipboard into the machine (US layout, plain text) |
| ⌃⌘F | Full screen, and back |
| ⌃⌘C | Copies a picture of the screen |
| ⌃⌘⌫ | Sends Control-Alt-Delete |

More about [Immersive mode](docs/immersive.md).
</details>

<details>
<summary><b>⏸️ Suspend, pause and snapshots</b></summary>
<br>

- **Suspend** saves the running machine and closes it. Start it again and your windows are still open.
- **Pause** freezes it where it is.
- **Snapshots** save a shut-down machine's disk in an instant, so you can go back after a bad update.
- **Duplicate** makes a second machine just as quickly.
- **Disposable** machines run on a throwaway copy.

Quit programs that use Vulkan before suspending. A real USB device appears unplugged and plugged in again.
</details>

<details>
<summary><b>📁 Files, sound, camera and USB</b></summary>
<br>

- **Shared folders**: hand a Mac folder to the machine, read-only if you like.
- **Sound** plays through your Mac.
- **Microphone and camera** are off until you turn them on. Tried only with test sources so far, not on a real call.
- **USB drives** from image files, and some real USB devices.
- **Installers and disk images** can be dropped on the window.
</details>

<details>
<summary><b>🎮 3D graphics (experimental)</b></summary>
<br>

Linux can draw with your Mac's GPU: OpenGL, and Vulkan 1.4. In glmark2 the 3D score was 2.9 times the processor-only one. It's off by default, programs can tell it is virtual, and you should only use it with a machine you trust. Windows has no 3D driver for it.
</details>

<details>
<summary><b>🕹️ Control from anywhere</b></summary>
<br>

Start, stop and snapshot from the menu bar. See all machines side by side. Links such as `open notvm://start/Debian` work from Shortcuts and launchers, and everything can also be done from the [command line](docs/command-line.md).
</details>

<details>
<summary><b>🚦 Keep it in its place</b></summary>
<br>

Set processors and memory, cap the network speed or unplug it, and run a machine quietly in the background on the efficiency cores. The machine's battery and charger are your Mac's.
</details>

## Speed

<p align="center"><img src="docs/images/speed.svg" alt="notvm against Apple's Virtualization.framework; the same figures are in the table below" width="900"></p>

<details>
<summary><b>All the numbers</b></summary>
<br>

The same Linux, kernel, 4 cores and 4 GiB, on an M3 Max with macOS 26, median of three runs. Both cache the disk in the Mac's memory.

| Test | notvm | Apple's Virtualization.framework |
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

Flushed writes are slower on purpose: notvm ends each in a write barrier, which keeps the machine's files whole if the Mac crashes.

**Against the Mac itself** (on battery):

| Test | Mac | notvm | notvm reaches |
|---|---|---|---|
| Integer, one core | 407 million/s | 405 million/s | 99% |
| Integer, four cores | 1,601 million/s | 1,588 million/s | 99% |
| Floating point, one core | 27.1 GFLOPS | 26.3 GFLOPS | 97% |
| Memory copy | 52 GB/s | 48 GB/s | 92% |
| Memory latency, random | 112 ns | 152 ns | 74% |
| GPU compute (Vulkan) | 6,742 GFLOPS | 6,523 GFLOPS | 97% |
| GPU memory copy | 124 GB/s | 118 GB/s | 95% |
| GPU round trips, empty work | 12,300 /s | 5,600 /s | 46% |

**Network**, between the Mac and the machine, on the current source (newer than release 0.3.0): about 1.8 GB/s down and 1.7 GB/s up.

To run these yourself: `scripts/bench/run.py`, `scripts/bench/host.py` and `scripts/bench/net.py`.
</details>

## Questions

<details>
<summary><b>Will software know it's a virtual machine?</b></summary>
<br>

A plain text-mode Linux passes ordinary checks, such as `systemd-detect-virt`. A determined program can still tell: timing is never exactly like real hardware, and the screen adapter a desktop uses, shared folders and 3D graphics are virtual devices that say what they are. [What's been checked](docs/stealth.md).
</details>

<details>
<summary><b>Does Windows work?</b></summary>
<br>

Windows 11 ARM installs with TPM 2.0 and Secure Boot and reaches first-run setup. The desktop after that hasn't been tested yet. You bring the installer and licence from Microsoft.
</details>

<details>
<summary><b>Can it run Intel (x86) systems or Intel Macs?</b></summary>
<br>

No. ARM systems only, on Apple silicon.
</details>

<details>
<summary><b>Can the machine use my Wi-Fi or Bluetooth directly?</b></summary>
<br>

No, macOS doesn't allow it. The machine gets the internet through your Mac's connection.
</details>

<details>
<summary><b>Something went wrong. What now?</b></summary>
<br>

[Open an issue](https://github.com/ethandadev/notvm/issues/new/choose). The app's messages are in the Mac's log:

```sh
log show --predicate 'subsystem == "dev.ethanda.notvm"' --info --last 1d
```
</details>

## For developers

notvm is a hypervisor written in Rust directly on Apple's `Hypervisor.framework`: no QEMU, no Virtualization.framework, no libkrun. Every device and firmware table is its own.

| | |
|---|---|
| [Developing](docs/developing.md) | Build from source, project layout, checks |
| [Command line](docs/command-line.md) | Every option, scripting, disk tools |
| [Architecture](docs/architecture.md) | How it fits together |
| [Firmware](docs/firmware.md) | UEFI, Secure Boot |
| [Roadmap](ROADMAP.md) | What's next |
| [Contributing](CONTRIBUTING.md) | How to help |

<div align="center">
<br>

**[⬇ Download notvm](https://github.com/ethandadev/notvm/releases/latest)**

[MIT licence](LICENSE) · [Notices](NOTICE.md)

</div>
