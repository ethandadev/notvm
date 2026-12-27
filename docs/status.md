# Status

What has been built, stage by stage. `[x]` is done and covered by a test or a verified manual run. What is wanted
next, and in what order, is in the [roadmap](../ROADMAP.md).

## Stage A: Linux boots
- [x] Hypervisor.framework FFI, vCPU threads, in-kernel GICv3, PSCI
- [x] arm64 Image + DTB + initramfs direct boot, PL011 console
- [x] SMP (4 vCPUs), WFI idle with backoff, exit counters (`--timings`)

## Stage B: Arch Linux, realistic hardware
- [x] PCIe ECAM host, NVMe disk (Samsung identity, sparse 500 GB), Intel e1000 NIC with NAT, xHCI USB keyboard and mouse
- [x] IPv6 in the NAT: SLAAC on fd00:a::/64 with the gateway as name server, TCP and UDP out through the Mac's IPv6
- [x] Non-QEMU memory map, Apple core MIDR, neutral board name
- [x] PSCI over SMC, SMCCC TRNG (hardware RNG), PL031 RTC
- [x] UEFI firmware: custom EDK2 platform using our memory map ([firmware.md](firmware.md))
- [x] SMBIOS and ACPI (incl. PPTT and CPU devices) handed to the firmware by the VMM
- [x] GPT Arch disk booted by systemd-boot
- [x] CPU offline/online and guest reboot behave like hardware
- [x] Persistent UEFI variable store (pflash)
- [x] More than 16 vCPUs: MPIDR affinity level 0 counts to 16 and level 1 counts the groups; `--cpus` goes to what
  the hypervisor gives one machine (64 on an M3 Max). Linux booted with 20 and 64 (device tree) and 34 (UEFI, ACPI), with
  processors in the second group taken offline and back. Linux suspended and resumed with 20. Not tried: Windows
  past 16

