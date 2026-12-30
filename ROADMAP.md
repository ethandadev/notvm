# Roadmap

What is wanted, beyond what the [README](README.md) says works today. Ticked items are done; "partly" means usable but
not finished. What has been built, stage by stage, is in [docs/status.md](docs/status.md); where the two differ in detail,
the status page is the one to check, as it is kept to what a test or a run showed.

## To do first: graphics that are good, not experimental

3D acceleration should be very fast, work, have little to no bugs, and be something nobody has to think about.

- DirectX 11 and 12 and OpenGL in Windows, drawn by the Mac's GPU through Metal, as Parallels does.
- Full 3D in Linux too.
- One better than that: Vulkan as well, in both.
- Still as little like a virtual machine as possible.

The order to do it in, and what UTM has built already, is in [docs/graphics-plan.md](docs/graphics-plan.md).

Where it stands: 3D is experimental and for Linux only; Windows draws in software. Windows needs a graphics driver of
its own for ARM, which is the largest piece of this. A fast GPU on a Mac has to be a virtual device, so a machine
using one can tell; hiding it and speeding it up pull against each other, and that trade-off has to be worked out.

## Then: usable every day

Fixes first, in this order:

1. Clipboard both ways: done for plain text, with an optional script; tried on KDE Plasma (Wayland), still to be
   tried on other Linux desktops and on Windows.
2. A screen that follows the window, sharp on Retina: done for Linux with `--gpu`. The app tells the machine the
   Mac display's density, and KDE then enlarges what it draws by itself. Windows does not resize yet.
