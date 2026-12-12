<div align="center">

# notvm

**A fast, from-scratch virtual machine monitor for Apple Silicon that tries hard not to look like one.**

[![CI](https://github.com/ethandadev/notvm/actions/workflows/ci.yml/badge.svg)](https://github.com/ethandadev/notvm/actions)
![Rust](https://img.shields.io/badge/rust-2021-orange)
![Platform](https://img.shields.io/badge/macOS-Apple%20Silicon-black)
![License](https://img.shields.io/badge/license-MIT-blue)
![Status](https://img.shields.io/badge/status-early%20development-yellow)

</div>

notvm is a hypervisor written in Rust directly on top of Apple's `Hypervisor.framework`.
No QEMU, no Virtualization.framework, no libkrun. Every device model, loader and firmware table is ours.

## What it is

- **Fast** - native-speed arm64 guests, in-kernel GICv3, one thread per vCPU.
- **Realistic** - presents plain hardware (PCIe, NVMe, xHCI, Intel NIC, ACPI, SMBIOS) instead of obvious virtual devices.
- **Small** - one binary, one config file, no guest tools required.
- **Laptop-like** - the guest's battery and charger are your Mac's (macOS does not let a VM take over Wi-Fi or built-in
  Bluetooth; the guest gets networking through NAT).

## Status

| Stage | Goal | State |
|-------|------|-------|
| A | Boot a Linux kernel | **done** - Alpine boots to a shell, 4 vCPUs, PSCI, GICv3 |
| B | Arch Linux ARM with real devices + UEFI | **in progress** - Arch boots through our UEFI firmware, ACPI and systemd-boot from a PCIe NVMe disk; Intel e1000 NIC with built-in NAT (DHCP, ping, HTTPS work); xHCI USB keyboard and mouse; SMBIOS, RTC, hardware RNG; guest reboot and CPU hotplug |
| C | Arch + KDE Plasma with GPU acceleration | **in progress** - Plasma 6.8 runs on virtio-gpu; experimental OpenGL and Vulkan acceleration |
| D | Windows 11 ARM | **in progress** - Windows 11 Home installs with TPM 2.0 and Secure Boot and reaches its first-run setup screens; the desktop is not tested yet |

## Quick start

```sh
./build.sh                 # builds and codesigns with the hypervisor entitlement
./scripts/fetch-alpine.sh  # downloads a kernel + initramfs into artifacts/
./target/release/notvm --kernel artifacts/Image --initrd artifacts/initramfs-virt --cpus 4
```

### The app

```sh
./scripts/build-app.sh && open build/notvm.app
```

`./scripts/build-app.sh --dmg` also makes `build/notvm.dmg`, to drag the app into Applications from. The app carries
notvm, the firmware and the libraries for the TPM, USB passthrough and 3D inside it, so it needs nothing else (building
it takes `brew install libtpms libusb virglrenderer`; their licences are in the app and in `NOTICE.md`).

Running machines show a live picture of their screen in the app, with the processor and memory they use. They can be
paused, sent Control-Alt-Delete, typed the clipboard and photographed from the app or the menu bar; **All Machines**
shows them side by side, and a machine can start when the app opens or fill the screen.

The first time the app opens it walks you through what it does, what the system you want to run needs, and a few
choices (menu bar, keeping the Mac awake, notices when a machine stops); **Help ▸ Welcome to notvm** shows it again.
**Get an Installer** fetches Debian, Ubuntu Server or Fedora Server for arm64 from their own servers, checks the
checksum where one is published, and makes a machine ready to install (Windows: it links to Microsoft's page).
A stopped machine's raw disk can be made bigger from its page, and the dock icon shows how many machines run.

A native macOS app that makes and lists your machines, starts and shuts them down, and sets their cores, memory and
screen. It takes snapshots, duplicates machines, and attaches installer images and shared folders. A machine is
Windows, Linux or **Custom**, where you pick the network card, Secure Boot, TPM, USB and any other options yourself,
for systems such as FreeBSD (not tested). **Advanced** has port forwarding, network capture, boot timings, the MAC
address, a hardware profile, USB passthrough, any other option, and the command that Start runs. The console takes
typing.
Machines can be started, shut down and snapshotted from the menu bar; disk images and installers can be dropped on
the window; and a machine left running when the app quit shows as running when it opens again.
Addresses start things from anywhere (Shortcuts, scripts, a launcher): `open notvm://start/Debian`, `stop` (a polite
shutdown), `pause`, `resume`, `screenshot` (saved as the app's Save Screenshot does) and `show`, with the machine's name in any letter case.
It also shows the Mac's Wi-Fi networks and paired Bluetooth devices: machines use the Mac's connections, so nothing
has to be installed inside them. Needs macOS 26 and Xcode. The app is signed only for the Mac that built it: on
another, macOS will refuse it until it is allowed in Privacy & Security. With a Developer ID (a paid Apple developer
account), this makes an image that opens anywhere:

```sh
SIGN_IDENTITY="Developer ID Application: Your Name (TEAM)" NOTARY_PROFILE=notvm ./scripts/build-app.sh --dmg
```

What goes wrong in the app is also in the Mac's log:
`log show --predicate 'subsystem == "dev.ethanda.notvm"' --info --last 1d`. Its words are all in
`app/Localizable.xcstrings`, ready to be translated; run `./scripts/make-strings.sh` after changing any.

### Disk images

A disk is a raw file, or a `.ndisk`: notvm's own copy-on-write format, which holds only what was written and can sit
on top of another disk without changing it.

```sh
./target/release/notvm img create work.ndisk --backing base.img
```

`work.ndisk` starts as `base.img` and keeps its own changes, so several machines can share one installation.
`img convert` turns a disk from one format into the other, and `img info` describes it. The disk underneath must not
be written to afterwards (running it counts); notvm refuses to open an image whose base has changed.

### Memory

With `--balloon`, memory that Linux frees goes back to the Mac a couple of seconds later (in a test, a machine that
had freed 1.9 GB went from 2.5 GB of the Mac's memory to 0.6 GB). Windows has no driver for this. It is a virtio
device, so software in the machine can tell; leave it off if that matters.

### The command line

Press `Ctrl-A x` to quit. Add `--timings` to print boot phase times and VM exit counts.

Arch Linux ARM from an NVMe disk:

```sh
./scripts/fetch-arch.sh && ./scripts/make-arch-disk.sh   # one time, ~45 s
./scripts/run-arch.sh                                    # login: root / root
```

Or boot it like a physical machine, through UEFI and ACPI (build steps in [docs/firmware.md](docs/firmware.md)):

```sh
./scripts/build-firmware.sh && ./scripts/make-uefi-disk.py && ./scripts/run-uefi.sh
```

Windows on arm64 has no driver for the Intel network card. Add `--nic usb` to give it a USB network adapter of the
standard CDC-NCM class instead, which Windows 11 and Linux drive with their own drivers.

A machine's options can be kept in a file, one `name = value` a line, with the long options' names. Options given
after the file override it, and relative paths are looked for where notvm is run:

```toml
# windows.toml
firmware = "artifacts/notvm-efi.fd"
disk = "artifacts/win11.img"
cpus = 6
mem = 8192
secure-boot = true
window = true
forward = ["2222:22"]
```

```sh
./target/release/notvm run windows.toml
./target/release/notvm ps                                  # the machines that are running
./target/release/notvm ctl artifacts/win11.img shutdown    # press its power button (also: status, stop)
./target/release/notvm ctl artifacts/arch-uefi.img resize 1600x1000
```

### With a screen

Add a window to either boot path:

```sh
NOTVM_ARGS="--window" ./scripts/run-uefi.sh
```

Typing goes to the guest, and the guest's pointer follows the Mac's: there is nothing to capture or release.

| Keys | What they do |
| --- | --- |
| Command+V | Types the Mac's clipboard into the guest (US layout, plain ASCII) |
| Control+Command+F | Full screen, and back |
| Control+Command+C | Copies a picture of the screen to the Mac's clipboard |
| Control+Command+Delete | Sends Control+Alt+Delete |

To copy text out, use the serial console in your terminal, for example `dmesg > /dev/ttyAMA0`. With
`--pointer mouse` the guest gets an ordinary mouse instead: click in the window to capture it and press
Control+Command to release it.

A running machine can also be driven from a script, by its disk:

```sh
notvm ctl disk.img type 'uname -a
'
notvm ctl disk.img key ctrl+alt+f2
notvm ctl disk.img click 640 400          # also doubleclick, rightclick, move
notvm ctl disk.img screenshot screen.png  # add a width for a smaller one
notvm ctl disk.img pause                  # and resume
notvm ctl disk.img suspend                # save it to disk; the next start carries on
```

While paused the guest's clock stands still too, so it sees no gap; its time of day is that much behind until it next
synchronises.

`run-uefi.sh` adds `--gpu`, a virtio-gpu display adapter that desktops such as KDE Plasma (Wayland) need. It is
recognisably virtual hardware: `GPU=0 ./scripts/run-uefi.sh` leaves it out.

By default the adapter is 2D, so the guest renders with its CPU. Experimental 3D acceleration runs the guest's OpenGL
on the Mac's GPU through [virglrenderer](https://gitlab.freedesktop.org/virgl/virglrenderer):

```sh
brew install virglrenderer
NOTVM_3D=1 NOTVM_ARGS="--window" ./scripts/run-uefi.sh
```

The guest gets OpenGL ES 3.0 (compatibility 2.1), not the latest OpenGL, which is 4.6. Measured with glmark2 (OpenGL ES 2, 800×600, Arch with
KDE Plasma, M3 Max, 4 cores): score 1974 with 3D (`virgl (Apple M3 Max)`) against 683 for the CPU renderer
(llvmpipe), 2.9 times as much. Most tests run at about 2,000 to 2,500 frames a second whatever they draw. Traced,
that is about 0.44 ms a frame, of which some 0.38 ms is waiting for the GPU to report it is done; a Mac program with no
virtual machine waits about 0.32 ms for the same, with OpenGL or with Metal. That floor is macOS's, and a screen at
120 Hz gives each frame 8 ms, so it matters to benchmarks more than to a desktop. It also hands guest-controlled drawing commands to the Mac's
graphics stack, so only use it with a guest you trust. (Vulkan runs in a process of its own, in a sandbox; OpenGL
does not.)

**Vulkan** (experimental, Linux guests) is a second switch on top of 3D: the guest's Vulkan 1.4 runs on the Mac's GPU
through Mesa's Venus and KosmicKrisp. The app carries everything it needs on the Mac's side; turn on "3D acceleration"
and "Vulkan" for the machine. The guest needs Mesa's driver (on Arch, `pacman -S vulkan-virtio`). Programs then see
`Virtio-GPU Venus (Apple …)`, which says plainly that this is a virtual machine. From a checkout:

```sh
brew install mesa libepoxy vulkan-loader
./scripts/build-virgl.sh   # also needs meson, ninja, pkg-config and a python3 with PyYAML
NOTVM_3D=1 NOTVM_VULKAN=1 NOTVM_VIRGL_LIBRARY=$PWD/build/virgl/lib/libvirglrenderer.1.dylib \
    VK_DRIVER_FILES=/opt/homebrew/share/vulkan/icd.d/kosmickrisp_mesa_icd.aarch64.json \
    NOTVM_ARGS="--window" ./scripts/run-uefi.sh
```

It does not make OpenGL newer, and there is no Vulkan for Windows guests, which have no driver for this adapter.
Details and what has not been checked are in [docs/vulkan-plan.md](docs/vulkan-plan.md).

The graphics device's name comes from the guest's own driver, so the Mac cannot change it. The guest can, with Mesa's
overrides, for example in its `/etc/environment`:

```sh
force_vk_devicename="Apple M3 Max"
force_gl_renderer="Apple M3 Max"
force_gl_vendor="Apple"
```

That changes only the names programs show. The driver is still Venus or virgl, and the adapter is still virtio-gpu.

The run scripts forward port 2222 on your Mac to SSH in the guest, so `ssh -p 2222 alarm@127.0.0.1`, `scp -P 2222` and
editors' remote-SSH modes work (`--forward <host port>:<guest port>` does the same for any TCP port). The port only
listens on your Mac's loopback address. The guest still has the distribution's default passwords: change them.

`--pcap traffic.pcap` records everything the guest sends and receives, for Wireshark or `tcpdump -r`. A capture that
already exists is added to. Packets the guest left for its network card to finish show wrong checksums there. The
file holds whatever the guest sent, passwords of unencrypted services included.

Check what the guest can tell about its machine with `./tests/audit_uefi.sh` or `./tests/audit_arch.sh`
(see [docs/stealth.md](docs/stealth.md)). Run one command inside the guest with `./scripts/guest-run.py "lscpu"`.
Override the identity (DMI, disk model, MAC) with `--profile docs/profile.example`.

Requires an Apple Silicon Mac (M1 or newer) on macOS 15+, Rust 1.80+ and Xcode command line tools.

Linux with `--gpu` changes resolution as its window is resized (or on `ctl resize`), between 640×480 and 3840×2400.
Elsewhere the picture is scaled to the window.

## Speed

The same Linux, kernel, 4 cores and 4 GiB, on an M3 Max with macOS 26, against Apple's Virtualization.framework
(`scripts/bench/run.py <disk>`, median of three runs). Both cache the disk in the Mac's memory.

| Test | notvm | Virtualization.framework |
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

Flushed writes are slower because notvm ends each in a write barrier (`F_BARRIERFSYNC`), which keeps the guest's
filesystem whole if the Mac crashes; the other side was set to `fsync`, which does not promise that.

### Against the Mac itself

The same programs, built by clang on each side, run on the Mac and in an Arch Linux guest with 4 cores and 4 GiB
(`scripts/bench/host.py <disk>`, M3 Max, macOS 26, on battery, median of three runs).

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

Computing runs at nearly the Mac's speed. What costs is going back and forth: waiting on the GPU many times a second
takes more than twice as long, and reaching memory at random is about a third slower.

Disk numbers are left out of the table, because they do not compare like with like: the guest's disk is a file the
Mac caches in memory, so the guest "reads" 8.2 GB/s where the Mac, reading past its cache, got 2.2 GB/s.

## Sound, microphone and camera

The guest has an Intel HD Audio card that plays through the Mac's current output, and `--no-audio` leaves it out.

`--microphone` gives the card a built-in microphone that records from the Mac's current input. `--camera` adds a USB
webcam that shows what the Mac's camera sees, at 1280×720 or 640×480 and 30 frames a second. Both are off unless you
ask (in the app, each machine has a switch for them), and both use drivers the guest already has: nothing is installed
in it. macOS asks you for permission the first time, and the Mac only listens or looks while the guest is recording,
so its orange and green indicators mean what they say.

Both have been tried in Linux with a test tone and test colour bars in place of the real devices
(`NOTVM_TEST_CAPTURE=1`), not yet with a real microphone and camera, and not yet in Windows.

## Names

A machine calls itself a ThinkPad X1 Carbon. In the app, under Names, it can be a Dell XPS 15, HP EliteBook 840,
ASUS Zenbook 14 or Framework Laptop 13 instead, and the maker, model, serial numbers, processor, memory maker, disk
and MAC address can each be typed. On the command line, the same is `--profile <file>`, a file of `key = "value"`
lines.

The GPU is named by the drivers inside a Linux machine, which put their own words around whatever the Mac says:
`virgl (…)` for OpenGL and `Virtio-GPU Venus (…)` for Vulkan. Nothing the Mac sends removes them, so the app copies a
command to run once in the machine that sets the name those drivers report, to the Mac's chip or any other name you
pick. It changes the name only, not what the GPU can do, and a tool that lists PCI devices (`lspci`) still shows a
virtio GPU.

## Limits

`--net-down` and `--net-up` hold the machine's network to a speed in megabits a second, and `--no-net` unplugs it.
`--background` runs the machine at low priority, mostly on the Mac's efficiency cores, so the Mac stays responsive.
In the app these are under Performance and Network.

## Shared folders

```bash
NOTVM_ARGS="--window --share $HOME/shared" ./scripts/run-uefi.sh
```

In the guest, as root:

```bash
mount -t virtiofs host /mnt
```

To mount it at every boot, add `host /mnt virtiofs defaults,nofail 0 0` to `/etc/fstab`. `--share-ro` shares the
folder read-only.

The guest cannot reach anything outside the folder. Symbolic links it makes are real links on the Mac, so be
careful following them there. Files appear to belong to user 1000. A Mac's disk usually ignores capitals, so two
names that differ only in case (Linux source trees have some) cannot both exist in the folder.

## Immersive mode

⌃⌥↩ in the machine's window gives it the whole display, at the display's own resolution, and the whole keyboard,
⌘Tab and all. The same keys give the Mac back. See [docs/immersive.md](docs/immersive.md) for the other shortcuts,
the permission it asks for, and what it cannot do.

## Suspend and resume

`notvm ctl <disk> suspend`, or **Suspend** in the app, saves the running machine to `<disk>.suspend` and ends it.
The next start carries on where it was, with programs and windows open. The file holds the guest's memory, so it is as
private as that memory and only your user can read it. It is used once, and removed before the guest runs again.

It needs the same processors, memory and devices, and a disk nobody has written to since; `--discard-state` starts
afresh instead. 3D acceleration, shared folders, the camera and USB drives all carry over, with these limits:

- A real USB device handed through cannot be saved: on resume the guest sees it unplugged and plugged in again.
  Eject a real drive in the guest before suspending.
- Quit programs that use Vulkan first. Suspend says so if one is running.
- Disposable machines cannot be suspended. Open network connections may not survive.

## Snapshots

With the VM shut down, save its disk and go back to it later. A snapshot is instant and takes space only as the two
drift apart.

```sh
./target/release/notvm snapshot artifacts/arch-uefi.img save before-update
./target/release/notvm snapshot artifacts/arch-uefi.img list
./target/release/notvm snapshot artifacts/arch-uefi.img restore before-update
```

`restore` keeps what the disk was as the snapshot `before-restore`. The UEFI variables (`<disk>.nvram`) and the TPM
state (`<disk>.tpm`) are saved and restored with the disk, so an encrypted Windows disk still unlocks. A snapshot is of
a machine that is shut down; to put a running one away, suspend it.

`notvm snapshot <disk> duplicate <new disk>` makes a second machine like the first, just as quickly.

To try something and throw it away, add `--disposable`: the VM runs on a copy of the disk that is gone when it
exits. Reboots inside the guest keep the changes.

```sh
NOTVM_ARGS="--window --disposable" ./scripts/run-uefi.sh
```

## Disk space

The disk file only takes the space the guest has written. To give back what the guest has since deleted, run this in
the guest (Debian and Ubuntu already do it weekly):

```sh
systemctl enable --now fstrim.timer   # as root; or once: fstrim -av
```

## Debian and Ubuntu

```sh
./scripts/fetch-distro.py debian && ./scripts/run-distro.sh debian
./scripts/fetch-distro.py ubuntu && ./scripts/run-distro.sh ubuntu
```

These download the official arm64 cloud images (Debian 13, Ubuntu 26.04), check them and boot them. They are server
systems without a desktop. The firmware is built as for Arch (`scripts/build-firmware.sh`).

## TPM and Secure Boot

`brew install libtpms` gives the VM a TPM 2.0. `--secure-boot` turns on Secure Boot with Microsoft's keys, as on a PC
sold with Windows; see [docs/firmware.md](docs/firmware.md).

## USB devices

`--usb` hands a device of your Mac to the guest (`brew install libusb` first):

```sh
./target/release/notvm --usb list
NOTVM_ARGS="--window --usb 1234:abcd" ./scripts/run-uefi.sh
```

Devices that macOS has a driver for (drives, serial adapters, keyboards) need to be ejected first and notvm run with
`sudo`. Webcams and audio devices do not work yet, and devices must be plugged in before the guest starts.

## Drives from image files

```sh
NOTVM_ARGS="--window --usb-image installer.iso --usb-image stick.img" ./scripts/run-uefi.sh
```

Each file appears as a USB drive: an `.iso` as a read-only CD, anything else as a disk the guest can write. The
firmware can boot from them, and no guest needs a driver beyond what it ships with.

## Project layout

```
crates/notvm-hv       Hypervisor.framework bindings
crates/notvm-core     memory, bus, boot, vCPU runner
crates/notvm-devices  device models
crates/notvm-cli      the notvm binary
firmware/             EDK2 platform and drivers
scripts/  tests/  docs/
```

See [docs/architecture.md](docs/architecture.md) and [CONTRIBUTING.md](CONTRIBUTING.md).

## Honest limits

- arm64 guests only (Linux arm64, Windows 11 ARM). x86 would need emulation.
- No perfect invisibility: any trap-and-emulate VMM has timing differences. notvm minimizes them and says so.
- macOS has no GPU passthrough, so fast guest graphics will be paravirtual (virtio-gpu to Metal).

## License

MIT
