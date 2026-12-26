# The lab machine

A Debian 13 (arm64) machine for testing notvm that a script, or an agent, controls completely: the login is known,
`ssh` works, `sudo` needs no password, and packages can be installed at will. It exists so that nobody has to touch a
machine they use for real work. It is a throwaway: `reset` puts it back as it was after setup.

Everything it needs lives outside the checkout, in `~/notvm-lab` (`NOTVM_LAB` changes the place): the downloaded
image, the disk, the ssh key, the generated password and a private `known_hosts`. Nothing there is committed, and the
script never touches `~/.ssh`.

```sh
scripts/lab-vm.sh create               # once: download, check, build, set up (about 15 to 40 minutes, 10 GB or so)
scripts/lab-vm.sh start --3d           # boot it in the background and wait until ssh answers
scripts/lab-vm.sh ssh 'vulkaninfo --summary'
scripts/lab-vm.sh shot screen.png      # a picture of the guest's screen
scripts/lab-vm.sh stop
scripts/lab-vm.sh reset                # back to the pristine copy
scripts/lab-vm.sh status
```

It uses the machine's own `build/notvm.app` (`NOTVM_BIN` and `NOTVM_FIRMWARE` name others; a `NOTVM_BIN` from a checkout
gets the renderer from `build/virgl` for `--3d` and `--vulkan`) and never opens a
window. It records the pid of the machine it started and stops only that one, so another machine you run is left alone.
It listens on `127.0.0.1:2222` (`LAB_SSH_PORT`), the port the run scripts use, and refuses to start if that is taken.

`start --bridge en0` puts the machine on the Mac's LAN instead (see "On your network" in
[command-line.md](command-line.md)): it runs the machine under `sudo` (vmnet needs root; the script asks for the
password first), forwards no port, finds the guest's address by its MAC (`bridge-ip`; `ssh` and `status` then use it)
and `stop` hands the disk's files back to you.

## What `create` does

1. Downloads Debian's `debian-13-generic-arm64.qcow2` (not the `genericcloud` one, whose kernel is cut down) from
   `cloud.debian.org` and checks it against the published `SHA512SUMS`.
2. Writes it out as a raw disk of 40 GB (`LAB_DISK_GB`), which is sparse: only what the guest writes takes room. The
   conversion is the one in `scripts/fetch-distro.py`.
3. Generates an ssh key and a random password for the user `lab` into `~/notvm-lab` (mode 0600). The password is for
   the console and for `sudo`-less logins; the script itself uses the key.
4. Writes cloud-init's first-boot settings (user `lab`, password and key, hostname `lab`, passwordless sudo, ssh on)
   into the disk where cloud-init looks for them, with `debugfs` from `brew install e2fsprogs`, so the disk is never
   mounted. A CD labelled `cidata` does not work here: cloud-init decides at the start of boot, before the USB bus has
   its drives.
5. Boots it, waits for ssh, and installs over ssh: Xorg with LightDM (logging `lab` in by itself) and Openbox,
   Mesa's Vulkan drivers (Venus among them), `vulkan-tools`, `mesa-utils`, `glmark2`, `vkmark`, SuperTuxKart and 0 A.D.
   Xonotic is not in Debian 13. The Venus driver comes from `trixie-backports` (Mesa 26): Debian 13's own (Mesa 25.0)
   offers Vulkan 1.3 and no swapchain, so `vkcube` and `vkmark` on a window cannot start. OpenGL stays on 25.0.
6. Turns cloud-init off, shuts the machine down and keeps a pristine copy (`pristine.img`, made with `cp -c`, so it
   costs nothing until the two drift apart).

`create` is safe to run again: when the machine exists it says so, and a run that stopped half way carries on from its disk.

## Starting it

| Option | What the guest gets |
| --- | --- |
| none | no display adapter: a text machine (the desktop does not start) |
| `--gpu` | a 2D virtio-gpu; the desktop starts and the guest draws with its CPU (llvmpipe) |
| `--3d` | `--gpu` with `NOTVM_3D=1`: OpenGL on the Mac's GPU through virglrenderer |
| `--vulkan` | `--3d` with `NOTVM_VULKAN=1`: Vulkan (Venus) as well, see [vulkan-plan.md](vulkan-plan.md) |
| `--stealth` | notvm's `--stealth` identity and network |
| `--helper`, `--printing` | notvm's options of those names, see [sharing.md](sharing.md) |
| `--cpus N`, `--mem MiB` | the defaults are 4 and 4096 (`LAB_CPUS`, `LAB_MEM`) |

The desktop is at display `:0`, and `DISPLAY=:0` is in the guest's environment, so over ssh
`scripts/lab-vm.sh ssh 'glxinfo -B'` and `glmark2` talk to the real screen, the one `shot` takes a picture of.

## Notes

- The guest's disk is the size in `~/notvm-lab/lab.profile` (`disk_bytes`), or the raw file's if that is larger. On the
  command line notvm gives a raw disk 500 GB when its profile says nothing; the app gives a machine made with 1.0.0 the
  size picked for it.
- KDE Plasma is not installed. `plasma-desktop plasma-workspace kwin-x11 kwin-wayland xwayland dbus-user-session` adds
  it (about 1 GB); name `plasmax11` or `plasma` as `autologin-session` in `/etc/lightdm/lightdm.conf.d/50-lab.conf`.
  For the Wayland session, also take `DISPLAY=:0` out of `/etc/environment`, or KWin starts as a window on an X server
  that is not there.
- To see what a program does without the desktop, ssh in and run it; to see the desktop, `shot` it and open the PNG.
- `reset` deletes the disk and its UEFI and TPM state, and clones them again from the pristine copy.
- `--stealth` boots without a display adapter (the script refuses it with `--gpu`, `--3d` or `--vulkan`, though notvm
  itself takes `--stealth --gpu`), so there is no desktop and `shot` says the machine has no screen; ssh works.
- The screenshot of the desktop used to come out black with `--3d` and `--vulkan`: Apple's OpenGL left an error pending
  that virglrenderer blamed on the guest's first drawing command, and it then refused every command of Xorg's context
  (look for `context error reported ... "Xorg"` in `lab.log`). notvm now clears such errors before it hands the
  renderer a command buffer.
- What the lab machine cannot tell you: it is Debian's Mesa, not Arch's. A guest older than the host's expectations
  may lack a Venus feature; run `vulkaninfo --summary` after `start --vulkan` to see which driver answers.
