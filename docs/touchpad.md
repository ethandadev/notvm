# The trackpad as a touchpad

`--pointer touchpad` (in the app: the machine's settings, "Trackpad as a touchpad") gives the guest a USB touchpad
instead of the tablet that follows the Mac's pointer. The guest is handed the fingers on the Mac's trackpad, up to five,
and does what it does for a laptop: moving the pointer, two-finger scrolling, pinching, three- and four-finger swipes,
tap to click, as its own settings say. Nothing is installed in the guest. It is off unless asked for, and the default
pointer is as it was.

The device reports as a Precision Touchpad, a HID digitizer (usage page 0x0D, usage 0x05) of 160 by 100 millimetres
with a button, as Windows' own driver and Linux's `hid-multitouch` both take: each finger has a tip switch, a contact
ID and a place, and there is the scan time, the number of fingers, the contact count maximum (5, a clickpad), the input
mode feature and Windows' 256-byte "device certification status" feature (report 0x44, vendor usage 0xC5). A touchpad
with fingers on it repeats its report every 15 ms, as real ones do, because Linux lets go of fingers it has not heard
of for a tenth of a second.

Like a mouse (`--pointer mouse`), the pointer is the guest's own and moves by the fingers, so the window captures the
Mac's pointer: click in the window, and press Control+Command to release it. The Mac's own scrolling and pinching are not
sent then (the guest has the fingers). Pressing the trackpad presses the guest's pad whichever button the Mac makes of
it; the guest tells a left click from a right one by where the fingers are, as it does for a laptop. Tap to click in the
guest and the Mac's own tap to click would both click: leave one off (libinput's default is tap off; Windows' is on).

Not with `--stealth`, which a touchpad named for notvm would give away, nor with `--no-usb`.

## Trying it without a trackpad

`notvm ctl <disk> touch` puts fingers on the touchpad, as a person would, so that a machine can be tried headless:

```sh
notvm ctl disk.img touch scroll down 40      # two fingers, 40 mm the way they move (up, down, left, right)
notvm ctl disk.img touch pinch out           # or in
notvm ctl disk.img touch swipe up 3          # three or four fingers, 50 mm
notvm ctl disk.img touch tap 2               # a tap of one to five fingers (two is a right click)
notvm ctl disk.img touch click 1             # fingers down, and the pad pressed and let go
notvm ctl disk.img touch move 30 -10         # one finger, in millimetres: moves the pointer
```

What was tried, in the Debian 13 lab guest (kernel 6.12, Debian's `libinput`) with `--pointer touchpad`:
`libinput list-devices` shows "notvm USB Precision Touchpad", `Size: 160x100mm`, `Capabilities: pointer gesture`,
two-finger and edge scrolling, button areas and clickfinger; `libinput debug-events --enable-tap` shows
`POINTER_SCROLL_FINGER` for the scrolls (vertical and horizontal, in both directions), `GESTURE_PINCH_BEGIN/UPDATE/END`
(scale above 1 for out, below 1 for in), `GESTURE_SWIPE_*` for three and four fingers, `BTN_LEFT`, `BTN_RIGHT` and
`BTN_MIDDLE` for taps of one, two and three fingers, `POINTER_MOTION` for a moving finger and `BTN_LEFT` for a click.

## What has not been tried

- **A real Mac trackpad.** The window asks its view for raw touches (`allowedTouchTypes`, then
  `touchesBeganWithEvent:` and the others, which winit's view does not answer, so they are added to its class at run
  time). That code is tested only against stand-in objects, and the translation from fingers to the guest's pad
  (numbering, shape, five at most, letting go) with unit tests. Whether AppKit delivers touches to that view while the
  pointer is captured is not known.
- **Windows.** Nothing was run in Windows. The certification blob is the one that touchpad descriptors in the wild
  carry, written down from memory of them, not checked against Microsoft's; if Windows does not take the device as a
  Precision Touchpad it may not use it at all (there is no mouse collection to fall back on).
- **KDE, GNOME and other desktops** on top of libinput: only libinput itself was looked at.

## A checklist for a Mac

With a guest that has a desktop (the lab guest with `--gpu` and `--window`, or any Linux with a recent KDE or GNOME),
start `notvm ... --window --pointer touchpad` (or turn on "Trackpad as a touchpad" and start the machine), then:

1. Click in the window: the title says "Control+Command releases the trackpad", the Mac's pointer hides.
2. Move one finger: the guest's pointer moves, and follows the finger's speed and direction.
3. Two fingers up and down, and sideways, over a web page or a long text: it scrolls smoothly, as on a laptop (the
   desktop's "natural scrolling" setting decides the direction).
4. Pinch in and out in a browser or an image viewer: it zooms (GNOME and KDE use libinput's pinch).
5. Three fingers left and right or up: the desktop's workspace or overview gesture (GNOME: workspaces and overview,
   KDE: whatever is set in System Settings, Touchpad gestures).
6. Press the trackpad: a click. Press with two fingers, or in the bottom right corner: a right click (the desktop's
   "click method" setting says which).
7. In the guest's touchpad settings turn tap to click on, and tap: a click (and the Mac's own tap to click off, or
   there are two).
8. Rest a thumb at the edge and use another finger: the thumb does not break the other finger (the Mac leaves resting
   touches out).
9. Control+Command: the Mac's pointer is back, and the guest's pad has nothing on it (no finger stuck down). Click in
   the window again and carry on.
10. Switch to another window and back while fingers are on the trackpad: nothing stays held in the guest.

If something is off, run `libinput debug-events` in the guest (Linux) and say what it shows.
