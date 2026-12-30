# Command line

Everything the app does, and more, from a terminal. If the app has no switch for an option, type the option into the
machine's **More options** (Advanced tab, For developers). New here? Start with the [README](../README.md); to build
notvm, see [Developing](developing.md).

The command-line program needs an Apple silicon Mac (M1 or newer) on macOS 15 or later: it is built and
its tests run on 15, but the machines these pages tell of were run on 26. [Developing](developing.md)
says what it takes to build it.

`notvm --help` lists the options and commands, and `notvm <command> --help` what one command takes.

Press `Ctrl-A x` to quit a running machine. Add `--timings` to print boot phase times and VM exit counts, and, when the machine ends, what the guest's processors spent on each device's registers (accesses, time waiting for the device, time in it).

The guest's serial console is the terminal notvm runs in. `--serial-socket <path>` also makes it reachable through a
Unix socket, for a machine started by the app or in the background: `nc -U <path>` attaches to it, and several programs
can at once, sixteen at most. Only your user can open the socket.

`--serial-device /dev/cu.<name>` also puts the console on a serial device of the Mac's, such as a USB adapter: what the
guest prints goes out on the line, and what arrives on it is typed into the guest, so whatever is at the other end can
use the console. `--serial-baud <rate>` sets the speed (115200 by default); it is always 8 data bits, no parity, one
stop bit, no flow control. Output that a slow line cannot keep up with is dropped, not waited for. This is the console
(`ttyAMA0`), not a second port. To give a guest a whole USB serial adapter to drive itself, use `--usb`. Tried with a
Debian 13 guest and a pseudo-terminal of the Mac's, not with a real adapter.

