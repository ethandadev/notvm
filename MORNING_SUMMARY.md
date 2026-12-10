# Summary (10 December 2026)

## Needs you
1. Start the VM and log in as `alarm` with the default password, then change both default passwords (`passwd`, and
   `su -c passwd` for root):
   `cd /Users/ethanwang/notvm && NOTVM_ARGS="--window" CPUS=8 MEM=8192 ./scripts/run-uefi.sh`
2. For Windows 11 (stage D) I will need Microsoft's ARM64 ISO from you.

## Done (pushed to main)
- KDE Plasma 6.8 is installed on your disk and starts at boot. Verified headless on a copy of the disk: login screen,
  typing the password, desktop.
- virtio-gpu 2D display adapter (`--gpu`, on by default in `run-uefi.sh`).
- SSH from the Mac: `ssh -p 2222 alarm@127.0.0.1`. Copied 100 MB each way with matching checksums.
- Command+V pastes into the VM window.
- New disks: `/boot` is the ESP, root is 64 GiB, existing disks are not overwritten without `--force`.
- Reboot test and stealth audit (with `GPU=0`) pass on copies of your disk.

## Changes to your VM disk
- Root partition grown from 8 GB to the whole disk.
- Pacman hook `/etc/pacman.d/hooks/99-notvm-esp.hook` copies new kernels to the boot partition.
- Installed `plasma-meta konsole dolphin`, enabled `plasmalogin.service`.
- Backup from before these changes: `artifacts/arch-uefi.backup.img`. Delete it once you are happy.

## Not tested
- KDE in a real window with your mouse, and how smooth it feels. Everything was checked through screenshots.

## Not finished
- 3D acceleration (desktop is drawn by the CPU), sound, Windows 11, persistent UEFI variables, snapshots, GUI.
- The tray shows the network as disconnected because NetworkManager is not running; networking itself works.
