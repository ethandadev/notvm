Files as the distributions served them on 27 December 2026, for `SignaturesTests.swift`:

- `ubuntu-24.04-*`: https://cdimage.ubuntu.com/releases/24.04/release/
- `archboot-*`: https://release.archboot.com/aarch64/latest/
- `freebsd-15.2-SHA256.asc`: https://www.freebsd.org/releases/15.2R/checksums/
- `alpine-*.asc`: https://dl-cdn.alpinelinux.org/alpine/latest-stable/releases/aarch64/

The Alpine image itself (413 MB) is not here. To check its signature too, run `swift test` with
`NOTVM_ALPINE_ISO` set to the path of `alpine-standard-3.25.1-aarch64.iso`.
