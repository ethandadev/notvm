# notvm security review

Branch `security-review`, read-only review of tracked code. Nothing in the repo was changed except this file. No VM was booted, `build-app.sh` was not run, and nothing was posted or pushed.

Threat model: a hostile guest OS; a hostile disk, installer or disk-image file the user opens; local attackers on the Mac (control socket, `~/Library/Application Support/notvm`, temp files); the app's updater and download code.

Legend. **Confirmed** = I saw the behaviour in code and, where stated, in a run or an in-tree test. **Suspected** = read from code, not triggered. Nothing below was exploited end to end, because that needs a VM.

## 1. Findings

| # | Sev | Area | Finding | Evidence | Status | Fixed |
|---|-----|------|---------|----------|--------|---|
| 1 | High (design, documented) | Sandbox | The app always passes `--window`, and `decide()` leaves `--window`, `--camera`, `--microphone`, `--bridge` and `NOTVM_VULKAN` unsandboxed unless `--sandbox` is given. Every machine started from the app therefore runs the whole VMM, including the C renderer, with the user's full file access. | `app/Sources/Notvm/Machine.swift:269`; `crates/notvm-cli/src/confine.rs` (`decide`); `docs/sandbox.md` "What is left out" | Confirmed (code and docs); not exploited | `sandbox-window` branch: `--window` and 3D are confined, the app passes `--sandbox` (camera, microphone, bridge and Vulkan are still left out); window path written, not run in a window |
| 2 | High (attack surface) | virgl / Venus | libvirglrenderer 1.3.0 (+11 patches) and the Venus render server parse guest GL/Vulkan command streams in-process. Memory-unsafe C, guest-driven, and unsandboxed in the app (finding 1). The only fuzz test for it was `#[ignore]`d (needs a renderer). | `crates/notvm-devices/src/virgl.rs`; `crates/notvm-devices/src/virtio_gpu/*`; `patches/virglrenderer/`; ignored test `virtio_gpu::tests::survives_anything_with_the_renderer` | Suspected (no VM, renderer never fuzzed by me) | Partly: the renderer fuzz test is no longer ignored (it skips without a renderer, runs in under a second with one) and 25 seeds of 200000 commands found nothing; GL command streams are not fuzzed. The renderer runs in a confined process in the app when 3D is OpenGL (not with Vulkan) |
| 3 | Medium | `.ndisk` parser | A `.ndisk` header may name an **absolute** backing path. `keeps_to_bundle` accepts `is_absolute()`, and an in-tree test asserts that an absolute name opens and reads the target's bytes. The only guard is `backing_stamp` (length, mtime), which the attacker writes into the same header, so a hostile `.ndisk` makes the guest read any host file whose (len, mtime) it can guess as the disk's lower layer. | `crates/notvm-devices/src/image.rs:192-198`, `:168`, `:226`, `:333`; test `:840-870` | Confirmed behaviour (test); exploit not run; stamp-limited | `1f441f7`: whole-path backing names refused except inside notvm's library folder; follow_copy and `img create` write relative names |
| 4 | Medium | virtio-gpu | **Guest-triggered infinite loop.** `run_queue` re-reads the avail index every iteration. `complete()` writes the used index at `used+2` without checking that the rings do not overlap, so a guest that places the used ring over the avail index makes `next_avail` chase a value the device itself keeps changing. The in-tree fuzz test `virtio_gpu::tests::survives_anything_the_guest_does` reports `HUNG on seed 22941 for over 60s`. I replayed that seed with a copy of the code (outside the repo) and logged the state: size=16, avail=0x4003ffc8, used=0x4003ffc7, so used.idx (`0x…c9..ca`) overlaps avail.idx (`0x…ca..cb`); 8 million iterations in 25 s, each a zero-length request, with `next_avail == next_used` and the idx changing every pass. A `sample` of the process showed the thread inside `Engine::run_queue` / `execute` / `response` (Vec allocation) at 100% CPU. Result: one host thread pinned at 100% and the GPU command thread never returns (and whatever lock it holds, see note). | `crates/notvm-devices/src/virtio_gpu/mod.rs:243-281` (loop), `:284-295` (`complete`, `:292` the used-idx write), `:342-` (`chain`); test `:1237-1270` | **Confirmed** (reproduced with the in-tree seed, no VM). Whether a real guest can reach it depends on the path that sets `queues[0]` (the register writes); I did not run that path. Lock-holding impact suspected | `3d0f9fd` (used/avail ring overlap refused, pass bounded by queue size, seed 22941 test), `60d8cd5` (balloon and virtiofs passes) |
| 5 | Medium | Printing | A guest-supplied PDF or JPEG is saved to Documents/notvm Prints and auto-opened in Preview (rate limited, magic-byte check). With `--print-on`, the guest document is passed to `/usr/bin/lp`, so CUPS filters parse guest data. Both are guest-to-host-app parser exposure. | `crates/notvm-net/src/printing/sink.rs:15-23`, `:83`, `:262`; `crates/notvm-net/src/printing.rs:601` | Confirmed (code); not triggered |  |
| 6 | Medium | Sandbox / bridge | `--bridge` needs root and runs unsandboxed as root, so an escape from a guest is root on the Mac. Documented in `bridge.rs`. | `crates/notvm-net/src/bridge.rs:1-10`; `confine.rs` | Confirmed (code) |  |
| 7 | Medium/Low | Sandbox profile | The macOS profile is `(allow default)` plus deny-lists. Mach and IOKit services not named are allowed, network is free, stat and existence probing works everywhere. `user-preference-read` and cfprefsd are not denied. | `crates/notvm-core/src/sandbox.rs:~70-130`; `docs/sandbox.md` "What is not confined" | Confirmed (profile); the preference gap is now confirmed: `defaults read` of another program's domain worked in the sandbox | Preference read is refused except for the system-wide domains and three a window needs (test in `crates/notvm-core/tests/sandbox.rs`). Deny-by-default for Mach, IOKit and sysctl was measured and not done, see `docs/sandbox.md` "Deny by default" |
| 8 | Low/Medium | gdb stub | `--gdb <port>` binds loopback TCP, so any local user or process can attach and read or write guest memory. A Unix socket is 0600. `bind_private` flips the process-wide umask (thread race). | `crates/notvm-cli/src/gdb.rs:678` | Confirmed (code) | `3285802` (no umask flip; loopback exposure documented) |
| 9 | Low | NAT | `reachable6` filters only loopback and unspecified addresses embedded in 6to4 and NAT64 addresses. A private, link-local or the Mac's own IPv4 embedded in a NAT64 address skips the `own4` and private checks (only on a network that has NAT64). | `crates/notvm-net/src/nat.rs:1523-1539` (vs the v4 checks at `:1541-1550`, `:640-700`) | Suspected | `a33acaa` |
| 10 | Low | TPM state | State is written with `File::create` to the predictable name `<disk>.tpm-new`: default umask (0644), follows symlinks. Needs write access to the disk's folder. | `crates/notvm-devices/src/tpm/libtpms.rs:81` | Confirmed (code) | `5812309` |
| 11 | Low | File modes | Other files are created with the default umask: new `.ndisk`, `.nvram`, screenshot temp, print output. | `image.rs:234`; `flash.rs:296`; `crates/notvm-cli/src/main.rs:2015`, `:2105`; `printing/sink.rs:153` | Confirmed (code) | `0eff7aa` (new files only; existing modes kept) |
| 12 | Low | Helper | The guest chooses macOS notification title and body (up to 4096 bytes, one per 2 s): spoofed notifications. The quarantine xattr failure is ignored (`let _ =`). A guest may write up to 2 GiB per file and 4 GiB per run into Downloads. | `crates/notvm-net/src/helper.rs:272-289`, `:777-784`, `:~27-28` | Confirmed (code) |  |
| 13 | Low | Resource use | A `.ndisk` header declaring 2 TiB allocates about 2 x 256 MiB. A `.nenc` header may ask up to 100M PBKDF2 rounds (about 100 s per open). `.suspend` parts up to 1 GiB are allocated before the read. A guest can fill the disk or create huge sparse files on a read-write virtiofs share. | `image.rs:~337`; `encrypted.rs:~31`; `crates/notvm-cli/src/suspend.rs:22`, `:77`; `virtiofs/server.rs:43-50` | Confirmed (code) | `2dea37f` (.ndisk table needs a file as long as it, .nenc rounds at most 20 million, .suspend parts read as far as the file goes). Not done: virtiofs disk-fill quota |
| 14 | Low | Memory growth in fuzz run | `xhci::tests::survives_anything_the_guest_does` and `survives_any_command_or_transfer` reached about 15 GiB peak RSS in a 40 s run; memory grew linearly (1.7 GB at 3 s, 3.5 GB at 6 s). The harness allocates guest RAM per seed (`fuzz.rs:54`), and my first multi-test run was killed with SIGKILL while these two ran. Cause not determined: it may be the harness never freeing per-seed RAM, or each `Xhci` instance leaking (endpoint threads hold the controller). Not shown to be guest-reachable on a single long-lived device. | `crates/notvm-devices/src/fuzz.rs:54-58`; `crates/notvm-devices/src/xhci/host.rs` (`Drop`, threads) | Suspected |  |
| 15 | Low | WebDAV | TOCTOU between the canonicalize check and use needs a host-side attacker. The loopback source-port ("ours") admission check could be raced just after a NAT connection closes. | `crates/notvm-net/src/dav.rs:183-204`, `:384-386` | Suspected |  |
| 16 | Low | Scripts | `fetch-secureboot-keys.sh` fetches the Microsoft PK/KEK/db/dbx from raw.githubusercontent.com `main` with no pin or hash and builds them into the firmware trust anchors. `fetch-alpine.sh` has no checksum; `fetch-arch.sh` uses plain HTTP and an md5 fetched over HTTP; `fetch-distro.py` takes checksums from the same server with no signature. `Downloads.swift` / `Installers.swift` do the same (hash from the same server; Apple restore images have none). | `scripts/*`; `app/Sources/Notvm/Downloads.swift`, `Installers.swift` | Confirmed (code) | `3b66bb5` (Secure Boot keys pinned with per-file sha256, Alpine sha256 from latest-releases.yaml, Arch over https). Not done: `fetch-distro.py`, `Downloads.swift`, `Installers.swift` |
| 17 | Low/Info | URL scheme | `notvm://` verbs start, stop, pause, resume and screenshot; a confirmation is required unless the user enabled `allowLinks` (only `show` never asks). Machine name goes to `--title`; a leading `-` is untested. | `app/Sources/Notvm/MachineLink.swift`; `Library.swift:1095-1117` | Confirmed (code) |  |
| 18 | Info | Updater | Strong: https-only, port 443, redirect allowlist, sha256 (integrity only, from the same API), Developer ID team-pinned signature on dmg and app, spctl and notarization, bundle id and version checks, `RENAME_SWAP` with rollback. `mayDownload` allows `github.com` and `*.githubusercontent.com` (broad; the signature is the real gate). An ad-hoc-signed app refuses to update. | `app/Sources/Notvm/Updates.swift:96-110`, `UpdateChecks.swift`, `UpdateInstall.swift`, `Updater.swift` | Confirmed (code) |  |
| 19 | Info | Dependencies | 0 RustSec vulnerabilities. One unmaintained crate in `Cargo.lock`: `ttf-parser 0.25.1` (RUSTSEC-2026-0192) via `owned_ttf_parser`, not in the `aarch64-apple-darwin` build graph. No git or path-source deps. `app/Package.swift` has no external dependencies. | `Cargo.lock` | Confirmed (script run) |  |
| 20 | Info | Secrets / privacy | No keys or tokens in the tracked tree or in history. The author's git identity appears in git history and in the headers of `patches/virglrenderer/0006` and `0007`; a local checkout path appears once in history in a doc line. | `git grep`, `git log -S` | Confirmed |  |
| 21 | Info | Encryption | `.nenc` is carefully built (AES-256-XTS, PBKDF2-HMAC-SHA512 at least 600k rounds, HMAC header, RFC 3394 key wrap, `memset_s` wipe, constant-time compare). Known and documented limits: XTS has no data authentication, `.nvram` and `.tpm` stay plaintext, the cluster map leaks usage, no suspend or fork, no app password support. | `crates/notvm-devices/src/encrypted.rs`, `crypto.rs`; `docs/encryption.md` | Confirmed (code) |  |

