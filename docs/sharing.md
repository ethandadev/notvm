# Sharing the clipboard, files and a printer

You copy something on the Mac and it is on the machine's clipboard too, and the other way. Files dropped on the
machine's page in the app (or sent with `notvm ctl <disk> send`) arrive in its Downloads, files put in a folder on its desktop arrive in the Mac's Downloads, and
printing from the machine saves a PDF on the Mac (and opens it in Preview, if you ask for that). All of that goes through one small web
server that notvm runs on the machine's gateway address (`10.0.2.2`, ports 81 and 631), and one script that the machine
runs. Nothing is on unless you ask for it, and nothing is added inside the machine unless you run the line below there.

## Turn it on

On the Mac: start the machine with `--helper` (the app's "Share the clipboard and files") and, for the printer,
`--printing`. See [clipboard and files](command-line.md#clipboard-and-files) and [printing](command-line.md#printing)
for what each does.

## One line, once

In the machine, in a terminal on its desktop:

```sh
curl -s http://10.0.2.2:81/linux.sh | sh -s install
```

or, in Windows PowerShell:

```powershell
$NotvmMode = 'install'; irm http://10.0.2.2:81/windows.ps1 | iex
```

That is all. The helper starts now and again each time you sign in. A `--stealth` machine has another gateway address,
which notvm prints when it starts; use that in place of `10.0.2.2`.

Without installing, run the same line without `-s install` (or without `$NotvmMode = ...;`): the helper then runs in
that window until you close it.

To see what a line would do without doing it, add `--dry-run` (`sh -s install --dry-run`) or, in PowerShell, set
`$NotvmDryRun = 1` first. `--no-start` (`$NotvmNoStart = 1`) leaves out starting or stopping anything, and
`--no-printer` (`$NotvmNoPrinter = 1`) leaves the printer alone.

## What `install` adds

Everything is in your own account; nothing needs an administrator, except possibly adding the printer.

| Where | What | For |
| --- | --- | --- |
| Linux: `~/.local/share/notvm/helper.sh` | a copy of the script | what runs |
| Linux: `~/.config/autostart/notvm-helper.desktop` | an autostart entry | starts it with the desktop session |
| Linux: `~/.config/systemd/user/notvm-helper.service` | a user unit, enabled | the same, and starts it again if it stops |
| Linux: `~/.local/share/notvm/printer` | one word, the printer's name | so that `uninstall` removes that printer and no other |
| Linux: `~/.local/share/notvm/power-before` | one word, a power profile; only while the helper is following the Mac's Low Power Mode | the profile to go back to |
| Windows: `%LOCALAPPDATA%\notvm\helper.ps1` | a copy of the script | what runs |
| Windows: `HKCU:\Software\Microsoft\Windows\CurrentVersion\Run`, value `notvm-helper` | a per-user startup entry | starts it when you sign in |
| Windows: `%LOCALAPPDATA%\notvm\printer.txt` | the printer's name | so that `uninstall` removes that printer and no other |
| a printer called `Mac` (Linux, `lpadmin -p Mac -E -v ipp://10.0.2.2:631/ipp/print -m everywhere`) or the one Windows names (`Add-Printer -IppURL http://10.0.2.2:631/ipp/print`) | a network printer | printing; only if the machine runs with `--printing`, and left alone if a printer of that name is already there |

Running, the helper also makes a "To Mac" folder (with "Sent" inside) on the desktop, and the machine's Downloads
folder if it has none. Two helpers never run at once: a second one says it is already running and ends.

## Take it away

Run the line again with `uninstall` in place of `install`:

```sh
curl -s http://10.0.2.2:81/linux.sh | sh -s uninstall
```

```powershell
$NotvmMode = 'uninstall'; irm http://10.0.2.2:81/windows.ps1 | iex
```

That stops the running helper, and removes every item of the table above, the printer if it was `install` that added
it, and the "To Mac" folder if nothing of yours is in it. Files in Downloads, and files in "To Mac", are yours and stay.
If the machine can no longer reach the Mac's server (the script is fetched from it), delete the items by hand; the table
lists them all.

## The clock (Linux)

A machine's clock stands still while the Mac sleeps and while the machine is suspended. Afterwards it is behind until
something sets it, and a time service can do that only if it reaches its server. The script can instead set it from the
machine's clock chip, which follows the Mac. Setting a clock needs the administrator, so this is apart from `install`:

```sh
curl -s http://10.0.2.2:81/linux.sh | sudo sh -s clock          # turn it on
curl -s http://10.0.2.2:81/linux.sh | sudo sh -s clock-remove   # take it away
```

It adds `/usr/local/lib/notvm/clock.sh` (a copy of the script) and `/etc/systemd/system/notvm-clock.service`, and needs
systemd. On NixOS, where that folder is read-only, the service goes to `/etc/systemd/system.control` with a link in its
`multi-user.target.wants`. Twice a second the service checks whether the chip has moved on further than the time the system has been
running, and sets the clock forward by the difference, then once more at the chip's next second to get the fraction
right. A gap of a second or two may go unseen, since the chip counts whole seconds. A clock set by hand or by a time server is left alone; it never
sets the clock back. There is no such mode for Windows.

A chip alarm cannot do this without the service: Linux takes the time from the clock chip when it starts and when it
wakes from a sleep of its own, and neither a Mac's sleep nor a suspend is one.

## Low Power Mode (Linux)

While the Mac is in Low Power Mode the running helper keeps the machine to the `power-saver` profile, and puts its own
profile back afterwards, or when the helper stops. It needs `power-profiles-daemon` or `tuned-ppd` in the machine, as
GNOME and KDE desktops usually have, and does nothing without. A profile you pick in the machine meanwhile stays, and a
machine that was saving power already is left so. The service lets only someone at the machine's desktop switch
profiles, so a helper run over ssh changes nothing. This goes by the Mac's setting alone, whatever the app's **Ease
machines off** says.

## What it is safe against, and what it is not

- Web pages in the machine cannot use it: it wants a header they may not send without the server's leave, and the
  address asked for must be the gateway's own.
- What a password manager marks as secret (`ConcealedType`, `TransientType`, `AutoGeneratedType`) is not handed over.
  A program that does not mark its secrets is not recognised:
  a password copied from such a program does reach the machine, so keep the helper off a machine you do not trust.
- Anything running in the machine can read what the Mac copies, set the Mac's clipboard (each time is logged, and now
  and then shown as a notification), add files to the Mac's Downloads (marked as downloaded, never over another file,
  at most 512 MiB each, 2 GiB and 200 files a run; a file that cannot be marked as downloaded is not kept, and the
  reason is logged), show notifications (at most one in 2 seconds, titled "From the machine: …", control and
  direction-changing characters removed, 60 characters of title and 240 of text), and print. To change the limits on
  files, set `NOTVM_DOWNLOAD_MAX_FILE_MIB`, `NOTVM_DOWNLOAD_MAX_RUN_MIB` or `NOTVM_DOWNLOAD_MAX_FILES` in the
  environment `notvm` is started with (0 is no limit). The server takes at most 32 connections and 100 requests a second.
