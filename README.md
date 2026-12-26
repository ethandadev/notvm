<div align="center">

<img src="docs/images/icon.png" width="112" alt="">

# notvm

**A virtual machine for your Mac that thinks it's a laptop.**

Run Linux and Windows on Apple silicon, in a machine that tries not to look like one.

[![Latest release](https://img.shields.io/github/v/release/ethandadev/notvm?label=release&color=6d4aff)](https://github.com/ethandadev/notvm/releases/latest)
![macOS 26](https://img.shields.io/badge/macOS-26-1c1650)
![Apple silicon](https://img.shields.io/badge/Apple-silicon-1c1650)
![MIT licence](https://img.shields.io/badge/licence-MIT-ff7a59)
[![GitHub stars](https://img.shields.io/github/stars/ethandadev/notvm?style=flat&color=6d4aff)](https://github.com/ethandadev/notvm/stargazers)

### [Download for macOS](https://github.com/ethandadev/notvm/releases/latest)

If notvm is useful to you, a [star on GitHub](https://github.com/ethandadev/notvm) helps other people find it.

[Getting started](#getting-started) &nbsp; [Features](#what-you-can-do-with-it) &nbsp; [Speed](#speed) &nbsp; [Limits](#what-it-cant-do) &nbsp; [Help](#getting-help) &nbsp; [Developers](#for-developers)

<br>

<img src="docs/images/app.png" width="860" alt="The notvm app running a Linux machine">

<br><br>

<a href="https://github.com/ethandadev/notvm/raw/main/app/Resources/Film.mp4"><img src="docs/images/film.jpg" width="860" alt="Watch the notvm film: a laptop on black under the words It just thinks it is"></a>

<a href="https://github.com/ethandadev/notvm/raw/main/app/Resources/Film.mp4">Watch the film (53 seconds)</a>

</div>

The aim is a virtual machine that the system inside it takes for a real laptop. notvm is written from scratch in Rust on Apple's `Hypervisor.framework`, without QEMU or Virtualization.framework.

Inside, the machine reports itself as a ThinkPad X1 Carbon (or a Dell, HP, ASUS, Framework, or whatever you type) with an NVMe drive, an Intel network card and ordinary USB. Nothing needs to be installed in it. A new machine also starts its clock at zero and gets serial numbers and a network address of its own, so it does not show how long your Mac has been up or look like every other notvm.

## Getting started

1. Open the `.dmg` and drag notvm into Applications, or install it with Homebrew, which also puts the `notvm`
   command on your path:

   ```bash
   brew install --cask ethandadev/tap/notvm
   ```

2. Choose **Get an Installer** and pick Debian, Ubuntu Server, Fedora Server, Alpine, Arch Linux ARM (the installer of [Archboot](https://archboot.com/), a community project), FreeBSD or OpenBSD. notvm shows how large the download is before fetching it.
3. The installer starts in the machine's window; answer its questions there.

To try an installer image you already have, drop it on the window: notvm offers a throwaway machine that is deleted, disk and all, when it powers off.

A disk from another program (qcow2, including zstd-compressed ones and backing files, VMDK, or a raw image) can be dropped on the window too: notvm copies it into a disk of its own (on any page but a running machine's, where dropped files go into the machine). See [what is read and what is not](docs/command-line.md#disks-from-other-programs); it has been tried on hand-built images and one real Debian image, not yet on files from QEMU, VMware or VirtualBox.

You need an M1 or newer Mac on macOS 26. For Windows, bring your own Windows 11 ARM installer and licence: **How to Get Windows 11…**, on the welcome's last step and in **Get an Installer**, walks you through Microsoft's download page.

**macOS machines** (new, and not yet proven): **Get an Installer** also fetches the newest macOS from Apple, about 17 GB. These run on Apple's Virtualization framework rather than notvm's own engine, so they have the shared folder, sound, microphone and network, but not notvm's snapshots, suspend, hardware names or USB passthrough. This path has not yet installed a macOS in testing.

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
| **Arch Linux ARM** | Works, with a KDE Plasma desktop and 3D |
| **OpenBSD 8.0** | Works: installed, text only |
| **Windows 11 ARM** | Installs and runs to the desktop on machines made by 0.9.0. No 3D. On new 1.0.0 machines, only the start of its installer was tried |
| **Ubuntu 26.04, Fedora 45, FreeBSD 15.2** | Their ready-made images boot, with network and disk. Installers and desktops not tried |
| **NixOS 26.11, Alpine** | Boot to a shell. Not installed |
| **macOS** | Not proven: no installation finished in a test yet |
| **Systems for Intel PCs** | Don't run |

Only ARM (arm64) systems run. [The details, and which apps and games were tried](docs/compatibility.md)

## Updating

**Check for Updates…**, in the notvm menu, asks for the newest release and offers to install it. notvm can also look once a day by itself: it asks you about that once, after the welcome, and **Settings ▸ General** changes your answer. A check is one anonymous request to GitHub for the newest release, with nothing else sent.

An update is installed only if it is signed by the same developer as your copy, notarized by Apple and newer, and not while a machine is running. A copy that cannot be replaced, such as one you built yourself or one in a folder that needs an administrator's password, is offered the download page instead. If you installed notvm with Homebrew, updating from the app is fine.

## What you can do with it

<table>
<tr>
<td width="50%" valign="top"><b>Suspend it</b><br>Close a running machine and pick it up later with everything still open.</td>
<td width="50%" valign="top"><b>Go back</b><br>Snapshot a disk before an update, restore it safely, fork a machine (even a running one), keep one as a template, or export it as one <code>.notvm</code> file for another Mac.</td>
</tr>
<tr>
<td valign="top"><b>Fill the screen</b><br><kbd>⌃</kbd> <kbd>⌥</kbd> <kbd>↩</kbd> hands over the display and the whole keyboard, ⌘Tab included. <a href="docs/immersive.md">Immersive mode</a></td>
<td valign="top"><b>Share a folder</b><br>Give any system a folder from your Mac, read-only if you like.</td>
</tr>
<tr>
<td valign="top"><b>Use your camera and mic</b><br>Both are off until you turn them on.</td>
<td valign="top"><b>Try something risky</b><br>Run a throwaway copy that's gone when you shut it down.</td>
</tr>
<tr>
<td valign="top"><b>Keep it in its place</b><br>Limit its network, keep it on the efficiency cores, or confine its process with macOS's <a href="docs/sandbox.md">sandbox</a>.</td>
<td valign="top"><b>Change its name</b><br>ThinkPad, Dell, HP, ASUS, Framework, or an Arm laptop (Surface Laptop 7, ThinkPad T14s, XPS 13) whose tables agree with its processor. <a href="docs/scorecard.md">Scorecard</a> of what detectors still see.</td>
</tr>
<tr>
<td valign="top"><b>Lock a disk</b><br>An <a href="docs/encryption.md">encrypted disk</a> (AES-256-XTS under a password) for a machine that holds something private.</td>
<td valign="top"><b>Plug things in</b><br>A Mac USB device, a disk image as a USB drive or CD, hot-plugged while it runs; a game controller; a serial port.</td>
</tr>
<tr>
<td valign="top"><b>Network machines together</b><br>A private network between machines, a host-only one, or no network at all.</td>
<td valign="top"><b>Record it</b><br>Write the screen to an MP4, with the guest's sound if you ask for it, from the machine's header or the command line, even with no window open.</td>
</tr>
<tr>
<td valign="top"><b>Smooth on ProMotion</b><br>A Linux machine is told the refresh rate of the screen its window is on, up to 120 Hz.</td>
<td valign="top"><b>More systems</b><br>Linux, Windows 11 ARM, FreeBSD and OpenBSD. <a href="#which-systems-work">How far each was tested</a>, and <a href="docs/compatibility.md">which apps and games run</a>.</td>
</tr>
<tr>
<td valign="top"><b>Feel like a laptop</b><br>Your trackpad as a <a href="docs/touchpad.md">touchpad</a> with scrolling, pinch and swipes, other keyboard layouts, and a <a href="docs/fingerprint.md">fingerprint reader</a> answered by Touch ID.</td>
<td valign="top"><b>A firmware screen</b><br>Press F2 at start for a <a href="docs/setup-screen.md">setup screen</a> with boot order and Secure Boot. Reviewed for <a href="docs/security-review.md">security</a>.</td>
</tr>
<tr>
<td valign="top"><b>Find your machines</b><br>Search, sort, group and pin machines; a command palette on <kbd>⌘</kbd> <kbd>K</kbd>; a Dock menu; a running count in the menu bar; undo for taking a machine off the list. <a href="docs/app-extras.md">App extras</a></td>
<td valign="top"><b>Suspend when idle</b><br>Per machine, off by default: suspend when it has been idle, when its window has been out of sight, when the Mac has had no input, or when the battery is low. Tried in tests, not yet on an unplugged Mac.</td>
</tr>
<tr>
<td valign="top"><b>x86 programs in Linux</b><br><code>notvm guest x86-setup</code> installs box64 in a Linux guest, so x86-64 programs start by name, at about half speed in the one program timed. <a href="docs/x86-programs.md">What worked</a></td>
<td valign="top"><b>See what a detector sees</b><br><code>notvm scorecard</code> runs the usual virtualization checks in a Linux machine and prints what they find, failures included.</td>
</tr>
</table>

Keys inside a machine's window:

| Keys | |
| --- | --- |
| <kbd>⌘</kbd> <kbd>V</kbd> | type the Mac's clipboard into the machine (US layout, plain text) |
| <kbd>⌃</kbd> <kbd>⌘</kbd> <kbd>F</kbd> | full screen |
| <kbd>⌃</kbd> <kbd>⌘</kbd> <kbd>C</kbd> | copy a picture of the screen |
| <kbd>⌃</kbd> <kbd>⌘</kbd> <kbd>⌫</kbd> | Control-Alt-Delete |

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

Since 0.8.0 the disk's commands run on their own threads, so a slow flush no longer stalls the network card and other devices. In a Linux guest, random 4 KiB reads with eight in flight went from 8–28,000 to about 95,000 a second, which is what this Mac's disk does. Those are notvm's own before and after, not a comparison with Apple's; [numbers and caveats](docs/benchmarks.md).

In a Linux guest with 3D, OpenGL got faster in 1.0.0: the Mac's GPU now waits for one context's drawing before the next context's, where the processor used to. glmark2 in the lab machine (2 virtual CPUs, 1280x720, on the Mac's efficiency cores) went from a median of 460 to 1049 over three runs each. It swings 10 to 15 percent between runs, so read it as a doubling, not as a figure to the point. Vulkan got faster as well: the Mac's GPU draws a program's finished pictures from the memory they are in, not from a copy, and vkmark (mailbox mode, 1280x720, 2 virtual CPUs, normal priority) went from a median of 907 to 1465 over three runs each. The two figures were taken under different conditions and are not to be compared with each other. [Details](docs/benchmarks.md).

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

The network between the Mac and a machine runs at about 1.8 GB/s down and 1.7 GB/s up.

The benchmarks are `run.py`, `host.py` and `net.py` in [scripts/bench](scripts/bench).
</details>

## What it can't do

- **Hide completely.** Linux passes the usual checks (`systemd-detect-virt` says `none`). New machines hide the Mac's uptime and draw their own serial numbers and chipset IDs by default, and `--stealth` hides more, with a desktop on an emulated USB display adapter and a network of its own. Timing is never quite like real hardware. With 3D (`--gpu`) a machine made with 1.0.0 gives its graphics a laptop's name instead of the Mac's: on a test machine with the ThinkPad profile OpenGL reports `virgl (Mesa Intel(R) Iris(R) Xe Graphics (RPL-P))` and Vulkan `Virtio-GPU Venus (Mesa Intel(R) Iris(R) Xe Graphics (RPL-P))`. It still shows `virgl` and `Venus`, the virtio PCI ID `1af4:1050`, and a CPU-type device in Vulkan's list, so 3D is a virtual device that a guest can tell. Machines made before 1.0.0 keep the hardware they had, the Mac's GPU name included. More in [docs/stealth.md](docs/stealth.md).
- **Run x86 systems.** Guests are ARM only, on Apple silicon. x86-64 programs can run inside a Linux guest through box64, slowly and not all of them: in the one case timed it was about half the speed of the same program built for ARM, and of the programs tried, jq did not work and xz needed a setting. See [x86 programs](docs/x86-programs.md).
- **Promise much about Windows yet.** Windows 11 installs with TPM and Secure Boot and runs to the desktop. Little beyond that has been tested, and none of the newer features (the touchpad, the fingerprint reader, the laptop profiles) has been tried on it.
- **Accelerate Windows graphics.** 3D (OpenGL and Vulkan, experimental, off by default) is for Linux only. Use it only with a machine you trust.
- **Take over your built-in Wi-Fi or Bluetooth.** macOS doesn't allow it; the machine shares your Mac's connection. A USB device can be handed to a machine, which then controls it itself: a real card reader has been tried, a Bluetooth stick has not. A device macOS already drives needs to be ejected first and notvm run with `sudo`.
- **Use several monitors yet.** It's [planned](docs/monitors-plan.md). `--bridge <interface>` puts a machine on your network through macOS's vmnet, but it needs `sudo` and has not been run against a real network.
- **Confine everything.** The sandbox around a machine's process covers windows and 3D too, so the app's machines are confined, except those with the camera, the microphone or Vulkan. The window path has not yet been tried in a window. [What it covers](docs/sandbox.md).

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