3. Trackpad and keyboard: smooth scrolling, pinch to zoom, non-US layouts: done for the layouts in
   [docs/command-line.md](docs/command-line.md#keyboard-layouts); still to be tried in real guests.
4. Windows proven in daily use; little beyond installing it has been tested.
5. Screen edges and hot corners in immersive mode: partly. KDE Plasma (X11 and Wayland) opens Overview when the
   mouse beside the tablet is pushed, but this was driven with `notvm ctl`; still to be tried with a real trackpad on a real display, the freeze
   at the edges included ([docs/immersive.md](docs/immersive.md#screen-edges-and-hot-corners)).

Features worth showing people:

- One-click machines: pick a system and it installs itself (partly: fetched, checked and started; the installer's
  questions are still answered by hand. For Debian the answers are written, but the button is hidden until an install has
  run from the click to the login untouched).
- Try it safely: drag an installer onto notvm and it opens in a throwaway machine: done, still to be tried in use.
- Its own identity: choosing which laptop a machine believes it is: done, the laptop model under Hardware.

## What Parallels has that notvm should

- DirectX 11 and 12: part of the graphics work above.
- A screen that resizes and scales by itself: fix 2 above.
- Clipboard both ways, without setting anything up: fix 1 above. Reading a machine's clipboard needs a small program
  inside it, which must be optional, since a machine with one is easier to tell from a laptop.
- Drag and drop between the Mac and a machine: done for files and folders, with the same script (drop on the
  machine's page in the app or on its window; "To Mac" folder back). Still to be tried on Windows.
- Windows apps in their own windows on the Mac's desktop (Parallels calls it Coherence): needs the same program, and
  is large.
- Printing to the Mac's printers, offered to the machine as a network printer, with nothing installed in it.
- Camera: done, and off until turned on.

Microsoft's authorisation of Parallels for Windows 11 is an agreement between companies; no code adds it.

## Then: getting people to use it

For privacy, testing and tinkering, not for getting past exam monitoring or game anti-cheat.

- A 30-second video: resume a desktop, fill the screen, show it reporting itself as a ThinkPad.
- The engineering story: a virtual machine written from scratch in Rust, and the bugs behind it.
- Post where Mac and Linux users are, with an honest list of limits.
- A Homebrew tap, for an easy install: done, `brew install --cask ethandadev/tap/notvm`. Each release needs its
  version and checksum changed in ethandadev/homebrew-tap.
- A few real testers first, including a Mac that never had Homebrew.

## Graphics and display

- [ ] 3D acceleration: guest OpenGL and Vulkan drawn by the Mac's GPU (partly: Linux only, OpenGL 4.1 and Vulkan 1.4)
- [x] Metal renderer for the VM window: measured and not needed ([benchmarks](docs/benchmarks.md#the-layer-against-a-metal-layer-in-full-screen))
- [ ] Dynamic resolution: the guest screen resizes with the window (partly: Linux with `--gpu`)
- [ ] Retina support: sharp text with proper scaling (partly: Linux; the guest is told the display's density)
- [x] Fullscreen
- [ ] Multiple monitors (partly: up to four for Linux, `--gpu --monitors <1-4>` or Monitors on the Display page, each in a
  window of its own; three tried in a Debian guest with `notvm ctl`, without windows. Not yet tried on real displays or in a
  Wayland desktop; [how it was planned](docs/monitors-plan.md))
- [ ] Copy Screenshot, Save Screenshot, Copy Text and Record in the app for any monitor, not only the first (partly: the
  Machine menu and the command palette take the monitor whose window was last in front, one recording at a time; tried
  only in tests, not with real windows)
- [ ] High refresh rate: 120 Hz on ProMotion screens (partly: Linux with `--gpu` is told the screen's rate; of 120
  pictures a second the window showed every one in one 5 s report and 113.6 a second in another, 32 of 570 a refresh
  late, on a busy Mac; the guest's flush is not timed to the display, and Windows is not tried)
- [ ] Screen recording (partly: `notvm ctl <disk> record` writes an MP4, with the guest's sound if `--sound`, headless
  too; with a 3D guest over ten minutes, picture and sound stayed within 20 ms of each other nine times in ten; what
  was filmed survives the machine being killed; also from a machine's header in the app, which has not been tried by
  hand)

## Input

- [ ] Trackpad gestures: smooth scrolling and pinch to zoom (partly: pinch is Control and the wheel; untried in guests). The real thing is the opt-in touchpad below
- [x] Keyboard layouts: non-US and Unicode input: `--guest-layout` (adds `jp`), `--keys-by-character` (a Mac key types its character on the guest's layout), `--unicode-input ctrl-shift-u` (what the layout lacks, by code, in Linux guests with GTK or IBus). Tried in the Debian lab guest by `ctl type`; not yet with a real foreign Mac keyboard, or with IBus on AZERTY
- [x] Shortcut remapping: Command as Super, Control, Alt or automatic (`--command-key`, `notvm ctl <disk> command-key`, and in
  Settings; the keys reached a Debian guest without a window; not yet tried by hand, nor in Windows)
- [x] Seamless mouse with an absolute pointer
- [x] The mouse held by itself for a Linux game that hides the pointer, and given back when the game shows it (tried with
  Minecraft 26.4.1 in an Arch guest with Plasma)
- [ ] Game controllers (partly: `--gamepad` adds a USB HID gamepad fed by the Mac's controller and by
  `notvm ctl … gamepad`; read by a Debian guest, in the app under Input. `--gamepad-kind xinput`, or
  Xbox 360 in the app, gives an XInput pad with rumble, which Debian drove. Not yet tried with a real controller, a game or
  Windows)

## Audio, camera, USB

- [x] Speakers and microphone (latency not measured; the microphone tried with a test tone only)
- [x] Webcam: the Mac camera as a USB camera (tried with test pictures only)
- [ ] USB passthrough: drives, security keys and boards (partly: `--usb`. A real USB 3 card reader (Realtek 0bda:0306, in a Belkin hub) was handed to a Debian 13 guest with sudo, after macOS was told to let go: it showed as two empty SD slots (`sda`, `sdb`). Not tried: reading a card, a security key, a board, a hub)
- [ ] Bluetooth through a USB Bluetooth adapter (untried; the Mac's built-in Bluetooth and Wi-Fi cannot be handed over)
- [x] Virtual USB drive from a disk image
- [x] Serial ports connected to a socket or a real adapter (the console only, on a Unix socket with `--serial-socket` or
  a serial device of the Mac's with `--serial-device`; no second port; the device tried with a pseudo-terminal, not
  with a real adapter)

## Storage

- [x] Sparse disks: only what is written takes space, and freed space is given back (TRIM)
- [x] Copy-on-write images: many VMs share one base disk (`notvm img create --backing`)
- [x] Disk resize (`notvm img grow`, or the machine settings; raw and `.ndisk`)
- [x] Multiple disks (`--second-disk`, a second NVMe drive; and USB drives with `--usb-image`)
- [x] Hot-plug disks: Drives on a running machine's page, or `notvm ctl <disk> attach` and `detach`, plug images in as
  USB drives and CDs (tried in a Debian guest)
- [x] ISO and CD drive (as a USB CD drive; the guest must be restarted to change discs)
- [ ] Import `qcow2`, `vmdk`, VDI, VHD, VHDX and raw images (partly: `notvm img import` and the app copy them into notvm's disks,
  with zstd-compressed `qcow2` clusters and with backing files and VMDK snapshot parents, which are read through and
  flattened into the copy, and have to be in the image's folder or below it. The zstd decoder was checked against real
  `zstd` output, and images written by `qemu-img` 10.0 were imported byte for byte: `qcow2` plain, zlib, zstd and a chain
  of three, and two kinds of VMDK. VDI, VHD and VMDK images made by VirtualBox's `vbox-img` are read by the tests; none made by
  VMware has been tried, and no VHDX but handmade ones. The app takes only `qcow2` and `vmdk`. Still not read: encryption,
  a VHDX that was not closed cleanly or has sectors of 4096 bytes)
- [ ] A differencing image with a very large empty map may import very slowly (seen by reading, not tried)
- [x] Export a VM as a single file (Export… in the machine settings makes a `.notvm` file; drop it on the window to open it). It takes the disk, a second disk that notvm keeps, the hardware identity and the setup screen choices, not the saved state
- [ ] Disk encryption (partly: `.nenc` disks, AES-256-XTS under a password, with the UEFI variables, TPM state and
  suspended memory sealed too, from the command line and in the app ([docs/encryption.md](docs/encryption.md)); tried
  with a Debian guest, not with Windows; in the app only for a disk it makes empty, and not for a second disk)
- [x] A flush of a raw disk puts all of it on the drive, whatever was deallocated beside it: macOS 26.6 could say so when a few blocks were not. Versions up to 1.3.0 have the fault. Tried with a stress test, a killed process and copies of the disk of a writing guest, not with a real power cut
- [ ] For a second after a deallocation, a write into part of a hole, zeros over blocks that hold zeros, and Write Zeroes still wait for a raw disk's flush under way, because macOS tells no holes of a file that is mapped; other writes into parts of blocks of that disk can wait with the first of these
- [ ] The same fault of macOS in shared folders: seen in a C program that cuts and lengthens a file while others read and write it, not corrected for a folder used from several sides at once

## Networking

- [ ] Bridged mode (partly: written, not run against vmnet. `--bridge <interface>`, e.g. `sudo notvm … --bridge en0`,
  puts the guest on the Mac's LAN through vmnet's bridged mode; vmnet needs root or the Apple-granted entitlement
  `com.apple.vm.networking`, which notvm is not signed with, so it has to run under `sudo`. Names, refusals and frames
  through a stand-in backend are unit-tested, and vmnet's refusal without root was seen for real; what vmnet and a router do with it, Wi-Fi's one MAC address included, is
  not seen. The app only copies the command, under Network)
- [x] Host-only network (`--host-only`: nothing beyond the Mac over IPv4, IPv6 or DNS; in the app under Network;
  tried with a guest)
- [x] VM-to-VM network (`--vm-network <directory>`: a private network in place of the usual one, static or link-local
  addresses; in the app under Network, one network for all its machines; tried between two guests)
- [x] IPv6 in the NAT (a private `fd00:a::/64` prefix; out through the Mac only if the Mac has IPv6, and programs still
  prefer IPv4 for addresses on the internet; the Mac itself is out of reach over IPv6)
- [x] Port forwarding editor while running (new ports open at once; removed ones at the next start)
- [ ] Keep working when the Mac's VPN toggles (partly: the guest is made to ask for its
  address and name servers again when the Mac's routes change, or by `notvm ctl <disk> replug`; untried with a VPN)
- [x] Network throttling (`--net-down`, `--net-up`)
- [x] Packet capture to `pcap` (`--pcap`)

## State and lifecycle

- [x] Suspend and resume (not for throwaway machines)
- [x] Snapshots and a snapshot tree (of a machine that is off, in the app and from the command line; a
  second disk is not included)
- [x] Instant fork of a running VM (Fork… in the app, `notvm ctl <disk> fork`, and `notvm snapshot <disk> fork` for a
  suspended one; tried with a Debian guest, not with 3D or Windows; not with a second or writable USB disk)
- [x] Disposable mode
- [x] Autostart at login ("Open notvm when you log in", with a machine's "Start when notvm opens")
- [x] Headless mode (the command line without `--window`, driven by `notvm ctl`)
- [x] Clean shutdown with the power button

## Host integration

- [x] Shared folders
- [x] Two-way clipboard for text and images (with the optional script; pictures on Linux only, with wl-clipboard or xclip)
- [x] Drag and drop (files and folders onto a running machine's page in the app, or onto its window; through the helper script, or on a USB stick without it)
- [ ] Optional guest tools installer (partly: `--helper` and a script run in the guest, `install` and `uninstall`, off by default; written for Linux and Windows, tried only on Linux)
- [ ] Time sync after the Mac sleeps or a resume (partly: Linux, by a time server or the helper script's `clock` mode,
  which sets the clock within about a second of waking, on NixOS too but only tried against a stand-in for it; not tried
  with a real sleep; not Windows)
- [x] Guest notifications on macOS (Linux, through the helper script; not Windows)

## Performance

- [x] Fast boot, with the boot time published
- [x] Memory ballooning (Linux)
- [x] Near-zero CPU when idle (a console guest costs 0.1-1.1% of one core, a desktop on `--gpu` 0.1-0.3%; an unchanged screen with no graphics driver is looked at 15 times a second, not 120; the window itself was not measured, [numbers](docs/benchmarks.md))
- [x] I/O threads for the NVMe disk: the commands of I/O queues run on up to eight threads, off the vCPU's doorbell trap
  and the lock all PCI devices share (cached 4 KiB reads while a thread of the guest writes synchronously: 7.7-10.7k a
  second before, 57-65k after; cold random 4 KiB reads at a depth of 8: 8-28k before, 95k after, where the Mac's disk does
  about 100k). A small read or write on a disk that has been quick is still done on the spot. Measured in the lab VM
  with 2 vCPUs ([benchmarks.md](docs/benchmarks.md#disk-and-network-input-and-output-17-december-2026)). Not done, because the
  measurements did not ask for it: threads for the network card, the shared folder or the USB devices
- [x] Multiqueue I/O: the NVMe controller offers 15 I/O queue pairs, each with its own MSI-X vector (Linux made two for
  two vCPUs), and their commands now run side by side; before, they took turns at one lock. The Intel NIC has one queue
  by design and ran at 8-17 Gbit/s to the Mac, the USB network adapter at 2 Gbit/s; the virtio card
  added in 1.2 has one queue pair. Measured with up to four vCPUs. Not tried: more, and Windows
- [x] Performance or efficiency cores per VM (`--cores`; a CPU loop in the guest took 15.5 s on efficiency cores, 4.5 s otherwise)
- [x] Battery saver (`--battery-saver`: efficiency cores on battery power; on AC power it changes nothing, and the switch is unit-tested but not tried on an unplugged Mac)
- [x] Live stats

## App and CLI

- [x] VM library window
- [x] Setup wizard that downloads an OS and starts its installer
- [x] Settings editor
- [x] One-command start (`notvm run arch`: a machine file, or a machine of the app by name)
- [x] Control API socket
- [x] Menu bar item
- [x] Restart from the app, "Changes are waiting" with Restart…, and Shut Down, Snapshot and Start Again on the
  Snapshots tab; none of them cuts the power (checked by tests; not yet tried with a real guest)
- [x] Ports added and removed on a machine's page, with Open in Browser for the usual web ports (not yet tried with a
  real guest)
- [x] Space for a large look at a machine's screen, and a small floating window with a running machine's screen, view
  only (checked by tests and pictures; not yet tried in the running app)
- [x] Templates (a machine marked "Use as a template" is not started; New Machine makes numbered copies)

## Guest support

- [ ] Windows 11 ARM
- [x] TPM 2.0 and Secure Boot
- [ ] Ubuntu, Fedora, Debian, NixOS (partly: each installed from its own installer and used, Fedora with KDE Plasma and
  NixOS with a small desktop; not Ubuntu's desktop. [What was tried](docs/compatibility.md))
- [x] FreeBSD and OpenBSD (both installed; FreeBSD as text only, OpenBSD with its own small desktop. OpenBSD's installer
  takes no keys with the graphics adapter, so it is left out until the system is installed)
- [ ] Nested virtualization (partly: `--nested` gives an installed Linux a working KVM on M3 and newer, and a whole
  Debian ran inside a Debian; not in the app yet, not suspended, and no Windows)
- [ ] The big app test, after 1.0.0 (partly: 98 programs, of which 78 were used and 20 only started or not tried): 50 to 100 programs, each used for a few minutes in a real desktop. The ones people
  use every day, and odd ones somebody will try. Each is marked works, works with issues or doesn't work, with its
  version, what was done and whose fault a problem is
- [ ] The big system test, after 1.0.0 (partly: 13 ARM systems installed or run and one installer started; not Windows): every system the app offers and Windows 11, installed from its own installer to
  its desktop where it has one, and 5 to 10 more ARM systems. The same checks for each: install, network, sound, screen,
  3D, restart, snapshot and suspend
- [ ] The results of both as one list that can be searched, on the website and in the docs, made from one data file
  (partly: [the page in the docs](docs/compatibility.md) is made from `docs/compat/`; not on the website)

## Quality and safety

- [ ] Fuzz testing of the device models (partly: randomized tests in `cargo test` for NVMe, xHCI, virtio and virtio-gpu,
  HDA, USB networking, disk, display and camera, the TPM, PCI configuration, the variable flash, e1000 and the NAT, and
  for the importers, the zstd decoder and the `.ndisk` and `.nenc` readers; for NVMe, xHCI, virtio, virtio-gpu and those
  readers `NOTVM_FUZZ_SECONDS=n cargo test --release -p notvm-devices <test>` goes on with more seeds for n seconds
  and names the seed of a panic or hang. One run of 12 targets, 20 s each, and 60 s more for the importers and 30 s
  each for `.ndisk` and `.nenc`, found nothing. `fuzz/` has cargo-fuzz targets for the NAT, NVMe and xHCI, which have
  not been run: they need a nightly compiler and `cargo-fuzz`. Not covered by coverage-guided fuzzing, and nothing was
  run for hours)
- [ ] A bound on the GPU memory a hostile guest takes: virglrenderer keeps a texture the guest has unreferenced while a
  sampler view or surface of it lives, and notvm stops counting it at once. Have the renderer tell when a texture is
  really destroyed, and take its bytes off then
- [ ] Buffers made for vertices alone that two contexts of a guest read as a texture all the same: Apple's OpenGL never
  gives back their memory (77 MB more for 300 of 1 MB each), so a guest can fill the Mac's memory with them. Those made
  to be read as textures are given back (`patches/virglrenderer/0038`); these would have to move to another buffer when
  they are first read so
- [ ] A machine suspended in the second between the end of one Linux and the first commands of the next (kexec): the
  graphics card has stopped, but the suspended state does not say so, and the resumed one runs the old commands into the
  new system's memory. Refuse to suspend for that moment, or keep it in the state
- [ ] A machine that cannot be suspended after its last Vulkan program has ended, since X keeps that program's last picture
  (suspend says so): save such a picture, or have the guest let go of it
- [x] The virtio network card, shared folders and the balloon stop when the guest clears Bus Master, as the graphics card
  does since 1.2.1, also in a machine suspended just then: what is in hand is finished first, and the rest waits until
  the bit is set again (tried in tests of each device, and in Debian 13: the bit off and on for the network card and a
  shared folder, the folder also across a suspend, and three kexecs; not with a kernel older than 6.12)
- [ ] The e1000 card, the NVMe drive, the USB controller and the sound card stop when the guest clears Bus Master too
  (done, and tried in unit tests of each): boot Linux and Windows with them, suspend and kexec, before a release
- [x] Two requests to a machine's window within one turn of its loop no longer overwrite each other
- [x] The tests of Send to Another Mac no longer hang or fail on a busy Mac: their links clashed over ports still in use
- [ ] Textures of geometry and tessellation shaders after a change of program: virglrenderer sets only those of vertex
  and fragment shaders again, so such a draw can read the wrong ones (seen in a test of the library with 80 textures in
  one draw; no program is known to show it)
- [ ] Rare shaders that Apple's OpenGL still refuses or draws wrongly: some separable programs, some with double precision,
  and tessellation into lines or points (seen in tests of the library; no program is known to show it)
- [ ] Sandboxing the VMM (partly: the process that runs the guest confines itself to the files the machine was given,
  tried in a Debian guest with disks, shares, USB, network, helper, printing, recording, snapshots and suspend, and now
  with 3D and a window's profile, written, window path not run in a window; machines with `--camera`, `--microphone`,
  `--bridge` and Vulkan are left out until tried with it on; see [docs/sandbox.md](docs/sandbox.md))
- [x] Crash reports: a local text file in `~/Library/Logs/notvm` (tried with a forced panic), offered by the app (the alert's button not tried on screen); nothing is sent
- [x] GDB stub (`--gdb <port>`: registers, memory, software and hardware breakpoints, watchpoints, stepping and Ctrl-C,
  tried with LLDB, not with GDB itself)
- [ ] CI boot tests (partly: `tests/gate.sh` boots, suspends, snapshots and updates machines on a Mac; CI does not run it)
- [ ] Benchmarks page against UTM and Fusion
- [x] Signed releases and Homebrew install

## Ideas, not started
Suggested and not built. Each keeps the rule that nothing is installed in the guest unless the user turns it on.
- [x] A Mac notification when a machine goes quiet, set per machine and off by default: busy for a minute, then idle for N minutes by processor time alone (disk and network are not looked at, so a machine that waits on the network can look idle; [docs/app-extras.md](docs/app-extras.md)). Tried only in unit tests: real notification delivery, and what a real install looks like
- [x] Auto-suspend a machine after N minutes idle (processor time) or with its window out of sight, set per machine and off by default ([docs/app-extras.md](docs/app-extras.md)). Tried only in unit tests: a real window's sight (the window may belong to a helper process, which the app then never finds and so never suspends), a real suspend from it
- [x] Auto-suspend on input as well as load (no keyboard or mouse for N minutes), and when the Mac's battery is low, set per machine and off by default ([docs/app-extras.md](docs/app-extras.md)). Tried only in unit tests, not on an unplugged Mac
- [x] A live picture of the machine's screen as the Dock icon (the only running machine, or the selected one; every four seconds; off with a `defaults` key, see [docs/app-extras.md](docs/app-extras.md)). The drawing is tested; the real Dock is not
- [ ] Quick Look for `.notvm` files (partly: the last screenshot, name, system, processors and memory; no disk size or snapshot count, and not yet seen in the Finder)
- [ ] Shortcuts and App Intents: start, snapshot and suspend machines from Spotlight and Siri (partly: the actions, the machine list and the phrases are written, and `scripts/build-app.sh` now makes `Metadata.appintents` with `appintentsmetadataprocessor`; the script was run and the released 1.0.0 has the actions, but Shortcuts has not been seen to list them; [docs/app-extras.md](docs/app-extras.md))
- [x] A small picture kept with each snapshot and shown beside it in the app (the machine's last picture of its screen, copied when the snapshot is made; see [docs/app-extras.md](docs/app-extras.md)). Tried only in unit tests, not in the running app
- [x] The snapshot tree shown as pictures (Tree on a machine's Snapshots tab)
- [x] `notvm ssh <machine>` by name or disk (with `notvm ctl <disk> ports`), and a Ports row in the app's machine page with a copy-able ssh command; see [docs/command-line.md](docs/command-line.md#ssh-into-a-machine)
- [x] Remember each machine's window size and position, per monitor (tried only in unit tests, not on real monitors; two of the same model have a place each)
- [ ] The Mac's trackpad presented to the guest as a Precision Touchpad and a Linux multitouch device (three-finger swipes, pinch): written (`--pointer touchpad`, app: Trackpad as a touchpad), and the guest side tried in the Debian lab guest, where `libinput` sees a 160x100 mm touchpad and `ctl touch` gives two-finger scroll, pinch, 3- and 4-finger swipes, taps and clicks. Not tried: a real Mac trackpad (the AppKit part is tested only against stand-in objects; checklist in [docs/touchpad.md](docs/touchpad.md)) and Windows
- [ ] Touch ID as the guest laptop's fingerprint reader (partly): a Goodix match-on-chip reader (USB 27c6:63ac, the
  protocol libfprint's `goodixmoc` driver speaks), `--fingerprint` and `notvm ctl … finger match|nomatch`. Tried in the
  Debian lab guest: `lsusb`, libfprint opens it, `fprintd-enroll`, `-verify`, `-list` and `-delete` work against
  `ctl finger`. Not tried: the real Touch ID prompt (it needs a finger; written and its glue unit-tested; checklist in
  [docs/fingerprint.md](docs/fingerprint.md)), PAM logins, suspend, `--stealth`. Limits: the reader cannot tell
  whose finger it is (one user, one finger works; several do not); Windows Hello will almost certainly not take it
  (needs the vendor's driver; untried); `--fingerprint` runs the machine unsandboxed like `--camera`. In the app it is under Input
- [x] Your own setup screen on F2 or Delete (boot order, boot once, Secure Boot, TPM, CPU count, memory, network and USB display adapters) and a "No bootable device" screen with a POST beep: drawn by notvm into the framebuffer before the guest starts, settings kept in `<disk>.setup`, applied by restarting the machine (`--setup-screen`, `--no-setup-screen`; app: Setup screen at start). Tried headless in the Debian lab guest (`ctl key F2`): CPU count, Secure Boot on and off, TPM off and the boot order in the firmware's variables were seen by the guest after the restart. Not tried: the real window (checklist in [docs/setup-screen.md](docs/setup-screen.md)), hearing the beep, USB or network entries in the boot order (the firmware here does not keep entries for them), Windows. It is not the firmware's own menu, which Esc in the guest still reaches.
- [ ] Touch ID as a USB fingerprint reader for `fprintd` and Windows Hello; the guest learns only that the user is present
- [ ] Laptop hotkeys: the Mac's brightness, volume and mic-mute keys (partly: as keys of the USB keyboard, not as ACPI
  hotkey events, in immersive mode and with `ctl key`, for machines of hardware revision 6; a Debian guest got them from
  `ctl key`, and nobody has pressed the Mac's own yet)
- [x] Battery wear (cycle count, capacity), on machines made with 1.1, and a "pretend unplugged" switch, `notvm ctl <disk> unplugged on`, and Pretend to Be Unplugged in the app. Tried in a Debian guest, not in Windows, and not from the app
- [x] The guest's power-saver profile follows the Mac's Low Power Mode (Linux, through the helper script; tried in a Debian guest with power-profiles-daemon, with a stand-in for the Mac's setting)
- [ ] The Mac's ambient light sensor for the guest's auto-brightness (partly: `--light-sensor`, and Light sensor on the Display page; a Debian guest read the right value; no change of light was tried)
- [ ] Fan noise that follows the guest's load, optional (partly: `--fan-noise`, and Fan noise on the Display page; nobody has heard it yet)
- [ ] A lid animation on suspend and resume, not with Reduce Motion (partly: written and tested, not yet seen in a window)
- [ ] Send a machine to another Mac (partly: **Send to Another Mac…** in the File menu, paired by a six-digit code, with a saved state only to the same chip and notvm version; tried between two libraries on one Mac, a suspended machine included, not between two Macs; its window was drawn by tests, not used by hand; [docs/app-extras.md](docs/app-extras.md#send-to-another-mac))
- [x] Boot a machine at a chosen date and time: `--clock <RFC 3339 date>` (`--clock-run running|frozen`) sets the hardware clock, which the firmware reads too, moves the SMBIOS firmware date before it and lasts through a suspend; `--block-ntp` drops what the guest sends time servers, and notvm warns without it (web servers' `Date` can still tell it). Not yet tried in a guest
- [ ] ARM laptop profiles (Surface Laptop 7, ThinkPad T14s Gen 6, XPS 13 9345): partly. The SMBIOS and ACPI names, the battery and memory, and the Oryon MIDR are done and were tried in Linux ([docs/stealth.md](docs/stealth.md#arm-laptop-profiles)); a machine made by 1.2 also has an OEM drive, a Qualcomm host bridge and USB controller and its network on USB; the sound controller stays Intel's, and Windows is untried
- [x] `notvm scorecard`: the usual virtualization detectors run inside a Linux machine over ssh (`--ssh user@host:port`, or a running machine's disk with `--user`, which asks it to forward a port), as a Markdown or `--json` PASS/FAIL/INFO table with the evidence of each. First results, failures included, for the default machine, `--stealth`, `--stealth --gpu` and the three Arm laptop profiles are in [docs/scorecard.md](docs/scorecard.md)
- [ ] Scorecard gaps: Windows guests (pafish and al-khaser are run by hand, nothing automated) and the raw processor feature registers. Done: a machine without ssh (`--serial`), each laptop profile with its own core count, and the raw counters, read by a small program sent into the guest
- [x] Group commit for flushed writes (one barrier for many flushes, acknowledged only after it): NVMe flushes and forced-unit-access writes that arrive while a barrier runs share the next one, for raw, `.ndisk` and encrypted disks (notvm has no virtio-blk); see [command-line.md](docs/command-line.md#flushes)
- [x] A dropped file made into a USB stick (exFAT above 4 GB) so no guest tool is needed: files dropped on a window without `--helper` or on a running machine's page in the app, or `notvm ctl <disk> usb-stick <path>...`, become a read-only FAT32 or exFAT stick, deleted when it is pulled out or the machine ends ([docs/command-line.md](docs/command-line.md#a-usb-stick-made-of-files)). Tried with `fsck_msdos` and `fsck_exfat` on the images, and in a Debian guest with `notvm ctl`; not from a window or the app's page
- [x] Sound in screen recordings: `notvm ctl <disk> record <file.mp4> --sound` (off unless asked) adds an AAC track of what the guest plays, on the video's clock ([docs/command-line.md](docs/command-line.md#recording-the-screen)). Tried with a Debian guest playing a tone
- [ ] Import UTM (`.utm`) and Parallels (`.pvm`) bundles (partly: written and tested on bundles made by hand; no real export and no imported machine has been tried; see [docs/importing.md](docs/importing.md))
- [x] x86 Linux programs on an ARM guest by a one-click FEX-Emu or box64 setup: `notvm guest x86-setup --ssh user@host:port [--engine box64|fex] [--rootfs]` says what it would install, asks (or `--yes`), and installs box64 from the distribution's archive or FEX-Emu from its Ubuntu PPA (key pinned), registered with binfmt_misc; `--check`, `--remove`. box64 tried in the Debian 13 lab machine (`hello`, ripgrep and xz amd64 run; jq does not); FEX-Emu tried in Ubuntu 24.04, its own root file system not. In the app it is in the Machine menu; its window was drawn by tests, not yet run against a guest. See [docs/x86-programs.md](docs/x86-programs.md)
- [ ] Sandbox the app's own machines: written, window path not run in a window (the app passes `--sandbox`; a machine's For developers setting turns it off; the checklist in [docs/sandbox.md](docs/sandbox.md#try-it-in-a-window) is for a window)
- [ ] Experimental: whole-machine emulation, so that systems built for Intel and AMD PCs (x86-64) start in notvm. Off by
  default and marked experimental, because every instruction has to be translated: far slower than an ARM guest, which
  runs on the Mac's own cores. Good first goals: a small x86-64 Linux to a login prompt, then an older desktop system. With
  a translator of our own, written from scratch like the rest of notvm, not an existing one. So far: our interpreter brings
  a small x86-64 Linux to its login in a test program, and the translator runs integer code in tests
  ([the plan](docs/x86-emulation-plan.md)); neither is in the app. (x86 programs inside an ARM Linux guest already work:
  [docs/x86-programs.md](docs/x86-programs.md))
- [ ] After 2.0: more systems for the translator, in this order. Each needs the computer around the processor
  too: its disk, screen, keyboard and firmware. Not a goal: every processor QEMU has.
  1. classic PCs: DOS and Windows 95 to 7, which reuse most of the x86-64 work
  2. RISC-V, starting with Linux
  3. old Macs: PowerPC, then 68k, for Mac OS 9 and older (the owner's own copy of the system and its ROM)
- [ ] Our own Vulkan, written from scratch for notvm on Metal, with DirectX and OpenGL on top of it instead of a driver for
  each: DXVK and VKD3D-Proton turn DirectX into Vulkan, and Zink does the same for OpenGL. In this order:
  1. the Mac's half, which Linux's existing Venus driver can talk to, measured against today's KosmicKrisp before going on
  2. what Metal lacks and games need, geometry shaders first
  3. our own driver inside Linux, if the measurements say it would gain something
  4. Windows, the hardest part: a display driver for ARM, which needs Microsoft's signature to install normally

## Small things, after 1.0.0
Little changes to the app, none needed for 1.0.0. Each keeps the rule that nothing is installed in the guest unless the user turns it on.
- [x] The guest's IP address on a running machine's page, with a Copy button
- [x] Disk use on each card as used against full size, "12 GB of 64 GB"
- [x] A "Take Snapshot" button beside the "last snapshot is N days old" hint, and "Make Bigger…" beside "disk almost
  full"; both wait while the machine runs
- [x] The low-space warning also before a snapshot, a copy, an export or an install, naming the space needed
- [x] Dropping an `.iso` on the Dock icon opens New Machine with it filled in (checked by tests; not yet tried on a real Dock)
- [x] Copy Screenshot in the Machine menu, with a shortcut (Shift-Command-C)
- [x] Rename a snapshot, or give it a short note
- [x] Mute for a running machine's sound, in its More menu (not yet tried with a running machine)
- [x] Shut down later: in a set time, or when the machine finishes working (not yet tried with a running machine)
- [x] Copy machine details as text for bug reports: the system, cores, memory, notvm version and Mac model (in Help)
- [x] Search in the Console tab
- [x] A one-time hint of which keys release the mouse, the first time a window captures it (not yet seen in a window)
- [x] A display scale choice: Fit, 100% and 200%, with ⌃⌘0, 1 and 2 (not yet seen in a window)
- [x] A small dot on the menu bar icon while a machine is working hard

Ten more, for 1.3. All are checked by tests and by pictures of the app; none was tried in the running app with a real machine.
- [x] Copy Text from the Screen: the Mac reads the text on a machine's screen and copies it, and offers the link of a QR
  code (tried on pictures drawn by the tests, in English only)
- [x] Copy Screenshot in 5 Seconds, for a picture of an open menu
- [x] Send Keys: Print Screen, Alt-Tab, Alt-F4, the Windows or Super key, and Control-Alt-F1, F2, F3 and F7 (the same keys
  reached a Debian guest by `notvm ctl`; the menu was not yet used with a real machine)
- [x] Keep on Top for a machine's own window, also as `notvm ctl <disk> on-top on|off` (not yet tried with a real window, nor
  together with immersive mode)
- [x] A notice when a machine's 3D memory is full or a program in it lost its 3D, saying what to do (read from the log's
  lines, never yet from real trouble; the engine writes at most 40 lines about lost 3D in one run, so what comes later is missed)
- [x] Open Log in the message about a machine that stopped with an error (left out when the message offers a crash report
  or the earlier settings; not yet pressed in the running app)
- [x] Pause All and Resume All, as one item that changes its name (not yet tried with running machines)
- [x] Keep the Mac awake only when plugged in, a second switch under the first (not yet tried on an unplugged Mac)
- [x] The search finds a machine by the words in its notes
- [x] A click on the processor or memory figure of a running machine copies it (not yet clicked in the running app)

For 1.4: [Live Screen](docs/app-extras.md#live-screen), and ten more small things. All are checked by tests; none was tried in the
running app with a real machine. What each does is in [docs/app-extras.md](docs/app-extras.md).
- [x] Live Screen: a machine's picture is frozen, to select its text, click its links and lift objects out of it
- [x] Safe Start, once with the plainest settings (Debian boots with them, without a window)
- [x] The setting that keeps a machine from starting is named, with a button that opens it
- [x] Start again what was running when notvm was quit (off until turned on)
- [x] Start Pinned
- [x] A volume for each running machine, also as `notvm ctl <disk> volume <0-100>` (nobody has listened to it)
- [x] How long a machine has been on, and used in all
- [x] A machine is paused before the Mac's disk is full (tried with made-up figures only)
- [x] Send What You Copied: the picture or files on the Mac's clipboard
- [x] Copy Settings and Paste Settings
- [x] Show notvm from anywhere, with a shortcut of one's own
