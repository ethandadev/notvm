# Roadmap

Status of notvm, honestly. Items are grouped by stage; `[x]` is done and covered by a test or a verified manual run.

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
- [ ] More than 16 vCPUs (needs MPIDR affinity levels)

## Stage C: KDE Plasma and fast GPU
- [x] virtio-gpu 2D (`--gpu`): KDE Plasma 6.8 (Wayland) logs in and runs, rendered by the guest's CPU
- [x] Experimental 3D (`NOTVM_3D=1`): OpenGL through virglrenderer; KWin reports `virgl (Apple M3 Max)`
- [ ] 3D on by default, once it has had real use in a window
- [x] Port forwarding (SSH into the guest), pasting into the window
- [x] Linear framebuffer: UEFI graphics output, `efifb`/`simplefb` in Linux, PNG screenshots
- [x] Native window with keyboard and captured-mouse input (software presentation)
- [x] Guest resolution that follows the window (Linux with `--gpu`)
- [ ] Metal presentation, two-way clipboard
- [ ] Vulkan: blob resources, Venus to MoltenVK
- [ ] Vsync-paced zero-copy present

## Stage D: Windows 11 ARM
- [x] TPM 2.0 (CRB), Secure Boot variables
- [x] MSI-X for the NVMe disk (Setup crashed on the shared-line interrupt)
- [x] First-run setup, to the sign-in screen
- [x] ACPI battery, thermal zone and lid
- [ ] ACPI IORT
- [x] Install and network with the drivers Windows comes with (`--nic usb`)
- [x] Sound
- [ ] 3D graphics. Microsoft and virtio-win ship no arm64 driver for virtio-gpu. A community one
  ([viogpu3d](https://github.com/milesbuckton/kvm-guest-drivers-windows), alpha) needs blob resources and Venus, which
  notvm does not have, and a Windows with Secure Boot off and test signing on

## Pro features
- [x] Snapshots and clones (APFS copies, with UEFI variables and TPM state)
- [x] Own copy-on-write disk format (`.ndisk`): disks stacked on a shared base, `notvm img`
- [x] Machine files (`notvm run`), `notvm ps` and `notvm ctl` over a control socket
- [x] macOS app: machines, snapshots, installer images, shared folders, developer options
- [x] The app carries notvm and the firmware, has a disk image, menus, and finds machines already running
- [x] A signed and notarized app (`SIGN_IDENTITY` and `NOTARY_PROFILE` for `scripts/build-app.sh`)
- [ ] The libraries for the TPM, USB passthrough and 3D inside the app: it takes them from Homebrew today
- [x] Opt-in shared folders (Linux) and USB passthrough
- [x] Memory that Linux frees is given back to the Mac (`--balloon`)
- [x] Audio output (Intel HDA)
- [x] Benchmarks against Virtualization.framework

## Stealth backlog (see docs/stealth.md)
- [x] H1 memory map, H2 disk identity, M1 MIDR, M2 RTC/RNG, M3 board identity
- [ ] H3 Intel device IDs on an Apple CPU (needs a consistent hardware story)
- [x] L2 DMI/ACPI visible to the guest through our firmware
- [ ] L1 timing
- [x] Thermal zone, battery, lid and fan ACPI devices
