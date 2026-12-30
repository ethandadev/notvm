# Developing

Building notvm from source. To just use it, [download the app](https://github.com/ethandadev/notvm/releases/latest).

## You need

An Apple silicon Mac (M1 or newer), macOS 15 or later (26 or later for the app), Rust 1.89 or later and Xcode.

## The command-line program

```sh
./build.sh                 # builds and codesigns with the hypervisor entitlement
./scripts/fetch-alpine.sh  # downloads a kernel + initramfs into artifacts/
./target/release/notvm --kernel artifacts/Image --initrd artifacts/initramfs-virt --cpus 4
```

All its options: [Command line](command-line.md).

## The app

```sh
./scripts/build-app.sh && open build/notvm.app
```

`./scripts/build-app.sh --dmg` also makes `build/notvm.dmg`, to drag the app into Applications from;
`scripts/make-dmg.sh` lays out its window, without opening the Finder, over the picture that
`scripts/dmg-background.swift` draws. The app carries notvm, the firmware and the libraries for the TPM, USB
passthrough and 3D inside it, so it needs nothing else (building it takes `brew install libtpms libusb virglrenderer`;
their licences are in the app and in `NOTICE.md`). The two firmware files have to be in `artifacts/` first, or the build
stops: copy `notvm-efi.fd` and `notvm-efi-7.fd` from the `Contents/Resources` of a released app, or [build
them](firmware.md#build). `NOTVM_NO_FIRMWARE=1` builds an app without them, which starts no machine that needs one.

Building it needs macOS 26 and Xcode. The app is signed only for the Mac that built it: on
another, macOS will refuse it until it is allowed in Privacy & Security. With a Developer ID (a paid Apple developer
account), this makes an image that opens anywhere:

```sh
SIGN_IDENTITY="Developer ID Application: Your Name (TEAM)" NOTARY_PROFILE=notvm ./scripts/build-app.sh --dmg
```

What goes wrong in the app is also in the Mac's log:
`log show --predicate 'subsystem == "dev.ethanda.notvm"' --info --last 1d`. `notvm report` includes these lines, and
`--verbose` adds notvm's own debug lines to a machine's log. The app's words are all in
`app/Localizable.xcstrings`, ready to be translated; run `./scripts/make-strings.sh` after changing any.

## Updating

The app updates itself from this repository's newest GitHub release (`app/Sources/Notvm/Update*.swift`). For it to take
one, the release needs:

- a tag `v<version>`, the version being `CFBundleShortVersionString` in `app/Info.plist` and higher than the copies it
  is to update (drafts and prereleases are never offered);
- an asset named `notvm-<version>.dmg`, with `notvm.app` at its top level, made with `SIGN_IDENTITY` and
  `NOTARY_PROFILE` set, as above;
- the Developer ID team of the copies being updated. A change of team ends updates for everyone already installed.

The release's notes are shown in the app, as markdown without pictures or HTML. The Homebrew cask should say
`auto_updates true`, so that `brew upgrade` leaves an app that updates itself to do so.

A build without a Developer ID does not replace itself. To test against a published release, download its image and
name it:

```sh
NOTVM_UPDATE_DMG=~/Downloads/notvm-0.9.0.dmg swift test --package-path app --filter thePublishedRelease
```

## Releasing

With the version raised (`Cargo.toml`, `Cargo.lock`, `app/Info.plist`), the notes finished in
`docs/releases/<version>.md`, all of it on `main` and CI green:

```sh
SIGN_IDENTITY="Developer ID Application: Your Name (TEAM)" NOTARY_PROFILE=notvm ./scripts/release.sh origin/main
```

It builds that commit in a clean checkout outside this one, and signs, notarizes and checks it: signatures, libraries,
entitlements and contents against the last release, no path of the Mac that built it, and an update from the last
release by that release's own updater. It stops at the first thing wrong. What comes out is in `build/release-<version>`:
the image, its sha256, the app, a patch for the Homebrew cask, and `publish.txt` with the commands that publish it, to be
run by hand. `--rehearse` does all of it before the notes and CI are ready.

## Project layout

```
crates/notvm-hv       Hypervisor.framework bindings
crates/notvm-core     memory, bus, boot, vCPU runner
crates/notvm-devices  device models
crates/notvm-net      the NAT and the services behind it
crates/notvm-display  the native window
crates/notvm-cli      the notvm binary
app/                  the SwiftUI app
firmware/             EDK2 platform and drivers
scripts/  tests/  docs/
```

See [architecture.md](architecture.md) and [CONTRIBUTING.md](../CONTRIBUTING.md).

## Checking a change

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## Fuzzing

The devices are what a guest can reach, and whatever it does to them must not bring the machine down. Most have a
randomized test (named `survives_...`) that `cargo test` runs: repeatable random registers, rings, commands and frames
from a fixed seed, in a fraction of a second. Something that test finds goes into the device's code as a fix, and
the test stays.

For longer runs, `fuzz/` has [cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz) targets: `nat` (frames from the
guest into the network translator), `nvme` and `xhci` (registers, doorbells, and the commands and rings in guest
memory they lead to). They need a nightly compiler, so `fuzz/` is a workspace of its own and the main build never
touches it.

```sh
rustup toolchain install nightly
cargo install cargo-fuzz
cd fuzz
cargo +nightly fuzz run nvme -- -max_total_time=600   # or nat, xhci
```

A crash leaves its input in `fuzz/artifacts/<target>/`; `cargo +nightly fuzz run nvme <file>` runs it again. Turn it
into a `survives_...` case in the device's tests before fixing it. The NAT target passes on only the frames the
translator answers by itself, as its unit tests do, so nothing is sent to the network.

`scripts/fuzz-virgl.sh` does the same for the OpenGL command streams that a guest's programs send to virglrenderer, the
library in C that draws them on the Mac: random streams (`fuzz/virgl/streams.c`), under AddressSanitizer, on the Mac's
own OpenGL. AddressSanitizer does not see what Apple's OpenGL writes, so what was found is worth one more run under
Guard Malloc. Correct what falls over with a patch in `patches/virglrenderer`.

## Long runs with 3D

`scripts/soak-3d.sh` works on a KDE desktop in the [lab machine](lab-vm.md) for as many hours as asked: windows, glmark2,
vkmark, a game, and now and then a suspend and a resume. It writes the memory of notvm and of the render server into a
table after each step, and keeps a picture, stack samples and logs of whatever hung.

```sh
scripts/soak-3d.sh prepare    # once: downloads KDE into the lab machine (250 MB)
scripts/soak-3d.sh run 24
```

A run of half an hour on 27 December 2026 (Plasma on Wayland, Vulkan, a suspend and a resume every second round) did 38
steps with no hang and no crash of the renderer; notvm took at most 1,280 MB beside the guest's memory, right after a
resume, and the render server 22 MB. A run of 24 hours has not been made.
