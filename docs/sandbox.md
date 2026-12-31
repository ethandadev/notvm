# The sandbox around the machine's process

A machine's guest runs inside a process of notvm's, which has the Mac's hypervisor, the machine's disks and its
devices. If a guest found a flaw in one of those devices it would be running code as that process, as you, with all of
your files in reach. So that process puts macOS's sandbox on itself just before the guest first runs, and from then on
it can only open the files the machine was given.

It is on by default, for a machine started with `notvm` or the app, unless the options say otherwise (see
[What is left out](#what-is-left-out)). That includes a machine with a window (`--window`, which is every machine the
app runs) and one with 3D (`--gpu`). `--no-sandbox` turns it off, which is the way out for a machine that the profile
stops from working (in the app: a machine's Advanced tab, For developers, Confine the machine's process); `--sandbox`
turns it on for the machines that are left out.

Since 1.6 the sandbox refuses more, but only to a machine without a window and without 3D. One with a window, which is
every machine of the app, or with 3D keeps the sandbox of 1.5 for now, word for word. See
[Machines with a window or 3D](#machines-with-a-window-or-3d).

**Status of the window path.** The profile for a machine with a window was worked out and tried here with everything
that can run without putting a window on the screen: the machine's process with 3D, audio, recording and screenshots,
and a client of the window server, Metal, IOSurface, the clipboard and the keyboard's text input, run under the very
profile a window machine gets. A window itself has not been opened with the sandbox on. [Try it in a
window](#try-it-in-a-window) is what to run at the Mac; until it has been, treat the window path as written, not
proven, and use `--no-sandbox` if a machine misbehaves.

## How a machine is started

`notvm` runs the machine in a child process, so that a guest reboot starts a fresh one (see
[architecture.md](architecture.md)). The first process, the supervisor, is not sandboxed. It opens the disk and holds
its lock, makes the throwaway copy of a disposable machine, unlocks an encrypted disk and passes the child what it
needs, and starts the next child after a reboot. The child makes the machine (it reads the kernel, firmware and
profile, opens the other disks, USB images, the pcap file, serial device and sockets, loads libraries) and then
sandboxes itself, once, before any virtual processor runs. Everything opened before stays open and usable; only what
the machine opens later has to be allowed.

The sandbox is applied with `sandbox_init` and a profile of notvm's own (`crates/notvm-core/src/sandbox.rs`). The call
is deprecated, but it is what Chromium, among others, uses, and there is no supported way for a command-line program
to name the paths it may open.

## What is confined

The profile allows everything except these, and so a hostile guest that gets code running in the process cannot:

- **Read or write a file that was not given.** Reading is allowed only for the system's own files (`/System`, `/usr`,
  `/bin`, `/sbin`, `/Library`, `/Applications`, `/opt/homebrew` and `/private/etc`, except Homebrew's and
  `/usr/local`'s `var`, the keychains and the user's data volume), the program's own folder, and what follows.
  Writing is allowed only to what follows.
- **Connect to a Unix socket**, except those named below. So it cannot reach another machine's control socket (and
  through it make that machine attach a file or write one), the ssh agent, or Docker's socket.
- **Ask another program to act for it**: Apple events (so not Finder, Terminal or scripts), opening a file with
  Launch Services (`open`), submitting a launchd job, writing the user's preferences, the keychain and authorization
  services, and Spotlight. It cannot signal other processes.
- **Start a program**, except the few the machine's options need, each of which runs in the same sandbox: `pmset`,
  `ioreg` and `sysctl` (the battery and the Mac's memory) always;
  `osascript` and `ditto` with `--helper`; `lp` and `lpstat` with `--print-on`. So there is no shell. (Not refused to a
  machine with a window or 3D.)
- **Use a camera or the microphone**, though the app may have been allowed them: the services that hand out cameras
  cannot be looked up, and the system's camera and sound services, which ask the sandbox about a caller, are told no.
  (Not refused to a machine with a window or 3D.)
- **Reach the network**, with `--no-net`: no connection and no looking up of names. A machine with a network has the
  Mac's, see [What is not confined](#what-is-not-confined). (Not refused to a machine with a window or 3D.)
- **Read what Homebrew and `/usr/local` hold**, when the program is in the app, which carries its own libraries. (Not
  refused to a machine with a window or 3D.)
- **Make a token that widens its own sandbox.** (This is a test, not an afterthought: with the rest allowed, a
  sandboxed process can otherwise grant itself any file.)
- **Use the clipboard**, unless the machine has `--helper` or a window.
- **Read what other programs have set for themselves.** Settings (`defaults`, a program's preferences) are read through
  the system's preference daemon, which a process may ask about any program's. They hold what a program remembers:
  recent servers and files, accounts, sometimes tokens. The profile refuses every preference domain but the
  system-wide ones (`NSGlobalDomain`, `kCFPreferencesAnyApplication`) and, with a window, three that AppKit,
  the keyboard's text input and CoreGraphics read (`com.apple.universalaccess`, `com.apple.HIToolbox`,
  `com.apple.coregraphics`). Before this, a confined process could read any of them
  (`defaults read com.some.app` worked inside it); `crates/notvm-core/tests/sandbox.rs` now checks that it cannot.
  A domain that is refused reads as empty, as one that is not there.

What it is given, by option. The disk's own files are always read; the lines say what is written.

| Option | Given to the process |
| --- | --- |
| a disk | its TPM state (`<disk>.tpm`), and unless the machine is disposable its suspended state (`<disk>.suspend`) |
| `--share`, `--web-share` | that folder, to read, or to read and write without the `-ro` forms |
| `--helper` | the downloads folder (`NOTVM_DOWNLOADS`, else `~/Downloads`) to write, and the clipboard |
| `--printing` | the folder the prints are saved in; with `--print-on` also the Mac's print service |
| `--vm-network <dir>` | that folder, and its sockets |
| `--bridge <interface>` | the sandbox is left off for it (vmnet has not been tried inside). Under `sudo` only a small relay process (vmnet and nothing else) is root; the machine gives root up first (see "On your network" in command-line.md) |
| `--screenshot <file>` | that file |
| `--gpu` | Metal's cache of compiled shaders |
| `--window` | the clipboard, and the preference domains named above; see [A machine with a window](#a-machine-with-a-window) |
| always | a temporary directory of its own (not the one every program of yours shares), `~/Library/Logs/notvm` for crash reports, fonts and keyboard layouts, the DNS settings, `/dev/null` and the like |

`--disk`, `--second-disk`, `--usb-image`, `--pcap`, `--serial-socket`, `--serial-device`, `--gdb`, `--nvram` and the
kernel, initrd, firmware and profile need nothing: they are open already.

### Machines with a window or 3D

| Machine | Its process |
| --- | --- |
| without a window and without 3D | the sandbox described here, in full |
| with a window (`--window`; every machine of the app), or with 3D, which is OpenGL (`NOTVM_3D=1`; the app's 3D acceleration) | the sandbox of 1.5: any program may be started, in the same sandbox, and the camera, the microphone, the network and Homebrew's files are not refused |
| with Vulkan as well (`NOTVM_VULKAN`) | no sandbox, as in 1.5 |

A window and 3D are drawn from the machine's process, through Apple's own graphics software. What that asks of the system
shows only when it runs, and the four refusals that are new in 1.6 have not been run with it. These machines are to get
them in a later version, once that has been tried. A test compares their profile with the one of 1.5.1
(`confine::tests::a_machine_with_a_window_or_3d_has_the_profile_of_1_5_1`). The one thing they are given more is, with a fingerprint
reader, the name under which its new list is written before it takes the old one's place.

### Requests to a running machine

`notvm ctl`, the app and `scripts/lab-vm.sh` talk to the machine through its control socket. A sandboxed process cannot
connect to sockets, nor be told which file to open by a request it reads itself, so the socket belongs to the
supervisor. It reads each request, makes a token (`sandbox_extension_issue_file`) for each file the request names, and
passes the request and the tokens to the machine, which takes them up. Only a process outside the sandbox can make
one. What a request is given:

| Request | The file the machine may then use |
| --- | --- |
| `screenshot`, `record` | the file written, and the temporary name beside it |
| `attach` | the image, to read and write; it stays open to the process until the machine ends |
| `send` | the file or folder, to read |
| `fork` | the new disk and the files beside it, to write |

Nothing changes for whoever sends a request. Two things differ: the socket now exists as soon as `notvm` has started
the process, before the machine is made (a request made after the process has started waits until the machine is
made; one made in the moment before gets no answer), and the temporary name a screenshot is
written under is `<file>.<process>.tmp`.

With `--print-open`, a document the guest prints to the PDF printer is shown in Preview by the supervisor, which opens
it only if it is a regular file in the prints folder, not over 64 MiB, whose first bytes are those of a PDF, JPEG or
PNG. The machine asks for that at most once in 5 seconds, and the supervisor does it at most once a second whatever
the machine asks. Without `--print-open` nothing is opened. The sandboxed process cannot start Preview.

A link clicked in a frozen picture ([Live Screen](app-extras.md#live-screen)) goes the same way, and needs no opening in the
profile. The supervisor takes only an http or https address in plain ASCII, with no user name in it and no longer than
2048 characters. It shows an alert of its own that names the host and the address, one at a time, and opens the address
only if Open is clicked there. A process that a guest has taken over can therefore ask you to open a web page, and
nothing more.

## A machine with a window

The window is made after the sandbox is on, by AppKit (through winit), CoreAnimation, Metal and IOSurface, with
the window server, the Dock, the keyboard's text input and the pasteboard behind them. Because the profile allows
every Mach service it does not name, what a window needs from the system is allowed already; what it needs from
files and settings is what the profile has to give, and is the whole of what `--window` adds:

| What | Why |
| --- | --- |
| the pasteboard service (`com.apple.pasteboard.1`) | Paste, which runs `pbpaste`, and the picture of the screen put on the clipboard (`osascript`) |
| the preference domains `com.apple.universalaccess`, `com.apple.HIToolbox`, `com.apple.coregraphics` | read by AppKit and CoreGraphics when the application starts and by the text input when a window takes the keyboard |
| nothing else | |

How that was found, so that it can be done again for a later macOS: a small client (an `NSApplication` that never
becomes visible, as a background and as an accessory application, which is the transformation that the window's
start makes, an `NSWindow` that is never ordered in, a layer showing an IOSurface, a `CAMetalLayer`, a Metal
compute shader, a display link and the text input, a pasteboard of its own, a power assertion, CoreAudio) was run with
`sandbox-exec -f` under the profile that `cargo test -p notvm-cli dump_the_profile -- --ignored` writes (set
`NOTVM_DUMP_SANDBOX` to a file; `NOTVM_DUMP_OPTIONS` names the options, default `--window --gpu`). Everything it did
worked, and the sandbox's log (`log show --predicate 'eventMessage CONTAINS "Sandbox: <name>"'`) listed what was
refused: those three preference domains, `~/Library/Autosave Information` (saved window state), `~/Library/Input
Methods` (the list of input methods, which are run by the system, not the client) and Metal's request to
issue itself an extension for its compiler cache, none of which stops anything. The machine's own process, with 3D,
under the profile of a machine without a window (the same but for the clipboard and those three domains), ran with no
refusal at all.

What the window can still do under the profile, and does not need to be allowed more for: draw, show the framebuffer
(`CALayer` with an IOSurface from the renderer), take keyboard and mouse input, change screen, go full screen, show the
Dock and the menu bar, hold a power assertion, record the screen (`record`, which runs in the process and was tried with
the sandbox on).

What a window machine does differently because of the sandbox:

- **Dropping a file on the window is refused.** AppKit gives the process a path, and nothing gives it the right to
  read it, so the file could be named but not served to the guest. The window says why (the title) rather than offer a
  file that cannot be fetched. Drop files on the machine's page in the notvm app instead, or send them with
  `notvm ctl <disk> send <file>` or a shared folder; `send` goes through the
  supervisor, which makes a token for the one file, as `notvm ctl <disk> usb-stick <path>...` does for a USB stick
  made of files (made in the machine's own temporary folder). With `--no-sandbox`, dropping works as before.
  A process that could ask for a token for any path it names would not be confined, so there is no way for the window
  to ask.
- **Immersive mode** uses an event tap (`CGEventTapCreate`) and a power assertion. Neither is a file or a service the
  profile refuses, and both need the permissions the app was given in System Settings (Accessibility or Input
  Monitoring) rather than anything from the sandbox. They are not tried in the sandbox (see the checklist). Note what
  this means: a permission you give notvm in System Settings is held by the machine's process too, and the sandbox
  does not narrow it.
- **The camera and the microphone** are still left out (below).

### Try it in a window

`notvm` with a window is the same program as the one tried without, with the profile above. At the Mac, in a build
with this change, start a machine from the app (or `notvm --window …` with a disk; the sandbox is on by default). Check
in the machine's log that it says `sandbox: on` (with Debug log on; the app's Command line shows `--sandbox`), then:

1. The window opens, with the title and the guest's picture, and the Dock icon appears.
2. Keyboard: type in the guest, hold a key (repeat), use a modifier shortcut (Command-C inside a guest), switch
   keyboard layouts on the Mac and type again, type an accented character (the text input is what reads
   `com.apple.HIToolbox`).
3. Mouse: move (pointer follows, absolute), click, scroll, drag a window in the guest; with Capture the mouse on in
   the machine's settings, click to capture, Control-Command to release.
4. Clipboard: turn on Share the clipboard and files; copy on the Mac and paste in the guest (the window's Paste
   shortcut, and the helper's own), and the other way round. Copy the picture of the screen (the Control-Command-C) and paste it into Preview (File ▸ New from Clipboard): this runs `osascript` and has not been
   tried inside.
5. Full screen: the green button, and Start in full screen. Resize the window by its edge: the guest's resolution
   follows. Move it to another display.
6. Immersive mode: the shortcut, and Start in immersive mode; it takes the whole display and the whole keyboard, the
   exit shortcut returns. If macOS asks for a permission the first time, grant it as before. Watch that the display
   stays awake while it is on.
7. Sound: play something in the guest (the log shows no refusal). With the microphone or camera on, the machine runs
   unconfined as before, and `notvm` says so in the log.
8. Recording and screenshots: `notvm ctl <disk> record out.mp4 5`, `screenshot out.png`, and the app's own buttons.
9. 3D: a machine with 3D acceleration (`glxinfo -B` in the guest shows `virgl (Apple …)`), then glmark2 or a game, in
   the window.
10. Drag a file onto the window: expected to be refused, with the reason in the title bar. Then `notvm ctl <disk> send <file>`.
11. Pause and resume with the shortcut, close the window (the guest is asked to shut down; close again to cut power).
12. In Console.app (or `log stream --predicate 'eventMessage CONTAINS "Sandbox: notvm"'`) run while doing all of the
    above and note any `deny(1)` line: it names what the profile lacks (`file-read-data <path>`, `mach-lookup <name>`,
    `user-preference-read <domain>`). The profile is built from `crates/notvm-cli/src/confine.rs` and
    `crates/notvm-core/src/sandbox.rs`; a missing preference domain goes in `WINDOW_PREFERENCES`, a missing folder
    in `profile`.

If a window machine does not work, `--no-sandbox` (the app: the machine's For developers settings) puts it back as it
was and is worth reporting with the refusal from step 12.

## What is left out

- **`--camera` and `--microphone`.** Both go through macOS's permission prompts, which belong to the app, and the
  prompts and the devices (`AVCaptureDevice`, CoreAudio input, the TCC service) were not tried from inside the sandbox.
  They cannot be given narrowly without being tried: the camera and microphone themselves are not files, so no
  profile line stands between the process and them except the permission the app was granted. Left out, with the
  message `notvm: the machine's process is not sandboxed: --camera has not been tried in it`. `--sandbox` turns it on
  all the same, for trying. A machine of the app with either is run unconfined.
- **`--bridge`**, whose vmnet connection is made before the sandbox and whose needs afterwards are not known.
- **`--fingerprint`**, whose Touch ID prompt is the system's and has not been tried from inside the sandbox.
  `--fingerprint-ctl-only`, which shows no prompt, is confined.
- **Vulkan** (`NOTVM_VULKAN`), which starts a render server that has a sandbox of its own and has not been run
  inside this one.

For these `notvm` says so when the machine starts and carries on as before. Each is a reason to try them, not a
limit of the sandbox. A machine of the app with 3D (OpenGL) is confined; one with Vulkan is not.

## What is not confined

The sandbox is about files, programs the process might reach, and sockets. A hostile guest that has the process still
has:

- **The network**, as the guest has it: the NAT's policy (`--host-only`, `--host-port`, `--vm-network`) applies, and
  nothing more. The process can make any TCP or UDP connection the Mac can, unless the machine has no network
  (`--no-net`), no window and no 3D.
- **File names.** Looking a name up is allowed everywhere, so it can tell that a path exists, how large it is and where a
  link points, but not read the file or list a folder.
- **The system's files**, which anyone can read, and what other software has put in `/Library`, `/Applications`,
  `/opt/homebrew` and `/usr/local` outside their `var` folders (the last two not for a machine without a window and without 3D
  whose program is in the app).
- **Mach and IOKit services that were not named.** Everything not in the lists above is allowed, because a profile of
  everything the frameworks (Hypervisor, Metal, CoreAudio, IOUSB) use could not be made complete and is not kept up
  with by macOS. A service that does something for any caller, and was not one of those named, is a way out; they
  are named as they are found. See [Deny by default](#deny-by-default) for why the profile is still a list of what
  is refused, and what a list of what is allowed would hold.
- **What the app has been allowed by macOS**, but for the camera and the microphone, which are refused to a machine
  without a window and without 3D. The process of a machine is a child of the app, and macOS's permission
  prompts (camera, microphone, Accessibility and Input Monitoring for immersive mode, Screen Recording) are tied to
  the app, not to a profile. A sandboxed process with a permission of the app's can use it. The sandbox does not narrow
  those.
- **Whatever the guest can ask of devices it was given**: the shared folder's contents, USB devices, the camera and
  microphone, and the GPU's driver, which with `--gpu` 3D is the Mac's graphics stack.
- **The kernel.** Nothing here helps against a flaw in the hypervisor or in macOS itself.

## Deny by default

The profile is `(allow default)` followed by what is refused, which is the opposite of how a sandbox is best
made, and the review of notvm's security called it out (finding 7). Moving to `(deny default)` with an allow list
was looked at and not done, for a reason that can be measured:

- The measurement. The client described under [A machine with a window](#a-machine-with-a-window) was run with every
  Mach lookup, IOKit user client, Mach registration and `sysctl` read refused, and each refusal added as an allow until
  nothing was refused, which took three rounds. It ends in 30 Mach services (among them `com.apple.windowserver.active`,
  `com.apple.CARenderServer`, `com.apple.pasteboard.1`, `com.apple.audio.audiohald`, `com.apple.iohideventsystem`,
  `com.apple.dock.server`, `com.apple.window_proxies`, `com.apple.windowmanager.server`,
  `com.apple.coreservices.launchservicesd`, `com.apple.tccd.system`, the text input's
  `com.apple.TextInputUI.xpc.CursorUIViewService` and `com.apple.ViewBridgeAuxiliary`), 3 IOKit user clients
  (`AGXDeviceUserClient`, `IOSurfaceRootUserClient`, `IOHIDParamUserClient`), 3 Mach names to register
  (`com.apple.axserver`, `com.apple.coredrag`, `com.apple.tsm.portname`) and 11 `sysctl` names. That is for a client
  that does nothing but make a hidden window and one compute shader.
- What it leaves out: Hypervisor.framework, the virtual network (`vmnet`), USB (`IOUSBHostDevice` and its dozens of
  user clients, for a device of any class), the camera and microphone, game controllers, printing, the render server of
  Vulkan, and everything a real window does while it is used (drag and drop, full screen spaces, the event tap of
  immersive mode, input methods). Each is a run of its own to find, on each macOS, with a window on the screen for the
  last of them. A name left out fails quietly (a missing Dock icon, a keyboard layout that does not change) and is
  noticed only by a person using the feature.

So an allow list built here would cover what was run here, and a gap in the rest would be a machine that does not
work, found by a user. That is the reason `(allow default)` stays, with every refusal the profile can make
without breaking a feature it was tried with. What could be done with a window to use, and a Mac to spare: run
the client above for each feature, take the names from the log, put them in a profile that starts `(deny default)`,
and ship it behind a setting that `--no-sandbox` can still override.

Refusals added instead, because each could be checked without a window: the other programs' preferences (above),
which was a real hole (a confined process could read any program's settings), and the existing ones. A few other
services that act for a caller were tried and found to be no way out: Quick Look's thumbnail service, which is not
given the file and answers the process with a generic icon.

## Trying it

- `confine::tests::a_process_confined_as_a_machine_without_3d_cannot_get_out` runs a process under the profile of a machine
  without a window and without 3D and has it read a file made in the home folder, list that folder, write there, start a program, connect to a
  port and to a Unix socket, and reach the camera's service and the microphone. Each works without the profile and is
  refused with it, but for the port where the machine has a network.
- `crates/notvm-core/tests/sandbox.rs` runs a process that confines itself and checks that it is refused what it was
  not given: a file to read, to write, to make, to remove, to rename, to link; a folder to list; a link inside a shared
  folder pointing out of it; the same for a program it starts; a Unix socket that is not its own; `open`; the
  clipboard; signalling another process. It checks that a file it was given, read or written, works, that a token
  from outside gives a file and giving it up takes it away, and that it cannot make a token itself.
- With the sandbox of 1.5, a Debian machine (`scripts/lab-vm.sh`, [lab-vm.md](lab-vm.md)), on a clone of its disk and with every option
  below, `sandbox_check` on the running process was refused the user's `.zshrc`, `.ssh`, other folders and the lab's
  key, and allowed the shared folder; the system log showed no other refusal. What was tried inside the guest, with the
  process sandboxed: boot with the TPM and UEFI variables written; the NVMe disks (a second one too), USB drive
  attached at start and by `ctl attach`, written by the guest, and detached; the shared folder (read, write, rename,
  a link refused as before), the web share; the network, DNS and HTTPS; the clipboard helper's script, a file sent to
  the Mac and files and a folder sent to the guest, a notification; the PDF printer; the pcap file; a guest reboot; the
  control requests `status`, `screenshot` (also periodically), `record`, `resize`, `type`, `key`, `forward`,
  `replug`, `pause`, `resume`, `pressure`, `log`, `fork`, `suspend` and the resume from it, `shutdown` and `stop`;
  `--gpu` with 3D (glmark2 on the Mac's GPU), audio output, the serial socket, a serial device (a pty), `--gdb` on a
  socket, `--stealth --disposable`, a `.ndisk` on a backing disk, `--vm-network`, and an encrypted disk.
- With the stricter sandbox of 1.6, a Debian machine without a window and without 3D, its disk reached over a link: boot, a
  second disk, a USB disk and a stick made of files, the network and a forwarded port, a shared folder, a web share, the
  clipboard helper with a file each way, printing to a PDF, audio, `mute`, `volume`, `screenshot`, `suspend` and the resume
  from it. The sandbox's log named nothing that the machine needed.
- For the window and 3D, headless, with the profile that `--window --gpu` gives: the machine's process with 3D (`glxinfo`
  names `virgl (Apple M3 Max)`, glmark2 scores 1353, a screenshot of glmark2's window in the guest), audio output
  (`aplay` of silence), a recording and `screenshot`, with no refusal in the sandbox's log; and the client described
  above, with a window that is never shown, which ran all its steps. The preference lockdown is in
  `crates/notvm-core/tests/sandbox.rs`.
- Not tried: a window on the screen with the sandbox on (the [checklist](#try-it-in-a-window) is for that), dropping a
  file on it, immersive mode, the clipboard's picture of the screen, a real USB device, the camera, the microphone, a
  game controller, `--print-on` to a real printer (`lpstat` and the clipboard tool are tried in the test),
  Windows and macOS guests, and the app with the sandbox on.
