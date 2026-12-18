# The sandbox around the machine's process

A machine's guest runs inside a process of notvm's, which has the Mac's hypervisor, the machine's disks and its
devices. If a guest found a flaw in one of those devices it would be running code as that process, as you, with all of
your files in reach. So that process puts macOS's sandbox on itself just before the guest first runs, and from then on
it can only open the files the machine was given.

It is on by default, for a machine started with `notvm` or the app, unless the options say otherwise (see
[What is left out](#what-is-left-out)). `--no-sandbox` turns it off; `--sandbox` turns it on for the machines that are
left out.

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
- **Make a token that widens its own sandbox.** (This is a test, not an afterthought: with the rest allowed, a
  sandboxed process can otherwise grant itself any file.)
- **Use the clipboard**, unless the machine has `--helper`.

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
| always | a temporary directory of its own (not the one every program of yours shares), `~/Library/Logs/notvm` for crash reports, fonts and keyboard layouts, the DNS settings, `/dev/null` and the like |

`--disk`, `--second-disk`, `--usb-image`, `--pcap`, `--serial-socket`, `--serial-device`, `--gdb`, `--nvram` and the
kernel, initrd, firmware and profile need nothing: they are open already.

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
PNG, not more than once a second. Without `--print-open` nothing is opened. The sandboxed process cannot start Preview.

## What is left out

- **A machine with `--window`.** Its window, drag and drop, immersive mode, keyboard shortcuts and clipboard go through
  AppKit and the window server, which could not be tried with the sandbox on without putting a window on the screen
  while this was built. Dropping a file on the window gives the process a path that nothing has given it, and would be
  refused. The app runs every machine with a window, so **the app's machines are not sandboxed yet.**
- **`--camera` and `--microphone`**, whose permission prompts were not tried with it on.
- **Vulkan** (`NOTVM_VULKAN`), which starts a render server that has a sandbox of its own and has not been run inside
  this one.

For these `notvm` says so when the machine starts (`notvm: the machine's process is not sandboxed: --window has not been
tried in it`) and carries on as before. `--sandbox` turns it on all the same, for trying. Each is a reason to try them
with a window, not a limit of the sandbox.

## What is not confined

The sandbox is about files, programs the process might reach, and sockets. A hostile guest that has the process still
has:

- **The network**, as the guest has it: the NAT's policy (`--host-only`, `--host-port`, `--vm-network`) applies, and
  nothing more. The process can make any TCP or UDP connection the Mac can.
- **File names.** Looking a name up is allowed everywhere, so it can tell that a path exists, how large it is and where a
  link points, but not read the file or list a folder.
- **The system's files**, which anyone can read, and what other software has put in `/Library`, `/Applications`,
  `/opt/homebrew` and `/usr/local` outside their `var` folders.
- **Mach and IOKit services that were not named.** Everything not in the lists above is allowed, because a profile of
  everything the frameworks (Hypervisor, Metal, CoreAudio, IOUSB) use could not be made complete and is not kept up
  with by macOS. A service that does something for any caller, and was not one of those named, is a way out; they
  are named as they are found.
- **Whatever the guest can ask of devices it was given**: the shared folder's contents, USB devices, the camera and
  microphone, and the GPU's driver, which with `--gpu` 3D is the Mac's graphics stack.
- **The kernel.** Nothing here helps against a flaw in the hypervisor or in macOS itself.

## Trying it

- `crates/notvm-core/tests/sandbox.rs` runs a process that confines itself and checks that it is refused what it was
  not given: a file to read, to write, to make, to remove, to rename, to link; a folder to list; a link inside a shared
  folder pointing out of it; the same for a program it starts; a Unix socket that is not its own; `open`; the
  clipboard; signalling another process. It checks that a file it was given, read or written, works, that a token
  from outside gives a file and giving it up takes it away, and that it cannot make a token itself.
- With a Debian machine (`scripts/lab-vm.sh`, [lab-vm.md](lab-vm.md)), on a clone of its disk and with every option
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
- Not tried: a real USB device, the camera, the microphone, a game controller, `--print-on` to a real printer
  (`lpstat` and the clipboard tool are tried in the test), `--nested`, Windows and macOS guests, the app, and
  everything of `--window` above.