A guest's clock stands still while the Mac sleeps. When the Mac wakes after more than 30 seconds asleep, notvm takes
the Intel or virtio network card's cable out for two seconds and puts it back, as a laptop's network does when it
wakes, and the guest's time service asks its server again: systemd-timesyncd does so as soon as the link is back (seen
with `notvm ctl <disk> replug`; a real sleep has not been tried). That sets the clock only if the server can be
reached. A Linux guest can instead set it from the clock chip with the [helper script's `clock`
mode](sharing.md#the-clock-linux), which needs no server.

The same is done when the Mac's routes change: a VPN goes on or off, or the Mac moves to another network. The guest
then asks for its address and name servers again. It is not done with `--bridge` or `--host-only`, and it has not been
tried with a real VPN. The USB network card (`--nic usb`) is not replugged, neither after sleep nor after a change of
route. Windows machines have it, and so does every new Arm laptop machine ([hardware revision](stealth.md#the-hardware-revision)
4); `--nic intel` gives such a machine a card that is replugged. Windows' own time service also checks rarely.

Arch Linux ARM from an NVMe disk:

```sh
./scripts/fetch-arch.sh && ./scripts/make-arch-disk.sh   # one time, ~45 s
./scripts/run-arch.sh                                    # login: root / root
```

Or boot it like a physical machine, through UEFI and ACPI (build steps in [docs/firmware.md](firmware.md)):

```sh
./scripts/build-firmware.sh && ./scripts/make-uefi-disk.py && ./scripts/run-uefi.sh
```

Windows on arm64 has no driver for the Intel network card. Add `--nic usb` to give it a USB network adapter of the
standard CDC-NCM class instead, which Windows 11 and Linux drive with their own drivers.

Some small systems have a driver for neither of those cards. `--nic virtio` gives them a virtio one (virtio 1.x over PCI),
which Linux, the BSDs and most others drive. It is recognisably virtual hardware: `--stealth` refuses it, and Windows
has no driver for it of its own.

Without `--stealth`, a machine made now (a disk from `notvm img create` or the app, or a raw file nothing has run on) has
serial numbers, UUID and MAC of its own, kept in `<disk>.identity`, an Intel host bridge, and a Lenovo chipset's USB and
audio IDs; every machine's counter starts at zero. A disk that has already run keeps its old identity and hardware
exactly, and `--stealth` adds the rest. What is which is in [stealth.md](stealth.md#hidden-by-default).

Check what the guest can tell about its machine with `./tests/audit_uefi.sh` or `./tests/audit_arch.sh`
(see [stealth.md](stealth.md)). Run one command inside the guest with `./scripts/guest-run.py "lscpu"`.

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
./target/release/notvm run Debian                           # a machine of the app, by its name
./target/release/notvm ps                                  # the machines that are running
./target/release/notvm ctl artifacts/win11.img shutdown    # press its power button (also: status, stop)
./target/release/notvm ctl artifacts/arch-uefi.img resize 1600x1000
./target/release/notvm ctl artifacts/arch-uefi.img forward 8080:80   # open a port while it runs
./target/release/notvm ctl artifacts/arch-uefi.img replug         # reconnect its network cable
```

### Tab completion

`notvm completions zsh|bash|fish` prints a script that completes the commands, the `ctl` requests and the names of the
machines of the app (for `notvm run`):

```sh
notvm completions zsh > ~/.zfunc/_notvm      # a folder on zsh's fpath
source <(notvm completions bash)             # or add this line to ~/.bashrc
notvm completions fish > ~/.config/fish/completions/notvm.fish
```

## With a screen

Add a window to either boot path:

```sh
NOTVM_ARGS="--window" ./scripts/run-uefi.sh
```

Typing goes to the guest, and the guest's pointer follows the Mac's: there is nothing to capture or release.

A game that looks around by the mouse is the exception, and the window sees to it: once the guest has hidden its pointer,
you have clicked (while it was hidden, or just before) and the Mac's pointer has then moved over the picture for half a
second without the guest showing a pointer again, the Mac's pointer is held and the guest is given its movement, as
from an ordinary mouse. It is let go of when the guest shows a pointer, as for a game's menu, when the window loses the
keyboard, and on Control+Command, after which another click is needed (click, then keep moving; the title says so).

Once a game has had the mouse and given it up by showing its pointer, as when its inventory is opened, it gets the mouse
back without a click: a quarter of a second of movement after it hides the pointer again is enough. This lasts until
Control+Command, a restart of the guest, or five minutes without the mouse being held. Video players and typing hide the
pointer too, but show it again as soon as it moves, so they are left alone; should one be so slow that the mouse is
taken, it is let go of when the pointer appears. This needs a guest that draws its pointer apart from the
picture, as Linux does with `--gpu` or `--3d`; a game that looks around only while a mouse button is held still needs
`--pointer mouse`.

| Keys | What they do |
| --- | --- |
| Command+V | Types the Mac's clipboard into the guest (see keyboard layouts below) |
| Control+Command+F | Full screen, and back |
| Control+Command+0, 1, 2 | Picture fitted to the window, at 100%, or at 200% |
| Control+Command+C | Copies a picture of the screen to the Mac's clipboard |
| Control+Option+L | Freezes the picture, to select text and click links in it ([Live Screen](app-extras.md#live-screen)) |
| Control+Command+Delete | Sends Control+Alt+Delete |

On a notched display, `--fill-notch` gives the guest the space beside the notch in [immersive mode](immersive.md).

Command is the guest's Super (Windows) key. `--command-key <way>` (in the app: Settings, Keyboard, "Command key")
changes that:

| Way | Command in the guest | What else changes |
| --- | --- | --- |
| `super` | Super (Windows). The default | Nothing |
| `control` | Control, so Command+C copies as on the Mac | Control is Super |
| `alt` | Alt, as the key next to a PC's space bar; the right one is AltGr | Option is Super |
| `auto` | Control with another key, a click or the wheel; Super when pressed and let go by itself | Control is Super |

`--command-as-control` is the same as `--command-key control`. In a terminal, Command+C sent as Control+C interrupts
the program that is running. In every way Command+V types the Mac's clipboard (in immersive mode it is the guest's),
and the shortcuts above keep their Mac keys. With `--keys-by-character`, Option still types the Mac's characters, also
where it is Super. With `auto`, Command pressed while a key or button is already down is Control only.

To copy text out, use the [clipboard helper](sharing.md) or the serial console, for example `dmesg > /dev/ttyAMA0`. With
`--pointer mouse` the guest gets an ordinary mouse instead: click in the window to capture it and press
Control+Command to release it.

`--pointer touchpad` presents the Mac's trackpad as a laptop's touchpad instead, with two-finger scrolling, pinch and
swipes done by the guest; see [touchpad.md](touchpad.md). It is off unless asked for (in the app: the machine's settings,
"Trackpad as a touchpad").

Scrolling with a trackpad is smooth in Linux and Windows: the pointer has a high-resolution wheel, as many mice do (not
with `--pointer mouse`, which scrolls in notches). Pinching sends Control and the wheel, which zooms in browsers,
editors and viewers; it does not pinch the guest's desktop as a touch screen would.

### Keyboard layouts

Keys are sent by their place, as a USB keyboard's are, so the layout chosen inside the guest decides what they type,
whatever the Mac is set to. Set the guest to the layout of the keyboard in front of you. The right Option key is AltGr.
The key left of Z on an ISO keyboard (and the one left of 1) and the Japanese keys (yen, the backslash one, Eisu and
Kana) are told apart by their places too.

Pasting and `notvm ctl type` have to work the other way, from characters to keys, so tell notvm the guest's layout if
it is not US: `--guest-layout de`, or `guest-layout = "de"` in a machine's file.

| Name | Layout |
| --- | --- |
| `us` | US (the default) |
| `gb` | United Kingdom |
| `de` | German, not the "no dead keys" variant |
| `fr`, `fr-windows` | French AZERTY, in Linux or in Windows |
| `es`, `es-windows` | Spanish (Spain), in Linux or in Windows |
| `jp` | Japanese (JIS), as Linux has it: the yen key types a backslash there, so `¥` is typed by code (below) |

Other layouts, input methods (Chinese, Japanese, Korean and the like) and characters the layout has no key for are not
typed, unless one of the two options below is on; what is left out is counted in a message. Caps Lock in the guest
changes what a paste types. A Mac's own layout of a language differs from the PC one the guest uses, so some symbols are
not where the Mac keyboard shows them.

**`--keys-by-character`** (off by default; `keys-by-character = true` in a machine's file) makes the window send what a
key types on the Mac instead of the key's place, as the keys that type that character on the guest's layout. A Mac
German, French, Spanish, British or Japanese keyboard then types the same characters in a guest set to that layout,
Option combinations (`@`, `[`, `|`, `~`, `{`, `\`) included, whatever the two layouts put where. Dead keys and input
methods are the Mac's own: a Mac accent and a letter arrive as the one character they make. What stays by place:
Control and Command shortcuts (so Control+C is the same key whatever the layout), and keys that type nothing (arrows,
Enter, Tab, Backspace, function keys, Escape). The Shift and Option keys are not sent to the guest on their own, as
their effect is already in the characters; they are sent when a key that types nothing needs them (Shift+Left,
Alt+Tab). Caps Lock is not sent either, as it is in the Mac's text. A character the guest's layout cannot type goes
by place instead, unless `--unicode-input` is on. Cost: Option+letter types the Mac's character (`ƒ`), not Alt+F, and
a key held down types again by the Mac's repeat, not the guest's.

**`--unicode-input ctrl-shift-u`** (off by default; `unicode-input = "ctrl-shift-u"`) types a character the layout has no
key for (emoji, accented letters the layout lacks, Greek, Cyrillic, Chinese) the way GTK and IBus read one in Linux:
Ctrl+Shift+U, the character's code in hexadecimal, and a space. It applies to a paste, to `notvm ctl type` and to
`--keys-by-character`. This is a convention of the guest's desktop, not something notvm puts in the guest: it works in
programs that use GTK or Qt through IBus (GNOME, most terminals that use GTK), not in a console, in
`xterm`, in Windows or macOS guests, or where a program takes the key for something else. Control characters are not
typed this way.

Tried in the Debian lab guest (GTK 3, its built-in input method): US, GB, DE, ES, FR and JP, every character each has
a key for, plus accented letters, euro, emoji and CJK by code, typed with `notvm ctl type` and read back from a GTK
entry, came out as typed. Two limits found there: with the IBus daemon running, the convention works on layouts whose
digits are unshifted (US) and does not on French AZERTY (the digits of the code need Shift, and IBus's handling of
that ends the sequence early and can leave it open); and on AZERTY GTK takes the code when Shift is let go, so there it is
ended by letting go of Shift, not by a space. The Mac side of `--keys-by-character` (real key events, dead keys,
input methods) is covered by tests of the translation but has not been tried on a Mac keyboard of another country.

A running machine can also be driven from a script, by its disk:

```sh
notvm ctl disk.img type 'uname -a
'
notvm ctl disk.img key ctrl+alt+f2
notvm ctl disk.img click 640 400          # also doubleclick, rightclick, move
notvm ctl disk.img push -20 -20           # push against a screen edge (move there first), as immersive mode does
notvm ctl disk.img screenshot screen.png  # add a width for a smaller one, --monitor 1 for the second monitor
notvm ctl disk.img pause                  # and resume
notvm ctl disk.img suspend                # save it to disk; the next start carries on
notvm ctl disk.img fork twin.img          # a second machine from this moment (see Snapshots)
notvm ctl disk.img attach stick.img       # plug in a USB drive, and detach
notvm ctl disk.img usb-stick ~/Photos     # a USB stick made of files and folders
notvm ctl disk.img record demo.mp4        # film the screen (--sound for its sound), and record stop
notvm ctl disk.img memory                 # what it takes of the Mac's memory, in bytes, and what macOS counts twice
notvm ctl disk.img front-monitor          # the monitor whose window was last in front, counted from 0
notvm ctl disk.img immersive on           # immersive mode of a machine with a window, and off
notvm ctl disk.img on-top on              # keep its window above all other windows, and off
notvm ctl disk.img live-screen on         # freeze its window's picture, to select text in it, and off
notvm ctl disk.img command-key auto       # what Command is in the guest: super, control, alt or auto
notvm ctl disk.img touch scroll down 40   # fingers on the touchpad (docs/touchpad.md has the rest)
notvm ctl disk.img log debug              # more in the log while it runs, and log normal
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

The guest gets OpenGL 4.1, core and compatibility (before 0.9.0 it was ES 3.0 and compatibility 2.1), not the latest OpenGL, which is 4.6. In the measurements in
[benchmarks.md](benchmarks.md) it is 2.4 times as fast as the CPU renderer (llvmpipe) in glmark2. 3D also hands
guest-controlled drawing commands to the Mac's graphics stack, so only use it with a guest you trust. (Vulkan runs in a
process of its own, in a sandbox; OpenGL does not.)

Homebrew's virglrenderer has two faults that make some games draw wrongly. The library `./scripts/build-virgl.sh`
builds has them fixed, and `./scripts/build-app.sh` puts that one in the app when it has been built. See [benchmarks.md](benchmarks.md#problems-found-while-measuring).

When the 3D renderer crashes, notvm prints `[notvm] the 3D renderer crashed`. After two such runs in a row the app turns
3D acceleration off for that machine and says so; it stays on while there is a saved state, which needs it.

**Vulkan** (experimental, Linux guests) is a second switch on top of 3D: the guest's Vulkan 1.4 runs on the Mac's GPU
through Mesa's Venus and KosmicKrisp. The app carries everything it needs on the Mac's side; turn on "3D acceleration"
and "Vulkan" for the machine. The guest needs Mesa's driver (on Arch, `pacman -S vulkan-virtio`). Programs then see
`Virtio-GPU Venus (Apple …)`, which says plainly that this is a virtual machine. Which Vulkan features a program is
offered depends on the driver the app carries, so an update of notvm can add to them for a machine that already exists:
the machine's [hardware revision](stealth.md#the-hardware-revision) does not hold them back. From a checkout:

```sh
brew install mesa libepoxy vulkan-loader
./scripts/build-virgl.sh   # also needs meson, ninja, pkg-config and a python3 with PyYAML
NOTVM_3D=1 NOTVM_VULKAN=1 NOTVM_VIRGL_LIBRARY=$PWD/build/virgl/lib/libvirglrenderer.1.dylib \
    VK_DRIVER_FILES=/opt/homebrew/share/vulkan/icd.d/kosmickrisp_mesa_icd.aarch64.json \
    NOTVM_ARGS="--window" ./scripts/run-uefi.sh
```

**The driver.** The app carries its own build of KosmicKrisp: Mesa 26.3.2 with
[our patches](../patches/mesa-kosmickrisp/), which add geometry shaders (emulated with compute, Metal having no such
stage), lines for `fillModeNonSolid` and custom border colours, spend less of the Mac's time on each draw, and fix a
crash. A checkout builds the same one into `build/kosmickrisp` (about 15 minutes at `-j2`; Homebrew's Mesa is not
touched), and `scripts/build-app.sh` puts it in the app:

```sh
brew install meson ninja llvm libclc spirv-llvm-translator spirv-tools zstd glslang vulkan-headers bison
./scripts/build-kosmickrisp.sh   # also needs a python3 with mako, PyYAML and packaging
VK_DRIVER_FILES=$PWD/build/kosmickrisp/icd RENDER_SERVER_EXEC_PATH=$PWD/build/virgl/libexec/virgl_render_server \
  scripts/lab-vm.sh start --vulkan
```

(Run it with a checkout's render server, as above: an app's own is signed with the hardened runtime, which refuses a
driver that was signed by no one it trusts. `scripts/lab-vm.sh` picks the built driver by itself.) The folder, not the
manifest inside it, is what has to be named: the render server's sandbox lets it read that folder.
`patches/mesa-kosmickrisp/tests/run.sh` checks the driver on the Mac without a guest. See
[gl-on-angle.md](gl-on-angle.md) for what it gives a guest.

It does not make OpenGL newer, and there is no Vulkan for Windows guests, which have no driver for this adapter.
Details and what has not been checked are in [docs/vulkan-plan.md](vulkan-plan.md).

`--stealth` leaves the adapter out, and with it 3D. `--stealth --gpu` (with `NOTVM_3D=1`) asks for both: everything else
stays hidden, the adapter shows as virtio-gpu (PCI 1af4:1050, which cannot be changed), and `notvm` prints a line saying
so. See [what a guest still sees](stealth.md#stealth-with-3d).

The graphics device's name comes from the guest's own driver, so the Mac cannot change it. The guest can, with Mesa's
overrides, for example in its `/etc/environment`:

```sh
force_vk_devicename="Apple M3 Max"
force_gl_renderer="Apple M3 Max"
force_gl_vendor="Apple"
```

That changes only the names programs show. The driver is still Venus or virgl, and the adapter is still virtio-gpu.

`--monitors <n>` (1 to 4, with `--gpu`; 1 if not given) gives the adapter that many monitors, each of the size of
`--screen` and with a name and serial number of its own. Linux desktops find them and arrange them as they do real
ones. A suspended machine resumes only with the number it had, and with several not in 1.1.0 or older, which say that
another version wrote the file and leave it. Not tried with Windows, which has no driver for the adapter.

With `--window` each monitor has a window of its own, titled with its number from the second on. `notvm ctl` takes
`--monitor <n>` (0, the first, if not given; 1 is the second) with `resize`, `move`, `click`, `doubleclick`,
`rightclick`, `record` and `screenshot`, and the places are then pixels of that monitor. A machine makes one
recording at a time, of one monitor. `--screenshot` and copying with
the keyboard take the first, and the focused window's.

- **The pointer** (`ctl click` and the windows' mouse) is one tablet over the guest's whole desktop, and the host is
  not told where the guest has put its monitors. Where they all show parts of one picture, as under X, the parts say
  it, and the pointer stays right however they are arranged in the guest. Otherwise (a Wayland compositor) they are
  taken to be side by side, the first on the left, tops level, which is wrong if they are arranged another way; only
  X has been tried. `--pointer mouse` is always right, with the mouse captured in one window.
- **The keyboard** is the machine's in any of its windows, and the pointer goes from one into another without a click.
- **Full screen** (Control+Command+F) fills the display the window is on, so with a display for each window each monitor
  can have its own. `--fullscreen` does that at the start for as many as the Mac has displays.
- **Immersive mode** is the first monitor's alone, and holds the pointer on its display.
- Closing any window asks the machine to shut down, as closing the only one does.

`--dpi <n>` sets the dots per inch the screen says it has (110 if not given). The app gives 220 on a Retina display,
for which a desktop such as KDE enlarges what it draws, chosen when it first sees the screen.

With `--gpu` and `--window` the screen says it runs at the rate of the Mac's screen that the window is on, from 50 to
120 Hz: 120 on a ProMotion display, 60 on most others, and it changes when the window moves between them. Without a
window it says 60, or 120 with 3D. `--refresh <Hz>` (50 to 120) sets it for good. Without 3D the guest draws with its
CPU, so a moving picture at 120 Hz takes it more work than at 60, and it may not keep up; `--refresh 60` goes back. A
picture that stands still costs no more.

Linux with `--gpu` is offered a new resolution as its window is resized (or on `ctl resize`), between 640×480 and 3840×2400.
The desktop has to take it: KDE Plasma does, a plain Openbox session stayed as it was although `ctl resize` answered `ok`.
Elsewhere the picture is scaled to the window.

A machine's window opens where it was left, with a size and a place for each monitor of the Mac's (and for each of the
machine's windows) and the choice of fitted, 100% or
200%, kept in `<disk>.window`. Another `--screen` puts the window back to that size. Two monitors of the same model
have a place each. Not yet tried on real monitors.

## Network

The run scripts forward port 2222 on your Mac to SSH in the guest, so `ssh -p 2222 alarm@127.0.0.1`, `scp -P 2222` and
editors' remote-SSH modes work (`--forward <host port>:<guest port>` does the same for any TCP port). The port only
listens on your Mac's loopback address. The guest still has the distribution's default passwords: change them.

`notvm ctl <disk> address` says which IPv4 address DHCP has given the guest, as `address 10.0.2.15 nat joined=12`: the
last word is the seconds from this start to the first answer, and is left out after a resume. `status` says it too.
It is `address none` for a guest that has not asked (a fixed address, or one just resumed that has not asked again),
that asks with another MAC address than its adapter's, or whose lease has run out.

`--pcap traffic.pcap` records everything the guest sends and receives, for Wireshark or `tcpdump -r`. A capture that
already exists is added to. Packets the guest left for its network card to finish show wrong checksums there. The
file holds whatever the guest sent, passwords of unencrypted services included.

The guest also has IPv6. The gateway advertises `fd00:a::/64`, from which the guest makes its own address, and is
`fd00:a::2` (and the link-local address of its MAC), which answers pings and passes name lookups to the Mac's resolver.
With `--stealth` the network is instead a unique local one drawn for each machine, with the gateway at its `::1`.
TCP and UDP to IPv6 addresses go out through the Mac, if the Mac has IPv6; if not, connections are refused at once.
Over IPv6 the guest cannot reach the Mac itself: not its loopback (`::1`, `::ffff:127.0.0.1`), its link-local
addresses, any other address the Mac has (its addresses on your network included), or anything at `fd00:a::2` but
names. Over IPv4 the same holds (loopback, `0.x.x.x`, link-local and the Mac's own addresses are out of reach), and
`10.0.2.2` reaches only the folder, helper and printing services it serves, and the Mac's loopback ports named with
`--host-port <port>` (repeat it for more), so a server on your Mac is at `10.0.2.2:<port>` only when you say so. Since the address is a private one, programs still
prefer IPv4 for addresses on the internet; `curl -6` and the like use IPv6.

### Host-only

`--host-only` makes a network with nothing beyond your Mac. No TCP, UDP or ping goes anywhere out in the world or on
your local network, over IPv4 or IPv6, and no names are looked up: the Mac's resolver is not asked, since a name
question is a way out. The guest is given an address but no default route and no name server. What it still has:

- the Mac's loopback ports you name with `--host-port`, at `10.0.2.2` (none otherwise, as on the usual network);
- the shared folder, helper and printing, if asked for;
- ports forwarded into it with `--forward`.

It covers notvm's own network adapter only: a USB network or Wi-Fi stick handed to the guest with `--usb` is the
guest's own. A program on the Mac that you let the guest reach can pass things on; that is up to that program. macOS
machines do not have this. Tried with a Debian 13 guest, which could not get out even after it was given a default
route by hand.

### On your network (bridged)

`--bridge <interface>` puts the guest on your Mac's own network, as another machine on it: it asks your router for its
own address by DHCP, and the other machines on the network can reach it there (and it them), instead of sitting behind
notvm's NAT. `<interface>` is the Mac's, such as `en0` (`networksetup -listallhardwareports` lists them; Wi-Fi is
usually `en0` on a laptop). It uses Apple's vmnet.framework in its bridged mode, which notvm loads when it is asked
for.

**vmnet only starts for root, or for a program with Apple's restricted entitlement `com.apple.vm.networking`.** notvm
is signed without that entitlement (Apple has to grant it), so run it with `sudo`:

```sh
sudo notvm … --disk debian.img --bridge en0
```

Without that, notvm stops at once and says so, for instance:

```
notvm: --bridge en0: vmnet refused to start a bridge on en0 (status 1001). Bridged mode needs root or the entitlement
com.apple.vm.networking, and notvm has been signed without that entitlement (Apple has to grant it) and is not running
as root. Run it with sudo: sudo notvm … --bridge en0
```

**Root is kept to a small process.** Started with `sudo` (and `SUDO_UID` set, as `sudo` does), `notvm` starts a
second `notvm` as root (`notvm __bridge-relay`, internal) which does nothing but vmnet: it starts the interface and
passes Ethernet frames over a socketpair, a length in front of each, and ends when the socket closes. The process you
started waits for it to say that vmnet started, then **gives root up** (`initgroups`, `setgid`, `setuid` to the user
that ran `sudo`, checked afterwards: the ids are the user's and `setuid(0)` fails) before it opens the disk or starts
the machine. The machine's process, the disk's side files (`.nvram`, `.tpm`, `.suspend`, the control socket) and
`notvm ctl <disk> …` are therefore the user's, not root's, and an escape from the guest is the user's, not root's:
only the relay is root, and the only thing in it that comes from the guest is a frame no longer than vmnet's packet
size, handed to vmnet. Nothing here relies on a vmnet interface working after its process has given up root (Apple
does not say, and it was not found out), which is why vmnet stays in the process that never gives it up. The relay is
not sandboxed. A `sudo` without `SUDO_UID` (a real root login) cannot drop anything: it says so and the whole machine
stays root, as before. A build that holds the entitlement and is not run with `sudo` uses vmnet in the machine's process,
as before. The sandbox is left off for `--bridge` (`--sandbox` turns it on, which has not been tried with vmnet).
Files an earlier `sudo` run made as root may need a `chown` back to you.

What is not there, and is refused with a reason when asked for together with `--bridge`: `--forward`, `--host-port`,
`--web-share`, `--helper` and `--printing` (all of them are served at the NAT's gateway address, which a bridged
guest does not have: use the guest's address on your network, and the network's own file sharing and printers),
`--host-only`, `--vm-network` (a network in place of the usual one, too), `--no-net`, and `--stealth` (whose network
is a router and a LAN the NAT makes up; a bridged guest meets the real ones). `ctl … forward` says the same. What
goes with it: `--net-down` and `--net-up` (frames over the speed are dropped, which TCP in the guest slows down for),
`--pcap` (every frame, in both directions), `--nic intel`, `--nic virtio` and `--nic usb`, `ctl … replug` (the guest asks
the router again; not the USB card), and suspend and resume (after a resume the cable is replugged as after the Mac's sleep, so the
guest asks for its address again; the vmnet interface is a new one).

**Addresses.** The guest has its own MAC, made from its disk's path (the same every time for a disk; `--mac`,
`--profile` or an identity give another), and the router leases it an address as to any other machine. vmnet's bridge
to **Wi-Fi** is limited to the one MAC address the Mac has on the access point (not checked here), so on Wi-Fi the guest's frames leave with
the Mac's address and its own MAC is seen only inside the Mac: the router may list the guest under the Mac's MAC,
and its lease may depend on how the router tells clients apart (by the MAC in the DHCP request, or by the one on the
wire). On an **Ethernet** interface (a dock, a USB adapter) the guest's own MAC is on the wire. notvm asks vmnet not to
allocate an address of its own for the guest and prints the one vmnet reports (`MAC reported …`) and the guest's
(`the guest is on en0 with the MAC …`). Many Wi-Fi networks also refuse a second machine behind one client (guest or
public networks, "client isolation"): the guest gets no lease there, and nothing notvm can do about it. Routers that
hand out one lease per MAC will give a guest on Wi-Fi nothing new if they cannot tell it from the Mac.

The interface name is checked (letters and digits, at most 15 characters, and one the Mac has: the error lists the
ones it has), and one machine has one bridge. **Written, not tried against vmnet**: the pieces that do not need it are
tested (names, refusals, frames through a stand-in for vmnet, the limits and the words for vmnet's refusals, the relay's
protocol both ways with a fake vmnet, a frame over the size ending the relay, the choice of the user to become and the
checks after the drop); what vmnet and a router do with it has not been seen. Without root, the real vmnet was asked (by
a unit test, and through the relay process by hand) and refused with status 1001, which is the message above.

**Needs a `sudo` run (not done here).** The privilege drop itself, vmnet starting in the relay, and frames flowing
through it to a router. To try it, on an Ethernet or Wi-Fi interface that is up, from your own account:

```sh
sudo ./target/release/notvm --kernel … --disk debian.img --bridge en0
# in another terminal, while it runs: the machine's process is yours, only the relay is root
ps -o user,pid,command -ax | grep -E 'notvm( |$)|__bridge-relay'
```

Expect the line `notvm: root is given up: vmnet runs in a process of its own, and the machine runs as <you>`, the
`notvm __bridge-relay` process owned by `root`, every other `notvm` process owned by you, and the guest getting an
address from your router (`scripts/lab-vm.sh start --bridge en0` shows it).

### Between machines

In the app, a machine's Network tab has **Reaches** for this and for `--host-only`; the machines set to private meet in
the `lan` folder of the app's library. `--bridge` needs `sudo`, so under Advanced there the app only copies the command.

`--vm-network <directory>` puts a machine's adapter on a network with the other machines started with the same
directory, in place of the usual network: no internet, no Mac, no port forwards. It cannot go with the options of the
usual network. Nothing hands out addresses, so give the guests static ones (`ip addr add 192.168.50.1/24 dev <if>`,
`.2` on the other), or use the link-local ones systems make for themselves.

```sh
notvm … --disk one.img --vm-network ~/.notvm-lan
notvm … --disk two.img --vm-network ~/.notvm-lan
```

There is no switch program to run: each machine has a socket in the directory and sends to the others. The directory is
made if it is not there, and must be yours and closed to everyone else. Frames are at most 1518 bytes (no jumbo
frames), and are dropped when a machine does not keep up. Each machine gets a network address made from its disk's path
unless `--mac`, `--profile` or an identity of its own (a machine made now has one, as does any with `--stealth`) gives it one.
Tried between two Debian 13 guests: ping, TCP and UDP, over IPv4 and IPv6 link-local addresses.

## Processors

`--cpus <n>` gives the machine that many, from 1 (the default) to the most the Mac's hypervisor gives one machine
(64 on an M3 Max), which may be more than the Mac has cores. The app stops at the Mac's cores.

## Network and CPU limits, cores and battery

`--net-down` and `--net-up` hold the machine's network to a speed in megabits a second, and `--no-net` unplugs it.
`--background` runs the machine at low priority, mostly on the Mac's efficiency cores, so the Mac stays responsive.

`--cores efficiency|performance|any` picks the Mac's cores the machine runs on, by the quality-of-service class of its
threads. `efficiency` keeps the guest's processors on the efficiency cores alone (the background class) and puts the
device threads at the utility class, which prefers them: slower, and easier on the battery. `performance` puts both at
the user-interactive class. `any`, the default, is as before: the processors at the user-interactive class (utility
with `--background`) and the device threads left to macOS. `--battery-saver` behaves as `--cores efficiency` while
the Mac runs on its battery and as the `--cores` given otherwise; it asks IOKit for the power source every 30 seconds,
and says so on the console when it switches. `notvm ctl <disk> pressure on|off` does the same for a Mac that is hot
or in Low Power Mode, with or without `--battery-saver`: the app sends it while Settings, "Ease machines off when the
Mac is hot or in Low Power Mode", is on. The device threads are those of the Intel network card, USB devices
handed over from the Mac, the shared folder and the GPU; the network's own threads are left to macOS.
In the app these are under Performance and Network.

## Disk images

A disk is a raw file, or a `.ndisk`: notvm's own copy-on-write format, which holds only what was written and can sit
on top of another disk without changing it.

```sh
./target/release/notvm img create work.ndisk --backing base.img
```

A raw file that is shorter than the drive the machine sees (`disk_bytes` of its profile, 500 GB by itself) is made as
long as the drive when the machine first writes to it. That takes no room: the new part is a hole. It is done only on
APFS. Another file system may set aside all of it at a write near the end, so keep large disks on an APFS drive.

`work.ndisk` starts as `base.img` and keeps its own changes, so several machines can share one installation.
`img convert` turns a disk from one format into the other, and `img info` describes it. The disk underneath must not
be written to afterwards (running it counts); notvm refuses to open an image whose base has changed.

A `.ndisk` is at most 2 TiB. Its table of clusters (128 KiB for every GiB) is read into memory whole when the image
is opened, not allocated as it is used, so a larger limit would cost a machine gigabytes of memory before it starts. For that reason an image that claims
a disk of more than 128 GiB must be as long as its table (the files `img create` makes are, sparsely); a short file
with such a header is refused before anything is allocated.

An image names the disk underneath it by a name beside itself or in a folder beside it (`img create` writes that when
the base is there). A name that climbs out of the image's folder (`..`) is refused, and so is a whole path, with one
narrow exception: the app keeps its machines' disks in its library folder (`~/Library/Application Support/notvm`),
and an image there may name a disk-like file (`.img`, `.raw`, `.ndisk`) in that folder by its whole path. Both files
must really be inside the library (links out of it are not followed). Elsewhere, `img create --backing` and the copies
`snapshot` makes refuse a base that is not beside the new image, and an older image with a whole path in its header
will not open: copy the base next to it, or `img convert` the image to a flat disk. This is because a `.ndisk` from
someone else could otherwise name any file of the Mac as its lower layer, and the guest would read that file as disk
contents. Only a file whose size and time of last change are exactly the ones the image recorded is accepted, which
is a further hurdle, not a protection.

`--second-disk <raw or .ndisk image>` adds a second NVMe drive, of the same make as the first with a neighbouring
serial number, as a laptop with two M.2 slots has. Its size is the image's (make one with `img create … --size <GB>`),
and it is always written to, so it cannot go with `--disposable`.

`img grow <disk> <GB>` makes a raw or `.ndisk` disk bigger while no machine uses it or is suspended on it (the app's
machine settings do the same). Then let the system inside use the room, for example with `growpart` and `resize2fs` on Linux, or Disk
Management on Windows.

### Flushes

The guest's NVMe drive says it has a write cache, so a system asks it to flush whenever something must last (a
journal's commit, an `fsync`). notvm answers a flush only once everything written before it was asked for has reached
the Mac's drive, with a barrier (`F_BARRIERFSYNC`, or a full sync on a filesystem without barriers), which for a
`.ndisk` or an encrypted disk also writes out its table after the data. Flushes that arrive together share one: a
barrier already under way may have begun before some of their writes, so they wait for the next, and that one answers
all of them. A flush waits for the writes sent before it, not for earlier flushes. In a test of 128 flushes from 16
threads at once, that was 16 barriers in place of 128 and about a sixth of the time.

### Encrypted disks

```sh
./target/release/notvm img create --encrypt work.nenc --size 64
./target/release/notvm img import disk.img work.nenc     # an encrypted copy; disk.img stays
./target/release/notvm img passwd work.nenc
```

A `.nenc` disk is encrypted with AES-256-XTS under a password, which is asked for on the terminal (or comes from
`--password-stdin` or `--password-keychain <account>`). The UEFI variables, TPM state and suspended memory beside it
are encrypted and authenticated with it. [docs/encryption.md](encryption.md) has the design and what is not
protected.

### Disks from other programs

```sh
./target/release/notvm img import ubuntu.qcow2 ubuntu.img      # or a new .ndisk
./target/release/notvm img import appliance.vmdk appliance.ndisk
```

`img import` copies the disk in another program's image into a new raw or `.ndisk` disk; the original is not changed
and nothing runs on it. It goes by what the file holds, so a qcow2 cloud image called `.img` is read as one.
(`img convert` goes by the name alone, and does the same for names that end in `.qcow2`, `.vmdk`, `.vdi`, `.vhd` or
`.vhdx`.) In the app, give the file to Use an Existing Disk, drop it on the window, or choose it as the image of a new
machine: the app copies it to a disk of its own first.

Such an image is never attached as it is: `--disk`, `--second-disk`, `--usb-image` (and the app's second disk) turn down
a file that holds a qcow2, VMDK, VDI, VHD or VHDX image, whatever it is called, because a machine writing to it as a
raw disk would destroy it. So does `img grow`. For all but a fixed VHD this goes by the first bytes of the file, so a disk
that a guest itself formatted as one of these is turned down too.

A fixed VHD is the disk followed by a footer of 512 bytes, so it is known by that footer: its mark, its checksum, the
kind "fixed", and a size that is exactly that of the file before it. `notvm` turns it down as a raw disk only if no
machine has run from it: one that has variables, a TPM state, snapshots or a suspended state beside it, or variables
in the file that `--nvram` names, starts as it did before. An `.identity` alone does not count, as a new disk has one before it has run. A `--second-disk` and a
`--usb-image` have nothing of their own beside them, so they go by the first disk: once that has run, one that ends
like a fixed VHD is used as a raw disk, and a line says so. Without `--firmware`, and for the first disk with
`--disposable`, nothing would be left to show a run, so the line is printed and the machine starts.

A raw disk that is imported with `img import` although it ends in such a footer brings its variables, TPM state and
identity with it, as any raw disk does.

| Read | Not read |
| --- | --- |
| qcow2 versions 2 and 3, compressed with zlib or zstd or not, with subclusters or not, with the data in a file of its own or not; with internal snapshots, the current state only; on top of a backing file (qcow2, VMDK, or one said to be raw) | encryption, qcow version 1, a backing file in another format (qed, vpc, ...) |
| VMDK: monolithicSparse, streamOptimized (the one inside an `.ova`, once unpacked with `tar -x`), flat, and split into parts; a snapshot's delta on top of its parent VMDK (in the descriptor or embedded); ESXi's COWD (`VMFSSPARSE`), chosen by its `.vmdk` descriptor | ESXi's SE sparse, raw device mappings, encryption |
| VHD: fixed, dynamic, and differencing over its parent | |
| VHDX: fixed, dynamic, and differencing over its parent | one that was not closed cleanly (its log is not replayed); one with sectors of 4096 bytes |
| VDI: dynamic and fixed | a snapshot's VDI (its parent is only known to VirtualBox) |
| raw (`.img`, `.raw`) | |

For what is not read, `qemu-img convert` (not part of notvm) makes a plain qcow2 or raw file that is. A split VMDK is
chosen by the small `.vmdk` that lists the parts, which have to be `.vmdk` files in the same folder. The copy stops if
it would leave less than 1 GiB free.

**Images that sit on others.** A qcow2 image with a backing file, a VMDK snapshot, and a differencing VHD or VHDX hold only what changed; the rest
is in the image under them. `img import` opens the whole chain and writes one flat disk, so the result does not need
the others. Choose the top image (the newest). The images under it have to be where the top one names them, and only
there: in the folder of the image you chose, or in a folder below it, by a relative name (`base.qcow2`,
`bases/ubuntu.qcow2`; the same goes for the file a qcow2 image keeps its data in, and a differencing VHD or VHDX must
find its parent with the id it was made on, and also looks for it beside itself under the parent\'s own file name). A name that goes up with `..`, begins at the root of the disk, is a link (or goes through a
folder that is a link to somewhere else), or is a protocol or device (`nbd://`, `json:`, `file:`) is turned down,
and the error names it; copy the images together into one folder, or join them with `qemu-img convert` first. A chain
that comes back to an image it already read, or is more than 16 images long, is turned down. A qcow2 image says in its
header which format its backing file is in: `qcow2`, `vmdk` and `raw` are read, and when it does not say, the file
must be a qcow2 or VMDK (a raw disk is never guessed at). A VMDK snapshot must find its parent with the content id
(`CID`) that the snapshot was made of, as VMware requires: a parent that was changed since is turned down, because
what it would read never existed. The images under it are held open, and not written, until the copy is done.

`img import` and `img info` name each other file they read. `img needs <image>` prints those names, each ended by a NUL byte, and
reads nothing into a disk; `img import --alone` turns down an image that would read any. The app asks before it lets
another file be read, and reads none for a disk that a machine lists or that is in its own folder of disks.

The zstd decoder is part of notvm (about 600 lines of Rust, no library). It does not use dictionaries, which a qcow2
image has no place to name.

These readers were written from the formats' descriptions. What they were tried on, as exactly as it can be said:

- **zstd**: the decoder was checked against output of the real `zstd` 1.6.0 program, which is built on the library
  qemu uses: 13 frames in the source tree (all kinds of blocks, literals and tables, with and without checksums), and
  100 frames of real files (programs, a word list) at 10 settings each, from `--fast` to `--ultra -22`, all of which
  came back byte for byte. The qcow2 images around such frames were **built by hand**.
- **zlib** clusters and VMDK's compressed grains: against Python's zlib (as before).
- **Backing files and VMDK parents**: **only against images built by hand** by the tests, following the formats'
  descriptions: chains of up to 17 images, loops, names that leave the folder, links, wrong and missing formats, and
  parents that were damaged. Of these, one chain has also been read as qemu made it (below), and so has one VMDK
  snapshot on its parent.
- Of whole files made by other programs: Debian's compressed qcow2 cloud image (booted to its login prompt), and
  images of a 1 GB ext4 disk written by `qemu-img` 10.0.13, whose imports had the SHA-256 of the original: qcow2 plain,
  with zlib and with zstd, a chain of three qcow2 files, and VMDK monolithicSparse and streamOptimized. VMDK
  monolithicFlat, twoGbMaxExtentSparse and twoGbMaxExtentFlat, and the snapshot, were tried with a 3 GB raw image, not
  that disk. None from VMware. VirtualBox 7.1.10 (`vbox-img`) wrote the images the tests keep: VDI and VHD, each fixed
  and dynamic, and VMDK monolithicSparse and streamOptimized.
- **qcow2 subclusters and external data files, COWD, VHDX, and differencing VHD and VHDX**: **only against images built
  byte by byte** by the tests, from the published formats.

Check that an imported system starts before you delete the original. A system installed for an Intel or AMD computer
does not start on an Apple silicon Mac, whatever its format; one set up for another hypervisor's devices may need
drivers.

## Memory

With `--balloon`, memory that Linux frees goes back to the Mac a couple of seconds later (in a test, a machine that
had freed 1.9 GB went from 2.5 GB of the Mac's memory to 0.6 GB). Windows has no driver for this. It is a virtio
device, so software in the machine can tell; leave it off if that matters.

Activity Monitor can show up to twice the machine's memory, because macOS counts a page once for the guest and once more
for notvm when both have used it, as with what is read from a disk; the app and `notvm ctl disk.img memory` count it once.
What the guest has used stays taken until the machine is shut down, unless "Give unused memory back to the Mac" (`--balloon`,
off by default) is on: then what Linux frees goes back, but not what it keeps as its file cache.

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

A machine calls itself a ThinkPad X1 Carbon. In the app, on the Hardware tab, it can be a Dell XPS 15, HP EliteBook 840,
ASUS Zenbook 14 or Framework Laptop 13 instead, and the maker, model, serial numbers, processor, memory maker, disk
and MAC address can each be typed. On the command line, the same is `--profile <file>`, a file of `key = "value"`
lines.

Three laptops with an Arm processor (Surface Laptop 7, ThinkPad T14s Gen 6, Dell XPS 13 9345) are offered too, in the
app and as `preset = "<id>"` in a `--profile` file (ids in [stealth.md](stealth.md#arm-laptop-profiles)). They set more
than names: the processor's name, the battery, the OEM ID of the ACPI tables, serial numbers in the maker's shape, and,
where nothing was asked, the machine's `--cpus` and `--mem` (the laptop's own, cut to what the Mac has).
`--midr profile` makes the guest's `MIDR_EL1` the laptop's Qualcomm Oryon one in place of Apple's (`--midr apple` is
the default); the app does that for Linux machines and, for Windows, only if told. The feature registers, caches and
counter stay the Mac's, which [stealth.md](stealth.md#what-stays-apples-whatever-the-profile-says) lists.

The GPU is named by the drivers inside a Linux machine, which put their own words around whatever the Mac says:
`virgl (…)` for OpenGL and `Virtio-GPU Venus (…)` for Vulkan. Nothing the Mac sends removes them, so the app copies a
command to run once in the machine that sets the name those drivers report, to the Mac's chip or any other name you
pick. It changes the name only, not what the GPU can do, and a tool that lists PCI devices (`lspci`) still shows a
virtio GPU.

## Starting at another date

```sh
./target/release/notvm --firmware edk2.fd --disk work.img --clock 2019-03-01T09:30:00Z --block-ntp
```

`--clock <date>` sets the machine's hardware clock (the PL031, which the firmware's `GetTime` reads too) to an RFC 3339
date and time, such as `2019-03-01T09:30:00Z` or `2019-03-01T10:30:00+01:00`, or a date alone, which is midnight UTC.
It can be from 1970 to early 2106. The clock counts on from there (`--clock-run running`, the default) or stays at that
moment however long the machine runs (`--clock-run frozen`): every start then sees the same time, and the guest's own
clock still runs on from it once it has read it. With `--local-clock` the date is shown in the Mac's time zone.

The clock starts at the date each time the machine is started; a machine resumed from a suspend carries on with the
clock it was suspended with, frozen or not, whatever the command line says. The firmware's release date in its SMBIOS
tables is moved to some months before the date when it would otherwise be later, as no laptop has a firmware from the
future. What else the machine holds (the files on its disk, the NVMe drive's hours of use) is as it was.

A guest sets its clock over the network as soon as it can, which undoes all of this. `--block-ntp` makes the NAT drop
what the guest sends to time servers, to any address: NTP and NTS time (UDP 123), NTS key exchange (TCP 4460), the
Time Protocol of `rdate` (37), Daytime (13) and Roughtime (UDP 2002). notvm warns when `--clock` is given without it.
It does not stop every way of learning the date: the `Date` of any web server's answer (`htpdate`, `tlsdate`, Windows'
secure time seeding from TLS), a time server on another port, or an app that asks its own server can still put the
clock right, so turn the guest's time sync off too. `--block-ntp` cannot go with `--bridge` or `--vm-network`, whose
traffic does not pass the NAT; `--host-only` already reaches no time server. In the app it is **Start at date**, under
For developers in a machine's settings, which turns on the blocking with it.

## Other options

| Option | What it does |
| --- | --- |
| `--disk <image>` | the machine's disk, raw or `.ndisk` |
| `--cmdline <str>` | the kernel command line, with `--kernel` |
| `--mac <aa:bb:cc:dd:ee:ff>` | the network card's address |
| `--local-clock` | the hardware clock shows the Mac's local time rather than UTC |
| `--no-serial-console` | the firmware tables name no serial console, so systems put theirs on the screen |
| `--fullscreen` | open the window full screen |
| `--screenshot <file.png>` | write a picture of the screen to the file every second, and on exit |
| `--immersive` | open the window in [immersive mode](immersive.md) |
| `--immersive-display <name>` | the display immersive mode fills, by its name in System Settings |
| `--shortcuts <list>` | the keys of immersive mode, pausing and shutting down ([how to write them](immersive.md)) |
| `--web-share <folder>`, `--web-share-ro <folder>` | serve a folder over WebDAV, for a system with no virtiofs; the second is read-only ([more](stealth.md#shared-folders-on-any-system)) |
| `--no-tpm` | no TPM, where there would be one |
| `--no-usb` | no USB controller, so no keyboard or pointer either |
| `--no-usb-display` | with `--stealth`, no USB display adapter |
| `--sandbox`, `--no-sandbox` | put the process that runs the machine in macOS's sandbox, or leave it out; see [sandbox.md](sandbox.md) |

## Clipboard and files

```bash
NOTVM_ARGS="--window --helper" ./scripts/run-uefi.sh
```

Then, once, in the guest's desktop, one line that also keeps it for next time (see [sharing](sharing.md) for what that
adds and how to undo it):

```bash
curl -s http://10.0.2.2:81/linux.sh | sh -s install                              # Linux
```

```powershell
$NotvmMode = 'install'; irm http://10.0.2.2:81/windows.ps1 | iex                 # Windows, in PowerShell
```

To run it just this once, without keeping it: `curl -s http://10.0.2.2:81/linux.sh | sh` (Ctrl-C stops it) or
`irm http://10.0.2.2:81/windows.ps1 | iex` (closing the window stops it). To remove what `install` added, run the same
line with `uninstall` in place of `install`.

While it runs:

- Plain text copied on either side (up to 1 MB) is on the other: at once from the Mac to a Linux guest, which keeps a
  request open until something is copied, and within a second or so the other ways. KDE needs nothing installed;
  other Linux desktops need wl-clipboard, xclip or xsel.
- What a password manager marks as secret (`org.nspasteboard.ConcealedType`, `TransientType` or `AutoGeneratedType`) is
  never handed to the guest. Each time the guest sets the Mac's clipboard it is written to the log, and now and then
  shown as a notification.
- On Linux, pictures copied on either side (up to 32 MB, as PNG) go across too. That needs wl-clipboard (Wayland) or
  xclip (X11) in the guest, even on KDE. Not on Windows yet.
- A file or folder dropped on a running machine's page in the app, sent with `notvm ctl <disk> send <path>`, or
  dropped on the machine's window (not when it is sandboxed) is saved to the guest's Downloads. A folder travels as a zip that the script unpacks (with bsdtar, unzip or Python on Linux); the zip is
  removed from the Mac's temporary folder when the guest has it, and after two hours if it never does.
- A file put into the "To Mac" folder on the guest's desktop is saved to the Mac's Downloads, marked as downloaded. A
  run takes at most 2 GiB and 200 files, and at most 512 MiB in one file ([how to change that](sharing.md#what-it-is-safe-against-and-what-it-is-not)).
- Folders in "To Mac" are not sent; compress them first.
- On Linux, notifications shown in the guest are also shown on the Mac (at most one every two seconds). This needs
  `dbus-monitor`, which desktops come with. Not on Windows.

With `--helper`, anything in the guest can read what the Mac has copied (but not what is marked secret), set the Mac's
clipboard, add files to Downloads and show notifications, script or not; web pages in the guest cannot. The server
takes at most 32 connections and 100 requests a second. `--stealth` machines have another gateway address, which
`notvm` prints. Tried with KDE Plasma on Wayland and Openbox on X11; Windows has not been.

## Printing

```bash
NOTVM_ARGS="--window --printing" ./scripts/run-uefi.sh
```

The machine then has a network printer (IPP) at `ipp://10.0.2.2:631/ipp/print`. By default it is a virtual PDF
printer: each job is saved in `~/Documents/notvm Prints/<machine>/` as `<date and time> <job name>.pdf` (or `.jpg`,
`.png`), with no printer needed. The folder is made 0700 and each file 0600, and a document over 64 MiB is not saved.
It is also at `ipp://10.0.2.2:631/printers/Preview`.

Nothing is opened for you: a document the guest made would go to the Mac's PDF and image code. Add `--print-open`
(the app's **Open printed documents in Preview**, under the printer setting) to have each saved document shown in
Preview, at most one in 5 seconds. Machines saved before this option existed keep printing and saving as they did, and
do not open anything until it is turned on.

To print on paper instead, name a printer of the Mac's, as `lpstat -e` lists it, or `default` for the Mac's own
default printer:

```bash
NOTVM_ARGS="--window --printing --print-on default" ./scripts/run-uefi.sh
```

Each printer of the Mac's is in any case at `ipp://10.0.2.2:631/printers/<name>`. Nothing is installed in the guest
by this. The [helper's](sharing.md) `install` adds the printer for you when the machine runs with `--printing`; to add
it by hand, on Linux, with CUPS:

```bash
sudo lpadmin -p Mac -E -v ipp://10.0.2.2:631/ipp/print -m everywhere
```

On Windows, in an administrator's PowerShell:

```powershell
Add-Printer -IppURL http://10.0.2.2:631/ipp/print
```

or in Settings, **Printers & scanners**, **Add device**, **Add manually**: pick the choice to add by IP address or
host name, choose the IPP device type, and give the same address.

With `--printing`, anything in the guest can print, up to 30 jobs a minute and 500 in one run (past that they are
refused, and the Mac's log says so); web pages in the guest cannot. The printer
takes PDF, JPEG, PNG and PWG raster, and nothing else of the Mac's print system is at that port. Whatever it takes is
checked by its first bytes (`%PDF-`, a JPEG's or a PNG's) before it is saved or reaches `lp`; anything else is refused.
The only words of the guest's on the `lp` command line are the job title (cut down to plain characters, as the value
after `-t`), a printer name the Mac itself lists, and the path of the file; the options come from fixed lists.
`--stealth` machines have another gateway address, which `notvm` prints. A Debian guest has saved a PDF this way; a
Windows guest has not tried it, and nothing has been printed on paper with it. `NOTVM_PREVIEW=0` in notvm's
environment keeps `--print-open` from opening anything.

Without `--printing`, as for any service that listens on the Mac's `localhost`, a program in the guest can still reach
the Mac's own print server through `10.0.2.2:631` by saying it is asking for `localhost`, and can list the Mac's
printers and print on them that way.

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

The guest can make no symbolic link there that is absolute or has `..` in it ("Operation not permitted"): whatever follows
one on the Mac could be led out of the folder. So `npm install` fails there, as in earlier versions, when a package brings
a program of its own, which npm links to from `node_modules/.bin`. `npm install --no-bin-links` does without those links,
or install on the guest's own disk.

**When the Mac and the guest use the folder at the same time:**

- What you move out of the folder on the Mac is no longer shared, also when the guest has it open: reading and writing
  it fail there from then on. Moving something to the Trash is moving it out. Moving it to another place within the
  folder changes nothing for a program in the guest that has it open.
- A file that you delete on the Mac stays usable for a program in the guest that has it open, with three exceptions, where
  that program is told "Stale file handle". The first: the Mac changed the file, and deleted it before the guest used it
  again. The second: a program on the Mac goes on writing to the file after it is deleted. The third: a program on the
  Mac saves by exchanging the file for a temporary one outside the folder. Opening the file by its name again helps where
  there is one.
- The guest keeps the old contents of an open file that you delete or replace on the Mac until it closes it, and a suspend
  has to save them: with more than 256 MB of them it is refused ("close the large deleted files the guest has open in the
  shared folder") until those are closed.
- The guest makes no hard links in the folder (`ln` without `-s` says "Operation not permitted"): with a second name for
  a file it would keep the file when you move it out. Programs that need them fail there: `cp -a` and `tar` with files
  that are hard links of each other, `git clone --local`, and `dpkg` installing into the folder. Do those on the guest's
  own disk. `cargo build` works, but copies the finished program again each time, even if nothing has changed.
  Hard links you make on the Mac work.
- Locks do not reach the other side. A program in the guest that locks a file (`flock`, `fcntl`) keeps out other
  programs in that guest, not those on the Mac, and the other way around. So do not open one database, mailbox or
  document on both sides at once.
- What both sides append to one log file is all kept. A line of the Mac can still land in the middle of one of the
  guest's when both write at the same moment: Linux can send what crosses a 4 KB boundary of the file, by its own count,
  in two parts. Where both write to the same place in a file, the last one wins, as with two programs on one computer.
- Two machines may share one folder, and then the same is true between them: neither sees the other's locks. Each also
  counts `--share-quota` for itself, without what the other writes, until it mounts the folder again.
- A folder on a drive formatted as ExFAT keeps no permissions and has no hard links, and tells less about its files: one
  that the Mac puts in the place of another is not told apart from it, and the guest goes on with it as if it were the
  same. For work on both sides use a folder on the Mac's own disk.
- A path within the folder may be 1023 bytes long, as on the Mac; the guest is told "File name too long" past that.

**Limits on what the guest writes** (a folder shared to be written to; they do nothing for `--share-ro`):

- `--share-file-max <MiB>`: the longest one file may be made, by writing past its end, by `ftruncate` or by
  `fallocate`. **Always on, 1 TiB (1048576 MiB) unless you say another**; `0` means no cap. Without it a guest could
  make a file of any length on the Mac (a sparse file costs nothing until it is filled, and then it can fill the disk);
  growing a file past the cap is refused with "File too large" (EFBIG), and a write whose end would wrap around is too.
  A file that was already longer is not cut, and may be written within.
- `--share-quota <MiB>`: the most the files in the folder may add up to. **No limit unless it is given**, as before.
  The count is the lengths of the files (a sparse file counts in full, so a huge sparse file is refused at once, and a
  file with two names counts for both), taken when the machine starts and when the guest mounts again, and kept as the
  guest writes, truncates, replaces and deletes. A write, `ftruncate` or `fallocate` that would pass it is refused
  whole with "No space left on device" (ENOSPC); nothing of it is written. `df` in the guest shows the room that is left
  of the quota when that is less than the Mac's. Changes the Mac makes to the folder while the guest has it mounted are
  not counted until it mounts again, and a folder of more than 2 million entries is counted as less than it is.

**Always on:** in one run a guest may add a million files, folders and links to a shared folder, less what it removes,
over `--share` and over `--web-share` alike. The next is refused with "Disk quota exceeded" (`--web-share`: "507
Insufficient Storage"), and the Mac's log says so. Without it empty files could be made without end, which a quota of
bytes does not see.

Both limit `--web-share` too: an upload or copy past the quota is answered "507 Insufficient Storage", and a file past
the longest "413 Content Too Large", with nothing of it kept. There the folder is counted when the machine starts and
again before anything is refused. A quota also refuses everything in a folder with more than 2 million entries or
folders more than 128 deep. The app, which shares a folder both ways, passes neither: to use a quota, start the machine
from the command line.

## Nested virtualization

`--nested` gives a Linux guest the hypervisor's level (EL2), so that it has `/dev/kvm` and can run virtual machines of
its own. It needs an Apple M3 or newer and macOS 15 or later, and is off by default.

```sh
./target/release/notvm --nested --firmware artifacts/notvm-efi.fd --disk disk.img
```

- It works with the UEFI firmware and with `--kernel`. The firmware has to be one built since this was added: an older
  one stops at its boot menu, waiting for a timer that does not run at EL2 ([firmware.md](firmware.md#nested-virtualization)).
- The machine cannot be suspended or forked, and `--gdb` cannot be used with it.
- The guest runs KVM in its non-VHE mode, since the processor it sees has no VHE.
- The app does not offer it yet. Its engine can do it for a machine of [hardware revision](stealth.md#the-hardware-revision)
  7 or later; an older machine keeps the older firmware ([firmware.md](firmware.md#two-firmwares)).

Tried on an M3 Max with macOS 26: Debian 13 (kernel 6.12) installed on a disk, started by the firmware and GRUB, also
with Secure Boot, with a 2D desktop, with `--stealth` and with 12 processors, and restarted from inside. In it QEMU
10.0 with KVM ran a second whole Debian 13 with 4 processors, disk and network, which reached its login in 12 to 14
seconds, had the same 26,440 files by checksum as the machine around it, and shut itself down. `tests/nested_uefi.sh`
repeats the start, a small guest inside and the restart with the [lab machine](lab-vm.md).

How fast, measured in turns on a busy Mac, so only roughly:

- The machine itself (five starts each way, medians): four parallel compressions and reading 4 GB from its disk take as
  long with `--nested` as without. Work that switches programs all the time is slower: starting a process 0.56 instead
  of 0.30 ms, a byte to another program and back 92 instead of 56 µs.
- The machine inside, against the one around it: plain computing about 10% slower, starting a process 0.35 instead of
  0.22 ms, a byte there and back 117 instead of about 45 µs, writing 1.5 GB to its disk about twice as long.
- The guest's own split of processor time into user and system is wrong with `--nested`: most is shown as system.

Not tried: other systems than Debian around or inside, Windows with Hyper-V, 3D, more than one machine inside, a guest
inside with UEFI firmware of its own, passing devices on to it, days of use, and another Mac than this one.

## Suspend and resume

`notvm ctl <disk> suspend`, or **Suspend** in the app, saves the running machine to `<disk>.suspend` and ends it.
The next start carries on where it was, with programs and windows open. The file holds the guest's memory, so it is as
private as that memory and only your user can read it. It is used once, and removed before the guest runs again.

It needs the same processors, memory and devices, and a disk nobody has written to since; `--discard-state` starts
afresh instead. 3D acceleration, shared folders, the camera and USB drives all carry over, with these limits:

- A real USB device handed through cannot be saved: on resume the guest sees it unplugged and plugged in again.
  Eject a real drive in the guest before suspending.
- Quit programs that use Vulkan first. Suspend says so if one is running, and the machine goes on. With none
  running, a machine with Vulkan on suspends and resumes, and Vulkan programs started afterwards work.
  Under X the desktop can keep the last picture of a Vulkan program that has ended. Suspend then says that instead;
  after two other programs had drawn (`glxgears` and `xrefresh`) it worked again.
- The pictures the guest's programs have on the Mac's GPU are saved too, a quarter of the Mac's memory and 4 GiB at the most. Past that suspend says
  so, and the machine goes on.
- A machine on an [encrypted disk](#encrypted-disks) is saved encrypted. One with an encrypted second disk and a
  first disk that is not cannot be suspended: the file would hold that disk's secrets in the clear.
- Disposable machines cannot be suspended. Open network connections may not survive.
- The guest's clock does not count the time it was suspended: it is that far behind until the guest sets it again,
  from the network (the Intel card is replugged after a resume, as after the Mac's sleep) or with the
  [helper script's `clock` mode](sharing.md#the-clock-linux).
  Until then, a build whose sources are on the guest's own disk and whose results go to a shared folder can miss a
  change and leave the old program, without a message. [Set the clock](sharing.md#the-clock-linux) first, then `touch`
  the files you changed since the resume, and build again.
- A machine started with `--nested` cannot be suspended.

## Muting

`notvm ctl <disk> mute on` silences a running machine on the Mac, and `mute off` lets it be heard again. The guest is
not told and goes on playing, the sound fades over 10 ms so that nothing clicks, and a recording with `--sound` keeps
it. About 50 ms already on its way out is still heard. `notvm ctl <disk> status` says `muted yes` or `muted no` on a
second line. A restart inside the guest keeps it. It is not saved: a machine carried on from a suspend or made by a
fork starts unmuted.

In the app it is **Mute**, in a running machine's More menu.

`notvm ctl <disk> volume 40` sets how loud a running machine is on the Mac, from 0 (silent) to 100 (as it plays), and
`volume` alone says what it is. It changes neither the volume set inside the machine nor the Mac's own, the guest is
not told, the change fades in as muting does, and a recording with `--sound` keeps the full level. A restart inside
the guest keeps it; a machine carried on from a suspend or made by a fork starts at 100, and the app sets its own
remembered volume again.

## On battery, or on power

`notvm ctl <disk> unplugged on` tells the guest that its power adapter is out and its battery is discharging, at the
charge the Mac's has, and `unplugged off` goes back to what the Mac does. On a Mac with no battery it changes nothing.
`unplugged` on its own says which it is, and the app has **Pretend to Be Unplugged** in a running machine's More menu.
A guest with hardware revision 3 is told within two seconds, and of a real cable within about ten; an older one sees it
the next time it looks. A machine that starts again starts plugged in as the Mac is.

## Volume, brightness and microphone keys

A machine with hardware revision 6 has a keyboard with media keys, on a second USB interface, so a guest needs no
driver for them. In immersive mode, once macOS lets notvm take the keyboard (Accessibility), the Mac's volume and
brightness keys go to the machine, and its dictation key, which has a microphone on it, mutes the machine's
microphone. Outside immersive mode, and for a machine with older hardware, the Mac keeps them. `ctl key` presses them
too: `volumeup`, `volumedown`, `volumemute`, `brightnessup`, `brightnessdown` and `micmute`. A guest has no screen
backlight of its own, so what the brightness keys do is up to its desktop.

## Recording the screen

```sh
./target/release/notvm ctl disk.img record demo.mp4       # until "record stop"
./target/release/notvm ctl disk.img record demo.mp4 30    # for 30 seconds
./target/release/notvm ctl disk.img record demo.mp4 --sound   # with what the guest plays
./target/release/notvm ctl disk.img record stop
```

H.264 video in a QuickTime container, named `.mp4`, at up to 30 pictures a second. With `--sound` it has a second track, AAC at 48 kHz stereo, of what the
guest plays through its sound card, placed by when the card took it from the guest, with silence where nothing plays,
so that it runs as long as the picture. Sound is off unless asked for: a recording made to show a screen should not
take in whatever else the guest happens to play, and a machine with `--no-audio` has none (asking is refused). The
microphone is not in it. It reads the machine's own screen, so it needs no window,
but the machine needs a screen (`--window`, `--screen` or `--gpu`). The pointer is in it only when the guest draws one
with a hardware cursor. The video keeps the size the screen had at the start (at most 4096x2304); a screen that changes
size is scaled into it. An existing file is never written over. While it records, the video is in
`<file>.<number>.part.mp4`; it gets its name when it is stopped, its time is up or the machine ends. If notvm is
killed, that part file is left, and plays up to about a second or two before the end: the app gives it its name, and
from the command line you rename it yourself. Tried on a Debian 13 guest: with 3D and sound for ten minutes,
picture and sound within 20 ms of each other nine times in ten
([benchmarks](benchmarks.md#a-recordings-sound-against-its-picture-27-december-2026)). A change of resolution and a
shutdown while recording were tried with a 2D `--gpu` screen only; a suspend while recording with 3D and sound was not
tried.

## Light sensor and fan noise

`--light-sensor` gives the machine a USB ambient light sensor that reports the Mac's (Linux: `monitor-sensor`, from
iio-sensor-proxy). On a Mac whose sensor cannot be read notvm says so and the guest gets none. It is off unless asked
for, and `--stealth` refuses it. In the app it is "Light sensor" on a machine's Display page, hidden on a Mac without a
sensor. Tried with a Debian 13 guest: `monitor-sensor` found it, before and after a suspend.

`--fan-noise` plays, on the Mac's sound output, the noise of the fan speed the guest is told, which follows how hard the
guest works. At rest it is silent, and `notvm ctl <disk> mute on` silences it too. It is off unless asked for ("Fan
noise" on a machine's Display page).

A machine's windows close like a laptop's lid as it is suspended, and open again as it is resumed. With Reduce Motion
on in System Settings they do not move.

## Game controllers

`--gamepad` gives the machine a USB gamepad: fifteen buttons, a direction pad, two sticks and two triggers. It is off
unless asked for.

With `--window`, it follows the first game controller connected to the Mac that has two sticks (through Apple's
GameController framework), while the machine's window is in front. Without a window, or without a controller, drive it
from the command line:

```sh
./target/release/notvm ctl disk.img gamepad a up lx=-100     # held until the next command
./target/release/notvm ctl disk.img gamepad neutral          # let go
./target/release/notvm ctl disk.img gamepad tap start        # press and release
```

Buttons: `a b x y lb rb lt rt back start guide l3 r3 up down left right`; sticks `lx= ly= rx= ry=` from -100 to 100,
right and up positive; triggers `lt= rt=` from 0 to 100. A, B, X and Y go by where they are as the Mac names them.

That is a plain HID gamepad. Linux and Windows drive it without installing anything, but **games that only speak XInput
(many on Windows) do not see it**, and it has no rumble. A Debian 13 guest reads every button, the direction pad, sticks
and triggers that `ctl gamepad` sets (`/dev/input`).

`--gamepad-kind xinput` gives an XInput pad instead, shown as an Xbox 360's wired controller, which Linux drives with
`xpad` and Windows with its XInput driver. What a game asks of its rumble motors is played by the Mac's controller,
with `--window` and while the window is in front, as one strength (the stronger of the two motors). `ctl gamepad` drives
it in the same way. `--gamepad` alone, or `--gamepad-kind hid`, is the plain one. A suspended machine resumes only with
the kind it was suspended with.

A guest can tell either pad is virtual, so it cannot go with `--stealth`. Not tried with a game, in Windows or with a
real pad; the Mac's side of a controller has only been read from one made in software. In the app it is
**Game controller**, on a machine's Input tab.

## A fingerprint reader (Touch ID)

`--fingerprint` gives the machine a USB fingerprint reader, a Goodix match-on-chip one that Linux's fprintd drives with
the driver it comes with. When the guest asks for a finger, the Mac asks for Touch ID (no password fallback); the guest
learns only whether it matched. Nothing biometric exists on either side. See [fingerprint.md](fingerprint.md) for how it
works, what it cannot do (Windows Hello, several users on one reader) and what has been tried.

```sh
./target/release/notvm --disk disk.img … --fingerprint                  # Touch ID answers
./target/release/notvm --disk disk.img … --fingerprint-ctl-only        # only the command line answers; no prompt
./target/release/notvm ctl disk.img finger match                       # the finger the guest waits for matches
./target/release/notvm ctl disk.img finger nomatch
```

The reader's templates (names only) are kept in `disk.img.fingerprint`. With `--fingerprint` the machine's process is
not sandboxed unless `--sandbox` says so. In the app it is **Fingerprint reader**, on a machine's Input tab.

## USB drives while a machine runs

```sh
./target/release/notvm ctl disk.img attach ~/Downloads/installer.iso   # as plugging a stick in
./target/release/notvm ctl disk.img detach ~/Downloads/installer.iso   # as pulling it out
```

A plain (raw) image becomes a USB stick, an `.iso` a CD drive, as with `--usb-image`. Refused: `.ndisk`, qcow2, VMDK
and VHD files, a file attached already or in use by another machine, this machine's own disks, the disk of a suspended
machine, and more drives than there are free USB ports (a few). Eject the drive in the guest before detaching it, as
with a real one. A drive attached this way is gone after the guest restarts, and is not attached again after a suspend
unless the next start gives it with `--usb-image`. Needs a machine with USB. In the app: **Drives**, on a running
machine's General tab. Tried with a Debian 13 guest (a stick it
formatted and wrote, and a CD); not with Windows.

### A USB stick made of files

```sh
./target/release/notvm ctl disk.img usb-stick ~/Photos notes.pdf     # read-only
./target/release/notvm ctl disk.img usb-stick --writable ~/Photos    # the guest may write; it is all thrown away
./target/release/notvm ctl disk.img usb-stick eject                  # pull out every stick made so
```

For a guest with nothing installed to take files otherwise. notvm writes a disk image holding the files and folders,
FAT32 when every file is under 4 GiB and exFAT when one is not (or a folder holds more names than FAT32 has room for),
with no partition table, and plugs it in as a USB stick. Dropping files on the window of a machine without `--helper`
does the same (with `--helper` they go to Downloads instead, as above), and so does dropping them on the machine's
page in the app, which also uses a stick when the helper script in the guest is not answering. The image is made in the temporary folder,
sparse, and is deleted when the stick is pulled out (`usb-stick eject`) or the machine ends, suspended included; one
left by a machine that was killed is deleted when the next sandboxed machine starts (with `--no-sandbox`, by the next
that makes a stick). Ejecting in the guest does not pull the stick out: use `usb-stick eject`. A machine has few USB
ports, room for three sticks on a Linux machine as the app makes it and two on a Windows one. A writable stick has 10% (at least 64 MiB)
free for the guest; what it writes is lost with the image.

A link inside a folder is followed to a file within what was given; a link that points out of it is refused, as that
file was not given. Links to folders, links to nothing, sockets and Finder's `.DS_Store` are left out. Refused: more
than 256 GiB or 100,000 files and folders, more than the Mac's free space less 1 GiB, names FAT cannot hold
(`"*/:<>?\|`, a dot or space at the end, over 255 characters), two names in a folder that differ only in case, and
more than 64 folders deep. A sandboxed machine makes sticks from `ctl` (the files are given to it then), but refuses
files dropped on its window, as it does for `--helper`.

Tried with macOS's `fsck_msdos -n` and `fsck_exfat -n` on images made by the tests (exFAT with a file past 4 GiB), and
by reading files back out of the images, and in a Debian guest: [what was tried](sharing.md#a-usb-stick-made-of-files).

## Snapshots

With the VM shut down, save its disk and go back to it later. A snapshot is instant and takes space only as the two
drift apart.

```sh
./target/release/notvm snapshot artifacts/arch-uefi.img save before-update
./target/release/notvm snapshot artifacts/arch-uefi.img list              # or tree
./target/release/notvm snapshot artifacts/arch-uefi.img restore before-update
./target/release/notvm snapshot artifacts/arch-uefi.img delete before-update
```

The UEFI variables (`<disk>.nvram`), the TPM state (`<disk>.tpm`), the fingerprint reader's templates
(`<disk>.fingerprint`) and a hidden machine's identity are saved and restored with the disk, so an encrypted Windows
disk still unlocks. Not included: a `--second-disk`, and variables
kept somewhere else with `--nvram`. A snapshot is of a machine that is shut down; to put a running one away, suspend it.
`save` also takes the disk of a suspended machine, without its memory: going back to that snapshot is as after a power
cut.

**Nothing is thrown away unasked.** `restore` first keeps what was there as the snapshot `before-restore` (then
`before-restore-2`, and so on); `--discard-current` skips that. A suspended machine is not restored over, as its memory
belongs to the disk as it is: start it and shut it down, or add `--discard-state`.

**The tree.** Each snapshot remembers the one the disk came from when it was taken. `tree` shows them, and where the
disk is now. Deleting one from the middle hands its children to its parent.

```
fresh-install
  before-update
    (the disk now)
  before-restore
```

**Names and notes.** `snapshot <disk> rename <old> <new>` renames one, with everything kept of it; a rename that is
stopped part way is finished by the next snapshot command. `snapshot <disk> note <name> <text>` writes a line on one,
which `list` shows after the name and a tab; an empty text removes it. Only one command at a time changes a disk's
snapshots. The app's Snapshots tab does both, and shows the tree with its pictures.

### Copies and forks

`notvm snapshot <disk> duplicate <new disk>` makes a second machine like a shut-down one, just as quickly.

`fork` does the same for a suspended machine and takes its memory along, so both carry on from the same moment:

```sh
./target/release/notvm snapshot disk.img fork twin.img                   # of a suspended or shut-down machine
./target/release/notvm ctl disk.img fork twin.img                        # of a running one, which carries on
./target/release/notvm snapshot disk.img fork twin.img --new-identity    # without the memory: boots afresh
```

Start the copy with the same options as the original (processors, memory, screen, devices), or it cannot resume.

- A copy that carries the memory has the **same identity and network address**: the system in that memory already knows
  them. Each machine has its own network by default, so this does not matter; two on one `--vm-network` would clash.
- `--new-identity` leaves the memory behind and gives a machine that has an identity of its own (made now, or with
  `--stealth`) new serial numbers and a new network. The
  disk of a suspended or running machine is then as a power cut would have left it.
- In the app, **Fork…** in a running machine's More menu does it and lists the new machine. Forwarded ports stay with the
  first one.
- The TPM is copied, keys and all.
- A second disk is not copied, and a saved memory does not say whether there was one. Do not give the copy of a
  suspended machine the original's `--second-disk`: what it remembers of that disk goes stale when the other writes.
- A running machine with a second disk, `--nvram`, `--nested`, or a writable USB drive cannot be forked. It is paused
  while its memory is written, as for a suspend. A shared folder is the same folder for both. The fork of a machine on
  an encrypted disk is encrypted too, and opens with the same password.
- Forking a running machine has been tried with Debian 13 guests, without a screen and with one (no window), and with
  a read-only drive attached, which the fork does not have: both carried on. Not with a window, 3D, a shared folder or
  Windows.

To try something and throw it away, add `--disposable`: the VM runs on a copy of the disk that is gone when it
exits. Reboots inside the guest keep the changes. It cannot start while another VM runs on the disk itself.

```sh
NOTVM_ARGS="--window --disposable" ./scripts/run-uefi.sh
```

## Disk space

The disk file only takes the space the guest has written. To give back what the guest has since deleted, run this in
the guest (Debian and Ubuntu already do it weekly):

```sh
systemctl enable --now fstrim.timer   # as root; or once: fstrim -av
```

## Debian, Ubuntu, Fedora and FreeBSD

```sh
./scripts/fetch-distro.py debian && ./scripts/run-distro.sh debian
./scripts/fetch-distro.py ubuntu && ./scripts/run-distro.sh ubuntu
./scripts/fetch-distro.py fedora && ./scripts/run-distro.sh fedora
./scripts/fetch-distro.py freebsd && ./scripts/run-distro.sh freebsd
```

These download the official arm64 cloud or VM images (Debian 13, Ubuntu 26.04, Fedora 45, FreeBSD 15.2), check them
against the published checksums and boot them. They are server systems without a desktop. The firmware is built as for
Arch (`scripts/build-firmware.sh`). FreeBSD's `root` has no password until you set one.

## OpenBSD

OpenBSD has no ready-made image: install it from `miniroot<version>.img` or `install<version>.iso`, given with
`--usb-image` (in the app, pick it under Get an Installer). With a window, leave out `--gpu`: with it, OpenBSD goes on
writing to the screen the firmware set up once that is no longer the one shown, and the installer cannot be seen. The
serial console works either way. The app makes OpenBSD machines without the adapter.

## Systems tried

What was done with each, on an M3 Max, headless, with 2 processors and 2 GB of memory (December 2026). "Power"
is `notvm ctl <disk> shutdown`, the power button.

| System | What was booted | Network | Disk | Reboot | Power |
| --- | --- | --- | --- | --- | --- |
| Debian 13.8 | network installer, installed to the disk, then the installed system | yes | yes | yes | not shown (below) |
| Ubuntu 26.04.1 | cloud image, with `run-distro.sh` | yes | yes | yes | yes |
| Fedora 45 | cloud image | yes | yes | yes | yes |
| NixOS 26.11 | minimal installer ISO, not installed from | yes | yes | yes | yes |
| FreeBSD 15.2 | VM image | yes | yes | yes | yes |
| FreeBSD 15.2 | boot-only installer ISO, not installed from | yes (address) | seen | not tried | yes |
| OpenBSD 8.0 | miniroot installer, installed to the disk, then the installed system | yes | yes | yes | yes |

- The Debian install was answered by a preseed file that left out recommended packages, and with them what handles the
  power button, so the button did nothing there; `poweroff` did. An install with the usual answers was not tried.
- OpenBSD's `fw_update` gave up fetching its list at the first boots: the server held the connection for 10 s after
  the file, as it does to the Mac, and `ftp` waited for the end of it. Other downloads worked.
- Not booted in this round: Ubuntu's and Fedora's server installer ISOs, FreeBSD's and OpenBSD's full-size installers,
  and no desktop of any of them.
## TPM and Secure Boot

`brew install libtpms` gives the VM a TPM 2.0. `--secure-boot` turns on Secure Boot with Microsoft's keys, as on a PC
sold with Windows; see [docs/firmware.md](firmware.md).

## The setup screen

With a window (`--window`, which the app always passes) a machine that starts from firmware first shows "Press F2 or
Delete to enter setup" for two seconds, drawn by notvm itself. F2 opens a blue and grey setup screen whose options are real
settings; F10 keeps them in `<disk>.setup` and restarts the machine. `--no-setup-screen` leaves it out, `--setup-screen`
shows it without a window as well (`notvm ctl <disk> key F2` types the key). A machine with nothing to start from shows
"No bootable device" and beeps. See [setup-screen.md](setup-screen.md).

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

## Scoring how much a machine looks like a VM

`notvm scorecard` runs the usual virtualization detectors inside a running Linux machine, over ssh or its serial console, and prints a Markdown
table of PASS, FAIL and INFO with the evidence of each (`--json` for JSON, `--out <file>`). The guest needs a login or shell on its serial console, or ssh with key
login, and `dmidecode pciutils usbutils virt-what` and passwordless `sudo` for every check to run. Results for each
profile are in [scorecard.md](scorecard.md).

```sh
notvm scorecard --ssh lab@127.0.0.1:2222 -i ~/notvm-lab/key          # a machine started with --forward 2222:22
notvm scorecard disk.img --user lab -i ~/.ssh/id_ed25519 --json      # asks the running machine to forward a port
notvm scorecard --serial /tmp/serial.sock                             # a machine started with --serial-socket
```

## x86 programs in a guest

`notvm guest x86-setup` installs box64 (or, in an Ubuntu guest, FEX-Emu) in a running arm64 Linux machine over ssh, so
that x86_64 Linux programs run there by their names. It says what it would do first and changes nothing without a yes
at the prompt or `--yes`; `--plan`, `--check` and `--remove` do what they say. It takes `--ssh` or a disk with `--user`,
as `scorecard` does. What it installs, from where, and what was tried: [x86-programs.md](x86-programs.md).

```sh
notvm guest x86-setup --ssh lab@127.0.0.1:2222 -i ~/notvm-lab/key
```

## ssh into a machine

`notvm ssh <machine>` runs the Mac's own `/usr/bin/ssh` to 127.0.0.1 on the port the running machine forwards to its
port 22. Nothing is installed in the guest, which needs only an ssh server. `<machine>` is the name of a machine in the
app, or a disk (a path, or the file name of a running machine's disk without its extension; `notvm ps` lists them).
`user@machine` sets the guest's user, and what follows `--` goes to ssh as it is.

```sh
notvm ssh Debian                       # a machine of the app
notvm ssh lab@disk.img -- -i ~/key     # the user, and an ssh argument
notvm ssh Debian -- uptime             # one command
notvm ctl disk.img ports               # the forwarded ports: 127.0.0.1:2222 -> guest port 22
notvm ctl disk.img helper              # helper answering, quiet or off: whether files sent now are fetched
```

The port is the first forward to guest port 22 (`--forward 2222:22`, or the app's Set Up SSH). If the machine has none,
it is asked to open a free one, which lasts until it stops. The host key is kept under a name of the machine's own
(`HostKeyAlias`), so that one machine's key is not taken for another's on 127.0.0.1. A machine that is not running is
not started.

## Reporting a problem

`notvm report` gathers what helps find a bug into a zip in the current folder.

```sh
notvm report                                       # notvm and this Mac
notvm report Debian --out ~/Desktop/report.zip     # and a machine of the app's, by name, id or disk
notvm report disk.img --log run.log                # a machine started from the command line, with its output
```

It holds versions and facts about the Mac, the machine's settings, the end of its log (with the serial console),
notvm's crash reports and macOS's for notvm, and the last hour of macOS log lines about it. Leave parts out with
`--without settings,log,serial,crashes,system-crashes,system-log`; `serial` leaves out what the system inside printed
and keeps the lines that begin with notvm's own marks. `--with-screenshot` adds a picture of the screen, from which nothing is taken out. A
report can take half a minute, mostly to read macOS's log.

Your home folder, your name, the names of the Mac, machines and disks, this Mac's serial number and hardware ID,
public IP addresses, MAC addresses, Wi-Fi names, email addresses, the kernel command line and the paths of the
machine's files are replaced first. `--hide-made-up` also hides the serial numbers and MAC addresses notvm made up. No filter is perfect: look
through the files before you share them. Very short names, and common ones such as `test` or `debian`, are left. So are
other paths outside your home folder, `/Users`, `/Volumes` and the temporary folders, such as those in `/tmp`.
Nothing is sent anywhere.

`--title` and `--description` (or `--description-file`, with a file or `-` to type it) say what happened.
`--issue-url` also prints the address of a bug report with the form filled in, to open in your browser; attach the
zip there yourself. Nothing from the machine's log goes into that address. A path typed in the title or description takes the rest of its line with it. `notvm --version`
prints the version and the commit it was built from.

## Crash reports

When notvm itself fails (a panic, or a processor stopping in a way notvm cannot carry on from) it writes a plain-text
report to `~/Library/Logs/notvm/<disk name>-<date>-<time>.txt`, which only you can read, and says where on its
console: `[notvm] a crash report is in …`. The report holds notvm's version, the command line it was started with
(file paths included, nothing of the environment), what went wrong and where, a backtrace, and the processor's
registers when it was a processor that stopped. Nothing is sent anywhere; `notvm report` includes these reports with
names and paths taken out. When a machine the app started stops with an error and said on its console that it left a
report, the app's message offers Show Crash Report, which shows that file in the Finder. The message also offers
Report a Bug.

## Debug logging

`--verbose`, or `NOTVM_LOG=debug`, adds lines starting `[notvm] debug`: how the machine was started, processor power
calls, pauses and suspends, control requests and network failures. It turns on the `--timings` lines too. The debug
lines name no files or addresses and hold nothing typed or copied. In the app, turn on Debug log in a
machine's Advanced tab, or for every machine in Settings. A running machine switches with `notvm ctl <disk> log debug`
and `log normal`, and stays so when the system inside restarts. The app keeps each machine's log and the one before
it in `~/Library/Logs/notvm/machines`. Help ▸ Show Logs Folder opens `~/Library/Logs/notvm`; machine logs are in its
`machines` folder, named by each machine's id.

## The sandbox

The process that runs a machine confines itself just before the guest runs, so that a guest that breaks out of its
devices can read and write only what the machine was given: its disks, shared folders and the like, not the rest of
your files. It is on, windows and 3D included, unless the machine has `--camera`, `--microphone`, `--bridge` or Vulkan,
which have not been tried with it (`--sandbox` turns it on for them all the same; `--no-sandbox` off, which is the way
out for a machine that it stops from working). Where it is not on, notvm says so when it starts. A file dropped on a
confined machine's window is refused; drop it on the machine's page in the app, send it with `notvm ctl <disk> send`,
or make a USB stick of it with `notvm ctl <disk> usb-stick`. [sandbox.md](sandbox.md) lists what is
and is not confined, and what to try in a window.

## Debugging the guest's kernel

`--gdb <port>` lets GDB or LLDB debug the guest over GDB's remote protocol, on 127.0.0.1 only. Add `--gdb-wait` to
hold the processors at power-on until a debugger lets them go, for the firmware or early boot.

The guest itself cannot reach the port (the NAT refuses the Mac's loopback), but any program on your Mac, run by any
user of it, can: loopback is open to every local process, and a debugger can read and write everything in the machine,
the guest's memory and registers included. Use the Unix socket form wherever others share the Mac. `--gdb <path>`, a path with a slash in it, listens on a Unix
socket there instead, which only your user can open (`gdb -ex 'target remote | socat - UNIX-CONNECT:<path>'`).

```sh
NOTVM_ARGS="--gdb 1234" ./scripts/run-uefi.sh
gdb vmlinux -ex 'target remote :1234'        # or: lldb, then  gdb-remote 1234
```

Boot Linux with `nokaslr` on its command line, or its addresses will not be those in `vmlinux`. Without
`vmlinux` or `nokaslr`, the guest's `/proc/kallsyms` (read as root) has the addresses of this boot, and LLDB takes them
as they are: `breakpoint set -H -a <address>`, `watchpoint set expression -w write -s 4 -- <address>`.

Connecting stops every processor, and each is a thread (`info threads`, `thread 2`). The debugger sees x0 to x30, sp,
pc, cpsr, the vector registers, fpsr and fpcr, and EL1's stack pointers, ELR, SPSR, ESR, FAR, VBAR, SCTLR, TCR, TTBR0,
TTBR1, MAIR and TPIDR. Memory is read and written at virtual addresses through the current thread's page tables, or at
physical ones after `monitor phys on` (`monitor phys off` goes back). LLDB may
read memory without saying which thread it means, after it has looked at another: with a program's addresses (not the
kernel's) it can then answer that it cannot read them. `process plugin packet send Hg2` says it: thread 2, the number in hexadecimal. Breakpoints are BRK instructions put into guest
memory; `hbreak`, `watch`, `rwatch` and `awatch` use the processor's own breakpoint and watchpoint registers, of which
there are only a few, and take virtual addresses only. A step moves only the thread stepped, with its interrupts masked for
that one instruction, while the others stay stopped. Ctrl-C stops the machine, `detach` (or quitting the debugger) takes
the breakpoints out and lets it run on, and `kill` cuts its power. The guest's clock stands still while it is stopped,
as it does while paused.

While a debugger is attached, the guest's own debug exceptions come to notvm and are handed back to it: a BRK in the
guest (a kernel `BUG()` or a program's breakpoint) still reaches the guest. The guest's own hardware breakpoints and
single steps (a debugger inside the guest) are not dependable meanwhile, and have no effect while `hbreak` or a
watchpoint of yours is set; what the guest sets then is kept, and applies once yours are gone. A machine with a debugger attached cannot be
suspended, and one that is also paused from the app or `notvm ctl` runs on only when both let it go.
