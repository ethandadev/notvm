<img src="docs/images/icon.png" width="96" align="right" alt="">

# notvm

Run Linux and Windows on an Apple silicon Mac, in a virtual machine that tries not to look like one.

**[Download for macOS](https://github.com/ethandadev/notvm/releases/latest)** (free, signed and notarized)

![The notvm app running a Linux machine](docs/images/app.png)

The aim is a virtual machine that the system inside it takes for a real laptop. notvm is written from scratch in Rust on Apple's `Hypervisor.framework`, without QEMU or Virtualization.framework.

Inside, the machine reports itself as a ThinkPad X1 Carbon (or a Dell, HP, ASUS, Framework, or whatever you type) with an NVMe drive, an Intel network card and ordinary USB. Nothing needs to be installed in it.

## Getting started

1. Open the `.dmg` and drag notvm into Applications.
2. Choose **Get an Installer** and pick Debian, Ubuntu Server or Fedora Server.
3. Press Start.

You need an M1 or newer Mac on macOS 26. For Windows, bring your own Windows 11 ARM installer and licence.

<table>
<tr>
<td width="50%"><img src="docs/images/linux-desktop.jpg" alt="A KDE Plasma desktop running in notvm"></td>
<td width="50%"><img src="docs/images/windows-setup.jpg" alt="Windows 11 setup running in notvm"></td>
</tr>
<tr>
<td align="center">Arch Linux with KDE Plasma</td>
<td align="center">Windows 11 ARM setup</td>
</tr>
</table>

## What you can do with it

- Suspend a running machine and pick it up later with everything still open.
- Snapshot a disk before an update, or duplicate a machine.
- Share a folder from your Mac.
- Go full screen with ⌃⌥↩ and give the machine the whole keyboard, ⌘Tab included ([Immersive mode](docs/immersive.md)).
- Let it use your microphone and camera. Both are off until you turn them on.
- Run a throwaway copy that's gone when you shut it down.
- Limit its network speed, or keep it on the efficiency cores while you work.

Keys inside a machine's window:

| Keys | |
| --- | --- |
| ⌘V | type the Mac's clipboard into the machine (US layout, plain text) |
| ⌃⌘F | full screen |
| ⌃⌘C | copy a picture of the screen |
| ⌃⌘⌫ | Control-Alt-Delete |

## Speed

Compared with Apple's Virtualization.framework running the same Linux on the same Mac (M3 Max, 4 cores, 4 GiB, median of three runs):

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

The last row is slower on purpose. notvm puts a write barrier after each flushed write so the machine's files survive if the Mac crashes.

<details>
<summary>Compared with the Mac itself</summary>

On battery, same programs built with clang on both sides:

| | Mac | notvm | |
|---|---|---|---|
| Integer, one core | 407 million/s | 405 million/s | 99% |
| Integer, four cores | 1,601 million/s | 1,588 million/s | 99% |
| Floating point, one core | 27.1 GFLOPS | 26.3 GFLOPS | 97% |
| Memory copy | 52 GB/s | 48 GB/s | 92% |
| Memory latency, random | 112 ns | 152 ns | 74% |
| GPU compute (Vulkan) | 6,742 GFLOPS | 6,523 GFLOPS | 97% |
| GPU memory copy | 124 GB/s | 118 GB/s | 95% |
| GPU round trips, empty work | 12,300 /s | 5,600 /s | 46% |

The network between the Mac and a machine runs at about 1.8 GB/s down and 1.7 GB/s up on the current source, which is newer than release 0.3.0.

The benchmarks are `run.py`, `host.py` and `net.py` in [scripts/bench](scripts/bench).
</details>

## What it can't do

- **Hide completely.** A text-mode Linux passes the usual checks (`systemd-detect-virt` says `none`), but timing is never quite like real hardware, and the display adapter a desktop needs, shared folders and 3D are virtual devices that say so. More in [docs/stealth.md](docs/stealth.md).
- **Run x86.** ARM guests on Apple silicon only.
- **Promise a Windows desktop yet.** Windows 11 installs with TPM and Secure Boot and reaches first-run setup. Nothing past that has been tested.
- **Accelerate Windows graphics.** 3D (OpenGL and Vulkan, experimental, off by default) is for Linux only. Use it only with a machine you trust.
- **Take over your Wi-Fi or Bluetooth.** macOS doesn't allow it. The machine shares your Mac's connection.

Found a bug? [Open an issue](https://github.com/ethandadev/notvm/issues/new/choose).

## For developers

- [Building from source](docs/developing.md)
- [Command line](docs/command-line.md)
- [How it works](docs/architecture.md)
- [Roadmap](ROADMAP.md) and [contributing](CONTRIBUTING.md)

MIT licence. Third-party notices are in [NOTICE.md](NOTICE.md).
