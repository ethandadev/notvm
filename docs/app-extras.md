# Mac app extras

What the app adds around your machines, beyond starting and stopping them. Nothing is installed in the guest. Where the app
watches a machine, it looks only at what the Mac already sees of it: its screen, and the processor time it uses.

## Snapshot pictures

When a snapshot is made (by hand, on a schedule, or before a restore), the app copies the machine's last picture of its
screen next to it, as `<disk>.snapshots/.pictures/<name>.png`, and shows it beside the snapshot. The machine is off
when a snapshot is taken, so this is how the screen looked when it last ran, or when it was suspended (the app takes one
more picture just before a suspend). A snapshot made before the machine was ever watched has none. The folder starts
with a dot, so `notvm snapshot list` does not mistake it for a snapshot; deleting a snapshot in the app deletes its
picture. A picture can show whatever was on the screen: it stays on the Mac beside the disk, and goes with a copied
folder.

## Tell me when it finishes working

On a machine's page, **Tell me when it finishes working** (off by default) sends a macOS notification when the machine has
been busy for a minute or more and is then idle for the minutes you set: an install that finished, a build that ended.
The app reads the machine process's processor time once a second and smooths it over about half a minute; busy is a
quarter of the machine's cores or more, idle is under a twentieth. Said once, then again only after it has been busy.
It sees the processor only, so a machine that waits on the network or the disk can look idle. A paused machine is
not watched. The first notification asks the Mac for permission, as the ones about stopped machines do (see [Notices and
notifications](#notices-and-notifications)).

## Suspend by itself

**Suspend by itself** on a machine's page (Linux and Windows machines; never by default) suspends the machine, as
Suspend does and with a notification saying why, when it has been

- **idle**: the same processor-time reading as above stays idle for the minutes you set, or
- **out of sight**: none of its windows has been on the screen for those minutes, however busy it is. A window that is
  closed, minimized, hidden or on another desktop is out of sight. It is the Mac's window list, matched by the machine's
  process and the processes it started. A machine whose window was never found does not count as out of sight (it
  would otherwise be suspended at once), so one that opens no window or whose window belongs to another process is
  never suspended this way. Closing a machine's own window asks the guest to shut down, as before; this is for the
  windows you only hide.

A try that fails is made again five minutes on. Input (keyboard and mouse) is not looked at, nor the battery.

## Suspend when the Mac is idle or its battery is low

Also on a machine's page, for Linux and Windows machines, off by default:

- **Suspend when this Mac is idle**: suspends the machine when the Mac has had no keyboard or mouse input for the
  minutes you set (5 to 480; 30 to start with). The time is the system's own idle time.
- **Suspend when the battery is low**: suspends it while the Mac runs on its battery at or below a percentage (5 to 50;
  20 to start with).

A low battery counts first. A machine that has run for under two minutes is left alone, so resuming one on a low
battery does not suspend it again at once. Throwaway machines are never suspended. Tried only in unit tests, not on an
unplugged Mac.

## Shortcuts, Spotlight and Siri

notvm offers five actions to the Shortcuts app: **Start Machine**, **Shut Down Machine**, **Suspend Machine**,
**Resume Machine** and **Take Snapshot**. Each takes a machine, picked by name from the list the app has open. Typing a
name finds the machine called that, then those whose name starts with it, then those that hold it, ignoring capitals
and accents.

The actions run inside the app, so notvm has to be open: otherwise they say so and do nothing. They also say why
when they cannot do what was asked (the machine is already running, is a template, is being worked on, or, for a
snapshot, is running: a snapshot is of a machine that is off). Phrases such as “Shut down Arch in notvm” are given to
Spotlight and Siri by `NotvmShortcuts`.

The code is in `Intents.swift`. Shortcuts and Spotlight find App Intents by a `Metadata.appintents` folder in the app's
Resources, which Xcode's build step makes and `swift build` does not. `scripts/build-app.sh` makes it: it builds with the
compiler writing down constant values of the intents (`-emit-const-values`, for the protocols in
`scripts/appintents-protocols.json`), runs Apple's `appintentsmetadataprocessor` over them into
`Contents/Resources/Metadata.appintents`, before the app is signed, and checks that every intent of the sources is in
what was written. If that fails, a build for your own Mac goes on with a warning, and a release build stops.

The two build systems of SwiftPM keep the compiler's notes in different places. 1.0.0's script knew only the newer one,
so with Swift 6.2 and 6.3 (CI's Xcode 26.6) it made an app without the actions. `build-app.sh` was run whole with
Xcode 26.0.1 (Swift 6.2) and with Xcode 27.2 (Swift 6.4), and both apps had the five actions; so has the released
1.0.0. What was not tried: no built app has been opened in Shortcuts or Spotlight, so it is not known that they list the
actions (Shortcuts may also want the app to have been launched once, and to be in `/Applications`).

## The Dock icon shows the screen

While exactly one machine runs (or, with several, the one whose page is open), the app's Dock icon shows a small
picture of that machine's screen in a frame, with the count badge on top as before. The picture is asked for at most
every four seconds, the same way the overview asks for its pictures, and the plain icon comes back when nothing runs.

To turn it off, with no setting for it:

```
defaults write dev.ethanda.notvm dockPictureOff -bool true
```

Remove the key (`defaults delete dev.ethanda.notvm dockPictureOff`) to turn it back on. The drawing is tried in unit
tests; the real Dock is not.

## The sidebar

- **Search**: Command-F, then type. Every word has to be found in the machine's name, its system or its state (“win
  run” finds the running Windows machine). Capitals and accents do not matter.
- **Rename**: F2 or Rename in the machine’s menu; Return confirms, Escape cancels. A blank or unchanged name changes nothing.
- **Start or resume**: Return on the selected machine. Double-click shows its window.
- **Pin, tags, color and symbol**: pin a machine to keep it at the top. The color and symbol you choose also show in the
  Dock menu and the menu bar. Search finds tags too,
  and the words in a machine's notes.

## New machines

The New Machine sheet names itself from the system (“Debian”, then “Debian 2”, and so on up to a free name), says why
Create is off, and can set cores and memory. A machine's page has a short checklist (install the system, set up SSH,
take a first snapshot), ticked from what the app can see: the size of the disk, the forwarded ports and the
snapshots. Nothing is asked of the machine. It goes away once done, or when hidden.

## Snapshots

Snapshots show when they were made, as a list, a timeline or a tree of pictures (the choice is remembered). Any can be
renamed or given a note; one the app took by itself is no longer deleted by itself once it has a note. A suggested
name is the day and a calm word, the first not already taken. A running machine cannot be snapshotted: shut it down or
suspend it first.

## Safe Start

**Safe Start** starts a machine that is off once with the plainest settings that still show a desktop: 1280 × 800, one
monitor, no 3D or Vulkan, no microphone, camera, USB devices or developer options, not full screen or immersive. It is
in the More menu of its page, in Machine › Window and Screen Size, in the command palette (type “safe”), and on the
message about a machine that stopped with an error within a minute of its start. The saved settings are not changed, the
page says so for as long as the run lasts, and the next start is an ordinary one. What the machine is made of stays:
firmware and its variables, disks, TPM, Secure Boot, network card and its address, hardware and serial numbers, the
installer and the shared folder. What the setup screen (F2) kept for the disk still applies.

A suspended machine is not offered it, as its saved state fits only what it was suspended with. A safe start that is
suspended resumes as a safe start with the hardware it had, whatever was changed on its page since; it cannot be forked.
Of what is typed under **More options**, only what says what the machine is (`--mac`, `--no-tpm`, `--stealth` and the
like), keeps it from the network or throws its changes away is kept. A date set for the machine's clock is not. The
engine was given the arguments of a safe start, without the window: Debian boots, and finds the same firmware tables,
TPM measurements, serial numbers and network address as in an ordinary start.

## A setting that keeps a machine from starting

When the engine refuses one of the options the app gave it, the message names the setting as the machine's page does
(“Resolution: 3456 × 2234 is not a size this machine can start with.”) and has a button that opens that part of the
page. Covered: resolution, monitors, processor cores, memory, cores to use, network card, pointer, game controller,
speed limits, port forwarding, MAC address, USB device, and anything typed under **More options**. Any other complaint is
shown as the engine said it. Tried only in tests, with a script in the engine's place.

## Start again what was running

**Start again what was running when you quit**, under Startup in Settings, off until turned on: when notvm next opens it
starts, or resumes, the machines that were running when it was quit, whether quitting suspended them, shut them down or
left them running. One left running is started only if the Mac has been restarted since; otherwise it ended by itself. One
that stopped with an error is not started again, nor is a throwaway machine. It acts once for each quit: after a crash or
a force quit of notvm, nothing is started. A machine's own **Start when notvm opens** is apart from it and starts that
machine every time; a machine with both is started once. An encrypted machine whose password is not in the Keychain is
treated as **Start when notvm opens** treats it. Tried only in tests; quitting itself was not.

## Start Pinned

**Start Pinned** starts every pinned machine that is off and resumes every suspended one. It is in Machine › All Machines,
in the command palette, under Pinned in the menu bar's menu and in the Dock menu. It is off when nothing is pinned or all
of the pinned ones run; a template is left out. A machine that cannot be started does not stop the others, and each that
could not is said. As with Start, the app makes no check of its own that the Mac has memory for them all. Tried only in
tests.

## Restart, and changes that wait

- **Restart** (Machine menu, Power menu, command palette, menu bar, Dock menu) asks the system to shut down, then starts
  the machine again. It never cuts the power: a system that has not shut down in 90 seconds is left as it is.
- **Changes are waiting**: settings changed while a machine runs apply at its next start. Its page says so, with
  **Restart…**.
- **Shut Down, Snapshot and Start Again**, on the Snapshots tab of a running machine, does the three in a row. If the
  system does not shut down, no snapshot is taken.
- **Suspend All**, **Pause All** and **Shut Down All** are in Machine › All Machines when two or more machines run.
  Quitting offers **Suspend and Quit** when every running machine can be suspended.
- A system that has not acted on **Shut Down** in 90 seconds is said at the foot of the window, with **Force Stop…**,
  which asks first. The power is never cut by itself.

- **Pause All**, beside them and in the menu bar, the Dock menu and the command palette, holds every running Linux and
  Windows machine where it is. Once all are paused it reads **Resume All**. A macOS machine goes on.

These are checked by tests. They have not been tried with a real guest in the built app.

## Fork, drives and shutting down later

On a running Linux or Windows machine:

- **Fork…** (More menu) writes its memory and copies its disk, and lists a second machine that carries on from that
  moment when it is started. It keeps the first one's names and network address; forwarded ports stay with the first.
  Not for a machine with a second disk, a drive it can write to, or one that throws its changes away.
- **Drives** (General tab) attaches a disk image as a USB stick or an `.iso` as a CD, and ejects it. A drive is gone after
  a restart or a suspend. Ejecting one the machine can write to asks first.
- **Shut Down Later** waits 30 minutes, an hour, two hours, or until the machine has finished working. It warns a minute
  before, with Cancel, and never cuts the power. It is forgotten when notvm quits.
- **Mute** (More menu) silences it on the Mac. The machine is not told, and a recording keeps the sound.
- **Address** (its page) is the machine's own address on its network, with Copy and what it is good for. A machine with
  a fixed address shows none.

Fork, drives and the address were tried with Debian guests, without a window; the rest only in tests.

## Encrypted machines

**Encrypt the disk**, in New Machine, is for a disk the app makes empty. Starting such a machine asks for the password, which
can be kept in your Keychain, and **Change Disk Password…** is in the machine's menu. The app keeps no picture of its
screen. [What is protected, and what is not](encryption.md)

## x86-64 programs

**Run x86-64 Programs…**, in the Machine menu, sets a running Linux machine up with box64 or FEX-Emu over ssh. It says
first what it would install, can check that it works, and can take it off again. [What was tried](x86-programs.md)

## Send to Another Mac

**Send to Another Mac…** in the File menu copies a machine that is shut down or suspended straight to another Mac running
notvm on the same network. Only while that window is open does notvm look for other Macs or can be found by them. The
receiving Mac shows a six-digit code, which you type on the sending one; what follows is encrypted. If the connection
drops, sending again goes on from what already arrived.

The original stays, and its page says where the machine was sent. Do not run both: they are the same machine to a
network. A saved state goes along only to the same chip and version of notvm; otherwise you are asked whether to send the
machine as if its power had been cut. What cannot go, such as snapshots, a shared folder or a second disk outside the
library, is named first. A machine that is offline or limited to this Mac stays so. One on the private network arrives
offline; turn Offline off to put it on that network.

This was tried in tests between two libraries on one Mac, not between two Macs. Its window was drawn by
tests and looked at, not used by hand.

## Input and Network

The Input tab has the keyboard layout inside the machine, the trackpad as a touchpad, a game controller (an
ordinary one, or an Xbox 360 one with rumble) and a
[fingerprint reader](fingerprint.md) answered by Touch ID, with which the machine runs outside the sandbox. The Network
tab says what the machine reaches: everything this Mac does, only this Mac, or only the other machines set so. On that
last network nothing gives out addresses, so they are set by hand inside. It can also be offline or slowed down.
**Advanced** there copies the command that puts the machine on your own network, which needs an administrator; the app
does not run it.

## Storage

**Storage**, in the Window menu, lists what notvm takes on the Mac: machines, disks no machine uses, installers and
imports and transfers that did not finish. Only what nothing uses can be moved to the Trash there. A snapshot, copy or export that
would not fit is said before it begins, with the room it needs.

## The console

The Console tab has a find bar (⌘F), and stays where you are reading while new lines come in.

## A look at the screen

- **Quick Look**: Space on a machine in the sidebar or on its card, or ⌘Y. The picture is live while the machine runs, and
  the last one seen while it is off. Return goes to the machine's page.
- **Float Small Window** (Machine › Window and Screen Size) keeps a running machine's screen in a small window over
  everything else. You can only look at it; click it to go to the machine's own window.
- **Copy Screenshot** and **Save Screenshot** show a small picture in a notice. You can drag it out or share it.
- **Copy Screenshot in 5 Seconds** (Machine › Pictures and Recordings) leaves time to open a menu in the machine first.
  Its notice has Cancel.
- **Copy Text from the Screen** (Machine › Pictures and Recordings) reads the text on a machine's screen with the Mac's
  own text recognition and copies it. Nothing leaves the Mac. If a QR code there leads to a web page, the notice names
  the host and offers **Open Link** and **Copy Link**; it is never opened by itself.
- **Keep on Top** (Machine › Window and Screen Size, and the More menu) holds the machine's own windows above all others
  until the machine stops.
- **Processor** and **Memory** at the top of a running machine's page: click one to copy its figure.
- **Record the Screen** is in the More menu of a running machine's toolbar and in Machine › Pictures and
  Recordings, with or without sound. It writes an MP4, as `notvm ctl <disk> record` does.
- **A machine with several monitors**: in the Machine menu (and its ⇧⌘C and ⇧⌘S) and in the command palette, Copy
  Screenshot, Save Screenshot, Copy Text and Record are for the monitor whose window was last in front. In the machine's
  toolbar, in the menu bar item and from a `notvm://` link they are for the first. File names and notices say which
  display. One display is recorded at a time: meanwhile Record is dimmed and Stop names the display.

## Live Screen

Press ⌃⌥L in a machine's window, or choose **Freeze Live Screen** (Machine › Pictures and Recordings, or the More menu). The
picture freezes and everything on it can be touched, whatever the machine shows, with nothing installed in it: drag over
text and copy it with ⌘C, click a link to open it, click a phone number, e-mail or postal address to copy it, or hold the
pointer on an object in a photo to lift it out. Tab goes from link to link. Right-click a selection for Look Up and
Translate.

Hold the shortcut and the picture is live again when you let go; press it briefly and the picture stays until Escape, ⌃⌥L
or **Done**. It also stays if you have selected something. The machine keeps running meanwhile, and gets none of your keys
and clicks.

The picture is read on this Mac, kept only in memory, and wiped when it is let go. A link shows where it leads, and macOS
asks before your browser opens it. Two of Apple's own commands can send the words you selected, never the picture, to
Apple: Translate, unless its languages are downloaded in System Settings, and Look Up, for suggestions from the web. The
menu's entry is greyed out for a machine that an older notvm started, until it is started again, for macOS machines, and
on a Mac that cannot read pictures. A mouse that a game or the machine had is yours while the picture is frozen; click in
the machine to give it back.

## Keys the Mac would keep

**Send Keys**, in the Machine and More menus and the command palette, sends Print Screen, Alt-Tab, Alt-F4 and the Windows or
Super key, and to machines other than Windows also Control-Alt-F1, F2, F3 and F7, which change Linux's console.

## When something goes wrong

- When a machine's 3D memory is full, or a program in it loses its 3D, notvm says which and what to do: in a
  notification when its main window is not on the screen, and otherwise in a notice with **Show Console**. It reads
  the engine's lines in the machine's log, of which there are at most 40 about lost 3D in one run, so later trouble is
  not noticed. Programs are named as the machine names them, five at most in one run.
- The message about a machine that stopped with an error has **Open Log**, unless it already offers a crash report or
  the earlier settings.

Both, and Send Keys, Keep on Top and the reading of the screen, were tried in tests only, not with a real machine.

## Ports

On a machine's General tab you can add a port while it runs, and it opens at once. A port you remove closes when the
machine next starts. The usual web ports have **Open in Browser**, and there is an ssh command to copy.

## Sending files

Drop files or folders anywhere on a running machine's page, or use **Send Files…** in the Machine menu. With the
[guest helper](sharing.md) on and answering they go to its Downloads. Otherwise a machine with USB gets them on a
read-only USB stick. A notice says which. **Eject USB Sticks** pulls those sticks out again.

The helper's command, in the machine's settings, has a **Copy** button and one that types it into the machine. Nothing
runs there until you press Return.

**Send What You Copied** (Edit menu, a machine's More menu and the command palette) sends the files or the picture on
the Mac's clipboard the same way; a picture arrives as a PNG named after the time. It is grey when the clipboard holds
only text, which **Type Clipboard into Machine** is for. The clipboard is looked at only when such a menu or the palette
is opened. A picture that the helper has yet to fetch is kept until the machine stops.

## Copy Settings, Paste Settings

**Copy Settings** (Edit menu, a machine's menu in the sidebar, the command palette) takes a machine's processors, memory,
screen, sound, 3D, sharing, keyboard, pointer, devices, power and window choices. **Paste Settings…** gives them to a
machine that is stopped: it first shows what changes, old to new, and afterwards offers **Undo**. What that machine
cannot have, being another system or on a Mac with less, is left out and named. Never taken: the name, disk, system,
notes, tags, snapshots, network and ports, identity, serial numbers, passwords, or hiding that it is virtual.

## Downloads

An installer's download shows beside **Get an Installer**, as a card in All Machines and as a bar on the Dock icon,
with how much has come and about how long is left. One that would not fit on the Mac is not begun. The Mac stays awake
until it ends. Makers' signatures are checked with keys built into the app: over the list of checksums of Debian,
Ubuntu, Fedora 45, Archboot, FreeBSD 15.2 and OpenBSD 8.0 (nothing is downloaded if one is wrong), and over the image
of Alpine (which is deleted if it is wrong). Apple publishes none for macOS. An offered image says which it is. Keys'
and signatures' expiry dates are not looked at. This was not tried from the running app. An image that is built for Intel, going by its
name, is warned of but not refused: notvm runs ARM systems only.

After an install, when the machine has been shut down, its page asks once whether you want to eject the installer or take
a snapshot. Nothing is deleted.

## Notices and notifications

- A notice at the foot of the window says that a snapshot, a copy, an export or a download is done, with a link to it.
- **Tell me when a machine stops or a download ends**, in Settings, sends a macOS notification. Clicking one opens the
  machine's page, and it can have a button: Start, Resume, Suspend or Show Window.
- **Undo**: taking a machine off the list keeps its disk. The notice offers Undo, and the Edit menu can put the last one
  back later.

## The menu bar and the Dock

Both list your machines, pinned ones first, with the things you do most: start, resume, pause, suspend, shut down,
show the window, and New Machine. The menu bar item also shows how many are running, and a dot while one is working
hard. **Start in the menu bar**, under Open at Login in Settings, opens no window when notvm starts at login.

## Quick Look for exported machines

Space on a `.notvm` file in the Finder shows its last screen, name, system, processors and memory. A file exported by an
version before 1.1, or of an encrypted machine, has no picture. It has been seen with `qlmanage -p` and a test copy of the
extension, not yet in the Finder with the installed app.

## Settings

Settings groups its options and ends with **Reset All Settings…**, which asks first and puts back the choices made in
Settings. It does not forget where the app last was, that the welcome was seen, or what the updates remember.

Under **Keep the Mac awake while a machine runs**, once that is on, is **Only when plugged in**, off until turned on: on its
battery the Mac then sleeps as usual. It was not tried on an unplugged Mac.

**Copy Machine Details**, in Help, copies a machine's system, cores, memory, notvm's version and the Mac's model, for
a bug report.

## Show notvm from anywhere

Record a shortcut in Settings, Keyboard (there is none until then; it needs Command, Control or Option). Pressed in any
app, it brings the window of the machine last used to the front, and hides it again when it is in front; with no
machine running it shows notvm. A machine in immersive mode that has the whole keyboard receives the keys itself;
without that capture, it is taken out of immersive mode before it is hidden. A shortcut that another app, macOS or
notvm already uses is refused, though an app that does not hold its own exclusively cannot be told. It needs no
Accessibility permission.

## Keyboard shortcuts

In the app:

| Keys | What |
| --- | --- |
| ⌘N | New machine |
| ⌘O | Use an existing disk |
| ⌘K | Command palette |
| ⌘F | Search the sidebar |
| Return | Start or resume the selected machine |
| F2 | Rename the machine |
| Space | Look at the selected machine's screen |
| ⌘Y | Open or close Quick Look |
| ⌘R | Start or resume the machine |
| ⌘. | Shut the machine down |
| ⌘P | Pause or resume |
| ⌥⌘S | Suspend |
| ⌘S | Take a snapshot |
| ⌘D | Duplicate |
| ⌘E | Export as a file |
| ⇧⌘C | Copy a screenshot |
| ⇧⌘S | Save a screenshot |
| ⇧⌘R | Show the machine's disk in Finder |
| ⇧⌘W | Show the machine's window |
| ⇧⌘V | Type the clipboard into the machine |
| ⌘1 to ⌘8 | The parts of a machine's page |
| ⌘? | Documentation |

The full list, including the keys inside a machine's window and in immersive mode, is in Help, Keyboard Shortcuts.

## Tried since 1.0.0

Some of what the 1.0.0 release notes list as not tried, as far as it goes without a screen:

- **A Mac without Homebrew**, imitated: the released app's `notvm` started a Debian 13 machine while `sandbox-exec`
  refused every read under `/opt/homebrew` and `/usr/local` (with `--no-sandbox`, as one sandbox cannot go inside
  another). The machine booted and had its TPM, and the TPM's libraries came from the app. No library or helper in the
  app links to anything outside it and macOS. Not covered: the app itself, 3D, Vulkan and USB, and a real Mac that never
  had Homebrew.
- **Disks in other programs' formats**, written by `qemu-img` 10.0.13, not by VMware or VirtualBox: `notvm img import`
  gave the original's contents byte for byte from VMDK monolithicSparse, streamOptimized, monolithicFlat,
  twoGbMaxExtentSparse and twoGbMaxExtentFlat (3 GB), and from a monolithicSparse snapshot on its parent. At that
  time it refused VDI, VHD and VHDX; since 1.3 it reads them ([what was tried](command-line.md#disks-from-other-programs)).
- **Building without the App Intents flags**: the app builds (Xcode 27.2).
- **The welcome's film**: the released app's copy decodes to its end without an error (52.5 seconds, 1920×1080). It was
  not played in the app.

## A volume for each machine

A running machine with a sound card has **Volume on this Mac** on the General part of its page, beside its mute
button, and **Volume** in steps under Mute in its More menu. It sets how loud the machine is on the Mac, from silent to
full; the volume set inside the machine and the Mac's own stay as they are, the guest is not told, and a recording with
sound keeps the full level. The figure is kept for that machine and given to it again at each start. A machine that an
earlier notvm still runs offers no slider. In a terminal it is `notvm ctl <disk> volume <0-100>`
([command line](command-line.md#muting)). Tried in tests only, not by ear.

## How long a machine has been used

While a machine runs, the line under its name says how long it has been on since it was started ("On for 2 h 14 min"),
and the General part of its page says how long it has been **Used in all**. Time while it is paused or suspended, or
while the Mac sleeps, is not counted. The count is the app's: it is written into the list of machines about every five
minutes, at a pause, at a stop and as notvm quits, so a crash loses five minutes at the most. A machine left running
while notvm is closed is counted on when notvm finds it again (a pause made from a terminal meanwhile is not seen); one
that also stops before then, or that runs only while notvm is closed, is not counted. Copies, forks, machines made from
a template and imported machines begin at nothing. A template shows no figure.

## Paused before the Mac's disk is full

A write that finds no room fails inside the machine with a disk error, which can damage its files. While notvm is open
it therefore watches the volume of each running machine's disk and second disk. Below the warning limit it says so
once, in a notification and on the machine's page; below the lower limit it pauses the machine and says that, with the
buttons **Resume** and **Storage**.

| The volume holds | Warns below | Pauses below |
| --- | --- | --- |
| 8 GB | 1.6 GB | 0.8 GB |
| 64 GB | 5 GB | 1 GB |
| 250 GB | 12.5 GB | 2.5 GB |
| 500 GB and more | 15 GB | 3 GB |

The limit to pause at is a hundredth of the volume, between 1 and 3 GB (a tenth of a volume under 10 GB): a few seconds
of fast writing and what macOS needs for itself. The warning is a twentieth, between 5 and 15 GB (a fifth of a volume
under 25 GB). Room that macOS can free by itself counts as free. The looks are 30 seconds apart while there is much to
spare and 2 seconds near a limit.

**Resume** always works. If the room has not grown by then, the machine is not paused again at once: only when half of
what was free at that moment is gone, and not at all under 250 MB. Once there is half as much again as the limit free,
the usual limit counts again. The warning is said again once the room has been well above it and falls under it anew.

Nothing is watched while notvm is closed. A Mac machine is warned of but not paused, as the app cannot pause it.
Something that fills the volume by many gigabytes within seconds can still come first. Tried with made-up figures only:
no volume was filled.

## The Command key

Settings, Keyboard, **Command key** says what Command is in Linux and Windows: the Windows or Super key (the usual
choice), Control, Alt, or Automatic, which is Control with other keys and the Windows or Super key when pressed by
itself. It is one choice for all machines: it follows the hand on the Mac's keyboard rather than the machine. Running
machines change at once; one started by an older notvm changes the next time it starts. The keys of each way are in
[command-line.md](command-line.md) and on the shortcut sheet in the Help menu. The former switch "Command key acts as
Control", where it was on, reads as Control.