- Whatever is printed must begin as a PDF, a JPEG or a PNG does, or it is refused before it is saved or reaches the Mac's
  print system.

## What can be seen from inside the machine

The helper exists to put a program in the machine, so it can be found. A program or person looking in the machine can
see:

- the files and the startup entries of the table, the "To Mac" folder, and the printer called `Mac`, whose make and model
  is "notvm Mac printer";
- a `sh` or `powershell.exe` process running the script, and `curl` processes (Linux) or web requests (Windows) to the
  gateway on port 81, about every second, and to port 631 when printing;
- on Linux, `dbus-monitor` and the clipboard tools (`wl-paste`, `xclip`) started often;
- the server's own answers on those ports, which a guest that knows the address can request.

None of this is hidden, and `--stealth` does not hide it: it changes the gateway address, not the script. Use the helper
on machines where being found does not matter, and `uninstall` it, or never install it, where it does. The Mac's own
typing of its clipboard (Command+V) and dropping files with `notvm ctl <disk> send` need no program in the machine, but
the typing is seen as keystrokes and `send` needs the helper.

## What has been tried

In the [lab machine](lab-vm.md) (Debian 13, Openbox on X11, xclip and CUPS installed by hand) on December 16:

- `install` and `uninstall` by the one line. `uninstall` took away the files, the unit, the printer and the running
  helper.
- Text both ways, with non-ASCII; pictures both ways; a text marked as secret did not reach the guest. The Mac side of
  this was a private pasteboard (`NOTVM_PBOARD`), not the clipboard itself.
- A file and a folder dropped with `notvm ctl … send`, a file put in "To Mac", and a notification (written to a file
  on the Mac with `NOTVM_NOTICES`, not shown).
- `lp` to the printer `Mac`: the PDF arrived in `~/Documents/notvm Prints`. Preview was kept closed
  (`NOTVM_PREVIEW=0`), so opening it was not tried.

That found four faults, fixed now: dropped files never arrived on Linux; `lpadmin` was not found, so no printer was
added; uninstalling left `dbus-monitor` running; and notvm itself could crash (two threads on the pasteboard at once),
mostly as a guest's desktop came up with the helper running.

