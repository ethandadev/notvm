# Developing

Building notvm from source. To just use it, [download the app](https://github.com/ethandadev/notvm/releases/latest).

## You need

An Apple Silicon Mac (M1 or newer), macOS 15 or later (26 or later for the app), Rust 1.80 or later and Xcode.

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

`./scripts/build-app.sh --dmg` also makes `build/notvm.dmg`, to drag the app into Applications from. The app carries
notvm, the firmware and the libraries for the TPM, USB passthrough and 3D inside it, so it needs nothing else (building
it takes `brew install libtpms libusb virglrenderer`; their licences are in the app and in `NOTICE.md`).

has to be installed inside them. Needs macOS 26 and Xcode. The app is signed only for the Mac that built it: on
another, macOS will refuse it until it is allowed in Privacy & Security. With a Developer ID (a paid Apple developer
account), this makes an image that opens anywhere:

```sh
SIGN_IDENTITY="Developer ID Application: Your Name (TEAM)" NOTARY_PROFILE=notvm ./scripts/build-app.sh --dmg
```

What goes wrong in the app is also in the Mac's log:
`log show --predicate 'subsystem == "dev.ethanda.notvm"' --info --last 1d`. Its words are all in
`app/Localizable.xcstrings`, ready to be translated; run `./scripts/make-strings.sh` after changing any.

## Project layout

```
crates/notvm-hv       Hypervisor.framework bindings
crates/notvm-core     memory, bus, boot, vCPU runner
crates/notvm-devices  device models
crates/notvm-cli      the notvm binary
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