## Stage C: KDE Plasma and fast GPU
- [x] virtio-gpu 2D (`--gpu`): KDE Plasma 6.8 (Wayland) logs in and runs, rendered by the guest's CPU
- [x] 3D (`NOTVM_3D=1`, or "3D acceleration" in the app): OpenGL 4.1 (core and compatibility; it was ES 3.0 and compatibility 2.1 before 0.9.0) through virglrenderer; KWin
  reports `virgl (Apple M3 Max)` on a machine that existed before 1.0.0, and a laptop's graphics name on a new one
  ([stealth.md](stealth.md#stealth-with-3d)). Experimental and off by default, for Linux
- [x] Vulkan 1.4 for Linux through Mesa's Venus and KosmicKrisp: blob resources, a sandboxed render server, carried in the app
  (`NOTVM_VULKAN=1`, "Vulkan" in the app). Experimental; not yet tried on a Mac that never had Homebrew ([vulkan-plan.md](vulkan-plan.md))
- [x] Measured with real programs in the lab VM (December 16, [benchmarks.md](benchmarks.md)): glmark2 505 (llvmpipe) against
  1194 (virgl); vkmark 493 (lavapipe) against 947 (Venus); SuperTuxKart 89 against 119 FPS; 0 A.D. 7 against 52 FPS
- [x] `--3d`: the hang on a later SuperTuxKart launch (two-byte ring indices copied a byte at a time) and the draws lost to a
  uniform buffer directive Apple's compiler rejects are fixed ([benchmarks.md](benchmarks.md)). The hang was intermittent:
  eight launches in one boot ran clean after the fix
- [x] `--3d`: SuperTuxKart's dark ground and missing kart bodies: two virglrenderer faults on Apple's OpenGL, fixed in
  our build of the library (patches 0010, 0011; [benchmarks.md](benchmarks.md)). Homebrew's build still has them
- [x] 0 A.D.'s Vulkan backend ran out of Vulkan memory: the adapter's window was 256 MiB, now 4 GiB (57 FPS,
  [benchmarks.md](benchmarks.md))
- [x] The guest was told of a 28 GiB Vulkan heap but could map 4 GiB: a machine of hardware revision 5 is told of 3.75 GiB, and a program can map all of it
- [x] Games with thousands of textures (SuperTux): the 3D resource count went from 4096 to 65,536
- [ ] Blender 4 on the GPU and Direct3D 10/11 in Wine: OpenGL past 4.1 needs geometry shaders in KosmicKrisp; virgl on
  ANGLE would give the guest less, and Zink with a 4.3 override already runs Blender, viewport included. With the app's own
  KosmicKrisp since 1.3 (geometry shaders emulated with compute, `scripts/build-kosmickrisp.sh`) Solid X-ray with Outline
  Selected draws the silhouette right; on stock Homebrew it still needs "Outline Selected" off. Not upstream, and Blender's own
  Vulkan backend then crashes the render server in `kk_image_layout_init` ([gl-on-angle.md](gl-on-angle.md))
- [ ] Direct3D on a Linux guest: DXVK 3.2.1 rejected Venus's device for want of `geometryShader` and `fillModeNonSolid`, which the app's
  own KosmicKrisp has since 1.3 (DXVK not tried again), VKD3D-Proton 3.2 needs `VK_EXT_transform_feedback`. A DXVK patched to drop the two checks
  rendered a D3D9 and a D3D11 sample on Venus ([directx-on-linux.md](directx-on-linux.md))
- [x] Zero-copy present: a 3D frame goes from the GPU into an IOSurface that the window layer shows, with no CPU copy
- [x] The command thread waits on the GPU's fence instead of sleeping and looking again, and listens briefly for the
  next command before it sleeps ([benchmarks.md](benchmarks.md))
- [x] `--stealth --gpu`: a hidden machine that has 3D. The adapter shows as virtio-gpu (cannot be disguised); everything
  else stays hidden ([stealth.md](stealth.md#stealth-with-3d))
- [x] A repeatable graphics benchmark, `scripts/bench-gpu.sh` ([bench/README.md](../bench/README.md))
- [x] A renderer that crashes twice in a row is turned off for that machine, and the app says so
- [ ] 3D on by default, once it has had real use in a window and under a long run (needs: crash-free hours of Plasma,
  Vulkan checked on a Mac without Homebrew, a decision on what the guest's commands may reach on the Mac)
- [x] Port forwarding (SSH into the guest), pasting into the window
- [x] Linear framebuffer: UEFI graphics output, `efifb`/`simplefb` in Linux, PNG screenshots
- [x] Native window with keyboard and captured-mouse input (a Core Animation layer showing an IOSurface)
- [x] Guest resolution that follows the window (Linux with `--gpu`)
- [x] The window's pictures are paced by a display link: at most one from each of the screen's refreshes to the next,
  and one held back is shown as the next begins (`NOTVM_VSYNC=0` paces without it). Timed on a 120 Hz screen on a busy
  Mac, a guest flipping 120 times a second: in one 5 s report every refresh had a picture, in another there were 113.6 a
  second, 32 of 570 a refresh late; not measured on an idle Mac ([benchmarks](benchmarks.md#frames-in-the-window-27-december-2026))
- [x] The adapter claims the refresh rate of the screen the window is on, with or without 3D (120 Hz on ProMotion), and
  a new one when the window moves; `--refresh` sets it instead. Seen in a guest at 120 Hz
- [ ] The guest timed to the display's vblank: it is told the rate, not when the refreshes fall. Linux 6.12 does not
  wait for the adapter on a flip, so the Mac has nothing to hold it by
- [x] Metal presentation: measured in full screen and not done. A `CAMetalLayer` put a picture on the screen no refresh
  earlier than the layer does, and takes a copy by the GPU more
  ([benchmarks](benchmarks.md#the-layer-against-a-metal-layer-in-full-screen))
- [x] Two-way clipboard (with an optional script in the guest)
- [x] Vulkan frames reach the compositor without a copy by the guest or by the Mac's processor; the Mac's GPU copies each once
  ([vulkan-plan.md](vulkan-plan.md#frames-without-a-copy-in-the-guest))

## Stage D: Windows 11 ARM
- [x] TPM 2.0 (CRB), Secure Boot variables
- [x] MSI-X for the NVMe disk (Setup crashed on the shared-line interrupt)
- [x] NVMe commands on I/O threads (up to eight), reading and writing a raw disk's file side by side; small quick reads and
  writes stay in the doorbell trap. Disk survived fsck and a guest reboot after heavy writes, a killed machine process, a
  suspend in the middle of writes, and a fork of a running machine ([benchmarks.md](benchmarks.md#disk-and-network-input-and-output-17-december-2026))
- [x] First-run setup, to the sign-in screen
- [x] ACPI battery, thermal zone and lid
- ACPI IORT: not needed, so there is none. The table relates PCIe devices to an SMMU and to a GICv3 ITS: which
  stream ID and which ITS device ID a device's requests carry. This machine has neither. Messages go to a GICv2m frame
  (Hypervisor.framework's GIC offers no ITS), which the MADT describes by itself and which tells no devices apart, and
  DMA is not translated (its coherency is `_CCA` on the PCIe host in the DSDT). A table with only a root complex and no
  ID mappings would tell the guest nothing. It would be needed if an SMMU or an ITS were ever added
- [x] Install and network with the drivers Windows comes with (`--nic usb`)
- [x] Sound
- [ ] 3D graphics. Microsoft and virtio-win ship no arm64 driver for virtio-gpu. notvm now has blob resources and Venus
  (for Linux), so a Windows driver is the missing piece: UTM's (viogpu-wddm, BSD licence) or the community
  [viogpu3d](https://github.com/milesbuckton/kvm-guest-drivers-windows) (alpha). UTM's package (release v0.6) is signed
  by Microsoft (attestation signing), so it needs no test mode and loads with Secure Boot on; only a build from source
  is test-signed. This was read from the certificate chain, not tried ([windows-3d.md](windows-3d.md)). A hidden
  machine (`--stealth`) cannot have any of it. Order in [graphics-plan.md](graphics-plan.md):
  Venus to Windows first, then Direct3D 11 through DXMT, then OpenGL, then Direct3D 12

## Pro features
- [x] Snapshots and clones (APFS copies, with UEFI variables and TPM state)
- [x] Own copy-on-write disk format (`.ndisk`): disks stacked on a shared base, `notvm img`
- [x] Encrypted disks (`.nenc`): AES-256-XTS with CommonCrypto, password-wrapped key, `img create --encrypt`, `import`,
  `passwd`, with the UEFI variables, TPM state and suspended memory sealed too ([encryption.md](encryption.md)); run under a
  Debian guest (import, boot, new password, suspend, fork, snapshot, export, killed while writing). In the app for a disk
  it makes empty; not tried with Windows
- [x] USB HID gamepad (`--gamepad`, `ctl gamepad`, Input in the app); read by a Debian guest when driven by `ctl`, not yet fed by a real pad.
  `--gamepad-kind xinput` makes it an XInput pad, whose rumble reached the Mac's side from Debian; not tried in Windows
- [x] Setup screen on F2 or Delete, drawn by notvm before the guest starts, with POST beep and "No bootable device" ([setup-screen.md](setup-screen.md)); the real window is untried
- [x] USB Precision Touchpad (`--pointer touchpad`, `ctl touch`): libinput in a Debian guest reports two-finger scroll, pinch, 3- and 4-finger swipes, taps and clicks from injected fingers; the Mac trackpad side and Windows are untried ([touchpad.md](touchpad.md))
- [x] Host-only network, a network between machines (`--vm-network`), the console on a serial device, screen recording,
  drive attach and detach, a snapshot tree and fork; each tried with Debian guests (the serial device with a
  pseudo-terminal)
- [x] The same from the app: fork, drives, the reach of the network, and snapshots renamed, noted and shown as a tree.
  Fork and drives ran with Debian guests through the app's code; no window was opened
- [x] NVMe Write Zeroes, and zeros over a hole are not written: a new 64 GB ext4 disk takes about 8 MB on the Mac (Debian,
  APFS). Not tried in Windows
- [x] Hardware revision 3 for new machines: Write Zeroes, battery wear and cycle count, processor speeds (`_CPC`) and word
  of the power cable. Tried in Debian, not in Windows. Older machines keep theirs
- [x] Hardware revision 4 for new machines: an Arm laptop's drive, host bridge and USB controller, its network on USB, and a
  sound controller Linux drives under `--stealth` without `--gpu`. Tried in Debian, not in Windows
- [x] Several monitors for Linux (`--gpu --monitors`), three tried in Debian, headless. With `--window`
  each has a window of its own, not yet tried on real monitors, nor together with immersive mode or Keep on Top
- [x] A virtio network card (`--nic virtio`), tried in Debian; not in OpenWrt, which it is for
- [ ] Sending a machine to another Mac, and importing UTM and Parallels bundles: written and tested on one Mac with files
  made by hand; not between two Macs, nor with a real export
- [ ] Debian set up by itself from the app: written, and hidden until a run has gone from the click to the login untouched
- [x] IP fragments in the NAT, so that datagrams over 1,472 bytes pass (tried over IPv4; IPv6 in unit tests)
- [x] The guest asks for its address again when the Mac's routes change; not tried with a real VPN
- [x] Signatures checked for Debian, Ubuntu, Fedora 45, Archboot, FreeBSD 15.2, OpenBSD 8.0 and Alpine
- [x] Hardware breakpoints and watchpoints over `--gdb`, tried with LLDB
- [x] Ambient light sensor (`--light-sensor`, and a switch in the app), hardware revision 5, read by a Debian guest
- [ ] A lid closing on suspend and opening on resume, none under Reduce Motion: written and tested, not yet seen
- [ ] Fan noise (`--fan-noise`): written, never heard
- [ ] Quick Look for `.notvm` files: seen with `qlmanage -p` and a test copy of the extension, not yet in the Finder
- [ ] The window's kept place and its picture sizes: written and tested, not yet seen in use
- [x] `tests/gate.sh`: boot, reboot, suspend, snapshot, sandbox, second disk, 3D, and updating machines of 1.0.0 and 0.9.0
- [x] Machine files (`notvm run`), `notvm ps` and `notvm ctl` over a control socket
- [x] macOS app: machines, snapshots, installer images, shared folders, developer options
- [x] The app carries notvm and the firmware, has a disk image, menus, and finds machines already running
- [x] A signed and notarized app (`SIGN_IDENTITY` and `NOTARY_PROFILE` for `scripts/build-app.sh`)
- [x] The libraries for the TPM, USB passthrough, OpenGL and Vulkan inside the app (`Contents/Frameworks`, the render
  server and KosmicKrisp with their licences); the command line from a checkout still takes them from Homebrew
- [ ] Run once on a second Mac that never had Homebrew
- [x] Opt-in shared folders (Linux) and USB passthrough
- [x] Memory that Linux frees is given back to the Mac (`--balloon`)
- [x] Audio output (Intel HDA)
- [x] Benchmarks against Virtualization.framework (CPU, disk, start; [benchmarks.md](benchmarks.md) for graphics)
- [ ] Other CPU architectures, as UTM does with QEMU (x86-64, RISC-V, ...): emulation, not virtualization, and a
  different engine from this one. Begun: an interpreter of our own brings a small x86-64 Linux to its login in a test program
  ([x86-emulation-plan.md](x86-emulation-plan.md)). Not in the app or `notvm`; arm64 guests only today

## Stealth backlog (see docs/stealth.md)
- [x] H1 memory map, H2 disk identity, M1 MIDR, M2 RTC/RNG, M3 board identity
- [x] Stealth with 3D: `--stealth --gpu` keeps the rest hidden; the virtio-gpu ID stays (the Linux driver binds on it)
- H3 Intel device IDs on an Apple CPU: looked at and not done. No real machine has this processor with these devices,
  so there is no identity to copy ([stealth.md](stealth.md#intel-parts-under-an-apple-processor))
- [x] L2 DMI/ACPI visible to the guest through our firmware
- [x] Arm laptop profiles (Surface Laptop 7, ThinkPad T14s Gen 6, Dell XPS 13 9345): SMBIOS, ACPI OEM IDs, battery, memory,
  default cores and memory, and the Oryon `MIDR_EL1` (Linux only: booted three ways in Debian 13, 6.12, no difference
  but the MIDR; Windows is opt-in and untried). Sources and what stays Apple's in
  [stealth.md](stealth.md#arm-laptop-profiles). From hardware revision 4 the drive, host bridge and USB controller fit
  too. Still to do: the sound controller (Intel's, as Linux drives none of Qualcomm's this way), Wi-Fi, and a newer kernel, Ubuntu
  and Windows with them
- [ ] L1 timing: the counter frequency is right, a physical counter read is no longer answered with zero, and every
  machine's counter starts at zero (without `--stealth` too; a resume carries on). Still to do: measure in a guest how late idle processors wake
  ([stealth.md](stealth.md#timing))
- [x] Thermal zone, battery, lid and fan ACPI devices
