# Touch ID as the guest's fingerprint reader

The idea: the guest laptop has a USB fingerprint reader, and when the guest asks for a finger the Mac asks for
Touch ID. The guest learns one bit, "the person is here" or "not". It never receives anything biometric, and the Mac
never has anything to give: `LAContext.evaluatePolicy` answers success or failure and nothing else.

This page is the feasibility study that came first, then what was built, then what is not covered. Sources are
listed at the end; the protocol facts below are from them and from nothing I made up.

## Verdict

**Feasible for Linux guests, with one device: a Goodix "MoC" reader (USB 27c6, the `goodixmoc` driver of libfprint).
Not feasible, as far as anyone can show from public sources, for Windows Hello.**

Effort for the Linux device: about 600 lines of Rust for the device and its protocol, a day of work, because the
protocol is small, has no cryptography and no firmware download, and libfprint's own test suite ships a recording of a
real reader that the emulation can be checked against byte for byte (the frames in the tests here are from it).
Risk: low for libfprint and fprintd (the driver is the only client, and it tolerates what it does not read); real
for anything that expects a real sensor (see "What it cannot do").

## What "match on chip" gives

A match-on-chip (MoC) reader keeps the templates itself and answers "this finger matched template X" or "no match".
The host never sees an image. That is exactly the shape needed: our emulation keeps a list of template names, and the
only decision, match or not, comes from the Mac. There is nothing to fake and nothing to leak.

The libfprint drivers for such readers, and what each would take (read from the driver sources, see Sources):

| Driver (USB vendor) | Transport and framing | Cryptography or firmware | Verdict |
| --- | --- | --- | --- |
| `goodixmoc` (27c6) | two bulk endpoints (OUT 0x01, IN 0x83); 8-byte header with CRC-8, payload, CRC-32 (the usual one); every command is answered by an acknowledgement frame and then a data frame | none; the driver sends a sensor configuration block, reads a version block and checks the firmware type reads `APP` | **chosen** |
| `egismoc` (1c7a) | bulk, own framing | none found by searching the driver; its commands carry a per-model prefix and it has model variants | second choice; not read in full |
| `synaptics` (06cb) | Synaptics "bmkt" messages over bulk and interrupt endpoints | none found by searching the driver for crypto and firmware words, but not read through | not examined further; Synaptics' framing differs and it has more states |
| `elanmoc` (04f3), `focaltech_moc` (2808), `fpcmoc` (10a5), `realtek` (0bda) | each its own framing | not examined beyond the ID tables: they were not needed once one fitted | not pursued |
| `uru4000`, `upekts`, `vfs0050`, `aes*`, `elan`, `egis0570` and the other image sensors | the host receives images and runs the matching itself | some download firmware | **no**: the guest would need real fingerprint images, which is the thing that must not exist |
| the `virtual_device`, `virtual-image` drivers | a test socket, not USB | none | no: libfprint opens them only when `FP_VIRTUAL_DEVICE` names a socket, and no distribution's fprintd enumerates them |

Goodix readers are fitted to many laptops (the recording is of one, whose customer field reads DELL), so a guest
that shows one looks like a laptop. Nothing about 27c6 is a virtual machine's identifier, so there is no
reason to refuse `--fingerprint` with `--stealth`; see "Stealth".

## The Goodix MoC protocol, as the driver uses it

Descriptors (from the udev recording `tests/goodixmoc/device` in libfprint, a Goodix 27c6:63ac): USB 2.0, device
class 0xEF, endpoint 0 of 64 bytes, one configuration (self powered flag clear, remote wakeup, 100 mA), one interface
of class 0xFF, endpoints 0x01 (bulk OUT, 64) and 0x83 (bulk IN, 64): a full-speed device. The serial string
carries a per-chip ID, `UID<8 hex>_XXXX_MOC_B0`; the driver only warns when it does not end in `B0`.

Frame, both directions: `cmd0 cmd1 packages reserved len_lo len_hi crc8 ~crc8`, then the payload, then CRC-32 (the
zlib one) of everything before it, little-endian. `len` counts the payload and the four CRC bytes. The CRC-8 covers
the first six header bytes with a polynomial the driver spells `0x1070 << 3` and then inverts, which is unusual: it
is checked here against every frame of the recording (all of them verify, both CRCs). `reserved` is a counter on
each side.

A command gets two frames back: an acknowledgement (`cmd0` = 0xAA, payload `00 <cmd0> <cmd1> 01`), then the answer
(`cmd0` as sent), whose first payload byte is a result code (0 is success, 0x80 and above are failures). The real
device pads what it sends to 64 bytes. The driver reads with a 2048-byte buffer and a zero-length read is skipped.

