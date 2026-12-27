# Multiple monitors: what it needs

The four steps of the order at the end are done: the adapter, `--monitors`, `ctl … --monitor`, suspend, a window for
each monitor and the pointer (`notvm-display/src/desktop.rs`: the parts of one picture where the guest shows such, or
else side by side). Not yet tried: two displays on the Mac, and a Wayland compositor. The sections below were written
before and say what the code did and was to do then.

This is what the code did and what has to change, for Linux guests with `--gpu`: each virtio-gpu
scanout in a window of its own, asked for on the command line (say `--monitors 2`, off unless given).

## The adapter (`crates/notvm-devices/src/virtio_gpu`)

One monitor is assumed in these places:

- `bar_read` states 1 scanout (the second word after the events in the device's configuration). State `n`, at most 16.
- `display_info` fills the first of the 16 entries of 24 bytes. Fill `n`, each with its own wanted size; `x` and `y`
  may stay 0, since the guest places its monitors itself.
- `edid` answers only for scanout 0 (`le32(req, 24) == 0`). Answer each, with its own size and rate, and a serial number
  and name of its own, or desktops cannot tell the monitors apart when they remember a layout.
- `Engine` has one `scanout`, `picture` (blob layout), `screen`, `wanted`, `refresh`, `cursor_resource` and ring of
  `frames`. All become one per monitor.
- `set_scanout` (`mod.rs`, `accel.rs`) and `set_scanout_blob` (`blob.rs`) refuse a scanout other than 0.
- A flush names a resource, not a monitor: every monitor showing it has to be updated. X draws all its monitors from
  one large resource and gives each a rectangle of it, so this is the usual case, and the rectangles are already
  handled. A transfer changes only our copy of the resource and needs nothing.
- `unref` and `unmap` of a resource must blank every monitor showing it.
- The cursor commands carry a scanout number at offset 24, ignored today. Each monitor has a cursor of its own: a
  guest shows it on every monitor its picture reaches over, and hides it itself (resource 0) where it leaves.
- A frame held for the GPU (`Held::Frame`) has to say which monitor it is for, and the four-surface ring is per monitor.
- Suspend (`state.rs`, `accel_state.rs`) writes one scanout: a new version of the format, and the number of monitors in
  `suspend::Shape` so that a machine is not woken with another number.

## The screens and the window

- A `Framebuffer` (`notvm-core/src/fb.rs`) per monitor. The first also holds the linear framebuffer for firmware and
  early boot; the others are black until the guest's driver sets them. `resize` and `set_screen_rate` go to the adapter
  with the monitor's number.
- `notvm-display` has one window in `App`. What belongs to a window moves into a struct of its own, one per monitor:
  the `Window` and `Layer`, `pacer`, `vsync`, `seen`, `quiet`, `frame`, `shown`, `next_frame`, `resized`, `picture`.
  Events are sent to it by `WindowId`. Closing any window presses the power button once, as now. The loop sleeps until
  the earliest of the windows' turns, so that a second monitor that stands still costs no wake-ups.
- Immersive mode, full screen, the notch and the hints stay with the first window to begin with.

## The pointer: the part to settle first

The guest's tablet reports one absolute position. The guest decides where its monitors lie, and by default maps the
tablet over the whole desktop, so a position in the second window has to be turned into one of the whole desktop, which
the host is not told. Ways out, none tried:

1. Assume the monitors side by side, first on the left, tops level, as QEMU's windows do. Wrong as soon as the user
   moves them in the guest's settings.
2. A tablet (or a virtio-input device) per monitor, mapped to its output in the guest (`xinput map-to-output`, or a
   desktop's own setting). Needs a step inside the guest.
3. Relative motion only (`--pointer mouse`) while there is more than one monitor. Always right, but the mouse is
   captured.

A start: 1, said plainly in the documentation, with 3 as the way out.

## The rest

- `notvm ctl`: `screenshot`, `resize`, `move`, `click` and `record` take a monitor's number (0 if not given).
  `screenshot` per monitor is what makes all of the above testable without a window.
- `--monitors` needs `--gpu`; add it to the usage, completions, `report/redact.rs` and `docs/command-line.md`.
- Out of scope at first: the app, immersive mode on several displays, and Windows (no driver).

## Order

1. The adapter with `n` scanouts, tested with made-up commands: two views of one resource, a resource per monitor, the
   cursor, resource removal.
2. `--monitors` and `ctl screenshot <n>`; check in the lab machine with `xrandr`, without a window.
3. Suspend.
4. The second window, then the pointer. Both need a person to watch.