Note on finding 4: `run_queue` is called from the device's command path with the engine mutex held (the in-tree test takes `engine.lock()`). If an MMIO or doorbell write also takes that lock, a vCPU thread would block too, turning the thread spin into a VM hang. I did not verify which paths take the lock.

## 1a. Fixed

Branch `security-fixes`, one commit per item; the tests that cover each are in the commit.

| Finding | Commit | What changed |
|---------|--------|--------------|
| 4 | `3d0f9fd` | `rings_overlap` (virtio.rs) makes `Shared::take` and virtio-gpu `run_queue` refuse a queue whose used ring overlaps its available ring; a virtio-gpu pass takes at most `queue.size` requests. Regression tests: seed 22941, and an overlap and a budget test. |
| 4 (audit) | `60d8cd5` | The balloon and virtiofs threads serve at most a ring's worth per pass and ask the doorbell for another. xHCI (`RING_MOST`, `MAX_TRBS`), NVMe (tail checked against the queue size, PRP walk bounded by the length), e1000 (`ring_size`) and HDA (8-bit CORB pointers) were already bounded and are unchanged. |
| 3 | `1f441f7` | An absolute or escaping backing name is refused when an image is opened, except where both the image and a disk-named file underneath are inside `~/Library/Application Support/notvm` (the app's own disks and their forks). `snapshot` copies and `img create --backing` write a relative name when the base is beside or below the new image, and refuse otherwise. |
| 10 | `5812309` | `.tpm-new` is removed if present, then created with `O_EXCL`, `O_NOFOLLOW` and mode 0600; the state keeps the mode of the file it replaces. |
| 11 | `0eff7aa` | New `.ndisk` and converted disks, the `.nvram` file, the screenshot temporary file and saved prints are created 0600. Existing files keep their modes. |
| 13 | `2dea37f` | A `.ndisk` header for a disk over 128 GiB must be backed by a file as long as its table; `.nenc` rounds above 20 million are refused with a clear message; `.suspend` parts are read as far as the file goes, not allocated from the length field. |
| 8 | `3285802` | The gdb Unix socket is bound in a private folder and moved into place, so the process-wide umask is not changed. `docs/command-line.md` says that `--gdb <port>` is open to every local process. |
| 9 | `a33acaa` | A NAT64 or 6to4 address is refused when the IPv4 address in it is private, link-local, loopback, unspecified, multicast, broadcast, the guest's own network, or one of the Mac's. |
| 1 | `sandbox-window` | `confine::decide` no longer leaves `--window` out; 3D already was in. The app passes `--sandbox` for machines that have none of the camera, microphone or Vulkan, and `--no-sandbox` when a machine's For developers setting says so; an imported machine never carries that. A file dropped on a confined window is refused with the reason. Not run in a window: `docs/sandbox.md` has the checklist. |
| 7 | `sandbox-window` | `(deny user-preference-read)` with an allow of the system-wide domains and, for a window, `com.apple.universalaccess`, `com.apple.HIToolbox` and `com.apple.coregraphics`. Residual: Mach services and IOKit classes not named are still allowed; the window's needs were measured with a client under the profile and listed in `docs/sandbox.md`, which also says why the profile is not deny-by-default. |
| 2 (test) | `sandbox-window` | `survives_anything_with_the_renderer` runs where `NOTVM_VIRGL_LIBRARY` and `NOTVM_VULKAN` name a renderer and skips elsewhere; `NOTVM_FUZZ_SEED` and `NOTVM_FUZZ_COMMANDS` choose the run. Its rig's 16-bit ring index overflowed after 65536 commands (a test bug, fixed with `wrapping_add`). |
| 16 | `3b66bb5` | `fetch-secureboot-keys.sh` is pinned to commit `81b51ff1` with a sha256 per file; `fetch-alpine.sh` takes the netboot tarball named in Alpine's `latest-releases.yaml` and checks its sha256; `fetch-arch.sh` uses an https mirror. |

Left alone on purpose: printing (5), the bridge (6) and the virgl renderer itself (2), which are design decisions; the sandbox policy (1, 7) is done as far as the camera, microphone, bridge and Vulkan, which remain outside it. Also not done: 12, 14, 15, 17 to 21 (informational or needing a design choice), the virtiofs disk-fill quota in 13, and checksum checks in `fetch-distro.py`, `Downloads.swift` and `Installers.swift` in 16.

## 2. What held up (no flaw found)

- **Control socket** (`crates/notvm-cli/src/control.rs`): private directory (0700 plus uid check), absolute paths required, 1 s read timeout. Same-user thread-per-connection DoS only.
- **GuestRam** (`crates/notvm-core/src/mem.rs:86-123`): `read` and `write` panic via `expect` outside RAM, and `panic = "abort"` makes that a host DoS. The devices I read check `contains()` first.
- **virtio core** (`virtio.rs:61-135`): bounded `max_request`, descriptors read once.
- **virtiofs** (`virtiofs/server.rs`): names reject `/`, `.`, `..` (`:111-117`); `O_NOFOLLOW` fd chain (`:430`); symlink targets with `..` or absolute paths refused (`:825`); setuid masked; read-only share blocks the write opcodes.
- **WebDAV** (`dav.rs`): canonicalize plus `starts_with(root)` (`:183-204`), `O_NOFOLLOW` writes, loopback only.
- **NAT** (`nat.rs`): host-access gate (`:166-181`), caps (tcp 1024, udp 256, pings 16), loopback, own, link-local, multicast and LAN blocked for IPv4. Port forward binds 127.0.0.1.
- **e1000 TSO** (`e1000_offload.rs`): bounds-checked; **e1000 rings** (`e1000.rs:236-350`): descriptor addresses checked with `contains`, TX frame bounded by `MAX_TX`.
- **xHCI** (`xhci/mod.rs:38`, `:562`, `:782`): ring walks bounded by `RING_MOST`.
- **libusb passthrough** (`libusb.rs:342-369`): guest control requests go to a real device with a 5 s timeout. By design the guest gets full control of a passed-through USB device; not examined further.
- **Importers** (`import.rs`, `import/zstd.rs`): `O_NOFOLLOW`, regular-file check, chain depth 16, directory 4 MiB, 4096 extents, parent path refuses absolute, `..`, `:`; zstd decoder is safe Rust with an output limit.
- **Export / import** (`Library.swift:~480-583`): bsdtar into staging, plain-file checks (`isPlainFile` requires `st_nlink == 1`), imported machines drop share, installer, helper, camera and microphone settings.
- **Entitlements**: `Helper.entitlements` has hypervisor, audio-input, camera, and no disable-library-validation; hardened runtime is used with a Developer ID. The app is not App-Sandboxed.

## 3. What I ran

- `cargo test --release -p notvm-devices survives ...` with `NOTVM_FUZZ_SECONDS=12`, `CARGO_BUILD_JOBS=2 nice -n 19`: 27 passed, 0 failed, 1 ignored.
- A second run at `NOTVM_FUZZ_SECONDS=40` over survives/importers/zstd/`any_`: 46 tests selected. 42 passed. The process was then killed (SIGKILL, signal 9) while the xhci tests ran. I re-ran the two xhci fuzz tests alone at 40 s each: both passed (peak RSS about 15 GiB, finding 14). `virtio_gpu::tests::survives_anything_the_guest_does` did not finish: it reported a hang on seed 22941 (finding 4). I stopped the process I started.
- `python3 -I` audit of `Cargo.lock` against a fresh advisory-db clone (1071 crate dirs, 18 matching lock packages): finding 19.
- `git grep` and `git log -S` for key and token patterns; `.gitignore` covers target, `*.img`, `*.qcow2`, `*.iso`, `*.raw`, `/artifacts/`, build dirs.
- I built an instrumented **copy** of the crates in the scratchpad (not in the repo) only to log the hang state for finding 4.

## 4. What I did not check

- Line-by-line review of NVMe, xHCI host and passthrough, usb_camera, usb_display, hda, tpm device logic, PCI/GIC/MMIO, the gdb packet parser, `report/redact.rs`, `--profile`, ACPI/SMBIOS generation, `notvm-mac` (Virtualization.framework), snapshots, `vswitch`, and `bridge.rs` frame handling.
- An exhaustive `unsafe` audit (about 425 blocks): grepped and sampled only.
- The cargo-fuzz targets in `fuzz/` (nat, nvme, xhci, input): no nightly toolchain installed. A standalone NAT stress harness I wrote in the scratchpad was not run.
- virglrenderer and Venus at runtime, and CVEs of bundled C libraries (libtpms 0.10.3, libusb 1.0.30, virglrenderer, libepoxy, openssl, mesa, vulkan-loader); RustSec does not cover them.
- Whether `user-preference-read` and other Mach services are exploitable under the sandbox profile.
- Signing and notarization of release builds; `docs/images`, `site/`, `video/`.
- Whether the same ring-overlap loop (finding 4) exists in `virtio.rs`, `balloon.rs` or `virtiofs/mod.rs` (loops at `balloon.rs:39`, `virtio.rs:189`, `virtiofs/mod.rs:51`); I saw the loops but did not test them.

## 5. Proposed fuzz and negative tests (not implemented)

1. virtio-gpu: regression test for seed 22941; the fix needs a per-pass cap (at most `queue.size` requests) and a check that avail and used rings do not overlap. Run the same overlap test against every virtio queue loop.
2. `.ndisk`: header with an absolute backing path must be refused; header with a 2 TiB size must not allocate.
3. cargo-fuzz targets for qcow2, VMDK, zstd, `.ndisk` and `.nenc` headers, `.suspend` parts, and `--profile`.
4. virgl / Venus: a journal-replay fuzzer under a sandboxed render process; run the renderer test in CI on a Mac (it now skips without a renderer instead of being ignored).
5. NAT: NAT64 and 6to4 frames embedding private, link-local and own addresses must be dropped.
6. virtiofs: sparse-write and disk-fill quota test; symlink race test around create and open.
7. WebDAV: source-port admission test after a NAT connection closes.
8. `.suspend`: truncated file and giant length fields must fail without a large allocation.
9. Machine name `-x` passed to `--title`; check argument parsing.
10. Printing: allowlist document types for `lp`; test that the Preview opener refuses non-PDF/JPEG.
11. TPM: `.tpm-new` as a symlink must not be followed.
12. A memory-growth test: create and drop an `Xhci` 10000 times and assert RSS is flat (finding 14).

## 6. Top 5 to fix first

1. Sandbox the app's `--window` machines (finding 1), or move the renderer and device backends into a sandboxed helper.
2. Bound virtio-gpu `run_queue` and validate ring overlap (finding 4); audit the other virtio queue loops the same way.
3. Refuse absolute `.ndisk` backing paths from files the user opens, or ask for consent (finding 3).
4. Isolate the virgl / Venus renderer and add a fuzzer for its command streams (finding 2).
5. Gate the guest-PDF auto-open and the `lp` pass-through behind a user choice and a type allowlist (finding 5); drop root after vmnet starts for `--bridge` (finding 6).

Cheap follow-ups: 0600 and `O_NOFOLLOW` for `.tpm-new` and other state files, pin the Secure Boot keys, bind `--gdb` to a Unix socket by default.
