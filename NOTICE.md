# Notices

notvm is licensed under Apache-2.0 or MIT, at your option (see `LICENSE`).

The app carries these libraries, which it loads when a machine asks for the feature they give. They are used as they
come, unmodified, and each licence is in the app under `Contents/Resources/Licenses`.

| Library | For | Licence |
| --- | --- | --- |
| libtpms | The security chip (TPM 2.0) of a machine | BSD-3-Clause |
| OpenSSL (libcrypto) | Used by libtpms | Apache-2.0 |
| libusb | Handing a USB device of the Mac to a machine | LGPL-2.1 |
| virglrenderer | 3D graphics | MIT |
| libepoxy | Used by virglrenderer | MIT |

libusb is loaded as a separate library, so it can be replaced with another build of it: put one at
`Contents/Frameworks/libusb-1.0.0.dylib` and sign the app again. Its source is at https://libusb.info.