What to expect:

- The autostart entry and the systemd unit need a desktop that runs one of them. Openbox on Debian runs autostart
  entries only with `python3-xdg` installed, and the unit waits for `graphical-session.target`, which it does not
  reach; without the package the helper is not started again at the next sign-in. With it, it was, after a reboot.
- After the machine resumes from being suspended, something copied on the Mac can take up to 40 seconds to arrive:
  the helper is still waiting on a request made before.

The `clock` mode, in the same machine with no time server reachable: after a suspend of about a minute the clock was
61 seconds behind as the machine resumed and correct 12 seconds later, and `clock-remove` took both files away. A real
sleep of the Mac has not been tried: a suspend stands in for it.

On December 27, in the same machine with time synchronisation off, suspended and left for 39 seconds: with the service
the clock was right a few seconds after resuming, without it 41 seconds behind. This was with `/etc/systemd/system` made
a link into a read-only folder, as NixOS has it, and the service also started at the next boot from
`system.control`. NixOS itself has not been tried since this change.

Low Power Mode, the same day, with `power-profiles-daemon` and the helper in the desktop session: the profile went to
`power-saver` and back, one picked meanwhile stayed, and stopping the helper put the profile back. A file named by
`NOTVM_LOW_POWER` stood in for the Mac's setting, which has not been tried.

### A USB stick made of files

Without the helper, files can go in on a [USB stick made of them](command-line.md#a-usb-stick-made-of-files). The
app makes one for files dropped on a machine's page, and Eject USB Sticks (Machine menu, command palette, the page's
Storage and access) pulls them all out.

In the lab machine on December 24, started headless with `--sandbox` and `--gpu` (no 3D, no window), with
`notvm ctl … usb-stick`:

- The guest saw a disk each time (`lsblk`: a SanDisk Cruzer Blade, one vfat or exfat volume labelled `NOTVM`, no
  partition table), read-only unless `--writable`. **Nothing mounted or showed it by itself**: this Openbox desktop has no
  file manager and no `udisks2`, so it was mounted by hand with `sudo mount`. Whether GNOME, KDE or another desktop with
  an automounter shows it has not been tried.
- A text file; three files with spaces, accents and an emoji in their names; a folder with a hidden file, an empty file
  and an empty folder; 1 GiB; and 4.5 GiB (exFAT): names and SHA-256 sums the same as on the Mac. 1 GiB of random data
  was ready in under a second. The image on the Mac takes about as much room as what is in it (runs of zeros take none)
  and was gone as soon as the stick was ejected.
- FAT32 keeps the Mac's local time with no time zone, so a guest set to another zone shows the files' times shifted.
- A second and third send added sticks of their own, and the first stayed whole and mounted. The fourth was refused,
  `no USB port is free`: the machine has six USB 2 ports, and the keyboard, the tablet and the mouse beside it take
  three. The network adapter of `--nic usb` (every Windows machine in the app), `--camera`, `--gamepad`,
  `--fingerprint`, `--usb-image` and `--usb` each take one more.
- `usb-stick eject` pulls every stick out at once, mounted or not. A mounted one then reads as errors until unmounted.
- Ejecting in the guest does **not** free the port or delete the image. After `eject` the disk is still listed and can be
  mounted again; after the guest removes the device (as "safely remove" does) it is gone from the guest, but it still
  counts against the three until `usb-stick eject`.
- Suspending, shutting down and a restart of the guest all delete the image. After resuming, the guest sees the stick
  pulled out, and `usb-stick eject` says there is none.
- A writable stick: the guest changed, deleted and added files; the Mac's files were not touched.
- A `notvm` killed outright (both its processes, `kill -9`) leaves the image in its temporary folder, and the next
  sandboxed machine to start deletes it.

The helper's `send`, in the same machine with the script run from a terminal line, not installed: a text file, the three
names above, the folder and 1 GiB of random data arrived in `~/Downloads` with the same SHA-256 sums; a file sent again
got a new name. `ok` from `send` means the file is waiting for the helper, not that it has arrived.

## What has not been tried

A USB stick on a desktop with an automounter, in Windows or macOS guests, dropped on the app's page or on a window, or
of files in folders that macOS asks permission for (Desktop, Documents, Downloads). Windows: the script is parsed and dry-run with PowerShell for Mac only, so the Run key, `Add-Printer` and the
printer's driver choice are untested. On Linux, desktops on Wayland other than KDE Plasma, KDE in this round of tests,
dragging onto the window itself (the same code as `send`), and printing on paper.
