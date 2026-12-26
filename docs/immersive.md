# Immersive mode

The machine takes a whole display and the whole keyboard, as if it were what the Mac runs.

## Using it

Press **⌃⌥↩** in the machine's window, choose Machine › Enter Immersive Mode in the app, turn on "Start in immersive
mode" for a machine, or from a terminal:

    notvm ... --window --immersive
    notvm ctl <disk> immersive on|off

| Shortcut | Does |
| --- | --- |
| ⌃⌥↩ | leave immersive mode (or enter it) |
| ⌃⌥P | pause, and carry on |
| ⌃⌥Q | press the power button; a second time cuts the power |

Every other key goes to the machine. In the app each machine has its own three shortcuts, changed on its Display
page. On the command line, give `--shortcuts immersive=ctrl+option+return,pause=ctrl+option+p,shutdown=ctrl+option+q`. Each takes two of Control,
Option and Command.

**Getting out** does not depend on the system inside: the shortcuts are handled by the window. If notvm itself hangs,
⌘⌥⎋ (Force Quit) is never sent to the machine.

## The screen

The guest is given the display's own pixels, up to 6144 × 3456, and is told again when the display or its scaling
changes. On a notched display the strip beside the camera stays black. To give it to the guest as well, turn on "Use
the space beside the notch" on the machine's Display tab (`--fill-notch`); what the guest draws behind the notch itself cannot be
seen. A Retina display's pixels are fine, so set the
system inside to 200% once; it remembers.

Choose the display on the machine's Display tab (`--immersive-display "Studio Display"`); otherwise it is the one the window is on. If
that display is unplugged, the window's current one is used.

## Screen edges and hot corners

The machine has a tablet, which says where the pointer is, and an ordinary mouse beside it. In immersive mode, motion
that goes on into an edge the pointer is already on is sent through the mouse. KDE needs it: it moves its pointer a
pixel back from the edge and waits to be pushed again, and a tablet held still says nothing new.

Tried on KDE Plasma 6.3.6 (Debian 13, `--3d`, 1920×1200) without a window, moving the pointer with
[`notvm ctl`](command-line.md): `move` for the tablet, `push` for the mouse beside it.

| At the top left corner (Overview) | X11 | Wayland |
| --- | --- | --- |
| Tablet only, moved there and left | no | no |
| Tablet only, moved about within a few pixels of the corner | not tried | yes |
| One push, or three within a few hundredths of a second | no | no |
| Two pushes 200 ms apart, or pushing for about half a second | yes | yes |

With Overview moved to the left edge, pushing there opened it on X11 where the tablet alone did not. On Wayland the
change of edge did not seem to take effect, so an edge other than the corner is untried there.

`push` hands its motion straight to the same virtual mouse as immersive mode, but it does not go through the window.
**Still to be tried on a real display:** that macOS goes on reporting motion while the pointer is held at an edge, that
the pointer no longer freezes there, and that the corners work with a trackpad.

## Permission

Sending macOS's own shortcuts (⌘Tab, ⌘Space, ⌘Q, ⌃arrows) to the machine takes **Accessibility** permission, in
System Settings › Privacy & Security. notvm asks the first time. Without it immersive mode still works, but macOS
keeps some shortcuts to itself and the pointer can leave for another display; allowing it later takes effect within a
second. No entitlement or other permission is added.

## What it does not do

| Asked of such a mode | Why not |
| --- | --- |
| Rotate, three-finger swipes, force click | The machine has a keyboard and a pointer, no touchpad. Scrolling, sideways too, does reach it, and a pinch arrives as Control and the wheel. |
| Shared clipboard with nothing set up | Needs the [helper](sharing.md): `--helper` (in the app, "Share the clipboard and files") and one line run once in the machine. With it the clipboard is shared as in a window. |
| Play, pause and skip keys in the machine | The virtual keyboard has volume, brightness and microphone mute keys only (from hardware revision 5). Play, pause and skip stay with the Mac. |
| Following the Mac's keyboard layout | Keys are sent by their place on the keyboard; choose the layout inside (see [keyboard layouts](command-line.md#keyboard-layouts)). |

Shared folders (`--share`) and sound, which follows the Mac's output device, work as in a window.

## Testing by hand

1. **Enter and leave.** Start a Linux machine to its desktop. Press ⌃⌥↩: menu bar, Dock and title bar go, the guest
   redraws at the display's size and a note shows the shortcuts. Press it again: the window, its place and size, the
   Dock and the menu bar are as before, and the guest has its old resolution.
2. **Shortcuts.** In immersive mode press ⌘Tab, ⌘Space, ⌘Q, ⌘W and ⌃←. The Mac does nothing; the guest sees them
   (`libinput debug-events` or `wev` shows them in Linux). Press ⌃⌥P twice, then ⌃⌥Q.
3. **Pointer.** Push the pointer into every corner and toward any other display: it stays, and no hot corner of the
   Mac's fires. It does not freeze at an edge: it slides along it and leaves it at once. In KDE Plasma, pushing into the
   top left corner opens Overview.
4. **Gestures.** Scroll up, down and sideways with two fingers.
5. **Displays.** With a second display, choose it on the machine's Display tab and start the machine: it fills that one. Unplug it
   while immersive: the window moves to the other display and the guest resizes.
6. **Sleep.** While immersive, close the lid or choose Sleep, then wake: no key is stuck, and the mode is as it was.
7. **Losing focus.** Press ⌘⌥⎋ and cancel: the keyboard works normally in that dialog and returns to the machine
   when its window is clicked.
8. **Permission denied.** Turn notvm off under Accessibility, enter immersive mode: the note says how to allow it,
   and ⌃⌥↩ still leaves.
9. **A stuck guest.** Run `echo c > /proc/sysrq-trigger` as root inside, then press ⌃⌥↩: the Mac comes back.
10. **Staying awake.** `pmset -g assertions` shows "notvm is in immersive mode" only while it is.
