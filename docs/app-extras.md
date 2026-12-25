# Mac app extras

Small per-machine conveniences in the app. Nothing is installed in the guest, and every one is off or invisible until
used. They only look at what the Mac already sees of the machine: its screen, and the processor time it uses.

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
not watched. The first notification asks the Mac for permission, as the "machine has stopped" one (**Tell me when a machine stops or a download ends** in Settings, for a machine that has ended) does.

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
`scripts/appintents-protocols.json`) and runs Apple's `appintentsmetadataprocessor` over them into
`Contents/Resources/Metadata.appintents`, before the app is signed. If that fails the build goes on and prints a warning.

What was tried: the same commands, run by hand on a scratch release build of this checkout, wrote the metadata with the
five actions and `MachineEntity`, and the phrases of `NotvmShortcuts`. What was not tried: `build-app.sh` itself was
not run after this change, and no built app has been opened in Shortcuts or Spotlight, so it is not known that they
list the actions (Shortcuts may also want the app to have been launched once, and to be in `/Applications`).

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
- **Dock menu**: right-click the Dock icon for each machine, with Start, Resume, Shut Down or Show Window.
- **Pin and tags**: a machine can be pinned and given tags; the page remembers when it last started.
- **Undo**: taking a machine off the list keeps its disk, and a notice at the foot of the window offers Undo, which
  lists it again in its place under the same number.
- **Notices**: after a snapshot, a copy or an export a notice says so, with a link to see it.

## New machines

The New Machine sheet names itself from the system (“Debian”, then “Debian 2”, and so on up to a free name), says why
Create is off, and can set cores and memory. A machine's page has a short checklist (install the system, set up SSH,
take a first snapshot), ticked from what the app can see: the size of the disk, the forwarded ports and the
snapshots. Nothing is asked of the machine. It goes away once done, or when hidden.

## Snapshots

Snapshots show when they were made, as a list or as a timeline (the choice is remembered). A suggested name is the day
and a calm word, the first not already taken. A running machine cannot be snapshotted: shut it down or suspend it first.

## Filming, sending files and the machine's menu

- **Film the screen**: from the machine's header, or `notvm ctl <disk> record`; an MP4, with the machine's sound if
  chosen.
- **Send files**: drop files or folders anywhere on a running machine's page, or use Send Files in the Machine menu.
  With the guest helper on and answering they go to its Downloads; otherwise a machine with USB gets them on a USB
  stick, and a notice says which.
- **The machine’s menu** (right-click in the sidebar, or the Machine menu) has Start or Resume, Pause, Shut Down,
  Suspend, Rename, Duplicate, Take Snapshot, Export…, Show Disk in Finder, Copy ssh Command, Report a Problem and
  Remove…, each with help text.

## Settings

Settings groups its options and ends with **Reset All Settings…**, which asks first and puts back the choices made in
Settings. It does not forget where the app last was, that the welcome was seen, or what the updates remember.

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
| ⌘1 to ⌘6 | The parts of a machine's page |
| ⌘? | Documentation |

The full list, including the keys inside a machine's window and in immersive mode, is in Help, Keyboard Shortcuts.
