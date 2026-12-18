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
