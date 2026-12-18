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

## Tell me when it goes quiet

On a machine's page, **Tell me when it goes quiet** (off by default) sends a macOS notification when the machine has
been busy for a minute or more and is then idle for the minutes you set: an install that finished, a build that ended.
The app reads the machine process's processor time once a second and smooths it over about half a minute; busy is a
quarter of the machine's cores or more, idle is under a twentieth. Said once, then again only after it has been busy.
It sees the processor only, so a machine that waits on the network or the disk can look idle. A paused machine is
not watched. The first notification asks the Mac for permission, as the "machine has stopped" one does.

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