| Command | Meaning | Answer payload |
| --- | --- | --- |
| `D0` | version | result, then 128 bytes of fields (format, firmware type `APP`, version, customer, MCU, sensor, algorithm, interface, protocol) |
| `C0 01` | sensor configuration (128 bytes + CRC; byte 6 is the number of enrolment stages) | result, 1 skipped byte, the number of templates the device holds (20) |
| `E0 00` and `E0 01` | power button shield off/on | result and 3 bytes |
| `A6` | list templates | result, count, then per template: u16 length and the template ID |
| `A1` | start an enrolment | result, a 32-byte template ID the device made up |
| `A2` | wait for a finger and capture | result, quality, coverage (and 5 more bytes) |
| `A0` | add the capture to the enrolment | result, overlap, previous overlap |
| `B0 02` | wait for the finger to lift | result and 64 bytes |
| `A3` | is this finger already enrolled? | result 0: no |
| `A4` | commit the enrolment (length-prefixed template ID) | result |
| `A5` | identify the captured finger (a zero nonce) | on a match, result 0, a u16, a u32 score, a byte, a u16 length and the matching template ID; else a failure code |
| `A7 00`, `A7 01` | delete one template (by its ID), or all | result |

A template ID is: `0x43`, a type byte, a finger number, a zero, 32 bytes of account (zero), the 32 byte template ID,
the length of the user string, the user string (libfprint puts its own print description in it, for example
`FP1-00000000-0-00000000-nobody`), and one more zero.

libfprint then does the matching a second time in software: after `A5` it builds a print from the template the device
named and compares it with the prints fprintd asked about. So the device's answer of **which** template matched
matters, and see "Limits" for what an emulation can honestly say.

## How the emulation decides

- `A2` is the only command that blocks: it answers when a finger arrives. A finger comes from the Mac (the Touch ID
  prompt, started when `A2` arrives) or from `notvm ctl <disk> finger match|nomatch`.
- The result the finger brings is kept for the `A5` that follows: a match answers with a template, a no-match with
  failure code 0x80 (the driver treats any non-zero result as no match; the recording has no no-match to copy).
- **Enrolment asks for one finger, not twelve.** The guest wants 12 captures; twelve Touch ID prompts would be absurd.
  fprintd also checks, before it enrols, that the finger is not enrolled yet, which is an ordinary check of a finger.
  A finger that matched counts for the samples of an enrolment for two minutes (and only for the samples: a check of
  a finger always waits for a fresh one, whatever came before). So enrolling is one touch: the check's, and the
  enrolment's samples follow at once. A finger that did not match makes the guest ask again, as a poor scan does. No
  capture ever contains anything: the reader has no image and no template data, only names.
- Templates are kept in `<disk>.fingerprint` (names and IDs only), and travel with the disk like the other `<disk>.`
  files; a machine started again still lists them.

## Limits, said plainly

- **Which template matches.** A real reader recognises the finger; the emulation cannot, and `A5` carries no hint of
  which print the guest is checking. It answers with the newest template. One user and one finger, which is the usual
  case, works. Several users or fingers on one reader do not: the guest asks about one and gets another. (Fixing this
  would take a way to say who is at the keyboard, not more protocol.)
- **Duplicate check** always says "not enrolled yet", as nothing tells fingers apart.
- **Windows Hello will not use this**, in all likelihood. Windows takes a fingerprint reader through the Windows
  Biometric Framework: a driver, normally the vendor's, with a sensor, a storage and an engine adapter, and for
  secure sign-in a sensor that reports itself secure (engine adapter 4.0 and a TPM 2.0 channel). Goodix's Windows
  driver is not public, and nothing public says its protocol is this one: libfprint's own driver has a comment that
  the firmware keeps a separate Windows storage area. Windows would, by device ID, offer its Goodix driver from Windows
  Update, and I could not test whether it would start, so this is **untried and expected to fail**. No Windows
  claim is made.
- **GNOME and KDE login, `sudo` through PAM** all go through fprintd and libfprint, so they work wherever fprintd does.
- **Suspend** saves the template list; a finger that was being waited for is lost and asked again.

## Stealth

The device is a reader that real laptops carry, with the descriptors of one, so it is allowed with `--stealth` (it
adds a USB device with a Goodix ID, and leaves out nothing). The one thing that would be a tell is a **fixed** serial
ID shared by every machine; the ID is derived from the machine's own MAC address, so it differs between machines and
stays the same for one.

## What was built

`--fingerprint` (off by default) adds the reader; `--fingerprint-ctl-only` adds it without ever showing the Touch ID
prompt, for tests that must not open anything on the Mac. `notvm ctl <disk> finger match` and `finger nomatch` answer
the guest's request (waiting up to eight seconds for the guest to ask, so a script can start `fprintd-verify` and answer
right after). The Mac's prompt is `LAContext` with the policy `deviceOwnerAuthenticationWithBiometrics`, which has no
password fallback (the "Enter Password" button is taken away), and the reason "Unlock this machine's fingerprint
reader". A request that comes within three seconds of a refused prompt is refused without showing one, so a guest that
asks in a loop cannot cover the screen with prompts; a prompt the guest has given up on, or `ctl` has answered, is taken
down; one that nobody answers ends after a minute as no match.

`--fingerprint` leaves the machine's process without the sandbox, as `--camera` does, because the system's prompt was
not tried from inside it (`--sandbox` turns it on all the same). `--fingerprint-ctl-only` is sandboxed: the template
file is written through the profile, which was tried.

Where it is: the device is `crates/notvm-devices/src/usb_fingerprint.rs`, the Mac's side `touch_id.rs` there, and the
options and the verb in `crates/notvm-cli/src/options/devices.rs` and `control.rs`.

## Tried

In the Debian 13 lab guest (a clone of the lab disk, with `fprintd` 1.94.5 and `libfprint` 1.94.9 installed in the
clone only), started with `--fingerprint-ctl-only`, and then thrown away:

- `lsusb` shows `27c6:63ac Shenzhen Goodix Technology Co.,Ltd. Goodix USB2.0 MISC`, at full speed, with the
  descriptors of the real unit (compared with `lsusb -v`).
- libfprint opens it (`goodixmoc`, firmware `APP` `01000274`); fprintd lists it as "Goodix MOC Fingerprint Sensor
  (press)".
- `fprintd-enroll` waits for a finger, one `ctl finger match` takes it through all 12 stages to `enroll-completed`;
  `fprintd-list` shows the finger; another finger (`-f left-thumb`) enrols the same way.
- `fprintd-verify` after `ctl finger match` says `verify-match`, after `ctl finger nomatch` `verify-no-match`.
- `fprintd-delete` empties the reader (`A7`).
- Stopping and starting the machine again keeps the enrolled finger (the `<disk>.fingerprint` file, under the sandbox).
- `ctl finger match` with nothing waiting says so after eight seconds.

The unit tests include frames from the libfprint recording, which the frame code reproduces bit for bit.

Not tried: PAM (`sudo`, a login screen) through `libpam-fprintd`: the lab user has passwordless `sudo`, so PAM never
asks; suspend of a running machine with the reader; `--stealth`; Windows.

## What you must try at the Mac

The Touch ID prompt could not be tried by whoever wrote this: it needs a finger. The glue around it (one prompt at a
time, the cool-down, taking a prompt down, the reason string) is tested with a stand-in; the `LAContext` calls
themselves compile, and `canEvaluatePolicy` is called by a test; nothing else of them has run. A checklist:

1. `notvm --fingerprint --disk disk.img …` (or add `--fingerprint` to a machine's options). If the Mac has no Touch ID,
   or no finger is enrolled, notvm says so and the reader answers only `ctl finger`.
2. In the guest, `sudo fprintd-enroll $USER`: the Mac's Touch ID sheet appears once, with "Unlock this machine's
   fingerprint reader" and no "Enter Password" button; touch the sensor; the guest then goes through its stages by itself.
3. `fprintd-verify`: the sheet appears; the right finger gives `verify-match`; a finger that is not yours (or Cancel)
   gives `verify-no-match` and the sheet goes.
4. Run `fprintd-verify` again at once after a refusal: it must answer `verify-no-match` with no sheet (the cool-down),
   and after three seconds the sheet comes back.
5. While the sheet is up, run `notvm ctl disk.img finger match`: the sheet goes and the guest matches.
6. Lock the Mac's screen, or lock out Touch ID with five wrong fingers, then verify: the guest should get no match, not hang.
7. With the sandbox on (`--sandbox --fingerprint`), whether the sheet comes at all is the open question.

## Sources
- libfprint driver `goodixmoc`: `libfprint/drivers/goodixmoc/goodix.c`, `goodix_proto.c`, `goodix_proto.h`
  (<https://gitlab.freedesktop.org/libfprint/libfprint/-/tree/master/libfprint/drivers/goodixmoc>). The project's
  server answers automated clients with a bot check (Anubis); I did not get past it and read the same files from a
  public GitHub fork of libfprint, `filip-rs/libfprint`, as the files in `libfprint/drivers/`, so what I read may
  differ from upstream by later commits.
- libfprint's recording of a real reader: `tests/goodixmoc/custom.pcapng` (usbmon capture of the driver enrolling,
  listing, verifying, identifying and deleting) and `tests/goodixmoc/device` (its USB descriptors, for a 27c6:63ac),
  same fork.
- The other drivers named in the table: `libfprint/drivers/{synaptics,egismoc,elanmoc,focaltech_moc,fpcmoc,realtek}`,
  same fork.
- Microsoft, Windows Biometric Framework: <https://learn.microsoft.com/windows/win32/secbiomet/biometric-framework-overview>,
  <https://learn.microsoft.com/windows-hardware/drivers/biometric/installing-a-biometric-driver>,
  <https://learn.microsoft.com/en-us/windows/win32/secbiomet/sensor-requirements-for-secure-biometrics>.
- Apple, `LAContext.evaluatePolicy(_:localizedReason:reply:)` and `LAPolicy.deviceOwnerAuthenticationWithBiometrics`.

libfprint is LGPL 2.1. Nothing of it is copied: the device is written from the wire format above, and the test frames
are data from the recording (a handful of short frames).
